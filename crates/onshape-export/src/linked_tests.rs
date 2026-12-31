//! Parts from other documents: what is said about them, and saving them too. Documents 0 and up are
//! the person's own; the others belong to somebody else.
use super::*;
use crate::test_support::tmp_dir;
use crate::waiting_tests::{answer, id, write_download, TestClock};

const STEP: &str = "ISO-10303-21;\nEND-ISO-10303-21;\n";
/// The same with a point, which tells one configuration from another.
const POINT: &str = "ISO-10303-21;\n#1=CARTESIAN_POINT('',(1.,2.,3.));\nEND-ISO-10303-21;\n";
const PARASOLID: &str = "**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz**\nbody";
/// The current revision of every document.
const NOW: &str = "now";

/// A tab of another document at a revision: document, tab, and revision.
type Use = (usize, &'static str, &'static str);

/// Every document has an assembly `asm`, "Box", and a Part Studio `gear`, "Gear".
#[derive(Default)]
struct Account {
    asked: Vec<String>,
    /// How many documents the person owns.
    own: usize,
    /// What the assembly of a document uses. Without an entry, the Part Studio beside it.
    uses: HashMap<usize, Vec<Use>>,
    /// The namespace in the feature list of a document's Part Studio.
    derived: HashMap<usize, String>,
    names: HashMap<usize, String>,
    /// Documents that this account may not open.
    refused: HashSet<usize>,
    /// Documents whose shapes this account may not export.
    view_only: HashSet<usize>,
    /// After so many STEP files, the next one is refused once for 12 hours.
    limit_after: Option<usize>,
    /// Where the end mark of a document's Part Studio is.
    marks: HashMap<usize, usize>,
    /// Documents whose histories this account may not read.
    no_history: HashSet<usize>,
    /// The export also saves part properties.
    properties: bool,
    /// Documents whose part properties and parts lists this account may not read.
    no_properties: HashSet<usize>,
    /// Documents whose lists of parts and mates this account may not read.
    no_lists: HashSet<usize>,
    /// Documents whose Part Studio has two sizes.
    sizes: HashSet<usize>,
    /// The export also saves Parasolid files.
    parasolid: bool,
    /// Documents whose shapes this account may not have as Parasolid.
    no_parasolid: HashSet<usize>,
    /// The export also saves every configuration.
    configurations: bool,
    /// Documents of which this account may have only the default configuration.
    only_default: HashSet<usize>,
    /// Requests whose path has this in it are refused, such as those about a deleted version.
    refused_at: Option<String>,
    /// The person stops the export when this is asked for.
    stop_at: Option<String>,
    cancel: Arc<AtomicBool>,
}

fn number(path: &str) -> Option<usize> {
    path.split('/')
        .find(|part| part.len() == 24)
        .and_then(|part| usize::from_str_radix(part, 16).ok())
}

impl Account {
    fn new(own: usize, uses: &[(usize, &[Use])]) -> Self {
        Self {
            own,
            uses: uses
                .iter()
                .map(|(document, uses)| (*document, uses.to_vec()))
                .collect(),
            ..Self::default()
        }
    }
    fn name(&self, n: usize) -> String {
        let name = self.names.get(&n).cloned();
        name.unwrap_or_else(|| format!("Doc {n}"))
    }
    /// Requests about a document whose path ends like this.
    fn count(&self, document: usize, end: &str) -> usize {
        let asked = self.asked.iter();
        asked
            .filter(|path| number(path) == Some(document) && path.ends_with(end))
            .count()
    }
    fn position(&self, document: usize, end: &str) -> usize {
        let mut asked = self.asked.iter();
        asked
            .position(|path| number(path) == Some(document) && path.ends_with(end))
            .unwrap()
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
        body: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.asked.push(path.to_owned());
        if self.stop_at.as_deref().is_some_and(|at| path.contains(at)) {
            self.cancel.store(true, Ordering::Relaxed);
        }
        let document = number(path);
        let shape = path.ends_with("/export/step") || path.ends_with("/translations");
        if document
            .is_some_and(|n| self.refused.contains(&n) || shape && self.view_only.contains(&n))
        {
            return answer(404, String::new(), None).unwrap();
        }
        if path.ends_with("/export/step") {
            match self.limit_after {
                Some(0) => {
                    self.limit_after = None;
                    return crate::waiting_tests::limit(12 * 3600).unwrap();
                }
                Some(left) => self.limit_after = Some(left - 1),
                None => {}
            }
        }
        let n = document.unwrap_or(0);
        let body = body.unwrap_or_default();
        let parasolid = body["formatName"] == "PARASOLID";
        if parasolid && self.no_parasolid.contains(&n)
            || body["configuration"].is_string() && self.only_default.contains(&n)
        {
            return answer(404, String::new(), None).unwrap();
        }
        let gone = self.refused_at.as_deref();
        if gone.is_some_and(|gone| path.contains(gone))
            || path.ends_with("/features") && self.no_history.contains(&n)
            || (path.starts_with("/metadata/") || path.ends_with("/bom"))
                && self.no_properties.contains(&n)
            || path.starts_with("/assemblies/")
                && path.ends_with("/e/asm")
                && self.no_lists.contains(&n)
        {
            return answer(404, String::new(), None).unwrap();
        }
        let value = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"})
        } else if path == "/documents" {
            let items: Vec<Value> = (0..self.own)
                .map(|n| json!({"id": id(n), "name": self.name(n), "defaultWorkspace": {"id": id(1000 + n)}}))
                .collect();
            json!({"items": items, "next": null})
        } else if path.ends_with("/currentmicroversion") {
            assert!(!path.contains("/m/"), "{path}");
            json!({"microversion": NOW})
        } else if path.ends_with("/elements") {
            json!([
                {"id": "gear", "name": "Gear", "elementType": "PARTSTUDIO"},
                {"id": "asm", "name": "Box", "elementType": "ASSEMBLY"},
            ])
        } else if parasolid {
            json!({"requestState": "DONE", "resultExternalDataIds": ["parasolid"]})
        } else if shape {
            json!({"requestState": "DONE", "resultExternalDataIds": ["step"]})
        } else if path.starts_with("/assemblies/") {
            let own = [(n, "gear", NOW)];
            let uses = self.uses.get(&n).map_or(&own[..], Vec::as_slice);
            let instances: Vec<Value> = uses
                .iter()
                .map(|(document, tab, at)| json!({"documentId": id(*document), "elementId": tab, "documentMicroversion": at, "documentVersion": format!("v{at}")}))
                .collect();
            json!({"rootAssembly": {"instances": instances}, "subAssemblies": []})
        } else if path.ends_with("/configuration") && self.sizes.contains(&n) {
            json!({"configurationParameters": [{
                "btType": "BTMConfigurationParameterEnum-105", "parameterId": "size",
                "defaultValue": "small", "options": [{"option": "small"}, {"option": "large"}],
            }]})
        } else if path.starts_with("/metadata/") {
            json!({"items": []})
        } else if path.starts_with("/parts/") {
            json!([{"partId": "a", "name": "Part", "bodyType": "solid"}])
        } else if path.ends_with("/features") {
            let mut list = match self.derived.get(&n) {
                Some(namespace) => json!({"features": [{
                    "featureType": "derived", "featureId": "d",
                    "parameters": [{"btType": "BTMParameterDerived-864", "namespace": namespace}],
                }]}),
                None => json!({"features": [{"featureType": "extrude", "featureId": "e"}]}),
            };
            if let Some(mark) = self.marks.get(&n) {
                list["rollbackIndex"] = json!(mark);
            }
            list
        } else if path.ends_with("/bodydetails") {
            json!({"bodies": []})
        } else if document.is_some_and(|n| path == format!("/documents/{}", id(n))) {
            json!({"name": self.name(n)})
        } else {
            json!({})
        };
        let text = if path.ends_with("/externaldata/step") {
            let step = if self.configurations { POINT } else { STEP };
            step.to_owned()
        } else if path.ends_with("/externaldata/parasolid") {
            PARASOLID.to_owned()
        } else {
            value.to_string()
        };
        answer(200, text, None).unwrap()
    }
}

