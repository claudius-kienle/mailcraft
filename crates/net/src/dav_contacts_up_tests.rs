// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Cards up to a contacts server (#209, CardDAV) against the strict stand-in of `mailcraft-dav`:
//! every write conditional, nothing sent that can't be matched, and the server's word taken as it
//! is.

use std::cell::RefCell;

use mailcraft_dav::standin::StandIn;
use mailcraft_model::contact_sync::{ContactChangeKind, ContactOp, ContactResult, ContactsUpload};
use mailcraft_model::remote::RemoteContact;
use mailcraft_model::{DavAsk, DavCards};

use super::*;

const ORIGIN: &str = "https://dav.example.org";
const USER: &str = "owner@example.org";
const PASSWORD: &str = "test-only-not-a-secret";
const NOW: i64 = 1_791_993_600;

fn card(uid: &str, name: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nEND:VCARD\r\n")
}

fn server() -> StandIn {
    let s = StandIn::new(ORIGIN, USER, PASSWORD).unwrap();
    s.add_address_book("people", "People", false);
    s.add_address_book("directory", "Directory", true);
    s
}

fn ask() -> DavAsk {
    DavAsk { account: 7, email: USER.into(), username: USER.into(), contact_homes: vec![format!("{ORIGIN}/dav/card/owner/")], ..Default::default() }
}

fn op(kind: ContactChangeKind, folder: &str, remote: &str, etag: &str) -> ContactOp {
    ContactOp {
        kind,
        contact: 1,
        remote: remote.into(),
        folder: folder.into(),
        values: RemoteContact { id: remote.into(), change_key: etag.into(), ..Default::default() },
        ..Default::default()
    }
}

fn cards(ops: Vec<(ContactOp, String)>) -> DavCards {
    let (ops, cards): (Vec<ContactOp>, Vec<String>) = ops.into_iter().unzip();
    DavCards { upload: ContactsUpload { account: 7, email: USER.into(), ops }, cards }
}

/// Puts `c` up, with the test's password, and holds the stand-in to the RFCs.
fn push(s: &StandIn, c: &DavCards, password: Option<&'static str>) -> (DavCardsSent, Vec<String>) {
    let asked = RefCell::new(Vec::new());
    let lookup = |origin: &str| {
        asked.borrow_mut().push(origin.to_string());
        password.map(str::to_string)
    };
    let out = push_cards(&ask(), c, &lookup, s, NOW, &Limits::default());
    assert!(s.violations().is_empty(), "{:?}", s.violations());
    let asked = asked.into_inner();
    (out, asked)
}

#[test]
fn a_new_card_is_put_where_nothing_is_under_its_uid_and_comes_back_named_with_its_etag() {
    let s = server();
    let book = s.collection_url("people");
    let made = card("mailcraft-0123456789abcdef-4", "Grace Hopper");
    let (out, asked) = push(&s, &cards(vec![(op(ContactChangeKind::Create, &book, "", ""), made.clone())]), Some(PASSWORD));
    let outcome = &out.uploaded.outcomes[0];
    assert_eq!((outcome.result, outcome.status), (ContactResult::Done, 201));
    assert_eq!(outcome.remote, format!("{book}mailcraft-0123456789abcdef-4.vcf"));
    assert_eq!(Some(outcome.change_key.clone()), s.etag_of("people", "mailcraft-0123456789abcdef-4.vcf"));
    assert_eq!(s.body_of("people", "mailcraft-0123456789abcdef-4.vcf"), Some(made.clone()));
    assert_eq!(out.cards, vec![made], "the card the server took, for the engine to keep");
    assert!(asked.iter().all(|o| o == ORIGIN) && !asked.is_empty(), "the password only for the origin that challenged");
    assert_eq!(s.writes(), 1);
}

#[test]
fn a_change_goes_on_its_etag_and_one_the_server_changed_since_is_refused_and_left_as_the_server_has_it() {
    let s = server();
    let book = s.collection_url("people");
    let etag = s.put_directly("people", "ada.vcf", &card("ada", "Ada Lovelace")).unwrap();
    let href = format!("{book}ada.vcf");
    let newer = card("ada", "Augusta Ada King");
    let (out, _) = push(&s, &cards(vec![(op(ContactChangeKind::Change, &book, &href, &etag), newer.clone())]), Some(PASSWORD));
    let outcome = &out.uploaded.outcomes[0];
    assert_eq!((outcome.result, outcome.status), (ContactResult::Done, 204));
    assert_eq!(Some(outcome.change_key.clone()), s.etag_of("people", "ada.vcf"));
    assert_eq!(s.body_of("people", "ada.vcf"), Some(newer.clone()));
    // The old ETag again: somebody else's change (ours, here) is never written over.
    let (out, _) = push(&s, &cards(vec![(op(ContactChangeKind::Change, &book, &href, &etag), card("ada", "Mallory"))]), Some(PASSWORD));
    assert_eq!((out.uploaded.outcomes[0].result, out.uploaded.outcomes[0].status), (ContactResult::Refused, 412));
    assert_eq!(s.body_of("people", "ada.vcf"), Some(newer));
    assert_eq!(out.cards, vec![String::new()], "nothing to keep from a refusal");
}

