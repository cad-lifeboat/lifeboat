//! Parts from other documents. A saved assembly or Part Studio can use tabs of documents that are
//! not in the backup, or that it has only in part or at another revision. What is used is read from
//! the saved files, so saying it asks Onshape for nothing. With [`Options::linked_documents`], the
//! export also saves exactly those tabs, at the revision that is used, and what they use in turn.
use super::*;
use resume::SavedRecords;
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
};

/// How many documents away from the person's own ones a document may be.
pub(crate) const MAX_DEPTH: usize = 5;
/// How many other documents one export saves tabs of.
pub(crate) const MAX_DOCUMENTS: usize = 200;

/// The state of a document that a design uses.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum At {
    /// A revision of the document (Onshape's microversion).
    Revision(String),
    /// A named version, by its id.
    Version(String),
    /// The saved file does not say.
    Unknown,
}

/// One tab of another document that a design uses.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Reference {
    pub document: String,
    pub element: String,
    pub at: At,
    /// With a revision: the version that is this revision, when the saved file names it.
    pub version: Option<String>,
}

/// An id becomes part of an address, so nothing else is taken for one.
fn is_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The other documents in an `.assembly.json` file. Each instance names its document, tab, and
/// revision: see `definitions::add_saved_files`.
fn of_assembly(file: &Value) -> BTreeSet<Reference> {
    let own = file["document"]["id"].as_str().unwrap_or("");
    let definition = &file["definition"];
    let subassemblies = definition["subAssemblies"].as_array();
    std::iter::once(&definition["rootAssembly"])
        .chain(subassemblies.into_iter().flatten())
        .filter_map(|assembly| assembly["instances"].as_array())
        .flatten()
        .filter_map(|instance| {
            let id = |key: &str| instance[key].as_str().filter(|id| is_id(id));
            let document = id("documentId").filter(|id| *id != own)?;
            Some(Reference {
                document: document.to_owned(),
                element: id("elementId")?.to_owned(),
                at: id("documentMicroversion")
                    .map_or(At::Unknown, |mid| At::Revision(mid.to_owned())),
                version: id("documentVersion").map(str::to_owned),
            })
        })
        .collect()
}

/// The other documents in the feature list of a Part Studio of the document `own`. A list that
/// `stands_alone` refers to nothing outside its tab; that is the one rule about this.
fn of_history(answer: &Value, own: &str) -> BTreeSet<Reference> {
    let mut found = BTreeSet::new();
    if history_savings::stands_alone(answer) {
        return found;
    }
    in_namespaces(answer, &mut found);
    for import in answer["imports"].as_array().into_iter().flatten() {
        found.extend(import["path"].as_str().and_then(in_path));
    }
    found.retain(|reference| reference.document != own);
    found
}

fn in_namespaces(value: &Value, found: &mut BTreeSet<Reference>) {
    match value {
        Value::Array(items) => items.iter().for_each(|item| in_namespaces(item, found)),
        Value::Object(map) => {
            for (key, value) in map {
                match value.as_str() {
                    Some(text) if key == "namespace" => found.extend(in_namespace(text)),
                    _ => in_namespaces(value, found),
                }
            }
        }
        _ => {}
    }
}

/// `d<document>::v<version>::e<tab>::m<revision>`. Without a document it is a tab of the same one.
/// The revision at its end is that of the tab, which says nothing about the document's.
fn in_namespace(text: &str) -> Option<Reference> {
    let part = |letter: char| {
        text.split("::")
            .find_map(|part| part.strip_prefix(letter).filter(|id| is_id(id)))
            .map(str::to_owned)
    };
    Some(Reference {
        document: part('d')?,
        element: part('e')?,
        at: part('v').map_or(At::Unknown, At::Version),
        version: None,
    })
}

/// `<document>/<version>/<tab>`, as FeatureScript names a Feature Studio of another document.
fn in_path(path: &str) -> Option<Reference> {
    let hex = |id: &&str| id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit());
    let ids: Vec<&str> = path.split('/').filter(hex).collect();
    match ids[..] {
        [document, version, element] if path.split('/').count() == 3 => Some(Reference {
            document: document.to_owned(),
            element: element.to_owned(),
            at: At::Version(version.to_owned()),
            version: None,
        }),
        _ => None,
    }
}

