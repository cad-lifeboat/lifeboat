//! The file that says what each document is.
use super::waiting_tests::{answer, id, write_download, TestClock};
use super::*;
use crate::test_support::tmp_dir;

const DOCUMENTS: usize = 2;

pub(super) struct Account {
    pub(super) asked: Vec<String>,
    mid: &'static str,
    /// The list's entries say all there is to say about a document.
    whole_list: bool,
    versions_refused: bool,
}
impl Account {
    pub(super) fn new() -> Self {
        Self {
            asked: Vec::new(),
            mid: "mid",
            whole_list: false,
            versions_refused: false,
        }
    }
    fn about(n: usize) -> Value {
        json!({
            "id": id(n),
            "name": format!("Doc {n}"),
            "description": "A gear box",
            "createdAt": "2026-01-02T03:04:05Z",
            "modifiedAt": "2026-02-03T04:05:06Z",
            "owner": {"id": "me", "name": "Pat", "email": "pat@example.com"},
            "createdBy": {"name": "pat@example.com"},
            "documentLabels": [{"id": "1", "name": "Shop"}],
            "tags": ["gears"],
            "public": false,
            "shareEntries": [{"email": "friend@example.com"}],
            "accessToken": "secret",
            "defaultWorkspace": {"id": id(1000 + n), "name": "Main"},
        })
    }
    fn documents_asked(&self) -> usize {
        let asked = self.asked.iter();
        asked
            .filter(|path| {
                path.strip_prefix("/documents/")
                    .is_some_and(|rest| !rest.contains('/'))
            })
            .count()
    }
    fn count(&self, end: &str) -> usize {
        self.asked.iter().filter(|path| path.ends_with(end)).count()
    }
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
        let value = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"})
        } else if path == "/documents" {
            let items: Vec<Value> = (0..DOCUMENTS)
                .map(|n| {
                    if self.whole_list {
                        Self::about(n)
                    } else {
                        json!({"id": id(n), "name": format!("Doc {n}"), "defaultWorkspace": {"id": id(1000 + n)}})
                    }
                })
                .collect();
            json!({"items": items, "next": null})
        } else if path.ends_with("/versions") {
            if self.versions_refused {
                return answer(404, String::new(), None).unwrap();
            }
            json!([{
                "id": "v1",
                "name": "Release 1",
                "description": "First",
                "createdAt": "2026-01-03T00:00:00Z",
                "microversion": "old",
                "creator": {"name": "Pat", "email": "pat@example.com"},
            }])
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": self.mid})
        } else if path.ends_with("/features") {
            json!({"features": [{"featureType": "extrude", "featureId": "e"}]})
        } else if path.ends_with("/elements") {
            json!([
                {"id": "gear", "name": "Gear", "elementType": "PARTSTUDIO"},
                {"id": "file", "name": "notes.txt", "elementType": "BLOB"},
                {"id": "code", "name": "Helpers", "elementType": "BILLOFMATERIALS"},
            ])
        } else if path.ends_with("/export/step") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["step"]})
        } else if let Some(n) = (0..DOCUMENTS).find(|&n| path == format!("/documents/{}", id(n))) {
            Self::about(n)
        } else {
            json!({})
        };
        let text = if path.starts_with("/blobelements/") {
            "notes".to_owned()
        } else if path.ends_with("/externaldata/step") {
            "ISO-10303-21;\nEND-ISO-10303-21;\n".to_owned()
        } else {
            value.to_string()
        };
        answer(200, text, None).unwrap()
    }
}

pub(super) fn run(dir: &Path, account: &mut Account, on: bool) -> Summary {
    run_with(dir, account, on, Folders::Unused)
}

pub(super) fn run_with(dir: &Path, account: &mut Account, on: bool, folders: Folders) -> Summary {
    account.asked.clear();
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts.wait_for_allowance = true;
    opts.shapes_first = true;
    opts.document_info = on;
    opts.folders = folders;
    let clock = TestClock::new();
    export_all_with_transport(&opts, &|_| {}, Arc::default(), account, &clock, &|_| true).unwrap()
}

fn file(dir: &Path, name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("out").join(name)).unwrap()).unwrap()
}

fn document_files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir.join("out"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.contains(" - document") && name.ends_with(".json"))
        .collect();
    names.sort();
    names
}

