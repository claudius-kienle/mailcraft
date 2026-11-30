// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Cards up to a contacts server (#209, CardDAV) against the strict stand-in of `mailcraft-dav`,
//! and against servers that lose answers, redirect or say to wait: every write conditional,
//! nothing sent that can't be matched, never sent on, and the server's word taken as it is.

use std::cell::{Cell, RefCell};

use mailcraft_dav::http::{HttpExchange, HttpRequest, HttpResponse, TransportError};
use mailcraft_dav::standin::StandIn;
use mailcraft_model::contact_sync::{ContactChangeKind, ContactOp, ContactResult, ContactsUpload};
use mailcraft_model::remote::RemoteContact;
use mailcraft_model::{DavAsk, DavAskCollection, DavCards};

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

fn book(name: &str) -> String {
    format!("{ORIGIN}/dav/card/owner/{name}/")
}

/// The request as the engine makes it: the contacts home, and the address books held here.
fn ask() -> DavAsk {
    DavAsk {
        account: 7,
        email: USER.into(),
        username: USER.into(),
        contact_homes: vec![format!("{ORIGIN}/dav/card/owner/")],
        collections: ["people", "directory"].iter().map(|b| DavAskCollection { href: book(b), contacts: true, ..Default::default() }).collect(),
        ..Default::default()
    }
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

/// Ops with their cards and, for a new contact, the name it goes under.
fn cards(ops: Vec<(ContactOp, String, &str)>) -> DavCards {
    let mut out = DavCards { upload: ContactsUpload { account: 7, email: USER.into(), ops: Vec::new() }, ..Default::default() };
    for (op, card, name) in ops {
        out.upload.ops.push(op);
        out.cards.push(card);
        out.names.push(name.into());
    }
    out
}

/// Puts `c` up through `x` with the test's password, and says which origins were asked for one.
fn push_through(x: &dyn HttpExchange, c: &DavCards, password: Option<&'static str>) -> (DavCardsSent, Vec<String>) {
    let asked = RefCell::new(Vec::new());
    let lookup = |origin: &str| {
        asked.borrow_mut().push(origin.to_string());
        password.map(str::to_string)
    };
    let out = push_cards(&ask(), c, &lookup, x, NOW, &Limits::default());
    (out, asked.into_inner())
}

/// The same against the stand-in, held to the RFCs.
fn push(s: &StandIn, c: &DavCards) -> DavCardsSent {
    let (out, asked) = push_through(s, c, Some(PASSWORD));
    assert!(s.violations().is_empty(), "{:?}", s.violations());
    assert!(asked.iter().all(|o| o == ORIGIN), "a password only for the contacts home's origin: {asked:?}");
    out
}

fn results(out: &DavCardsSent) -> Vec<(ContactResult, u16)> {
    out.uploaded.outcomes.iter().map(|o| (o.result, o.status)).collect()
}

#[test]
fn a_new_card_is_put_under_its_name_where_nothing_is_and_comes_back_named_with_its_etag() {
    let s = server();
    let made = card("grace-own-uid", "Grace Hopper");
    let out = push(&s, &cards(vec![(op(ContactChangeKind::Create, &book("people"), "", ""), made.clone(), "mailcraft-0123456789abcdef-4")]));
    let outcome = &out.uploaded.outcomes[0];
    assert_eq!((outcome.result, outcome.status), (ContactResult::Done, 201));
    assert_eq!(outcome.remote, format!("{}mailcraft-0123456789abcdef-4.vcf", book("people")), "MailCraft's name, not the card's UID");
    assert_eq!(Some(outcome.change_key.clone()), s.etag_of("people", "mailcraft-0123456789abcdef-4.vcf"));
    assert_eq!(s.body_of("people", "mailcraft-0123456789abcdef-4.vcf"), Some(made.clone()));
    assert_eq!(out.cards, vec![made], "the card the server took, for the engine to keep");
    assert_eq!(s.writes(), 1);
}

#[test]
fn a_change_goes_on_its_etag_and_one_the_server_changed_since_is_refused_and_left_as_the_server_has_it() {
    let s = server();
    let etag = s.put_directly("people", "ada.vcf", &card("ada", "Ada Lovelace")).unwrap();
    let href = format!("{}ada.vcf", book("people"));
    let newer = card("ada", "Augusta Ada King");
    let out = push(&s, &cards(vec![(op(ContactChangeKind::Change, &book("people"), &href, &etag), newer.clone(), "")]));
    assert_eq!(results(&out), vec![(ContactResult::Done, 204)]);
    assert_eq!(Some(out.uploaded.outcomes[0].change_key.clone()), s.etag_of("people", "ada.vcf"));
    assert_eq!(s.body_of("people", "ada.vcf"), Some(newer.clone()));
    // The old ETag again: what the server has now is never written over.
    let out = push(&s, &cards(vec![(op(ContactChangeKind::Change, &book("people"), &href, &etag), card("ada", "Mallory"), "")]));
    assert_eq!(results(&out), vec![(ContactResult::Refused, 412)]);
    assert_eq!(s.body_of("people", "ada.vcf"), Some(newer));
    assert_eq!(out.cards, vec![String::new()], "nothing to keep from a refusal");
}

#[test]
fn a_deletion_goes_on_its_etag_and_one_already_gone_is_gone() {
    let s = server();
    let etag = s.put_directly("people", "ada.vcf", &card("ada", "Ada Lovelace")).unwrap();
    let href = format!("{}ada.vcf", book("people"));
    let out = push(&s, &cards(vec![(op(ContactChangeKind::Delete, &book("people"), &href, &etag), String::new(), "")]));
    assert_eq!(results(&out), vec![(ContactResult::Done, 204)]);
    assert_eq!(s.count("people"), 0);
    let out = push(&s, &cards(vec![(op(ContactChangeKind::Delete, &book("people"), &href, &etag), String::new(), "")]));
    assert_eq!(out.uploaded.outcomes[0].result, ContactResult::Gone);
}

#[test]
fn a_card_already_under_its_name_is_taken_as_made_there_and_a_read_only_book_refuses() {
    let s = server();
    // (What an earlier try made, its answer lost.)
    let earlier = card("mailcraft-1", "Grace Hopper");
    s.put_directly("people", "mailcraft-1.vcf", &earlier).unwrap();
    let ops = vec![
        (op(ContactChangeKind::Create, &book("people"), "", ""), card("mailcraft-1", "Grace Hopper"), "mailcraft-1"),
        (op(ContactChangeKind::Create, &book("directory"), "", ""), card("tim", "Tim Berners-Lee"), "mailcraft-2"),
    ];
    let out = push(&s, &cards(ops));
    assert_eq!(results(&out), vec![(ContactResult::Done, 412), (ContactResult::Refused, 403)]);
    let made = &out.uploaded.outcomes[0];
    assert_eq!(
        (made.remote.as_str(), made.change_key.as_str()),
        (format!("{}mailcraft-1.vcf", book("people")).as_str(), ""),
        "its ETag comes with the next read"
    );
    assert_eq!(s.body_of("people", "mailcraft-1.vcf"), Some(earlier), "and nothing was written over");
    assert_eq!(s.writes(), 0);
}

#[test]
fn nothing_is_sent_that_cant_be_matched_or_isnt_one_of_the_accounts_address_books() {
    let s = server();
    let etag = s.put_directly("people", "ada.vcf", &card("ada", "Ada Lovelace")).unwrap();
    let href = format!("{}ada.vcf", book("people"));
    let ops = vec![
        // A change without its card, a change and a deletion without an ETag.
        (op(ContactChangeKind::Change, &book("people"), &href, &etag), String::new(), ""),
        (op(ContactChangeKind::Change, &book("people"), &href, ""), card("ada", "Augusta"), ""),
        (op(ContactChangeKind::Delete, &book("people"), &href, ""), String::new(), ""),
        // A new card without a plain name, or without a card.
        (op(ContactChangeKind::Create, &book("people"), "", ""), card("x", "X"), "../escape"),
        (op(ContactChangeKind::Create, &book("people"), "", ""), String::new(), "mailcraft-3"),
        // Another origin, a Microsoft host, and a book of the origin that isn't one of the account's.
        (op(ContactChangeKind::Create, "https://evil.example.net/dav/card/owner/people/", "", ""), card("eve", "Eve"), "mailcraft-4"),
        (op(ContactChangeKind::Create, "https://outlook.office365.com/dav/card/owner/people/", "", ""), card("ms", "MS"), "mailcraft-5"),
        (op(ContactChangeKind::Create, &book("someone-elses"), "", ""), card("sb", "Somebody"), "mailcraft-6"),
    ];
    let before = s.seen().len();
    let out = push(&s, &cards(ops));
    assert_eq!(out.uploaded.outcomes.len(), 8);
    assert!(
        out.uploaded.outcomes.iter().all(|o| o.result == ContactResult::Refused && o.status == 0 && !o.error.is_empty()),
        "{:?}",
        out.uploaded.outcomes
    );
    assert_eq!(s.seen().len(), before, "not one request");
    assert_eq!(s.body_of("people", "ada.vcf"), Some(card("ada", "Ada Lovelace")));
}

#[test]
fn a_refused_password_stops_the_run_and_the_rest_waits() {
    let s = server();
    let ops = vec![
        (op(ContactChangeKind::Create, &book("people"), "", ""), card("one", "One"), "mailcraft-1"),
        (op(ContactChangeKind::Create, &book("people"), "", ""), card("two", "Two"), "mailcraft-2"),
    ];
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

/// The stand-in, but the answer to a write that it took is lost on the way back.
struct Lost<'a> {
    inner: &'a StandIn,
    puts: Cell<usize>,
}

impl HttpExchange for Lost<'_> {
    fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let answer = self.inner.exchange(request);
        if request.method().as_str() == "PUT" {
            self.puts.set(self.puts.get() + 1);
            if answer.as_ref().is_ok_and(|a| a.status() < 300) {
                return Err(TransportError::Failed);
            }
        }
        answer
    }
}

