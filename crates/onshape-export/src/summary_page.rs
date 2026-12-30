//! The page in the output folder that lists what was exported: `index.html`. It is built from what
//! the run saw and from the progress file. Names are not in the progress file, so they are kept in a
//! list beside it, `<state>.names`. A page that cannot be written costs the export nothing.
use super::*;
use more_configurations::Offered;
use std::borrow::Cow;

/// In the first lines of every page written here. Only a page with it is ever replaced.
const MARKER: &str = "<!-- cad-lifeboat export overview -->";
/// How often the page is written while an export runs.
const EVERY: Duration = Duration::from_secs(600);
const STYLE: &str = include_str!("summary_page.css");
const SCRIPT: &str = include_str!("summary_page.js");

#[derive(Serialize, Deserialize, Default)]
struct Doc {
    host: String,
    id: String,
    name: String,
    /// Its tabs were listed at least once.
    #[serde(default)]
    listed: bool,
    #[serde(default)]
    failed: Option<String>,
    /// What failed is only the state of it that another design uses.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    use_failed: bool,
    /// Known only because another design uses it: the tabs that were listed are not all it has.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    only_used: bool,
    #[serde(default)]
    tabs: Vec<Tab>,
}

#[derive(Serialize, Deserialize, Default)]
struct Tab {
    /// The workspace or version in the link it was found through.
    at: String,
    element: String,
    /// Set for a workspace beside the default one: its id and its name.
    #[serde(default)]
    workspace: Option<String>,
    #[serde(default)]
    workspace_name: Option<String>,
    name: String,
    kind: String,
    /// The revision it was to be saved at.
    revision: String,
    /// A kind that is not saved, or saving it is turned off.
    #[serde(default)]
    left_out: bool,
    #[serde(default)]
    failed: Option<String>,
    /// Steps before the end mark and steps in all, when the STEP file holds the design only up to
    /// it.
    #[serde(default)]
    end_mark: Option<[usize; 2]>,
    /// What the saved history says about its configurations, and of which revision it is.
    #[serde(default)]
    configurations: Option<(String, Option<Offered>)>,
    /// No longer in the document. It is shown only while it has saved files.
    #[serde(default)]
    gone: bool,
    /// Saved because another design uses it, at the revision that is used.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    used: bool,
    /// Found through a link to a version or a revision, which never changes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    fixed: bool,
}

#[derive(Serialize)]
struct Row<'a> {
    /// Document, tab, kind, state, reason, size, date saved, and files.
    d: String,
    t: String,
    k: &'a str,
    s: &'static str,
    r: Option<Cow<'a, str>>,
    b: u64,
    m: String,
    f: Vec<FileLink>,
}

#[derive(Serialize)]
struct FileLink {
    /// Relative to the page. None for a file outside the output folder.
    h: Option<String>,
    n: String,
    /// The page to read a history, relative to this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    p: Option<String>,
    /// Of an earlier version of the tab.
    old: bool,
}

#[derive(Serialize)]
struct Page<'a> {
    written: String,
    documents: usize,
    files: usize,
    bytes: u64,
    /// What is said above the list, when the folder lacks configurations.
    note: String,
    #[serde(skip)]
    lacks: MoreConfigurations,
    rows: Vec<Row<'a>>,
    /// Documents that saved designs use and that the backup lacks.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    others: Vec<OtherRow>,
    /// Saved assemblies and Part Studios whose files do not say what they use.
    #[serde(skip_serializing_if = "is_zero")]
    unread: usize,
}

#[derive(Serialize)]
struct OtherRow {
    /// Its name, which can be empty.
    n: String,
    /// The backup has it only in part or at another revision.
    o: bool,
    /// Onshape did not let the account save it.
    a: bool,
    /// Where to open it in Onshape.
    u: Vec<String>,
    /// The designs that use it.
    d: Vec<DesignRow>,
}

#[derive(Serialize)]
struct DesignRow {
    /// Document, tab, and files.
    d: String,
    t: String,
    f: Vec<FileLink>,
}

#[derive(Default)]
pub(crate) struct Summaries {
    /// Where the names are kept. None without a progress file.
    path: Option<PathBuf>,
    /// The progress file: beside it is the list of the document files.
    state_file: Option<PathBuf>,
    docs: Vec<Doc>,
    documents: HashMap<[String; 2], usize>,
    tabs: HashMap<[String; 4], usize>,
    written: Option<Duration>,
    /// What saved files say about other documents.
    pub(crate) reader: linked::Reader,
    /// Documents that designs use and that Onshape did not give to this account in this run.
    no_access: HashSet<[String; 2]>,
    /// The same for single tabs, at one revision.
    refused: linked::Refused,
    /// The lists of parts this run knows, by host, document, tab, and revision. Without a progress
    /// file they are listed nowhere else.
    lists: HashMap<[String; 4], PathBuf>,
}

/// Where the names are kept, beside the progress file.
pub(crate) fn names_file(state_file: &Path) -> PathBuf {
    Beside::Names.path(state_file)
}

/// The names a page can have, in the order they are tried.
fn page_names() -> impl Iterator<Item = String> {
    ["index.html".to_owned(), "lifeboat-overview.html".to_owned()]
        .into_iter()
        .chain((2..20).map(|n| format!("lifeboat-overview ({n}).html")))
}

fn ours(path: &Path) -> bool {
    use std::io::Read;
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let mut start = Vec::new();
    let read = std::fs::File::open(path).and_then(|file| file.take(256).read_to_end(&mut start));
    read.is_ok()
        && start
            .windows(MARKER.len())
            .any(|window| window == MARKER.as_bytes())
}