/// Reads what saved files use, each file once in a run. The key is the file, and the first value
/// its size when it was read.
#[derive(Default)]
pub(crate) struct Reader(RefCell<HashMap<PathBuf, (u64, BTreeSet<Reference>)>>);

impl Reader {
    /// What the saved file of the tab `element` of the document `own` uses: an `.assembly.json`
    /// file, or a bundle. A file that cannot be read now, such as one on a disk that is away, still
    /// uses what it said before. None: it is not known, which is not the same as nothing.
    pub(crate) fn uses(
        &self,
        path: &Path,
        own: &str,
        element: &str,
    ) -> Option<BTreeSet<Reference>> {
        let size = std::fs::metadata(path).ok().map(|meta| meta.len());
        let known = self.0.borrow().get(path).cloned();
        if let Some((_, uses)) = known.as_ref().filter(|(read, _)| size == Some(*read)) {
            return Some(uses.clone());
        }
        let found = size.and_then(|size| Some((size, read(path, own, element)?)));
        if let Some(found) = &found {
            let mut read = self.0.borrow_mut();
            read.insert(path.to_path_buf(), found.clone());
        }
        found.or(known).map(|(_, uses)| uses)
    }
}

/// None when the file cannot be read, or is damaged.
fn read(path: &Path, own: &str, element: &str) -> Option<BTreeSet<Reference>> {
    if path
        .extension()
        .is_some_and(|extension| extension == "json")
    {
        let bytes = std::fs::read(path).ok()?;
        return Some(of_assembly(&serde_json::from_slice(&bytes).ok()?));
    }
    let member = format!("partstudios/{element}/features.json");
    match bundle::read_member_checked(path, &member) {
        Ok(Some(bytes)) => Some(of_history(&serde_json::from_slice(&bytes).ok()?, own)),
        // Every history has this list. Without it the file does not say what is used.
        Ok(None) | Err(_) => None,
    }
}

/// The tabs of a document at one revision. That never changes, so they are asked for once.
#[derive(Clone, Serialize, Deserialize)]
struct Row {
    host: String,
    document: String,
    revision: String,
    /// The ids of named versions that are this revision.
    #[serde(default)]
    versions: Vec<String>,
    name: String,
    tabs: Vec<Value>,
}