#[test]
fn a_deletion_goes_on_its_etag_and_one_already_gone_is_gone() {
    let s = server();
    let book = s.collection_url("people");
    let etag = s.put_directly("people", "ada.vcf", &card("ada", "Ada Lovelace")).unwrap();
    let href = format!("{book}ada.vcf");
    let (out, _) = push(&s, &cards(vec![(op(ContactChangeKind::Delete, &book, &href, &etag), String::new())]), Some(PASSWORD));
    assert_eq!(out.uploaded.outcomes[0].result, ContactResult::Done);
    assert_eq!(s.count("people"), 0);
    let (out, _) = push(&s, &cards(vec![(op(ContactChangeKind::Delete, &book, &href, &etag), String::new())]), Some(PASSWORD));
    assert_eq!(out.uploaded.outcomes[0].result, ContactResult::Gone);
}

#[test]
fn a_card_over_one_of_the_same_name_and_one_for_a_read_only_book_are_refused() {
    let s = server();
    s.put_directly("people", "grace.vcf", &card("grace", "Grace Hopper")).unwrap();
    let ops = vec![
        (op(ContactChangeKind::Create, &s.collection_url("people"), "", ""), card("grace", "Another Grace")),
        (op(ContactChangeKind::Create, &s.collection_url("directory"), "", ""), card("tim", "Tim Berners-Lee")),
    ];
    let (out, _) = push(&s, &cards(ops), Some(PASSWORD));
    let results: Vec<(ContactResult, u16)> = out.uploaded.outcomes.iter().map(|o| (o.result, o.status)).collect();
    assert_eq!(results, vec![(ContactResult::Refused, 412), (ContactResult::Refused, 403)]);
    assert_eq!(s.body_of("people", "grace.vcf"), Some(card("grace", "Grace Hopper")));
    assert_eq!(s.writes(), 0);
}

#[test]
fn nothing_is_sent_for_a_change_without_its_card_or_etag_nor_to_a_book_off_the_contacts_homes() {
    let s = server();
    let book = s.collection_url("people");
    let etag = s.put_directly("people", "ada.vcf", &card("ada", "Ada Lovelace")).unwrap();
    let href = format!("{book}ada.vcf");
    let ops = vec![
        (op(ContactChangeKind::Change, &book, &href, &etag), String::new()),
        (op(ContactChangeKind::Change, &book, &href, ""), card("ada", "Augusta")),
        (op(ContactChangeKind::Delete, &book, &href, ""), String::new()),
        (op(ContactChangeKind::Create, "https://evil.example.net/dav/card/owner/people/", "", ""), card("eve", "Eve")),
        (op(ContactChangeKind::Create, &book, "", ""), "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:../escape\r\nEND:VCARD\r\n".to_string()),
    ];
    let before = s.seen().len();
    let (out, _) = push(&s, &cards(ops), Some(PASSWORD));
    assert!(
        out.uploaded.outcomes.iter().all(|o| o.result == ContactResult::Refused && o.status == 0 && !o.error.is_empty()),
        "{:?}",
        out.uploaded.outcomes
    );
    assert_eq!(out.uploaded.outcomes.len(), 5);
    assert_eq!(s.seen().len(), before, "not one request");
    assert_eq!(s.body_of("people", "ada.vcf"), Some(card("ada", "Ada Lovelace")));
}

#[test]
fn a_refused_password_stops_the_run_and_the_rest_waits() {
    let s = server();
    let book = s.collection_url("people");
    let ops =
        vec![(op(ContactChangeKind::Create, &book, "", ""), card("one", "One")), (op(ContactChangeKind::Create, &book, "", ""), card("two", "Two"))];
    let asked = RefCell::new(0usize);
    let lookup = |_: &str| {
        *asked.borrow_mut() += 1;
        Some("wrong".to_string())
    };
    let out = push_cards(&ask(), &cards(ops), &lookup, &s, NOW, &Limits::default());
    assert!(out.uploaded.token_refused);
    assert!(out.uploaded.outcomes.is_empty(), "neither was answered: both wait");
    assert_eq!(*asked.borrow(), 1, "asked once, never tried again (a lockout)");
    assert_eq!(s.writes(), 0);
}