/// The page in an output folder, when there is one.
pub fn find(out_dir: &Path) -> Option<PathBuf> {
    page_names()
        .map(|name| out_dir.join(name))
        .find(|path| ours(path))
}

/// What the address of a failed item holds: the host, the document, the `w` or `v` id, and the tab.
fn parts(address: &str) -> Option<(&str, &str, Option<&str>, Option<&str>)> {
    let (host, path) = address
        .strip_prefix("https://")?
        .split_once("/documents/")?;
    let mut pieces = path.split('/');
    let document = pieces.next().filter(|id| !id.is_empty())?;
    let (mut at, mut element) = (None, None);
    while let (Some(kind), Some(id)) = (pieces.next(), pieces.next()) {
        match kind {
            "e" => element = Some(id),
            _ => at = Some(id),
        }
    }
    Some((host, document, at, element))
}

impl Summaries {
    /// A missing or damaged list is an empty one: the names come again with the next listing.
    pub(crate) fn load(state_file: Option<&Path>) -> Self {
        let path = state_file.map(names_file);
        let docs: Vec<Doc> = path
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let mut summaries = Self {
            path,
            state_file: state_file.map(Path::to_path_buf),
            ..Self::default()
        };
        for doc in docs {
            let (place, key) = (summaries.docs.len(), [doc.host.clone(), doc.id.clone()]);
            for (n, tab) in doc.tabs.iter().enumerate() {
                let key = [&doc.host, &doc.id, &tab.at, &tab.element].map(String::clone);
                summaries.tabs.insert(key, n);
            }
            summaries.documents.insert(key, place);
            summaries.docs.push(doc);
        }
        summaries
    }

    /// Whether no names are known.
    pub(crate) fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    /// The place of a document. An empty name keeps the one that is known.
    pub(crate) fn document(&mut self, host: &str, id: &str, name: &str) -> usize {
        let next = self.docs.len();
        let place = *self
            .documents
            .entry([host.to_owned(), id.to_owned()])
            .or_insert(next);
        if place == next {
            self.docs.push(Doc {
                host: host.into(),
                id: id.into(),
                ..Doc::default()
            });
        }
        if !name.is_empty() {
            self.docs[place].name = name.into();
        }
        place
    }

    /// The tabs of a document, as they were just listed: those to save and those of other kinds.
    pub(crate) fn listed(
        &mut self,
        document: &Document,
        (tabs, left_out): &(Vec<Value>, Vec<Value>),
        opts: &Options,
    ) {
        let link = &document.link;
        let place = self.document(&link.host, &link.document_id, &document.name);
        let at = &link.workspace_or_version_id;
        let doc = &mut self.docs[place];
        doc.listed = true;
        doc.only_used = false;
        // What failed for another workspace of the document stays.
        if document.workspace.is_none() {
            doc.failed = None;
            doc.use_failed = false;
        }
        // A link to one tab says nothing about the others.
        if link.element_id.is_none() {
            for tab in &mut doc.tabs {
                if &tab.at == at {
                    tab.gone = true;
                }
            }
        }
        let all = tabs.iter().map(|tab| (tab, false));
        for (tab, other) in all.chain(left_out.iter().map(|tab| (tab, true))) {
            let element = tab["id"].as_str().unwrap_or("").to_owned();
            let is_drawing = drawing::is_drawing(tab);
            let kind = match tab["elementType"].as_str() {
                _ if is_drawing => "drawing".to_owned(),
                Some("PARTSTUDIO") => "part_studio".to_owned(),
                Some("ASSEMBLY") => "assembly".to_owned(),
                Some("BLOB") => "file".to_owned(),
                _ => files::tab_type(tab),
            };
            let entry = Tab {
                at: at.clone(),
                element: element.clone(),
                workspace: document.workspace.as_ref().map(|_| at.clone()),
                workspace_name: document.workspace.clone(),
                name: tab["name"].as_str().unwrap_or("Part Studio").to_owned(),
                kind,
                revision: document.mid.clone(),
                left_out: other
                    || (is_drawing && !opts.save_drawings)
                    || (tab["elementType"] == "ASSEMBLY" && !opts.save_step),
                failed: None,
                end_mark: None,
                configurations: None,
                gone: false,
                used: false,
                fixed: link.kind != "w",
            };
            let key = [
                link.host.clone(),
                link.document_id.clone(),
                at.clone(),
                element,
            ];
            let next = doc.tabs.len();
            let n = *self.tabs.entry(key).or_insert(next);
            if n == next {
                doc.tabs.push(entry);
            } else {
                // A failure stays until the tab is tried again: after an edit in the middle of a
                // run, a document is listed again.
                let failed = doc.tabs[n].failed.take();
                let end_mark = doc.tabs[n].end_mark.take();
                let configurations = doc.tabs[n].configurations.take();
                doc.tabs[n] = Tab {
                    failed,
                    end_mark,
                    configurations,
                    ..entry
                };
            }
        }
    }