fn load(state_file: Option<&Path>) -> Vec<Row> {
    state_file
        .and_then(|state_file| std::fs::read(Beside::Linked.path(state_file)).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// A saved assembly or Part Studio, and the file that says what it uses.
pub(crate) struct Design {
    pub host: String,
    pub document: String,
    pub element: String,
    /// The names of its document and of the tab.
    pub names: [String; 2],
    pub source: PathBuf,
    /// Its saved files, for the links of the page.
    pub files: Vec<PathBuf>,
}

/// A document that designs use, and that the backup does not have at the revision they use.
pub(crate) struct Other {
    pub host: String,
    pub id: String,
    /// Empty when no saved file gives it.
    pub name: String,
    /// The backup has this document only in part or at another revision.
    pub other_revision: bool,
    /// Where to open it in Onshape, one address for each state that is used.
    pub links: Vec<String>,
    /// Places in the list of designs.
    pub designs: BTreeSet<usize>,
}

/// How many designs use documents that the backup lacks. Never a failure.
#[derive(Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkedDocuments {
    /// Saved assemblies and Part Studios that use any of these documents.
    pub designs: usize,
    /// Documents that are not in the backup at all.
    pub documents: usize,
    /// Documents that the backup has only in part or at another revision than the one used.
    pub other_revision: usize,
}

/// "3 designs use parts from 2 documents that aren't in this backup".
pub fn linked_documents_text(linked: &LinkedDocuments) -> String {
    let LinkedDocuments {
        designs,
        documents,
        other_revision,
    } = *linked;
    let (what, use_) = if designs == 1 {
        ("design", "uses")
    } else {
        ("designs", "use")
    };
    let start = format!("{designs} {what} {use_} parts from");
    let missing = match documents {
        1 => "1 document that isn't in this backup".to_owned(),
        n => format!("{n} documents that aren't in this backup"),
    };
    match (documents, other_revision) {
        (_, 0) => format!("{start} {missing}"),
        (0, n) => {
            let word = if n == 1 { "document" } else { "documents" };
            format!("{start} {n} {word} that this backup has only in part or at another revision")
        }
        (_, n) => {
            format!(
                "{start} {missing}, and from {n} that it has only in part or at another revision"
            )
        }
    }
}

pub(crate) fn count(others: &[Other]) -> Option<LinkedDocuments> {
    let designs: BTreeSet<usize> = others.iter().flat_map(|o| o.designs.clone()).collect();
    let other_revision = others.iter().filter(|other| other.other_revision).count();
    (!others.is_empty()).then_some(LinkedDocuments {
        designs: designs.len(),
        documents: others.len() - other_revision,
        other_revision,
    })
}

/// The versions of a document: the id of each, and its revision.
type VersionIds = Vec<[String; 2]>;

/// What the backup has, and what its lists say about versions.
struct Backup<'a> {
    local: &'a document_info::Local<'a>,
    out_dir: &'a Path,
    rows: Vec<Row>,
    versions: Vec<named_versions::SavedVersion>,
    /// The document files. The key is a host and a document.
    details: BTreeMap<(String, String), String>,
    /// Version and revision ids from those files, once they were read.
    listed: RefCell<HashMap<(String, String), VersionIds>>,
    documents: HashSet<(&'a str, &'a str)>,
    /// Tabs whose shape or history Onshape refused in this run: see [`Refused`].
    refused: &'a Refused,
}

impl<'a> Backup<'a> {
    fn open(
        local: &'a document_info::Local<'a>,
        out_dir: &'a Path,
        state_file: Option<&Path>,
        refused: &'a Refused,
    ) -> Self {
        let saved = local
            .state
            .iter()
            .map(|r| (r.host.as_str(), r.document.as_str()));
        let shapes = local.shapes.rows().iter();
        let shapes = shapes.map(|s| (s.host.as_str(), s.document.as_str()));
        Self {
            documents: saved.chain(shapes).collect(),
            local,
            out_dir,
            rows: load(state_file),
            versions: state_file
                .map(named_versions::saved_versions)
                .unwrap_or_default(),
            details: state_file.map(document_info::saved).unwrap_or_default(),
            listed: RefCell::default(),
            refused,
        }
    }

    /// The revision of a version. None when nothing saved gives it.
    fn revision_of(&self, host: &str, document: &str, version: &str) -> Option<String> {
        let row = self.rows.iter().find(|row| {
            row.host == host
                && row.document == document
                && row.versions.iter().any(|id| id == version)
        });
        if let Some(row) = row {
            return Some(row.revision.clone());
        }
        let saved = self
            .versions
            .iter()
            .find(|v| v.host == host && v.document == document && v.id == version);
        if let Some(saved) = saved {
            return Some(saved.microversion.clone());
        }
        let key = (host.to_owned(), document.to_owned());
        let mut listed = self.listed.borrow_mut();
        let known = listed
            .entry(key.clone())
            .or_insert_with(|| self.listed_versions(&key));
        let known = known.iter().find(|known| known[0] == version)?;
        Some(known[1].clone())
    }

    /// The versions in the document file: see `document_info`.
    fn listed_versions(&self, key: &(String, String)) -> Vec<[String; 2]> {
        let read = || -> Option<Value> {
            let file = self.details.get(key).filter(|file| folders::inside(file))?;
            let mut path = self.out_dir.to_path_buf();
            path.extend(file.split('/'));
            serde_json::from_slice(&std::fs::read(path).ok()?).ok()
        };
        let details = read().unwrap_or_default();
        let versions = details["versions"].as_array();
        versions
            .into_iter()
            .flatten()
            .filter_map(|version| {
                let text = |key: &str| version[key].as_str().map(str::to_owned);
                Some([text("id")?, text("microversion")?])
            })
            .collect()
    }

