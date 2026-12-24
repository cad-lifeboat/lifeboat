use super::*;
use crate::test_support::tmp_dir;
use std::cell::RefCell;

const DOC: &str = "0123456789abcdef01234567";
const STEP: &str = "ISO-10303-21;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";
const PARASOLID: &str = "**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz**\nbody";

struct TestClock(RefCell<SystemTime>);
impl Clock for TestClock {
    fn now(&self) -> SystemTime {
        *self.0.borrow()
    }
    fn sleep(&self, d: Duration) {
        *self.0.borrow_mut() += d;
    }
}

/// A document with assemblies only.
#[derive(Default)]
struct Fake {
    tabs: usize,
    /// The request to start a Parasolid translation is refused.
    refuse: bool,
    /// What downloads instead of Parasolid text.
    answer: Option<&'static str>,
    /// A file to remove when the Parasolid translation of this tab starts.
    remove: Option<(usize, PathBuf)>,
    /// The document changes when a PARASOLID translation starts.
    edit: bool,
    edited: bool,
    /// Each translation asked for: tab and format.
    started: Vec<(usize, String)>,
}
impl Transport for Fake {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        body: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let mut status = 200;
        let text = if path == "/users/sessioninfo" {
            r#"{"name":"Test"}"#.to_owned()
        } else if path.ends_with("/currentmicroversion") {
            let mid = if self.edited { "later" } else { "mid" };
            json!({"microversion": mid}).to_string()
        } else if path == format!("/documents/{DOC}") {
            json!({"name": "Doc"}).to_string()
        } else if path.ends_with("/elements") {
            let tabs = (0..self.tabs)
                .map(|n| {
                    json!({"id": format!("{n:024x}"), "name": format!("Tab {n}"),
                        "elementType": "ASSEMBLY"})
                })
                .collect();
            Value::Array(tabs).to_string()
        } else if path.ends_with("/translations") {
            let id = path.split('/').nth_back(1).unwrap();
            let n = usize::from_str_radix(id, 16).unwrap();
            let format = body.unwrap()["formatName"].as_str().unwrap().to_owned();
            if format == "PARASOLID" {
                if let Some((_, file)) = self.remove.as_ref().filter(|(at, _)| *at == n) {
                    std::fs::remove_file(file).unwrap();
                    self.remove = None;
                }
                if self.refuse {
                    status = 400;
                }
            }
            self.edited |= self.edit && format == "PARASOLID";
            self.started.push((n, format.clone()));
            json!({"requestState": "DONE", "resultExternalDataIds": [format]}).to_string()
        } else if path.contains("/externaldata/STEP") {
            STEP.into()
        } else if path.contains("/externaldata/PARASOLID") {
            self.answer.unwrap_or(PARASOLID).into()
        } else {
            "{}".into()
        };
        Ok(Response {
            status,
            text,
            retry_after: None,
            remaining: None,
        })
    }
}

fn options(dir: &Path, list: &str) -> Options {
    let mut opts = Options::new(dir.join("profile"), dir.to_path_buf());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("state.json"));
    opts.shape_formats = ShapeFormats::parse(list).unwrap();
    opts
}
fn run(opts: &Options, fake: &mut Fake) -> Summary {
    export_with_transport(
        &[format!("https://cad.onshape.com/documents/{DOC}/w/{DOC}")],
        opts,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        fake,
        &TestClock(RefCell::new(UNIX_EPOCH)),
    )
    .unwrap()
}
fn asked(fake: &mut Fake) -> Vec<(usize, String)> {
    std::mem::take(&mut fake.started)
}
fn of(list: &[(usize, &str)]) -> Vec<(usize, String)> {
    list.iter().map(|(n, f)| (*n, (*f).to_owned())).collect()
}

