//! The account's document list with a folder, a drawing, and an uploaded file in one export: the
//! request allowance running out between them, and the next run.
use super::waiting_tests::{answer, id, limit};
use super::*;
use crate::test_support::tmp_dir;
use std::cell::RefCell;

/// In the account's own list: a drawing, an uploaded file, and a bill of materials.
const TOP: &str = "0000000000000000000000d1";
/// Inside the folder: a Part Studio.
const INNER: &str = "0000000000000000000000d2";
const FOLDER: &str = "0000000000000000000000f1";
const WORKSPACE: &str = "0000000000000000000000c1";
const PDF: &str = "%PDF-1.7\nsheet\n%%EOF\n";
const STEP: &str = "ISO-10303-21;\nEND-ISO-10303-21;\n";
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
    /// The first document also has an assembly.
    assembly: bool,
    /// The export is stopped while this request is answered, as when the app closes.
    stop_at: Option<(&'static str, Arc<AtomicBool>)>,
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
        if let Some((part, cancel)) = &self.stop_at {
            if path.contains(part) {
                cancel.store(true, Ordering::Relaxed);
            }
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
            let mut tabs = json!([
                {"id": "sheet", "name": "Sheet", "elementType": "APPLICATION", "dataType": "onshape-app/drawing"},
                {"id": "file", "name": FILE_NAME, "elementType": "BLOB"},
                {"id": "code", "name": "Code", "elementType": "BILLOFMATERIALS"}
            ]);
            if let (true, Some(tabs)) = (self.assembly, tabs.as_array_mut()) {
                tabs.push(json!({"id": "asm", "name": "Asm", "elementType": "ASSEMBLY"}));
            }
            tabs.to_string()
        } else if path.ends_with("/elements") {
            json!([{"id": "studio", "name": "Part", "elementType": "PARTSTUDIO"}]).to_string()
        } else if path.starts_with("/blobelements/") {
            UPLOADED.into()
        } else if path.starts_with("/drawings/") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["pdf"]}).to_string()
        } else if path.starts_with("/assemblies/") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["step"]}).to_string()
        } else if path.ends_with("/externaldata/step") {
            STEP.into()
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
    run_at(opts, account, UNIX_EPOCH)
}
fn run_at(opts: &Options, account: &mut Account, start: SystemTime) -> (Summary, Vec<Event>) {
    let events = RefCell::new(Vec::new());
    let summary = export_all_with_transport(
        opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        account,
        &TestClock(RefCell::new(start)),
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
fn assert_all_saved(dir: &Path, items: usize) {
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    assert_eq!(read(FILE_NAME), UPLOADED);
    assert_eq!(read("Top - Sheet (2).pdf"), PDF);
    assert!(dir.join("Inner - Part.onshape-bundle").is_file());
    let report = verify(&dir.join("state.json")).unwrap();
    assert!(report.ok(), "{report:?}");
    assert_eq!(report.checked, items);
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
        assert_eq!(summary.not_saved, not_saved(&["bill_of_materials"]));
        assert!(matches!(
            events.last(),
            Some(Event::Finished { halted: Some("limit"), not_saved, .. }) if not_saved.len() == 1
        ));

        // Too early: the wait that the first run saved still counts, and nothing refused is sent.
        let mut early = Account::default();
        let (summary, _) = run(&opts, &mut early);
        assert!(summary.halted.unwrap().contains("used up until"));
        assert_eq!(early.count("/externaldata/"), 0, "{limit_at}");
        assert_eq!(summary.saved, 0, "{limit_at}");

        // Only what is not saved yet is asked for.
        let later = UNIX_EPOCH + Duration::from_secs(3 * 3600);
        let mut second = Account::default();
        let (summary, _) = run_at(&opts, &mut second, later);
        assert_eq!(counts(&summary), (3 - saved, saved, 0), "{limit_at}");
        assert!(summary.halted.is_none());
        let [files, studios, drawings, downloads] = second.items();
        assert_eq!(files, usize::from(saved < 1), "{limit_at}");
        assert_eq!(studios > 0, saved < 2, "{limit_at}");
        assert_eq!((drawings, downloads), (1, 1), "{limit_at}");
        assert_all_saved(&dir, 3);

        // Everything is saved: only the lists are read again.
        let mut third = Account::default();
        let (summary, _) = run_at(&opts, &mut third, later);
        assert_eq!(counts(&summary), (0, 3, 0), "{limit_at}");
        assert_eq!(third.items(), [0; 4], "{limit_at}");
        assert_all_saved(&dir, 3);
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
    assert_all_saved(&dir, 3);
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
    assert_eq!(
        summary.not_saved,
        not_saved(&["drawing", "bill_of_materials"])
    );
    assert_eq!(account.count("/drawings/"), 0);
    opts.save_drawings = true;
    let mut account = Account::default();
    let (summary, _) = run(&opts, &mut account);
    assert_eq!(counts(&summary), (1, 2, 0));
    assert_eq!(summary.not_saved, not_saved(&["bill_of_materials"]));
    assert_eq!(account.items(), [0, 0, 1, 1]);
    assert_all_saved(&dir, 3);
    std::fs::remove_dir_all(dir).unwrap();
}

/// One run of an unattended export, and the last overview the window got.
fn unattended(
    opts: &Options,
    account: &mut Account,
    cancel: Arc<AtomicBool>,
) -> (Summary, Vec<overview::Overview>) {
    let views = RefCell::new(Vec::new());
    let summary = export_all_with_transport(
        opts,
        &|event| {
            if let Event::Overview(view) = event {
                views.borrow_mut().push(*view);
            }
        },
        cancel,
        account,
        &TestClock(RefCell::new(UNIX_EPOCH)),
        &|documents| documents == 2,
    )
    .unwrap();
    (summary, views.into_inner())
}

#[test]
fn a_limit_and_a_restart_between_the_kinds_of_items_ask_for_nothing_twice() {
    let dir = tmp_dir("combined-unattended");
    let mut opts = options(&dir);
    opts.wait_for_allowance = true;
    let cancel = Arc::new(AtomicBool::new(false));
    let kinds = [
        "/blobelements/",
        "/assemblies/",
        "/partstudios/",
        "/drawings/",
    ];
    // The allowance runs out before the assembly, and the app closes during the drawing.
    let mut first = Account::limited("/assemblies/");
    first.assembly = true;
    first.stop_at = Some(("/drawings/", cancel.clone()));
    let (summary, views) = unattended(&opts, &mut first, cancel);
    assert!(summary.stopped && summary.halted.is_none());
    assert_eq!(counts(&summary), (3, 0, 0));
    assert_eq!(first.count("/blobelements/"), 1);
    assert_eq!(first.count("/assemblies/"), 1);
    assert!(views.iter().any(|view| view.state == "waiting"));
    let last = views.last().unwrap();
    // The document with the drawing is not done yet.
    assert_eq!(last.document.as_ref().unwrap().total, 2);
    assert_eq!(
        (last.saved, last.skipped, last.failed, last.waits),
        (1, 0, 0, 1)
    );

    // After the restart only the drawing is left.
    let mut second = Account {
        assembly: true,
        ..Default::default()
    };
    let (summary, views) = unattended(&opts, &mut second, Arc::default());
    assert_eq!(counts(&summary), (1, 3, 0));
    assert_eq!(kinds.map(|kind| second.count(kind).min(1)), [0, 0, 0, 1]);
    let last = views.last().unwrap();
    assert_eq!(last.state, "finished");
    assert_eq!((last.saved, last.skipped, last.failed), (1, 1, 0));
    assert_all_saved(&dir, 4);
    assert_eq!(
        std::fs::read_to_string(dir.join("Top - Asm.step")).unwrap(),
        STEP
    );

    let mut third = Account {
        assembly: true,
        ..Default::default()
    };
    let (summary, _) = unattended(&opts, &mut third, Arc::default());
    assert_eq!(counts(&summary), (0, 4, 0));
    assert_eq!(kinds.map(|kind| third.count(kind)), [0; 4]);
    assert_eq!(third.count("/externaldata/"), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_restart_while_the_documents_are_counted_loses_nothing() {
    let dir = tmp_dir("combined-restart-counting");
    let mut opts = options(&dir);
    opts.wait_for_allowance = true;
    let cancel = Arc::new(AtomicBool::new(false));
    let mut first = Account {
        stop_at: Some(("/documents", cancel.clone())),
        ..Default::default()
    };
    let (summary, _) = unattended(&opts, &mut first, cancel);
    assert!(summary.stopped);
    assert_eq!(counts(&summary), (0, 0, 0));
    assert_eq!(first.items(), [0; 4]);
    let (summary, _) = unattended(&opts, &mut Account::default(), Arc::default());
    assert_eq!(counts(&summary), (3, 0, 0));
    assert_all_saved(&dir, 3);
    std::fs::remove_dir_all(dir).unwrap();
}

/// One document with every kind of tab, a named version of an older state, and one of the current.
#[derive(Default)]
struct Everything {
    /// Every request, with what a translation was asked for.
    asked: Vec<String>,
    /// The requests of this kind are refused for hours.
    limited: Option<Kind>,
}
impl Everything {
    /// Whether this is a request of `kind`: of the current state, but for the versions.
    fn asks_for(kind: Kind, path: &str, format: &str) -> bool {
        match kind {
            Kind::Shapes | Kind::Assemblies | Kind::Drawings => unreachable!("not in Kind::ALL"),
            Kind::FeatureStudios => {
                path.starts_with("/featurestudios/") && path.contains("/m/now/")
            }
            Kind::VariableStudios => path.ends_with("/e/vars/variables"),
            Kind::DrawingFormats => format == "DWG",
            Kind::ShapeFormats => format == "PARASOLID",
            Kind::Definitions => path.starts_with("/assemblies/") && path.ends_with("/e/box"),
            Kind::Parts => path.starts_with("/metadata/") || path.ends_with("/bom"),
            Kind::Configurations => path.ends_with("/e/box/configuration"),
            Kind::VersionPartStudios => {
                path.starts_with("/partstudios/") && path.contains("/v/v1/")
            }
            Kind::VersionAssemblies => path.starts_with("/assemblies/") && path.contains("/v/v1/"),
            Kind::VersionDrawings => path.starts_with("/drawings/") && path.contains("/v/v1/"),
            Kind::VersionFiles => path.starts_with("/blobelements/") && path.contains("/v/v1/"),
            // The list of the older version's tabs.
            Kind::Versions => path.ends_with("/m/old/elements"),
        }
    }
    fn take(&mut self) -> Vec<String> {
        std::mem::take(&mut self.asked)
    }
}
impl Transport for Everything {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        body: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let body = body.unwrap_or_default();
        let configured = body["configuration"].as_str();
        let format = body["formatName"].as_str().unwrap_or("");
        let parasolid = format == "PARASOLID";
        let what = if path.starts_with("/drawings/") {
            format!(" {format}")
        } else if parasolid {
            " parasolid".into()
        } else if configured.is_some() {
            " configured".into()
        } else {
            String::new()
        };
        self.asked.push(format!("{path}{what}"));
        let hit = self
            .limited
            .is_some_and(|kind| Self::asks_for(kind, path, format));
        if hit {
            return limit(7200).unwrap();
        }
        let step = |size: u8| {
            format!("ISO-10303-21;\nDATA;\n#1=CARTESIAN_POINT('',({size}.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n")
        };
        let done = |id: &str| json!({"requestState": "DONE", "resultExternalDataIds": [id]});
        let text = if path.ends_with("/externaldata/step") {
            step(1)
        } else if path.ends_with("/externaldata/large") {
            step(2)
        } else if path.ends_with("/externaldata/PDF") {
            PDF.into()
        } else if path.ends_with("/externaldata/para") {
            "**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz**\nbody".into()
        } else if path.ends_with("/externaldata/DWG") {
            "AC1032 sheet".into()
        } else if path.starts_with("/blobelements/") {
            UPLOADED.into()
        } else {
            let value = if path == "/users/sessioninfo" {
                json!({"id": "me", "name": "Test"})
            } else if path == "/documents" {
                let item = json!({"id": id(1), "name": "Doc", "defaultWorkspace": {"id": id(2)}});
                json!({"items": [item], "next": null})
            } else if path == format!("/documents/{}", id(1)) {
                json!({"name": "Doc", "createdAt": "2026-01-01T00:00:00.000+00:00", "owner": {"name": "Test"}})
            } else if path.ends_with("/versions") {
                json!([
                    {"id": "v0", "name": "Start", "createdAt": "2026-01-01T00:00:00.000+00:00", "microversion": "m0"},
                    {"id": "v1", "name": "V1", "createdAt": "2026-01-02T00:00:00.000+00:00", "microversion": "old"},
                    {"id": "v2", "name": "V2", "createdAt": "2026-01-03T00:00:00.000+00:00", "microversion": "now"},
                ])
            } else if path.ends_with("/workspaces") {
                json!([{"id": id(2), "name": "Main"}])
            } else if path.ends_with("/currentmicroversion") {
                json!({"microversion": "now"})
            } else if path.ends_with("/elements") {
                let file = if path.contains("/m/old/") { "f0" } else { "f1" };
                json!([
                    {"id": "gear", "name": "Gear", "elementType": "PARTSTUDIO"},
                    {"id": "box", "name": "Box", "elementType": "ASSEMBLY"},
                    {"id": "file", "name": "notes.txt", "elementType": "BLOB", "microversionId": file},
                    {"id": "sheet", "name": "Sheet", "elementType": "APPLICATION", "dataType": "onshape-app/drawing"},
                    {"id": "code", "name": "Helpers", "elementType": "FEATURESTUDIO"},
                    {"id": "vars", "name": "Sizes", "elementType": "VARIABLESTUDIO"},
                    {"id": "table", "name": "Table", "elementType": "BILLOFMATERIALS"},
                ])
            } else if path.ends_with("/configuration") {
                json!({"configurationParameters": [{
                    "btType": "BTMConfigurationParameterEnum-105", "parameterId": "size",
                    "defaultValue": "small", "options": [
                        {"option": "small", "optionName": "Small"},
                        {"option": "large", "optionName": "Large"},
                    ],
                }]})
            } else if path.starts_with("/drawings/") {
                done(format)
            } else if parasolid {
                done("para")
            } else if path.ends_with("/translations") || path.ends_with("/export/step") {
                let large = configured.is_some_and(|c| c.contains("large"));
                done(if large { "large" } else { "step" })
            } else if path.ends_with("/bom") {
                json!({"headers": [{"id": "n", "name": "Name"}],
                    "rows": [{"headerIdToValue": {"n": "Bracket"}}]})
            } else if path.starts_with("/assemblies/") {
                json!({"rootAssembly": {"instances": []}})
            } else if path.starts_with("/metadata/") {
                json!({"items": [{"partId": "a",
                    "properties": [{"name": "Supplier code", "value": "7"}]}]})
            } else if path.starts_with("/parts/") {
                json!([{"partId": "a", "name": "Bracket", "bodyType": "solid",
                    "customProperties": {"x": "7"}}])
            } else if path.starts_with("/featurestudios/") {
                json!({"contents": "// helpers\n"})
            } else if path.ends_with("/features") {
                json!({"features": [{"featureType": "extrude", "featureId": "e"}]})
            } else {
                json!({})
            };
            value.to_string()
        };
        answer(200, text, None).unwrap()
    }
}

pub(super) fn everything(dir: &Path) -> Options {
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts.wait_for_allowance = true;
    opts.shapes_first = true;
    opts.all_workspaces = true;
    opts.company_documents = true;
    opts.linked_documents = true;
    opts.assembly_definitions = true;
    opts.part_properties = true;
    opts.configurations = true;
    opts.document_info = true;
    opts.drawing_formats = DrawingFormats::parse("pdf,dwg").unwrap();
    opts.shape_formats = ShapeFormats::parse("step,parasolid").unwrap();
    opts.named_versions = NamedVersions::All;
    opts.folders = Folders::Chosen(true);
    opts
}

fn export(opts: &Options, account: &mut Everything) -> Summary {
    export_all_with_transport(
        opts,
        &|_| {},
        Arc::default(),
        account,
        &TestClock(RefCell::new(UNIX_EPOCH)),
        &|_| true,
    )
    .unwrap()
}

/// Every file below `dir`, relative to it.
fn tree(dir: &Path) -> Vec<PathBuf> {
    let mut all = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                all.push(path.strip_prefix(dir).unwrap().to_path_buf());
            }
        }
    }
    all.sort();
    all
}