fn run(dir: &Path, account: &mut Account, on: bool) -> (Summary, Vec<Event>) {
    account.asked.clear();
    account.cancel = Arc::default();
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts.wait_for_allowance = true;
    opts.shapes_first = true;
    opts.assembly_definitions = true;
    opts.linked_documents = on;
    opts.part_properties = account.properties;
    opts.shape_formats.parasolid = account.parasolid;
    opts.configurations = account.configurations;
    let events = RefCell::new(Vec::new());
    let cancel = account.cancel.clone();
    let summary = export_all_with_transport(
        &opts,
        &|event| events.borrow_mut().push(event),
        cancel,
        account,
        &TestClock::new(),
        &|_| true,
    )
    .unwrap();
    (summary, events.into_inner())
}

fn linked(designs: usize, documents: usize, other_revision: usize) -> Option<LinkedDocuments> {
    Some(LinkedDocuments {
        designs,
        documents,
        other_revision,
    })
}

fn there(dir: &Path, name: &str) -> bool {
    dir.join("out").join(name).is_file()
}

/// What the overview page says about other documents, read back from it.
fn others_on_page(dir: &Path) -> Vec<Value> {
    let html = std::fs::read_to_string(dir.join("out/index.html")).unwrap();
    let data = html.split("type=\"application/json\">").nth(1).unwrap();
    let data: Value = serde_json::from_str(data.split("</script>").next().unwrap()).unwrap();
    data["others"].as_array().cloned().unwrap_or_default()
}

fn steps(events: &[Event], part: &str) -> usize {
    let said = |event: &&Event| matches!(event, Event::Step { text } if text.contains(part));
    events.iter().filter(said).count()
}

const MIXED: &[(usize, &[Use])] = &[(
    0,
    &[(1, "gear", NOW), (5, "gear", "rev5"), (1, "gear", "old")],
)];

