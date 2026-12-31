//! Named versions: the STEP files, drawings, studios, and uploaded files of the versions a person
//! named, saved after the current state of every document. No histories of
//! versions: those requests have the slowest limits.
//!
//! Version files are never in the progress file, so renames and the check at the end of an export
//! leave them alone. What is in which version is listed in a file of its own beside it.
use super::*;

/// Which named versions of each document are saved beside its current state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NamedVersions {
    #[default]
    None,
    /// The newest ones.
    Last(usize),
    All,
}

impl NamedVersions {
    /// `all`, or the number of the newest versions, from 1.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "all" => Some(Self::All),
            _ if text.bytes().all(|b| b.is_ascii_digit()) => {
                text.parse().ok().filter(|&n| n > 0).map(Self::Last)
            }
            _ => None,
        }
    }
}

const UNREADABLE: &str = "Onshape sent a list of versions that this app cannot read.";

/// The list of what is in which version, beside the progress file.
pub(crate) fn list_file(state_file: &Path) -> PathBuf {
    Beside::Versions.path(state_file)
}

/// One version of one document.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Version {
    pub(crate) id: String,
    name: String,
    #[serde(default)]
    created: String,
    /// The revision of the document that the version holds.
    #[serde(default)]
    pub(crate) microversion: String,
}

/// One tab of a version, and where its file is.
#[derive(Clone, Serialize, Deserialize)]
struct Tab {
    element: String,
    name: String,
    /// Onshape's `elementType`.
    kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    data_type: String,
    /// The revision of the tab itself, when Onshape names one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    revision: String,
    /// None: not saved yet, or there is nothing to save.
    #[serde(default)]
    file: Option<PathBuf>,
    #[serde(default)]
    size: u64,
    /// The file is one of the current state, which the progress file looks after.
    #[serde(default)]
    current: bool,
    /// An empty assembly, or a Part Studio without parts: there is no file.
    #[serde(default)]
    empty: bool,
}

impl Tab {
    fn from(row: &Value) -> Self {
        let text = |key: &str| row[key].as_str().unwrap_or("").to_owned();
        Self {
            element: text("id"),
            name: row["name"].as_str().unwrap_or("Tab").to_owned(),
            kind: text("elementType"),
            data_type: text("dataType"),
            revision: text("microversionId"),
            file: None,
            size: 0,
            current: false,
            empty: false,
        }
    }

    /// The row of Onshape's list of tabs, as far as saving it needs one.
    fn row(&self) -> Value {
        json!({"id": self.element, "name": self.name, "elementType": self.kind, "dataType": self.data_type})
    }

    /// Part Studios, assemblies, uploaded files, drawings, and then studios.
    fn order(&self) -> u8 {
        match self.kind.as_str() {
            "PARTSTUDIO" => 0,
            "ASSEMBLY" => 1,
            "BLOB" => 2,
            kind if studios::is_studio_kind(kind) => 4,
            _ => 3,
        }
    }

    fn there(&self) -> bool {
        self.file
            .as_deref()
            .is_some_and(|file| has_size(file, self.size))
    }

    /// Whether the file of the current state that this tab names holds another revision by now: a
    /// person removed it, and a later one got its free name. The size alone does not tell. Without
    /// a revision in the progress file, as an older version leaves it, the size has to do.
    fn holds_another(&self, state: &resume::State, [host, document]: [&str; 2]) -> bool {
        let own = self.current && unchanged::own_content(&self.kind) && !self.revision.is_empty();
        let Some(file) = self.file.as_deref().filter(|_| own) else {
            return false;
        };
        let same = state.of_tab(host, document, &self.element, &self.revision);
        !same.iter().any(|(record, _)| record.path == file)
            && state
                .iter()
                .any(|record| record.tab.is_some() && record.path.as_os_str() == file.as_os_str())
    }
}

fn has_size(file: &Path, size: u64) -> bool {
    std::fs::metadata(file).is_ok_and(|meta| meta.is_file() && meta.len() == size)
}

#[derive(Serialize, Deserialize)]
pub(super) struct Row {
    host: String,
    document: String,
    document_name: String,
    version: Version,
    tabs: Vec<Tab>,
}

