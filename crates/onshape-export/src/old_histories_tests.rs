//! Histories saved by earlier versions while the end mark was up, of designs that never change again.
use super::old_histories::{look, Look, Short};
use super::waiting_tests::{answer, id, limit, write_download, TestClock};
use super::*;
use crate::test_support::tmp_dir;

const STEPS: usize = 2;

/// One document with one Part Studio of two steps. The end mark is after `bar` of them.
struct Account {
    bar: Option<usize>,
    /// The second step, and what Onshape says of it.
    last: Value,
    status: &'static str,
    /// Every request for a snapshot is over the limit.
    limited: bool,
    revision: &'static str,
    /// The revision of the tab, when only the rest of the document changed since.
    tab: Option<&'static str>,
    refuse: bool,
    /// Answered instead of the next snapshot.
    instead: Option<Response>,
    /// The revision after the first answer that asks to wait.
    then: Option<&'static str>,
    asked: Vec<String>,
}
impl Account {
    fn new(bar: Option<usize>) -> Self {
        Self {
            bar,
            last: step("b", "NEW"),
            status: "OK",
            limited: false,
            revision: "one",
            tab: None,
            refuse: false,
            instead: None,
            then: None,
            asked: Vec::new(),
        }
    }
    fn count(&self, end: &str) -> usize {
        self.asked.iter().filter(|path| path.ends_with(end)).count()
    }
}
/// An extrude. One that adds to a part asks for no snapshot of its own.
fn step(id: &str, operation: &str) -> Value {
    json!({"featureType": "extrude", "featureId": id, "namespace": "",
        "parameters": [{"parameterId": "operationType", "value": operation}]})
}
fn snapshot(steps: usize) -> Value {
    json!({"bodies": vec!["body"; steps], "steps": steps})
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
        query: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.asked.push(path.to_owned());
        let value = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"})
        } else if path == "/documents" {
            json!({"next": null, "items": [
                {"id": id(1), "name": "Doc", "defaultWorkspace": {"id": id(2)}}]})
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": self.revision})
        } else if path.ends_with("/elements") {
            json!([{"id": "gear", "name": "Gear", "elementType": "PARTSTUDIO",
                "microversionId": format!("gear {}", self.tab.unwrap_or(self.revision))}])
        } else if path.ends_with("/features") {
            let mut list = json!({"serializationVersion": "1.2.3",
                "features": [step("a", "NEW"), self.last],
                "featureStates": {"b": {"featureStatus": self.status}}});
            if let Some(bar) = self.bar {
                list["rollbackIndex"] = json!(bar);
            }
            list
        } else if path.starts_with("/parts/") {
            json!([{"partId": "p"}])
        } else if path.ends_with("/featurescript") {
            json!({"result": {"bodies": 1}})
        } else if path.ends_with("/bodydetails") {
            if self.limited {
                return limit(86_400).unwrap();
            }
            if self.refuse {
                return answer(404, "{}".into(), None).unwrap();
            }
            if let Some(answer) = self.instead.take() {
                self.revision = self.then.take().unwrap_or(self.revision);
                return Ok(answer);
            }
            let bar = query.split('&').next().unwrap();
            let bar = bar.strip_prefix("rollbackBarIndex=").unwrap();
            snapshot(bar.parse().unwrap())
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

fn options(dir: &Path, shapes_first: bool) -> Options {
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts.wait_for_allowance = true;
    opts.shapes_first = shapes_first;
    opts
}
fn run(opts: &Options, account: &mut Account) -> Summary {
    account.asked.clear();
    let clock = TestClock::new();
    export_all_with_transport(opts, &|_| {}, Arc::default(), account, &clock, &|_| true).unwrap()
}
fn histories(dir: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(dir.join("out")).unwrap();
    files
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "onshape-bundle"))
        .collect()
}
fn member(path: &Path, name: &str) -> Value {
    serde_json::from_slice(&bundle::read_member(path, name).unwrap().unwrap()).unwrap()
}
const LAST: &str = "partstudios/gear/bodydetails/2.json";

