//! The check for maintainers, on made-up accounts whose names and ids are easy to recognize.
use super::account_check::names;
use super::combined_tests::everything;
use super::waiting_tests::{write_download, TestClock};
use super::*;
use crate::test_support::tmp_dir;
use std::cell::RefCell;
use std::collections::BTreeSet;

/// In every name and text of the account.
const NAME: &str = "Zebra";
/// The start of every id of the account.
const ID: &str = "5ec4e7";
const DAY_LIMIT: u64 = 7200;

fn id(n: usize) -> String {
    format!("{ID}{n:018x}")
}
const FOLDER: usize = 1;
/// In the folder, with a drawing.
const INSIDE: usize = 2;
/// With all other tabs, and a named version.
const DOCUMENT: usize = 3;
const COMPANY: usize = 4;
const VERSION: usize = 0x30;
/// Added to the number of a document: its workspace, its revision, and that of its version.
const WORKSPACE: usize = 0x100;
const REVISION: usize = 0x200;
const VERSION_REVISION: usize = 0x300;
const EMPTY: usize = 0x11;
const STUDIO: usize = 0x12;
const ASSEMBLY: usize = 0x13;
const DRAWING: usize = 0x14;
const FILE: usize = 0x15;
const CODE: usize = 0x16;
const VARIABLES: usize = 0x17;