    /// Whether the tab is saved at the state that is used.
    fn has(&self, host: &str, reference: &Reference) -> bool {
        let (document, element) = (&reference.document, &reference.element);
        let (revision, version) = match &reference.at {
            At::Revision(revision) => (Some(revision.clone()), None),
            At::Version(version) => (self.revision_of(host, document, version), Some(version)),
            // Nothing says that it is another state.
            At::Unknown => {
                return self.local.state.iter().any(|r| {
                    r.host == host
                        && r.document == *document
                        && r.element == *element
                        && r.path.is_file()
                });
            }
        };
        let local = self.local;
        let current = revision.as_ref().is_some_and(|revision| {
            let records = local.state.matching(host, document, element, revision);
            // A shape whose history still comes counts. One whose history was refused lacks it.
            let shape = || {
                let tab = [host, document, revision, element].map(str::to_owned);
                !self.refused.contains(&tab)
                    && local
                        .shapes
                        .get(host, document, element, revision)
                        .is_some()
            };
            records.iter().any(|record| record.path.is_file())
                || shape()
                || local.empties.contains(host, document, element, revision)
        });
        current
            || self.versions.iter().any(|saved| {
                saved.host == host
                    && saved.document == *document
                    && (Some(&saved.microversion) == revision.as_ref()
                        || Some(&saved.id) == version)
                    && saved.elements.contains(element)
            })
    }

    fn has_document(&self, host: &str, document: &str) -> bool {
        self.documents.contains(&(host, document))
            || self
                .versions
                .iter()
                .any(|v| v.host == host && v.document == document)
    }
}

/// Tabs that Onshape did not let this account save: host, document, revision, and tab.
pub(crate) type Refused = HashSet<[String; 4]>;

/// Where to open a document in Onshape, at the state that is used.
fn address_of(host: &str, reference: &Reference) -> String {
    let Reference {
        document,
        element,
        at,
        version,
    } = reference;
    match at {
        // This address can also be pasted into the app: it can make files of a version.
        At::Revision(_) if version.is_some() => {
            let id = version.as_deref().unwrap_or_default();
            format!("https://{host}/documents/{document}/v/{id}/e/{element}")
        }
        At::Revision(id) => format!("https://{host}/documents/{document}/m/{id}/e/{element}"),
        At::Version(id) => format!("https://{host}/documents/{document}/v/{id}/e/{element}"),
        At::Unknown => format!("https://{host}/documents/{document}"),
    }
}

/// The documents that these designs use and that the backup lacks at that state, by name, and how
/// many of the designs could not be read. Only reads local files.
pub(crate) fn others(
    designs: &[Design],
    reader: &Reader,
    local: &document_info::Local<'_>,
    out_dir: &Path,
    state_file: Option<&Path>,
    refused: &Refused,
) -> (Vec<Other>, usize) {
    let mut unread = 0;
    let mut used: BTreeMap<(&str, Reference), BTreeSet<usize>> = BTreeMap::new();
    for (n, design) in designs.iter().enumerate() {
        let Some(uses) = reader.uses(&design.source, &design.document, &design.element) else {
            unread += 1;
            continue;
        };
        for reference in uses {
            let key = (design.host.as_str(), reference);
            used.entry(key).or_default().insert(n);
        }
    }
    if used.is_empty() {
        return (Vec::new(), unread);
    }
    let backup = Backup::open(local, out_dir, state_file, refused);
    let mut others: BTreeMap<(&str, String), (Other, BTreeSet<At>)> = BTreeMap::new();
    for ((host, reference), by) in used {
        if backup.has(host, &reference) {
            continue;
        }
        let row = backup
            .rows
            .iter()
            .find(|row| row.host == host && row.document == reference.document);
        let (other, states) = others
            .entry((host, reference.document.clone()))
            .or_insert_with(|| {
                let other = Other {
                    host: host.to_owned(),
                    id: reference.document.clone(),
                    name: row.map(|row| row.name.clone()).unwrap_or_default(),
                    other_revision: backup.has_document(host, &reference.document),
                    links: Vec::new(),
                    designs: BTreeSet::new(),
                };
                (other, BTreeSet::new())
            });
        other.designs.extend(by);
        if states.insert(reference.at.clone()) {
            other.links.push(address_of(host, &reference));
        }
    }
    let others = others.into_values().map(|(other, _)| other).collect();
    (others, unread)
}