#[test]
fn a_write_whose_answer_is_lost_is_not_sent_again_in_the_run_and_the_next_try_finds_it_made() {
    let s = server();
    let lost = Lost { inner: &s, puts: Cell::new(0) };
    let new = || cards(vec![(op(ContactChangeKind::Create, &book("people"), "", ""), card("mailcraft-9", "Grace"), "mailcraft-9")]);
    let (out, _) = push_through(&lost, &new(), Some(PASSWORD));
    assert_eq!(results(&out), vec![(ContactResult::Failed, 0)], "no answer: it may have gone");
    assert_eq!(lost.puts.get(), 2, "once without the password, once with it: never a third time");
    assert_eq!(s.count("people"), 1, "it did go");
    // The next try: the card under its name is the one that went.
    let out = push(&s, &new());
    assert_eq!(results(&out), vec![(ContactResult::Done, 412)]);
    assert_eq!(out.uploaded.outcomes[0].remote, format!("{}mailcraft-9.vcf", book("people")));
    assert_eq!(s.count("people"), 1, "made once");
}

/// A server whose answers are written by the test, with what it was sent.
struct Scripted {
    answer: Box<dyn Fn(&HttpRequest) -> HttpResponse>,
    seen: RefCell<Vec<String>>,
}

impl HttpExchange for Scripted {
    fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        self.seen.borrow_mut().push(format!("{} {}", request.method().as_str(), request.url()));
        Ok((self.answer)(request))
    }
}

