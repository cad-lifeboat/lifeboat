//! Named versions: what is asked, in which order, and where it is listed.
use super::waiting_tests::{answer, id, write_download, TestClock};
use super::*;
use crate::test_support::tmp_dir;

/// One document with four tabs. "V2" holds it as it is now, "V1" holds an older state.
#[derive(Default)]
struct Account {
    asked: Vec<String>,
    name: &'static str,
    /// Every STEP export of the Part Studio of a version is refused.
    refuse_version_shapes: bool,
    /// The list of versions is refused this many times.
    refuse_lists: usize,
    /// This many versions with a state of their own instead of the two, and every drawing of a
    /// version is refused.
    many: usize,
}

fn account() -> Account {
    Account {
        name: "Doc",
        ..Account::default()
    }
}

fn versions() -> Value {
    let row = |id: &str, name: &str, day: u8, mid: &str| json!({"id": id, "name": name, "createdAt": format!("2026-01-0{day}T00:00:00.000+00:00"), "microversion": mid});
    json!([
        row("v0", "Start", 1, "m0"),
        row("v1", "V1", 2, "old"),
        row("v2", "V2", 3, "now"),
    ])
}

impl Transport for Account {
    fn download_origin(
        &mut self,
        _: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        let result = self.call("GET", path, "", None, true);
        write_download(&result, output);
        result
    }
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.asked.push(path.to_owned());
        if self.refuse_version_shapes && path.contains("/v/v1/") && path.ends_with("/export/step") {
            return answer(400, String::new(), None).unwrap();
        }
        if self.many > 0 && path.starts_with("/drawings/") && path.contains("/v/") {
            return answer(400, String::new(), None).unwrap();
        }
        if path.ends_with("/versions") && self.refuse_lists > 0 {
            self.refuse_lists -= 1;
            return answer(404, String::new(), None).unwrap();
        }
        let value = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"})
        } else if path == "/documents" {
            json!({"items": [{"id": id(1), "name": self.name, "defaultWorkspace": {"id": id(2)}}], "next": null})
        } else if path.ends_with("/versions") {
            if self.many == 0 {
                versions()
            } else {
                many_versions(self.many)
            }
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": "now"})
        } else if path.ends_with("/elements") {
            json!([
                {"id": "gear", "name": "Gear", "elementType": "PARTSTUDIO"},
                {"id": "asm", "name": "Box", "elementType": "ASSEMBLY"},
                {"id": "file", "name": "notes.txt", "elementType": "BLOB", "microversionId": "f1"},
                {"id": "sheet", "name": "Sheet", "elementType": "APPLICATION", "dataType": "onshape-app/drawing"},
            ])
        } else if path.ends_with("/export/step") || path.starts_with("/assemblies/") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["step"]})
        } else if path.starts_with("/drawings/") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["pdf"]})
        } else if path.ends_with("/features") {
            json!({"features": []})
        } else {
            json!({})
        };
        let text = if path.starts_with("/blobelements/") {
            "notes".to_owned()
        } else if path.ends_with("/externaldata/step") {
            "ISO-10303-21;\nEND-ISO-10303-21;\n".to_owned()
        } else if path.contains("/externaldata/") {
            "%PDF-1.7\nsheet\n%%EOF\n".to_owned()
        } else {
            value.to_string()
        };
        answer(200, text, None).unwrap()
    }
}

fn run(dir: &Path, account: &mut Account, which: NamedVersions) -> Summary {
    run_with(dir, account, which, false)
}

fn run_with(dir: &Path, account: &mut Account, which: NamedVersions, details: bool) -> Summary {
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts.wait_for_allowance = true;
    opts.shapes_first = true;
    opts.named_versions = which;
    opts.document_info = details;
    let clock = TestClock::new();
    account.asked.clear();
    export_all_with_transport(&opts, &|_| {}, Arc::default(), account, &clock, &|_| true).unwrap()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir.join("out"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| !name.starts_with("state.json") && !name.starts_with("lifeboat-"))
        .collect();
    names.sort();
    names
}

