//! Five days alone with every option on, over an account of 60 documents: limits of hours, lost
//! connections, server errors, a closed window, the app closed in every phase, one kind that
//! Onshape refuses, and documents that change, move, and disappear.
//!
//! A failure prints its seed, so the same story can be told again. A longer run:
//! `LIFEBOAT_ALL_ON=1-50 cargo test long_random_days -- --ignored`.
use super::combined_tests::everything;
use super::random_account_tests::{seed_range, Random};
use super::waiting_tests::{answer, closed_window, id, limit, TestClock};
use super::*;
use crate::test_support::tmp_dir;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};

const DOCUMENTS: usize = 60;
const DAY: Duration = Duration::from_secs(86_400);
/// The folders inside the account, each with its parent. Folder 0 is the account itself.
const PARENTS: [usize; 5] = [0, 0, 1, 2, 0];
const NAMES: [&str; 12] = [
    "Bracket",
    "Same",
    "Same",
    "A/B\\C",
    "What? Why*",
    "\"Quoted\" <new>",
    "Pipe | 100% #1 &",
    "Trail. ",
    " Lead",
    "CON",
    "Naïve ☃",
    "A rather long name that goes on and on and on and on",
];
/// Requests that fetch an item or something about one. Parts are left out: they are refused.
const ITEMS: [&str; 8] = [
    "/export/step",
    "/translations",
    "/externaldata/",
    "/blobelements/",
    "/featurestudios/",
    "/variables",
    "/configuration",
    "/features",
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tab {
    Studio,
    Empty,
    Assembly,
    Drawing,
    Upload,
    Code,
    Vars,
}

pub(super) struct Doc {
    pub(super) name: String,
    folder: usize,
    revision: u32,
    pub(super) versions: usize,
    pub(super) tabs: Vec<Tab>,
    gone: bool,
}

#[derive(Clone, Copy, Debug)]
enum Trouble {
    Limit(u64),
    Offline(usize),
    Errors(usize),
    Window,
    /// The document that is asked about changes now.
    Edit,
}

/// Which part of an export a request belongs to.
fn phase(path: &str, format: &str, configured: bool, tab: Option<Tab>) -> Option<&'static str> {
    let studio = matches!(tab, Some(Tab::Code | Tab::Vars));
    Some(if path == "/documents" {
        "list"
    } else if path.contains("/v/ver") || path.contains("/m/vmid") {
        "version files"
    } else if path.ends_with("/elements") {
        "tabs"
    } else if path.ends_with("/versions") {
        "versions"
    } else if path.len() == "/documents/".len() + 24 && path.starts_with("/documents/") {
        "details"
    } else if format == "DWG" {
        "DWG"
    } else if format == "PARASOLID" {
        "Parasolid"
    } else if configured {
        "configurations"
    } else if format == "PDF" {
        "drawings"
    } else if path.starts_with("/blobelements/") {
        "files"
    } else if studio && (path.starts_with("/featurestudios/") || path.ends_with("/variables")) {
        "studios"
    } else if path.ends_with("/export/step")
        || (path.starts_with("/assemblies/") && path.ends_with("/translations"))
    {
        "shapes"
    } else if path.ends_with("/bom") || path.starts_with("/metadata/") {
        "parts"
    } else if path.starts_with("/assemblies/") {
        "definitions"
    } else if path.ends_with("/features") {
        "histories"
    } else {
        return None;
    })
}

const PHASES: [&str; 15] = [
    "list",
    "tabs",
    "details",
    "versions",
    "shapes",
    "drawings",
    "files",
    "studios",
    "DWG",
    "Parasolid",
    "definitions",
    "parts",
    "configurations",
    "version files",
    "histories",
];