/// What Onshape does with one kind of request.
#[derive(Clone, Copy)]
enum Does {
    Refuse(u16, Option<u64>),
    /// Takes something away from the answer, or changes its type.
    Change(fn(&mut Value)),
    /// Hands out something else as the file.
    File(&'static str),
    /// The translation ends with this state and reason.
    Fail(&'static str),
}

#[derive(Default)]
struct Account {
    empty: bool,
    /// The list and the versions leave out what an export can also ask for by itself.
    brief: bool,
    does: Option<(&'static str, Does)>,
    /// Each request: its kind, and what it asks for.
    asked: Vec<(&'static str, String)>,
    /// The kind of the translation that is on the way, and its format.
    making: (&'static str, String),
    polled: bool,
    remaining: Option<u64>,
    stop_at: Option<(&'static str, Arc<AtomicBool>)>,
    sites: BTreeSet<String>,
}
impl Account {
    fn does(kind: &'static str, does: Does) -> Self {
        Self {
            does: Some((kind, does)),
            ..Self::default()
        }
    }
    fn count(&self, kind: &str) -> usize {
        self.asked
            .iter()
            .filter(|(asked, _)| *asked == kind)
            .count()
    }

    fn kind(path: &str, query: &str, body: &Value) -> &'static str {
        let version = path.contains("/v/") || path.contains(&id(VERSION_REVISION + DOCUMENT));
        let format = body["formatName"].as_str().unwrap_or("");
        let last = path.rsplit('/').next().unwrap();
        let first = path.split('/').nth(1).unwrap();
        let assembly = first == "assemblies";
        match (first, last) {
            ("users", _) => "sign-in",
            ("documents", "documents") if query.contains("parentId=") => "documents in a folder",
            ("documents", "documents") => "document list",
            ("documents", "currentmicroversion") if version => "revision of a named version",
            ("documents", "currentmicroversion") => "revision of a document",
            ("documents", "elements") if version => "tabs of a named version",
            ("documents", "elements") => "tabs",
            ("documents", "versions") => "named versions",
            ("documents", "workspaces") => "workspaces",
            ("documents", _) if path.contains("/externaldata/") => "download",
            ("documents", _) => "document details",
            ("translations", _) => "poll",
            ("parts", _) => "parts of a Part Studio",
            ("metadata", _) => "part properties",
            ("elements", _) => "configuration choices",
            ("variables", _) if path.contains(&id(VARIABLES)) => "Variable Studio",
            ("variables", _) => "variables of a Part Studio",
            ("featurestudios", _) => "Feature Studio",
            ("blobelements", _) if version => "uploaded file of a named version",
            ("blobelements", _) => "uploaded file",
            (_, "bom") => "parts list of an assembly",
            (_, "features") => "feature list",
            (_, "featurescript") => "faces and edges",
            (_, "bodydetails") => "body details",
            (_, "sketches") => "sketches",
            (_, "step") if version => "STEP of a Part Studio of a named version",
            (_, "step") if body["configuration"].is_string() => "STEP of a configuration",
            (_, "step") => "STEP of a Part Studio",
            (_, "translations") if version && assembly => "STEP of an assembly of a named version",
            (_, "translations") if version => "PDF of a drawing of a named version",
            (_, "translations") => match (format, assembly) {
                ("PARASOLID", true) => "Parasolid of an assembly",
                ("PARASOLID", false) => "Parasolid of a Part Studio",
                ("PDF", _) => "PDF of a drawing",
                ("DWG", _) => "DWG of a drawing",
                ("DXF", _) => "DXF of a drawing",
                _ => "STEP of an assembly",
            },
            ("assemblies", _) => "list of parts and mates of an assembly",
            _ => panic!("{path}"),
        }
    }

    fn entry(&self, n: usize) -> Value {
        let mut entry = json!({"id": id(n), "name": format!("{NAME} {n}"), "trash": false,
            "owner": {"id": id(0x99), "type": 0, "name": NAME},
            "defaultWorkspace": {"id": id(WORKSPACE + n), "name": NAME},
            "createdAt": "2026-01-01", "modifiedAt": "2026-01-02"});
        if n == COMPANY {
            entry["owner"] = json!({"id": id(0x98), "type": 1, "name": NAME});
        }
        if self.brief {
            entry.as_object_mut().unwrap().remove("createdAt");
        }
        entry
    }

    fn tabs(&self, document: usize, version: bool) -> Value {
        let tab = |n: usize, kind: &str| {
            json!({"id": id(n), "name": format!("{NAME} {n}"), "elementType": kind,
                "microversionId": id(REVISION + n)})
        };
        let mut drawing = tab(DRAWING, "APPLICATION");
        drawing["dataType"] = "onshape-app/drawing".into();
        let mut tabs = vec![
            tab(EMPTY, "PARTSTUDIO"),
            tab(STUDIO, "PARTSTUDIO"),
            tab(ASSEMBLY, "ASSEMBLY"),
            tab(FILE, "BLOB"),
        ];
        if document == INSIDE {
            return json!([drawing]);
        } else if version {
            tabs.push(drawing);
        } else {
            tabs.extend([tab(CODE, "FEATURESTUDIO"), tab(VARIABLES, "VARIABLESTUDIO")]);
        }
        Value::Array(tabs)
    }

    fn answer(&self, kind: &str, path: &str) -> Value {
        let inside = path.contains(&id(INSIDE));
        let document = if inside { INSIDE } else { DOCUMENT };
        match kind {
            "sign-in" => json!({"id": id(0x99), "name": NAME}),
            "document list" if self.empty => json!({"items": [], "next": null}),
            "document list" => json!({"next": null, "items": [
                {"id": id(FOLDER), "name": NAME, "isContainer": true},
                self.entry(DOCUMENT), self.entry(COMPANY),
                {"id": id(5), "name": NAME, "trash": true},
            ]}),
            "documents in a folder" => json!({"items": [self.entry(INSIDE)], "next": null}),
            "revision of a document" => json!({"microversion": id(REVISION + document)}),
            "revision of a named version" => {
                json!({"microversion": id(VERSION_REVISION + document)})
            }
            "tabs" => self.tabs(document, false),
            "tabs of a named version" => self.tabs(document, true),
            "named versions" => {
                let mut rows = vec![json!({"id": id(VERSION - 1), "name": "Start",
                    "createdAt": "2026-01-01", "microversion": id(REVISION)})];
                if !inside {
                    rows.push(
                        json!({"id": id(VERSION), "name": NAME, "createdAt": "2026-01-02",
                        "microversion": id(VERSION_REVISION + document),
                        "creator": {"name": NAME}, "parent": id(VERSION - 1)}),
                    );
                }
                if self.brief {
                    for row in &mut rows {
                        row.as_object_mut().unwrap().remove("microversion");
                    }
                }
                Value::Array(rows)
            }
            "document details" => self.entry(document),
            "workspaces" => json!([{"id": id(WORKSPACE + document), "name": NAME}]),
            "parts of a Part Studio" if path.contains(&id(EMPTY)) => json!([]),
            "parts of a Part Studio" => {
                json!([{"partId": id(0x40), "name": NAME, "partNumber": NAME,
                    "customProperties": {"a": NAME}}])
            }
            "part properties" => json!({"items": [{"partId": id(0x40),
                "properties": [{"name": NAME, "value": NAME}]}]}),
            "configuration choices" => json!({"configurationParameters": [{
                "btType": "BTMConfigurationParameterEnum-105", "message": {
                    "parameterId": format!("{NAME}size"), "defaultValue": "small",
                    "options": [{"option": "small"}, {"option": format!("{NAME}large")}]}}]}),
            "variables of a Part Studio" | "Variable Studio" | "sketches" => json!([{"a": NAME}]),
            "Feature Studio" => json!({ "contents": NAME }),
            "parts list of an assembly" => json!({
                "headers": [{"id": id(0x41), "name": NAME, "propertyName": NAME}],
                "rows": [{"headerIdToValue": {(id(0x41)): NAME}}]}),
            "list of parts and mates of an assembly" => json!({
                "rootAssembly": {"instances": [{"documentId": id(DOCUMENT),
                    "elementId": id(STUDIO), "documentMicroversion": id(REVISION + DOCUMENT)}]},
                "subAssemblies": [{"instances": []}]}),
            "feature list" => json!({"serializationVersion": "1.2.3", "features": [
                {"featureType": "extrude", "featureId": format!("{NAME}1"), "parameters": [
                    {"parameterId": "operationType", "value": "NEW"}]}]}),
            "faces and edges" => json!({"result": {"value": NAME}}),
            "body details" => json!({"bodies": [{"id": NAME}]}),
            _ => panic!("{kind}: {path}"),
        }
    }

    /// The file of the translation that is on the way.
    fn file(&self) -> String {
        let step = |size: u8| {
            format!("ISO-10303-21;\nDATA;\n#1=CARTESIAN_POINT('{NAME}',({size}.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n")
        };
        match self.making.1.as_str() {
            "PDF" => format!("%PDF-1.7\n{NAME}\n%%EOF\n"),
            "DWG" => format!("AC1032 {NAME}"),
            "DXF" => format!("0\nSECTION\n{NAME}\n"),
            "PARASOLID" => format!("**ABCDEFGHIJKLMN {NAME}"),
            _ if self.making.0 == "STEP of a configuration" => step(2),
            _ => step(1),
        }
    }
}
impl Transport for Account {
    fn navigate(&mut self, origin: &str) -> Result<(), String> {
        self.sites.insert(origin.trim_end_matches('/').to_owned());
        Ok(())
    }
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
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let body = body.unwrap_or_default();
        let kind = Self::kind(path, query, &body);
        let place = fetch::endpoint_group(path);
        self.asked
            .push((kind, format!("{method} {place}?{query} {body}")));
        if let Some((at, cancel)) = &self.stop_at {
            if *at == kind {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        let made = path.ends_with("/translations") || path.ends_with("/export/step");
        if made {
            let format = body["formatName"].as_str().unwrap_or("STEP");
            self.making = (kind, format.to_owned());
            self.polled = false;
        }
        // What is done with a kind of file is done with all requests for it.
        let of = match kind {
            "poll" | "download" => self.making.0,
            kind => kind,
        };
        let does = match self.does {
            Some((kind, does)) if kind == of => Some(does),
            // Its fields are in the document list.
            Some(("documents of a company or school", does)) if of == "document list" => Some(does),
            _ => None,
        };
        let respond = |status, text: String, retry_after: Option<u64>| {
            Ok(Response {
                status,
                text,
                retry_after: retry_after.map(|seconds| seconds.to_string()),
                remaining: self.remaining,
            })
        };
        if let Some(Does::Refuse(status, wait)) = does {
            return respond(status, format!("{NAME} {}", id(0x77)), wait);
        }
        if kind == "download" || path.starts_with("/blobelements/") {
            let text = match does {
                Some(Does::File(text)) => text.to_owned(),
                _ if kind == "download" => self.file(),
                _ => NAME.to_owned(),
            };
            return respond(200, text, None);
        }
        let mut answer = if made || (kind == "poll" && !self.polled) {
            self.polled = kind == "poll";
            json!({"id": id(0x50), "requestState": "ACTIVE", "name": NAME})
        } else if kind == "poll" {
            match does {
                Some(Does::Fail(reason)) => {
                    json!({"requestState": "FAILED", "failureReason": format!("{NAME} {reason}")})
                }
                _ => json!({"requestState": "DONE", "resultExternalDataIds": [id(0x51)]}),
            }
        } else {
            self.answer(kind, path)
        };
        if let Some(Does::Change(change)) = does {
            change(&mut answer);
        }
        respond(200, answer.to_string(), None)
    }
}

fn options(dir: &Path) -> Options {
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts
}

/// Runs the check. Whatever happens, it must say nothing from the account and leave no file.
fn check_with(
    opts: &Options,
    account: &mut Account,
    with_history: bool,
    clock: &TestClock,
    cancel: Arc<AtomicBool>,
) -> (Result<bool, String>, Vec<String>) {
    let before = files(&opts.out_dir);
    let said = RefCell::new(Vec::new());
    let say = |line: &str| said.borrow_mut().push(line.to_owned());
    let result = check_account_with_transport(opts, with_history, &say, cancel, account, clock);
    let mut said = said.into_inner();
    said.extend(result.as_ref().err().cloned());
    for line in &said {
        let line = line.to_lowercase();
        for private in [NAME, ID, "acme", "https:", "/documents"] {
            assert!(!line.contains(&private.to_lowercase()), "{line}");
        }
    }
    said.truncate(said.len() - usize::from(result.is_err()));
    assert_eq!(files(&opts.out_dir), before);
    (result, said)
}
fn files(dir: &Path) -> BTreeSet<PathBuf> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.map(|entry| entry.path()).collect()
}
fn check(account: &mut Account) -> (bool, Vec<String>) {
    let dir = tmp_dir("account-check");
    let clock = TestClock::new();
    let (result, said) = check_with(&options(&dir), account, true, &clock, Arc::default());
    // A few minutes at most, also after a refusal.
    assert!(clock.monotonic() < Duration::from_secs(300), "{said:?}");
    std::fs::remove_dir_all(dir).unwrap();
    (result.unwrap(), said)
}
fn line<'a>(said: &'a [String], kind: &str) -> &'a str {
    let start = format!("{kind}: ");
    let mut lines = said.iter().filter(|line| line.starts_with(&start));
    let line = lines.next().unwrap_or_else(|| panic!("{kind}: {said:#?}"));
    assert!(lines.next().is_none(), "{said:#?}");
    line
}

#[test]
fn an_account_with_everything_is_asked_once_for_each_kind() {
    let mut account = Account::default();
    let (right, said) = check(&mut account);
    assert!(right, "{said:#?}");
    for kind in names() {
        assert!(line(&said, kind).starts_with(&format!("{kind}: OK, HTTP 200")));
        let wanted = match kind {
            // Read from the list.
            "documents of a company or school" => 0,
            // Two documents were needed for all types of tabs.
            "revision of a document" | "tabs" | "named versions" => 2,
            // An empty Part Studio comes first, in the current state and in the version.
            "parts of a Part Studio" => 4,
            _ => 1,
        };
        assert_eq!(account.count(kind), wanted, "{kind}");
    }
    assert_eq!(
        said.last().unwrap(),
        "Everything that is there is as expected."
    );
}

#[test]
fn an_account_with_nothing_is_as_expected() {
    let mut account = Account {
        empty: true,
        ..Account::default()
    };
    let (right, said) = check(&mut account);
    assert!(right, "{said:#?}");
    for kind in names() {
        let there = ["sign-in", "document list"].contains(&kind);
        assert_eq!(line(&said, kind).ends_with(": not there"), !there, "{kind}");
    }
    assert_eq!(account.asked.len(), 2);
}

#[test]
fn histories_are_only_asked_for_with_the_option() {
    let dir = tmp_dir("account-check-fast");
    let mut account = Account::default();
    let (result, said) = check_with(
        &options(&dir),
        &mut account,
        false,
        &TestClock::new(),
        Arc::default(),
    );
    assert_eq!(result, Ok(true));
    for kind in [
        "feature list",
        "faces and edges",
        "body details",
        "sketches",
    ] {
        assert_eq!(account.count(kind), 0, "{kind}");
        assert!(!said.iter().any(|line| line.starts_with(kind)), "{kind}");
    }
    assert!(said.iter().any(|line| line.contains("--with-history")));
    std::fs::remove_dir_all(dir).unwrap();
}

/// A change to the answer of each kind, and how its line names it.
fn changes() -> Vec<(&'static str, Does, &'static str)> {
    fn without(value: &mut Value, key: &str) {
        value.as_object_mut().unwrap().remove(key);
    }
    let job = Does::Change(|v| without(v, "requestState"));
    let mut all: Vec<(&'static str, Does, &'static str)> = vec![
        ("sign-in", Does::Change(|v| without(v, "id")), "missing: id"),
        (
            "document list",
            Does::Change(|v| without(&mut v["items"][1], "defaultWorkspace")),
            // The document of the company still has one.
            "",
        ),
        (
            "documents of a company or school",
            Does::Change(|v| v["items"][2]["owner"]["id"] = json!(7)),
            "of another type: items[].owner.id",
        ),
        (
            "documents in a folder",
            Does::Change(|v| v["items"][0]["defaultWorkspace"]["id"] = Value::Null),
            "missing: items[].defaultWorkspace.id",
        ),
        (
            "revision of a document",
            Does::Change(|v| without(v, "microversion")),
            "missing: microversion",
        ),
        (
            "tabs",
            Does::Change(|v| without(&mut v[0], "elementType")),
            "missing: [].elementType",
        ),
        (
            "named versions",
            Does::Change(|v| v[0]["name"] = json!(3)),
            "of another type: [].name",
        ),
        (
            "revision of a named version",
            Does::Change(|v| v["microversion"] = json!(["a"])),
            "of another type: microversion",
        ),
        (
            "tabs of a named version",
            Does::Change(|v| *v = json!({"items": v.take()})),
            "of another type: the whole answer",
        ),
        (
            "parts of a Part Studio",
            Does::Change(|v| {
                if v[0].is_object() {
                    without(&mut v[0], "partId");
                }
            }),
            "missing: [].partId",
        ),
        (
            "document details",
            Does::Change(|v| without(v, "createdAt")),
            "missing: createdAt",
        ),
        (
            "workspaces",
            Does::Change(|v| without(&mut v[0], "name")),
            "missing: [].name",
        ),
        (
            "list of parts and mates of an assembly",
            Does::Change(|v| without(&mut v["rootAssembly"]["instances"][0], "elementId")),
            "missing: rootAssembly.instances[].elementId",
        ),
        (
            "parts list of an assembly",
            Does::Change(|v| without(v, "rows")),
            "missing: bomTable.rows or items",
        ),
        (
            "part properties",
            Does::Change(|v| without(&mut v["items"][0], "properties")),
            "missing: items[].properties",
        ),
        (
            "configuration choices",
            Does::Change(|v| {
                let options = &mut v["configurationParameters"][0]["message"]["options"];
                for option in options.as_array_mut().unwrap() {
                    without(option, "option");
                }
            }),
            "missing: configurationParameters[].message.options[].message.option",
        ),
        (
            "Feature Studio",
            Does::Change(|v| without(v, "contents")),
            "missing: contents",
        ),
        (
            "feature list",
            Does::Change(|v| without(&mut v["features"][0], "featureType")),
            "missing: features[].featureType",
        ),
        (
            "faces and edges",
            Does::Change(|v| v["result"] = Value::Null),
            "missing: result",
        ),
    ];
    for kind in [
        "variables of a Part Studio",
        "Variable Studio",
        "body details",
        "sketches",
    ] {
        let nothing = Does::Change(|v| *v = Value::Null);
        all.push((kind, nothing, "missing: the whole answer"));
    }
    for kind in names() {
        if made(kind) {
            all.push((kind, job, "missing: requestState"));
        } else if kind.starts_with("uploaded file") {
            // It has no fields.
            all.push((kind, Does::Refuse(404, None), "HTTP 404"));
        }
    }
    all
}
fn made(kind: &str) -> bool {
    ["STEP", "Parasolid", "PDF", "DWG", "DXF"]
        .iter()
        .any(|format| kind.starts_with(format))
}

#[test]
fn a_changed_field_is_named_in_each_kind() {
    let changes = changes();
    let covered: BTreeSet<&str> = changes.iter().map(|(kind, ..)| *kind).collect();
    assert_eq!(covered, names().into_iter().collect(), "add the new kind");
    for (kind, does, names) in changes {
        let (right, said) = check(&mut Account::does(kind, does));
        let line = line(&said, kind);
        if names.is_empty() {
            // One entry without a workspace is not another form of the list.
            assert!(right, "{line}");
            continue;
        }
        assert!(!right, "{line}");
        assert!(line.contains(": different than expected"), "{line}");
        assert!(line.contains(names), "{line}");
        assert!(said.last().unwrap().contains("not as expected"));
    }
}

#[test]
fn the_list_and_the_job_can_change_in_other_ways() {
    let no_list = Does::Change(|v| *v = json!({"entries": v["items"].take()}));
    let (right, said) = check(&mut Account::does("document list", no_list));
    assert!(!right);
    assert!(line(&said, "document list").contains("missing: items"));
    // The rest may well be there.
    let rest = line(&said, "PDF of a drawing");
    assert!(rest.contains("not asked, because no example was found"));

    let two = Does::Change(|v| {
        if v["requestState"] == "DONE" {
            v["resultExternalDataIds"] = json!([id(0x51), id(0x52)]);
        }
    });
    let (right, said) = check(&mut Account::does("PDF of a drawing", two));
    assert!(!right && line(&said, "PDF of a drawing").contains("more than one file came"));
    // A drawing can have more than one sheet, and each its own file.
    assert!(check(&mut Account::does("DWG of a drawing", two)).0);
}

#[test]
fn a_refusal_ends_its_kind_and_is_not_asked_again() {
    for kind in names() {
        if kind == "documents of a company or school" {
            continue;
        }
        for (status, wait) in [
            (429, Some(DAY_LIMIT)),
            (429, Some(5)),
            (429, None),
            (503, Some(DAY_LIMIT)),
            (403, None),
        ] {
            if kind == "sign-in" && status == 403 {
                // It means that nobody is signed in yet, so the check waits for the person.
                continue;
            }
            let mut account = Account::does(kind, Does::Refuse(status, wait));
            let (right, said) = check(&mut account);
            assert!(!right, "{kind} {status}");
            let line = line(&said, kind);
            assert!(
                line.starts_with(&format!("{kind}: refused, HTTP {status}")),
                "{line}"
            );
            let stated = wait.map(|wait| format!("Onshape's limit: wait {wait} s"));
            assert_eq!(line.contains("Onshape's limit"), stated.is_some(), "{line}");
            assert!(stated.is_none_or(|stated| line.contains(&stated)), "{line}");
            assert_eq!(account.count(kind), 1, "{kind} {status}");
        }
    }
}

#[test]
fn a_limit_also_holds_for_the_same_request_with_another_format_or_a_version() {
    let refuse = Does::Refuse(429, Some(DAY_LIMIT));
    let mut account = Account::does("PDF of a drawing", refuse);
    let (_, said) = check(&mut account);
    for kind in [
        "DWG of a drawing",
        "DXF of a drawing",
        "PDF of a drawing of a named version",
    ] {
        assert_eq!(account.count(kind), 0, "{kind}");
        let line = line(&said, kind);
        assert!(line.contains(": refused, Onshape's limit: wait "), "{line}");
        assert!(line.contains("not sent"), "{line}");
    }
    assert!(line(&said, "STEP of an assembly").contains(": OK"));
}

#[test]
fn a_translation_that_fails_never_shows_its_reason() {
    let fail = |reason| {
        let mut account = Account::does("PDF of a drawing", Does::Fail(reason));
        let (right, said) = check(&mut account);
        assert!(!right);
        (line(&said, "PDF of a drawing").to_owned(), account)
    };
    let (line, account) = fail("has an error");
    assert!(line.contains("different than expected, HTTP 200; Onshape could not make the file"));
    assert_eq!(account.count("DWG of a drawing"), 1);
    let (line, account) = fail("Daily limit reached");
    assert!(line.contains(": refused"), "{line}");
    assert_eq!(account.count("DWG of a drawing"), 0);
}

#[test]
fn files_are_checked_as_an_export_checks_them() {
    for kind in names().into_iter().filter(|kind| made(kind)) {
        for (file, what) in [("", "is empty"), ("<html>", "is not")] {
            let (right, said) = check(&mut Account::does(kind, Does::File(file)));
            let line = line(&said, kind);
            assert!(!right && line.contains(what), "{line}");
        }
    }
    // The answer to a choice that Onshape did not take.
    let same =
        "ISO-10303-21;\nDATA;\n#1=CARTESIAN_POINT('',(1.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n";
    let kind = "STEP of a configuration";
    let (right, said) = check(&mut Account::does(kind, Does::File(same)));
    assert!(!right && line(&said, kind).contains("the shape is the same"));
    // An uploaded file can be empty.
    assert!(check(&mut Account::does("uploaded file", Does::File(""))).0);
}

#[test]
fn it_asks_as_an_export_does() {
    let requests = |account: &Account| -> BTreeSet<String> {
        account.asked.iter().map(|(_, what)| what.clone()).collect()
    };
    let dir = tmp_dir("account-check-same");
    let brief = || Account {
        brief: true,
        ..Account::default()
    };
    let mut opts = everything(&dir);
    opts.drawing_formats = DrawingFormats::parse("pdf,dwg,dxf").unwrap();
    let mut exported = brief();
    export_all_with_transport(
        &opts,
        &|_| {},
        Arc::default(),
        &mut exported,
        &TestClock::new(),
        &|_| true,
    )
    .unwrap();
    let mut checked = brief();
    check(&mut checked);
    let (exported, checked) = (requests(&exported), requests(&checked));
    let other: Vec<_> = checked.difference(&exported).collect();
    assert!(other.is_empty(), "{other:#?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn it_does_not_start_while_an_export_uses_the_folder() {
    let dir = tmp_dir("account-check-lock");
    let opts = options(&dir);
    std::fs::create_dir_all(&opts.out_dir).unwrap();
    let export = resume::lock(opts.state_file.as_deref()).unwrap();
    let mut account = Account::default();
    let clock = TestClock::new();
    let (result, said) = check_with(&opts, &mut account, false, &clock, Arc::default());
    assert!(result
        .unwrap_err()
        .starts_with("An export is using this folder."));
    assert!(said.is_empty() && account.asked.is_empty());
    drop(export);
    let (result, _) = check_with(&opts, &mut account, false, &clock, Arc::default());
    assert_eq!(result, Ok(true));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn it_does_not_start_while_an_export_uses_the_sign_in() {
    let dir = tmp_dir("account-check-profile");
    let opts = options(&dir);
    let export = claim_profile(&opts).unwrap();
    let error = check_account(&opts, false, &|line| panic!("{line}"), Arc::default());
    assert!(error.unwrap_err().contains("using this sign-in folder"));
    drop(export);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_wait_that_an_export_planned_is_kept_and_its_file_stays_as_it_is() {
    let dir = tmp_dir("account-check-planned");
    let opts = options(&dir);
    std::fs::create_dir_all(&opts.out_dir).unwrap();
    let clock = TestClock::new();
    clock.sleep(Duration::from_secs(1_000_000));
    let group = "cad.onshape.com/partstudios/d/*/w/*/e/*/export/step";
    let mut limits = limits::Limits::load(opts.state_file.as_deref());
    let now = clock.now();
    limits.answered(group, now, (0, 50), true, 1);
    limits.planned(group, now, now + Duration::from_secs(9000), 1);
    let file = Beside::Limits.path(opts.state_file.as_deref().unwrap());
    let before = std::fs::read(&file).unwrap();
    let mut account = Account {
        remaining: Some(500),
        ..Account::default()
    };
    let (result, said) = check_with(&opts, &mut account, false, &clock, Arc::default());
    assert_eq!(result, Ok(false));
    for kind in [
        "STEP of a Part Studio",
        "STEP of a configuration",
        "STEP of a Part Studio of a named version",
    ] {
        assert_eq!(account.count(kind), 0, "{kind}");
        assert!(line(&said, kind).contains(": refused, Onshape's limit: wait "));
    }
    let other = line(&said, "STEP of an assembly");
    assert!(other.contains("requests of this kind left: 500"), "{other}");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_day_that_an_export_waits_after_a_refusal_holds_here_too() {
    let dir = tmp_dir("account-check-refused");
    let opts = options(&dir);
    std::fs::create_dir_all(&opts.out_dir).unwrap();
    let clock = TestClock::new();
    clock.sleep(Duration::from_secs(1_000_000));
    let group = "cad.onshape.com/partstudios/d/*/w/*/e/*/export/step";
    let mut limits = limits::Limits::load(opts.state_file.as_deref());
    limits.refused_later(group, clock.now(), true);
    let mut account = Account::default();
    let (result, said) = check_with(&opts, &mut account, false, &clock, Arc::default());
    assert_eq!(result, Ok(false));
    // Onshape counts both together.
    for kind in ["STEP of a Part Studio", "STEP of an assembly"] {
        assert_eq!(account.count(kind), 0, "{kind}");
        assert!(line(&said, kind).contains(": refused, Onshape's limit: wait "));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_wait_that_onshape_stated_to_an_export_is_kept() {
    for highest in [0, 50] {
        let dir = tmp_dir("account-check-stated");
        let opts = options(&dir);
        std::fs::create_dir_all(&opts.out_dir).unwrap();
        let clock = TestClock::new();
        clock.sleep(Duration::from_secs(1_000_000));
        let group = "cad.onshape.com/partstudios/d/*/w/*/e/*/export/step";
        let mut limits = limits::Limits::load(opts.state_file.as_deref());
        if highest > 0 {
            limits.answered(group, clock.now(), (0, highest), true, 1);
        }
        limits.told(group, clock.now(), Duration::from_secs(72_636));
        let file = Beside::Limits.path(opts.state_file.as_deref().unwrap());
        let before = std::fs::read(&file).unwrap();
        clock.sleep(Duration::from_secs(3600));
        let mut account = Account::default();
        let (result, said) = check_with(&opts, &mut account, false, &clock, Arc::default());
        assert_eq!(result, Ok(false));
        // Onshape counts the shapes of assemblies together with these.
        for kind in [
            "STEP of a Part Studio",
            "STEP of a configuration",
            "STEP of a Part Studio of a named version",
            "STEP of an assembly",
        ] {
            assert_eq!(account.count(kind), 0, "{kind}, {highest}");
            let line = line(&said, kind);
            assert!(line.contains(": refused, Onshape's limit: wait "), "{line}");
        }
        assert_eq!(std::fs::read(&file).unwrap(), before);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn stopping_ends_it_at_once() {
    let dir = tmp_dir("account-check-stop");
    let cancel = Arc::new(AtomicBool::new(false));
    let mut account = Account {
        stop_at: Some(("workspaces", cancel.clone())),
        ..Account::default()
    };
    let clock = TestClock::new();
    let (result, _) = check_with(&options(&dir), &mut account, false, &clock, cancel);
    assert_eq!(result, Err("Export stopped.".into()));
    assert_eq!(account.asked.last().unwrap().0, "workspaces");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn it_goes_to_the_given_address_only() {
    let dir = tmp_dir("account-check-host");
    let mut opts = options(&dir);
    opts.host = Some("acme.onshape.com".into());
    let mut account = Account::default();
    let clock = TestClock::new();
    let (result, _) = check_with(&opts, &mut account, false, &clock, Arc::default());
    assert_eq!(result, Ok(true));
    assert_eq!(
        account.sites,
        BTreeSet::from(["https://acme.onshape.com".to_owned()])
    );
    opts.host = Some("example.com".into());
    let (result, _) = check_with(&opts, &mut account, false, &clock, Arc::default());
    assert!(result.is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
