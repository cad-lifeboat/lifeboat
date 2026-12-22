use super::*;
use crate::test_support::tmp_dir;
use std::cell::RefCell;

const DOC: &str = "0123456789abcdef01234567";
const STUDIO: &str = "abcdef0123456789abcdef01";
const PDF: &str = "%PDF-1.7\nsheet\n%%EOF\n";

struct TestClock(RefCell<SystemTime>);
impl TestClock {
    fn new() -> Self {
        Self(RefCell::new(UNIX_EPOCH))
    }
}
impl Clock for TestClock {
    fn now(&self) -> SystemTime {
        *self.0.borrow()
    }
    fn sleep(&self, d: Duration) {
        *self.0.borrow_mut() += d;
    }
}

#[derive(Clone, Copy)]
enum Outcome {
    /// Answers ACTIVE this many times, then gives these bytes.
    Pdf(usize, &'static str),
    Failed,
    /// The request to start the translation gets this status.
    Refused(u16),
}

/// One Part Studio and any number of drawings, which are listed before it.
struct Fake {
    drawings: Vec<Outcome>,
    polls: std::collections::HashMap<usize, usize>,
    /// Remaining allowance reported when each drawing translation starts.
    remaining: Vec<u64>,
    paths: Vec<String>,
}
impl Fake {
    fn new(drawings: &[Outcome]) -> Self {
        Self {
            drawings: drawings.to_vec(),
            polls: Default::default(),
            remaining: Vec::new(),
            paths: Vec::new(),
        }
    }
    fn started(&self) -> usize {
        self.count("/drawings/")
    }
    fn count(&self, start: &str) -> usize {
        self.paths.iter().filter(|p| p.starts_with(start)).count()
    }
}
fn id(n: usize) -> String {
    format!("{n:024x}")
}
fn number(path: &str) -> usize {
    let hex = path
        .split('/')
        .rfind(|part| part.len() == 24)
        .expect("a drawing id");
    usize::from_str_radix(hex, 16).unwrap()
}
impl Transport for Fake {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        _: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        self.paths.push(path.to_owned());
        assert_eq!(binary, path.contains("/externaldata/"));
        let (mut status, mut remaining) = (200, None);
        let text = if path == "/users/sessioninfo" {
            r#"{"name":"Test"}"#.to_owned()
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": "mid"}).to_string()
        } else if path == format!("/documents/{DOC}") {
            json!({"name": "Doc"}).to_string()
        } else if path.ends_with("/elements") {
            let mut tabs: Vec<Value> = (0..self.drawings.len())
                .map(|n| {
                    json!({"id": id(n), "name": format!("Tab {n}"),
                        "elementType": "APPLICATION", "dataType": "onshape-app/drawing"})
                })
                .collect();
            // The same name as the first drawing.
            tabs.push(json!({"id": STUDIO, "name": "Tab 0", "elementType": "PARTSTUDIO"}));
            Value::Array(tabs).to_string()
        } else if path.starts_with("/drawings/") {
            let n = number(path);
            assert_eq!(method, "POST");
            assert_eq!(
                path,
                format!("/drawings/d/{DOC}/w/{DOC}/e/{}/translations", id(n))
            );
            assert_eq!(
                body,
                Some(json!({"formatName": "PDF", "storeInDocument": false,
                    "notifyUser": false, "triggerAutoDownload": false, "currentSheetOnly": false}))
            );
            remaining = self.remaining.get(self.started() - 1).copied();
            if let Outcome::Refused(code) = self.drawings[n] {
                status = code;
            }
            json!({"id": id(n), "requestState": "ACTIVE"}).to_string()
        } else if path.starts_with("/translations/") {
            let n = number(path);
            let polls = self.polls.entry(n).or_default();
            *polls += 1;
            match self.drawings[n] {
                Outcome::Pdf(active, _) if *polls <= active => {
                    json!({"id": id(n), "requestState": "ACTIVE"})
                }
                Outcome::Pdf(..) => {
                    json!({"requestState": "DONE", "resultExternalDataIds": [id(n)]})
                }
                _ => json!({"requestState": "FAILED", "failureReason": "The view is broken."}),
            }
            .to_string()
        } else if path.ends_with("/externaldata/step") {
            "ISO-10303-21;\nEND-ISO-10303-21;\n".into()
        } else if path.contains("/externaldata/") {
            match self.drawings[number(path)] {
                Outcome::Pdf(_, bytes) => bytes.into(),
                _ => panic!("nothing to download"),
            }
        } else if path.ends_with("/export/step") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["step"]}).to_string()
        } else if path.ends_with("/features") {
            json!({"features": []}).to_string()
        } else {
            "{}".into()
        };
        Ok(Response {
            status,
            text,
            retry_after: None,
            remaining,
        })
    }
}

