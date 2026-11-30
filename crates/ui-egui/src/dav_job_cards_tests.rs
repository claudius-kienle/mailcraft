// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Changes to contacts of a CardDAV address book going up by themselves (#209): they ride in the
//! account's next job, before its read, and what the server made of them is taken in.

use std::sync::{Arc, Mutex};

use mailcraft_engine::Session;
use mailcraft_model::contact_sync::{ContactOutcome, ContactResult, ContactsUploaded};
use mailcraft_model::{DavAddressBook, DavCards, DavCardsSent, DavChange, DavDownload, DavListing, DavRead, DavReadState, Id};
use serde_json::json;

use crate::{DavDone, DavJob, MailApp, Services};

const NOW: i64 = 1_791_993_600;
const HOME: &str = "https://dav.example.org/card/ada/";
const BOOK: &str = "https://dav.example.org/card/ada/people/";

fn card(first: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:ada-1\r\nFN:{first} Lovelace\r\nN:Lovelace;{first};;;\r\nX-OTHER-APP:kept\r\nEND:VCARD\r\n")
}

/// What the stand-in host is told and answers: each job's cards, and the answer it gives them.
type Jobs = Arc<Mutex<Vec<Option<DavCards>>>>;

fn app(name: &str, answer: fn(&DavCards) -> DavCardsSent) -> (MailApp, Id, Jobs) {
    let session = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0);
    let mut a = MailApp::new(session, Services::default());
    a.autosave = false;
    a.session.dav_enabled = true;
    let dir = std::env::temp_dir().join(format!("mc-dav-job-cards-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    a.session.path = Some(dir.join("mailbox.mailcraft"));
    let id = a.execute("account.add", json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}})).unwrap()["id"].as_u64().unwrap();
    a.execute("account.davSet", json!({"id": id, "contactHomes": [HOME]})).unwrap();
    a.passwords.insert(id, "mail".into());
    let jobs: Jobs = Arc::default();
    let seen = jobs.clone();
    a.services.dav = Some(Box::new(move |job: DavJob| {
        let first = seen.lock().unwrap().is_empty();
        seen.lock().unwrap().push(job.cards.clone());
        let (send, receive) = std::sync::mpsc::channel();
        let listing = DavListing {
            address_books: vec![DavAddressBook { href: BOOK.into(), name: "People".into(), read_only: false }],
            books_complete: true,
            ..Default::default()
        };
        // The first job reads Ada down; the next ones change nothing but answer the cards.
        let reads = if first {
            let ada = DavChange { href: format!("{BOOK}ada.vcf"), etag: "\"1\"".into(), raw: Some(card("Ada")), gone: false };
            vec![DavRead {
                href: BOOK.into(),
                state: DavReadState::Read,
                complete: true,
                members: Some(vec![ada.href.clone()]),
                changes: vec![ada],
                ..Default::default()
            }]
        } else {
            vec![DavRead { href: BOOK.into(), state: DavReadState::Unchanged, ..Default::default() }]
        };
        let download = DavDownload {
            account: job.ask.account,
            email: job.ask.email.clone(),
            server: job.ask.server.clone(),
            listing: Some(listing),
            collections: reads,
            ..Default::default()
        };
        send.send(DavDone { download, sent: job.cards.as_ref().map(answer) }).unwrap();
        receive
    }));
    a.dav_tick();
    a.dav_tick();
    (a, id, jobs)
}

fn answered(cards: &DavCards, result: ContactResult, status: u16, etag: &str, error: &str) -> DavCardsSent {
    let outcomes: Vec<ContactOutcome> = cards
        .upload
        .ops
        .iter()
        .map(|op| ContactOutcome { op: op.clone(), result, status, change_key: etag.into(), error: error.into(), ..Default::default() })
        .collect();
    let kept = if result == ContactResult::Done { cards.cards.clone() } else { vec![String::new(); outcomes.len()] };
    DavCardsSent {
        uploaded: ContactsUploaded { account: cards.upload.account, email: cards.upload.email.clone(), outcomes, token_refused: false },
        cards: kept,
    }
}

fn ada(a: &MailApp, id: Id) -> Id {
    a.session.mailbox.contacts.values().find(|c| c.origin.account == id).unwrap().id
}

fn next_job(a: &mut MailApp) {
    a.dav.next = 0.0;
    a.dav_tick();
    a.dav_tick();
}

#[test]
fn a_change_rides_in_the_next_job_before_its_read_and_the_servers_answer_is_taken_in() {
    let (mut a, id, jobs) = app("done", |cards| answered(cards, ContactResult::Done, 204, "\"2\"", ""));
    assert_eq!(jobs.lock().unwrap().as_slice(), &[None], "nothing waited the first time");
    let contact = ada(&a, id);
    a.execute("people.edit", json!({"id": contact, "first": "Augusta"})).unwrap();
    next_job(&mut a);
    let jobs = jobs.lock().unwrap();
    let sent = jobs.get(1).cloned().flatten().expect("the change went with the job");
    assert_eq!(sent.upload.ops.len(), 1);
    assert!(sent.cards[0].contains("N:Lovelace;Augusta;;;") && sent.cards[0].contains("X-OTHER-APP:kept"), "{}", sent.cards[0]);
    assert!(a.session.mailbox.contact_changes.is_empty(), "taken in: nothing waits");
    assert_eq!(a.session.mailbox.contact(contact).unwrap().origin.change_key, "\"2\"");
}

#[test]
fn a_change_the_server_refused_is_put_back_and_the_owner_is_told_once() {
    let (mut a, id, _) =
        app("refused", |cards| answered(cards, ContactResult::Refused, 412, "", "it was changed on the server since: the server's copy is kept"));
    let contact = ada(&a, id);
    a.execute("people.edit", json!({"id": contact, "first": "Augusta"})).unwrap();
    next_job(&mut a);
    assert_eq!(a.session.mailbox.contact(contact).unwrap().first, "Ada");
    assert!(a.session.mailbox.contact_changes.is_empty());
    let said = a.status_msg.as_ref().map(|(text, _)| text.clone()).unwrap_or_default();
    assert!(said.contains("Augusta") || said.contains("Ada"), "the owner is told, naming the contact: {said:?}");
    assert!(!said.contains("dav.example.org"), "and nothing of the server: {said:?}");
}