    /// The tabs of a document that other designs use, at the revision they use. What failed for a
    /// document that is exported itself stays.
    pub(crate) fn listed_use(
        &mut self,
        document: &Document,
        tabs: &(Vec<Value>, Vec<Value>),
        opts: &Options,
    ) {
        let link = &document.link;
        let at = &link.workspace_or_version_id;
        let place = self.document(&link.host, &link.document_id, "");
        let doc = &mut self.docs[place];
        let only_used = doc.only_used || !doc.listed;
        let only_use = std::mem::take(&mut doc.use_failed);
        let failed = doc.failed.take().filter(|_| !only_use);
        // A link of the person's own can be to this very state.
        let own = doc.tabs.iter().filter(|tab| !tab.used && tab.at == *at);
        let own: HashSet<String> = own.map(|tab| tab.element.clone()).collect();
        self.listed(document, tabs, opts);
        self.docs[place].failed = failed;
        self.docs[place].only_used = only_used;
        for tab in &tabs.0 {
            let element = tab["id"].as_str().unwrap_or("");
            if own.contains(element) {
                continue;
            }
            if let Some(tab) = self.tab(&link.host, &link.document_id, at, element) {
                tab.used = true;
            }
        }
    }

    /// Onshape does not let this account save a document that designs use.
    pub(crate) fn no_access(&mut self, host: &str, id: &str) {
        self.no_access.insert([host, id].map(str::to_owned));
    }

    /// Whether the document failed for another reason than that a design uses it.
    pub(crate) fn failed_itself(&self, host: &str, id: &str) -> bool {
        let place = self.documents.get(&[host, id].map(str::to_owned));
        place.is_some_and(|&place| {
            let doc = &self.docs[place];
            doc.failed.is_some() && !doc.use_failed
        })
    }

    /// The failure that was just noted is only about the state that a design uses.
    pub(crate) fn use_failed(&mut self, host: &str, id: &str) {
        let place = self.document(host, id, "");
        self.docs[place].use_failed = true;
    }

    /// The saved list of parts of an assembly, which says what it uses.
    pub(crate) fn parts_list(&mut self, item: &Item, list: Option<&Path>) {
        let Some(list) = list else {
            return;
        };
        let link = &item.document.link;
        let element = item.tab["id"].as_str().unwrap_or("");
        let mid = &item.document.mid;
        let key = [link.host.as_str(), &link.document_id, element, mid];
        self.lists
            .insert(key.map(str::to_owned), list.to_path_buf());
    }

    /// Onshape does not let this account save one tab that a design uses. It then has a row only
    /// when its shape was saved before.
    pub(crate) fn not_given(&mut self, link: &Link, element: &str) {
        let at = &link.workspace_or_version_id;
        if let Some(tab) = self.tab(&link.host, &link.document_id, at, element) {
            tab.gone = true;
        }
        let key = [link.host.as_str(), &link.document_id, at, element];
        self.refused.insert(key.map(str::to_owned));
        self.no_access(&link.host, &link.document_id);
    }

    /// The name of a document, when it is known.
    pub(crate) fn name(&self, host: &str, id: &str) -> Option<String> {
        let place = *self.documents.get(&[host, id].map(str::to_owned))?;
        let name = &self.docs[place].name;
        (!name.is_empty()).then(|| name.clone())
    }

    fn tab(&mut self, host: &str, d: &str, at: &str, element: &str) -> Option<&mut Tab> {
        let place = *self.documents.get(&[host, d].map(str::to_owned))?;
        let n = *self.tabs.get(&[host, d, at, element].map(str::to_owned))?;
        self.docs[place].tabs.get_mut(n)
    }

    /// A tab is being saved at this revision: what went wrong before no longer counts.
    pub(crate) fn trying(&mut self, link: &Link, element: &str, revision: &str) {
        let at = &link.workspace_or_version_id;
        if let Some(tab) = self.tab(&link.host, &link.document_id, at, element) {
            tab.failed = None;
            tab.end_mark = None;
            tab.revision = revision.into();
        }
    }

    /// The tab was done at this revision, which may be newer than the listed one.
    pub(crate) fn done(&mut self, link: &Link, element: &str, revision: &str) {
        let at = &link.workspace_or_version_id;
        if let Some(tab) = self.tab(&link.host, &link.document_id, at, element) {
            tab.revision = revision.into();
        }
    }

    /// Takes over what was not saved, from the event that names it.
    pub(crate) fn note(&mut self, event: &Event) {
        if let Event::EndMark {
            link, step, steps, ..
        } = event
        {
            if let Some((host, id, Some(at), Some(element))) = parts(link) {
                if let Some(tab) = self.tab(host, id, at, element) {
                    tab.end_mark = Some([*step, *steps]);
                }
            }
            return;
        }
        let Event::FailedItem {
            document,
            reason,
            link,
            ..
        } = event
        else {
            return;
        };
        let Some((host, id, at, element)) = parts(link) else {
            return;
        };
        if let (Some(at), Some(element)) = (at, element) {
            if let Some(tab) = self.tab(host, id, at, element) {
                tab.failed = Some(reason.clone());
                return;
            }
        }
        let known = self.documents.contains_key(&[host, id].map(str::to_owned));
        // Without a name of its own, the event gives the address.
        let name = if known || document.starts_with("https://") {
            ""
        } else {
            document
        };
        let place = self.document(host, id, name);
        self.docs[place].failed = Some(reason.clone());
        self.docs[place].use_failed = false;
    }

    /// Whether ten minutes went by since the page was last written, or since the run began.
    pub(crate) fn due(&mut self, now: Duration) -> bool {
        let since = *self.written.get_or_insert(now);
        let due = now.saturating_sub(since) >= EVERY;
        if due {
            self.written = Some(now);
        }
        due
    }

