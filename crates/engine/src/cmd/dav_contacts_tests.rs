// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Contacts down from a contacts server (#209, CardDAV): what is asked, what is taken in, and what
//! is never believed. The address book's counterpart of `dav_sync_tests`.

use mailcraft_model::contact_sync::ContactFolder;
use mailcraft_model::{DavAddressBook, DavCalendar, DavChange, DavDownload, DavListing, DavRead, DavReadState, Id};
use serde_json::{Value, json};

use crate::Session;

const HOME: &str = "https://dav.example.org/card/ada/";
const BOOK: &str = "https://dav.example.org/card/ada/people/";
const OTHER: &str = "https://dav.example.org/card/ada/team/";

fn session() -> (Session, Id) {
    let mut s = Session::empty();
    s.dav_enabled = true;
    s.clock.offset = Some(0);
    let id = s
        .run("account.add", &json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}, "outgoing": {"host": "smtp.example.org"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.run("account.davSet", &json!({"id": id, "contactHomes": [HOME]})).unwrap();
    (s, id)
}

fn card(uid: &str, name: &str, email: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nN:{name};;;;\r\nEMAIL;TYPE=work:{email}\r\nEND:VCARD\r\n")
}

fn change_in(book: &str, name: &str, etag: &str, raw: &str) -> DavChange {
    DavChange { href: format!("{book}{name}"), etag: etag.into(), raw: Some(raw.into()), gone: false }
}

fn change(name: &str, etag: &str, raw: &str) -> DavChange {
    change_in(BOOK, name, etag, raw)
}

fn gone(name: &str) -> DavChange {
    DavChange { href: format!("{BOOK}{name}"), gone: true, ..Default::default() }
}

fn book(href: &str, name: &str) -> DavAddressBook {
    DavAddressBook { href: href.into(), name: name.into(), read_only: false }
}

fn listing() -> DavListing {
    DavListing { address_books: vec![book(BOOK, "People")], books_complete: true, ..Default::default() }
}

/// A read of `href`: with `listed`, of a whole listing of it (what isn't among `changes` is gone),
/// else of changes alone.
fn read_of(href: &str, changes: Vec<DavChange>, listed: bool, complete: bool, token: &str) -> DavRead {
    let members = listed.then(|| changes.iter().filter(|c| !c.gone).map(|c| c.href.clone()).collect());
    DavRead {
        href: href.into(),
        state: DavReadState::Read,
        complete,
        sync_token: token.into(),
        ctag: if complete { "ctag-1".into() } else { String::new() },
        changes,
        members,
    }
}

fn read(changes: Vec<DavChange>, listed: bool, complete: bool, token: &str) -> DavRead {
    read_of(BOOK, changes, listed, complete, token)
}

fn apply(s: &mut Session, id: Id, listing: Option<DavListing>, reads: Vec<DavRead>) -> Value {
    let a = s.mailbox.account(id).unwrap();
    let server = a.dav.as_ref().unwrap().identity(&a.email);
    let generation = s.dav_generation.get(&id).copied().unwrap_or(0);
    let download =
        DavDownload { account: id, email: "ada@example.org".into(), server, generation, listing, collections: reads, ..Default::default() };
    s.run("sync.applyDav", &json!({"result": download})).unwrap()
}

/// The names of the account's contacts from its server, sorted.
fn names(s: &Session, id: Id) -> Vec<String> {
    let mut n: Vec<String> = s.mailbox.contacts.values().filter(|c| c.origin.account == id).map(|c| c.name()).collect();
    n.sort();
    n
}

fn folder_of<'a>(s: &'a Session, id: Id, href: &str) -> Option<&'a ContactFolder> {
    s.mailbox.contact_folders.iter().find(|f| f.account == id && f.remote == href)
}

#[test]
fn it_asks_for_the_contacts_homes_and_the_cards_it_holds() {
    let (mut s, id) = session();
    let ask = s.run("sync.davRequest", &json!({})).unwrap();
    assert_eq!(ask["ask"]["account"], id, "an account with contacts homes alone is asked about");
    assert_eq!(ask["ask"]["contactHomes"], json!([HOME]));
    assert_eq!(ask["ask"]["homes"], json!([]));
    assert_eq!(ask["ask"]["listHomes"], true, "nothing is known yet");
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net"))], true, true, "")]);
    let ask = s.run("sync.davRequest", &json!({})).unwrap();
    assert_eq!(ask["ask"]["listHomes"], false, "listed a moment ago");
    let asked = &ask["ask"]["collections"][0];
    assert_eq!(asked["href"], BOOK);
    assert_eq!(asked["contacts"], true, "the host fetches its cards as cards");
    assert_eq!(asked["known"], json!([{"href": format!("{BOOK}a.vcf"), "etag": "\"1\""}]));
    assert_eq!(asked["ctag"], "ctag-1");
}

