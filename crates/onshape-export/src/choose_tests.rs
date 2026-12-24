//! "Choose documents": the list to choose from, and an export of only some documents. The fake
//! account is the one of the tests of "All documents I own".
use super::*;

fn changed(n: usize, day: usize) -> Value {
    with(
        document(n),
        "modifiedAt",
        json!(format!("2026-01-{day:02}T00:00:00.000+00:00")),
    )
}
/// Documents 1 to 4; 3 changed last, and 4 has no date.
fn account() -> Account {
    Account::new(vec![page(
        vec![changed(1, 1), changed(2, 5), changed(3, 9), document(4)],
        None,
    )])
}
/// The documents that were asked about, in the order of their first request.
fn opened(account: &Account) -> Vec<usize> {
    let mut opened = Vec::new();
    for (path, _) in &account.calls {
        for n in 1..=4 {
            // Not only the id: a tab has the id of document 1.
            if path.contains(&format!("/d/{}/", id(n))) && !opened.contains(&n) {
                opened.push(n);
            }
        }
    }
    opened
}
fn export(folder: &Path, choice: Choice, account: &mut Account) -> Run {
    let mut opts = options(folder);
    opts.documents = choice;
    run_options(&opts, account, Arc::new(AtomicBool::new(false)), &|| true)
}
fn only(numbers: &[usize]) -> Choice {
    Choice {
        only: Some(numbers.iter().map(|&n| id(n)).collect()),
        ..Choice::default()
    }
}
fn list(folder: &Path, account: &mut Account) -> (DocumentChoices, Vec<Event>) {
    let events = RefCell::new(vec![]);
    let list = list_documents_with_transport(
        &options(folder),
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        account,
        &TestClock(RefCell::new(UNIX_EPOCH)),
    )
    .unwrap();
    (list, events.into_inner())
}

#[test]
fn unchecked_documents_are_left_alone_and_new_ones_are_taken() {
    let folder = tests::dir();
    let skip = Choice {
        skip: [id(2), id(3)].into(),
        ..Choice::default()
    };
    let mut first = account();
    let run = export(&folder, skip.clone(), &mut first);
    assert_eq!(run.asked, Some(2));
    assert_eq!(run.outcome(), (2, 0, 0));
    assert_eq!(opened(&first), [1, 4]);
    // The count of the account stays the whole one.
    assert_eq!(run.listed().unwrap()["documents"], 4);
    // Document 3 is not in the choice any more: as if it were new.
    let mut later = account();
    let mut choice = skip;
    choice.skip.remove(&id(3));
    let run = export(&folder, choice, &mut later);
    assert_eq!(run.outcome(), (1, 2, 0));
    assert!(!opened(&later).contains(&2));
}

#[test]
fn most_recently_changed_first_keeps_undated_documents_last() {
    for (newest_first, order) in [(false, [1, 2, 3, 4]), (true, [3, 2, 1, 4])] {
        let mut account = account();
        let choice = Choice {
            newest_first,
            ..Choice::default()
        };
        export(&tests::dir(), choice, &mut account);
        assert_eq!(opened(&account), order);
    }
}

#[test]
fn only_named_documents_are_exported_and_unknown_ids_fail() {
    let mut some = account();
    let run = export(&tests::dir(), only(&[2, 77]), &mut some);
    assert_eq!(run.asked, Some(1));
    assert_eq!(run.outcome(), (1, 0, 1));
    assert_eq!(opened(&some), [2]);

    let mut none = account();
    let run = export(&tests::dir(), only(&[77]), &mut none);
    assert_eq!(run.asked, None);
    assert_eq!(run.outcome(), (0, 0, 1));
    assert_eq!(opened(&none), [] as [usize; 0]);
}

#[test]
fn the_list_exports_nothing_and_says_what_is_saved() {
    let folder = tests::dir();
    let mut first = account();
    let (before, events) = list(&folder, &mut first);
    assert_eq!(before.documents.len(), 4);
    assert!(before.documents.iter().all(|d| d.saved.is_none()));
    assert_eq!(
        before.documents[0],
        ListedDocument {
            id: id(1),
            name: "Doc 1".into(),
            modified: Some("2026-01-01T00:00:00.000+00:00".into()),
            saved: None,
        }
    );
    assert_eq!(before.documents[3].modified, None);
    assert_eq!(
        first.count(|path| path != "/documents" && path != "/users/sessioninfo"),
        0
    );
    assert!(events
        .iter()
        .all(|e| matches!(e, Event::Step { .. } | Event::SignInNeeded)));
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);

    export(&folder, only(&[2]), &mut account());
    let (after, _) = list(&folder, &mut account());
    let saved: Vec<_> = after.documents.iter().map(|d| d.saved).collect();
    assert_eq!(saved, [false, true, false, false].map(Some));
}
