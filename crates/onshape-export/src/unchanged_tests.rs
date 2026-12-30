//! A document changed, but not each of its uploaded files and Feature Studios: only what is new is
//! asked for and written.
use super::waiting_tests::{answer, id, limit, write_download, TestClock};
use super::*;
use crate::test_support::tmp_dir;

/// A workspace or a named version of the one document.
#[derive(Clone)]
struct Place {
    id: String,
    name: &'static str,
    version: bool,
    mid: String,
    tabs: Vec<Value>,
}

/// What an uploaded file or a Feature Studio holds depends on its own revision only, and its
/// length never changes.
struct Account {
    places: Vec<Place>,
    asked: Vec<String>,
    edits: usize,
    /// The export is stopped when this many files were downloaded.
    stop: Option<(usize, Arc<AtomicBool>)>,
    /// Tabs that the person edits right after the first file of a run was downloaded and found
    /// current. Before that Onshape asks for a break of two hours. True: it did.
    late: Option<(bool, Vec<&'static str>)>,
    /// The same break before a list of tabs, and right after that list the Part Studio is edited.
    late_list: Option<bool>,
}

fn tab(id: &str, name: &str, kind: &str) -> Value {
    json!({"id": id, "name": name, "elementType": kind, "microversionId": format!("{id}-000")})
}

fn content(tab: &Value) -> String {
    let revision = tab["microversionId"].as_str().unwrap_or("none");
    // What a file of a known type begins with.
    let start = tab["start"].as_str().unwrap_or("");
    format!("{start}content of {revision}\n")
}

impl Account {
    /// `files` uploaded files `f0.txt`, `f1.txt`, and so on, beside one tab of each other kind.
    fn new(files: usize) -> Self {
        let mut tabs = vec![
            tab("gear", "Gear", "PARTSTUDIO"),
            tab("code", "Helpers", "FEATURESTUDIO"),
            tab("vars", "Sizes", "VARIABLESTUDIO"),
        ];
        for n in 0..files {
            tabs.push(tab(&format!("f{n}"), &format!("f{n}.txt"), "BLOB"));
        }
        Self {
            places: vec![Place {
                id: id(2),
                name: "Main",
                version: false,
                mid: "m-000".into(),
                tabs,
            }],
            asked: Vec::new(),
            edits: 0,
            stop: None,
            late: None,
            late_list: None,
        }
    }
    fn tab_mut(&mut self, place: usize, id: &str) -> &mut Value {
        let mut tabs = self.places[place].tabs.iter_mut();
        tabs.find(|tab| tab["id"] == id).unwrap()
    }
    /// An edit of one tab: it and its workspace get a new revision, and the other tabs do not.
    fn edit(&mut self, place: usize, id: &str) {
        self.edits += 1;
        let revision = format!("{id}-{:03}", self.edits);
        self.tab_mut(place, id)["microversionId"] = json!(revision);
        self.places[place].mid = format!("m-{:03}", self.edits);
    }
    /// Another workspace or version that holds what the default workspace holds now.
    fn copy(&mut self, n: usize, name: &'static str, version: bool) {
        let mut place = self.places[0].clone();
        (place.id, place.name, place.version) = (id(n), name, version);
        self.places.push(place);
    }
    fn count(&self, start: &str) -> usize {
        let asked = self.asked.iter();
        asked.filter(|path| path.starts_with(start)).count()
    }
    /// How many uploaded files and Feature Studios the last run asked for.
    fn fetched(&self) -> (usize, usize) {
        (self.count("/blobelements/"), self.count("/featurestudios/"))
    }
    fn place(&self, path: &str) -> &Place {
        let mut places = self.places.iter();
        let found = places.find(|place| {
            path.split('/')
                .any(|part| part == place.id || part == place.mid)
        });
        found.unwrap_or_else(|| panic!("unknown place: {path}"))
    }
    fn content(&self, path: &str) -> String {
        let id = path.rsplit('/').next().unwrap();
        let mut tabs = self.place(path).tabs.iter();
        content(tabs.find(|tab| tab["id"] == id).unwrap())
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
        if path.ends_with("/currentmicroversion") && self.count("/blobelements/") > 0 {
            match self.late.take() {
                Some((false, tabs)) => {
                    self.late = Some((true, tabs));
                    return limit(7200).unwrap();
                }
                Some((true, tabs)) => {
                    let before = self.place(path).mid.clone();
                    for tab in tabs {
                        self.edit(0, tab);
                    }
                    let text = json!({"microversion": before}).to_string();
                    return answer(200, text, None).unwrap();
                }
                None => {}
            }
        }
        if path.ends_with("/elements") {
            match self.late_list.take() {
                Some(false) => {
                    self.late_list = Some(true);
                    return limit(7200).unwrap();
                }
                Some(true) => {
                    let before = json!(self.place(path).tabs).to_string();
                    self.edit(0, "gear");
                    return answer(200, before, None).unwrap();
                }
                None => {}
            }
        }
        if path.starts_with("/blobelements/") {
            if let Some((files, cancel)) = &self.stop {
                if self.count("/blobelements/") > *files {
                    cancel.store(true, Ordering::SeqCst);
                }
            }
            return answer(200, self.content(path), None).unwrap();
        }
        let value = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"})
        } else if path == "/documents" {
            let item = json!({"id": id(1), "name": "Doc", "defaultWorkspace": {"id": id(2)}});
            json!({"items": [item], "next": null})
        } else if path.ends_with("/workspaces") {
            let places = self.places.iter().filter(|place| !place.version);
            places
                .map(|place| json!({"id": place.id, "name": place.name}))
                .collect()
        } else if path.ends_with("/versions") {
            let places = self.places.iter().filter(|place| place.version);
            places
                .map(|place| {
                    json!({"id": place.id, "name": place.name, "microversion": place.mid,
                        "createdAt": "2026-01-02T00:00:00.000+00:00"})
                })
                .collect()
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": self.place(path).mid})
        } else if path.ends_with("/elements") {
            json!(self.place(path).tabs)
        } else if path.starts_with("/featurestudios/") {
            json!({"contents": self.content(path)})
        } else if path.starts_with("/variables/") {
            json!([{"variables": [{"name": "width", "expression": "4 mm"}]}])
        } else if path.ends_with("/bodydetails") {
            json!({"bodies": ["after the last step"]})
        } else if path.ends_with("/features") {
            json!({"features": [{"featureType": "extrude", "featureId": "e",
                "parameters": [{"parameterId": "operationType", "value": "NEW"}]}]})
        } else if path.ends_with("/export/step") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["step"]})
        } else {
            json!({})
        };
        let text = if path.ends_with("/externaldata/step") {
            "ISO-10303-21;\nEND-ISO-10303-21;\n".to_owned()
        } else {
            value.to_string()
        };
        answer(200, text, None).unwrap()
    }
}