    /// Reads how many configurations each saved Part Studio has, from its history. Each file is
    /// read once: what it says is kept with the names. What is left after the limit waits.
    pub(crate) fn look_at_configurations(&mut self, state: &resume::State, limit: Duration) {
        let started = std::time::Instant::now();
        let mut histories: HashMap<[&str; 4], &Path> = HashMap::new();
        for record in state.iter().filter(|r| old_histories::is_history(r)) {
            let key = [
                record.host.as_str(),
                &record.document,
                &record.element,
                &record.microversion,
            ];
            histories.insert(key, &record.path);
        }
        for doc in &mut self.docs {
            for tab in doc.tabs.iter_mut().filter(|t| t.kind == "part_studio") {
                let known = tab.configurations.as_ref();
                if known.is_some_and(|(revision, _)| *revision == tab.revision) {
                    continue;
                }
                let key = [doc.host.as_str(), &doc.id, &tab.element, &tab.revision];
                let Some(path) = histories.get(&key) else {
                    continue;
                };
                if started.elapsed() >= limit {
                    return;
                }
                let name = format!("partstudios/{}/configuration.json", tab.element);
                // A disk that does not answer now may do so the next time.
                // A damaged file is saved anew at the same revision.
                let Ok(answer) = bundle::read_member_checked(path, &name) else {
                    continue;
                };
                let offered = answer
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .and_then(|answer| configurations::offered(&answer));
                tab.configurations = Some((tab.revision.clone(), offered));
            }
        }
    }

    /// Writes the names and the page. Neither failing stops anything. Returns which
    /// configurations the folder lacks.
    pub(crate) fn write(
        &self,
        out_dir: &Path,
        state: &resume::State,
        shapes: &resume::Shapes,
        empties: &resume::Empties,
        now: SystemTime,
    ) -> Option<MoreConfigurations> {
        if !self.docs.is_empty() {
            let _ = resume::store(self.path.as_deref(), &self.docs);
        }
        let page = self.page(out_dir, state, shapes, empties, now);
        // An export that saved nothing yet leaves no page: what documents are is not enough.
        if !page
            .rows
            .iter()
            .any(|row| row.k != "document" && !row.f.is_empty())
        {
            return None;
        }
        let lacks = page.lacks.any().then(|| page.lacks.clone());
        let Ok(html) = render(&page) else {
            return lacks;
        };
        // An uploaded file is the person's, whatever it says.
        let uploaded: HashSet<&Path> = state
            .iter()
            .filter(|record| record.uploaded)
            .map(|record| record.path.as_path())
            .collect();
        let replaceable = |path: &Path| ours(path) && !uploaded.contains(path);
        let paths = || page_names().map(|name| out_dir.join(name));
        if let Some(path) = paths().find(|path| replaceable(path)) {
            let _ = atomic_write(&path, html.as_bytes());
        } else if let Some(path) = paths().find(|path| std::fs::symlink_metadata(path).is_err()) {
            let _ = write_new(&path, html.as_bytes());
        }
        lacks
    }

    /// The saved assemblies and Part Studios: each tab as it is now, or else as it was saved last.
    fn designs(&self, state: &resume::State) -> Vec<linked::Design> {
        let lists = self.state_file.as_deref().map(definitions::side_files);
        let lists: HashMap<[String; 4], PathBuf> = lists
            .into_iter()
            .flatten()
            .map(|file| {
                let key = [file.host, file.document, file.element, file.microversion];
                (key, file.path)
            })
            .chain(self.lists.clone())
            .collect();
        // A bundle says itself what it uses, and an assembly's list of parts does.
        let source = |record: &resume::HostedRecord| {
            let is = |wanted: &str| record.path.extension().is_some_and(|e| e == wanted);
            if record.uploaded || !record.path.is_file() {
                None
            } else if is("onshape-bundle") {
                Some(record.path.clone())
            } else if is("step") {
                let key = [
                    &record.host,
                    &record.document,
                    &record.element,
                    &record.microversion,
                ];
                lists.get(&key.map(String::clone)).cloned()
            } else {
                None
            }
        };
        let mut records: HashMap<[&str; 3], Vec<&resume::HostedRecord>> = HashMap::new();
        for record in state.iter() {
            let key = [
                record.host.as_str(),
                record.document.as_str(),
                record.element.as_str(),
            ];
            records.entry(key).or_default().push(record);
        }
        let mut designs = Vec::new();
        let mut sources = HashSet::new();
        let mut add = |record: &resume::HostedRecord, names: [String; 2]| {
            let Some(source) = source(record) else {
                return;
            };
            if !sources.insert(source.clone()) {
                return;
            }
            let step = record.step_path.iter().cloned();
            designs.push(linked::Design {
                host: record.host.clone(),
                document: record.document.clone(),
                element: record.element.clone(),
                names,
                source,
                files: std::iter::once(record.path.clone()).chain(step).collect(),
            });
        };
        for doc in &self.docs {
            for tab in &doc.tabs {
                let key = [doc.host.as_str(), doc.id.as_str(), tab.element.as_str()];
                let Some(all) = records.get(&key) else {
                    continue;
                };
                let now = |r: &&&resume::HostedRecord| r.microversion == tab.revision;
                let earlier = |r: &&&resume::HostedRecord| r.workspace == tab.workspace;
                let newest = all.iter().rev();
                let record = newest.clone().find(now);
                let record = record.or_else(|| newest.clone().find(earlier).filter(|_| !tab.used));
                if let Some(record) = record {
                    add(record, [doc.name.clone(), tab.name.clone()]);
                }
            }
        }
        // Files of earlier runs whose names were never kept here: named after the file.
        for (key, all) in &records {
            let known = [key[0], key[1]].map(str::to_owned);
            let place = self.documents.get(&known).copied();
            let doc = place.map(|place| &self.docs[place]);
            let listed = doc.is_some_and(|doc| doc.tabs.iter().any(|tab| tab.element == key[2]));
            if let Some(record) = all.last().filter(|_| !listed) {
                let stem = record.path.file_stem().unwrap_or_default();
                let name = doc.map(|doc| doc.name.clone()).unwrap_or_default();
                add(record, [name, stem.to_string_lossy().into_owned()]);
            }
        }
        designs
    }

