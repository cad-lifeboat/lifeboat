//! The list of parts and mates that is saved beside the STEP file of an assembly.
use super::waiting_tests::TestClock;
use super::*;
use crate::test_support::tmp_dir;
use std::cell::RefCell;

const ID: &str = "0123456789abcdef01234567";
const ASM: &str = "abcdef0123456789abcdef01";
const STEP: &str = "ISO-10303-21;assembly placed partsEND-ISO-10303-21;";

/// A document with an assembly, a Part Studio without parts, and a text file.
#[derive(Default)]
struct Server {
    asked: Vec<String>,
    /// What the list of parts is answered with, when it is not given.
    status: Option<u16>,
}
impl Server {
    fn definitions(&self) -> usize {
        let asked = self.asked.iter();
        asked.filter(|path| is_definition(path)).count()
    }
    fn position(&self, wanted: impl Fn(&str) -> bool) -> usize {
        self.asked.iter().position(|path| wanted(path)).unwrap()
    }
}
fn is_definition(path: &str) -> bool {
    path == format!("/assemblies/d/{ID}/m/mid/e/{ASM}")
}
impl Transport for Server {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        query: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.asked.push(path.to_owned());
        let mut status = 200;
        let text = if is_definition(path) {
            assert!(query.contains("includeMateFeatures=true"));
            assert!(query.contains("includeMateConnectors=true"));
            status = self.status.unwrap_or(200);
            let part = |element: &str, revision: &str| json!({"documentId": ID, "elementId": element, "documentMicroversion": revision});
            json!({
                "rootAssembly": {
                    "instances": [part("studio", "mid"), part("studio", "older")],
                    "occurrences": [{"path": ["a"], "transform": [1, 0, 0, 0]}],
                },
                "subAssemblies": [{"instances": [part("studio", "mid")]}],
            })
            .to_string()
        } else if path.ends_with("/elements") {
            json!([
                {"id": ASM, "name": "Top", "elementType": "ASSEMBLY"},
                {"id": "layout", "name": "Layout", "elementType": "PARTSTUDIO"},
                {"id": "file", "name": "notes.txt", "elementType": "BLOB"},
            ])
            .to_string()
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": "mid"}).to_string()
        } else if path.starts_with("/assemblies/") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["assembly"]}).to_string()
        } else if path.ends_with("/externaldata/assembly") {
            STEP.into()
        } else if path.starts_with("/parts/") {
            "[]".into()
        } else if path.ends_with("/features") {
            json!({"features": [{"featureType": "extrude", "featureId": "e"}]}).to_string()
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

fn options(dir: &Path) -> Options {
    let mut opts = Options::new(dir.join("profile"), dir.to_path_buf());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("state"));
    opts.assembly_definitions = true;
    opts
}

fn run(link: &str, opts: &Options, server: &mut Server) -> (Summary, Vec<Event>) {
    let events = RefCell::new(Vec::new());
    let summary = export_with_transport(
        &[link.to_owned()],
        opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        server,
        &TestClock::new(),
    )
    .unwrap();
    (summary, events.into_inner())
}

fn assembly_link() -> String {
    format!("https://cad.onshape.com/documents/{ID}/w/{ID}/e/{ASM}")
}

fn read(dir: &Path, name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join(name)).unwrap()).unwrap()
}

const BESIDE: &str = "onshape - Top.assembly.json";

/// A progress file of an earlier version, with the assembly and a Part Studio saved.
fn saved_before(dir: &Path) {
    let record = |element: &str, name: &str| {
        let path = dir.join(name);
        std::fs::write(&path, STEP).unwrap();
        json!({"document": ID, "element": element, "microversion": "mid", "path": path,
            "file_size": STEP.len()})
    };
    let rows = json!([
        record(ASM, "onshape - Top.step"),
        record("studio", "part.step")
    ]);
    std::fs::write(dir.join("state"), rows.to_string()).unwrap();
}