fn load(path: &Path) -> Vec<Row> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// The version files that are listed, without those of the current state. Only reads.
pub(crate) fn side_files(state_file: &Path) -> Vec<SideFile> {
    load(&list_file(state_file))
        .into_iter()
        .flat_map(|row| {
            let (host, document, revision) = (row.host, row.document, row.version.microversion);
            row.tabs
                .into_iter()
                .filter(|tab| !tab.current)
                .filter_map(move |tab| {
                    Some(SideFile {
                        host: host.clone(),
                        document: document.clone(),
                        element: tab.element,
                        microversion: revision.clone(),
                        path: tab.file?,
                        size: tab.size,
                        uploaded: tab.kind == "BLOB" || studios::is_studio_kind(&tab.kind),
                    })
                })
        })
        .collect()
}

/// One saved version, and the files that belong to it.
pub(crate) struct SavedVersion {
    pub host: String,
    pub document: String,
    pub id: String,
    pub name: String,
    pub created: String,
    pub microversion: String,
    /// The name of each tab and its file. The file can be named after another version, or be one
    /// of the current state.
    pub files: Vec<(String, PathBuf)>,
    /// The tabs that have their file, or have nothing in them. A Part Studio is never one of
    /// them: only its shape is saved with a version, and not its history.
    pub elements: Vec<String>,
    /// Every tab with something in it has its file.
    pub complete: bool,
}

/// The saved versions that are listed beside this state file. Only files that are there. Only
/// reads.
pub(crate) fn saved_versions(state_file: &Path) -> Vec<SavedVersion> {
    load(&list_file(state_file))
        .into_iter()
        .filter_map(|row| {
            let complete = row
                .tabs
                .iter()
                .all(|tab| tab.empty || tab.file.as_deref().is_some_and(Path::is_file));
            let elements = row
                .tabs
                .iter()
                .filter(|tab| tab.kind != "PARTSTUDIO")
                .filter(|tab| tab.empty || tab.file.as_deref().is_some_and(Path::is_file))
                .map(|tab| tab.element.clone())
                .collect();
            let files: Vec<_> = row
                .tabs
                .into_iter()
                .filter_map(|tab| {
                    let file = tab.file.filter(|file| file.is_file())?;
                    Some((tab.name, file))
                })
                .collect();
            (!files.is_empty()).then_some(SavedVersion {
                host: row.host,
                document: row.document,
                id: row.version.id,
                name: row.version.name,
                created: row.version.created,
                microversion: row.version.microversion,
                files,
                elements,
                complete,
            })
        })
        .collect()
}

/// The versions to save from Onshape's list, newest first, without the automatic "Start".
pub(crate) fn chosen(answer: &Value, which: NamedVersions) -> Option<Vec<Version>> {
    let rows = answer.as_array()?;
    let mut versions: Vec<Version> = rows
        .iter()
        .filter_map(|row| {
            let text = |key: &str| row[key].as_str().unwrap_or("").to_owned();
            let id = text("id");
            // It becomes part of a request's address.
            let usable = !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric());
            usable.then(|| Version {
                id,
                name: text("name"),
                created: text("createdAt"),
                microversion: text("microversion"),
            })
        })
        .collect();
    if versions.is_empty() && !rows.is_empty() {
        return None;
    }
    // Onshape lists the oldest first. The dates decide when there are any.
    versions.reverse();
    versions.sort_by(|a, b| b.created.cmp(&a.created));
    if versions.last().is_some_and(|oldest| oldest.name == "Start") {
        versions.pop();
    }
    if let NamedVersions::Last(n) = which {
        versions.truncate(n);
    }
    Some(versions)
}

/// A document of this run whose versions are wanted.
struct Wanted {
    host: String,
    document: String,
    name: String,
    /// Only the tabs that links named, or None for all.
    tabs: Option<HashSet<String>>,
}

#[derive(Clone)]
enum Job {
    Document(usize),
    Version(usize, Version),
    /// A document, a row of the list, and a tab of that row.
    Tab(usize, usize, usize),
}