/// The saved files: not the progress file and its lists, the logs, or the overview page.
fn saved_in(dir: &Path) -> Vec<String> {
    tree(dir)
        .iter()
        .filter_map(|path| {
            let name = path.file_name()?.to_string_lossy().into_owned();
            let own = name.starts_with("state.json")
                || name.starts_with("lifeboat-")
                || name.ends_with(".history.html")
                || name == "index.html";
            (!own).then_some(name)
        })
        .collect()
}

/// Requests that fetch an item or something about one.
const ITEMS: [&str; 12] = [
    "/export/step",
    "/translations",
    "/externaldata/",
    "/blobelements/",
    "/featurestudios/",
    "/variables",
    "/metadata/",
    "/bom",
    "/assemblies/",
    "/configuration",
    "/features",
    "/v/v1/",
];

fn check(out: &Path, files: usize) {
    let found = check_folder(out, "state.json", &AtomicBool::new(false), &mut |_, _| {}).unwrap();
    assert_eq!(found.list, FileList::Read);
    assert!(found.bad.is_empty(), "{:?}", found.bad);
    assert_eq!((found.checked, found.not_checked), (files, 0));
    assert!(verify(&out.join("state.json")).unwrap().ok());
}

#[test]
fn every_kind_of_tab_with_every_option_is_saved_once_in_order_and_moves_whole() {
    let dir = tmp_dir("combined-everything");
    let out = dir.join("out");
    let opts = everything(&dir);
    let mut account = Everything::default();
    let summary = export(&opts, &mut account);
    assert!(summary.halted.is_none(), "{:?}", summary.halted);
    // Six tabs now, and six in the older version.
    assert_eq!((summary.saved, summary.failed), (12, 0));
    assert_eq!((summary.empty_tabs, summary.same_shape_tabs), (0, 0));
    assert_eq!(
        summary.not_saved,
        BTreeMap::from([("bill_of_materials".to_owned(), 1)])
    );

    let asked = account.take();
    let at = |wanted: &dyn Fn(&str) -> bool| {
        let all: Vec<usize> = (0..asked.len()).filter(|&n| wanted(&asked[n])).collect();
        assert!(!all.is_empty(), "{asked:?}");
        (all[0], all[all.len() - 1])
    };
    let current = |path: &str| path.contains("/w/") && !path.ends_with(" configured");
    let order = [
        // What is known to cost little: shapes, the drawing, the file, and the versions' names.
        (
            at(&|p| current(p) && p.ends_with("/export/step")).0,
            [
                at(&|p| current(p) && p.ends_with("/translations")).1,
                at(&|p| p.ends_with(" PDF") && p.contains("/w/")).1,
                at(&|p| p.starts_with("/blobelements/") && p.contains("/w/")).1,
                at(&|p| p.ends_with("/versions")).0,
            ]
            .into_iter()
            .max()
            .unwrap(),
        ),
        at(&|p| {
            let studio = p.starts_with("/featurestudios/") || p.ends_with("/variables");
            studio && (p.contains("/m/now/e/code") || p.contains("/m/now/e/vars/"))
        }),
        at(&|p| p.starts_with("/assemblies/") && p.ends_with("/e/box")),
        at(&|p| p.starts_with("/metadata/") || p.ends_with("/bom")),
        at(&|p| p.ends_with("/features")),
        // What every design needs once is there: now the second formats, and the rest.
        at(&|p| p.ends_with(" DWG")),
        at(&|p| p.ends_with(" parasolid")),
        at(&|p| p.ends_with(" configured")),
        at(&|p| p.contains("/v/v1/")),
    ];
    for pair in order.windows(2) {
        assert!(pair[0].1 < pair[1].0, "{order:?} {asked:?}");
    }

    let files = saved_in(&out);
    for end in [
        "Gear.onshape-bundle",
        "Gear.step",
        "Box.step",
        "Box.assembly.json",
        "notes.txt",
        "Sheet.pdf",
        "Sheet.dwg",
        "Gear.x_t",
        "Box.x_t",
        "Helpers.fs",
        "Sizes.variables.json",
        "Gear (Large).step",
        "Box (Large).step",
        "Box.bom.csv",
        "parts.csv",
        "document.json",
        "V1 - Gear.step",
        "V1 - Box.step",
        "V1 - Sheet.pdf",
        "V1 - Helpers.fs",
        "V1 - Sizes.variables.json",
        "V1 - notes.txt",
    ] {
        assert!(
            files.iter().any(|name| name.ends_with(end)),
            "{end}: {files:?}"
        );
    }
    // Every file beside the progress file is in the one list of them.
    for path in tree(&out) {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if let Some(suffix) = name.strip_prefix("state.json") {
            let known = Beside::ALL.iter().any(|file| file.suffix() == suffix);
            assert!(suffix.is_empty() || known, "{name}");
        }
    }
    let page = std::fs::read_to_string(out.join("index.html")).unwrap();
    for name in [
        "Helpers.fs",
        "(Large).step",
        "Box.bom.csv",
        "parts.csv",
        "Sheet.dwg",
        "Gear.x_t",
        "Box.x_t",
    ] {
        assert!(page.contains(name), "{name}");
    }
    check(&out, files.len());

    let summary = export(&opts, &mut account);
    assert_eq!((summary.saved, summary.failed), (0, 0));
    let again = account.take();
    for part in ITEMS {
        assert!(!again.iter().any(|p| p.contains(part)), "{part}: {again:?}");
    }
    assert_eq!(saved_in(&out), files);

    // Copied elsewhere, the folder is whole, and an export into it fetches nothing.
    let copy = tmp_dir("combined-everything-copy");
    for path in tree(&out) {
        let target = copy.join("out").join(&path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(out.join(&path), target).unwrap();
    }
    std::fs::rename(&out, dir.join("gone")).unwrap();
    let moved = copy.join("out");
    check(&moved, files.len());
    let summary = export(&everything(&copy), &mut account);
    assert_eq!((summary.saved, summary.failed), (0, 0));
    let again = account.take();
    for part in ITEMS {
        assert!(!again.iter().any(|p| p.contains(part)), "{part}: {again:?}");
    }
    assert_eq!(saved_in(&moved), files);
    check(&moved, files.len());
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(copy).unwrap();
}

/// One file or more of each kind.
const OF_EVERY_KIND: [&str; 14] = [
    "Helpers.fs",
    "Sizes.variables.json",
    "Sheet.dwg",
    "Gear.x_t",
    "Box.x_t",
    "Box.assembly.json",
    "Box.bom.csv",
    "Box (Large).step",
    "V1 - Gear.step",
    "V1 - Box.step",
    "V1 - Sheet.pdf",
    "V1 - notes.txt",
    "V1 - Helpers.fs",
    "V1 - Sizes.variables.json",
];

/// Whether there is a file of this name, of the version only when the name says so.
fn has(files: &[String], end: &str) -> bool {
    let version = end.starts_with("V1 - ");
    files
        .iter()
        .any(|name| name.ends_with(end) && name.contains("V1 - ") == version)
}

/// The files that a limit on `kind` keeps from an export that does not wait.
fn lost_with(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Shapes | Kind::Assemblies | Kind::Drawings => unreachable!("not in Kind::ALL"),
        Kind::FeatureStudios => &["Helpers.fs", "V1 - Helpers.fs"],
        Kind::VariableStudios => &["Sizes.variables.json", "V1 - Sizes.variables.json"],
        Kind::DrawingFormats => &["Sheet.dwg"],
        Kind::ShapeFormats => &["Gear.x_t", "Box.x_t"],
        Kind::Definitions => &["Box.assembly.json"],
        Kind::Parts => &["Box.bom.csv"],
        Kind::Configurations => &["Box (Large).step"],
        Kind::VersionPartStudios => &["V1 - Gear.step"],
        Kind::VersionAssemblies => &["V1 - Box.step"],
        Kind::VersionDrawings => &["V1 - Sheet.pdf"],
        Kind::VersionFiles => &["V1 - notes.txt"],
        Kind::Versions => &[
            "V1 - Gear.step",
            "V1 - Box.step",
            "V1 - Sheet.pdf",
            "V1 - notes.txt",
            "V1 - Helpers.fs",
            "V1 - Sizes.variables.json",
        ],
    }
}

