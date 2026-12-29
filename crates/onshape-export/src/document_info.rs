//! What a document is, saved beside its files: `<document> - document.json`.
//! See `docs/document-file.md`.
use super::*;

const SCHEMA: &str = "lifeboat-document/1";
/// After this many requests in a row without an answer, the run stops asking.
const GIVE_UP: u32 = 5;
/// What the file says about the document itself.
const ABOUT: [&str; 8] = [
    "name",
    "description",
    "owner",
    "created",
    "changed",
    "tags",
    "labels",
    "onshape",
];
const UNREADABLE: &str = "Onshape sent an answer that this app cannot read.";
const NOT_YET: &str = "Not saved yet.";

/// How a tab fared in this run.
#[derive(Clone)]
pub(crate) enum Mark {
    Saved,
    /// An assembly with nothing in it.
    Empty,
    /// Only the STEP file of a Part Studio so far.
    Shape,
    Failed(String),
}

/// What earlier runs saved.
pub(crate) struct Local<'a> {
    pub state: &'a resume::State,
    pub shapes: &'a resume::Shapes,
    pub empties: &'a resume::Empties,
}

/// One successful look at the tabs of a document.
pub(crate) struct Seen<'a> {
    pub link: &'a Link,
    pub mid: &'a str,
    pub name: &'a str,
    /// The name of the workspace, when it is not the default one.
    pub workspace: Option<&'a str>,
    /// The tabs to save, and those of other types.
    pub tabs: &'a (Vec<Value>, Vec<Value>),
}

/// Our own files, so that only an unchanged one is replaced. Kept beside the progress file.
#[derive(Serialize, Deserialize)]
pub(super) struct Row {
    host: String,
    document: String,
    /// Relative to the output folder, with `/`.
    file: String,
    sha256: String,
}

struct Tab {
    id: String,
    /// The state in the link, such as a workspace.
    at: String,
    /// The revision it was listed at.
    mid: String,
    /// The id and name of a workspace beside the default one.
    workspace: Option<(String, String)>,
    name: Value,
    kind: String,
    folder: Option<String>,
    /// Why this app does not save it.
    left_out: Option<&'static str>,
    /// What an earlier run saved.
    before: Option<Mark>,
}

struct Doc {
    host: String,
    id: String,
    name: String,
    workspace: Value,
    mid: String,
    about: serde_json::Map<String, Value>,
    versions: Value,
    missing: Vec<Value>,
    tabs: Vec<Tab>,
    /// Only the tab of a link was listed, so other tabs of an earlier file are kept.
    partial: bool,
    /// The file as we left it, when the person has not changed it.
    old: Option<Value>,
    /// Where a new file goes, relative to the output folder: empty for that folder itself. None
    /// when the folder of the document could not be made.
    home: Option<String>,
}

#[derive(Default)]
pub(crate) struct Documents {
    enabled: bool,
    save_step: bool,
    save_drawings: bool,
    out_dir: PathBuf,
    record: Option<PathBuf>,
    state_file: Option<PathBuf>,
    /// The saved named versions and their files.
    saved_versions: Vec<named_versions::SavedVersion>,
    rows: Vec<Row>,
    /// Where each row is: host, then document.
    row_places: HashMap<(String, String), usize>,
    /// The entries of the account's own list, by document id.
    listed: HashMap<String, Value>,
    docs: Vec<Doc>,
    places: HashMap<(String, String), usize>,
    by_link: HashMap<(String, String, String), Mark>,
    by_revision: HashMap<(String, String, String), Mark>,
    unanswered: u32,
}

impl Documents {
    pub(crate) fn new(opts: &Options) -> Self {
        let mut all = Self {
            enabled: opts.document_info,
            save_step: opts.save_step,
            save_drawings: opts.save_drawings,
            out_dir: opts.out_dir.clone(),
            ..Self::default()
        };
        if !all.enabled {
            return all;
        }
        all.record = opts.state_file.as_deref().map(record_file);
        all.state_file = opts.state_file.clone();
        all.load_versions();
        let rows: Vec<Row> = all
            .record
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        for row in rows {
            all.put_row(row);
        }
        all
    }

    /// Keeps the list's entry of a document: it can save the request for the document.
    pub(crate) fn keep(&mut self, id: &str, entry: &Value) {
        if self.enabled {
            self.listed.insert(id.to_owned(), entry.clone());
        }
    }