/// What an export lends for one step.
pub(crate) struct Run<'a, 'f, 'l> {
    pub f: &'a mut Fetcher<'f>,
    pub opts: &'a Options,
    pub events: &'a dyn Fn(Event),
    pub log: &'a std::cell::RefCell<run_log::RunLog<'l>>,
    pub clock: &'a dyn Clock,
    pub summary: &'a mut Summary,
    pub state: &'a mut resume::State,
    pub shapes: &'a resume::Shapes,
    pub empties: &'a resume::Empties,
    pub layout: &'a mut folders::Layout,
}

/// The versions still to save in this run, and the list of what is saved.
#[derive(Default)]
pub(crate) struct Saver {
    which: NamedVersions,
    path: Option<PathBuf>,
    rows: Vec<Row>,
    /// Where each row is: host, document, and version.
    places: HashMap<[String; 3], usize>,
    /// Version files by host, document, tab, and revision of the document.
    at_revision: HashMap<[String; 4], (PathBuf, u64)>,
    /// Uploaded files and Feature Studios of versions by host, document, tab, and revision of the tab.
    uploads: HashMap<[String; 4], (PathBuf, u64)>,
    wanted: Vec<Wanted>,
    wanted_places: HashMap<(String, String), usize>,
    /// Lists of versions that the documents' details asked for already. The key is the host and the document.
    told: HashMap<(String, String), Vec<Version>>,
    jobs: VecDeque<Job>,
    /// Kinds of tabs that a request limit or refusals ended for this run.
    ended: Vec<Kind>,
    /// Refusals in a row, counted for each kind.
    refused: Vec<(Kind, InARow)>,
    begun: bool,
    /// Files this run saved.
    pub(crate) saved: usize,
}

impl Saver {
    pub(crate) fn new(opts: &Options) -> Self {
        let mut saver = Self {
            which: opts.named_versions,
            ..Self::default()
        };
        if saver.which == NamedVersions::None {
            return saver;
        }
        saver.path = opts.state_file.as_deref().map(list_file);
        saver.rows = saver.path.as_deref().map(load).unwrap_or_default();
        for place in 0..saver.rows.len() {
            let row = &saver.rows[place];
            let key = [
                row.host.clone(),
                row.document.clone(),
                row.version.id.clone(),
            ];
            saver.places.insert(key, place);
            for tab in 0..saver.rows[place].tabs.len() {
                saver.index(place, tab);
            }
        }
        saver
    }

    /// Takes in the answer with the versions of a document that its details asked for. Without
    /// one, or when it cannot be read, the list is asked for again in its turn.
    pub(crate) fn listed(&mut self, link: &Link, answer: Option<Value>) {
        if self.which == NamedVersions::None {
            return;
        }
        if let Some(versions) = answer.and_then(|answer| chosen(&answer, self.which)) {
            let key = (link.host.clone(), link.document_id.clone());
            self.told.insert(key, versions);
        }
    }

    /// Takes in a document whose tabs were listed. A link to a version or a microversion asks for
    /// that state only.
    pub(crate) fn want(&mut self, link: &Link, name: &str) {
        if self.which == NamedVersions::None || link.kind != "w" {
            return;
        }
        let key = (link.host.clone(), link.document_id.clone());
        if let Some(&place) = self.wanted_places.get(&key) {
            let wanted = &mut self.wanted[place];
            match &link.element_id {
                Some(tab) => {
                    if let Some(tabs) = &mut wanted.tabs {
                        tabs.insert(tab.clone());
                    }
                }
                None => wanted.tabs = None,
            }
            return;
        }
        let place = self.wanted.len();
        self.wanted_places.insert(key, place);
        self.wanted.push(Wanted {
            host: link.host.clone(),
            document: link.document_id.clone(),
            name: name.to_owned(),
            tabs: link.element_id.clone().map(|tab| HashSet::from([tab])),
        });
        self.jobs.push_back(Job::Document(place));
    }

    /// The first thing to do whose kind of request is not waiting: where it is, and the lane
    /// that a limit on it puts aside.
    pub(crate) fn left(&self) -> bool {
        !self.jobs.is_empty()
    }