fn link() -> String {
    format!("https://cad.onshape.com/documents/{DOC}/w/{DOC}")
}
fn options(dir: &Path) -> Options {
    let mut opts = Options::new(dir.join("profile"), dir.to_path_buf());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("state.json"));
    opts
}
fn run_link(link: String, opts: &Options, fake: &mut Fake) -> (Summary, Vec<Event>, Duration) {
    let events = RefCell::new(Vec::new());
    let clock = TestClock::new();
    let summary = export_with_transport(
        &[link],
        opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        fake,
        &clock,
    )
    .unwrap();
    let elapsed = clock.now().duration_since(UNIX_EPOCH).unwrap();
    (summary, events.into_inner(), elapsed)
}
fn run(opts: &Options, fake: &mut Fake) -> (Summary, Vec<Event>, Duration) {
    run_link(link(), opts, fake)
}
fn files(dir: &Path, part: &str) -> usize {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains(part))
        .count()
}
fn errors(events: &[Event]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Error { plain } => Some(plain.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_document_saves_its_drawings_last_then_resumes_and_verifies() {
    let dir = tmp_dir("drawing-saved");
    let opts = options(&dir);
    let mut fake = Fake::new(&[Outcome::Pdf(0, PDF), Outcome::Pdf(0, PDF)]);
    let (summary, events, _) = run(&opts, &mut fake);
    assert_eq!((summary.saved, summary.failed), (3, 0));
    // A drawing may have the same name as a Part Studio.
    assert!(dir.join("Doc - Tab 0.onshape-bundle").is_file());
    for n in 0..2 {
        let path = dir.join(format!("Doc - Tab {n}.pdf"));
        assert_eq!(std::fs::read(&path).unwrap(), PDF.as_bytes());
        assert!(events
            .iter()
            .any(|e| matches!(e, Event::Saved { path: saved } if saved.ends_with(path.file_name().unwrap()))));
    }
    // Listed first, exported last.
    let first = fake.paths.iter().position(|p| p.starts_with("/drawings/"));
    let last = fake
        .paths
        .iter()
        .rposition(|p| p.starts_with("/partstudios/"));
    assert!(first > last);
    // Start, one poll, and the download, all counted.
    let counted = events
        .iter()
        .filter(|e| matches!(e, Event::Request { .. }))
        .count();
    assert_eq!(counted, fake.paths.len());
    assert_eq!(fake.count("/translations/"), 2);

    let state = opts.state_file.as_deref().unwrap();
    let report = verify(state).unwrap();
    assert!(report.ok());
    assert_eq!(report.checked, 4);

    // Nothing changed: no drawing is asked for again.
    let (summary, _, _) = run(&opts, &mut fake);
    assert_eq!((summary.saved, summary.skipped), (0, 3));
    assert_eq!(fake.started(), 2);

    // A missing PDF and one of another size are exported again; the changed file is kept.
    std::fs::remove_file(dir.join("Doc - Tab 0.pdf")).unwrap();
    std::fs::write(dir.join("Doc - Tab 1.pdf"), b"%PDF-1.7").unwrap();
    let report = verify(state).unwrap();
    assert_eq!((report.missing, report.changed), (1, 1));
    let (summary, _, _) = run(&opts, &mut fake);
    assert_eq!((summary.saved, summary.skipped), (2, 1));
    assert_eq!(fake.started(), 4);
    assert!(dir.join("Doc - Tab 0.pdf").is_file());
    assert_eq!(
        std::fs::read(dir.join("Doc - Tab 1 (2).pdf")).unwrap(),
        PDF.as_bytes()
    );
    assert!(verify(state).unwrap().ok());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_translations_do_not_stop_the_run() {
    let dir = tmp_dir("drawing-failed");
    // More in a row than the five identical refusals that stop a run.
    let mut outcomes = vec![Outcome::Failed; 6];
    outcomes.push(Outcome::Refused(404));
    outcomes.push(Outcome::Pdf(0, PDF));
    let mut fake = Fake::new(&outcomes);
    let (summary, events, _) = run(&options(&dir), &mut fake);
    assert_eq!((summary.saved, summary.failed), (2, 7));
    assert!(summary.halted.is_none());
    let errors = errors(&events);
    assert_eq!(errors.len(), 7);
    assert!(errors[0].starts_with("Onshape could not export the drawing Tab 0 to PDF."));
    assert!(errors[0].ends_with("The view is broken. (Onshape answered FAILED)"));
    assert_eq!(files(&dir, ".pdf"), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn empty_pdfs_and_links_to_drawings_turned_off_do_not_stop_the_run() {
    let dir = tmp_dir("drawing-own-errors");
    let mut opts = options(&dir);
    let mut fake = Fake::new(&[Outcome::Pdf(0, ""); 6]);
    let (summary, _, _) = run(&opts, &mut fake);
    assert_eq!((summary.saved, summary.failed), (1, 6));
    assert!(summary.halted.is_none());

    opts.save_drawings = false;
    let links: Vec<String> = (0..6).map(|n| format!("{}/e/{}", link(), id(n))).collect();
    let summary = export_with_transport(
        &links,
        &opts,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        &mut fake,
        &TestClock::new(),
    )
    .unwrap();
    assert_eq!((summary.saved, summary.failed), (0, 6));
    assert!(summary.halted.is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_repeated_refusal_of_drawings_still_stops_before_wasting_the_allowance() {
    let dir = tmp_dir("drawing-refused");
    let mut fake = Fake::new(&[Outcome::Refused(400); 8]);
    let (summary, _, _) = run(&options(&dir), &mut fake);
    assert_eq!((summary.saved, summary.failed), (1, 5));
    assert!(summary.halted.is_some());
    assert_eq!(fake.started(), 5);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_slow_translation_is_waited_for_up_to_ten_minutes() {
    let dir = tmp_dir("drawing-slow");
    let mut fake = Fake::new(&[
        Outcome::Pdf(25, PDF),
        Outcome::Pdf(usize::MAX, PDF),
        Outcome::Pdf(0, PDF),
    ]);
    let (summary, events, elapsed) = run(&options(&dir), &mut fake);
    assert_eq!((summary.saved, summary.failed), (3, 1));
    assert!(errors(&events)[0].contains("timed out after 10 minutes"));
    assert!(elapsed >= Duration::from_secs(650));
    // 26 waits (20 of 2 seconds, then 10 each), the 10 minutes, and one more short job.
    assert!(elapsed < Duration::from_secs(750));
    assert!(dir.join("Doc - Tab 0.pdf").is_file());
    assert!(dir.join("Doc - Tab 2.pdf").is_file());
    assert_eq!(files(&dir, ".pdf"), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_damaged_pdf_is_not_saved() {
    let dir = tmp_dir("drawing-damaged");
    let mut fake = Fake::new(&[
        Outcome::Pdf(0, "%PDF-1.7\nsheet"),
        Outcome::Pdf(0, "<html></html>"),
        Outcome::Pdf(0, "junk %PDF-1.7\n%%EOF"),
        Outcome::Pdf(0, "%PDF-1.7\n%%EOF junk"),
        Outcome::Pdf(0, "%%EOF"),
        Outcome::Pdf(0, "%PDF-"),
        Outcome::Pdf(0, ""),
        Outcome::Pdf(0, PDF),
    ]);
    let (summary, events, _) = run(&options(&dir), &mut fake);
    assert_eq!((summary.saved, summary.failed), (2, 7));
    assert!(summary.halted.is_none());
    let errors = errors(&events);
    assert!(errors[..6].iter().all(|e| e.contains("damaged PDF file")));
    assert!(errors[6].contains("empty PDF file"));
    // Neither a PDF nor a temporary file is left for the damaged ones.
    assert_eq!(files(&dir, ".pdf"), 1);
    assert_eq!(files(&dir, ".tmp-"), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn drawings_can_be_turned_off_or_selected_alone() {
    let dir = tmp_dir("drawing-choice");
    let mut opts = options(&dir);
    assert!(opts.save_drawings);
    let selected = format!("{}/e/{}", link(), id(1));
    opts.save_drawings = false;
    let mut fake = Fake::new(&[Outcome::Pdf(0, PDF); 2]);
    let (summary, events, _) = run(&opts, &mut fake);
    assert_eq!((summary.saved, summary.failed), (1, 0));
    let skipped = |e: &&Event| matches!(e, Event::Step { text } if text == "Skipping drawings: PDF files are turned off.");
    assert_eq!(events.iter().filter(skipped).count(), 1);
    // Asking for one drawing with drawings off is answered, not silently done.
    let (summary, events, _) = run_link(selected.clone(), &opts, &mut fake);
    assert_eq!((summary.saved, summary.failed), (0, 1));
    assert!(errors(&events)[0].contains("saving drawings is turned off"));
    assert_eq!(fake.started(), 0);

    opts.save_drawings = true;
    opts.save_step = false; // The two choices are independent.
    let studio_requests = fake.count("/partstudios/");
    let (summary, _, _) = run_link(selected, &opts, &mut fake);
    assert_eq!((summary.saved, summary.failed), (1, 0));
    assert_eq!(fake.started(), 1);
    assert_eq!(fake.count("/partstudios/"), studio_requests);
    assert!(dir.join("Doc - Tab 1.pdf").is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn drawings_leave_the_reserve_of_the_allowance() {
    let dir = tmp_dir("drawing-allowance");
    let mut fake = Fake::new(&[Outcome::Pdf(0, PDF); 8]);
    fake.remaining = vec![1000, 50, 50, 50, 50, 50, 50, 50];
    let (summary, _, _) = run(&options(&dir), &mut fake);
    // One after each of the three short pauses, to see what is left; then the reserve stays. The
    // Part Studio is saved too.
    assert_eq!((summary.saved, summary.failed), (6, 0));
    assert!(summary.halted.is_some());
    assert_eq!(fake.started(), 5);
    std::fs::remove_dir_all(dir).unwrap();
}