pub(super) struct Account {
    out: PathBuf,
    pub(super) docs: Vec<Doc>,
    /// Part properties are refused for good.
    pub(super) refuse_parts: bool,
    /// A DWG translation gives two files.
    pub(super) two_sheets: bool,
    /// What each translation gives.
    results: Vec<String>,
    /// The requests of this run.
    asked: Vec<String>,
    cancel: Arc<AtomicBool>,
    /// The phases in which the app was not closed yet, and at which request of one it happens.
    pub(super) kills: BTreeSet<&'static str>,
    kill_at: usize,
    in_run: HashMap<&'static str, usize>,
    killed: Option<&'static str>,
    /// What happens at a request of a phase, counted over all runs.
    troubles: Vec<(&'static str, usize, Trouble)>,
    seen: HashMap<&'static str, usize>,
    /// The connection is lost, or the server fails, for this many more requests.
    offline: usize,
    errors: usize,
    /// Something other than closing the app happened in this run.
    troubled: bool,
    /// The files that were there when the run began.
    saved: BTreeSet<String>,
    /// Downloads of what was saved already.
    pub(super) again: Vec<String>,
    shapes_first: bool,
    /// Current shapes that were still missing when the first history was asked for.
    late: Vec<String>,
    histories: bool,
}

fn mark(kind: &str, doc: usize, tab: usize, state: &str) -> String {
    format!("MARK={kind}|{doc}|{tab}|{state}$")
}

fn step(label: &str, size: u8) -> String {
    format!("ISO-10303-21;\nDATA;\n#1=CARTESIAN_POINT('{label}',({size}.,0.,0.));\nENDSEC;\nEND-ISO-10303-21;\n")
}

/// Every file below `dir` that an export saved, relative to it.
pub(super) fn files_below(dir: &Path) -> Vec<String> {
    let mut all = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                folders.push(path);
            } else if !(name.starts_with("state.json")
                || name.contains(".tmp-")
                || name.starts_with("lifeboat-")
                || name == "index.html")
            {
                let parts: Vec<_> = path
                    .strip_prefix(dir)
                    .unwrap()
                    .iter()
                    .map(|part| part.to_string_lossy().into_owned())
                    .collect();
                all.push(parts.join("/"));
            }
        }
    }
    all.sort();
    all
}

/// The mark in each saved file. A history is a ZIP, so it is checked by the progress file.
fn marks(dir: &Path) -> Vec<String> {
    let mut all = Vec::new();
    for name in files_below(dir) {
        if name.ends_with(".onshape-bundle") {
            continue;
        }
        let text = String::from_utf8_lossy(&std::fs::read(dir.join(name)).unwrap()).into_owned();
        if let Some(at) = text.find("MARK=") {
            let end = at + text[at..].find('$').unwrap();
            all.push(text[at..=end].to_owned());
        }
    }
    all.sort();
    all
}

impl Account {
    pub(super) fn new(out: PathBuf, shapes_first: bool) -> Self {
        use Tab::{Assembly, Code, Drawing, Empty, Studio, Upload, Vars};
        let kinds = [Studio, Assembly, Drawing, Upload, Code, Vars];
        let docs = (0..DOCUMENTS)
            .map(|n| {
                let (tabs, versions) = match n {
                    0 => (vec![Studio, Assembly], 12),
                    1 => (vec![Drawing, Upload, Code, Vars], 12),
                    2..=5 => (kinds.to_vec(), 1),
                    6 => (vec![Empty, Assembly], 0),
                    7..=11 => (vec![Studio, Drawing, Upload], 0),
                    _ => (vec![kinds[n % kinds.len()]], 0),
                };
                Doc {
                    name: NAMES[n % NAMES.len()].to_owned(),
                    folder: n % PARENTS.len(),
                    revision: 1,
                    versions,
                    tabs,
                    gone: false,
                }
            })
            .collect();
        Self {
            out,
            docs,
            refuse_parts: true,
            two_sheets: false,
            results: Vec::new(),
            asked: Vec::new(),
            cancel: Arc::default(),
            kills: PHASES.into_iter().collect(),
            kill_at: 1,
            in_run: HashMap::new(),
            killed: None,
            troubles: Vec::new(),
            seen: HashMap::new(),
            offline: 0,
            errors: 0,
            troubled: false,
            saved: BTreeSet::new(),
            again: Vec::new(),
            shapes_first,
            late: Vec::new(),
            histories: false,
        }
    }

    pub(super) fn start_run(&mut self) {
        self.cancel = Arc::default();
        self.asked.clear();
        self.in_run.clear();
        self.killed = None;
        self.troubled = self.offline > 0 || self.errors > 0;
        self.histories = false;
        self.saved = marks(&self.out).into_iter().collect();
    }