    pub(crate) fn mark(&mut self, link: &Link, listed_mid: &str, eid: &str, mark: Mark) {
        if !self.enabled {
            return;
        }
        let key = |at: &str| (link.document_id.clone(), at.to_owned(), eid.to_owned());
        self.by_link
            .insert(key(&link.workspace_or_version_id), mark.clone());
        self.by_revision.insert(key(listed_mid), mark);
    }

    /// Takes in the tabs of a document. The first look at one asks for what it is: at most the
    /// document and its versions. The answer with the versions is returned when this look asked
    /// for it, so that it is not asked for twice. Only an error that ends the run is an error.
    pub(crate) fn look(
        &mut self,
        f: &mut Fetcher<'_>,
        layout: &mut folders::Layout,
        local: &Local<'_>,
        seen: &Seen<'_>,
        answer: Value,
    ) -> Result<Option<Value>, String> {
        if !self.enabled {
            return Ok(None);
        }
        let key = (seen.link.host.clone(), seen.link.document_id.clone());
        if self.places.contains_key(&key) {
            self.add_tabs(local, seen);
            return Ok(None);
        }
        let old = self.old_file(&key);
        let current = old.as_ref().filter(|old| old["microversion"] == seen.mid);
        let lacks = |old: &Value, what: &str| {
            let missing = old["missing"].as_array();
            missing.is_some_and(|rows| rows.iter().any(|row| row["what"] == what))
        };
        let mut missing = Vec::new();

        let mut answer = if answer.is_null() {
            self.listed.remove(&key.1).unwrap_or_default()
        } else {
            answer
        };
        let mut about = None;
        if whole(&answer) {
            about = Some(about_of(&answer));
        } else if let Some(old) = current.filter(|old| !lacks(old, "document")) {
            about = Some(kept(old));
        } else {
            match self.ask(f, &format!("/documents/{}", key.1))? {
                Ok(fresh) if fresh["name"].is_string() => {
                    about = Some(about_of(&fresh));
                    answer = fresh;
                }
                Ok(_) => missing.push(gap("document", UNREADABLE)),
                Err(e) => missing.push(gap("document", &e)),
            }
        }
        // Without an answer, what an earlier file said is not lost.
        let about = about.or_else(|| old.as_ref().map(kept)).unwrap_or_default();

        let mut versions = None;
        let mut listed = None;
        if let Some(old) = current.filter(|old| !lacks(old, "versions")) {
            versions = Some(old["versions"].clone());
        } else {
            match self.ask(f, &format!("/documents/d/{}/versions", key.1))? {
                Ok(rows) => {
                    versions = versions_of(&rows);
                    if versions.is_none() {
                        missing.push(gap("versions", UNREADABLE));
                    }
                    listed = Some(rows);
                }
                Err(e) => missing.push(gap("versions", &e)),
            }
        }
        let versions = versions
            .or_else(|| old.as_ref().map(|old| old["versions"].clone()))
            .unwrap_or_default();

        let link = seen.link;
        let at = link.workspace_or_version_id.as_str();
        let mut workspace = json!({"id": at, "kind": link.kind});
        let default = &answer["defaultWorkspace"];
        if let Some(name) = seen.workspace {
            workspace["name"] = name.into();
        } else if default["id"] == at && default["name"].is_string() {
            workspace["name"] = default["name"].clone();
        } else if let Some(old) = old.as_ref().filter(|old| old["workspace"]["id"] == at) {
            workspace = old["workspace"].clone();
        }

        // The document's own folder, when files are sorted.
        let dir = loop {
            match layout.document_dir(&key.0, &key.1, seen.name) {
                Err(e) if f.disk_again(&e)? => {}
                dir => break dir,
            }
        };
        let home = match dir {
            Ok(None) => Some(String::new()),
            Ok(Some(dir)) => dir
                .strip_prefix(&self.out_dir)
                .ok()
                .and_then(Path::to_str)
                .map(|dir| dir.replace(std::path::MAIN_SEPARATOR, "/")),
            Err(_) => None,
        };
        let place = self.docs.len();
        let first = old.is_none();
        self.places.insert(key.clone(), place);
        self.docs.push(Doc {
            host: key.0,
            id: key.1,
            name: seen.name.to_owned(),
            workspace,
            mid: seen.mid.to_owned(),
            about,
            versions,
            missing,
            tabs: Vec::new(),
            partial: false,
            old,
            home,
        });
        self.add_tabs(local, seen);
        // A first file is written at once, so it is there also when the app is closed.
        if first {
            self.write(f, place);
        }
        Ok(listed)
    }