#[test]
fn a_first_read_makes_a_read_only_contacts_folder_and_a_contact_for_each_card() {
    let (mut s, id) = session();
    let said = apply(
        &mut s,
        id,
        Some(listing()),
        vec![read(
            vec![
                change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net")),
                change("b.vcf", "\"2\"", &card("b", "Grace Hopper", "grace@example.net")),
            ],
            true,
            true,
            "tok-1",
        )],
    );
    assert_eq!((said["added"].clone(), said["addressBooks"].clone(), said["problem"].clone()), (json!(2), json!(1), json!("none")));
    let folder = folder_of(&s, id, BOOK).unwrap();
    assert_eq!((folder.name.as_str(), folder.writable), ("People", true), "the server lets the owner change it");
    assert_eq!(names(&s, id), vec!["Ada Lovelace", "Grace Hopper"]);
    let ada = s.mailbox.contacts.values().find(|c| c.name() == "Ada Lovelace").unwrap();
    assert_eq!((ada.origin.id.as_str(), ada.origin.change_key.as_str(), ada.folder), (format!("{BOOK}a.vcf").as_str(), "\"1\"", folder.id));
    assert_eq!(ada.primary_email(), Some("ada@example.net"));
    let state = s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections.iter().find(|c| c.href == BOOK).unwrap();
    assert!(state.contacts);
    assert_eq!((state.sync_token.as_str(), state.ctag.as_str(), state.read_only), ("tok-1", "ctag-1", false));
    // Taking the same in again changes nothing.
    let again =
        apply(&mut s, id, None, vec![read(vec![change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net"))], false, true, "tok-1")]);
    assert_eq!((again["added"].clone(), again["updated"].clone(), again["removed"].clone()), (json!(0), json!(0), json!(0)));
    assert!(s.mailbox.calendars.iter().all(|c| c.origin.account != id), "an address book is no calendar");
}

#[test]
fn a_delta_updates_and_removes_and_the_token_moves_with_it() {
    let (mut s, id) = session();
    apply(
        &mut s,
        id,
        Some(listing()),
        vec![read(
            vec![
                change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net")),
                change("b.vcf", "\"2\"", &card("b", "Grace Hopper", "grace@example.net")),
            ],
            true,
            true,
            "tok-1",
        )],
    );
    let said = apply(
        &mut s,
        id,
        None,
        vec![read(vec![change("a.vcf", "\"3\"", &card("a", "Ada King", "ada@example.net")), gone("b.vcf")], false, true, "tok-2")],
    );
    assert_eq!((said["updated"].clone(), said["removed"].clone()), (json!(1), json!(1)));
    assert_eq!(names(&s, id), vec!["Ada King"]);
    let ada = s.mailbox.contacts.values().find(|c| c.origin.account == id).unwrap();
    assert_eq!(ada.origin.change_key, "\"3\"");
    let state = s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections.iter().find(|c| c.href == BOOK).unwrap();
    assert_eq!(state.sync_token, "tok-2");
}

#[test]
fn a_contact_goes_only_on_the_servers_word() {
    let (mut s, id) = session();
    let both = vec![
        change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net")),
        change("b.vcf", "\"2\"", &card("b", "Grace Hopper", "grace@example.net")),
    ];
    apply(&mut s, id, Some(listing()), vec![read(both, true, true, "")]);
    // A read of changes alone that doesn't name a contact is no word that it went.
    apply(&mut s, id, None, vec![read(vec![change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net"))], false, false, "")]);
    assert_eq!(names(&s, id), vec!["Ada Lovelace", "Grace Hopper"]);
    // A whole listing that doesn't name it is.
    let said = apply(&mut s, id, None, vec![read(vec![change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net"))], true, true, "")]);
    assert_eq!(said["removed"], 1);
    assert_eq!(names(&s, id), vec!["Ada Lovelace"]);
}

#[test]
fn a_card_off_the_address_book_cut_short_or_not_one_is_never_taken_in_and_changes_nothing() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net"))], true, true, "")]);
    let two = format!("{}{}", card("x", "Xavier", "x@example.net"), card("y", "Yolanda", "y@example.net"));
    let cut = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ada Imposter\r\n";
    let said = apply(
        &mut s,
        id,
        None,
        vec![read(
            vec![
                // Another address book's, another origin's, and a way out of this one: none is this one's.
                change_in(OTHER, "e.vcf", "\"9\"", &card("e", "Eve", "eve@example.net")),
                change_in("https://evil.example.net/card/ada/people/", "f.vcf", "\"9\"", &card("f", "Mallory", "m@example.net")),
                change("../team/g.vcf", "\"9\"", &card("g", "Trudy", "t@example.net")),
                // A document cut short, two cards in one resource, and an error page.
                change("a.vcf", "\"2\"", cut),
                change("two.vcf", "\"3\"", &two),
                change("page.vcf", "\"4\"", "<html>Service unavailable</html>"),
            ],
            false,
            false,
            "",
        )],
    );
    assert_eq!(said["added"], 0);
    assert_eq!(said["skipped"], 6);
    assert_eq!(names(&s, id), vec!["Ada Lovelace"], "the card here stays as it was");
    let ada = s.mailbox.contacts.values().find(|c| c.origin.account == id).unwrap();
    assert_eq!(ada.origin.change_key, "\"1\"");
    // What could not be read is named in the next ask, so that it is not fetched at every run.
    let ask = s.run("sync.davRequest", &json!({})).unwrap();
    let known: Vec<String> =
        ask["ask"]["collections"][0]["known"].as_array().unwrap().iter().map(|k| k["href"].as_str().unwrap().to_string()).collect();
    for name in ["a.vcf", "two.vcf", "page.vcf"] {
        assert!(known.contains(&format!("{BOOK}{name}")), "{name} in {known:?}");
    }
}

#[test]
fn a_card_with_nothing_to_show_is_named_so_that_it_is_not_fetched_again() {
    let (mut s, id) = session();
    let empty = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:empty\r\nEND:VCARD\r\n";
    apply(&mut s, id, Some(listing()), vec![read(vec![change("empty.vcf", "\"1\"", empty)], true, true, "")]);
    assert!(names(&s, id).is_empty());
    let ask = s.run("sync.davRequest", &json!({})).unwrap();
    assert_eq!(ask["ask"]["collections"][0]["known"], json!([{"href": format!("{BOOK}empty.vcf"), "etag": "\"1\""}]));
}

#[test]
fn an_address_book_the_server_stops_listing_goes_with_its_contacts_but_only_from_a_whole_listing() {
    let (mut s, id) = session();
    let two = DavListing { address_books: vec![book(BOOK, "People"), book(OTHER, "Team")], books_complete: true, ..Default::default() };
    apply(
        &mut s,
        id,
        Some(two),
        vec![
            read(vec![change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net"))], true, true, ""),
            read_of(OTHER, vec![change_in(OTHER, "t.vcf", "\"1\"", &card("t", "Tim Berners-Lee", "tim@example.net"))], true, true, ""),
        ],
    );
    assert_eq!(names(&s, id), vec!["Ada Lovelace", "Tim Berners-Lee"]);
    // A listing that didn't go to its end says nothing of the one it leaves out.
    apply(&mut s, id, Some(DavListing { address_books: vec![book(BOOK, "People")], books_complete: false, ..Default::default() }), vec![]);
    assert!(folder_of(&s, id, OTHER).is_some());
    // A whole one does.
    let said = apply(&mut s, id, Some(listing()), vec![]);
    assert_eq!(said["addressBooks"], 1);
    assert!(folder_of(&s, id, OTHER).is_none());
    assert_eq!(names(&s, id), vec!["Ada Lovelace"]);
    assert!(s.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections.iter().all(|c| c.href != OTHER));
}

#[test]
fn a_renamed_address_book_renames_its_folder() {
    let (mut s, id) = session();
    apply(&mut s, id, Some(listing()), vec![]);
    apply(&mut s, id, Some(DavListing { address_books: vec![book(BOOK, "Friends\u{202e}")], books_complete: true, ..Default::default() }), vec![]);
    assert_eq!(folder_of(&s, id, BOOK).unwrap().name, "Friends", "without its format characters");
}

#[test]
fn putting_the_server_away_takes_its_address_books_and_leaves_every_other_contact() {
    let (mut s, id) = session();
    let mine = s.run("people.new", &json!({"first": "Charles", "last": "Babbage"})).unwrap()["id"].as_u64().unwrap();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net"))], true, true, "")]);
    assert_eq!(names(&s, id), vec!["Ada Lovelace"]);
    s.run("account.davOff", &json!({"id": id})).unwrap();
    assert!(names(&s, id).is_empty());
    assert!(folder_of(&s, id, BOOK).is_none());
    assert!(s.mailbox.contact(mine).is_some(), "a contact of this computer's stays");
    // And another server is another place: what the old one gave goes the same way.
    s.run("account.davSet", &json!({"id": id, "contactHomes": [HOME]})).unwrap();
    apply(&mut s, id, Some(listing()), vec![read(vec![change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net"))], true, true, "")]);
    s.run("account.davSet", &json!({"id": id, "contactHomes": ["https://other.example.org/card/ada/"]})).unwrap();
    assert!(names(&s, id).is_empty());
    assert!(folder_of(&s, id, BOOK).is_none());
}

#[test]
fn a_calendar_and_an_address_book_come_in_one_download_and_neither_is_taken_for_the_other() {
    let (mut s, id) = session();
    s.run("account.davSet", &json!({"id": id, "calendarHomes": ["https://dav.example.org/cal/ada/"]})).unwrap();
    let calendar = "https://dav.example.org/cal/ada/work/";
    let event = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e\r\nDTSTART:20261202T100000Z\r\nDTEND:20261202T110000Z\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let both = DavListing {
        calendars: vec![DavCalendar { href: calendar.into(), name: "Work".into(), ..Default::default() }],
        complete: true,
        address_books: vec![book(BOOK, "People")],
        books_complete: true,
        ..Default::default()
    };
    let said = apply(
        &mut s,
        id,
        Some(both),
        vec![
            read_of(
                calendar,
                vec![DavChange { href: format!("{calendar}e.ics"), etag: "\"1\"".into(), raw: Some(event.into()), gone: false }],
                true,
                true,
                "",
            ),
            read(vec![change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net"))], true, true, ""),
        ],
    );
    assert_eq!((said["added"].clone(), said["calendars"].clone(), said["addressBooks"].clone()), (json!(2), json!(1), json!(1)));
    assert_eq!(names(&s, id), vec!["Ada Lovelace"]);
    assert_eq!(s.mailbox.events.values().filter(|e| e.origin.account == id).count(), 1);
    // A listing whose contacts homes went to their end and calendar homes didn't removes no calendar.
    apply(
        &mut s,
        id,
        Some(DavListing { address_books: vec![book(BOOK, "People")], books_complete: true, complete: false, ..Default::default() }),
        vec![],
    );
    assert_eq!(s.mailbox.calendars.iter().filter(|c| c.origin.account == id).count(), 1);
    // Nor the other way round.
    let calendars_only = DavListing {
        calendars: vec![DavCalendar { href: calendar.into(), name: "Work".into(), ..Default::default() }],
        complete: true,
        ..Default::default()
    };
    apply(&mut s, id, Some(calendars_only), vec![]);
    assert!(folder_of(&s, id, BOOK).is_some());
    assert_eq!(names(&s, id), vec!["Ada Lovelace"]);
}

#[test]
fn a_contact_of_an_address_book_the_server_keeps_read_only_cannot_be_changed_or_deleted_here() {
    let (mut s, id) = session();
    let read_only =
        DavListing { address_books: vec![DavAddressBook { read_only: true, ..book(BOOK, "People") }], books_complete: true, ..Default::default() };
    apply(&mut s, id, Some(read_only), vec![read(vec![change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net"))], true, true, "")]);
    let ada = s.mailbox.contacts.values().find(|c| c.origin.account == id).unwrap().id;
    assert!(s.run("people.delete", &json!({"id": ada})).is_err());
    assert!(s.run("people.edit", &json!({"id": ada, "first": "Augusta"})).is_err());
    assert_eq!(names(&s, id), vec!["Ada Lovelace"]);
    assert!(s.mailbox.contact_changes.is_empty(), "nothing waits to go up");
}

#[test]
fn a_read_made_under_other_contacts_homes_is_not_taken_in() {
    let (mut s, id) = session();
    let a = s.mailbox.account(id).unwrap();
    let before = a.dav.as_ref().unwrap().identity(&a.email);
    s.run("account.davSet", &json!({"id": id, "contactHomes": ["https://dav.example.org/card/ada2/"]})).unwrap();
    let download = DavDownload {
        account: id,
        email: "ada@example.org".into(),
        server: before,
        listing: Some(listing()),
        collections: vec![read(vec![change("a.vcf", "\"1\"", &card("a", "Ada Lovelace", "ada@example.net"))], true, true, "")],
        ..Default::default()
    };
    assert!(s.run("sync.applyDav", &json!({"result": download})).is_err());
    assert!(names(&s, id).is_empty());
}