    /// Tabs whose history Onshape refused, in this run or in an earlier one. Such a tab only stays
    /// for the shape that is saved: see [`Summaries::not_given`].
    fn refused(&self) -> linked::Refused {
        let mut refused = self.refused.clone();
        for doc in &self.docs {
            let given_up = doc.tabs.iter().filter(|tab| tab.used && tab.gone);
            refused.extend(given_up.map(|tab| {
                let key = [&doc.host, &doc.id, &tab.revision, &tab.element];
                key.map(String::clone)
            }));
        }
        refused
    }

    fn others(
        &self,
        designs: &[linked::Design],
        out_dir: &Path,
        local: &document_info::Local<'_>,
    ) -> (Vec<linked::Other>, usize) {
        let state_file = self.state_file.as_deref();
        linked::others(
            designs,
            &self.reader,
            local,
            out_dir,
            state_file,
            &self.refused(),
        )
    }

    /// How many designs use documents that the backup lacks. None when there are none. Only reads
    /// local files.
    pub(crate) fn linked(
        &self,
        out_dir: &Path,
        local: &document_info::Local<'_>,
    ) -> Option<linked::LinkedDocuments> {
        let (others, _) = self.others(&self.designs(local.state), out_dir, local);
        linked::count(&others)
    }

    /// Also how many designs have a file that cannot be read.
    fn other_rows(
        &self,
        out_dir: &Path,
        local: &document_info::Local<'_>,
        files: &mut Files<'_>,
    ) -> (Vec<OtherRow>, usize) {
        let designs = self.designs(local.state);
        let (others, unread) = self.others(&designs, out_dir, local);
        let mut rows: Vec<OtherRow> = others
            .into_iter()
            .map(|other| {
                let mut by: Vec<DesignRow> = other
                    .designs
                    .iter()
                    .map(|&n| {
                        let design = &designs[n];
                        let mut links = Vec::new();
                        for path in &design.files {
                            files.add(path, false, &mut links);
                        }
                        let [document, tab] = design.names.clone();
                        DesignRow {
                            d: document,
                            t: tab,
                            f: links,
                        }
                    })
                    .collect();
                by.sort_by(|a, b| (&a.d, &a.t).cmp(&(&b.d, &b.t)));
                let key = [other.host.clone(), other.id.clone()];
                OtherRow {
                    n: self.name(&other.host, &other.id).unwrap_or(other.name),
                    o: other.other_revision,
                    a: self.no_access.contains(&key),
                    u: other.links,
                    d: by,
                }
            })
            .collect();
        // Those with a name first.
        rows.sort_by(|a, b| (a.n.is_empty(), &a.n, &a.u).cmp(&(b.n.is_empty(), &b.n, &b.u)));
        (rows, unread)
    }