fn run_with(dir: &Path, account: &mut Account, change: impl Fn(&mut Options)) -> Summary {
    run_watched(dir, account, change, &|_| {})
}

fn run_watched(
    dir: &Path,
    account: &mut Account,
    change: impl Fn(&mut Options),
    events: &dyn Fn(Event),
) -> Summary {
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts.wait_for_allowance = true;
    opts.shapes_first = true;
    change(&mut opts);
    let cancel = Arc::new(AtomicBool::new(false));
    if let Some((_, stop)) = &mut account.stop {
        *stop = cancel.clone();
    }
    account.asked.clear();
    let clock = TestClock::new();
    export_all_with_transport(&opts, events, cancel, account, &clock, &|_| true).unwrap()
}

fn run(dir: &Path, account: &mut Account) -> Summary {
    let summary = run_with(dir, account, |_| {});
    assert_eq!(summary.failed, 0);
    assert!(summary.halted.is_none(), "{:?}", summary.halted);
    summary
}

/// The saved uploaded files and code, with their contents.
fn files(dir: &Path) -> BTreeMap<String, String> {
    std::fs::read_dir(dir.join("out"))
        .unwrap()
        .map(|entry| entry.unwrap())
        .map(|entry| (entry.file_name().into_string().unwrap(), entry.path()))
        .filter(|(name, _)| {
            name.ends_with(".fs") || (name.ends_with(".txt") && !name.starts_with("lifeboat-"))
        })
        .map(|(name, path)| (name, std::fs::read_to_string(path).unwrap()))
        .collect()
}

