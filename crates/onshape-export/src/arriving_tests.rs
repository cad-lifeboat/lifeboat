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

#[test]
fn an_uploaded_history_is_taken_over_with_its_tab_and_without_a_mark() {
    let dir = tmp_dir("arriving-uploaded");
    let state_file = dir.join("state.json");
    let manifest = json!({"elements": [{"end_mark": {"after_step": 1, "steps": 2}}]});
    let bytes = bundle::zip(&[("manifest.json".into(), manifest.to_string().into_bytes())]);
    let path = dir.join("mine.onshape-bundle");
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(resume::end_mark_of(&path), Some([1, 2]));
    let noted = json!({"revision": "r", "name": "mine.onshape-bundle"});
    // An entry of an earlier version has no tab.
    for tab in [Some(noted), None] {
        let mut note = json!({"host": "cad.onshape.com", "document": "d", "element": "e",
            "microversion": "m", "uploaded": true, "workspace": null});
        if let Some(tab) = &tab {
            note["tab"] = tab.clone();
        }
        let entry = json!({"note": {"tab": note}, "files": [{"name": "mine.onshape-bundle",
            "temporary": "mine.onshape-bundle.tmp-1-1", "size": bytes.len()}]});
        let list = Beside::Pending.path(&state_file);
        std::fs::write(list, entry.to_string()).unwrap();
        arriving::take_over(&dir, &state_file).unwrap();
        let state = resume::load(Some(&state_file)).unwrap();
        assert_eq!(state.len(), 1);
        assert!(state[0].uploaded);
        // The mark is that of the design the person uploaded, not of this tab.
        assert_eq!((state[0].end_mark, state[0].end_checked), (None, false));
        assert_eq!(serde_json::to_value(&state[0].tab).unwrap(), json!(tab));
        std::fs::remove_file(&state_file).unwrap();
    }
    std::fs::remove_dir_all(dir).unwrap();
}