#[test]
fn an_assembly_with_own_foreign_and_older_parts_names_what_is_missing() {
    let dir = tmp_dir("linked-off");
    let mut account = Account::new(2, MIXED);
    let (summary, events) = run(&dir, &mut account, false);
    assert_eq!((summary.failed, summary.saved), (0, 4));
    assert_eq!(summary.linked_documents, linked(1, 1, 1));
    assert!(
        matches!(events.last(), Some(Event::Finished { linked_documents, .. })
        if *linked_documents == summary.linked_documents)
    );
    // Nothing is asked of Onshape for it, and nothing is kept.
    assert!(!account.asked.iter().any(|path| number(path) == Some(5)));
    assert_eq!(account.count(1, "/m/old/elements"), 0);
    assert!(!there(&dir, "state.json.linked"));

    let others = others_on_page(&dir);
    assert_eq!(others.len(), 2);
    // The one with a name comes first.
    assert_eq!(
        (&others[0]["n"], &others[0]["o"]),
        (&json!("Doc 1"), &json!(true))
    );
    assert_eq!(
        (&others[1]["n"], &others[1]["o"]),
        (&json!(""), &json!(false))
    );
    let address = format!("https://cad.onshape.com/documents/{}/v/vrev5/e/gear", id(5));
    assert_eq!(others[1]["u"], json!([address]));
    let design = &others[1]["d"][0];
    assert_eq!(
        (&design["d"], &design["t"]),
        (&json!("Doc 0"), &json!("Box"))
    );
    assert_eq!(design["f"][0]["h"], "./Doc%200%20-%20Box.step");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_choice_saves_exactly_the_tabs_that_are_used_shapes_first() {
    let dir = tmp_dir("linked-on");
    let mut account = Account::new(2, MIXED);
    let (summary, _) = run(&dir, &mut account, true);
    // Two tabs of each own document, and the two that are used.
    assert_eq!((summary.failed, summary.saved), (0, 6));
    assert_eq!(summary.linked_documents, None);
    assert!(others_on_page(&dir).is_empty());
    assert!(there(&dir, "Doc 5 - Gear.onshape-bundle") && there(&dir, "Doc 5 - Gear.step"));
    assert!(!there(&dir, "Doc 5 - Box.step"));
    assert_eq!(account.count(5, "/m/rev5/elements"), 1);
    assert_eq!(account.count(1, "/m/old/elements"), 1);
    let first_history = account
        .asked
        .iter()
        .position(|path| path.ends_with("/features"));
    assert!(account.position(5, "/export/step") < first_history.unwrap());
    // The name of the own document is known, and that of the other one is asked for.
    assert_eq!(account.count(1, &format!("/documents/{}", id(1))), 0);
    assert_eq!(account.count(5, &format!("/documents/{}", id(5))), 1);

    // Without the choice, the next run still has them.
    let (summary, _) = run(&dir, &mut account, false);
    assert_eq!((summary.failed, summary.linked_documents), (0, None));
    assert!(there(&dir, "Doc 5 - Gear.onshape-bundle"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn other_documents_take_no_shape_and_no_history_from_the_own_ones() {
    let dir = tmp_dir("linked-limit");
    let mut account = Account::new(3, &[(0, &[(5, "gear", "rev5")])]);
    account.limit_after = Some(1);
    let (summary, _) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.saved), (0, 7));
    assert_eq!(account.limit_after, None);
    // Two shapes of the person's own documents wait for the limit. The other one comes after them.
    for end in ["/export/step", "/features"] {
        let own = |path: &String| number(path).is_some_and(|n| n < 3) && path.ends_with(end);
        let last = account.asked.iter().rposition(own).unwrap();
        assert!(
            last < account.position(5, end),
            "{end}: {:?}",
            account.asked
        );
    }
    assert!(account.position(5, "/elements") > account.position(2, "/export/step"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_derived_part_in_a_part_studio_counts_and_is_followed_after_its_history() {
    let dir = tmp_dir("linked-derived");
    let mut account = Account::new(1, &[]);
    let namespace = format!("d{}::vrelease::egear::mtab", id(5));
    account.derived.insert(0, namespace);
    let (summary, _) = run(&dir, &mut account, false);
    assert_eq!(
        (summary.failed, summary.linked_documents),
        (0, linked(1, 1, 0))
    );
    let address = format!(
        "https://cad.onshape.com/documents/{}/v/release/e/gear",
        id(5)
    );
    assert_eq!(others_on_page(&dir)[0]["u"], json!([address]));

    let (summary, _) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.linked_documents), (0, None));
    assert_eq!(account.count(5, "/v/release/currentmicroversion"), 1);
    assert!(there(&dir, "Doc 5 - Gear.onshape-bundle"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Makes this saved history what version 0.2.0 wrote: it ends at the end mark, and nobody
/// looked at that yet.
fn as_saved_by_0_2_0(dir: &Path, name: &str) {
    let path = dir.join("out").join(name);
    let manifest = bundle::read_member(&path, "manifest.json");
    let mut manifest: Value = serde_json::from_slice(&manifest.unwrap().unwrap()).unwrap();
    manifest["fetcher"] = json!("onshape-export 0.2.0");
    let tab = manifest["elements"][0].as_object_mut().unwrap();
    assert!(tab.remove("end_mark").is_some());
    let replaced = [(
        "manifest.json".to_owned(),
        serde_json::to_vec(&manifest).unwrap(),
    )];
    let mut bytes = Vec::new();
    bundle::rewrite(&path, &replaced, None, &mut bytes, &|| Ok(())).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let state = dir.join("out/state.json");
    let rows = std::fs::read(&state).unwrap();
    let mut rows: Vec<Value> = serde_json::from_slice(&rows).unwrap();
    let is_it = |row: &&mut Value| {
        let path = row["path"].as_str();
        path.is_some_and(|path| path.ends_with(name))
    };
    let row = rows.iter_mut().find(is_it).unwrap();
    let row = row.as_object_mut().unwrap();
    assert_eq!(row.remove("end_checked"), Some(json!(true)));
    row.remove("end_mark");
    row.remove("finish_checked");
    row.insert("file_size".into(), json!(bytes.len()));
    std::fs::write(&state, json!(rows).to_string()).unwrap();
}

#[test]
fn a_short_history_is_completed_and_what_its_design_uses_is_saved_first() {
    let dir = tmp_dir("linked-short");
    let mut account = Account::new(1, &[]);
    let namespace = format!("d{}::vrelease::egear::mtab", id(5));
    account.derived.insert(0, namespace);
    account.marks = HashMap::from([(0, 0), (5, 0)]);
    let (summary, _) = run(&dir, &mut account, false);
    assert_eq!((summary.failed, summary.saved), (0, 2));
    as_saved_by_0_2_0(&dir, "Doc 0 - Gear.onshape-bundle");

    let (summary, events) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.linked_documents), (0, None));
    // The history that was completed, and the part from the other document.
    assert_eq!(summary.saved, 2);
    assert!(there(&dir, "Doc 5 - Gear.onshape-bundle"));
    assert_eq!(account.count(0, "/bodydetails"), 1);
    assert_eq!(account.count(0, "/features"), 0);
    // The saved file says what the design uses before it is completed.
    assert!(account.position(5, "/export/step") < account.position(0, "/bodydetails"));
    // Only in the person's own document does it help to drag the end mark.
    let marks = events.iter().filter_map(|event| match event {
        Event::EndMark { link, .. } => Some((number(link), never_changes(link))),
        _ => None,
    });
    let marks: BTreeSet<_> = marks.collect();
    assert_eq!(marks, BTreeSet::from([(Some(0), false), (Some(5), true)]));
    let html = std::fs::read_to_string(dir.join("out/index.html")).unwrap();
    assert_eq!(html.matches("drag the end mark to the end").count(), 1);
    assert_eq!(html.matches("A version never changes").count(), 1);

    // Nothing changed, so nothing of either is asked for again.
    let (summary, _) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.saved), (0, 0));
    assert_eq!(account.count(0, "/bodydetails"), 0);
    let again = account.asked.iter().filter(|path| number(path) == Some(5));
    assert_eq!(again.count(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_short_history_that_cannot_be_completed_is_not_said_to_be_unsaved() {
    let dir = tmp_dir("linked-short-refused");
    let mut account = Account::new(1, &[(0, &[(5, "gear", "rev5")])]);
    account.marks = HashMap::from([(5, 0)]);
    let (summary, _) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.saved), (0, 3));
    as_saved_by_0_2_0(&dir, "Doc 5 - Gear.onshape-bundle");

    account.refused_at = Some("/bodydetails".into());
    let (summary, events) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.halted), (0, None));
    assert_eq!(account.count(5, "/bodydetails"), 1);
    assert_eq!(steps(&events, "the end of its saved history"), 1);
    assert_eq!(steps(&events, "does not let your account save this tab"), 0);
    // Its history is in the backup, so no design lacks it.
    assert_eq!(summary.linked_documents, None);
    assert!(there(&dir, "Doc 5 - Gear.onshape-bundle"));

    // Once Onshape gives it, the history is completed.
    account.refused_at = None;
    let (summary, _) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.saved), (0, 1));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn refused_parasolid_files_of_other_documents_are_a_note_and_do_not_end_the_asking() {
    let dir = tmp_dir("linked-no-parasolid");
    let uses: Vec<Use> = (10..17).map(|n| (n, "gear", "r")).collect();
    let mut account = Account::new(1, &[(0, &uses)]);
    account.parasolid = true;
    account.no_parasolid = (10..17).collect();
    let (summary, events) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.halted), (0, None));
    assert!(there(&dir, "Doc 0 - Gear.x_t") && there(&dir, "Doc 0 - Box.x_t"));
    for n in 10..17 {
        assert_eq!(account.count(n, "/translations"), 1, "{n}");
        assert!(there(&dir, &format!("Doc {n} - Gear.step")), "{n}");
    }
    assert_eq!(steps(&events, "save the Parasolid file of this tab"), 7);
    assert!(!events
        .iter()
        .any(|event| matches!(event, Event::FailedItem { .. })));

    // The person's own ones are still failures.
    account.no_parasolid.insert(0);
    std::fs::remove_file(dir.join("out/Doc 0 - Gear.x_t")).unwrap();
    let (summary, _) = run(&dir, &mut account, true);
    assert_eq!(summary.failed, 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn refused_configurations_of_other_documents_do_not_end_the_asking() {
    let dir = tmp_dir("linked-no-configurations");
    let uses: Vec<Use> = (10..17).map(|n| (n, "gear", "r")).collect();
    let mut account = Account::new(1, &[(0, &uses)]);
    account.configurations = true;
    account.sizes = (10..17).collect();
    account.only_default = (10..17).collect();
    let (summary, events) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.halted), (0, None));
    // The default one, and then the other one, which is refused.
    for n in 10..17 {
        assert_eq!(account.count(n, "/export/step"), 2, "{n}");
    }
    assert_eq!(steps(&events, "this configuration could not be saved"), 7);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_that_cannot_be_read_is_not_known_and_keeps_what_it_said_before() {
    let dir = tmp_dir("linked-unreadable");
    let list = dir.join("Box.assembly.json");
    let part = json!({"documentId": id(5), "elementId": "gear", "documentMicroversion": "r"});
    let file = json!({"document": {"id": "own"},
        "definition": {"rootAssembly": {"instances": [part]}}});
    let file = file.to_string().into_bytes();
    let history = dir.join("Gear.onshape-bundle");
    let namespace = format!("d{}::vrelease::egear::mtab", id(5));
    let features = json!({"features": [{"featureType": "derived", "featureId": "d",
        "parameters": [{"btType": "BTMParameterDerived-864", "namespace": namespace}]}]});
    let bundle = bundle::zip(&[(
        "partstudios/gear/features.json".to_owned(),
        features.to_string().into_bytes(),
    )]);
    for (path, bytes) in [(&list, &file), (&history, &bundle)] {
        let known = Reader::default();
        let uses = |reader: &Reader| reader.uses(path, "own", "gear");
        assert_eq!(uses(&known), None);
        std::fs::write(path, bytes).unwrap();
        let said = uses(&known);
        assert_eq!(said.as_ref().map(BTreeSet::len), Some(1));

        // Cut short, then something that opens but cannot be read, then away.
        std::fs::write(path, &bytes[..bytes.len() / 2]).unwrap();
        assert_eq!(uses(&known), said);
        assert_eq!(uses(&Reader::default()), None);
        std::fs::remove_file(path).unwrap();
        std::fs::create_dir(path).unwrap();
        assert_eq!(uses(&known), said);
        let unknown = Reader::default();
        assert_eq!(uses(&unknown), None);
        std::fs::remove_dir(path).unwrap();
        assert_eq!(uses(&known), said);

        // It was not taken for one that uses nothing.
        std::fs::write(path, bytes).unwrap();
        assert_eq!(uses(&unknown), said);
    }
    // A history without its feature list does not say what it uses.
    let other = bundle::zip(&[("manifest.json".to_owned(), b"{}".to_vec())]);
    std::fs::write(&history, other).unwrap();
    assert_eq!(Reader::default().uses(&history, "own", "gear"), None);
    // A file without any other document is known to use none.
    std::fs::write(&list, "{}").unwrap();
    let none = Reader::default().uses(&list, "own", "asm");
    assert_eq!(none, Some(BTreeSet::new()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_named_version_with_only_the_shape_of_a_part_does_not_have_its_history() {
    let dir = tmp_dir("linked-version-shape");
    let host = "cad.onshape.com";
    let state_file = dir.join("state.json");
    let step = dir.join("Saved.step");
    std::fs::write(&step, STEP).unwrap();
    let tab = |element: &str, kind: &str| {
        json!({"element": element, "name": element, "kind": kind,
            "file": step, "size": STEP.len()})
    };
    let versions = json!([{
        "host": host, "document": id(5), "document_name": "Doc 5",
        "version": {"id": "v1", "name": "V1", "microversion": "r"},
        "tabs": [tab("gear", "PARTSTUDIO"), tab("asm", "ASSEMBLY")],
    }]);
    std::fs::write(Beside::Versions.path(&state_file), versions.to_string()).unwrap();

    let local = document_info::Local {
        state: &resume::State::default(),
        shapes: &resume::Shapes::default(),
        empties: &resume::Empties::default(),
    };
    let missing = |element: &str| {
        let part = json!({"documentId": id(5), "elementId": element, "documentMicroversion": "r"});
        let file = json!({"document": {"id": "own"},
            "definition": {"rootAssembly": {"instances": [part]}}});
        let source = dir.join("Box.assembly.json");
        std::fs::write(&source, file.to_string()).unwrap();
        let design = Design {
            host: host.into(),
            document: "own".into(),
            element: "box".into(),
            names: ["Doc".into(), "Box".into()],
            source,
            files: Vec::new(),
        };
        let reader = Reader::default();
        let refused = Refused::default();
        let (others, unread) = others(
            &[design],
            &reader,
            &local,
            &dir,
            Some(&state_file),
            &refused,
        );
        assert_eq!(unread, 0);
        count(&others)
    };
    // The assembly is saved whole. Of the Part Studio, only the shape is there.
    assert_eq!(missing("asm"), None);
    assert_eq!(missing("gear"), linked(1, 0, 1));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn two_assemblies_with_the_same_document_save_it_once() {
    let dir = tmp_dir("linked-same");
    let uses: &[Use] = &[(5, "gear", "rev5")];
    let mut account = Account::new(2, &[(0, uses), (1, uses)]);
    let (summary, _) = run(&dir, &mut account, false);
    assert_eq!(summary.linked_documents, linked(2, 1, 0));
    assert_eq!(others_on_page(&dir)[0]["d"].as_array().unwrap().len(), 2);
    let (summary, _) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.linked_documents), (0, None));
    assert_eq!(account.count(5, "/elements"), 1);
    assert_eq!(account.count(5, "/export/step"), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 0 uses 5, 5 uses 6, 6 uses 7, and 7 uses 5 again.
const CIRCLE: &[(usize, &[Use])] = &[
    (0, &[(5, "asm", "r")]),
    (5, &[(6, "asm", "r")]),
    (6, &[(7, "asm", "r")]),
    (7, &[(5, "asm", "r")]),
];

#[test]
fn a_chain_is_followed_and_a_circle_ends() {
    let dir = tmp_dir("linked-circle");
    let mut account = Account::new(1, CIRCLE);
    let (summary, _) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.linked_documents), (0, None));
    for n in 5..8 {
        assert_eq!(account.count(n, "/elements"), 1, "{n}");
        assert!(there(&dir, &format!("Doc {n} - Box.step")), "{n}");
    }

    // A second run asks for nothing about them, and still knows the whole chain.
    let (summary, _) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.saved), (0, 0));
    assert_eq!(summary.linked_documents, None);
    let again = |path: &&String| number(path).is_some_and(|n| (5..8).contains(&n));
    let again: Vec<_> = account.asked.iter().filter(again).collect();
    assert!(again.is_empty(), "{again:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_run_stopped_in_the_middle_goes_on_where_it_was() {
    let dir = tmp_dir("linked-restart");
    let mut account = Account::new(1, CIRCLE);
    account.stop_at = Some(id(6));
    let (summary, _) = run(&dir, &mut account, true);
    assert!(summary.stopped);
    assert!(there(&dir, "Doc 5 - Box.step"));
    assert!(!there(&dir, "Doc 7 - Box.step"));

    account.stop_at = None;
    let (summary, _) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.linked_documents), (0, None));
    assert!(there(&dir, "Doc 7 - Box.step"));
    // The tabs of the first one were listed, and its shape was saved.
    assert_eq!(account.count(5, "/elements"), 0);
    assert_eq!(account.count(5, "/translations"), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn documents_without_access_are_a_note_and_end_nothing() {
    let dir = tmp_dir("linked-no-access");
    let uses: Vec<Use> = (10..17).map(|n| (n, "gear", "r")).collect();
    let mut account = Account::new(3, &[(0, &uses), (1, &[(20, "gear", "r")])]);
    account.refused = (10..17).collect();
    let (summary, events) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.halted), (0, None));
    // All of the person's own tabs, and the document that can be opened.
    assert_eq!(summary.saved, 7);
    assert!(there(&dir, "Doc 20 - Gear.onshape-bundle"));
    assert_eq!(summary.linked_documents, linked(1, 7, 0));
    assert!(!events
        .iter()
        .any(|event| matches!(event, Event::FailedItem { .. })));
    for n in 10..17 {
        let about = account.asked.iter().filter(|path| number(path) == Some(n));
        assert_eq!(about.count(), 1, "{n}");
    }
    let others = others_on_page(&dir);
    assert_eq!(others.len(), 7);
    assert!(others.iter().all(|other| other["a"] == true));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn tabs_that_may_only_be_viewed_are_a_note_and_end_nothing() {
    let dir = tmp_dir("linked-view-only");
    let uses: Vec<Use> = (10..17)
        .map(|n| (n, if n % 2 == 0 { "gear" } else { "asm" }, "r"))
        .collect();
    let mut account = Account::new(2, &[(0, &uses)]);
    account.view_only = (10..17).collect();
    let (summary, events) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.halted), (0, None));
    assert_eq!(summary.saved, 4);
    assert_eq!(summary.linked_documents, linked(1, 7, 0));
    assert!(!events
        .iter()
        .any(|event| matches!(event, Event::FailedItem { .. })));
    assert!(others_on_page(&dir).iter().all(|other| other["a"] == true));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn refused_part_properties_of_other_documents_do_not_end_the_asking() {
    let dir = tmp_dir("linked-no-properties");
    let uses: Vec<Use> = (10..17).map(|n| (n, "gear", "r")).collect();
    let mut account = Account::new(1, &[(0, &uses)]);
    account.properties = true;
    account.no_properties = (10..17).collect();
    let (summary, events) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.halted), (0, None));
    // Seven refusals in a row, and each of them was asked for.
    for n in 10..17 {
        assert_eq!(account.count(n, "/p"), 1, "{n}");
    }
    assert_eq!(steps(&events, "no more are asked for in this run"), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_the_fifth_refusal_that_counts_is_said_to_end_the_asking() {
    // Two refusals for each of the person's own documents: the Part Studio and the assembly.
    for (own, said) in [(2, 0), (3, 1)] {
        let dir = tmp_dir(&format!("linked-fifth-properties-{own}"));
        let mut account = Account::new(own, &[(0, &[(10, "gear", "r"), (11, "gear", "r")])]);
        account.properties = true;
        account.no_properties = (0..12).collect();
        let (summary, events) = run(&dir, &mut account, true);
        assert_eq!((summary.failed, summary.halted), (0, None));
        assert_eq!(steps(&events, "no more are asked for in this run"), said);
        // After four, those of other documents are still asked for. After five, none is.
        for n in [10, 11] {
            assert_eq!(account.count(n, "/p"), 1 - said, "{own} {n}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    // The same for lists of parts. The assembly of the other document is found in a history.
    for (own, said) in [(4, 0), (5, 1)] {
        let dir = tmp_dir(&format!("linked-fifth-list-{own}"));
        let mut account = Account::new(own, &[]);
        let namespace = format!("d{}::vrelease::easm::mtab", id(10));
        account.derived.insert(0, namespace);
        account.no_lists = (0..11).collect();
        let (summary, events) = run(&dir, &mut account, true);
        assert_eq!((summary.failed, summary.halted), (0, None));
        assert!(there(&dir, "Doc 10 - Box.step"));
        assert_eq!(steps(&events, "no more lists of parts are asked for"), said);
        assert_eq!(account.count(10, "/e/asm"), 1 - said, "{own}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn configurations_of_a_tab_that_a_design_uses_are_counted_without_a_request() {
    let dir = tmp_dir("linked-configurations");
    let mut account = Account::new(1, &[(0, &[(5, "gear", "rev5")])]);
    account.sizes = [0, 5].into();
    let (summary, _) = run(&dir, &mut account, false);
    let lacks = summary.configurations.unwrap();
    assert_eq!((lacks.tabs, lacks.in_all, lacks.not_known), (1, 2, 1));
    assert_eq!(summary.linked_documents, linked(1, 1, 0));

    // The history of the other document says it too. The assembly is still not known.
    for again in [false, true] {
        let (summary, events) = run(&dir, &mut account, true);
        assert_eq!((summary.failed, summary.linked_documents), (0, None));
        let lacks = summary.configurations.unwrap();
        assert_eq!((lacks.tabs, lacks.in_all, lacks.not_known), (2, 4, 1));
        assert!(matches!(
            events.last(),
            Some(Event::Finished { configurations: Some(said), .. }) if *said == lacks
        ));
        let html = std::fs::read_to_string(dir.join("out/index.html")).unwrap();
        assert_eq!(
            html.matches("Onshape has 2 configurations of it").count(),
            2
        );
        assert_eq!(account.count(5, "/configuration"), usize::from(!again));
        // Nothing changed, so nothing more is asked for about either.
        assert_eq!(account.count(0, "/configuration"), 0);
        let about = account.asked.iter().filter(|path| number(path) == Some(5));
        assert_eq!(about.count() == 0, again);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_refused_history_after_its_shape_is_still_named() {
    let dir = tmp_dir("linked-no-history");
    let mut account = Account::new(1, &[(0, &[(5, "gear", "rev5")])]);
    account.no_history.insert(5);
    let (summary, events) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.halted), (0, None));
    assert_eq!(summary.saved, 2);
    assert!(there(&dir, "Doc 5 - Gear.step"));
    assert!(!there(&dir, "Doc 5 - Gear.onshape-bundle"));
    // The shape is in the backup and the history is not.
    assert_eq!(summary.linked_documents, linked(1, 0, 1));
    assert_eq!(steps(&events, "does not let your account save this tab"), 1);
    let others = others_on_page(&dir);
    assert_eq!(others.len(), 1);
    assert_eq!(
        (&others[0]["n"], &others[0]["o"], &others[0]["a"]),
        (&json!("Doc 5"), &json!(true), &json!(true))
    );

    // Without the choice, nobody asks again. The history is still missing, and still named.
    let (summary, _) = run(&dir, &mut account, false);
    assert_eq!(summary.linked_documents, linked(1, 0, 1));
    assert_eq!(account.count(5, "/features"), 0);
    assert_eq!(others_on_page(&dir)[0]["n"], "Doc 5");

    // Once Onshape gives it, nothing is missing any more.
    account.no_history.clear();
    let (summary, _) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.linked_documents), (0, None));
    assert!(there(&dir, "Doc 5 - Gear.onshape-bundle"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_deleted_state_does_not_cost_the_other_states_of_a_document() {
    let dir = tmp_dir("linked-deleted-state");
    let uses: &[Use] = &[(5, "gear", "bad"), (5, "gear", "good")];
    let mut account = Account::new(1, &[(0, uses)]);
    account.refused_at = Some("/m/bad/".into());
    let (summary, _) = run(&dir, &mut account, true);
    assert_eq!((summary.failed, summary.halted), (0, None));
    assert_eq!(summary.saved, 3);
    assert!(there(&dir, "Doc 5 - Gear.onshape-bundle"));
    assert_eq!(account.count(5, &format!("/documents/{}", id(5))), 1);
    assert_eq!(summary.linked_documents, linked(1, 0, 1));
    let address = format!("https://cad.onshape.com/documents/{}/v/vbad/e/gear", id(5));
    assert_eq!(others_on_page(&dir)[0]["u"], json!([address]));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_a_tab_that_a_design_uses_is_held_also_after_giving_up() {
    let link = |kind: &str| Link {
        host: "cad.onshape.com".into(),
        document_id: id(5),
        kind: kind.into(),
        workspace_or_version_id: "r".into(),
        element_id: None,
        version: None,
    };
    let mut follow = Follow {
        on: true,
        ..Follow::default()
    };
    let key = [
        "cad.onshape.com".to_owned(),
        id(5),
        "r".into(),
        "gear".into(),
    ];
    follow.depths.insert(key, 1);
    follow.give_up();
    // What is still queued stays a note when it is refused.
    assert!(follow.holds(&link("m"), "gear"));
    // Another tab of the same state, or a workspace, is the person's own.
    assert!(!follow.holds(&link("m"), "asm"));
    assert!(!follow.holds(&link("w"), "gear"));
}

#[test]
fn a_long_chain_ends_at_the_limit_and_says_so_once() {
    let dir = tmp_dir("linked-depth");
    let chain: Vec<(usize, Vec<Use>)> = (0..9)
        .map(|n| (if n == 0 { 0 } else { 9 + n }, vec![(10 + n, "asm", "r")]))
        .collect();
    let mut account = Account::new(1, &[]);
    account.uses = chain.into_iter().collect();
    let (summary, events) = run(&dir, &mut account, true);
    assert_eq!(summary.failed, 0);
    assert!(there(&dir, &format!("Doc {} - Box.step", 9 + MAX_DEPTH)));
    assert!(!there(&dir, &format!("Doc {} - Box.step", 10 + MAX_DEPTH)));
    assert_eq!(steps(&events, "further away are not saved"), 1);
    assert_eq!(summary.linked_documents, linked(1, 1, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_number_of_documents_has_a_limit_that_is_said_once() {
    let dir = tmp_dir("linked-number");
    let instances: Vec<Value> = (0..MAX_DOCUMENTS + 3)
        .map(|n| json!({"documentId": id(n), "elementId": "gear", "documentMicroversion": "r"}))
        .collect();
    let list = dir.join("Box.assembly.json");
    let file = json!({"document": {"id": "own"}, "definition": {"rootAssembly": {"instances": instances}}});
    std::fs::write(&list, file.to_string()).unwrap();
    let mut opts = Options::new(dir.join("profile"), dir.clone());
    opts.linked_documents = true;
    let mut follow = Follow::new(&opts);
    let link = parse_link(&format!(
        "https://cad.onshape.com/documents/{0}/w/{0}",
        id(900)
    ))
    .unwrap();
    follow.source(&link, "asm", Some(list));
    let page = RefCell::new(summary_page::Summaries::default());
    let events = RefCell::new(Vec::new());
    let mut documents = 0;
    while follow
        .next(&Found::default(), &page, &|event| {
            events.borrow_mut().push(event)
        })
        .is_some()
    {
        documents += 1;
    }
    assert_eq!(documents, MAX_DOCUMENTS);
    assert_eq!(steps(&events.borrow(), "more than 200 other documents"), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn names_with_html_stay_inside_the_data_of_the_page() {
    let dir = tmp_dir("linked-html");
    let mut account = Account::new(2, MIXED);
    let hostile = "</script><img src=x onerror=alert(1)>";
    for n in 0..2 {
        account.names.insert(n, format!("{hostile} {n}"));
    }
    run(&dir, &mut account, false);
    let html = std::fs::read_to_string(dir.join("out/index.html")).unwrap();
    // The two script elements of the page itself, and nothing from a name.
    assert_eq!(html.matches("</script>").count(), 2);
    assert!(!html.contains("<img"));
    let others = others_on_page(&dir);
    assert_eq!(others[0]["n"], format!("{hostile} 1"));
    assert_eq!(others[0]["d"][0]["d"], format!("{hostile} 0"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_ids_and_other_documents_are_taken_from_saved_files() {
    let part = |document: &str, element: &str, at: Value| json!({"documentId": document, "elementId": element, "documentMicroversion": at});
    let mut versioned = part("d4", "c", json!("r"));
    versioned["documentVersion"] = json!("v4");
    let mut odd = part("d5", "c", json!("r"));
    odd["documentVersion"] = json!("../x");
    let file = json!({"document": {"id": "own"}, "definition": {
        "rootAssembly": {"instances": [part("own", "a", json!("r")), part("d1", "a", json!("r"))]},
        "subAssemblies": [{"instances": [
            part("d1", "a", json!("r")),
            part("d2", "b", Value::Null),
            part("../x", "b", json!("r")),
            part("d3", "\"><b>", json!("r")),
            versioned,
            odd,
        ]}],
    }});
    let reference = |document: &str, element: &str, at: At| Reference {
        document: document.into(),
        element: element.into(),
        at,
        version: None,
    };
    let set = |all: Vec<Reference>| all.into_iter().collect::<BTreeSet<Reference>>();
    let expected = set(vec![
        reference("d1", "a", At::Revision("r".into())),
        reference("d2", "b", At::Unknown),
        Reference {
            version: Some("v4".into()),
            ..reference("d4", "c", At::Revision("r".into()))
        },
        reference("d5", "c", At::Revision("r".into())),
    ]);
    assert_eq!(of_assembly(&file), expected);

    let (document, version, element) = (id(1), id(2), id(3));
    let history = |namespace: &str, path: String| {
        json!({
            "imports": [{"path": "onshape/std/geometry.fs"}, {"path": path}],
            "features": [{"featureType": "derived", "parameters": [{"namespace": namespace}]}],
        })
    };
    let path = format!("{document}/{version}/{element}");
    let code = reference(&document, &element, At::Version(version));
    // A tab of the same document names no document.
    let found = of_history(&history("e123::m456", path.clone()), "own");
    assert_eq!(found, set(vec![code.clone()]));
    let found = of_history(&history("dd9::vv8::ee7::mm6", path), "own");
    let derived = reference("d9", "e7", At::Version("v8".into()));
    assert_eq!(found, set(vec![code, derived]));
    assert!(of_history(&history("down::ee7", String::new()), "own").is_empty());
}

#[test]
fn files_and_variables_of_a_used_document_are_asked_for_by_its_version() {
    let dir = tmp_dir("linked-by-version");
    // Two parts of one document: a Part Studio and an assembly. The Part Studio of document 6 is
    // used by a feature, which names a version only.
    let uses: &[(usize, &[Use])] = &[(0, &[(5, "gear", "rev5"), (5, "asm", "rev5")])];
    let mut account = Account::new(1, uses);
    account.parasolid = true;
    account.configurations = true;
    account.sizes.insert(5);
    account
        .derived
        .insert(0, format!("d{}::vver6::egear::mx", id(6)));
    let (summary, _) = run(&dir, &mut account, true);
    assert_eq!(summary.failed, 0);
    assert_eq!(summary.linked_documents, None);
    for (document, at) in [(5, "/v/vrev5/"), (6, "/v/ver6/")] {
        for end in ["/export/step", "/variables", "/translations"] {
            let mut asked = (account.asked.iter())
                .filter(|path| number(path) == Some(document) && path.ends_with(end))
                .peekable();
            assert!(asked.peek().is_some(), "{document} {end}");
            assert!(asked.all(|path| path.contains(at)), "{document} {end}");
        }
    }
    // What never changes is still read at the revision itself.
    assert_eq!(account.count(5, "/m/rev5/e/gear/features"), 1);
    // The history has the variables, and says where they and the shape came from.
    let bundle = dir.join("out/Doc 5 - Gear.onshape-bundle");
    let member = |name: &str| bundle::read_member_checked(&bundle, name).unwrap();
    assert!(member("partstudios/gear/variables.json").is_some());
    let manifest: Value = serde_json::from_slice(&member("manifest.json").unwrap()).unwrap();
    assert_eq!(manifest["omitted"], json!([]));
    let sources = &manifest["file_sources"];
    for (name, end) in [
        ("variables.json", "variables"),
        ("export.step", "export/step"),
    ] {
        assert_eq!(
            sources[format!("partstudios/gear/{name}")]["source"]
                .as_str()
                .unwrap()
                .split_once("/v/")
                .unwrap()
                .1,
            format!("vrev5/e/gear/{end}")
        );
    }
    // Nothing is asked for again: the files are known by the revision.
    let (again, _) = run(&dir, &mut account, true);
    assert_eq!((again.saved, again.failed), (0, 0));
    assert_eq!(
        account.count(5, "/export/step") + account.count(6, "/export/step"),
        0
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_sentence_fits_every_count() {
    let text = |designs, documents, other_revision| {
        linked_documents_text(&LinkedDocuments {
            designs,
            documents,
            other_revision,
        })
    };
    assert_eq!(
        text(3, 2, 0),
        "3 designs use parts from 2 documents that aren't in this backup"
    );
    assert_eq!(
        text(1, 1, 0),
        "1 design uses parts from 1 document that isn't in this backup"
    );
    assert_eq!(
        text(2, 0, 1),
        "2 designs use parts from 1 document that this backup has only in part or at another revision"
    );
    assert_eq!(
        text(4, 1, 2),
        "4 designs use parts from 1 document that isn't in this backup, and from 2 that it has only in part or at another revision"
    );
}