/// Makes the saved history and its record what version 0.2.0 wrote.
fn as_saved_by_0_2_0(dir: &Path, bar: Option<usize>) -> PathBuf {
    let path = histories(dir).remove(0);
    let last = snapshot(bar.unwrap_or(1)).to_string().into_bytes();
    let mut manifest = member(&path, "manifest.json");
    manifest["fetcher"] = json!("onshape-export 0.2.0");
    let tab = manifest["elements"][0].as_object_mut().unwrap();
    tab.remove("end_mark");
    let source = &mut manifest["file_sources"][LAST];
    source["size"] = json!(last.len());
    source["crc32"] = json!(bundle::crc32(&last));
    let replaced = [
        (
            "manifest.json".to_owned(),
            serde_json::to_vec(&manifest).unwrap(),
        ),
        (LAST.to_owned(), last),
    ];
    let mut out = Vec::new();
    bundle::rewrite(&path, &replaced, None, &mut out, &|| Ok(())).unwrap();
    std::fs::write(&path, &out).unwrap();
    let state = dir.join("out/state.json");
    let mut rows: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    let row = rows[0].as_object_mut().unwrap();
    assert_eq!(row.remove("end_checked"), Some(json!(true)));
    row.remove("end_mark");
    row.remove("finish_checked");
    row.insert("file_size".into(), json!(out.len()));
    std::fs::write(&state, rows.to_string()).unwrap();
    path
}
fn record(dir: &Path) -> Value {
    let rows = std::fs::read(dir.join("out/state.json")).unwrap();
    let mut rows: Vec<Value> = serde_json::from_slice(&rows).unwrap();
    assert_eq!(rows.len(), 1);
    rows.remove(0)
}
fn page(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("out/index.html")).unwrap()
}
/// Every member but the two that a repair changes.
fn others(path: &Path) -> Vec<Vec<u8>> {
    let manifest = member(path, "manifest.json");
    let sources = manifest["file_sources"].as_object().unwrap();
    let names = sources
        .keys()
        .filter(|name| *name != LAST && *name != "manifest.json");
    names
        .map(|name| bundle::read_member(path, name).unwrap().unwrap())
        .collect()
}

