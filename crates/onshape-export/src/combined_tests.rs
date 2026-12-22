//! The account's document list with a folder, a drawing, and an uploaded file in one export: the
//! request allowance running out between them, and the next run.
use super::*;
use crate::test_support::tmp_dir;
use std::cell::RefCell;

/// In the account's own list: a drawing, an uploaded file, and a feature studio.
const TOP: &str = "0000000000000000000000d1";
/// Inside the folder: a Part Studio.
const INNER: &str = "0000000000000000000000d2";
const FOLDER: &str = "0000000000000000000000f1";
const WORKSPACE: &str = "0000000000000000000000c1";
const PDF: &str = "%PDF-1.7\nsheet\n%%EOF\n";
const UPLOADED: &str = "not checked as a PDF";
/// The uploaded file has the name the drawing's PDF would get.
const FILE_NAME: &str = "Top - Sheet.pdf";

struct TestClock(RefCell<SystemTime>);
impl Clock for TestClock {
    fn now(&self) -> SystemTime {
        *self.0.borrow()
    }
    fn sleep(&self, d: Duration) {
        *self.0.borrow_mut() += d;
    }
}

#[derive(Default)]
struct Account {
    /// The first request whose path has this text is refused: the allowance is used up.
    limit_at: Option<&'static str>,
    /// Paths that were answered. The refused one is not here.
    answered: Vec<String>,
}
impl Account {
    fn limited(at: &'static str) -> Self {
        Self {
            limit_at: Some(at),
            ..Default::default()
        }
    }
    fn count(&self, part: &str) -> usize {
        self.answered.iter().filter(|p| p.contains(part)).count()
    }
    /// Requests for one kind of item, not for the lists of documents and tabs.
    fn items(&self) -> [usize; 4] {
        [
            "/blobelements/",
            "/partstudios/",
            "/drawings/",
            "/externaldata/",
        ]
        .map(|part| self.count(part))
    }
}
impl Transport for Account {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        query: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        if self.limit_at.is_some_and(|part| path.contains(part)) {
            self.limit_at = None;
            return Ok(Response {
                status: 429,
                text: String::new(),
                retry_after: Some("7200".into()),
                remaining: None,
            });
        }
        self.answered.push(path.to_owned());
        let document = |id: &str, name: &str| json!({"id": id, "name": name, "defaultWorkspace": {"id": WORKSPACE}});
        let text = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"}).to_string()
        } else if path == "/documents" && query.contains("parentId=") {
            assert!(query.ends_with(FOLDER));
            // The document outside the folder is listed here too, and still exported once.
            json!({"items": [document(INNER, "Inner"), document(TOP, "Top")]}).to_string()
        } else if path == "/documents" {
            json!({"items": [document(TOP, "Top"), {"id": FOLDER, "isContainer": true}]})
                .to_string()
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": "mid"}).to_string()
        } else if path.ends_with("/elements") && path.contains(TOP) {
            json!([
                {"id": "sheet", "name": "Sheet", "elementType": "APPLICATION", "dataType": "onshape-app/drawing"},
                {"id": "file", "name": FILE_NAME, "elementType": "BLOB"},
                {"id": "code", "name": "Code", "elementType": "FEATURESTUDIO"}
            ])
            .to_string()
        } else if path.ends_with("/elements") {
            json!([{"id": "studio", "name": "Part", "elementType": "PARTSTUDIO"}]).to_string()
        } else if path.starts_with("/blobelements/") {
            UPLOADED.into()
        } else if path.starts_with("/drawings/") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["pdf"]}).to_string()
        } else if path.contains("/externaldata/") {
            PDF.into()
        } else if path.ends_with("/features") {
            json!({"features": [{"featureType": "newSketch", "featureId": "s"}]}).to_string()
        } else {
            "{}".into()
        };
        Ok(Response {
            status: 200,
            text,
            retry_after: None,
            remaining: None,
        })
    }
}

fn options(dir: &Path) -> Options {
    let mut opts = Options::new(dir.join("profile"), dir.to_path_buf());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("state.json"));
    opts
}
fn run(opts: &Options, account: &mut Account) -> (Summary, Vec<Event>) {
    let events = RefCell::new(Vec::new());
    let summary = export_all_with_transport(
        opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        account,
        &TestClock(RefCell::new(UNIX_EPOCH)),
        &|documents| documents == 2,
    )
    .unwrap();
    (summary, events.into_inner())
}
fn counts(summary: &Summary) -> (usize, usize, usize) {
    (summary.saved, summary.skipped, summary.failed)
}
fn not_saved(kinds: &[&str]) -> BTreeMap<String, usize> {
    kinds.iter().map(|kind| (kind.to_string(), 1)).collect()
}
fn assert_all_saved(dir: &Path) {
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    assert_eq!(read(FILE_NAME), UPLOADED);
    assert_eq!(read("Top - Sheet (2).pdf"), PDF);
    assert!(dir.join("Inner - Part.onshape-bundle").is_file());
    let report = verify(&dir.join("state.json")).unwrap();
    assert!(report.ok(), "{report:?}");
    assert_eq!(report.checked, 3);
}