/// A saved file whose other documents are to be followed.
struct Source {
    host: String,
    document: String,
    element: String,
    path: PathBuf,
    depth: usize,
}

/// The tabs to save of one other document at one state.
pub(crate) struct Wanted {
    pub host: String,
    pub document: String,
    at: At,
    version: Option<String>,
    elements: Vec<String>,
    depth: usize,
}

/// Saves the tabs of other documents that the saved designs use: see
/// [`Options::linked_documents`].
#[derive(Default)]
pub(crate) struct Follow {
    on: bool,
    path: Option<PathBuf>,
    rows: Vec<Row>,
    sources: VecDeque<Source>,
    wanted: VecDeque<Wanted>,
    /// The tabs that were looked at in this run, which also ends a circle.
    seen: HashSet<(String, Reference)>,
    /// The other documents of this run: host and id.
    documents: HashSet<(String, String)>,
    /// How far each tab that is here only for a design is from the person's own documents: host,
    /// document, revision, and tab.
    depths: HashMap<[String; 4], usize>,
    no_access: HashSet<(String, String)>,
    /// The names of the documents that were asked about: host and id.
    names: HashMap<(String, String), String>,
    told_depth: bool,
    told_number: bool,
}

impl Follow {
    pub(crate) fn new(opts: &Options) -> Self {
        let state_file = opts.state_file.as_deref().filter(|_| opts.linked_documents);
        Self {
            on: opts.linked_documents,
            path: state_file.map(|state_file| Beside::Linked.path(state_file)),
            rows: load(state_file),
            ..Self::default()
        }
    }

    fn depth(&self, link: &Link, element: &str) -> Option<usize> {
        if link.kind != "m" {
            return None;
        }
        let at = &link.workspace_or_version_id;
        let key = [link.host.as_str(), &link.document_id, at, element].map(str::to_owned);
        self.depths.get(&key).copied()
    }

    /// Whether the tab is here only because a design uses it. Also after [`Follow::give_up`].
    pub(crate) fn holds(&self, link: &Link, element: &str) -> bool {
        self.depth(link, element).is_some()
    }

    /// A tab is saved. `path` is the file that says what it uses, when there is one.
    pub(crate) fn source(&mut self, link: &Link, element: &str, path: Option<PathBuf>) {
        let Some(path) = path.filter(|_| self.on) else {
            return;
        };
        self.sources.push_back(Source {
            host: link.host.clone(),
            document: link.document_id.clone(),
            element: element.to_owned(),
            path,
            depth: self.depth(link, element).unwrap_or(0),
        });
    }

    /// Nothing more is asked for about this document in this run. When Onshape gave its name, only
    /// this state is refused, such as a deleted version, and others are still looked at.
    pub(crate) fn no_access(&mut self, wanted: &Wanted) {
        let document = (wanted.host.clone(), wanted.document.clone());
        if !self.names.contains_key(&document) {
            self.no_access.insert(document);
        }
    }

    /// No other document is looked at in this run.
    pub(crate) fn give_up(&mut self) {
        self.on = false;
        self.sources.clear();
        self.wanted.clear();
    }

    /// The next document to look at, once the first round is done. What the saved files use is read
    /// here, and once more when the disk went away meanwhile. No requests.
    pub(crate) fn next_after_reading(
        &mut self,
        f: &mut Fetcher<'_>,
        found: &Found,
        page: &RefCell<summary_page::Summaries>,
        events: &dyn Fn(Event),
    ) -> Result<Option<Wanted>, String> {
        if !found.first_round_done() {
            return Ok(None);
        }
        if !self.sources.is_empty() {
            // The reader keeps what it reads, for `next`.
            f.with_disk(|| {
                let page = page.borrow();
                let reader = &page.reader;
                for source in &self.sources {
                    reader.uses(&source.path, &source.document, &source.element);
                }
            })?;
        }
        Ok(self.next(found, page, events))
    }