    fn page<'a>(
        &'a self,
        out_dir: &Path,
        state: &resume::State,
        shapes: &resume::Shapes,
        empties: &resume::Empties,
        now: SystemTime,
    ) -> Page<'a> {
        let mut records: HashMap<[&str; 3], Vec<&resume::HostedRecord>> = HashMap::new();
        for record in state.iter() {
            let key = [
                record.host.as_str(),
                &record.document,
                record.element.as_str(),
            ];
            records.entry(key).or_default().push(record);
        }
        let mut early: HashMap<[&str; 4], &resume::Shape> = HashMap::new();
        let mut early_of_tab: HashMap<[&str; 3], Vec<&resume::Shape>> = HashMap::new();
        for shape in shapes.rows() {
            let tab = [shape.host.as_str(), &shape.document, &shape.element];
            early_of_tab.entry(tab).or_default().push(shape);
            let key = [
                shape.host.as_str(),
                &shape.document,
                &shape.element,
                &shape.microversion,
            ];
            early.insert(key, shape);
        }
        // Lists of parts, other drawing formats, and other configurations. The key is the tab and
        // its revision.
        // Version files have rows of their own.
        let beside = self.state_file.as_deref().map(|state_file| {
            let lists = Beside::ALL.iter();
            lists
                .filter(|list| **list != Beside::Versions)
                .flat_map(|list| list.files(state_file))
                .collect::<Vec<_>>()
        });
        let mut beside = beside.unwrap_or_default();
        let csv = self.state_file.as_deref().map(parts::saved_files);
        let mut part_files = HashMap::new();
        for csv in csv.unwrap_or_default() {
            let mut path = out_dir.to_path_buf();
            path.extend(csv.file.split('/'));
            let Some((element, microversion)) = csv.assembly else {
                part_files.insert((csv.host, csv.document), path);
                continue;
            };
            beside.push(verify::SideFile {
                host: csv.host,
                document: csv.document,
                element,
                microversion,
                path,
                size: 0,
                uploaded: false,
            });
        }
        let mut more: HashMap<[&str; 4], Vec<&Path>> = HashMap::new();
        for file in &beside {
            let key = [
                file.host.as_str(),
                &file.document,
                &file.element,
                &file.microversion,
            ];
            more.entry(key).or_default().push(&file.path);
        }
        let mut files = Files {
            out_dir,
            seen: HashMap::new(),
        };
        let mut used: HashSet<&Path> = HashSet::new();
        let details = self.state_file.as_deref().map(document_info::saved);
        let details = details.unwrap_or_default();
        let versions = self
            .state_file
            .as_deref()
            .map(named_versions::saved_versions);
        let versions = versions.unwrap_or_default();
        let configured = self.state_file.as_deref().map(configurations::offered_tabs);
        let configured = configured.unwrap_or_default();
        let mut lacks = MoreConfigurations::default();
        let mut counted = HashSet::new();
        let mut rows = Vec::new();
        let mut documents = 0;
        let mut unread = 0;
        for doc in &self.docs {
            let name = if doc.name.is_empty() {
                format!("Document {}", doc.id)
            } else {
                doc.name.clone()
            };
            let before = rows.len();
            for tab in &doc.tabs {
                let key = [doc.host.as_str(), &doc.id, tab.element.as_str()];
                let all = records.get(&key).map(Vec::as_slice).unwrap_or_default();
                let now_saved = |r: &resume::HostedRecord| r.microversion == tab.revision;
                // The newest first: the progress file is in the order of saving.
                let current = all.iter().rev().filter(|r| now_saved(r));
                let older = all
                    .iter()
                    .rev()
                    .filter(|r| !now_saved(r) && r.workspace == tab.workspace && !tab.used);
                let mut links = Vec::new();
                let (mut bytes, mut date) = (0, String::new());
                let (mut newest, mut earlier) = (false, false);
                let (mut unchecked, mut checked) = (false, false);
                for (record, old) in current.map(|r| (r, false)).chain(older.map(|r| (r, true))) {
                    used.insert(&record.path);
                    // It can lack the shape after its last step: see `old_histories`.
                    if !old && old_histories::is_history(record) {
                        checked |= record.end_known();
                        unchecked |= !record.end_known();
                    }
                    for path in std::iter::once(&record.path).chain(&record.step_path) {
                        if let Some(found) = files.add(path, old, &mut links) {
                            bytes += found.0;
                            date = date.max(found.1);
                            newest |= !old;
                            earlier |= old;
                        }
                    }
                    let key = [
                        doc.host.as_str(),
                        &doc.id,
                        tab.element.as_str(),
                        &record.microversion,
                    ];
                    for path in more.get(&key).into_iter().flatten() {
                        if let Some(found) = files.add(path, old, &mut links) {
                            bytes += found.0;
                            date = date.max(found.1);
                        }
                    }
                }
                let shape = early.get(&[
                    doc.host.as_str(),
                    &doc.id,
                    tab.element.as_str(),
                    &tab.revision,
                ]);
                let mut shape_only = false;
                if !newest {
                    if let Some(step) = shape.and_then(|shape| shape.step.as_ref()) {
                        used.insert(&step.path);
                        if let Some(found) = files.add(&step.path, false, &mut links) {
                            bytes += found.0;
                            date = date.max(found.1);
                            shape_only = true;
                        }
                    }
                }
                // A tab that changed before its history was saved: the shape of that revision,
                // and the files beside it, have no record.
                for shape in early_of_tab.get(&key).into_iter().flatten() {
                    if all.iter().any(|r| r.microversion == shape.microversion) {
                        continue;
                    }
                    let Some(step) = shape.step.as_ref() else {
                        continue;
                    };
                    let old = shape.microversion != tab.revision;
                    // An earlier one is shown once, however many workspaces have the tab.
                    if old {
                        if tab.used || !used.insert(&step.path) {
                            continue;
                        }
                        if let Some(found) = files.add(&step.path, true, &mut links) {
                            bytes += found.0;
                            date = date.max(found.1);
                            earlier = true;
                        }
                    }
                    let at = [
                        doc.host.as_str(),
                        &doc.id,
                        tab.element.as_str(),
                        &shape.microversion,
                    ];
                    for path in more.get(&at).into_iter().flatten() {
                        if let Some(found) = files.add(path, old, &mut links) {
                            bytes += found.0;
                            date = date.max(found.1);
                        }
                    }
                }
                // With every configuration asked for, the list of them says more than the history.
                let asked = [&doc.host, &doc.id, &tab.element, &tab.revision].map(String::clone);
                let offered = configured.get(&asked).copied().or_else(|| {
                    let (revision, offered) = tab.configurations.as_ref()?;
                    offered.filter(|_| *revision == tab.revision)
                });
                let shaped = matches!(tab.kind.as_str(), "part_studio" | "assembly");
                // Two workspaces can hold the same revision, and then the same files.
                if shaped
                    && !tab.left_out
                    && (newest || shape_only || earlier)
                    && counted.insert(asked)
                {
                    lacks.add(offered.filter(|_| newest || shape_only));
                }
                let not_all = offered.filter(|_| newest).and_then(|o| o.text());
                let status = if tab.left_out {
                    "not_saved"
                } else if tab.failed.is_some() {
                    "failed"
                } else if newest && tab.end_mark.is_some() {
                    "end_mark"
                } else if newest && unchecked && !checked {
                    "unchecked"
                } else if not_all.is_some() {
                    "configurations"
                } else if newest {
                    "complete"
                } else if empties.contains(&doc.host, &doc.id, &tab.element, &tab.revision) {
                    "empty"
                } else if shape_only {
                    "shape"
                } else if earlier {
                    "older"
                } else {
                    "waiting"
                };
                if tab.gone && links.is_empty() {
                    continue;
                }
                // A list of parts and a history say what a design uses; a shape does not.
                let of_tab = [&doc.host, &doc.id, &tab.element, &tab.revision];
                let listed = || {
                    let is_list = |path: &&Path| path.to_string_lossy().ends_with(".assembly.json");
                    let noted = more.get(&of_tab.map(String::as_str));
                    noted.is_some_and(|paths| paths.iter().any(is_list))
                        || self.lists.contains_key(&of_tab.map(String::clone))
                };
                let unknown = shape_only || tab.kind == "assembly" && newest && !listed();
                unread += usize::from(unknown);
                let tab_name = match &tab.workspace_name {
                    Some(workspace) => format!("{} (workspace {workspace})", tab.name),
                    None if tab.used => format!("{} (as used in another design)", tab.name),
                    None => tab.name.clone(),
                };
                rows.push(Row {
                    d: name.clone(),
                    t: tab_name,
                    k: &tab.kind,
                    s: status,
                    r: match (&tab.failed, tab.end_mark) {
                        (Some(reason), _) => Some(reason.into()),
                        (None, Some([step, steps])) if newest => {
                            let mark = if unchecked && !checked {
                                crate::unchecked_end_mark_text(step, steps)
                            } else {
                                crate::end_mark_text(step, steps, tab.fixed)
                            };
                            Some(match &not_all {
                                Some(not_all) => format!("{mark} {not_all}").into(),
                                None => mark.into(),
                            })
                        }
                        (None, _) if !tab.left_out => not_all.map(Cow::from),
                        _ => None,
                    },
                    b: bytes,
                    m: date,
                    f: links,
                });
            }
            // The document itself: not listed, without tabs, or a part of it could not be listed.
            // One that is here only for a design is named with the other documents.
            let only_used = doc.only_used || doc.tabs.iter().any(|tab| tab.used);
            if doc.failed.is_some() || rows.len() == before && !only_used {
                let status = match (&doc.failed, doc.listed) {
                    (Some(_), _) => "failed",
                    (None, true) => "none",
                    (None, false) => "waiting",
                };
                rows.push(Row {
                    d: name.clone(),
                    t: String::new(),
                    k: "",
                    s: status,
                    r: doc.failed.as_deref().map(Cow::from),
                    b: 0,
                    m: String::new(),
                    f: Vec::new(),
                });
            }
            // The files of each saved version. Some are named after another tab or version.
            let own = versions
                .iter()
                .filter(|v| v.host == doc.host && v.document == doc.id);
            for version in own {
                let mut links = Vec::new();
                let (mut bytes, mut date) = (0, String::new());
                for (tab, path) in &version.files {
                    if let Some(found) = files.add(path, false, &mut links) {
                        bytes += found.0;
                        date = date.max(found.1);
                        if let Some(link) = links.last_mut() {
                            link.n = format!("{tab}: {}", link.n);
                        }
                    }
                }
                rows.push(Row {
                    d: name.clone(),
                    t: format!("Version {}", version.name),
                    k: "version",
                    s: if version.complete {
                        "complete"
                    } else {
                        "waiting"
                    },
                    r: None,
                    b: bytes,
                    m: date,
                    f: links,
                });
            }
            // The list of all parts of the document.
            if let Some(path) = part_files.get(&(doc.host.clone(), doc.id.clone())) {
                let mut links = Vec::new();
                if let Some((bytes, date)) = files.add(path, false, &mut links) {
                    rows.push(Row {
                        d: name.clone(),
                        t: "Part properties".into(),
                        k: "document",
                        s: "complete",
                        r: None,
                        b: bytes,
                        m: date,
                        f: links,
                    });
                }
            }
            // The file that says what the document is.
            if let Some(file) = details.get(&(doc.host.clone(), doc.id.clone())) {
                let mut path = out_dir.to_path_buf();
                path.extend(file.split('/'));
                let mut links = Vec::new();
                if let Some((bytes, date)) = files.add(&path, false, &mut links) {
                    rows.push(Row {
                        d: name,
                        t: "Document details".into(),
                        k: "document",
                        s: "complete",
                        r: None,
                        b: bytes,
                        m: date,
                        f: links,
                    });
                }
            }
            documents += 1;
        }
        // Files of earlier runs whose names were never kept here: named after the file.
        let mut unnamed = HashSet::new();
        for record in state.iter() {
            if used.contains(record.path.as_path()) {
                continue;
            }
            let mut links = Vec::new();
            let (mut bytes, mut date) = (0, String::new());
            for path in std::iter::once(&record.path).chain(&record.step_path) {
                used.insert(path);
                if let Some(found) = files.add(path, false, &mut links) {
                    bytes += found.0;
                    date = date.max(found.1);
                }
            }
            if links.is_empty() {
                continue;
            }
            if old_histories::is_history(record) {
                lacks.add(None);
            }
            let key = [record.host.clone(), record.document.clone()];
            let name = match self.documents.get(&key) {
                Some(&place) if !self.docs[place].name.is_empty() => self.docs[place].name.clone(),
                _ => format!("Document {}", record.document),
            };
            if !self.documents.contains_key(&key) && unnamed.insert(key) {
                documents += 1;
            }
            let stem = record.path.file_stem().unwrap_or_default();
            rows.push(Row {
                d: name,
                t: stem.to_string_lossy().into_owned(),
                k: "",
                s: "complete",
                r: None,
                b: bytes,
                m: date,
                f: links,
            });
        }
        let local = document_info::Local {
            state,
            shapes,
            empties,
        };
        let (others, not_read) = self.other_rows(out_dir, &local, &mut files);
        let sizes = files.seen.values().flatten();
        Page {
            written: time::iso(now),
            documents,
            files: sizes.clone().count(),
            bytes: sizes.map(|found| found.0).sum(),
            note: more_configurations_text(&lacks),
            lacks,
            rows,
            others,
            unread: unread + not_read,
        }
    }
}

