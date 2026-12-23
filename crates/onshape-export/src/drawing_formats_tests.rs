use super::*;
use crate::test_support::tmp_dir;
use std::cell::RefCell;

const DOC: &str = "0123456789abcdef01234567";
const PDF: &str = "%PDF-1.7\nsheet\n%%EOF\n";
const DWG: &str = "AC1032 sheet";
const ZIP: &str = "PK\u{3}\u{4}sheets";

struct TestClock(RefCell<SystemTime>);
impl Clock for TestClock {
    fn now(&self) -> SystemTime {
        *self.0.borrow()
    }
    fn sleep(&self, d: Duration) {
        *self.0.borrow_mut() += d;
    }
}

/// A document with drawings only.
#[derive(Default)]
struct Fake {
    drawings: usize,
    /// The request to start a DWG translation is refused.
    refuse_dwg: bool,
    /// A DWG translation gives two results.
    two_dwg: bool,
    /// A file to remove when the translation of this drawing and format starts.
    remove: Option<(usize, &'static str, PathBuf)>,
    /// Each translation asked for: drawing and format.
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
            json!({"microversion": "mid"}).to_string()
        } else if path == format!("/documents/{DOC}") {
            json!({"name": "Doc"}).to_string()
        } else if path.ends_with("/elements") {
            let tabs = (0..self.drawings)
                .map(|n| {
                    json!({"id": format!("{n:024x}"), "name": format!("Tab {n}"),
                        "elementType": "DRAWING"})
                })
                .collect();
            Value::Array(tabs).to_string()
        } else if path.starts_with("/drawings/") {
            let id = path.split('/').nth_back(1).unwrap();
            let n = usize::from_str_radix(id, 16).unwrap();
            let format = body.unwrap()["formatName"].as_str().unwrap().to_owned();
            if let Some((_, _, file)) = self
                .remove
                .as_ref()
                .filter(|(at, wanted, _)| *at == n && *wanted == format)
            {
                std::fs::remove_file(file).unwrap();
                self.remove = None;
            }
            self.started.push((n, format.clone()));
            let ids = if format == "DWG" && self.two_dwg {
                vec![format!("{format}-a"), format!("{format}-b")]
            } else {
                vec![format.clone()]
            };
            if format == "DWG" && self.refuse_dwg {
                status = 400;
            }
            json!({"requestState": "DONE", "resultExternalDataIds": ids}).to_string()
        } else if path.contains("/externaldata/PDF") {
            PDF.into()
        } else if path.contains("/externaldata/DWG") {
            DWG.into()
        } else if path.contains("/externaldata/DXF") {
            ZIP.into()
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
    opts.drawing_formats = DrawingFormats::parse(list).unwrap();
    opts
}
fn run(opts: &Options, fake: &mut Fake) -> (Summary, Vec<Event>) {
    let events = RefCell::new(Vec::new());
    let summary = export_with_transport(
        &[format!("https://cad.onshape.com/documents/{DOC}/w/{DOC}")],
        opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        fake,
        &TestClock(RefCell::new(UNIX_EPOCH)),
    )
    .unwrap();
    (summary, events.into_inner())
}
fn asked(fake: &mut Fake) -> Vec<(usize, String)> {
    std::mem::take(&mut fake.started)
}
fn of(list: &[(usize, &str)]) -> Vec<(usize, String)> {
    list.iter().map(|(n, f)| (*n, (*f).to_owned())).collect()
}

#[test]
fn a_saved_drawing_gets_only_the_missing_formats() {
    let dir = tmp_dir("formats-added");
    let mut fake = Fake {
        drawings: 2,
        ..Fake::default()
    };
    run(&options(&dir, "pdf"), &mut fake);
    assert_eq!(asked(&mut fake), of(&[(0, "PDF"), (1, "PDF")]));
    assert!(!dir.join("state.json.drawings").exists());
    let progress = std::fs::read(dir.join("state.json")).unwrap();

    let (summary, _) = run(&options(&dir, "pdf,dwg"), &mut fake);
    assert_eq!(asked(&mut fake), of(&[(0, "DWG"), (1, "DWG")]));
    assert_eq!((summary.saved, summary.skipped, summary.failed), (0, 2, 0));
    let (summary, _) = run(&options(&dir, "pdf,dwg,dxf"), &mut fake);
    assert_eq!(asked(&mut fake), of(&[(0, "DXF"), (1, "DXF")]));
    assert_eq!(summary.failed, 0);
    assert_eq!(
        std::fs::read(dir.join("Doc - Tab 0.dwg")).unwrap(),
        DWG.as_bytes()
    );
    // A ZIP is kept whole, under its own extension.
    assert_eq!(
        std::fs::read(dir.join("Doc - Tab 0 DXF.zip")).unwrap(),
        ZIP.as_bytes()
    );
    // What older versions read stays as it was.
    assert_eq!(std::fs::read(dir.join("state.json")).unwrap(), progress);

    let state = dir.join("state.json");
    let report = verify(&state).unwrap();
    assert!(report.ok());
    assert_eq!(report.checked, 6);
    std::fs::remove_file(dir.join("Doc - Tab 1.dwg")).unwrap();
    assert_eq!(verify(&state).unwrap().missing, 1);
    run(&options(&dir, "pdf,dwg,dxf"), &mut fake);
    assert_eq!(asked(&mut fake), of(&[(1, "DWG")]));
    assert!(verify(&state).unwrap().ok());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn every_pdf_comes_before_the_other_formats_and_several_results_are_all_kept() {
    let dir = tmp_dir("formats-order");
    let mut fake = Fake {
        drawings: 2,
        two_dwg: true,
        ..Fake::default()
    };
    let (summary, _) = run(&options(&dir, "pdf,dwg"), &mut fake);
    assert_eq!(
        asked(&mut fake),
        of(&[(0, "PDF"), (1, "PDF"), (0, "DWG"), (1, "DWG")])
    );
    assert_eq!((summary.saved, summary.failed), (2, 0));
    for n in 1..=2 {
        assert!(dir.join(format!("Doc - Tab 0 - {n} of 2.dwg")).is_file());
    }
    assert_eq!(verify(&dir.join("state.json")).unwrap().checked, 6);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_refused_format_keeps_the_pdf_and_is_not_asked_for_without_end() {
    let dir = tmp_dir("formats-refused");
    let mut fake = Fake {
        drawings: 8,
        refuse_dwg: true,
        ..Fake::default()
    };
    let (summary, events) = run(&options(&dir, "pdf,dwg,dxf"), &mut fake);
    assert_eq!((summary.saved, summary.failed), (8, 5));
    assert!(summary.halted.is_none());
    let started = asked(&mut fake);
    assert_eq!(started.iter().filter(|(_, f)| f == "DWG").count(), 5);
    assert_eq!(started.iter().filter(|(_, f)| f == "DXF").count(), 8);
    let listed = events
        .iter()
        .filter(|e| {
            matches!(e, Event::FailedItem { reason, .. }
                if reason.contains("to DWG. Its PDF is saved."))
        })
        .count();
    assert_eq!(listed, 5);
    assert!(verify(&dir.join("state.json")).unwrap().ok());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_check_at_the_end_saves_a_lost_file_again() {
    let dir = tmp_dir("formats-check");
    let mut fake = Fake {
        drawings: 2,
        remove: Some((1, "DWG", dir.join("Doc - Tab 0.dwg"))),
        ..Fake::default()
    };
    let (summary, events) = run(&options(&dir, "pdf,dwg"), &mut fake);
    assert_eq!(summary.failed, 0);
    assert_eq!(
        asked(&mut fake),
        of(&[(0, "PDF"), (1, "PDF"), (0, "DWG"), (1, "DWG"), (0, "DWG")])
    );
    assert!(events.iter().any(|e| matches!(
        e,
        Event::Checked {
            checked: 4,
            not_right: 1,
            not_repaired: 0
        }
    )));
    assert!(verify(&dir.join("state.json")).unwrap().ok());
    std::fs::remove_dir_all(dir).unwrap();
}