#[test]
fn without_waiting_a_limit_on_one_kind_ends_only_that_kind() {
    for (n, &limited) in Kind::ALL.iter().enumerate() {
        let dir = tmp_dir(&format!("combined-limit-{n}"));
        let mut opts = everything(&dir);
        opts.wait_for_allowance = false;
        let mut account = Everything {
            limited: Some(limited),
            ..Everything::default()
        };
        let said = RefCell::new(Vec::new());
        let summary = export_all_with_transport(
            &opts,
            &|event| match event {
                Event::Step { text } => said.borrow_mut().push(text),
                Event::Error { plain } => said.borrow_mut().push(plain),
                _ => {}
            },
            Arc::default(),
            &mut account,
            &TestClock(RefCell::new(UNIX_EPOCH)),
            &|_| true,
        )
        .unwrap();
        assert!(
            summary.halted.is_none(),
            "{limited:?}: {:?}",
            summary.halted
        );
        let said = said.into_inner();
        assert!(
            said.iter().any(|text| text == limited.message()),
            "{limited:?}: {said:?}"
        );
        // A studio is a tab of the export, so it is listed as not saved.
        let studio = matches!(limited, Kind::FeatureStudios | Kind::VariableStudios);
        assert_eq!(summary.failed, usize::from(studio), "{limited:?}");
        let files = saved_in(&dir.join("out"));
        for end in OF_EVERY_KIND {
            let lost = lost_with(limited).contains(&end);
            assert_eq!(has(&files, end), !lost, "{limited:?} {end}: {files:?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// [`Everything`] with limits of hours on some kinds, and the time of every request.
struct Timed<'a> {
    clock: &'a TestClock,
    account: Everything,
    /// The kind, the length of its limit, and once it was asked for: its request and the end.
    limits: Vec<(Kind, Duration, Option<(String, Duration)>)>,
    /// Onshape then also refuses to say who is signed in: the whole account is limited.
    whole_account: bool,
    asked: Vec<(Duration, String)>,
    early: usize,
}
impl TestClock {
    fn since_start(&self) -> Duration {
        self.now().duration_since(UNIX_EPOCH).unwrap()
    }
}
impl Transport for Timed<'_> {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        let now = self.clock.since_start();
        let format = body
            .as_ref()
            .and_then(|body| body["formatName"].as_str())
            .unwrap_or("")
            .to_owned();
        let configured = body
            .as_ref()
            .is_some_and(|body| body["configuration"].is_string());
        let group = fetch::endpoint_group(path);
        if self.whole_account
            && path == "/users/sessioninfo"
            && self
                .limits
                .iter()
                .any(|(_, _, hit)| hit.as_ref().is_some_and(|(_, end)| now < *end))
        {
            return limit(60).unwrap();
        }
        for (kind, length, hit) in &mut self.limits {
            match hit {
                Some((limited, end)) if *limited == group && now < *end => {
                    self.early += 1;
                    return limit((*end - now).as_secs()).unwrap();
                }
                Some(_) => {}
                None => {
                    let asks_for_it = match kind {
                        // Its choices are also a request of the histories.
                        Kind::Configurations => configured && path.contains("/e/box/"),
                        _ => Everything::asks_for(*kind, path, &format),
                    };
                    if asks_for_it {
                        *hit = Some((group, now + *length));
                        return limit(length.as_secs()).unwrap();
                    }
                }
            }
        }
        self.asked.push((now, path.to_owned()));
        self.account.call(method, path, query, body, binary)
    }
}

/// One export with limits, waiting on. Returns the transport and what was said, with its time.
fn timed<'a>(
    dir: &Path,
    clock: &'a TestClock,
    limits: &[(Kind, u64)],
    whole_account: bool,
) -> (Timed<'a>, Vec<(Duration, String)>) {
    let mut transport = Timed {
        clock,
        account: Everything::default(),
        limits: limits
            .iter()
            .map(|&(kind, hours)| (kind, Duration::from_secs(hours * 3600), None))
            .collect(),
        whole_account,
        asked: Vec::new(),
        early: 0,
    };
    let said = RefCell::new(Vec::new());
    let summary = export_all_with_transport(
        &everything(dir),
        &|event| match event {
            Event::Step { text } | Event::Error { plain: text } => {
                said.borrow_mut().push((clock.since_start(), text));
            }
            _ => {}
        },
        Arc::default(),
        &mut transport,
        clock,
        &|_| true,
    )
    .unwrap();
    assert!(summary.halted.is_none(), "{limits:?}: {:?}", summary.halted);
    // Also the older version is complete.
    assert_eq!((summary.saved, summary.failed), (12, 0), "{limits:?}");
    let files = saved_in(&dir.join("out"));
    for end in OF_EVERY_KIND {
        assert!(has(&files, end), "{limits:?} {end}: {files:?}");
    }
    // What was put aside gets the name it would have had at once.
    assert!(
        !files.iter().any(|name| name.contains(" (2)")),
        "{limits:?}: {files:?}"
    );
    assert_eq!(transport.early, 0, "{limits:?}");
    (transport, said.into_inner())
}