#[test]
fn the_allowance_can_run_out_before_any_item_and_the_next_run_repeats_none() {
    // Items are saved in this order: the uploaded file, the Part Studio, and last the drawing.
    for (limit_at, saved) in [
        ("/blobelements/", 0),
        ("/partstudios/", 1),
        ("/drawings/", 2),
        ("/externaldata/", 2),
    ] {
        let dir = tmp_dir("combined-limit");
        let opts = options(&dir);
        let mut first = Account::limited(limit_at);
        let (summary, events) = run(&opts, &mut first);
        assert_eq!(counts(&summary), (saved, 0, 0), "{limit_at}");
        assert!(events.iter().any(|e| matches!(
            e,
            Event::Listed {
                documents: 2,
                folders: 1,
                folders_not_opened: 0,
                ..
            }
        )));
        let totals: Vec<usize> = events
            .iter()
            .filter_map(|e| match e {
                Event::Progress { total, .. } => Some(*total),
                _ => None,
            })
            .collect();
        // The first item is saved before the second document is looked at: no total is known.
        assert_eq!(totals, [0, 3][..saved], "{limit_at}");
        assert_eq!(summary.not_saved, not_saved(&["feature_studio"]));
        assert!(matches!(
            events.last(),
            Some(Event::Finished { halted: Some("limit"), not_saved, .. }) if not_saved.len() == 1
        ));

        // Only what is not saved yet is asked for.
        let mut second = Account::default();
        let (summary, _) = run(&opts, &mut second);
        assert_eq!(counts(&summary), (3 - saved, saved, 0), "{limit_at}");
        assert!(summary.halted.is_none());
        let [files, studios, drawings, downloads] = second.items();
        assert_eq!(files, usize::from(saved < 1), "{limit_at}");
        assert_eq!(studios > 0, saved < 2, "{limit_at}");
        assert_eq!((drawings, downloads), (1, 1), "{limit_at}");
        assert_all_saved(&dir);

        // Everything is saved: only the lists are read again.
        let mut third = Account::default();
        let (summary, _) = run(&opts, &mut third);
        assert_eq!(counts(&summary), (0, 3, 0), "{limit_at}");
        assert_eq!(third.items(), [0; 4], "{limit_at}");
        assert_all_saved(&dir);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn waiting_for_the_allowance_carries_on_without_repeating_anything() {
    let dir = tmp_dir("combined-wait");
    let mut opts = options(&dir);
    opts.wait_for_allowance = true;
    let mut account = Account::limited("/drawings/");
    let (summary, events) = run(&opts, &mut account);
    assert_eq!(counts(&summary), (3, 0, 0));
    assert!(summary.halted.is_none());
    assert!(events.iter().any(
        |e| matches!(e, Event::Step { text } if text.starts_with("2 of 3 saved. Carries on at "))
    ));
    let [files, _, drawings, downloads] = account.items();
    assert_eq!((files, drawings, downloads), (1, 1, 1));
    // The account's list and its folder, once each.
    let lists = account.answered.iter().filter(|p| *p == "/documents");
    assert_eq!(lists.count(), 2);
    assert_all_saved(&dir);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn drawings_turned_off_are_counted_and_saved_by_a_later_run() {
    let dir = tmp_dir("combined-no-drawings");
    let mut opts = options(&dir);
    opts.save_drawings = false;
    let mut account = Account::default();
    let (summary, _) = run(&opts, &mut account);
    assert_eq!(counts(&summary), (2, 0, 0));
    assert_eq!(summary.not_saved, not_saved(&["drawing", "feature_studio"]));
    assert_eq!(account.count("/drawings/"), 0);
    opts.save_drawings = true;
    let mut account = Account::default();
    let (summary, _) = run(&opts, &mut account);
    assert_eq!(counts(&summary), (1, 2, 0));
    assert_eq!(summary.not_saved, not_saved(&["feature_studio"]));
    assert_eq!(account.items(), [0, 0, 1, 1]);
    assert_all_saved(&dir);
    std::fs::remove_dir_all(dir).unwrap();
}