    pub(crate) fn next_open(&self, aside: &Aside, now: SystemTime) -> Option<(usize, Kind)> {
        self.jobs.iter().enumerate().find_map(|(at, job)| {
            let lane = match self.kind_of(job) {
                // Drawings of versions share the limit of the other drawing translations.
                Kind::VersionDrawings => Kind::DrawingFormats,
                kind => kind,
            };
            aside.open(Some(lane), now).then_some((at, lane))
        })
    }

    /// What a job asks for: a limit on it ends only that.
    fn kind_of(&self, job: &Job) -> Kind {
        let Job::Tab(_, row, tab) = job else {
            return Kind::Versions;
        };
        match self.rows[*row].tabs[*tab].kind.as_str() {
            "PARTSTUDIO" => Kind::VersionPartStudios,
            "ASSEMBLY" => Kind::VersionAssemblies,
            "BLOB" => Kind::VersionFiles,
            "FEATURESTUDIO" => Kind::FeatureStudios,
            "VARIABLESTUDIO" => Kind::VariableStudios,
            _ => Kind::VersionDrawings,
        }
    }

    /// Does one thing that [`Saver::next_open`] gave: reads one list, or saves one tab. Only an error
    /// that ends the run is returned.
    pub(crate) fn step(&mut self, at: usize, run: &mut Run<'_, '_, '_>) -> Result<(), String> {
        run.f.check()?;
        let Some(job) = self.jobs.remove(at) else {
            return Ok(());
        };
        if !self.begun {
            self.begun = true;
            (run.events)(Event::Step {
                text: "Now the named versions, without their histories.".into(),
            });
        }
        let done = match job.clone() {
            Job::Document(place) => self.list_versions(run, place),
            Job::Version(place, version) => self.list_tabs(run, place, version),
            Job::Tab(place, row, tab) => self.save_tab(run, place, row, tab),
        };
        // Put aside for a limit: it keeps its place.
        done.inspect_err(|_| self.jobs.insert(at.min(self.jobs.len()), job))
    }

    fn list_versions(&mut self, run: &mut Run<'_, '_, '_>, place: usize) -> Result<(), String> {
        let wanted = &self.wanted[place];
        let (name, document) = (wanted.name.clone(), wanted.document.clone());
        let host = wanted.host.clone();
        if let Some(versions) = self.told.remove(&(host.clone(), document.clone())) {
            self.queue_versions(place, versions);
            return Ok(());
        }
        (run.events)(Event::Step {
            text: format!("Reading the versions of {name}…"),
        });
        let which = self.which;
        let started = run.clock.now();
        let path = format!("/documents/d/{document}/versions");
        let answer = attempt(run, |run| {
            let answer = run.f.json("GET", &path, "", None)?;
            chosen(&answer, which).ok_or_else(|| UNREADABLE.to_owned())
        })?;
        match answer {
            Ok(versions) => {
                self.refusals(Kind::Versions).clear();
                self.queue_versions(place, versions);
                Ok(())
            }
            Err(e) => {
                let address = format!("https://{host}/documents/{document}");
                let shown = format!("{name} (versions)");
                let names = [shown.as_str(), "", &address];
                let identity = (host.as_str(), document.as_str(), "versions");
                let failure = Failure {
                    kind: Kind::Versions,
                    identity,
                    names,
                    listing: &Value::Null,
                    started,
                };
                self.failed(run, failure, &e)
            }
        }
    }

    /// Puts the versions of a document before everything else, in their order.
    fn queue_versions(&mut self, place: usize, versions: Vec<Version>) {
        for version in versions.into_iter().rev() {
            self.jobs.push_front(Job::Version(place, version));
        }
    }