    /// Takes in tabs of a document that was looked at before, without a request.
    pub(crate) fn add_tabs(&mut self, local: &Local<'_>, seen: &Seen<'_>) {
        let link = seen.link;
        let key = (link.host.clone(), link.document_id.clone());
        let Some(&place) = self.places.get(&key) else {
            return;
        };
        let (save_step, save_drawings) = (self.save_step, self.save_drawings);
        let doc = &mut self.docs[place];
        doc.partial |= link.element_id.is_some();
        let at = &link.workspace_or_version_id;
        let supported = seen.tabs.0.iter().map(|tab| (tab, true));
        let other = seen.tabs.1.iter().map(|tab| (tab, false));
        for (tab, supported) in supported.chain(other) {
            let id = tab["id"].as_str().unwrap_or("");
            let kind = if drawing::is_drawing(tab) {
                "drawing".to_owned()
            } else {
                match tab["elementType"].as_str() {
                    Some("PARTSTUDIO") => "part_studio".to_owned(),
                    Some("ASSEMBLY") => "assembly".to_owned(),
                    Some("BLOB") => "file".to_owned(),
                    _ => files::tab_type(tab),
                }
            };
            let left_out = if !supported {
                Some("This app does not save tabs of this type.")
            } else if kind == "assembly" && !save_step {
                Some("STEP files are turned off.")
            } else if kind == "drawing" && !save_drawings {
                Some("PDF files are turned off.")
            } else {
                None
            };
            let (host, document) = (link.host.as_str(), link.document_id.as_str());
            let before = if resume::saved_host(local.state, host, document, id, seen.mid) {
                Some(Mark::Saved)
            } else if local.empties.contains(host, document, id, seen.mid) {
                Some(Mark::Empty)
            } else {
                let shape = local.shapes.get(host, document, id, seen.mid);
                shape.map(|_| Mark::Shape)
            };
            let row = Tab {
                id: id.to_owned(),
                at: at.clone(),
                mid: seen.mid.to_owned(),
                workspace: seen.workspace.map(|name| (at.clone(), name.to_owned())),
                name: tab["name"].clone(),
                kind,
                folder: tab["folderName"]
                    .as_str()
                    .or_else(|| tab["folder"].as_str())
                    .map(str::to_owned),
                left_out,
                before,
            };
            match doc
                .tabs
                .iter_mut()
                .find(|t| t.id == row.id && t.at == row.at)
            {
                Some(known) => *known = row,
                None => doc.tabs.push(row),
            }
        }
    }

    /// Writes every file whose content changed. No requests.
    pub(crate) fn flush(&mut self, f: &mut Fetcher<'_>) {
        self.load_versions();
        for place in 0..self.docs.len() {
            self.write(f, place);
        }
    }

    fn load_versions(&mut self) {
        let saved = self.state_file.as_deref();
        self.saved_versions = saved
            .map(named_versions::saved_versions)
            .unwrap_or_default();
    }

    /// Says for each saved version which files belong to it. A version that the list in the file
    /// does not have yet is added.
    fn version_files(&self, doc: &Doc, versions: &mut Value) {
        for row in versions.as_array_mut().into_iter().flatten() {
            if let Some(row) = row.as_object_mut() {
                row.remove("files");
            }
        }
        let own = self
            .saved_versions
            .iter()
            .filter(|v| v.host == doc.host && v.document == doc.id);
        for version in own {
            let files: Vec<Value> = version
                .files
                .iter()
                .filter_map(|(tab, path)| {
                    let file = below_folder(path, &self.out_dir)?;
                    Some(json!({"tab": tab, "file": file}))
                })
                .collect();
            if files.is_empty() {
                continue;
            }
            if !versions.is_array() {
                *versions = json!([]);
            }
            let Some(rows) = versions.as_array_mut() else {
                return;
            };
            match rows.iter().position(|row| row["id"] == version.id.as_str()) {
                Some(n) => rows[n]["files"] = files.into(),
                None => rows.push(json!({
                    "id": version.id,
                    "name": version.name,
                    "created": version.created,
                    "microversion": version.microversion,
                    "files": files,
                })),
            }
        }
    }

