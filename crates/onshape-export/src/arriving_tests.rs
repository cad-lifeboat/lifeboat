//! The app is killed hard between a file getting its name and the list naming it, for every file
//! of every kind, and just before it gets the name. The next export fetches nothing that is there,
//! saves nothing a second time, and leaves no file that no list names.
use super::all_on_tests::{check, files_below, Account, Tab};
use super::combined_tests::everything;
use super::waiting_tests::TestClock;
use super::*;
use crate::test_support::tmp_dir;

/// One document with every kind of tab and a named version.
pub(super) fn account(out: PathBuf, shapes_first: bool) -> Account {
    let mut account = Account::new(out, shapes_first);
    // The app is closed in one way only here: at a file.
    account.kills.clear();
    account.docs.truncate(1);
    let doc = &mut account.docs[0];
    doc.name = "Box".into();
    doc.versions = 1;
    doc.tabs = vec![
        Tab::Studio,
        Tab::Assembly,
        Tab::Drawing,
        Tab::Upload,
        Tab::Code,
        Tab::Vars,
    ];
    account.refuse_parts = false;
    account.two_sheets = true;
    account
}

fn export(opts: &Options, account: &mut Account) -> Summary {
    account.start_run();
    export_all_with_transport(
        opts,
        &|_| {},
        Arc::default(),
        account,
        &TestClock::new(),
        &|_| true,
    )
    .unwrap()
}

fn killed_at_every_file(shapes_first: bool, every: usize) {
    let mut step = 0;
    loop {
        let dir = tmp_dir(&format!("arriving-{shapes_first}-{step}"));
        let mut opts = everything(&dir);
        opts.shapes_first = shapes_first;
        let mut account = account(dir.join("out"), shapes_first);
        fault::DIE.with(|die| die.set(Some(step)));
        let first =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| export(&opts, &mut account)));
        fault::DIE.with(|die| die.set(None));
        fault::revive();
        let Err(panic) = first else {
            std::fs::remove_dir_all(dir).unwrap();
            break;
        };
        if !panic.is::<fault::Died>() {
            std::panic::resume_unwind(panic);
        }
        let at = format!("shapes first {shapes_first}, killed at step {step}");
        let summary = export(&opts, &mut account);
        assert!(summary.halted.is_none(), "{at}: {:?}", summary.halted);
        assert_eq!(summary.failed, 0, "{at}");
        assert!(
            account.again.is_empty(),
            "{at}: downloaded again: {:?}",
            account.again
        );
        let numbered: Vec<String> = files_below(&dir.join("out"))
            .into_iter()
            .filter(|name| name.contains("(2)"))
            .collect();
        assert!(numbered.is_empty(), "{at}: saved twice: {numbered:?}");
        check(&account, &opts, &at);
        assert!(!dir.join("out/state.json.pending").exists(), "{at}");
        std::fs::remove_dir_all(dir).unwrap();
        step += every;
    }
    assert!(step > 30, "only {step} steps");
}

#[test]
fn a_hard_kill_at_any_file_costs_nothing_and_saves_nothing_twice() {
    killed_at_every_file(true, 1);
}

#[test]
fn a_hard_kill_at_any_file_with_histories_along_the_way() {
    // Every third step is enough here, and keeps the tests short where a sync is slow.
    killed_at_every_file(false, 3);
}

#[test]
fn an_entry_takes_over_only_a_file_of_its_size() {
    let dir = tmp_dir("arriving-size");
    let state_file = dir.join("state.json");
    let list = Beside::Pending.path(&state_file);
    let entry = json!({
        "note": {"definition": {"tab": ["cad.onshape.com", "d", "e", "m"]}},
        "files": [{"name": "Box.assembly.json", "temporary": "Box.assembly.json.tmp-1-1",
            "size": 3}],
    });
    for (content, taken) in [(None, false), (Some("other"), false), (Some("abc"), true)] {
        let path = dir.join("Box.assembly.json");
        if let Some(content) = content {
            std::fs::write(&path, content).unwrap();
        }
        std::fs::write(&list, entry.to_string()).unwrap();
        arriving::take_over(&dir, &state_file).unwrap();
        assert!(!list.exists());
        assert_eq!(
            Beside::Definitions.files(&state_file).len(),
            usize::from(taken)
        );
        if let Some(content) = content {
            assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