#[test]
fn a_short_history_of_an_unchanged_design_is_completed_with_one_request() {
    for (shapes_first, bar) in [(false, Some(1)), (true, Some(1)), (true, None)] {
        let dir = tmp_dir(&format!("short-{shapes_first}-{}", bar.is_some()));
        let opts = options(&dir, shapes_first);
        let mut account = Account::new(bar);
        assert_eq!(run(&opts, &mut account).saved, 1);
        let path = as_saved_by_0_2_0(&dir, bar);
        let before = others(&path);
        let short = Short {
            steps: STEPS,
            end_mark: bar.map(|bar| [bar, STEPS]),
            missing: false,
        };
        assert_eq!(look(&path), Ok(Look::Short(short)));
        let folder = check_folder(
            &dir.join("out"),
            "state.json",
            &AtomicBool::new(false),
            &mut |_, _| {},
        );
        let folder = folder.unwrap();
        assert_eq!((folder.bad.len(), folder.short_histories), (0, 1));

        let summary = run(&opts, &mut account);
        assert_eq!((summary.saved, summary.failed), (1, 0));
        assert_eq!(summary.not_right, 0);
        // The slow requests are not made again.
        assert_eq!(account.count("/bodydetails"), 1);
        for end in ["/features", "/featurescript", "/export/step", "/sketches"] {
            assert_eq!(account.count(end), 0, "{end}");
        }
        assert_eq!(histories(&dir), [path.clone()]);
        assert_eq!(member(&path, LAST), snapshot(STEPS));
        assert_eq!(others(&path), before);
        let manifest = member(&path, "manifest.json");
        assert_eq!(manifest["fetcher"], "onshape-export 0.2.0");
        assert!(manifest["repaired_by"].is_string());
        assert_eq!(resume::end_mark_of(&path), short.end_mark);
        let row = record(&dir);
        assert_eq!(row["end_checked"], true);
        assert!(row["step_path"].is_string());
        let report = verify::verify(&dir.join("out/state.json")).unwrap();
        assert!(report.ok());
        assert_eq!(report.short_histories, 0);

        // Once is enough.
        assert_eq!(run(&opts, &mut account).skipped, 1);
        assert_eq!(account.count("/bodydetails"), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn the_page_of_a_completed_history_is_made_again_unless_a_person_changed_it() {
    for (shapes_first, theirs) in [(false, false), (true, false), (true, true)] {
        let dir = tmp_dir(&format!("short-page-{shapes_first}-{theirs}"));
        let opts = options(&dir, shapes_first);
        let mut account = Account::new(Some(1));
        run(&opts, &mut account);
        let path = as_saved_by_0_2_0(&dir, Some(1));
        let page = history_page::beside(&path);
        std::fs::remove_file(&page).unwrap();
        let made = history_page::make(&path, &|_| false);
        assert_eq!(made, Ok(history_page::Made::Written));
        let mut before = std::fs::read_to_string(&page).unwrap();
        assert!(before.contains("only as far as step 1 of 2"));
        if theirs {
            before.push_str("<!-- mine -->");
            std::fs::write(&page, &before).unwrap();
        }
        // The dates say nothing: the page looks newer than the history will be.
        let file = std::fs::File::options().write(true).open(&page).unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(3600))
            .unwrap();
        drop(file);
        assert!(!history_page::lacks_page(&path));

        assert_eq!(run(&opts, &mut account).saved, 1);
        assert_eq!(member(&path, LAST), snapshot(STEPS));
        // The page costs no request.
        assert_eq!(account.count("/bodydetails"), 1);
        assert_eq!(account.count("/features"), 0);
        assert!(!history_page::lacks_page(&path));
        let after = std::fs::read_to_string(&page).unwrap();
        assert_eq!(after == before, theirs);

        // An export without a change writes nothing again and asks for nothing more.
        let date = std::fs::metadata(&page).unwrap().modified().unwrap();
        assert_eq!(run(&opts, &mut account).skipped, 1);
        assert_eq!(account.count("/bodydetails"), 0);
        assert_eq!(account.count("/features"), 0);
        assert_eq!(std::fs::metadata(&page).unwrap().modified().unwrap(), date);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_history_with_its_end_mark_at_the_end_is_only_looked_at() {
    let dir = tmp_dir("mark-at-the-end");
    let opts = options(&dir, true);
    let mut account = Account::new(Some(STEPS));
    run(&opts, &mut account);
    let path = as_saved_by_0_2_0(&dir, Some(STEPS));
    let before = std::fs::read(&path).unwrap();
    assert_eq!(run(&opts, &mut account).skipped, 1);
    assert_eq!(account.count("/bodydetails"), 0);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(record(&dir)["end_checked"], true);
    assert!(page(&dir).contains("\"complete\""));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_history_that_cannot_be_completed_never_looks_complete_and_is_tried_again() {
    let dir = tmp_dir("short-refused");
    let opts = options(&dir, true);
    let mut account = Account::new(Some(1));
    run(&opts, &mut account);
    let path = as_saved_by_0_2_0(&dir, Some(1));
    let before = std::fs::read(&path).unwrap();
    account.refuse = true;
    let summary = run(&opts, &mut account);
    assert_eq!((summary.saved, summary.failed), (0, 1));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(record(&dir)["end_checked"].is_null());
    assert!(page(&dir).contains("\"failed\""));
    assert!(!page(&dir).contains("\"complete\""));
    account.refuse = false;
    assert_eq!(run(&opts, &mut account).saved, 1);
    assert_eq!(member(&path, LAST), snapshot(STEPS));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_answer_without_bodies_is_no_snapshot() {
    for text in ["{}", "[]", r#"{"message": "no"}"#, "<html>"] {
        let dir = tmp_dir("short-no-bodies");
        let opts = options(&dir, true);
        let mut account = Account::new(Some(1));
        run(&opts, &mut account);
        let path = as_saved_by_0_2_0(&dir, Some(1));
        let before = std::fs::read(&path).unwrap();
        account.instead = Some(answer(200, text.into(), None).unwrap().unwrap());
        run(&opts, &mut account);
        // Either tried again with the right answer, or left as it was.
        if record(&dir)["end_checked"] == true {
            assert_eq!(member(&path, LAST), snapshot(STEPS), "{text}");
        } else {
            assert_eq!(std::fs::read(&path).unwrap(), before, "{text}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_wait_for_a_limit_holds_a_repair_up_and_no_more() {
    for then in [None, Some("two")] {
        let dir = tmp_dir(&format!("short-waits-{}", then.is_some()));
        let opts = options(&dir, true);
        let mut account = Account::new(Some(1));
        run(&opts, &mut account);
        let path = as_saved_by_0_2_0(&dir, Some(1));
        let before = std::fs::read(&path).unwrap();
        account.instead = Some(limit(60).unwrap().unwrap());
        account.then = then;
        let summary = run(&opts, &mut account);
        assert_eq!((summary.saved, summary.failed), (1, 0));
        let all = histories(&dir);
        if then.is_some() && all.len() == 2 {
            // The design changed meanwhile: that revision is saved as a whole.
            assert_eq!(std::fs::read(&path).unwrap(), before);
            let new = all.iter().find(|file| **file != path).unwrap();
            assert_eq!(member(new, LAST), snapshot(STEPS));
        } else {
            assert_eq!(all, [path.clone()]);
            assert_eq!(member(&path, LAST), snapshot(STEPS));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_changed_design_is_saved_as_a_whole_beside_its_short_history() {
    let dir = tmp_dir("short-changed");
    let opts = options(&dir, true);
    let mut account = Account::new(Some(1));
    run(&opts, &mut account);
    let old = as_saved_by_0_2_0(&dir, Some(1));
    let before = std::fs::read(&old).unwrap();
    account.revision = "two";
    assert_eq!(run(&opts, &mut account).saved, 1);
    assert_eq!(std::fs::read(&old).unwrap(), before);
    let all = histories(&dir);
    assert_eq!(all.len(), 2);
    let new = all.iter().find(|path| **path != old).unwrap();
    assert_eq!(member(new, LAST), snapshot(STEPS));
    assert_eq!(look(new), Ok(Look::Whole(Some([1, STEPS]))));
    // Nothing can complete the old one, and the later one has everything.
    let report = verify::verify(&dir.join("out/state.json")).unwrap();
    assert!(report.ok());
    let short = (report.short_histories, report.short_older_histories);
    assert_eq!(short, (0, 1));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_damaged_short_history_is_saved_anew() {
    let dir = tmp_dir("short-damaged");
    let opts = options(&dir, true);
    let mut account = Account::new(Some(1));
    run(&opts, &mut account);
    let path = as_saved_by_0_2_0(&dir, Some(1));
    // One byte of a file that the look does not read.
    let mut bytes = std::fs::read(&path).unwrap();
    let at = bytes
        .windows(17)
        .position(|w| w == b"END-ISO-10303-21;")
        .unwrap();
    bytes[at] = b'X';
    std::fs::write(&path, &bytes).unwrap();
    let summary = run(&opts, &mut account);
    assert_eq!((summary.saved, summary.failed), (1, 0));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(histories(&dir).len(), 2);
    let kept = record(&dir);
    assert_ne!(kept["path"].as_str().map(Path::new), Some(path.as_path()));
    assert_eq!(kept["end_checked"], true);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_kill_while_a_history_is_completed_leaves_one_right_file() {
    // The snapshot is replaced in one, and added to the other.
    for missing in [false, true] {
        kill_at_every_step(missing);
    }
}
fn kill_at_every_step(missing: bool) {
    let mut step = 0;
    loop {
        let dir = tmp_dir(&format!("short-killed-{missing}-{step}"));
        let mut opts = options(&dir, true);
        let mut account = if missing {
            adding(Some(1))
        } else {
            Account::new(Some(1))
        };
        run(&opts, &mut account);
        let path = if missing {
            without_the_finished_shape(&dir, "0.2.2", true)
        } else {
            as_saved_by_0_2_0(&dir, Some(1))
        };
        // So nothing but the list of arriving files can bring the STEP file back into the record.
        opts.save_step = false;
        fault::DIE.with(|die| die.set(Some(step)));
        let killed =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&opts, &mut account)));
        fault::DIE.with(|die| die.set(None));
        fault::revive();
        let done = killed.is_ok();
        if let Err(panic) = killed {
            if !panic.is::<fault::Died>() {
                std::panic::resume_unwind(panic);
            }
            assert_eq!(run(&opts, &mut account).failed, 0, "step {step}");
        }
        assert_eq!(histories(&dir), [path.clone()], "step {step}");
        assert_eq!(member(&path, LAST), snapshot(STEPS), "step {step}");
        assert!(!history_page::lacks_page(&path), "step {step}");
        assert_eq!(member(&path, INDEX), json!([0, 1, 2]), "step {step}");
        let row = record(&dir);
        assert_eq!(row["end_checked"], true, "step {step}");
        assert_eq!(row["finish_checked"], true, "step {step}");
        assert!(row["step_path"].is_string(), "step {step}");
        std::fs::remove_dir_all(dir).unwrap();
        if done {
            assert!(step > 1);
            break;
        }
        step += 1;
    }
}

#[test]
fn versions_that_ask_for_the_end_are_told_apart() {
    let dir = tmp_dir("fetchers");
    let path = dir.join("a.onshape-bundle");
    for (fetcher, short) in [
        ("onshape-export 0.1.9", true),
        ("onshape-export 0.2.0", true),
        ("onshape-export 0.2.1", false),
        ("onshape-export 0.10.0", false),
        ("onshape-export 1.0.0-beta.1", false),
        ("another tool", true),
        ("", true),
    ] {
        let part = |name: &str, value: Value| (name.to_owned(), value.to_string().into_bytes());
        let files = [
            part(
                "manifest.json",
                json!({"fetcher": fetcher, "root_element": "e",
                    "file_sources": {"partstudios/e/bodydetails/1.json": {}}}),
            ),
            part("partstudios/e/features.json", json!({"features": [{}]})),
            part("partstudios/e/bodydetails/index.json", json!([0, 1])),
        ];
        std::fs::write(&path, bundle::zip(&files)).unwrap();
        let found = look(&path).unwrap();
        assert_eq!(matches!(found, Look::Short(_)), short, "{fetcher}");
    }
    // Nothing but sketches or suppressed steps: there is no snapshot, and none is missing.
    let part = |name: &str, value: Value| (name.to_owned(), value.to_string().into_bytes());
    let mut files = vec![
        part("manifest.json", json!({"root_element": "e"})),
        part("partstudios/e/features.json", json!({"features": [{}]})),
    ];
    std::fs::write(&path, bundle::zip(&files)).unwrap();
    assert_eq!(look(&path), Ok(Look::Whole(None)));
    // A last snapshot that the manifest does not know cannot be replaced.
    files.push(part("partstudios/e/bodydetails/index.json", json!([1])));
    std::fs::write(&path, bundle::zip(&files)).unwrap();
    assert_eq!(look(&path), Ok(Look::Damaged));
    std::fs::write(&path, b"not an archive").unwrap();
    assert_eq!(look(&path), Ok(Look::Damaged));
    std::fs::remove_dir_all(dir).unwrap();
}

/// The members of a saved history in their order, with their contents.
fn members(path: &Path) -> Vec<(String, Vec<u8>)> {
    let bytes = std::fs::read(path).unwrap();
    let mut all = Vec::new();
    let mut at = 0;
    while bytes[at..at + 4] == 0x0403_4b50_u32.to_le_bytes() {
        let size = u32::from_le_bytes(bytes[at + 18..at + 22].try_into().unwrap()) as usize;
        let name = usize::from(u16::from_le_bytes([bytes[at + 26], bytes[at + 27]]));
        let data = at + 30 + name;
        let name = String::from_utf8(bytes[at + 30..data].to_vec()).unwrap();
        all.push((name, bytes[data..data + size].to_vec()));
        at = data + size;
    }
    all
}
const INDEX: &str = "partstudios/gear/bodydetails/index.json";

/// Makes the saved history what `version` wrote when the last step asked for no snapshot. From
/// 0.2.1 on the file names the mark. `looked`: version 0.2.1 or later already looked at it.
fn without_the_finished_shape(dir: &Path, version: &str, looked: bool) -> PathBuf {
    let path = histories(dir).remove(0);
    let mut all = members(&path);
    all.retain(|(name, _)| name != LAST);
    let index = b"[0,1]".to_vec();
    let mut manifest = member(&path, "manifest.json");
    let mark = manifest["elements"][0]["end_mark"].clone();
    manifest["fetcher"] = json!(format!("onshape-export {version}"));
    if version == "0.2.0" {
        let tab = manifest["elements"][0].as_object_mut().unwrap();
        tab.remove("end_mark");
    }
    let sources = manifest["file_sources"].as_object_mut().unwrap();
    assert!(sources.remove(LAST).is_some());
    sources[INDEX]["size"] = json!(index.len());
    sources[INDEX]["crc32"] = json!(bundle::crc32(&index));
    for (name, bytes) in &mut all {
        if name == "manifest.json" {
            *bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        } else if name == INDEX {
            bytes.clone_from(&index);
        }
    }
    let out = bundle::zip(&all);
    std::fs::write(&path, &out).unwrap();
    let state = dir.join("out/state.json");
    let mut rows: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    let row = rows[0].as_object_mut().unwrap();
    assert_eq!(row.remove("finish_checked"), Some(json!(true)));
    assert_eq!(row["end_checked"], true);
    assert_eq!(row["end_mark"], json!([mark["after_step"], mark["steps"]]));
    if !looked {
        row.remove("end_checked");
        row.remove("end_mark");
    }
    row.insert("file_size".into(), json!(out.len()));
    std::fs::write(&state, rows.to_string()).unwrap();
    path
}
/// An account whose last step adds to a part, and is after the end mark.
fn adding(bar: Option<usize>) -> Account {
    let mut account = Account::new(bar);
    account.last = step("b", "ADD");
    account
}
fn short_histories(dir: &Path) -> usize {
    let report = verify::verify(&dir.join("out/state.json")).unwrap();
    assert!(report.ok());
    let cancel = AtomicBool::new(false);
    let folder = check_folder(&dir.join("out"), "state.json", &cancel, &mut |_, _| {}).unwrap();
    assert_eq!(folder.short_histories, report.short_histories);
    report.short_histories
}

#[test]
fn a_fresh_history_has_the_finished_shape_whatever_the_last_step_is() {
    let fillet = json!({"featureType": "fillet", "featureId": "b", "parameters": []});
    let mut suppressed = step("b", "NEW");
    suppressed["suppressed"] = json!(true);
    for (name, bar, last, status) in [
        ("add", 1, step("b", "ADD"), "OK"),
        ("start", 0, step("b", "ADD"), "OK"),
        ("suppressed", 1, suppressed, "OK"),
        ("failing", 1, fillet, "ERROR"),
    ] {
        let dir = tmp_dir(&format!("finished-{name}"));
        let opts = options(&dir, true);
        let mut account = Account::new(Some(bar));
        (account.last, account.status) = (last, status);
        assert_eq!(run(&opts, &mut account).saved, 1, "{name}");
        let path = histories(&dir).remove(0);
        // The two of the first step, and one more.
        assert_eq!(account.count("/bodydetails"), 3, "{name}");
        assert_eq!(member(&path, INDEX), json!([0, 1, 2]), "{name}");
        assert_eq!(member(&path, LAST), snapshot(STEPS), "{name}");
        assert_eq!(resume::end_mark_of(&path), Some([bar, STEPS]), "{name}");
        assert_eq!(look(&path), Ok(Look::Whole(Some([bar, STEPS]))), "{name}");
        assert_eq!(short_histories(&dir), 0, "{name}");
        let page = page(&dir);
        assert!(page.contains("\"end_mark\""), "{name}");
        assert!(page.contains(&format!("step {bar} of 2")), "{name}");
        assert!(page.contains("The saved history has the finished shape."));

        assert_eq!(run(&opts, &mut account).skipped, 1, "{name}");
        assert_eq!(account.count("/bodydetails"), 0, "{name}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_design_without_an_end_mark_before_its_end_asks_for_nothing_more() {
    for bar in [None, Some(STEPS)] {
        let dir = tmp_dir(&format!("no-mark-{}", bar.is_some()));
        let opts = options(&dir, true);
        let mut account = adding(bar);
        assert_eq!(run(&opts, &mut account).saved, 1);
        assert_eq!(account.count("/bodydetails"), 2);
        let path = histories(&dir).remove(0);
        assert_eq!(member(&path, INDEX), json!([0, 1]));
        assert_eq!(look(&path), Ok(Look::Whole(None)));
        assert!(record(&dir)["finish_checked"].is_null());
        assert_eq!(run(&opts, &mut account).skipped, 1);
        assert_eq!(account.count("/bodydetails"), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_history_without_the_finished_shape_becomes_what_a_fresh_save_writes() {
    for (version, looked, shapes_first) in [
        ("0.2.0", false, true),
        ("0.2.0", true, true),
        ("0.2.1", true, false),
        ("0.2.2", true, true),
        ("0.2.2", false, true),
    ] {
        let name = format!("{version}-{looked}");
        let dir = tmp_dir(&format!("unfinished-{name}"));
        let opts = options(&dir, shapes_first);
        let mut account = adding(Some(1));
        run(&opts, &mut account);
        let fresh = members(&histories(&dir)[0]);
        let path = without_the_finished_shape(&dir, version, looked);
        let short = Short {
            steps: STEPS,
            end_mark: Some([1, STEPS]),
            missing: true,
        };
        assert_eq!(look(&path), Ok(Look::Short(short)), "{name}");
        assert_eq!(short_histories(&dir), 1, "{name}");

        let summary = run(&opts, &mut account);
        assert_eq!((summary.saved, summary.failed), (1, 0), "{name}");
        assert_eq!(summary.not_right, 0, "{name}");
        assert_eq!(account.count("/bodydetails"), 1, "{name}");
        for end in ["/features", "/featurescript", "/export/step", "/sketches"] {
            assert_eq!(account.count(end), 0, "{name} {end}");
        }
        assert_eq!(histories(&dir), [path.clone()], "{name}");
        // The same files in the same order. Only the manifest says that it was completed.
        let completed = members(&path);
        assert!(completed[1..] == fresh[1..], "{name}");
        let [mut now, mut then] = [&completed, &fresh].map(|all| {
            assert_eq!(all[0].0, "manifest.json");
            serde_json::from_slice::<Value>(&all[0].1).unwrap()
        });
        let now_keys = now.as_object_mut().unwrap();
        assert!(now_keys.remove("repaired_by").is_some(), "{name}");
        let fetcher = now_keys.remove("fetcher").unwrap();
        assert_eq!(fetcher, format!("onshape-export {version}"));
        then.as_object_mut().unwrap().remove("fetcher");
        assert_eq!(now, then, "{name}");
        assert_eq!(short_histories(&dir), 0, "{name}");
        assert_eq!(record(&dir)["finish_checked"], true, "{name}");
        assert!(page(&dir).contains("The saved history has the finished shape."));

        // Once is enough.
        assert_eq!(run(&opts, &mut account).skipped, 1, "{name}");
        assert_eq!(account.count("/bodydetails"), 0, "{name}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_refusal_or_a_limit_leaves_a_history_without_the_finished_shape_as_it_was() {
    for limited in [false, true] {
        let dir = tmp_dir(&format!("unfinished-refused-{limited}"));
        let mut opts = options(&dir, true);
        let mut account = adding(Some(1));
        run(&opts, &mut account);
        let path = without_the_finished_shape(&dir, "0.2.2", true);
        let before = std::fs::read(&path).unwrap();
        // Without waiting, a limit ends the run, with or without an error.
        opts.wait_for_allowance = !limited;
        (account.limited, account.refuse) = (limited, !limited);
        account.asked.clear();
        let clock = TestClock::new();
        let cancel = Arc::default();
        let _ = export_all_with_transport(&opts, &|_| {}, cancel, &mut account, &clock, &|_| true);
        assert!(account.count("/bodydetails") > 0);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(histories(&dir), [path.clone()]);
        assert!(record(&dir)["finish_checked"].is_null());
        assert_eq!(short_histories(&dir), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_reused_history_without_the_finished_shape_gives_a_new_one_that_has_it() {
    let dir = tmp_dir("unfinished-reused");
    let opts = options(&dir, true);
    let mut account = adding(Some(1));
    run(&opts, &mut account);
    let old = without_the_finished_shape(&dir, "0.2.2", true);
    let before = std::fs::read(&old).unwrap();
    // Another tab of the document changed, so the answers about this one are used again.
    (account.revision, account.tab) = ("two", Some("one"));
    assert_eq!(run(&opts, &mut account).saved, 1);
    for end in ["/features", "/featurescript"] {
        assert_eq!(account.count(end), 0, "{end}");
    }
    // The two that are compared with the earlier ones, and the finished shape.
    assert_eq!(account.count("/bodydetails"), 3);
    assert_eq!(std::fs::read(&old).unwrap(), before);
    let all = histories(&dir);
    assert_eq!(all.len(), 2);
    let new = all.iter().find(|path| **path != old).unwrap();
    assert_eq!(member(new, INDEX), json!([0, 1, 2]));
    assert_eq!(member(new, LAST), snapshot(STEPS));
    assert_eq!(look(new), Ok(Look::Whole(Some([1, STEPS]))));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_missing_snapshot_is_only_added_to_a_list_that_the_manifest_knows() {
    let dir = tmp_dir("unfinished-look");
    let path = dir.join("a.onshape-bundle");
    let index = "partstudios/e/bodydetails/index.json";
    let part = |name: &str, value: Value| (name.to_owned(), value.to_string().into_bytes());
    let manifest = |sources: Value| {
        json!({"fetcher": "onshape-export 0.2.2", "root_element": "e", "file_sources": sources,
            "elements": [{"end_mark": {"after_step": 0, "steps": 1}}]})
    };
    let known = json!({index: {}});
    for (sources, list, short) in [
        (known.clone(), Some(json!([])), true),
        (known.clone(), Some(json!({})), false),
        (known, None, false),
        (json!({}), Some(json!([])), false),
    ] {
        let mut files = vec![part("manifest.json", manifest(sources))];
        files.extend(list.map(|list| part(index, list)));
        std::fs::write(&path, bundle::zip(&files)).unwrap();
        let found = look(&path).unwrap();
        assert_eq!(matches!(found, Look::Short(_)), short);
        assert_eq!(found == Look::Damaged, !short);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