    fn list_tabs(
        &mut self,
        run: &mut Run<'_, '_, '_>,
        place: usize,
        mut version: Version,
    ) -> Result<(), String> {
        if version.name.trim().is_empty() {
            version.name = "version without a name".into();
        }
        let wanted = &self.wanted[place];
        let (host, document) = (wanted.host.clone(), wanted.document.clone());
        let name = wanted.name.clone();
        let key = [host.clone(), document.clone(), version.id.clone()];
        // A version never changes, so its tabs are asked for only once.
        if let Some(&row) = self.places.get(&key) {
            self.queue_tabs(place, row);
            return Ok(());
        }
        let started = run.clock.now();
        let link = Link {
            host: host.clone(),
            document_id: document.clone(),
            kind: "v".into(),
            workspace_or_version_id: version.id.clone(),
            element_id: None,
            version: None,
        };
        let known = version.microversion.clone();
        let listed = attempt(run, |run| {
            let mid = if known.is_empty() {
                current_revision(run.f, &link)?
            } else {
                known.clone()
            };
            let tabs = list_elements(run.f, &link, &mid)?.0;
            Ok((mid, tabs))
        })?;
        match listed {
            Ok((mid, tabs)) => {
                self.refusals(Kind::Versions).clear();
                version.microversion = mid;
                let mut tabs: Vec<Tab> = tabs.iter().map(Tab::from).collect();
                tabs.sort_by_key(Tab::order);
                let row = self.rows.len();
                self.places.insert(key, row);
                self.rows.push(Row {
                    host,
                    document,
                    document_name: name,
                    version,
                    tabs,
                });
                self.store()?;
                self.queue_tabs(place, row);
                Ok(())
            }
            Err(e) => {
                let address = address(&link, "");
                let shown = shown_version(&name, &version.name);
                let names = [shown.as_str(), "", &address];
                let identity = (host.as_str(), document.as_str(), version.id.as_str());
                let failure = Failure {
                    kind: Kind::Versions,
                    identity,
                    names,
                    listing: &Value::Null,
                    started,
                };
                self.failed(run, failure, &e)
            }
        }
    }

    fn queue_tabs(&mut self, place: usize, row: usize) {
        let only = &self.wanted[place].tabs;
        for (tab, listed) in self.rows[row].tabs.iter().enumerate().rev() {
            if only
                .as_ref()
                .is_none_or(|only| only.contains(&listed.element))
            {
                self.jobs.push_front(Job::Tab(place, row, tab));
            }
        }
    }

