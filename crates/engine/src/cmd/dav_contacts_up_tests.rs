// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Contacts up to a contacts server (#209, CardDAV): what goes up for a change made here, the card
//! it puts, and what is made of the server's answers.

use mailcraft_model::{DavAddressBook, DavChange, DavDownload, DavListing, DavRead, DavReadState, Id};
use serde_json::{Value, json};

use crate::Session;

const HOME: &str = "https://dav.example.org/card/ada/";
const BOOK: &str = "https://dav.example.org/card/ada/people/";
const DIRECTORY: &str = "https://dav.example.org/card/ada/directory/";

/// A card as another program wrote it: a photo and a property of its own that MailCraft doesn't
/// show, and folded lines.
fn card(first: &str, etc: &str) -> String {
    format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:ada-1\r\nFN:{first} Lovelace\r\nN:Lovelace;{first};;;\r\nEMAIL;TYPE=work:ada@example.net\r\nX-OTHER-APP:kept as it\r\n  is, folded\r\nPHOTO;ENCODING=b;TYPE=JPEG:/9j/4AAQSkZJRg==\r\n{etc}END:VCARD\r\n"
    )
}

struct Fixture {
    s: Session,
    id: Id,
    file: std::path::PathBuf,
}

/// An account with a contacts home, a mailbox file (so that cards are kept) and Ada read down from
/// a writable address book, with a read-only one beside it.
fn fixture(name: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("mc-dav-up-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mailbox.mailcraft");
    let mut s = Session::empty();
    s.dav_enabled = true;
    s.clock.offset = Some(0);
    s.path = Some(file.clone());
    let id = s
        .run("account.add", &json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}, "outgoing": {"host": "smtp.example.org"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.run("account.davSet", &json!({"id": id, "contactHomes": [HOME]})).unwrap();
    let mut f = Fixture { s, id, file };
    let listing = DavListing {
        address_books: vec![
            DavAddressBook { href: BOOK.into(), name: "People".into(), read_only: false },
            DavAddressBook { href: DIRECTORY.into(), name: "Directory".into(), read_only: true },
        ],
        books_complete: true,
        ..Default::default()
    };
    let ada = DavChange { href: format!("{BOOK}ada.vcf"), etag: "\"1\"".into(), raw: Some(card("Ada", "")), gone: false };
    let read = DavRead {
        href: BOOK.into(),
        state: DavReadState::Read,
        complete: true,
        members: Some(vec![ada.href.clone()]),
        changes: vec![ada],
        ..Default::default()
    };
    f.apply(Some(listing), vec![read]);
    f
}

impl Fixture {
    fn apply(&mut self, listing: Option<DavListing>, reads: Vec<DavRead>) -> Value {
        let a = self.s.mailbox.account(self.id).unwrap();
        let server = a.dav.as_ref().unwrap().identity(&a.email);
        let download = DavDownload { account: self.id, email: "ada@example.org".into(), server, listing, collections: reads, ..Default::default() };
        self.s.run("sync.applyDav", &json!({"result": download})).unwrap()
    }
    fn folder(&self, href: &str) -> Id {
        self.s.mailbox.contact_folders.iter().find(|f| f.account == self.id && f.remote == href).unwrap().id
    }
    fn ada(&self) -> Id {
        self.s.mailbox.contacts.values().find(|c| c.origin.account == self.id && c.origin.id.ends_with("ada.vcf")).unwrap().id
    }
    fn up(&mut self) -> Value {
        self.s.run("sync.contactChanges", &json!({"account": self.id, "dav": true})).unwrap()
    }
    fn kept(&self, href: &str) -> Option<String> {
        crate::dav_raw::read(&self.file, self.id, href)
    }
}

#[test]
fn an_address_book_the_owner_may_change_is_a_writable_folder_and_one_the_server_keeps_is_read_only() {
    let f = fixture("writable");
    let writable = |href: &str| f.s.mailbox.contact_folders.iter().find(|x| x.remote == href).unwrap().writable;
    assert!(writable(BOOK));
    assert!(!writable(DIRECTORY));
    assert_eq!(f.kept(&format!("{BOOK}ada.vcf")).as_deref(), Some(card("Ada", "").as_str()), "the server's own card, kept as it came");
}

#[test]
fn a_change_is_written_into_the_servers_own_card_keeping_what_mailcraft_does_not_show() {
    let mut f = fixture("change");
    let ada = f.ada();
    f.s.run("people.edit", &json!({"id": ada, "first": "Augusta"})).unwrap();
    let up = f.up();
    let op = &up["ops"][0];
    assert_eq!((op["kind"].clone(), op["remote"].clone(), op["folder"].clone()), (json!("change"), json!(format!("{BOOK}ada.vcf")), json!(BOOK)));
    assert_eq!(op["values"]["changeKey"], "\"1\"", "If-Match: the version the change was made on");
    let sent = up["cards"][0].as_str().unwrap();
    assert!(sent.contains("N:Lovelace;Augusta;;;"), "{sent}");
    for kept in [
        "UID:ada-1\r\n",
        "X-OTHER-APP:kept as it\r\n  is, folded\r\n",
        "PHOTO;ENCODING=b;TYPE=JPEG:/9j/4AAQSkZJRg==\r\n",
        "EMAIL;TYPE=work:ada@example.net\r\n",
    ] {
        assert!(sent.contains(kept), "{kept:?} kept byte for byte in {sent}");
    }
    // Another server's host (the account's JMAP server, say) is never handed it.
    let other = f.s.run("sync.contactChanges", &json!({"account": f.id})).unwrap();
    assert_eq!(other["ops"], json!([]));
}

#[test]
fn a_new_contact_in_an_address_book_goes_up_as_a_card_of_its_own_under_a_uid_that_stays_the_same() {
    let mut f = fixture("create");
    let book = f.folder(BOOK);
    f.s.run("people.new", &json!({"first": "Grace", "last": "Hopper", "email": "grace@example.net", "folder": book})).unwrap();
    let up = f.up();
    let op = &up["ops"][0];
    assert_eq!((op["kind"].clone(), op["folder"].clone(), op["remote"].clone()), (json!("create"), json!(BOOK), Value::Null));
    let made = up["cards"][0].as_str().unwrap().to_string();
    assert!(made.starts_with("BEGIN:VCARD") && made.contains("FN:Grace Hopper") && made.contains("grace@example.net"), "{made}");
    let uid = made.lines().find(|l| l.starts_with("UID:")).unwrap().to_string();
    let name = up["names"][0].as_str().unwrap().to_string();
    assert!(name.starts_with("mailcraft-"), "MailCraft's own name for it: {name}");
    assert_eq!(uid, format!("UID:{name}"), "and its UID, as it had none");
    let again = f.up();
    assert_eq!(
        (again["cards"][0].as_str().unwrap(), again["names"][0].as_str().unwrap()),
        (made.as_str(), name.as_str()),
        "asked again, the same card and name: never made twice"
    );
    // Nothing goes up for a contact of a read-only address book, nor of this computer.
    assert!(f.s.run("people.new", &json!({"first": "Tim", "folder": f.folder(DIRECTORY)})).is_err());
}

#[test]
fn a_deletion_goes_up_with_the_etag_it_may_delete_and_no_card() {
    let mut f = fixture("delete");
    let ada = f.ada();
    f.s.run("people.delete", &json!({"id": ada})).unwrap();
    let up = f.up();
    assert_eq!(up["ops"][0]["kind"], "delete");
    assert_eq!(up["ops"][0]["values"]["changeKey"], "\"1\"");
    assert_eq!(up["cards"][0], "");
}

#[test]
fn the_servers_answer_is_taken_in_and_the_card_it_took_is_its_own_from_then_on() {
    let mut f = fixture("answer");
    let ada = f.ada();
    f.s.run("people.edit", &json!({"id": ada, "first": "Augusta"})).unwrap();
    let up = f.up();
    let sent = up["cards"][0].as_str().unwrap().to_string();
    let outcome = json!({"op": up["ops"][0], "result": "done", "changeKey": "\"2\"", "status": 204});
    f.s.run("sync.applyContactChanges", &json!({"result": {"account": f.id, "email": "ada@example.org", "outcomes": [outcome]}, "cards": [sent]}))
        .unwrap();
    assert!(f.s.mailbox.contact_changes.is_empty(), "nothing waits");
    assert_eq!(f.s.mailbox.contact(ada).unwrap().origin.change_key, "\"2\"");
    assert_eq!(f.kept(&format!("{BOOK}ada.vcf")).as_deref(), Some(sent.as_str()));
    // A second change is written into that card, on its version.
    f.s.run("people.edit", &json!({"id": ada, "nickname": "Countess"})).unwrap();
    let again = f.up();
    assert_eq!(again["ops"][0]["values"]["changeKey"], "\"2\"");
    let second = again["cards"][0].as_str().unwrap();
    assert!(second.contains("N:Lovelace;Augusta;;;") && second.contains("NICKNAME:Countess") && second.contains("X-OTHER-APP"), "{second}");
}

#[test]
fn a_change_the_server_made_since_wins_and_the_owner_is_told() {
    let mut f = fixture("conflict");
    let ada = f.ada();
    f.s.run("people.edit", &json!({"id": ada, "first": "Augusta"})).unwrap();
    let up = f.up();
    let outcome =
        json!({"op": up["ops"][0], "result": "refused", "status": 412, "error": "it was changed on the server since: the server's copy is kept"});
    let said =
        f.s.run("sync.applyContactChanges", &json!({"result": {"account": f.id, "email": "ada@example.org", "outcomes": [outcome]}, "cards": [""]}))
            .unwrap();
    assert!(said["messages"].as_array().is_some_and(|m| !m.is_empty()), "{said}");
    assert_eq!(f.s.mailbox.contact(ada).unwrap().first, "Ada", "the server's copy is back");
    assert!(f.s.mailbox.contact_changes.is_empty());
    assert_eq!(f.kept(&format!("{BOOK}ada.vcf")).as_deref(), Some(card("Ada", "").as_str()), "and its card as it was");
}

#[test]
fn a_change_goes_with_no_card_when_the_servers_card_is_not_kept_or_cannot_be_edited_so() {
    // Another vCard version than the writer's: editing it would lose what it holds.
    let mut f = fixture("version");
    let four = card("Ada", "").replace("VERSION:3.0", "VERSION:4.0");
    let change = DavChange { href: format!("{BOOK}ada.vcf"), etag: "\"5\"".into(), raw: Some(four), gone: false };
    f.apply(None, vec![DavRead { href: BOOK.into(), state: DavReadState::Read, complete: true, changes: vec![change], ..Default::default() }]);
    let ada = f.ada();
    f.s.run("people.edit", &json!({"id": ada, "first": "Augusta"})).unwrap();
    let up = f.up();
    assert_eq!((up["ops"][0]["kind"].clone(), up["cards"][0].clone()), (json!("change"), json!("")));
    // And with nowhere to keep cards (a mailbox that lives in memory).
    let mut f = fixture("memory");
    f.s.path = None;
    let ada = f.ada();
    f.s.run("people.edit", &json!({"id": ada, "first": "Augusta"})).unwrap();
    assert_eq!(f.up()["cards"][0], "");
}

#[test]
fn a_sent_card_outside_the_accounts_address_books_is_never_kept() {
    let mut f = fixture("outside");
    let book = f.folder(BOOK);
    f.s.run("people.new", &json!({"first": "Grace", "folder": book})).unwrap();
    let up = f.up();
    let elsewhere = "https://evil.example.net/card/ada/people/grace.vcf";
    let outcome = json!({"op": up["ops"][0], "result": "done", "remote": elsewhere, "changeKey": "\"9\"", "status": 201});
    let _ = f.s.run(
        "sync.applyContactChanges",
        &json!({"result": {"account": f.id, "email": "ada@example.org", "outcomes": [outcome]}, "cards": [up["cards"][0]]}),
    );
    assert!(f.kept(elsewhere).is_none());
}

#[test]
fn a_new_card_keeps_the_contacts_own_uid_and_takes_nothing_kept_here_alone() {
    let mut f = fixture("create-own");
    let book = f.folder(BOOK);
    let grace = f.s.run("people.new", &json!({"first": "Grace", "folder": book})).unwrap()["id"].as_u64().unwrap();
    if let Ok(c) = f.s.mailbox.contact_mut(grace) {
        c.uid = "grace-from-elsewhere".into();
        c.favorite = true;
        c.keys.push(mailcraft_model::ContactKey { data: vec![1, 2, 3], ..Default::default() });
    }
    let up = f.up();
    let made = up["cards"][0].as_str().unwrap();
    assert!(made.contains("UID:grace-from-elsewhere"), "{made}");
    assert!(up["names"][0].as_str().unwrap().starts_with("mailcraft-"), "the name is MailCraft's either way");
    assert!(!made.contains("KEY") && !made.to_ascii_uppercase().contains("FAVORITE"), "nothing newly sent off the computer: {made}");
}

#[test]
fn a_change_whose_servers_card_is_not_kept_waits_and_its_address_book_is_read_again() {
    let mut f = fixture("not-kept");
    let ada = f.ada();
    let href = format!("{BOOK}ada.vcf");
    // (The cache lost it: a file cleared by hand, a crash before it was written.)
    crate::dav_raw::drop_one(&f.file, f.id, &href);
    f.s.run("people.edit", &json!({"id": ada, "first": "Augusta"})).unwrap();
    assert_eq!(f.up()["ops"], json!([]), "nothing goes without the server's own card to write into");
    let ask = f.s.run("sync.davRequest", &json!({})).unwrap();
    let asked = ask["ask"]["collections"].as_array().unwrap().iter().find(|c| c["href"] == BOOK).unwrap().clone();
    assert_eq!((asked["syncToken"].clone(), asked["ctag"].clone()), (json!(""), json!("")), "listed afresh");
    assert!(!asked["known"].as_array().unwrap().iter().any(|k| k["href"] == href.as_str()), "and the card fetched again");
    // Read again: it is kept, the change still waits, and goes written into it.
    let change = DavChange { href: href.clone(), etag: "\"1\"".into(), raw: Some(card("Ada", "")), gone: false };
    f.apply(
        None,
        vec![DavRead {
            href: BOOK.into(),
            state: DavReadState::Read,
            complete: true,
            members: Some(vec![href.clone()]),
            changes: vec![change],
            ..Default::default()
        }],
    );
    assert_eq!(f.s.mailbox.contact(ada).unwrap().first, "Augusta", "the change made here stands");
    let up = f.up();
    assert!(up["cards"][0].as_str().unwrap().contains("N:Lovelace;Augusta;;;") && up["cards"][0].as_str().unwrap().contains("X-OTHER-APP"));
}

#[test]
fn a_new_version_that_is_no_card_leaves_the_contact_and_its_card_as_they_were() {
    let mut f = fixture("unreadable");
    let href = format!("{BOOK}ada.vcf");
    let page = DavChange { href: href.clone(), etag: "\"7\"".into(), raw: Some("<html>Service unavailable</html>".into()), gone: false };
    f.apply(None, vec![DavRead { href: BOOK.into(), state: DavReadState::Read, complete: false, changes: vec![page], ..Default::default() }]);
    assert_eq!(f.s.mailbox.contact(f.ada()).unwrap().first, "Ada");
    assert_eq!(f.kept(&href).as_deref(), Some(card("Ada", "").as_str()), "the server's card kept, not the error page");
    // And that version is named as here, so that it isn't fetched at every run.
    let ask = f.s.run("sync.davRequest", &json!({})).unwrap();
    let asked = ask["ask"]["collections"].as_array().unwrap().iter().find(|c| c["href"] == BOOK).unwrap().clone();
    assert!(asked["known"].as_array().unwrap().iter().any(|k| k["href"] == href.as_str() && k["etag"] == "\"7\""), "{asked}");
}

#[test]
fn an_address_book_that_goes_while_a_change_in_it_waits_keeps_the_contact_on_this_computer_and_says_so() {
    let mut f = fixture("book-goes");
    let ada = f.ada();
    f.s.run("people.edit", &json!({"id": ada, "first": "Augusta"})).unwrap();
    let only_directory = DavListing {
        address_books: vec![DavAddressBook { href: DIRECTORY.into(), name: "Directory".into(), read_only: true }],
        books_complete: true,
        ..Default::default()
    };
    let said = f.apply(Some(only_directory), vec![]);
    let kept = f.s.mailbox.contact(ada).expect("never lost");
    assert_eq!((kept.folder, kept.first.as_str(), kept.origin.id.as_str()), (0, "Augusta", ""), "on this computer, as changed here");
    assert!(said["messages"][0].as_str().is_some_and(|m| m.contains("Ada Lovelace") && m.contains("People")), "named as the list shows it: {said}");
    assert!(f.s.mailbox.contact_changes.is_empty());
}

#[test]
fn a_listing_cut_short_or_capped_removes_no_address_book() {
    let mut f = fixture("capped");
    for listing in [
        DavListing { address_books: vec![], books_complete: false, ..Default::default() },
        DavListing { address_books: vec![], books_complete: true, capped: true, ..Default::default() },
    ] {
        f.apply(Some(listing), vec![]);
        assert!(f.s.mailbox.contact_folders.iter().any(|x| x.remote == BOOK), "kept");
    }
    assert_eq!(f.s.mailbox.contact(f.ada()).unwrap().first, "Ada");
}

#[test]
fn a_whole_listing_never_touches_the_accounts_folders_of_another_server() {
    let mut f = fixture("other-server");
    // A folder of the account's that another server keeps (its JMAP server's), with a contact.
    let other = mailcraft_model::remote::ContactsDownload {
        account: f.id,
        email: "ada@example.org".into(),
        folder: Some(mailcraft_model::contact_sync::RemoteContactFolder {
            id: "jmap-book-1".into(),
            name: "Theirs".into(),
            writable: true,
            ..Default::default()
        }),
        contacts: vec![mailcraft_model::remote::RemoteContact { id: "c1".into(), first: "Tim".into(), ..Default::default() }],
        ..Default::default()
    };
    super::contacts_remote::merge_contacts(&mut f.s.mailbox, &other).unwrap();
    let theirs = f.folder("jmap-book-1");
    let tim = f.s.mailbox.contacts.values().find(|c| c.first == "Tim").unwrap().id;
    f.s.run("people.edit", &json!({"id": tim, "first": "Timothy"})).unwrap();
    // Every address book gone from the contacts homes: the other server's folder stays.
    f.apply(Some(DavListing { books_complete: true, ..Default::default() }), vec![]);
    assert!(f.s.mailbox.contact_folders.iter().any(|x| x.id == theirs));
    assert!(f.s.mailbox.contact(tim).is_some_and(|c| c.folder == theirs));
    // And its change goes by its own server's host, never the DAV one.
    assert_eq!(f.up()["ops"], json!([]));
    assert_eq!(f.s.run("sync.contactChanges", &json!({"account": f.id})).unwrap()["ops"].as_array().map(Vec::len), Some(1));
}