#[test]
fn each_document_gets_a_file_and_an_unchanged_one_is_not_asked_about_again() {
    let dir = tmp_dir("document-info");
    let mut account = Account::new();
    let summary = run(&dir, &mut account, true);
    assert_eq!(summary.failed, 0);
    assert_eq!(account.documents_asked(), DOCUMENTS);
    assert_eq!(account.count("/versions"), DOCUMENTS);
    // In the first round, together with the shapes.
    let first = |end: &str| account.asked.iter().position(|p| p.ends_with(end)).unwrap();
    assert!(first("/versions") < first("/features"));
    assert_eq!(
        document_files(&dir),
        ["Doc 0 - document.json", "Doc 1 - document.json"]
    );
    let value = file(&dir, "Doc 0 - document.json");
    assert_eq!(value["name"], "Doc 0");
    assert_eq!(value["description"], "A gear box");
    assert_eq!(value["owner"], "Pat");
    assert_eq!(value["labels"], json!(["Shop"]));
    assert_eq!(value["tags"], json!(["gears"]));
    assert_eq!(value["workspace"]["name"], "Main");
    assert_eq!(value["microversion"], "mid");
    assert_eq!(value["versions"][0]["name"], "Release 1");
    assert_eq!(value["versions"][0]["microversion"], "old");
    assert_eq!(value["missing"], json!([]));
    let tabs = value["tabs"].as_array().unwrap();
    let saved: Vec<_> = tabs.iter().map(|t| (&t["id"], &t["saved"])).collect();
    assert_eq!(
        saved,
        [
            (&json!("gear"), &json!(true)),
            (&json!("file"), &json!(true)),
            (&json!("code"), &json!(false))
        ]
    );
    let text = value.to_string();
    for private in ["example.com", "secret", "shareEntries", "accessToken"] {
        assert!(!text.contains(private), "{private}");
    }
    let before = std::fs::read(dir.join("out/Doc 0 - document.json")).unwrap();
    let summary = run(&dir, &mut account, true);
    assert_eq!(summary.failed, 0);
    assert_eq!(account.documents_asked(), 0);
    assert_eq!(account.count("/versions"), 0);
    assert_eq!(
        std::fs::read(dir.join("out/Doc 0 - document.json")).unwrap(),
        before
    );
    assert_eq!(document_files(&dir).len(), DOCUMENTS);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_changed_document_replaces_only_a_file_the_person_has_not_changed() {
    let dir = tmp_dir("document-info-changed");
    let mut account = Account::new();
    run(&dir, &mut account, true);
    let changed = dir.join("out/Doc 1 - document.json");
    std::fs::write(&changed, "my notes").unwrap();
    account.mid = "mid2";
    run(&dir, &mut account, true);
    assert_eq!(account.count("/versions"), DOCUMENTS);
    assert_eq!(std::fs::read_to_string(&changed).unwrap(), "my notes");
    assert_eq!(
        document_files(&dir),
        [
            "Doc 0 - document.json",
            "Doc 1 - document (2).json",
            "Doc 1 - document.json"
        ]
    );
    for name in ["Doc 0 - document.json", "Doc 1 - document (2).json"] {
        assert_eq!(file(&dir, name)["microversion"], "mid2");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_refusal_fails_nothing_and_a_later_run_completes_the_file() {
    let dir = tmp_dir("document-info-refused");
    let mut account = Account::new();
    account.versions_refused = true;
    let summary = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.saved), (0, 2 * DOCUMENTS));
    let value = file(&dir, "Doc 0 - document.json");
    assert_eq!(value["versions"], Value::Null);
    assert_eq!(value["missing"][0]["what"], "versions");
    account.versions_refused = false;
    run(&dir, &mut account, true);
    assert_eq!(account.count("/versions"), DOCUMENTS);
    assert_eq!(account.documents_asked(), 0);
    let value = file(&dir, "Doc 0 - document.json");
    assert_eq!(value["versions"][0]["id"], "v1");
    assert_eq!(value["missing"], json!([]));
    assert_eq!(document_files(&dir).len(), DOCUMENTS);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_full_list_entry_saves_the_request_for_the_document() {
    let dir = tmp_dir("document-info-list");
    let mut account = Account::new();
    account.whole_list = true;
    run(&dir, &mut account, true);
    assert_eq!(account.documents_asked(), 0);
    assert_eq!(account.count("/versions"), DOCUMENTS);
    assert_eq!(file(&dir, "Doc 0 - document.json")["owner"], "Pat");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn turned_off_it_asks_and_writes_nothing() {
    let dir = tmp_dir("document-info-off");
    let mut account = Account::new();
    run(&dir, &mut account, false);
    assert_eq!(account.documents_asked(), 0);
    assert_eq!(account.count("/versions"), 0);
    assert!(document_files(&dir).is_empty());
    assert!(!dir.join("out/state.json.documents").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn with_folders_the_file_goes_into_the_folder_of_the_document() {
    let dir = tmp_dir("document-info-folders");
    let mut account = Account::new();
    run_with(&dir, &mut account, true, Folders::Stored);
    let inside = "Doc 0/Doc 0 - document.json";
    assert_eq!(file(&dir, inside)["name"], "Doc 0");
    assert!(document_files(&dir).is_empty());
    // Changed in Onshape: the same file is replaced, where it is.
    account.mid = "mid2";
    run_with(&dir, &mut account, true, Folders::Stored);
    assert_eq!(file(&dir, inside)["microversion"], "mid2");
    assert!(!dir.join("out/Doc 0/Doc 0 - document (2).json").exists());
    assert!(document_files(&dir).is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}