#[test]
fn versions_come_before_the_histories_and_never_into_the_progress_file() {
    let dir = tmp_dir("versions");
    let mut plain = account();
    run(&dir.join("plain"), &mut plain, NamedVersions::None);
    let mut account = account();
    let summary = run(&dir, &mut account, NamedVersions::All);
    // Without the option, nothing about versions is asked.
    assert!(!plain.asked.iter().any(|p| p.ends_with("/versions")));
    // Four current tabs, and three of "V1": its uploaded file did not change. "V2" is the
    // current state.
    assert_eq!((summary.saved, summary.failed), (7, 0));
    let at = |part: &str| account.asked.iter().position(|p| p.contains(part));
    let versions = at("/versions").unwrap();
    let history = at("/features").unwrap();
    assert!(at("/drawings/").unwrap() < versions);
    assert!(account.asked[..versions]
        .iter()
        .any(|p| p.contains("/blobelements/")));
    assert!(versions < history, "{:?}", account.asked);
    let current_step = format!("/w/{}/e/gear/export/step", id(2));
    assert!(at(&current_step).unwrap() < versions);
    assert!(at("/v/v1/").unwrap() < history);
    assert!(!account
        .asked
        .iter()
        .any(|p| p.contains("/v/v0/") || p.contains("/v/v2/")));
    assert!(!account
        .asked
        .iter()
        .any(|p| p.contains("/v/") && p.ends_with("/features")));
    let saved = names(&dir);
    for name in [
        "Doc - V1 - Gear.step",
        "Doc - V1 - Box.step",
        "Doc - V1 - Sheet.pdf",
    ] {
        assert!(saved.contains(&name.to_owned()), "{saved:?}");
    }
    assert!(!saved
        .iter()
        .any(|n| n.contains("V2") || n.contains("Start")));
    assert!(!saved.contains(&"Doc - V1 - notes.txt".to_owned()));
    let state = std::fs::read_to_string(dir.join("out/state.json")).unwrap();
    assert!(!state.contains("V1"), "{state}");
    let listed: Value =
        serde_json::from_slice(&std::fs::read(dir.join("out/state.json.versions")).unwrap())
            .unwrap();
    assert_eq!(listed.as_array().unwrap().len(), 2);
    assert!(listed[0]["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["current"] == true));

    // A rerun asks for the list of versions and nothing else about them.
    let before = names(&dir);
    let summary = run(&dir, &mut account, NamedVersions::All);
    assert_eq!((summary.saved, summary.failed), (0, 0));
    assert_eq!(names(&dir), before);
    let about: Vec<_> = account
        .asked
        .iter()
        .filter(|p| p.contains("version") && !p.ends_with("/currentmicroversion"))
        .collect();
    assert_eq!(about, [&format!("/documents/d/{}/versions", id(1))]);
    assert!(!account
        .asked
        .iter()
        .any(|p| p.contains("/v/") || p.contains("/externaldata/")));

    // A renamed document renames the current files only.
    account.name = "New";
    let summary = run(&dir, &mut account, NamedVersions::All);
    assert_eq!((summary.saved, summary.failed), (0, 0));
    let renamed = names(&dir);
    assert!(
        renamed.contains(&"Doc - V1 - Gear.step".to_owned()),
        "{renamed:?}"
    );
    assert!(
        renamed.contains(&"New - Gear.step".to_owned()),
        "{renamed:?}"
    );

    // The check of the folder looks at the version files too.
    let clean = verify(&dir.join("out/state.json")).unwrap();
    assert!(clean.ok(), "{clean:?}");
    std::fs::remove_file(dir.join("out/Doc - V1 - Gear.step")).unwrap();
    assert_eq!(verify(&dir.join("out/state.json")).unwrap().missing, 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_version_tab_that_fails_costs_nothing_else_and_is_tried_again() {
    let dir = tmp_dir("versions-refused");
    let mut account = account();
    account.refuse_version_shapes = true;
    let summary = run(&dir, &mut account, NamedVersions::All);
    assert_eq!((summary.saved, summary.failed), (6, 1));
    assert!(summary.halted.is_none(), "{:?}", summary.halted);
    assert!(account.asked.iter().any(|p| p.ends_with("/features")));
    account.refuse_version_shapes = false;
    let summary = run(&dir, &mut account, NamedVersions::All);
    assert_eq!((summary.saved, summary.failed), (1, 0));
    assert!(names(&dir).iter().any(|n| n.starts_with("Doc - V1 - Gear")));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_list_of_versions_is_asked_for_once_for_the_details_and_the_versions() {
    let lists = |account: &Account| {
        let asked = account.asked.iter();
        asked.filter(|p| p.ends_with("/versions")).count()
    };
    let dir = tmp_dir("versions-once");
    let mut once = account();
    let summary = run_with(&dir, &mut once, NamedVersions::All, true);
    assert_eq!((summary.saved, summary.failed), (7, 0));
    assert_eq!(lists(&once), 1);
    std::fs::remove_dir_all(dir).unwrap();

    // Without an answer for the details, the versions ask themselves.
    let dir = tmp_dir("versions-own-list");
    let mut refused = account();
    refused.refuse_lists = 1;
    let summary = run_with(&dir, &mut refused, NamedVersions::All, true);
    assert_eq!((summary.saved, summary.failed), (7, 0));
    assert_eq!(lists(&refused), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_document_file_and_the_page_say_which_files_a_version_has() {
    let dir = tmp_dir("versions-listed");
    run_with(&dir, &mut account(), NamedVersions::All, true);
    let out = dir.join("out");
    let file: Value =
        serde_json::from_slice(&std::fs::read(out.join("Doc - document.json")).unwrap()).unwrap();
    let files = |id: &str| -> Vec<(String, String)> {
        let versions = file["versions"].as_array().unwrap().iter();
        let version = versions.clone().find(|v| v["id"] == id).unwrap();
        let rows = version["files"].as_array().into_iter().flatten();
        let text = |row: &Value, key: &str| row[key].as_str().unwrap().to_owned();
        rows.map(|row| (text(row, "tab"), text(row, "file")))
            .collect()
    };
    let has =
        |id: &str, tab: &str, name: &str| files(id).contains(&(tab.to_owned(), name.to_owned()));
    assert!(has("v1", "Gear", "Doc - V1 - Gear.step"), "{file}");
    // Unchanged, so the file of the current state belongs to the older version too.
    assert!(has("v1", "notes.txt", "notes.txt"), "{file}");
    assert!(has("v2", "Gear", "Doc - Gear.step"), "{file}");
    assert!(files("v0").is_empty());

    let page = std::fs::read_to_string(summary_page_in(&out).unwrap()).unwrap();
    for text in [
        "Version V1",
        "notes.txt: notes.txt",
        "./Doc%20-%20V1%20-%20Gear.step",
    ] {
        assert!(page.contains(text), "{text}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_newest_versions_without_the_automatic_start() {
    let ids = |which| {
        let chosen = named_versions::chosen(&versions(), which).unwrap();
        chosen.into_iter().map(|v| v.id).collect::<Vec<_>>()
    };
    assert_eq!(ids(NamedVersions::All), ["v2", "v1"]);
    assert_eq!(ids(NamedVersions::Last(1)), ["v2"]);
    // A version a person named "Start" later is theirs.
    let later = json!([{"id": "a", "name": "Start"}, {"id": "b", "name": "Start"}]);
    let chosen = named_versions::chosen(&later, NamedVersions::All).unwrap();
    assert_eq!(chosen.len(), 1);
    assert_eq!(chosen[0].id, "b");
    assert!(named_versions::chosen(&json!({}), NamedVersions::All).is_none());
    assert!(named_versions::chosen(&json!([{"name": "x"}]), NamedVersions::All).is_none());
    for (text, wanted) in [
        ("all", Some(NamedVersions::All)),
        ("3", Some(NamedVersions::Last(3))),
        ("0", None),
        ("+3", None),
        ("", None),
    ] {
        assert_eq!(NamedVersions::parse(text), wanted);
    }
}

/// "Start", and then versions "V1" to "V<count>", each with a state of its own.
fn many_versions(count: usize) -> Value {
    let rows: Vec<Value> = (0..=count)
        .map(|n| {
            let name = if n == 0 { "Start".to_owned() } else { format!("V{n}") };
            let created = format!("2026-01-{:02}T00:00:00.000+00:00", n + 1);
            json!({"id": format!("v{n}"), "name": name, "createdAt": created, "microversion": format!("m{n}")})
        })
        .collect();
    Value::Array(rows)
}

#[test]
fn drawings_that_stay_refused_do_not_keep_older_versions_from_being_saved() {
    let dir = tmp_dir("versions-refused-kind");
    let mut account = account();
    account.many = 8;
    run(&dir, &mut account, NamedVersions::Last(5));
    let summary = run(&dir, &mut account, NamedVersions::All);
    assert!(summary.halted.is_none(), "{:?}", summary.halted);
    assert_eq!(summary.failed, 5);
    let names = names(&dir);
    for version in 1..=8 {
        let wanted = format!("Doc - V{version} - Gear");
        assert!(
            names.iter().any(|n| n.starts_with(&wanted)),
            "{wanted}: {names:?}"
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