    /// The answer, or why there is none. An error that ends the run is the outer error.
    fn ask(&mut self, f: &mut Fetcher<'_>, path: &str) -> Result<Result<Value, String>, String> {
        if self.unanswered >= GIVE_UP {
            return Ok(Err(
                "Not asked in this run, after several requests without an answer.".into(),
            ));
        }
        match f.json("GET", path, "", None) {
            Ok(value) => {
                self.unanswered = 0;
                Ok(Ok(value))
            }
            Err(e) => {
                f.check()?;
                if fetch::ends_run(&e) {
                    return Err(e);
                }
                self.unanswered += 1;
                Ok(Err(e))
            }
        }
    }

    fn row(&self, host: &str, document: &str) -> Option<&Row> {
        let key = (host.to_owned(), document.to_owned());
        self.row_places.get(&key).map(|&place| &self.rows[place])
    }

    fn put_row(&mut self, row: Row) {
        let key = (row.host.clone(), row.document.clone());
        match self.row_places.get(&key) {
            Some(&place) => self.rows[place] = row,
            None => {
                self.row_places.insert(key, self.rows.len());
                self.rows.push(row);
            }
        }
    }

    /// The file of an earlier run, when it is still as we left it.
    fn old_file(&self, (host, document): &(String, String)) -> Option<Value> {
        let row = self.row(host, document)?;
        let bytes = std::fs::read(self.path_of(&row.file)?).ok()?;
        if digest(&bytes) != row.sha256 {
            return None;
        }
        serde_json::from_slice(&bytes).ok()
    }

    /// Where a file of ours is. Only a name inside the output folder is followed.
    fn path_of(&self, file: &str) -> Option<PathBuf> {
        folders::inside(file).then(|| {
            let mut path = self.out_dir.clone();
            path.extend(file.split('/'));
            path
        })
    }

    fn content(&self, doc: &Doc) -> Value {
        let mut tabs: Vec<Value> = doc.tabs.iter().map(|tab| self.tab_row(doc, tab)).collect();
        // Tabs that this run did not list, from a file of the same revision.
        if let Some(old) = doc.same_revision() {
            let listed: HashSet<&str> = doc
                .tabs
                .iter()
                .filter_map(|tab| tab.workspace.as_ref().map(|(id, _)| id.as_str()))
                .collect();
            for row in old["tabs"].as_array().into_iter().flatten() {
                let unlisted = match row["workspaceId"].as_str() {
                    Some(workspace) => !listed.contains(workspace),
                    None => doc.partial,
                };
                if unlisted && !tabs.iter().any(|tab| same_tab(tab, row)) {
                    tabs.push(row.clone());
                }
            }
        }
        let mut versions = doc.versions.clone();
        self.version_files(doc, &mut versions);
        let mut value = json!({
            "schema": SCHEMA,
            "id": doc.id,
            "url": format!("https://{}/documents/{}", doc.host, doc.id),
            "workspace": doc.workspace,
            "microversion": doc.mid,
            "versions": versions,
            "tabs": tabs,
            "missing": doc.missing,
        });
        for (key, field) in &doc.about {
            value[key.as_str()] = field.clone();
        }
        value
    }

    fn tab_row(&self, doc: &Doc, tab: &Tab) -> Value {
        let key = |at: &str| (doc.id.clone(), at.to_owned(), tab.id.clone());
        let now = self
            .by_link
            .get(&key(&tab.at))
            .or_else(|| self.by_revision.get(&key(&tab.mid)));
        let (saved, note) = match now.or(tab.before.as_ref()) {
            _ if tab.left_out.is_some() => (false, tab.left_out.map(str::to_owned)),
            Some(Mark::Saved) => (true, None),
            Some(Mark::Empty) => (
                true,
                Some("An empty assembly, so there is no file.".to_owned()),
            ),
            Some(Mark::Shape) => (
                false,
                Some("Only the STEP file is saved so far. The history follows.".to_owned()),
            ),
            Some(Mark::Failed(reason)) => (false, Some(private(reason))),
            None => (false, Some(NOT_YET.to_owned())),
        };
        let mut row = json!({"id": tab.id, "name": tab.name, "kind": tab.kind, "saved": saved});
        if let Some(note) = note {
            row["note"] = note.into();
        }
        if let Some(folder) = &tab.folder {
            row["folder"] = folder.as_str().into();
        }
        if let Some((id, name)) = &tab.workspace {
            row["workspaceId"] = id.as_str().into();
            row["workspace"] = name.as_str().into();
        }
        // A run that did not get to a tab knows less than the one before.
        if tab.left_out.is_none() && now.is_none() && tab.before.is_none() {
            let rows = doc.same_revision().and_then(|old| old["tabs"].as_array());
            if let Some(before) = rows.and_then(|rows| rows.iter().find(|old| same_tab(old, &row)))
            {
                return before.clone();
            }
        }
        row
    }