    /// The next document to look at. A file that cannot be read is left to the next export; the
    /// overview page counts it.
    pub(crate) fn next(
        &mut self,
        found: &Found,
        page: &RefCell<summary_page::Summaries>,
        events: &dyn Fn(Event),
    ) -> Option<Wanted> {
        while let Some(source) = self.sources.pop_front() {
            let uses = page
                .borrow()
                .reader
                .uses(&source.path, &source.document, &source.element);
            for reference in uses.into_iter().flatten() {
                self.want(&source, reference, found, events);
            }
        }
        while let Some(wanted) = self.wanted.pop_front() {
            let document = (wanted.host.clone(), wanted.document.clone());
            if !self.no_access.contains(&document) {
                return Some(wanted);
            }
        }
        None
    }

    fn want(
        &mut self,
        source: &Source,
        reference: Reference,
        found: &Found,
        events: &dyn Fn(Event),
    ) {
        let host = &source.host;
        let key = (host.clone(), reference.clone());
        // Without a state there is nothing to ask for.
        if reference.at == At::Unknown || self.seen.contains(&key) {
            return;
        }
        let Reference {
            document,
            element,
            at,
            version,
        } = reference;
        let revision = match &at {
            At::Revision(revision) => Some(revision.clone()),
            _ => self
                .place(host, &document, &at)
                .map(|place| self.rows[place].revision.clone()),
        };
        // A document of this export that is at just this revision.
        let own = revision.is_some_and(|revision| {
            let tab = [host.clone(), document.clone(), revision, element.clone()];
            found.by_revision.contains_key(&tab)
        });
        if own {
            self.seen.insert(key);
            return;
        }
        let depth = source.depth + 1;
        if depth > MAX_DEPTH {
            if !std::mem::replace(&mut self.told_depth, true) {
                events(Event::Step {
                    text: format!("Some documents that your designs use also use others, and so on. This export follows them for {MAX_DEPTH} steps, so those further away are not saved."),
                });
            }
            return;
        }
        let of = (host.clone(), document.clone());
        if !self.documents.contains(&of) {
            if self.documents.len() == MAX_DOCUMENTS {
                if !std::mem::replace(&mut self.told_number, true) {
                    events(Event::Step {
                        text: format!("Your designs use more than {MAX_DOCUMENTS} other documents. This export saves what is used of the first {MAX_DOCUMENTS}."),
                    });
                }
                return;
            }
            self.documents.insert(of);
        }
        self.seen.insert(key);
        let same = self
            .wanted
            .iter_mut()
            .find(|w| w.host == *host && w.document == document && w.at == at);
        if let Some(wanted) = same {
            wanted.version = wanted.version.take().or(version);
            // Two versions can be the same revision.
            if !wanted.elements.contains(&element) {
                wanted.elements.push(element);
            }
            return;
        }
        self.wanted.push_back(Wanted {
            host: host.clone(),
            document,
            at,
            version,
            elements: vec![element],
            depth,
        });
    }

    /// The place of a state whose tabs are known.
    fn place(&self, host: &str, document: &str, at: &At) -> Option<usize> {
        self.rows.iter().position(|row| {
            row.host == host
                && row.document == document
                && match at {
                    At::Revision(revision) => row.revision == *revision,
                    At::Version(version) => row.versions.contains(version),
                    At::Unknown => false,
                }
        })
    }