/// The saved files looked at, each once: size and date, or None when it is not there.
struct Files<'a> {
    out_dir: &'a Path,
    seen: HashMap<PathBuf, Option<(u64, String)>>,
}

impl Files<'_> {
    fn add(&mut self, path: &Path, old: bool, links: &mut Vec<FileLink>) -> Option<(u64, String)> {
        let found = self
            .seen
            .entry(path.to_path_buf())
            .or_insert_with(|| {
                let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
                let date = meta.modified().map(time::iso).unwrap_or_default();
                Some((meta.len(), date.chars().take(10).collect()))
            })
            .clone()?;
        let page = history_page::is_history(path).then(|| history_page::beside(path));
        let page = page.filter(|page| history_page::readable(page));
        let link = FileLink {
            h: relative(self.out_dir, path),
            p: page.and_then(|page| relative(self.out_dir, &page)),
            n: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            old,
        };
        // An assembly's record names its STEP file, which can be named twice.
        if links
            .iter()
            .any(|other| other.h == link.h && other.n == link.n)
        {
            return None;
        }
        links.push(link);
        Some(found)
    }
}

/// The address of a file as seen from the page. It starts with "./", so that no name can be read as
/// anything but a file beside the page.
fn relative(out_dir: &Path, path: &Path) -> Option<String> {
    let mut address = String::from(".");
    // Both in the same form: see `below_folder`.
    let path = output_folder(path).ok()?;
    for part in path
        .strip_prefix(output_folder(out_dir).ok()?)
        .ok()?
        .components()
    {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::Normal(name) => {
                address.push('/');
                for byte in name.to_string_lossy().bytes() {
                    if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                        address.push(char::from(byte));
                    } else {
                        address.push_str(&format!("%{byte:02X}"));
                    }
                }
            }
            _ => return None,
        }
    }
    Some(address)
}