#[test]
fn an_assembly_saved_before_gets_its_list_without_another_step_file() {
    let dir = tmp_dir("definitions-added");
    let opts = options(&dir);
    saved_before(&dir);
    let mut server = Server::default();
    let (summary, _) = run(&assembly_link(), &opts, &mut server);
    assert_eq!((summary.saved, summary.skipped, summary.failed), (0, 1, 0));
    assert_eq!(server.definitions(), 1);
    assert!(!server
        .asked
        .iter()
        .any(|path| path.contains("/translations")));
    let saved = read(&dir, BESIDE);
    assert_eq!(saved["stepFile"], "onshape - Top.step");
    assert_eq!(saved["document"]["microversion"], "mid");
    let definition = &saved["definition"];
    let instances = &definition["rootAssembly"]["instances"];
    assert_eq!(instances[0]["savedFile"], "part.step");
    // Another revision is not the saved one.
    assert_eq!(instances[1]["savedFile"], Value::Null);
    assert_eq!(
        definition["subAssemblies"][0]["instances"][0]["savedFile"],
        "part.step"
    );
    assert_eq!(definition["rootAssembly"]["occurrences"][0]["path"][0], "a");
    // The progress file holds what it did before: older versions read it the same way.
    let state = resume::load(opts.state_file.as_deref()).unwrap();
    assert_eq!(state.len(), 2);

    server.asked.clear();
    run(&assembly_link(), &opts, &mut server);
    assert_eq!(server.definitions(), 0);

    // Without the note of it, the file in the folder is enough.
    std::fs::remove_file(dir.join("state.definitions")).unwrap();
    run(&assembly_link(), &opts, &mut server);
    assert_eq!(server.definitions(), 0);

    // A removed file is asked for again.
    std::fs::remove_file(dir.join(BESIDE)).unwrap();
    run(&assembly_link(), &opts, &mut server);
    assert_eq!(server.definitions(), 1);
    assert!(dir.join(BESIDE).is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_of_the_person_with_that_name_stays() {
    let dir = tmp_dir("definitions-name");
    let opts = options(&dir);
    saved_before(&dir);
    std::fs::write(dir.join(BESIDE), "mine").unwrap();
    run(&assembly_link(), &opts, &mut Server::default());
    assert_eq!(std::fs::read_to_string(dir.join(BESIDE)).unwrap(), "mine");
    let other = read(&dir, "onshape - Top.assembly (2).json");
    assert_eq!(other["element"], ASM);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn lists_come_after_the_files_and_before_the_histories() {
    let dir = tmp_dir("definitions-order");
    let mut opts = options(&dir);
    opts.wait_for_allowance = true;
    opts.shapes_first = true;
    let mut server = Server::default();
    let link = format!("https://cad.onshape.com/documents/{ID}/w/{ID}");
    run(&link, &opts, &mut server);
    let definition = server.position(is_definition);
    assert!(server.position(|path| path.starts_with("/blobelements/")) < definition);
    assert!(definition < server.position(|path| path.ends_with("/features")));
    assert!(dir.join(BESIDE).is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_list_that_onshape_does_not_give_is_no_failure_and_not_asked_for_again() {
    let dir = tmp_dir("definitions-refused");
    let opts = options(&dir);
    let mut server = Server {
        status: Some(404),
        ..Server::default()
    };
    let (summary, events) = run(&assembly_link(), &opts, &mut server);
    assert_eq!((summary.saved, summary.failed), (1, 0));
    assert!(!events
        .iter()
        .any(|e| matches!(e, Event::Error { .. } | Event::FailedItem { .. })));
    assert!(dir.join("onshape - Top.step").is_file());
    assert!(!dir.join(BESIDE).exists());
    let log = std::fs::read_to_string(dir.join("lifeboat-onshape.log")).unwrap();
    assert!(log.contains("\tno definition\t"));
    run(&assembly_link(), &opts, &mut server);
    assert_eq!(server.definitions(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_list_that_could_not_be_had_is_added_by_a_later_run() {
    let dir = tmp_dir("definitions-later");
    let opts = options(&dir);
    let mut server = Server {
        status: Some(500),
        ..Server::default()
    };
    let (summary, _) = run(&assembly_link(), &opts, &mut server);
    assert_eq!((summary.saved, summary.failed), (1, 0));
    assert!(summary.halted.is_none());
    assert!(!dir.join(BESIDE).exists());

    server = Server::default();
    let (summary, _) = run(&assembly_link(), &opts, &mut server);
    assert_eq!((summary.skipped, summary.failed), (1, 0));
    assert_eq!(server.definitions(), 1);
    assert!(!server
        .asked
        .iter()
        .any(|path| path.contains("/translations")));
    assert!(dir.join(BESIDE).is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn nothing_more_is_asked_when_the_lists_are_turned_off() {
    let dir = tmp_dir("definitions-off");
    let mut opts = options(&dir);
    opts.assembly_definitions = false;
    let mut server = Server::default();
    run(&assembly_link(), &opts, &mut server);
    assert_eq!(server.definitions(), 0);
    assert!(!dir.join(BESIDE).exists());
    assert!(!dir.join("state.definitions").exists());
    std::fs::remove_dir_all(dir).unwrap();
}