fn rows(dir: &Path) -> Vec<Value> {
    serde_json::from_slice(&std::fs::read(dir.join("out/state.json")).unwrap()).unwrap()
}

/// Makes the progress file one of an older version, which notes no revisions of tabs.
fn as_older_version(dir: &Path) {
    let mut rows = rows(dir);
    for row in &mut rows {
        row.as_object_mut().unwrap().remove("tab");
    }
    resume::store(Some(&dir.join("out/state.json")), &rows).unwrap();
}

#[test]
fn only_what_was_edited_is_fetched_and_written() {
    let dir = tmp_dir("unchanged");
    let mut account = Account::new(30);
    assert_eq!(run(&dir, &mut account).saved, 33);
    assert_eq!(account.fetched(), (30, 1));
    let before = files(&dir);
    assert_eq!(before.len(), 31);
    let bytes = |files: &BTreeMap<String, String>| files.values().map(String::len).sum::<usize>();

    // Without the revisions of the tabs, as it was before: everything is fetched and written.
    let old = tmp_dir("unchanged-before");
    std::fs::remove_dir(&old).unwrap();
    copy(&dir, &old);
    as_older_version(&old);
    account.edit(0, "gear");
    assert_eq!(run(&old, &mut account).saved, 33);
    assert_eq!(account.fetched(), (30, 1));
    assert_eq!(bytes(&files(&old)), 2 * bytes(&before));

    // Now only the Part Studio and the Variable Studio.
    let summary = run(&dir, &mut account);
    assert_eq!((summary.saved, summary.skipped), (2, 31));
    assert_eq!(account.fetched(), (0, 0));
    assert_eq!(files(&dir), before);

    // The third run is just as quick, and so is one after yet another edit.
    let summary = run(&dir, &mut account);
    assert_eq!((summary.saved, summary.skipped), (0, 33));
    assert_eq!(account.fetched(), (0, 0));
    account.edit(0, "gear");
    assert_eq!(run(&dir, &mut account).saved, 2);
    assert_eq!(account.fetched(), (0, 0));
    assert_eq!(files(&dir), before);

    // Each file is checked and shown once, however many revisions of the document it is of.
    assert!(verify(&dir.join("out/state.json")).unwrap().ok());
    let page = std::fs::read_to_string(summary_page_in(&dir.join("out")).unwrap()).unwrap();
    assert_eq!(page.matches("\"./f7.txt\"").count(), 1);
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(old).unwrap();
}

