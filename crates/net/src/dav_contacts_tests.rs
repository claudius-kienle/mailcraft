// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The runner of a contacts server job (#209, CardDAV) against the strict stand-in of
//! `mailcraft-dav`: address books listed under the contacts homes, their cards fetched as cards,
//! their changes read by token, and nothing ever written.

use std::cell::RefCell;

use mailcraft_dav::standin::StandIn;
use mailcraft_model::{DavAsk, DavAskCollection, DavKnown, DavProblem, DavRead, DavReadState};

use super::*;

const ORIGIN: &str = "https://dav.example.org";
const USER: &str = "owner@example.org";
const PASSWORD: &str = "test-only-not-a-secret";
const NOW: i64 = 1_791_993_600;

fn card(uid: &str, name: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nEMAIL:{uid}@example.net\r\nEND:VCARD\r\n")
}

fn server() -> StandIn {
    let s = StandIn::new(ORIGIN, USER, PASSWORD).unwrap();
    s.add_calendar("work", "Work", false);
    s.add_address_book("people", "People", false);
    s.add_address_book("directory", "Directory", true);
    s
}

fn ask(contacts_only: bool, list: bool, collections: Vec<DavAskCollection>) -> DavAsk {
    DavAsk {
        account: 7,
        email: USER.into(),
        username: USER.into(),
        homes: if contacts_only { Vec::new() } else { vec![format!("{ORIGIN}/dav/cal/owner/")] },
        contact_homes: vec![format!("{ORIGIN}/dav/card/owner/")],
        list_homes: list,
        collections,
        ..Default::default()
    }
}

fn read(s: &StandIn, ask: &DavAsk) -> DavDownload {
    let asked = RefCell::new(Vec::new());
    let lookup = |origin: &str| {
        asked.borrow_mut().push(origin.to_string());
        Some(PASSWORD.to_string())
    };
    let out = run(ask, &lookup, s, NOW, &Limits::default());
    assert!(s.violations().is_empty(), "{:?}", s.violations());
    assert!(asked.borrow().iter().all(|o| o == ORIGIN), "a password is asked for the homes' origin alone");
    out
}

/// What the engine would ask next of an address book after `read`.
fn next(read: &DavRead, known: &[(&str, &str)]) -> DavAskCollection {
    DavAskCollection {
        href: read.href.clone(),
        sync_token: read.sync_token.clone(),
        ctag: read.ctag.clone(),
        known: known.iter().map(|(h, e)| DavKnown { href: (*h).into(), etag: (*e).into() }).collect(),
        contacts: true,
    }
}

fn names(read: &DavRead) -> Vec<String> {
    let mut names: Vec<String> = read.changes.iter().filter(|c| !c.gone).map(|c| c.href.rsplit('/').next().unwrap_or_default().to_string()).collect();
    names.sort();
    names
}

#[test]
fn a_first_sync_lists_the_contacts_homes_and_reads_each_address_book_by_addressbook_multiget() {
    let s = server();
    s.put_directly("people", "ada.vcf", &card("ada", "Ada Lovelace")).unwrap();
    s.put_directly("people", "grace.vcf", &card("grace", "Grace Hopper")).unwrap();
    s.put_directly("directory", "tim.vcf", &card("tim", "Tim Berners-Lee")).unwrap();
    let out = read(&s, &ask(false, true, Vec::new()));
    assert_eq!(out.problem, DavProblem::None);
    let listing = out.listing.as_ref().unwrap();
    let mut books: Vec<(&str, bool)> = listing.address_books.iter().map(|b| (b.name.as_str(), b.read_only)).collect();
    books.sort();
    assert_eq!(books, vec![("Directory", true), ("People", false)]);
    assert!(listing.books_complete && listing.complete && !listing.capped);
    assert_eq!(listing.calendars.len(), 1, "the calendar is listed as a calendar, under its own home");
    let people = out.collections.iter().find(|c| c.href == s.collection_url("people")).unwrap();
    assert_eq!(people.state, DavReadState::Read);
    assert!(people.complete && people.members.as_ref().is_some_and(|m| m.len() == 2));
    assert_eq!(names(people), vec!["ada.vcf", "grace.vcf"]);
    let ada = people.changes.iter().find(|c| c.href.ends_with("ada.vcf")).unwrap();
    assert!(ada.raw.as_deref().is_some_and(|r| r.contains("FN:Ada Lovelace")));
    assert_eq!(Some(ada.etag.clone()), s.etag_of("people", "ada.vcf"));
    // Every card came in a multiget of cards: none had to be asked for by itself.
    assert!(s.seen().iter().all(|r| r.method != "GET"), "{:?}", s.seen());
    assert_eq!(s.writes(), 0, "nothing is written");
}

#[test]
fn an_account_with_contacts_homes_alone_is_read() {
    let s = server();
    s.put_directly("people", "ada.vcf", &card("ada", "Ada Lovelace")).unwrap();
    let out = read(&s, &ask(true, true, Vec::new()));
    assert_eq!(out.problem, DavProblem::None);
    let listing = out.listing.as_ref().unwrap();
    assert!(listing.calendars.is_empty() && listing.address_books.len() == 2);
    assert!(out.collections.iter().any(|c| c.href == s.collection_url("people") && names(c) == vec!["ada.vcf"]));
    // (No calendar home was asked.)
    assert!(s.seen().iter().all(|r| !r.path.contains("/dav/cal/")));
}

#[test]
fn a_delta_brings_the_cards_that_changed_and_those_that_went() {
    let s = server();
    s.put_directly("people", "ada.vcf", &card("ada", "Ada Lovelace")).unwrap();
    s.put_directly("people", "grace.vcf", &card("grace", "Grace Hopper")).unwrap();
    let first = read(&s, &ask(false, true, Vec::new()));
    let people = first.collections.iter().find(|c| c.href == s.collection_url("people")).unwrap();
    assert_eq!(Some(people.sync_token.clone()), s.token("people"));
    let state = next(people, &[]);
    s.put_directly("people", "alan.vcf", &card("alan", "Alan Turing")).unwrap();
    s.remove_directly("people", "grace.vcf");
    let second = read(&s, &ask(false, false, vec![state]));
    let people = &second.collections[0];
    assert_eq!(people.state, DavReadState::Read);
    assert!(people.members.is_none() && people.complete, "changes only: nothing is taken to be gone but what the server said");
    assert_eq!(names(people), vec!["alan.vcf"]);
    assert!(people.changes.iter().any(|c| c.gone && c.href.ends_with("grace.vcf")));
    // Nothing changed since: the cheap question answers it.
    let third = read(&s, &ask(false, false, vec![next(people, &[])]));
    assert_eq!(third.collections[0].state, DavReadState::Unchanged);
    assert_eq!(s.writes(), 0);
}

#[test]
fn a_listing_read_fetches_only_the_cards_that_are_new_or_changed() {
    let s = server();
    let etag = s.put_directly("people", "ada.vcf", &card("ada", "Ada Lovelace")).unwrap();
    s.put_directly("people", "grace.vcf", &card("grace", "Grace Hopper")).unwrap();
    let href = format!("{}ada.vcf", s.collection_url("people"));
    // Known without a token (as after a read that stopped short): only Grace is fetched.
    let known = DavAskCollection { href: s.collection_url("people"), known: vec![DavKnown { href, etag }], contacts: true, ..Default::default() };
    let out = read(&s, &ask(false, false, vec![known]));
    let people = &out.collections[0];
    assert_eq!(names(people), vec!["grace.vcf"]);
    assert_eq!(people.members.as_ref().map(Vec::len), Some(2), "the listing still names both");
}