/// When the last request of the histories was answered.
fn histories_done(transport: &Timed<'_>) -> Duration {
    let of_histories = |path: &str| path.ends_with("/features") || path.ends_with("/featurescript");
    transport
        .asked
        .iter()
        .filter(|(_, path)| of_histories(path))
        .map(|(at, _)| *at)
        .max()
        .unwrap()
}

/// When the first request whose path passes was answered.
fn first(transport: &Timed<'_>, wanted: impl Fn(&str) -> bool) -> Duration {
    transport
        .asked
        .iter()
        .find(|(_, path)| wanted(path))
        .unwrap()
        .0
}

const HOURS_11: Duration = Duration::from_secs(11 * 3600);

#[test]
fn a_kind_limited_for_hours_is_put_aside_while_the_histories_go_on() {
    for (n, &kind) in Kind::ALL.iter().enumerate() {
        let dir = tmp_dir(&format!("combined-aside-{n}"));
        let clock = TestClock(RefCell::new(UNIX_EPOCH));
        let (transport, said) = timed(&dir, &clock, &[(kind, 11)], false);
        // A history has the variables of its Part Studio, from the same address as a Variable
        // Studio: Onshape limits both together, so then the histories wait too.
        let shared = matches!(kind, Kind::VariableStudios);
        assert_eq!(histories_done(&transport) < HOURS_11, !shared, "{kind:?}");
        // The kind was completed in the same run.
        assert!(clock.since_start() >= HOURS_11, "{kind:?}");
        // A wait is named only when nothing else is left.
        let waits: Vec<_> = said
            .iter()
            .filter(|(_, text)| text.starts_with("Onshape needs a break before"))
            .collect();
        assert!(!waits.is_empty(), "{kind:?}: {said:?}");
        for (at, text) in waits {
            assert!(
                shared || *at >= histories_done(&transport),
                "{kind:?}: {text}"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn two_kinds_come_back_each_when_its_own_wait_is_over() {
    let dir = tmp_dir("combined-aside-two");
    let clock = TestClock(RefCell::new(UNIX_EPOCH));
    let limits = [(Kind::DrawingFormats, 11), (Kind::Parts, 3)];
    let (transport, _) = timed(&dir, &clock, &limits, false);
    let hours_3 = Duration::from_secs(3 * 3600);
    assert!(histories_done(&transport) < hours_3);
    let parts = first(&transport, |path| {
        path.starts_with("/metadata/") || path.ends_with("/bom")
    });
    assert!(parts >= hours_3 && parts < HOURS_11, "{parts:?}");
    assert!(first(&transport, |path| path.ends_with("/externaldata/DWG")) >= HOURS_11);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_limit_of_the_whole_account_pauses_everything() {
    let dir = tmp_dir("combined-aside-account");
    let clock = TestClock(RefCell::new(UNIX_EPOCH));
    let (transport, _) = timed(&dir, &clock, &[(Kind::Parts, 11)], true);
    assert!(histories_done(&transport) >= HOURS_11);
    std::fs::remove_dir_all(dir).unwrap();
}