    /// Writes one file when its content changed. A failure costs the export nothing: a later run
    /// writes the file.
    fn write(&mut self, f: &mut Fetcher<'_>, place: usize) {
        let doc = &self.docs[place];
        let Ok(bytes) = serde_json::to_vec_pretty(&self.content(doc)) else {
            return;
        };
        let (host, document) = (doc.host.clone(), doc.id.clone());
        let stem = bundle::joined_name([doc.name.as_str(), "document"]);
        let sha256 = digest(&bytes);
        let ours = self.row(&host, &document).and_then(|row| {
            let path = self.path_of(&row.file)?;
            Some((row.file.clone(), path, row.sha256.clone()))
        });
        let home = doc.home.clone();
        let mut file = None;
        // A file of ours is updated where it is: nothing is moved.
        if let Some((name, path, written)) = ours {
            match std::fs::read(&path) {
                // Nothing new to say since we wrote it, also when the person has changed it.
                Ok(_) if written == sha256 => return,
                Ok(there) if digest(&there) == written => {
                    f.expect(note_as(&host, &document, &sha256));
                    if let Err(e) = f.publish_over(&path, &bytes) {
                        disk::report(&e);
                        return;
                    }
                    file = Some(name);
                }
                // Written by us, but the run ended before that was noted.
                Ok(there) if there == bytes => file = Some(name),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    f.expect(note_as(&host, &document, &sha256));
                    file = write_new(f, &path, &bytes).then_some(name);
                }
                _ => {}
            }
        }
        let file = match file {
            Some(file) => file,
            None => {
                let Some(home) = home else {
                    return;
                };
                let mut dir = self.out_dir.clone();
                dir.extend(home.split('/').filter(|part| !part.is_empty()));
                let Ok(path) = f.output_file(&dir, &stem, Some("json")) else {
                    return;
                };
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    return;
                };
                f.expect(note_as(&host, &document, &sha256));
                if !write_new(f, &path, &bytes) {
                    return;
                }
                if home.is_empty() {
                    name.to_owned()
                } else {
                    format!("{home}/{name}")
                }
            }
        };
        self.put_row(Row {
            host,
            document,
            file,
            sha256,
        });
        if resume::store(self.record.as_deref(), &self.rows).is_ok() {
            f.noted();
        }
    }
}

impl Doc {
    /// The earlier file, when it is of the revision seen now.
    fn same_revision(&self) -> Option<&Value> {
        self.old
            .as_ref()
            .filter(|old| old["microversion"] == self.mid.as_str())
    }
}

fn same_tab(a: &Value, b: &Value) -> bool {
    a["id"] == b["id"] && a["workspaceId"] == b["workspaceId"]
}

/// The list of our own document files, beside the progress file.
pub(crate) fn record_file(state: &Path) -> PathBuf {
    Beside::Documents.path(state)
}

/// The files of the list, each relative to the output folder. Only reads.
pub(crate) fn saved_files(state_file: &Path) -> Vec<String> {
    saved(state_file)
        .into_values()
        .filter(|file| folders::inside(file))
        .collect()
}

/// The file of each document. The key is its host and its id. Only reads.
pub(crate) fn saved(state_file: &Path) -> BTreeMap<(String, String), String> {
    let rows: Vec<Row> = std::fs::read(record_file(state_file))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    rows.into_iter()
        .map(|row| ((row.host, row.document), row.file))
        .collect()
}

fn note_as(host: &str, document: &str, sha256: &str) -> arriving::Note {
    arriving::Note::Document {
        host: host.into(),
        document: document.into(),
        sha256: sha256.into(),
    }
}