fn scripted(answer: impl Fn(&HttpRequest) -> HttpResponse + 'static) -> Scripted {
    Scripted { answer: Box::new(answer), seen: RefCell::new(Vec::new()) }
}

fn two_new() -> DavCards {
    cards(vec![
        (op(ContactChangeKind::Create, &book("people"), "", ""), card("one", "One"), "mailcraft-1"),
        (op(ContactChangeKind::Create, &book("people"), "", ""), card("two", "Two"), "mailcraft-2"),
    ])
}

#[test]
fn a_write_the_server_redirects_is_never_sent_on() {
    let x = scripted(|_| HttpResponse::new(307, Vec::new()).with_field("location", "/dav/card/owner/elsewhere/mailcraft-1.vcf"));
    let (out, _) = push_through(&x, &two_new(), Some(PASSWORD));
    assert_eq!(results(&out), vec![(ContactResult::Refused, 307), (ContactResult::Refused, 307)]);
    assert!(x.seen.borrow().iter().all(|r| !r.contains("elsewhere")), "{:?}", x.seen.borrow());
}

#[test]
fn a_server_that_says_to_wait_took_nothing_and_the_rest_waits() {
    let x = scripted(|_| HttpResponse::new(503, Vec::new()).with_field("retry-after", "120"));
    let (out, _) = push_through(&x, &two_new(), Some(PASSWORD));
    assert_eq!(results(&out), vec![(ContactResult::Failed, 429)], "as a 429: nothing was taken, and the second wasn't tried");
    assert_eq!(out.uploaded.outcomes[0].retry_after, Some(120));
    assert_eq!(x.seen.borrow().len(), 1);
}

#[test]
fn a_run_stopped_before_anything_went_answers_nothing() {
    struct Untrusted;
    impl HttpExchange for Untrusted {
        fn exchange(&self, _: &HttpRequest) -> Result<HttpResponse, TransportError> {
            Err(TransportError::Certificate)
        }
    }
    let (out, _) = push_through(&Untrusted, &two_new(), Some(PASSWORD));
    assert!(out.uploaded.outcomes.is_empty() && !out.uploaded.token_refused, "both wait as they were: {:?}", out.uploaded.outcomes);
}