#[test]
fn an_edited_file_is_saved_beside_the_earlier_one() {
    let dir = tmp_dir("unchanged-edited");
    let mut account = Account::new(2);
    run(&dir, &mut account);
    account.edit(0, "f0");
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (1, 0));
    account.edit(0, "code");
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (0, 1));
    let saved = files(&dir);
    assert_eq!(saved.len(), 5);
    assert_eq!(saved["f0.txt"], "content of f0-000\n");
    assert_eq!(saved["f0 (2).txt"], "content of f0-001\n");
    assert_eq!(saved["Doc - Helpers.fs"], "content of code-000\n");
    assert_eq!(saved["Doc - Helpers (2).fs"], "content of code-002\n");
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (0, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_edit_during_the_run_fetches_only_what_it_changed() {
    let dir = tmp_dir("unchanged-late");
    let mut account = Account::new(3);
    run(&dir, &mut account);
    account.edit(0, "f0");
    account.late = Some((false, vec!["gear", "f2"]));
    run(&dir, &mut account);
    assert!(account.late.is_none());
    // `f1` was next after the wait, and the document had another revision then.
    assert_eq!(account.fetched(), (2, 0));
    let saved = files(&dir);
    assert_eq!(saved["f0 (2).txt"], "content of f0-001\n");
    assert_eq!(saved["f2 (2).txt"], "content of f2-003\n");
    assert_eq!(saved.len(), 6, "{saved:?}");
    // `f2` was listed before its edit. What is noted is the revision that was saved.
    let rows = rows(&dir);
    let newest = rows.iter().rfind(|row| row["element"] == "f2").unwrap();
    assert_eq!(newest["microversion"], "m-003");
    assert_eq!(newest["tab"]["revision"], "f2-003");
    account.edit(0, "gear");
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (0, 0));
    assert_eq!(files(&dir), saved);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_link_to_one_file_does_not_fetch_it_after_an_edit_elsewhere() {
    let dir = tmp_dir("unchanged-link");
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts.wait_for_allowance = true;
    let link = format!(
        "https://cad.onshape.com/documents/{}/w/{}/e/{}",
        id(1),
        id(2),
        id(9)
    );
    let mut account = Account::new(2);
    // A link needs an id of Onshape's kind.
    let linked = tab(&id(9), "one.txt", "BLOB");
    account.places[0].tabs.push(linked);
    for (late, outcome) in [(None, (1, 0, 0)), (Some(false), (0, 1, 0))] {
        account.late_list = late;
        account.asked.clear();
        let summary = export_with_transport(
            std::slice::from_ref(&link),
            &opts,
            &|_| {},
            Arc::default(),
            &mut account,
            &TestClock::new(),
        )
        .unwrap();
        let counts = (summary.saved, summary.skipped, summary.failed);
        assert_eq!(counts, outcome);
        assert_eq!(account.fetched(), (outcome.0, 0));
        assert!(account.late_list.is_none());
    }
    assert_eq!(files(&dir).into_keys().collect::<Vec<_>>(), ["one.txt"]);
    let rows = rows(&dir);
    assert_eq!(rows.last().unwrap()["microversion"], "m-001");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_renamed_file_is_saved_under_its_new_name() {
    let dir = tmp_dir("unchanged-renamed");
    let mut account = Account::new(2);
    run(&dir, &mut account);
    // The revision of the tab itself stays what it was.
    account.tab_mut(0, "f0")["name"] = json!("new.txt");
    account.edit(0, "gear");
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (1, 0));
    let saved = files(&dir);
    assert!(saved.contains_key("f0.txt") && saved.contains_key("new.txt"));
    account.edit(0, "gear");
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (0, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_saved_file_that_is_gone_or_has_another_size_does_not_count() {
    let dir = tmp_dir("unchanged-gone");
    let mut account = Account::new(3);
    run(&dir, &mut account);
    std::fs::remove_file(dir.join("out/f0.txt")).unwrap();
    std::fs::write(dir.join("out/f1.txt"), "mine").unwrap();
    account.edit(0, "gear");
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (2, 0));
    let saved = files(&dir);
    assert_eq!(saved["f0.txt"], "content of f0-000\n");
    assert_eq!(saved["f1.txt"], "mine");
    assert_eq!(saved["f1 (2).txt"], "content of f1-000\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn without_a_revision_of_the_tab_the_document_decides() {
    let dir = tmp_dir("unchanged-none");
    let mut account = Account::new(2);
    let remove = |account: &mut Account| {
        for tab in &mut account.places[0].tabs {
            tab.as_object_mut().unwrap().remove("microversionId");
        }
    };
    remove(&mut account);
    run(&dir, &mut account);
    assert!(rows(&dir).iter().all(|row| row.get("tab").is_none()));
    account.edit(0, "gear");
    remove(&mut account);
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (2, 1));
    std::fs::remove_dir_all(dir).unwrap();

    // One that was listed at another revision of the document says nothing about this one.
    let mut row = tab("f0", "f0.txt", "BLOB");
    assert!(unchanged::saved_tab(&row, "now").is_none());
    row["listedAt"] = json!("before");
    assert!(unchanged::saved_tab(&row, "now").is_none());
    let saved = unchanged::saved_tab(&row, "before").unwrap();
    assert_eq!(
        (saved.revision.as_str(), &*saved.name),
        ("f0-000", "f0.txt")
    );
    // Other kinds of tabs can change through other tabs.
    for kind in ["PARTSTUDIO", "ASSEMBLY", "DRAWING", "VARIABLESTUDIO"] {
        row["elementType"] = json!(kind);
        assert!(unchanged::saved_tab(&row, "before").is_none(), "{kind}");
    }
}

#[test]
fn a_workspace_takes_a_plain_file_and_never_one_named_after_another() {
    let dir = tmp_dir("unchanged-workspaces");
    let all = |opts: &mut Options| opts.all_workspaces = true;
    let mut account = Account::new(2);
    account.copy(3, "B", false);
    account.edit(1, "gear");
    assert_eq!(run_with(&dir, &mut account, all).failed, 0);
    // "B" has a revision of its own, but the same files. Its code is found when its turn comes:
    // when "B" was listed, no code was saved yet.
    assert_eq!(account.fetched(), (2, 1));
    assert!(!files(&dir).keys().any(|name| name.contains("workspace")));
    account.edit(1, "f0");
    run_with(&dir, &mut account, all);
    assert_eq!(account.fetched(), (1, 0));
    let changed = account.tab_mut(1, "f0")["microversionId"].clone();
    assert!(files(&dir).contains_key("f0 - workspace B.txt"));
    // Each keeps its own file when either changes elsewhere.
    account.edit(0, "gear");
    account.edit(1, "gear");
    run_with(&dir, &mut account, all);
    assert_eq!(account.fetched(), (0, 0));
    // The default workspace gets the file of "B": it is saved under its plain name.
    account.edit(0, "gear");
    account.tab_mut(0, "f0")["microversionId"] = changed;
    run_with(&dir, &mut account, all);
    assert_eq!(account.fetched(), (1, 0));
    let saved = files(&dir);
    assert_eq!(saved["f0 (2).txt"], saved["f0 - workspace B.txt"]);
    run_with(&dir, &mut account, all);
    assert_eq!(account.fetched(), (0, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_named_version_shares_the_files_that_are_the_same() {
    let dir = tmp_dir("unchanged-version");
    let versions = |opts: &mut Options| opts.named_versions = NamedVersions::All;
    let mut account = Account::new(2);
    account.copy(4, "V1", true);
    account.edit(0, "f1");
    let summary = run_with(&dir, &mut account, versions);
    assert_eq!(summary.failed, 0);
    // Three files in all: `f0` of the version is that of the current state, and so is the code.
    assert_eq!(account.fetched(), (3, 1));
    let saved = files(&dir);
    assert_eq!(saved["Doc - V1 - f1.txt"], "content of f1-000\n");
    assert_eq!(saved.len(), 4, "{saved:?}");
    assert!(verify(&dir.join("out/state.json")).unwrap().ok());
    account.edit(0, "gear");
    run_with(&dir, &mut account, versions);
    assert_eq!(account.fetched(), (0, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_that_two_workspaces_share_is_checked_and_saved_again_once() {
    let dir = tmp_dir("unchanged-shared-gone");
    let mut account = Account::new(1);
    account.copy(3, "B", false);
    account.edit(1, "gear");
    let file = dir.join("out/f0.txt");
    // Somebody removes the file right before the check at the end.
    let events = |event: Event| {
        if matches!(&event, Event::Step { text } if text == "Checking the saved files…") {
            std::fs::remove_file(&file).unwrap();
        }
    };
    let all = |opts: &mut Options| opts.all_workspaces = true;
    let summary = run_watched(&dir, &mut account, all, &events);
    assert_eq!(summary.failed, 0);
    let mut listed = HashSet::new();
    for row in rows(&dir) {
        for path in ["path", "step_path"] {
            listed.extend(row[path].as_str().map(str::to_owned));
        }
    }
    assert_eq!((summary.checked, summary.not_right), (listed.len(), 1));
    // The first download, and the one after the check. "B" takes that file too.
    assert_eq!(account.fetched(), (2, 1));
    let shared = rows(&dir).into_iter().filter(|row| row["element"] == "f0");
    let places: Vec<(Value, Value)> = shared
        .map(|row| (row["microversion"].clone(), row["path"].clone()))
        .collect();
    assert_eq!(places.len(), 2, "{places:?}");
    assert_ne!(places[0].0, places[1].0);
    assert_eq!(places[0].1, places[1].1);
    // A name stays taken for the rest of the run.
    let saved = files(&dir);
    assert_eq!(saved["f0 (2).txt"], "content of f0-000\n");
    assert!(!saved.contains_key("f0.txt"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_version_never_takes_a_later_file_that_got_the_name_of_its_own() {
    let dir = tmp_dir("unchanged-version-name");
    let versions = |opts: &mut Options| opts.named_versions = NamedVersions::All;
    let mut account = Account::new(1);
    account.copy(4, "V1", true);
    assert_eq!(run_with(&dir, &mut account, versions).failed, 0);
    // The version is what the document is now, so it has no files of its own.
    assert_eq!(account.fetched(), (1, 1));
    // The file is removed, and the next revision, of the same size, gets its name.
    std::fs::remove_file(dir.join("out/f0.txt")).unwrap();
    account.edit(0, "f0");
    assert_eq!(run_with(&dir, &mut account, versions).failed, 0);
    assert_eq!(account.fetched(), (2, 0));
    let saved = files(&dir);
    assert_eq!(saved["f0.txt"], "content of f0-001\n");
    assert_eq!(saved["Doc - V1 - f0.txt"], "content of f0-000\n");
    assert_eq!(saved.len(), 3, "{saved:?}");
    assert!(verify(&dir.join("out/state.json")).unwrap().ok());
    // From now on each has its own.
    run_with(&dir, &mut account, versions);
    assert_eq!(account.fetched(), (0, 0));
    assert_eq!(files(&dir), saved);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Copies a backup with everything in it.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn a_moved_or_copied_folder_goes_on_with_its_own_files() {
    let dir = tmp_dir("unchanged-moved");
    let (first, copied, moved) = (dir.join("first"), dir.join("copied"), dir.join("moved"));
    let mut account = Account::new(2);
    run(&first, &mut account);
    let before = files(&first);
    copy(&first, &copied);
    account.edit(0, "gear");
    run(&copied, &mut account);
    assert_eq!(account.fetched(), (0, 0));
    for record in resume::load(Some(&copied.join("out/state.json")))
        .unwrap()
        .iter()
    {
        assert!(below_folder(&record.path, &copied.join("out")).is_some());
    }
    std::fs::rename(&first, &moved).unwrap();
    run(&moved, &mut account);
    assert_eq!(account.fetched(), (0, 0));
    assert_eq!((files(&copied), files(&moved)), (before.clone(), before));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_older_progress_file_is_trusted_only_where_the_document_did_not_change() {
    // The document changed since: the same size and name prove nothing, so once more.
    let dir = tmp_dir("unchanged-older");
    let mut account = Account::new(2);
    run(&dir, &mut account);
    as_older_version(&dir);
    account.edit(0, "gear");
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (2, 1));
    account.edit(0, "gear");
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (0, 0));
    std::fs::remove_dir_all(dir).unwrap();

    // It did not change yet: that run notes the revisions, and the next one uses them.
    let dir = tmp_dir("unchanged-older-same");
    let mut account = Account::new(2);
    run(&dir, &mut account);
    as_older_version(&dir);
    // Only the name changed, which the older version did not note.
    account.tab_mut(0, "f1")["name"] = json!("new.txt");
    let summary = run(&dir, &mut account);
    assert_eq!((summary.saved, summary.skipped), (0, 5));
    let rows = rows(&dir);
    let noted = rows.iter().filter(|row| row["tab"].is_object());
    assert_eq!(noted.count(), 2);
    account.edit(0, "gear");
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (1, 0));
    assert!(files(&dir).contains_key("new.txt"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A row of the progress file as versions before this one read it.
#[derive(Deserialize)]
struct OlderRow {
    #[serde(default)]
    host: String,
    #[serde(flatten)]
    record: OlderRecord,
}
#[derive(Deserialize)]
struct OlderRecord {
    element: String,
    microversion: String,
    path: PathBuf,
    #[serde(default)]
    uploaded: bool,
}

#[test]
fn an_older_version_can_go_on_with_the_folder() {
    let dir = tmp_dir("unchanged-back");
    let mut account = Account::new(2);
    run(&dir, &mut account);
    account.edit(0, "gear");
    run(&dir, &mut account);
    let bytes = std::fs::read(dir.join("out/state.json")).unwrap();
    let rows: Vec<OlderRow> = serde_json::from_slice(&bytes).unwrap();
    // It finds each file at the newest revision of the document too, so it fetches none again.
    for element in ["f0", "f1", "code"] {
        let mut records = rows.iter().map(|row| &row.record);
        let current = records.find(|r| r.element == element && r.microversion == "m-001");
        let current = current.unwrap();
        assert!(current.uploaded && current.path.is_file());
    }
    assert!(rows.iter().all(|row| row.host.is_empty()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_export_that_was_stopped_goes_on_without_the_unchanged_files() {
    let dir = tmp_dir("unchanged-stopped");
    let mut account = Account::new(6);
    run(&dir, &mut account);
    for file in ["f1", "f3", "f5"] {
        account.edit(0, file);
    }
    account.stop = Some((1, Arc::default()));
    let summary = run_with(&dir, &mut account, |_| {});
    assert!(summary.stopped);
    let first = account.fetched().0;
    assert!(first < 3, "{first}");
    account.stop = None;
    run(&dir, &mut account);
    // The download that was stopped is the only one that can come twice.
    let second = account.fetched().0;
    assert!((3..=4).contains(&(first + second)), "{first} and {second}");
    let saved = files(&dir);
    let numbered = saved.keys().filter(|name| name.contains(" (2)")).count();
    assert_eq!((saved.len(), numbered), (10, 3));
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (0, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_power_cut_at_any_file_leaves_nothing_to_save_twice() {
    let mut step = 0;
    loop {
        let dir = tmp_dir(&format!("unchanged-power-{step}"));
        let mut account = Account::new(2);
        run(&dir, &mut account);
        account.edit(0, "f0");
        account.edit(0, "code");
        fault::DIE.with(|die| die.set(Some(step)));
        let cut = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(&dir, &mut account);
        }));
        fault::DIE.with(|die| die.set(None));
        fault::revive();
        run(&dir, &mut account);
        // What was taken over after the cut has its revision too.
        account.edit(0, "gear");
        run(&dir, &mut account);
        assert_eq!(account.fetched(), (0, 0), "cut at step {step}");
        let names: Vec<String> = files(&dir).into_keys().collect();
        let wanted = [
            "Doc - Helpers (2).fs",
            "Doc - Helpers.fs",
            "f0 (2).txt",
            "f0.txt",
            "f1.txt",
        ];
        assert_eq!(names, wanted, "cut at step {step}");
        std::fs::remove_dir_all(dir).unwrap();
        match cut {
            Ok(()) => break,
            Err(panic) if panic.is::<fault::Died>() => step += 1,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }
    assert!(step >= 4, "only {step} steps");
}

const LAST: &str = "partstudios/gear/bodydetails/1.json";

/// The histories of the Part Studio, the oldest record first, without repeats.
fn histories(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for row in rows(dir).iter().filter(|row| row["element"] == "gear") {
        let path = PathBuf::from(row["path"].as_str().unwrap());
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

fn member(path: &Path, name: &str) -> Value {
    serde_json::from_slice(&bundle::read_member(path, name).unwrap().unwrap()).unwrap()
}

/// Makes the one history and its record what version 0.2.0 wrote: its last snapshot is not known
/// to be the one after the last step.
fn with_short_history(dir: &Path) -> PathBuf {
    let path = histories(dir).remove(0);
    let last = json!({"bodies": []}).to_string().into_bytes();
    let mut manifest = member(&path, "manifest.json");
    manifest["fetcher"] = json!("onshape-export 0.2.0");
    let source = &mut manifest["file_sources"][LAST];
    source["size"] = json!(last.len());
    source["crc32"] = json!(bundle::crc32(&last));
    let manifest = serde_json::to_vec(&manifest).unwrap();
    let replaced = [
        ("manifest.json".to_owned(), manifest),
        (LAST.to_owned(), last),
    ];
    let mut out = Vec::new();
    bundle::rewrite(&path, &replaced, None, &mut out, &|| Ok(())).unwrap();
    std::fs::write(&path, &out).unwrap();
    let mut rows = rows(dir);
    let row = rows.iter_mut().find(|row| row["element"] == "gear");
    let row = row.unwrap().as_object_mut().unwrap();
    assert_eq!(row.remove("end_checked"), Some(json!(true)));
    row.insert("file_size".into(), json!(out.len()));
    resume::store(Some(&dir.join("out/state.json")), &rows).unwrap();
    path
}

#[test]
fn a_short_history_is_completed_beside_files_that_did_not_change() {
    let whole = json!({"bodies": ["after the last step"]});
    let short = |dir: &Path| {
        let report = verify(&dir.join("out/state.json")).unwrap();
        assert!(report.ok());
        (report.short_histories, report.short_older_histories)
    };
    // Nothing changed. The history still counts as not up to date, and only it is asked for.
    let dir = tmp_dir("unchanged-short");
    let mut account = Account::new(2);
    run(&dir, &mut account);
    let path = with_short_history(&dir);
    let before = files(&dir);
    assert_eq!(short(&dir), (1, 0));
    let summary = run(&dir, &mut account);
    assert_eq!((summary.saved, summary.skipped), (1, 4));
    assert_eq!(account.fetched(), (0, 0));
    let snapshots = |account: &Account| {
        let asked = account.asked.iter();
        asked.filter(|path| path.ends_with("/bodydetails")).count()
    };
    assert_eq!(snapshots(&account), 1);
    assert_eq!(histories(&dir), [path.clone()]);
    assert_eq!(member(&path, LAST), whole);
    assert_eq!(short(&dir), (0, 0));
    assert_eq!(files(&dir), before);
    // Once is enough, and the files keep what was noted with them.
    assert_eq!(run(&dir, &mut account).skipped, 5);
    assert_eq!((snapshots(&account), account.fetched()), (0, (0, 0)));
    account.edit(0, "gear");
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (0, 0));
    assert_eq!(files(&dir), before);
    std::fs::remove_dir_all(dir).unwrap();

    // Only an uploaded file was edited. The Part Studio kept its own revision, but its short
    // history never stands for the new one: that is saved as a whole.
    let dir = tmp_dir("unchanged-short-edited");
    let mut account = Account::new(2);
    run(&dir, &mut account);
    let path = with_short_history(&dir);
    account.edit(0, "f0");
    run(&dir, &mut account);
    assert_eq!(account.fetched(), (1, 0));
    let all = histories(&dir);
    assert_eq!((all.len(), &all[0]), (2, &path));
    assert_eq!(member(&all[1], LAST), whole);
    assert_eq!(short(&dir), (0, 1));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_that_got_its_type_back_is_known_again() {
    for typed in [true, false] {
        let dir = tmp_dir(&format!("unchanged-type-{typed}"));
        let mut account = Account::new(1);
        account.tab_mut(0, "f0")["name"] = json!("LEAFLET");
        account.tab_mut(0, "f0")["start"] = json!("%PDF-1.5 ");
        run(&dir, &mut account);
        let (named, bare) = (dir.join("out/LEAFLET.pdf"), dir.join("out/LEAFLET"));
        let bytes = std::fs::read(&named).unwrap();
        as_older_version(&dir);
        if !typed {
            // Up to version 0.2.0 the file was saved without its type.
            std::fs::rename(&named, &bare).unwrap();
            let mut rows = rows(&dir);
            let row = rows.iter_mut().find(|row| row["element"] == "f0");
            row.unwrap()["path"] = json!(bare);
            resume::store(Some(&dir.join("out/state.json")), &rows).unwrap();
        }
        // Nothing changed, so nothing is asked for in either case.
        run(&dir, &mut account);
        assert_eq!(account.fetched(), (0, 0));
        account.edit(0, "gear");
        run(&dir, &mut account);
        assert_eq!(account.fetched(), (usize::from(!typed), 0));
        assert_eq!(std::fs::read(&named).unwrap(), bytes);
        assert_eq!(bare.exists(), !typed);
        account.edit(0, "gear");
        run(&dir, &mut account);
        assert_eq!(account.fetched(), (0, 0));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