fn write_new(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut pending = PendingFile::new(path)?;
    pending.file().write_all(data)?;
    pending.commit_new(path)
}

fn render(page: &Page<'_>) -> serde_json::Result<String> {
    // Inside a script element, only "<" can end it. The others are escaped for good measure.
    let data = serde_json::to_string(page)?
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    Ok([
        "<!DOCTYPE html>\n",
        MARKER,
        HEAD,
        STYLE,
        BODY,
        &data,
        "</script>\n<script>\n",
        SCRIPT,
        "</script>\n</body>\n</html>\n",
    ]
    .concat())
}

const HEAD: &str = r#"
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>Export overview</title>
<style>
"#;

const BODY: &str = r#"</style>
</head>
<body>
<main>
<h1>Export overview</h1>
<p id="totals"></p>
<p id="note"></p>
<details>
<summary>What are these files, and how do I open them?</summary>
<ul>
<li><b>.step</b> is the shape of a part or an assembly. Most 3D design programs open it. Use Open or Import there.</li>
<li><b>(…).step</b>, with names in parentheses, is the shape of one configuration of a part or an assembly.</li>
<li><b>.x_t</b> is the same shape as Parasolid, the form Onshape keeps it in. Many 3D design programs open it.</li>
<li><b>.onshape-bundle</b> is the history of one Part Studio: its features and their data. It is a ZIP file, so a copy renamed to .zip can be looked into. No program rebuilds the model from it by itself.</li>
<li><b>.history.html</b> is that history as a page to read: each feature with the values as they were typed. “Read the history” beside the file opens it. It is no CAD file.</li>
<li><b>.pdf</b> is a drawing. A web browser or any PDF reader opens it.</li>
<li><b>.assembly.json</b> lists the parts of an assembly, where they are, and how they are joined. A text editor opens it.</li>
<li><b>.csv</b> is a table of parts: <b>parts.csv</b> lists the properties of all parts of a document, and <b>.bom.csv</b> is the parts list of an assembly. A spreadsheet program opens it.</li>
<li><b>.dwg</b> and <b>.dxf</b> are drawings for working on further. Most 2D design programs open them. Some come in a ZIP file.</li>
<li><b>.fs</b> is the code of a Feature Studio. A text editor opens it.</li>
<li><b>.variables.json</b> lists the variables of a Variable Studio. A text editor opens it.</li>
<li><b>document.json</b> says what a document is: its name, versions, tabs, and more. A text editor opens it.</li>
<li>Other files are the ones you uploaded. They open with the program you made them for.</li>
</ul>
</details>
<noscript><p>The list needs JavaScript. All saved files are in the same folder as this page, or in folders inside it.</p></noscript>
<div id="others"></div>
<form id="tools" role="search">
<label>Search <input id="search" type="search" autocomplete="off"></label>
<label>Show <select id="filter"><option value="">Everything</option></select></label>
</form>
<p id="count" role="status" aria-live="polite"></p>
<table>
<caption class="hidden">Documents and their tabs</caption>
<thead><tr id="columns"></tr></thead>
<tbody id="rows"></tbody>
</table>
<nav aria-label="Pages">
<button id="previous" type="button">Previous</button>
<button id="next" type="button">Next</button>
</nav>
</main>
<script id="data" type="application/json">
"#;

#[cfg(test)]
#[path = "summary_page_tests.rs"]
mod tests;