    fn save_tab(
        &mut self,
        run: &mut Run<'_, '_, '_>,
        place: usize,
        row: usize,
        index: usize,
    ) -> Result<(), String> {
        let saved_row = &self.rows[row];
        let tab = saved_row.tabs[index].clone();
        let version = saved_row.version.clone();
        let (host, document) = (saved_row.host.clone(), saved_row.document.clone());
        let name = self.wanted[place].name.clone();
        let listing = tab.row();
        let model = tab.kind == "PARTSTUDIO" || tab.kind == "ASSEMBLY";
        let turned_off = (model && !run.opts.save_step)
            || (drawing::is_drawing(&listing) && !run.opts.save_drawings);
        if turned_off || tab.empty {
            return Ok(());
        }
        let state = &*run.state;
        let at = [host.as_str(), document.as_str()];
        let (there, another) = run
            .f
            .with_disk(|| (tab.there(), tab.holds_another(state, at)))?;
        if there && !another {
            return Ok(());
        }
        if another {
            self.let_go(row, index);
        }
        let before = loop {
            let before = self.saved_before(run, row, index);
            if before || !run.f.disk_ready()? {
                break before;
            }
        };
        if before {
            self.index(row, index);
            return self.store();
        }
        let kind = self.kind_of(&Job::Tab(place, row, index));
        if self.ended.contains(&kind) {
            return Ok(());
        }
        let link = Link {
            host: host.clone(),
            document_id: document.clone(),
            kind: "v".into(),
            workspace_or_version_id: version.id.clone(),
            element_id: None,
            version: None,
        };
        (run.events)(Event::Step {
            text: format!("Saving {} of version {}…", tab.name, version.name),
        });
        let started = run.clock.now();
        let mid = version.microversion.as_str();
        // A Part Studio is listed by `save_shape` itself, before the file has its name.
        run.f.expect(arriving::Note::Version {
            at: [host.clone(), document.clone(), version.id.clone()],
            element: tab.element.clone(),
        });
        let result = attempt(run, |run| {
            // The folder is made only for a file that is saved now.
            let at = run.layout.options(run.opts, &host, &document, &name)?;
            let (f, opts) = (&mut *run.f, &*at);
            // In the folder of the document, file names leave its name out.
            let stem = if opts.own_folder {
                bundle::joined_name([version.name.as_str(), &tab.name])
            } else {
                bundle::joined_name([name.as_str(), &version.name, &tab.name])
            };
            let path = match tab.kind.as_str() {
                "PARTSTUDIO" => {
                    let (rows, list) = (&mut self.rows, self.path.as_deref());
                    // Listed before the file has its name, as for the current state.
                    let mut note = |step: &resume::StepFile| {
                        let tab = &mut rows[row].tabs[index];
                        (tab.file, tab.size) = (Some(step.path.clone()), step.size);
                        resume::store(list, rows)
                    };
                    bundle::save_shape(f, &link, mid, &stem, &listing, opts, &mut note, &mut None)?
                        .map(|step| step.path)
                }
                "ASSEMBLY" => assembly::save_as(f, &link, mid, &stem, &listing, opts)?,
                "BLOB" => {
                    let document = (!opts.own_folder).then_some(name.as_str());
                    let (stem, extension) =
                        files::version_file_name(document, &version.name, &tab.name);
                    let extension = extension.as_deref();
                    Some(files::save_as(f, &link, mid, &stem, extension, &listing, opts)?.0)
                }
                kind if studios::is_studio_kind(kind) => {
                    Some(studios::save_as(f, &link, mid, &stem, &listing, opts)?)
                }
                _ => Some(drawing::save_as(f, &link, mid, &stem, &listing, opts)?),
            };
            let Some(path) = path else {
                return Ok(None);
            };
            let size = disk::size_of(&path, "Could not check the saved file.")?;
            Ok(Some((path, size)))
        })?;
        let identity = (host.as_str(), document.as_str(), tab.element.as_str());
        match result {
            Ok(saved) => {
                self.refusals(kind).clear();
                let size = saved.as_ref().map(|(_, size)| *size);
                let listed = &mut self.rows[row].tabs[index];
                match &saved {
                    Some((path, size)) => (listed.file, listed.size) = (Some(path.clone()), *size),
                    None => (listed.file, listed.empty) = (None, true),
                }
                listed.current = false;
                self.index(row, index);
                self.store()?;
                run.f.noted();
                let result = if saved.is_some() { "saved" } else { "empty" };
                item_log(
                    &mut run.log.borrow_mut(),
                    run.clock,
                    identity,
                    result,
                    size,
                    started,
                )?;
                if let Some((path, _)) = saved {
                    run.summary.saved += 1;
                    self.saved += 1;
                    run.f.saved_items = run.summary.saved;
                    (run.events)(Event::Saved {
                        path: bundle::display_path(&path),
                    });
                }
                Ok(())
            }
            Err(e) => {
                let address = address(&link, &tab.element);
                let shown = shown_version(&name, &version.name);
                let names = [shown.as_str(), tab.name.as_str(), &address];
                let failure = Failure {
                    kind,
                    identity,
                    names,
                    listing: &listing,
                    started,
                };
                self.failed(run, failure, &e)
            }
        }
    }