#[test]
fn saved_step_files_get_only_parasolid_and_both_are_checked() {
    let dir = tmp_dir("parasolid-added");
    let mut fake = Fake {
        tabs: 2,
        ..Fake::default()
    };
    run(&options(&dir, "step"), &mut fake);
    assert_eq!(asked(&mut fake), of(&[(0, "STEP"), (1, "STEP")]));
    assert!(!dir.join("state.json.formats").exists());
    let progress = std::fs::read(dir.join("state.json")).unwrap();

    let summary = run(&options(&dir, "step,parasolid"), &mut fake);
    assert_eq!(asked(&mut fake), of(&[(0, "PARASOLID"), (1, "PARASOLID")]));
    assert_eq!((summary.saved, summary.skipped, summary.failed), (0, 2, 0));
    let file = dir.join("Doc - Tab 0.x_t");
    assert_eq!(std::fs::read(&file).unwrap(), PARASOLID.as_bytes());
    // What older versions read stays as it was.
    assert_eq!(std::fs::read(dir.join("state.json")).unwrap(), progress);

    let state = dir.join("state.json");
    assert_eq!(verify(&state).unwrap().checked, 4);
    assert!(verify(&state).unwrap().ok());
    // Damaged with the same size: found, and saved again under a new name.
    std::fs::write(&file, "x".repeat(PARASOLID.len())).unwrap();
    assert_eq!(verify(&state).unwrap().bad_parasolid, 1);
    run(&options(&dir, "step,parasolid"), &mut fake);
    assert_eq!(asked(&mut fake), of(&[(0, "PARASOLID")]));
    assert_eq!(std::fs::read(&file).unwrap(), b"x".repeat(PARASOLID.len()));
    assert!(dir.join("Doc - Tab 0 (2).x_t").is_file());
    assert!(verify(&state).unwrap().ok());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn every_step_file_comes_first_and_a_lost_file_is_saved_again_at_the_end() {
    let dir = tmp_dir("parasolid-order");
    let mut fake = Fake {
        tabs: 2,
        remove: Some((1, dir.join("Doc - Tab 0.x_t"))),
        ..Fake::default()
    };
    let summary = run(&options(&dir, "step,parasolid"), &mut fake);
    assert_eq!(
        asked(&mut fake),
        of(&[
            (0, "STEP"),
            (1, "STEP"),
            (0, "PARASOLID"),
            (1, "PARASOLID"),
            (0, "PARASOLID")
        ])
    );
    assert_eq!((summary.saved, summary.failed), (2, 0));
    assert!(verify(&dir.join("state.json")).unwrap().ok());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_refused_or_wrong_answer_keeps_the_step_files() {
    for (name, refuse, answer) in [
        ("parasolid-refused", true, None),
        ("parasolid-junk", false, Some(r#"{"message":"no"}"#)),
    ] {
        let dir = tmp_dir(name);
        let mut fake = Fake {
            tabs: 8,
            refuse,
            answer,
            ..Fake::default()
        };
        let summary = run(&options(&dir, "step,parasolid"), &mut fake);
        assert_eq!((summary.saved, summary.failed), (8, 5));
        assert!(summary.halted.is_none());
        let started = asked(&mut fake);
        assert_eq!(started.iter().filter(|(_, f)| f == "PARASOLID").count(), 5);
        assert!(!dir.join("state.json.formats").exists());
        assert!(!dir.join("Doc - Tab 0.x_t").exists());
        assert!(verify(&dir.join("state.json")).unwrap().ok());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_document_that_changed_before_its_parasolid_file_is_no_failure() {
    let dir = tmp_dir("parasolid-changed");
    let mut fake = Fake {
        tabs: 1,
        edit: true,
        ..Fake::default()
    };
    let summary = run(&options(&dir, "step,parasolid"), &mut fake);
    assert_eq!((summary.saved, summary.failed), (1, 0));
    assert!(!dir.join("Doc - Tab 0.x_t").exists());
    fake.edit = false;
    let summary = run(&options(&dir, "step,parasolid"), &mut fake);
    assert_eq!((summary.saved, summary.failed), (1, 0));
    assert!(verify(&dir.join("state.json")).unwrap().ok());
    std::fs::remove_dir_all(dir).unwrap();
}