fn write_new(f: &mut Fetcher<'_>, path: &Path, bytes: &[u8]) -> bool {
    use std::io::Write;
    PendingFile::new(path)
        .and_then(|mut pending| {
            pending.file().write_all(bytes)?;
            f.publish(vec![(pending, path.to_path_buf())])
        })
        .inspect_err(|e| {
            disk::report(e);
        })
        .is_ok()
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A message without an e-mail address, such as an account that is named by one.
fn private(text: &str) -> String {
    if text.contains('@') {
        "Onshape did not give this out.".into()
    } else {
        text.to_owned()
    }
}

fn gap(what: &str, why: &str) -> Value {
    json!({"what": what, "why": private(why)})
}

/// Whether an entry of the account's own list says enough to need no request for the document.
fn whole(answer: &Value) -> bool {
    answer["name"].is_string() && answer.get("createdAt").is_some() && answer.get("owner").is_some()
}

/// A person's name, and nothing else about them.
fn person(value: &Value) -> Option<Value> {
    let name = value["name"].as_str()?;
    (!name.contains('@')).then(|| name.into())
}

/// The names in a list of texts or of named entries.
fn names(value: &Value) -> Vec<Value> {
    let rows = value.as_array().into_iter().flatten();
    rows.filter_map(|row| row.as_str().or_else(|| row["name"].as_str()))
        .map(Value::from)
        .collect()
}

/// The fields of a row that are known to hold nothing private, when they are plain values.
fn allowed(row: &Value, keys: &[&str]) -> serde_json::Map<String, Value> {
    keys.iter()
        .filter_map(|&key| {
            let value = row.get(key)?;
            (value.is_string() || value.is_number() || value.is_boolean())
                .then(|| (key.to_owned(), value.clone()))
        })
        .collect()
}

/// Only known fields are taken from an answer, never e-mail addresses, tokens, or share lists.
fn about_of(answer: &Value) -> serde_json::Map<String, Value> {
    let mut about = serde_json::Map::new();
    about.insert("name".into(), answer["name"].clone());
    about.insert("description".into(), answer["description"].clone());
    about.insert("owner".into(), person(&answer["owner"]).unwrap_or_default());
    about.insert("created".into(), answer["createdAt"].clone());
    about.insert("changed".into(), answer["modifiedAt"].clone());
    for (key, from) in [("tags", "tags"), ("labels", "documentLabels")] {
        let names = names(&answer[from]);
        if !names.is_empty() {
            about.insert(key.into(), names.into());
        }
    }
    let mut more = allowed(
        answer,
        &["public", "trash", "documentType", "sizeBytes", "parentId"],
    );
    for key in ["createdBy", "modifiedBy"] {
        if let Some(name) = person(&answer[key]) {
            more.insert(key.into(), name);
        }
    }
    if !more.is_empty() {
        about.insert("onshape".into(), Value::Object(more));
    }
    about
}

/// The same fields, from a file of an earlier run.
fn kept(old: &Value) -> serde_json::Map<String, Value> {
    ABOUT
        .iter()
        .filter_map(|&key| Some((key.to_owned(), old.get(key)?.clone())))
        .collect()
}

/// None when the answer is not a list of versions that can be read whole.
fn versions_of(answer: &Value) -> Option<Value> {
    let rows = answer.as_array()?;
    let versions: Option<Vec<Value>> = rows
        .iter()
        .map(|row| {
            let id = row["id"].as_str()?;
            let name = row["name"].as_str()?;
            let mut version = json!({
                "id": id,
                "name": name,
                "description": row["description"],
                "created": row["createdAt"],
                "microversion": row["microversion"],
            });
            let mut more = allowed(row, &["modifiedAt", "parent"]);
            if let Some(name) = person(&row["creator"]) {
                more.insert("creator".into(), name);
            }
            if !more.is_empty() {
                version["onshape"] = Value::Object(more);
            }
            Some(version)
        })
        .collect();
    versions.map(Value::from)
}

/// Notes a document file that was written and not noted.
pub(crate) fn take_over(
    state_file: &Path,
    host: String,
    document: String,
    file: String,
    sha256: String,
) -> Result<(), String> {
    let path = record_file(state_file);
    let mut rows: Vec<Row> = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    rows.retain(|row| row.host != host || row.document != document);
    rows.push(Row {
        host,
        document,
        file,
        sha256,
    });
    resume::store(Some(&path), &rows)
}