    /// The document at the state that is used, and its tabs that are used. Asks Onshape only the
    /// first time. `name` saves the request for it.
    pub(crate) fn look(
        &mut self,
        f: &mut Fetcher<'_>,
        found: &Found,
        wanted: &Wanted,
        name: Option<String>,
    ) -> Result<(Document, Vec<Value>), String> {
        let place = match self.place(&wanted.host, &wanted.document, &wanted.at) {
            Some(place) => place,
            None => self.ask(f, wanted, name)?,
        };
        let row = &self.rows[place];
        let used = |tab: &&Value| {
            let id = tab["id"].as_str();
            id.is_some_and(|id| wanted.elements.iter().any(|element| element == id))
        };
        let tabs = row.tabs.iter().filter(used).cloned().collect();
        let document = Document {
            link: Link {
                host: row.host.clone(),
                document_id: row.document.clone(),
                kind: "m".into(),
                workspace_or_version_id: row.revision.clone(),
                // One tab: this says nothing about the others of the document.
                element_id: wanted.elements.first().cloned(),
                version: (wanted.version.clone()).or_else(|| row.versions.first().cloned()),
            },
            mid: row.revision.clone(),
            name: row.name.clone(),
            workspace: None,
        };
        for element in &wanted.elements {
            let key = [&row.host, &row.document, &row.revision, element].map(String::clone);
            // A tab the person exports anyway stays theirs: what goes wrong with it is a failure.
            if !found.by_revision.contains_key(&key) {
                self.depths.entry(key).or_insert(wanted.depth);
            }
        }
        Ok((document, tabs))
    }

    fn ask(
        &mut self,
        f: &mut Fetcher<'_>,
        wanted: &Wanted,
        name: Option<String>,
    ) -> Result<usize, String> {
        let (kind, id, version) = match &wanted.at {
            At::Version(id) => ("v", id, Some(id.clone())),
            At::Revision(id) => ("m", id, wanted.version.clone()),
            At::Unknown => return Err("The state of the document is not known.".into()),
        };
        let mut link = Link {
            host: wanted.host.clone(),
            document_id: wanted.document.clone(),
            kind: kind.into(),
            workspace_or_version_id: id.clone(),
            element_id: None,
            version: None,
        };
        // The name first: a document that gives none cannot be opened at any state.
        let of = (wanted.host.clone(), wanted.document.clone());
        let known = || {
            let mut rows = self.rows.iter();
            let row = rows.find(|row| row.host == of.0 && row.document == of.1);
            row.map(|row| row.name.clone())
        };
        let name = match name.or_else(|| self.names.get(&of).cloned()).or_else(known) {
            Some(name) => name,
            None => {
                let path = format!("/documents/{}", wanted.document);
                let answer = f.json("GET", &path, "", None)?;
                answer["name"].as_str().unwrap_or("onshape").to_owned()
            }
        };
        self.names.insert(of, name.clone());
        let revision = current_revision(f, &link)?;
        let listed = At::Revision(revision.clone());
        if let Some(place) = self.place(&wanted.host, &wanted.document, &listed) {
            self.rows[place].versions.extend(version);
            resume::store(self.path.as_deref(), &self.rows)?;
            return Ok(place);
        }
        link.kind = "m".into();
        link.workspace_or_version_id.clone_from(&revision);
        let (tabs, _) = list_elements(f, &link, &revision)?;
        self.rows.push(Row {
            host: wanted.host.clone(),
            document: wanted.document.clone(),
            revision,
            versions: version.into_iter().collect(),
            name,
            tabs,
        });
        resume::store(self.path.as_deref(), &self.rows)?;
        Ok(self.rows.len() - 1)
    }
}

/// Whether Onshape does not let this account have it. The message of an assembly has the reason at
/// its end.
pub(crate) fn no_access(error: &str) -> bool {
    definitions::would_not_give(error) || error.contains(fetch::NOT_FOUND)
}

/// Where to open a document that could not be listed.
pub(crate) fn address(wanted: &Wanted) -> String {
    let reference = Reference {
        document: wanted.document.clone(),
        element: wanted.elements.first().cloned().unwrap_or_default(),
        at: wanted.at.clone(),
        version: wanted.version.clone(),
    };
    address_of(&wanted.host, &reference)
}

#[cfg(test)]
#[path = "linked_tests.rs"]
mod tests;