    /// What must be there at the end: every current item, and every item of every version.
    fn wanted(&self) -> Vec<String> {
        let mut all = Vec::new();
        for (d, doc) in self.docs.iter().enumerate().filter(|(_, doc)| !doc.gone) {
            for (t, &tab) in doc.tabs.iter().enumerate() {
                let now = format!("r{}", doc.revision);
                let kinds: &[&str] = match tab {
                    Tab::Studio | Tab::Assembly => &["step", "cfg", "para"],
                    Tab::Empty => &[],
                    Tab::Drawing => &["pdf", "dwg"],
                    Tab::Upload => &["up"],
                    Tab::Code => &["code"],
                    Tab::Vars => &["vars"],
                };
                all.extend(kinds.iter().map(|kind| mark(kind, d, t, &now)));
                // Versions have no other formats and no configurations.
                let first = kinds.first();
                for k in 1..=doc.versions {
                    all.extend(first.map(|kind| mark(kind, d, t, &format!("v{k}"))));
                }
            }
        }
        all
    }

    fn download(&mut self, mark: &str) {
        if self.saved.contains(mark) {
            self.again.push(mark.to_owned());
        }
    }

    /// The first history of a run: with shapes first, every current shape is there.
    fn first_history(&mut self) {
        if std::mem::replace(&mut self.histories, true) || !self.shapes_first || self.troubled {
            return;
        }
        let there: BTreeSet<String> = marks(&self.out).into_iter().collect();
        let late = self.wanted().into_iter().filter(|mark| {
            let kind = ["MARK=step|", "MARK=pdf|", "MARK=up|"];
            kind.iter().any(|kind| mark.starts_with(kind)) && mark.contains("|r")
        });
        self.late.extend(late.filter(|mark| !there.contains(mark)));
    }

    fn happens(&mut self, phase: &'static str, doc: Option<usize>) -> Option<Trouble> {
        if self.kills.contains(phase) && self.killed.is_none() {
            let count = self.in_run.entry(phase).or_insert(0);
            *count += 1;
            if *count >= self.kill_at {
                self.kills.remove(phase);
                self.killed = Some(phase);
                self.cancel.store(true, Ordering::Relaxed);
            }
        }
        let count = self.seen.entry(phase).or_insert(0);
        *count += 1;
        let count = *count;
        let at = self
            .troubles
            .iter()
            .position(|(wanted, at, _)| *wanted == phase && *at <= count)?;
        let trouble = self.troubles.remove(at).2;
        self.troubled = true;
        match trouble {
            Trouble::Offline(requests) => self.offline = requests,
            Trouble::Errors(requests) => self.errors = requests,
            Trouble::Edit => {
                if let Some(d) = doc {
                    self.docs[d].revision += 1;
                }
            }
            Trouble::Limit(_) | Trouble::Window => {}
        }
        Some(trouble)
    }

    fn list(&self, query: &str) -> Value {
        let parent: usize = query
            .split("parentId=f")
            .nth(1)
            .and_then(|folder| folder.parse().ok())
            .unwrap_or(0);
        let folders = (1..PARENTS.len())
            .filter(|&folder| PARENTS[folder] == parent)
            .map(|folder| {
                json!({"id": format!("f{folder}"), "isContainer": true,
                    "name": NAMES[folder + 2]})
            });
        let documents = self
            .docs
            .iter()
            .enumerate()
            .filter(|(_, doc)| !doc.gone && doc.folder == parent)
            .map(|(d, doc)| {
                json!({"id": id(0x100 + d), "name": doc.name, "owner": {"id": "me"},
                    "defaultWorkspace": {"id": id(0x1000 + d)}})
            });
        json!({"items": folders.chain(documents).collect::<Vec<_>>(), "next": null})
    }

    fn versions(&self, d: usize) -> Value {
        let rows = (0..=self.docs[d].versions).map(|k| {
            let name = if k == 0 {
                "Start".to_owned()
            } else {
                format!("V{k}")
            };
            json!({"id": format!("ver{k}"), "name": name, "microversion": format!("vmid{k}"),
                "createdAt": format!("2026-01-{:02}T00:00:00.000+00:00", k + 1)})
        });
        Value::Array(rows.collect())
    }