    /// Points the tab at a file that already holds this revision of it: one of the current state,
    /// or one of another version. Nothing is asked of Onshape.
    fn saved_before(&mut self, run: &mut Run<'_, '_, '_>, row: usize, index: usize) -> bool {
        let saved_row = &self.rows[row];
        let tab = &saved_row.tabs[index];
        let (host, document) = (saved_row.host.as_str(), saved_row.document.as_str());
        let (eid, mid) = (
            tab.element.as_str(),
            saved_row.version.microversion.as_str(),
        );
        let file = |path: &Path| {
            let meta = std::fs::metadata(path).ok()?;
            meta.is_file().then(|| (path.to_owned(), meta.len()))
        };
        let mut current = None;
        if resume::saved_host(run.state, host, document, eid, mid) {
            current = run
                .state
                .saved_record_mut(host, document, eid, mid)
                .and_then(|record| {
                    let step = record.step_path.as_deref().and_then(file);
                    step.or_else(|| file(&record.path))
                });
        }
        // The content of an uploaded file or a Feature Studio depends on no other tab, so its own
        // revision is enough.
        let own = unchanged::own_content(&tab.kind) && !tab.revision.is_empty();
        if own && current.is_none() {
            let same = run.state.of_tab(host, document, eid, &tab.revision);
            current = same.last().map(|(r, size)| (r.path.clone(), *size));
        }
        let mut empty = run.empties.contains(host, document, eid, mid);
        let shape = run.shapes.get(host, document, eid, mid);
        if let Some(shape) = shape.filter(|_| current.is_none()) {
            match &shape.step {
                Some(step) => current = Some((step.path.clone(), step.size)),
                None => empty = true,
            }
        }
        let other = || {
            let key = |at: &str| [host, document, eid, at].map(str::to_owned);
            let same_document = self.at_revision.get(&key(mid));
            let same_file = own.then(|| self.uploads.get(&key(&tab.revision))).flatten();
            same_document
                .or(same_file)
                .filter(|(path, size)| has_size(path, *size))
                .cloned()
        };
        let is_current = current.is_some();
        let found = current.or_else(other);
        if found.is_none() && !empty {
            return false;
        }
        let tab = &mut self.rows[row].tabs[index];
        tab.empty = found.is_none();
        tab.current = is_current;
        if let Some((path, size)) = found {
            (tab.file, tab.size) = (Some(path), size);
        } else {
            tab.file = None;
        }
        true
    }

    fn index(&mut self, row: usize, index: usize) {
        let saved_row = &self.rows[row];
        let tab = &saved_row.tabs[index];
        let Some(file) = &tab.file else {
            return;
        };
        let key = |at: &str| {
            [
                saved_row.host.as_str(),
                &saved_row.document,
                &tab.element,
                at,
            ]
            .map(str::to_owned)
        };
        let saved = (file.clone(), tab.size);
        if unchanged::own_content(&tab.kind) && !tab.revision.is_empty() {
            self.uploads.insert(key(&tab.revision), saved.clone());
        }
        // Files of the current state are found in the progress file.
        if !tab.current {
            self.at_revision
                .insert(key(&saved_row.version.microversion), saved);
        }
    }

    /// Forgets the file of a tab that holds another revision by now. No file is removed.
    fn let_go(&mut self, row: usize, index: usize) {
        let saved_row = &mut self.rows[row];
        let tab = &mut saved_row.tabs[index];
        tab.current = false;
        let Some(file) = tab.file.take() else {
            return;
        };
        let key = [
            saved_row.host.as_str(),
            &saved_row.document,
            &tab.element,
            &tab.revision,
        ]
        .map(str::to_owned);
        let known = self.uploads.get(&key);
        if known.is_some_and(|(path, _)| *path == file) {
            self.uploads.remove(&key);
        }
    }

    fn store(&self) -> Result<(), String> {
        resume::store(self.path.as_deref(), &self.rows)
    }

    fn refusals(&mut self, kind: Kind) -> &mut InARow {
        let known = self.refused.iter().position(|(known, _)| *known == kind);
        let at = known.unwrap_or_else(|| {
            self.refused.push((kind, InARow::default()));
            self.refused.len() - 1
        });
        &mut self.refused[at].1
    }

