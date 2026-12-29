//! Histories saved by version 0.2.0 while the end mark was up, of designs that never change again.
use super::old_histories::{look, Look, Short};
use super::waiting_tests::{answer, id, write_download, TestClock};
use super::*;
use crate::test_support::tmp_dir;

const STEPS: usize = 2;

/// One document with one Part Studio of two steps. The end mark is after `bar` of them.
struct Account {
    bar: Option<usize>,
    revision: &'static str,
    refuse: bool,
    asked: Vec<String>,
}
impl Account {
    fn new(bar: Option<usize>) -> Self {
        Self {
            bar,
            revision: "one",
            refuse: false,
            asked: Vec::new(),
        }
    }
    fn count(&self, end: &str) -> usize {
        self.asked.iter().filter(|path| path.ends_with(end)).count()
    }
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
                "microversionId": format!("gear {}", self.revision)}])
        } else if path.ends_with("/features") {
            let step = |id: &str| {
                json!({"featureType": "extrude", "featureId": id, "namespace": "",
                    "parameters": [{"parameterId": "operationType", "value": "NEW"}]})
            };
            let mut list = json!({"serializationVersion": "1.2.3",
                "features": [step("a"), step("b")]});
            if let Some(bar) = self.bar {
                list["rollbackIndex"] = json!(bar);
            }
            list
        } else if path.starts_with("/parts/") {
            json!([{"partId": "p"}])
        } else if path.ends_with("/featurescript") {
            json!({"result": {"bodies": 1}})
        } else if path.ends_with("/bodydetails") {
            if self.refuse {
                return answer(404, "{}".into(), None).unwrap();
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
    bundle::rewrite(&path, &replaced, &mut out, &|| Ok(())).unwrap();
    std::fs::write(&path, &out).unwrap();
    let state = dir.join("out/state.json");
    let mut rows: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    let row = rows[0].as_object_mut().unwrap();
    assert_eq!(row.remove("end_checked"), Some(json!(true)));
    row.remove("end_mark");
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
    let mut step = 0;
    loop {
        let dir = tmp_dir(&format!("short-killed-{step}"));
        let opts = options(&dir, true);
        let mut account = Account::new(Some(1));
        run(&opts, &mut account);
        let path = as_saved_by_0_2_0(&dir, Some(1));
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
        let row = record(&dir);
        assert_eq!(row["end_checked"], true, "step {step}");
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
                json!({"fetcher": fetcher, "root_element": "e"}),
            ),
            part("partstudios/e/features.json", json!({"features": [{}]})),
            part("partstudios/e/bodydetails/index.json", json!([0, 1])),
        ];
        std::fs::write(&path, bundle::zip(&files)).unwrap();
        let found = look(&path).unwrap();
        assert_eq!(matches!(found, Look::Short(_)), short, "{fetcher}");
    }
    std::fs::write(&path, b"not an archive").unwrap();
    assert_eq!(look(&path), Ok(Look::Damaged));
    std::fs::remove_dir_all(dir).unwrap();
}