    fn tabs(&self, d: usize, state: &str) -> Value {
        let rows = self.docs[d].tabs.iter().enumerate().map(|(t, &tab)| {
            let (kind, name) = match tab {
                Tab::Studio => ("PARTSTUDIO", "Gear: left"),
                Tab::Empty => ("PARTSTUDIO", "Part Studio 1"),
                Tab::Assembly => ("ASSEMBLY", "Box/lid"),
                Tab::Drawing => ("APPLICATION", "Sheet?"),
                Tab::Upload => ("BLOB", "notes*.txt"),
                Tab::Code => ("FEATURESTUDIO", "Helpers"),
                Tab::Vars => ("VARIABLESTUDIO", "Sizes"),
            };
            let mut row = json!({"id": format!("t{t}"), "name": name, "elementType": kind});
            if tab == Tab::Drawing {
                row["dataType"] = "onshape-app/drawing".into();
            }
            if tab == Tab::Upload {
                row["microversionId"] = format!("b{d}x{t}{state}").into();
            }
            row
        });
        Value::Array(rows.collect())
    }
}

impl Transport for Account {
    fn restart(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn call(
        &mut self,
        _: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let body = body.unwrap_or_default();
        let format = body["formatName"].as_str().unwrap_or("");
        let configured = body["configuration"].as_str().filter(|c| !c.is_empty());
        self.asked.push(path.to_owned());
        let parts: Vec<&str> = path.split('/').collect();
        let after = |name: &str| {
            let at = parts.iter().position(|part| *part == name)?;
            parts.get(at + 1).copied()
        };
        let document = after("d").or_else(|| {
            let about = parts.len() == 3 && parts[1] == "documents";
            about.then(|| parts[2])
        });
        let doc = document
            .and_then(|document| usize::from_str_radix(document, 16).ok())
            .and_then(|n| n.checked_sub(0x100));
        let element: Option<usize> = after("e")
            .and_then(|element| element.strip_prefix('t'))
            .and_then(|t| t.parse().ok());
        let tab = match (doc, element) {
            (Some(d), Some(t)) => Some(self.docs[d].tabs[t]),
            _ => None,
        };
        let phase = phase(path, format, configured.is_some(), tab);
        if phase == Some("histories") {
            self.first_history();
        }
        match phase.and_then(|phase| self.happens(phase, doc)) {
            Some(Trouble::Limit(seconds)) => return limit(seconds).unwrap(),
            Some(Trouble::Window) => return closed_window().unwrap(),
            _ => {}
        }
        if self.offline > 0 {
            self.offline -= 1;
            return Err("TypeError: Failed to fetch".into());
        }
        if self.errors > 0 {
            self.errors -= 1;
            let status = if self.errors % 2 == 0 { 500 } else { 503 };
            return answer(status, String::new(), None).unwrap();
        }
        let gone = doc.is_some_and(|d| self.docs[d].gone);
        if gone || (self.refuse_parts && path.starts_with("/metadata/")) {
            return answer(404, String::new(), None).unwrap();
        }
        // The state that is asked about: the current revision or a version.
        let state = doc.map_or_else(String::new, |d| {
            let version = after("v")
                .and_then(|v| v.strip_prefix("ver"))
                .or_else(|| after("m").and_then(|m| m.strip_prefix("vmid")));
            match (version, after("m")) {
                (Some(k), _) => format!("v{k}"),
                (None, Some(revision)) => revision.to_owned(),
                (None, None) => format!("r{}", self.docs[d].revision),
            }
        });
        let of = |kind: &str| {
            mark(
                kind,
                doc.unwrap_or_default(),
                element.unwrap_or_default(),
                &state,
            )
        };
        let text = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"}).to_string()
        } else if path == "/documents" {
            self.list(query).to_string()
        } else if path.contains("/externaldata/") {
            let n: usize = parts[parts.len() - 1][1..].parse().unwrap();
            let text = self.results[n].clone();
            if let Some(at) = text.find("MARK=") {
                let end = at + text[at..].find('$').unwrap();
                self.download(&text[at..=end]);
            }
            text
        } else if path.starts_with("/blobelements/") {
            let mark = of("up");
            self.download(&mark);
            mark
        } else if path.ends_with("/translations") || path.ends_with("/export/step") {
            let result = match format {
                "PDF" => format!("%PDF-1.7\n{}\n%%EOF\n", of("pdf")),
                "DWG" => format!("AC1032 {}", of("dwg")),
                "PARASOLID" => format!(
                    "**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz**\n{}",
                    of("para")
                ),
                _ if tab == Some(Tab::Empty) => {
                    "ISO-10303-21;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n".into()
                }
                _ if configured.is_some_and(|c| c.contains("large")) => step(&of("cfg"), 2),
                _ if configured.is_some() => step(&of("other configuration"), 3),
                _ => step(&of("step"), 1),
            };
            self.results.push(result);
            let mut ids = vec![format!("x{}", self.results.len() - 1)];
            if format == "DWG" && self.two_sheets {
                self.results.push(format!("AC1032 {}", of("dwg2")));
                ids.push(format!("x{}", self.results.len() - 1));
            }
            json!({"requestState": "DONE", "resultExternalDataIds": ids}).to_string()
        } else {
            let d = doc.unwrap_or_default();
            let value = if path.ends_with("/versions") {
                self.versions(d)
            } else if path.ends_with("/workspaces") {
                json!([{"id": id(0x1000 + d), "name": "Main"}])
            } else if path.ends_with("/currentmicroversion") {
                let at = match after("v").and_then(|v| v.strip_prefix("ver")) {
                    Some(k) => format!("vmid{k}"),
                    None => format!("r{}", self.docs[d].revision),
                };
                json!({"microversion": at})
            } else if path.ends_with("/elements") {
                self.tabs(d, &state)
            } else if parts.len() == 3 && parts[1] == "documents" {
                json!({"name": self.docs[d].name, "owner": {"name": "Test"},
                    "createdAt": "2026-01-01T00:00:00.000+00:00"})
            } else if path.ends_with("/configuration") && tab != Some(Tab::Empty) {
                json!({"configurationParameters": [{
                    "btType": "BTMConfigurationParameterEnum-105", "parameterId": "size",
                    "defaultValue": "small", "options": [
                        {"option": "small", "optionName": "Small"},
                        {"option": "large", "optionName": "Large"},
                    ],
                }]})
            } else if path.ends_with("/configuration") {
                json!({"configurationParameters": []})
            } else if path.starts_with("/metadata/") {
                json!({"items": [{"partId": "a",
                    "properties": [{"name": "Supplier code", "value": "7"}]}]})
            } else if path.ends_with("/bom") {
                json!({"headers": [{"id": "n", "name": "Name"}],
                    "rows": [{"headerIdToValue": {"n": "Bracket"}}]})
            } else if path.starts_with("/assemblies/") {
                json!({"rootAssembly": {"instances": []}})
            } else if path.starts_with("/parts/") && tab == Some(Tab::Empty) {
                json!([])
            } else if path.starts_with("/parts/") {
                json!([{"partId": "a", "name": "Bracket", "bodyType": "solid"}])
            } else if path.starts_with("/featurestudios/") {
                let mark = of("code");
                self.download(&mark);
                json!({"contents": format!("// {mark}\n")})
            } else if path.ends_with("/variables") && tab == Some(Tab::Vars) {
                let mark = of("vars");
                self.download(&mark);
                json!([{"variables": [{"name": mark, "value": "1"}]}])
            } else if path.ends_with("/features") && tab == Some(Tab::Empty) {
                json!({"features": []})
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

/// A link of the overview page as a file name.
fn decoded(link: &str) -> String {
    let link = link.strip_prefix("./").unwrap_or(link);
    let mut bytes = Vec::new();
    let mut rest = link.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let code = [rest.next().unwrap(), rest.next().unwrap()];
            let code = std::str::from_utf8(&code).unwrap();
            bytes.push(u8::from_str_radix(code, 16).unwrap());
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).unwrap()
}

pub(super) fn check(account: &Account, opts: &Options, at: &str) {
    let out = &account.out;
    let there = marks(out);
    let twice: Vec<&String> = there
        .windows(2)
        .filter(|pair| pair[0] == pair[1])
        .map(|pair| &pair[0])
        .collect();
    assert!(twice.is_empty(), "{at}: saved twice: {twice:?}");
    let missing: Vec<String> = account
        .wanted()
        .into_iter()
        .filter(|mark| there.binary_search(mark).is_err())
        .collect();
    assert!(missing.is_empty(), "{at}: not saved: {missing:?}");

    let state_file = opts.state_file.as_deref().unwrap();
    let state = resume::load(Some(state_file)).unwrap();
    for (d, doc) in account.docs.iter().enumerate().filter(|(_, doc)| !doc.gone) {
        for (t, _) in doc
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| **tab == Tab::Studio)
        {
            let (document, element) = (id(0x100 + d), format!("t{t}"));
            let revision = format!("r{}", doc.revision);
            let history = state.iter().any(|record| {
                record.document == document
                    && record.element == element
                    && record.microversion == revision
                    && record.path.is_file()
            });
            assert!(
                history,
                "{at}: no history of tab {t} of document {d} at {revision}"
            );
        }
    }

    let found = check_folder(out, "state.json", &AtomicBool::new(false), &mut |_, _| {}).unwrap();
    assert_eq!(found.list, FileList::Read, "{at}");
    assert!(found.bad.is_empty(), "{at}: {:?}", found.bad);
    assert_eq!(found.not_checked, 0, "{at}");
    assert!(verify(state_file).unwrap().ok(), "{at}");

    let page = std::fs::read_to_string(out.join("index.html")).unwrap();
    let data = page.split("type=\"application/json\">").nth(1).unwrap();
    let data: Value = serde_json::from_str(data.split("</script>").next().unwrap()).unwrap();
    let (mut linked, mut pages) = (BTreeSet::new(), BTreeSet::new());
    for row in data["rows"].as_array().unwrap() {
        for file in row["f"].as_array().unwrap() {
            linked.insert(decoded(file["h"].as_str().unwrap()));
            pages.extend(file["p"].as_str().map(decoded));
        }
    }
    assert_eq!(data["files"], linked.len(), "{at}: the count of the page");
    linked.append(&mut pages);
    let saved = files_below(out);
    let dead: Vec<&String> = linked.iter().filter(|f| !saved.contains(f)).collect();
    assert!(dead.is_empty(), "{at}: the page names no file: {dead:?}");
    // What says something about a whole document is written under its current name only.
    let unlisted: Vec<&String> = saved
        .iter()
        .filter(|f| !f.ends_with("document.json") && !f.ends_with("parts.csv"))
        .filter(|f| !linked.contains(*f))
        .collect();
    assert!(unlisted.is_empty(), "{at}: not on the page: {unlisted:?}");
}

/// What happens to documents on each of the first five days.
fn change(account: &mut Account, day: usize, random: Option<&mut Random>, killed_hard: bool) {
    let (what, documents) = match random {
        Some(r) => {
            // After a hard kill the page may not know a document yet, so none disappears.
            let what = r.below(if killed_hard { 3 } else { 4 });
            // A version can be listed for a while, so only documents without one disappear.
            let first = if what == 3 { 12 } else { 0 };
            let mut pick = || first + r.below(DOCUMENTS - first);
            (what, [pick(), pick()])
        }
        None => [
            (0, [2, 14]),
            (1, [3, 15]),
            (2, [4, 16]),
            (3, [40, 41]),
            (0, [0, 9]),
        ][day],
    };
    for d in documents {
        let doc = &mut account.docs[d];
        match what {
            0 => doc.revision += 1,
            1 => doc.name = format!("Renamed {d}"),
            2 => doc.folder = (doc.folder + 1) % PARENTS.len(),
            _ => doc.gone = true,
        }
    }
}

fn story(seed: u64, shapes_first: bool, random: bool) {
    let dir = tmp_dir(&format!("all-on-{seed}-{shapes_first}-{random}"));
    let mut opts = everything(&dir);
    opts.shapes_first = shapes_first;
    let mut account = Account::new(dir.join("out"), shapes_first);
    let mut r = Random(seed);
    let mut at = |least: usize| {
        if random {
            least + r.below(5)
        } else {
            least + 2
        }
    };
    account.troubles = vec![
        ("shapes", at(2), Trouble::Limit(7200)),
        ("drawings", at(1), Trouble::Offline(6)),
        ("studios", at(1), Trouble::Errors(8)),
        ("DWG", 1, Trouble::Edit),
        ("DWG", at(2), Trouble::Limit(3600)),
        ("Parasolid", at(1), Trouble::Window),
        ("configurations", at(1), Trouble::Offline(12)),
        ("histories", at(1), Trouble::Limit(43_200)),
    ];
    let mut r = Random(seed ^ 0x5eed);
    let clock = TestClock::new();
    let sign_ins = Cell::new(0);
    let events = |event: Event| {
        if matches!(event, Event::SignInNeeded) {
            sign_ins.set(sign_ins.get() + 1);
        }
    };
    let mut day = 0;
    let mut quiet = false;
    let mut killed_hard = false;
    for run in 1..=40 {
        account.start_run();
        // A kill at a random moment, or at the second request of its phase.
        account.kill_at = if random { 1 + r.below(3) } else { 2 };
        let cancel = account.cancel.clone();
        // A power cut or a killed app, just before or after a file gets its name.
        if random && r.one_in(3) {
            fault::DIE.with(|die| die.set(Some(r.below(80))));
        }
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            export_all_with_transport(&opts, &events, cancel, &mut account, &clock, &|_| true)
        }));
        fault::DIE.with(|die| die.set(None));
        fault::revive();
        let result = match ran {
            Ok(result) => Some(result),
            Err(panic) if panic.is::<fault::Died>() => {
                killed_hard = true;
                account.killed = Some("a file getting its name");
                None
            }
            Err(panic) => std::panic::resume_unwind(panic),
        };
        let at = format!(
            "seed {seed}, shapes first {shapes_first}, run {run}, closed in {:?}",
            account.killed
        );
        assert_eq!(sign_ins.get(), 0, "{at}: asked to sign in again");
        match result {
            None => {}
            Some(Ok(summary)) => {
                assert!(summary.halted.is_none(), "{at}: {:?}", summary.halted);
                quiet = account.killed.is_none()
                    && !account.troubled
                    && (summary.saved, summary.failed) == (0, 0);
            }
            Some(Err(e)) => assert!(account.killed.is_some(), "{at}: {e}"),
        }
        assert!(
            account.again.is_empty(),
            "{at}: downloaded again: {:?}",
            account.again
        );
        assert!(
            account.late.is_empty(),
            "{at}: a history came before these: {:?}",
            account.late
        );
        if account.killed.is_some() && day < 5 {
            clock.sleep(DAY);
            change(&mut account, day, random.then_some(&mut r), killed_hard);
            day += 1;
        }
        if quiet {
            break;
        }
    }
    let at = format!("seed {seed}, shapes first {shapes_first}, at the end");
    assert!(quiet, "{at}: the export never had nothing left to do");
    if !random {
        assert!(
            account.kills.is_empty(),
            "{at}: not closed in {:?}",
            account.kills
        );
        assert!(
            account.troubles.is_empty(),
            "{at}: never {:?}",
            account.troubles
        );
    }
    account.kills.clear();
    account.start_run();
    let summary = export_all_with_transport(
        &opts,
        &events,
        Arc::default(),
        &mut account,
        &clock,
        &|_| true,
    )
    .unwrap();
    assert_eq!((summary.saved, summary.failed), (0, 0), "{at}");
    for part in ITEMS {
        let again: Vec<_> = account.asked.iter().filter(|p| p.contains(part)).collect();
        assert!(again.is_empty(), "{at}: asked again: {again:?}");
    }
    check(&account, &opts, &at);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn five_days_with_every_option_save_everything_once() {
    story(1, true, false);
}

#[test]
fn five_days_with_every_option_and_histories_along_the_way() {
    story(2, false, false);
}

#[test]
fn random_days_with_every_option() {
    for seed in [3, 4] {
        story(seed, seed % 2 == 1, true);
    }
}

#[test]
#[ignore = "long: choose the seeds with LIFEBOAT_ALL_ON=FROM-TO"]
fn long_random_days() {
    let (from, to) = match std::env::var("LIFEBOAT_ALL_ON") {
        Ok(text) => seed_range(&text).expect("LIFEBOAT_ALL_ON must be FROM-TO, such as 1-50"),
        Err(_) => (1, 50),
    };
    for seed in from..=to {
        eprintln!("seed {seed}");
        story(seed, seed % 2 == 1, true);
    }
}