    /// Counts and names one failure. After five refusals of the same kind in a row, no more of
    /// that kind are asked for, and the export goes on. Lists that are refused end the versions.
    fn failed(
        &mut self,
        run: &mut Run<'_, '_, '_>,
        failure: Failure<'_>,
        e: &str,
    ) -> Result<(), String> {
        let Failure {
            kind,
            identity,
            names,
            listing,
            started,
        } = failure;
        // What a limit held back has not failed.
        if let Some(message) = kinds::limit(kind, e) {
            // A list that cannot be read ends the versions. A tab ends only its own kind.
            if kind == Kind::Versions {
                self.jobs.clear();
            } else {
                self.ended.push(kind);
            }
            (run.events)(Event::Step {
                text: message.into(),
            });
            return Ok(());
        }
        item_log(
            &mut run.log.borrow_mut(),
            run.clock,
            identity,
            "failed",
            None,
            started,
        )?;
        run.summary.failed += 1;
        run.summary.record_failure(e);
        name_failure(&mut run.log.borrow_mut(), run.events, names, e);
        (run.events)(Event::Error {
            plain: e.to_owned(),
        });
        let reason = refusal_reason(listing, e);
        // With waiting on, `stops_run` only counts.
        let row = self.refusals(kind);
        let stop = row.stops_run(run.f, e, &reason)?;
        if stop || matches!(&row.last, Some((_, count)) if *count >= 5) {
            // Only that kind: the newest versions come first in each run, and what one kind is
            // refused for must not keep the others of older versions from ever being saved.
            let left_out = if kind == Kind::Versions {
                self.jobs.clear();
                "the other versions were not asked for".to_owned()
            } else {
                self.ended.push(kind);
                format!("no more of {} are asked for", kind.name())
            };
            (run.events)(Event::Error {
                plain: format!(
                    "Onshape refused the last 5 requests about versions the same way, so {left_out}: {}",
                    sentence(e)
                ),
            });
        }
        Ok(())
    }
}

/// What could not be asked for or saved.
struct Failure<'a> {
    kind: Kind,
    /// For the log: the host, the document, and the tab (or the version).
    identity: (&'a str, &'a str, &'a str),
    /// What a person sees: the document, the tab, and the address.
    names: [&'a str; 3],
    listing: &'a Value,
    started: SystemTime,
}

fn shown_version(document: &str, version: &str) -> String {
    format!("{document} (version {version})")
}

/// Runs one piece of work with the waits for Onshape's limits. The outer error ends the run; the
/// inner one is this piece's own. Unlike the current state, a refused piece is not waited for:
/// the histories must not be held up by the versions.
fn attempt<T>(
    run: &mut Run<'_, '_, '_>,
    mut work: impl FnMut(&mut Run<'_, '_, '_>) -> Result<T, String>,
) -> Result<Result<T, String>, String> {
    let mut waited_for_limit = std::mem::take(&mut run.f.waited_before);
    loop {
        let e = match work(run) {
            Ok(value) => return Ok(Ok(value)),
            Err(e) => e,
        };
        run.f.check()?;
        // The export waits for the disk, and then does this piece once more.
        if let Some(reason) = disk::trouble(&e).filter(|_| !fetch::ends_run(&e)) {
            return Err(reason.into());
        }
        let out = &run.opts.out_dir;
        let gone = disk::gone(out);
        let broken = disk::halt_reason(&e)
            .or(gone)
            .or_else(|| disk::unwritable(out));
        if let Some(reason) = broken {
            return Err(if gone.is_some() { e } else { reason.to_owned() });
        }
        if fetch::translation_limit(&e) {
            if run.f.only_this_limit(&e, waited_for_limit)? {
                return Ok(Err(fetch::item_limit(&e, waited_for_limit)));
            }
            if run.opts.wait_for_allowance {
                waited_for_limit = true;
                run.f.wait_for_limit()?;
                continue;
            }
        }
        // A limit ends only its own kind: see `failed`.
        if kinds::limit(Kind::Versions, &e).is_none() && fetch::ends_run(&e) {
            return Err(e);
        }
        return Ok(Err(e));
    }
}

/// Lists the file of a version tab that was published and not listed.
pub(crate) fn take_over(
    state_file: &Path,
    at: &[String; 3],
    element: &str,
    file: PathBuf,
    size: u64,
) -> Result<(), String> {
    let path = list_file(state_file);
    let mut rows = load(&path);
    let [host, document, version] = at;
    let tab = rows
        .iter_mut()
        .filter(|row| &row.host == host && &row.document == document && &row.version.id == version)
        .flat_map(|row| &mut row.tabs)
        .find(|tab| tab.element == element);
    let Some(tab) = tab else {
        return Ok(());
    };
    (tab.file, tab.size, tab.current) = (Some(file), size, false);
    resume::store(Some(&path), &rows)
}
