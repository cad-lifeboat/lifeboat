//! Whole accounts made from a seed, exported with faults at random moments, and then without.
//!
//! A failure prints the seed and what happened. `LIFEBOAT_SEEDS=7-7` repeats seed 7, and
//! `LIFEBOAT_SEEDS=1000-2000` tries others.
//!
//! No run may send more requests than [`Account::budget`] allows. Every loop of an export that can
//! repeat sends a request each time around or has a fixed end, so that bound also shows that the
//! run ends.
use super::waiting_tests::{
    answer, closed_window, id, limit, run_all, write_download, Answer, TestClock,
};
use super::*;
use crate::test_support::tmp_dir;
use std::collections::BTreeSet;

/// How many accounts are tried when LIFEBOAT_SEEDS is not set.
const SEEDS: u64 = 400;
const WORKERS: usize = 4;
const ME: &str = "me";
/// Longer than a day.
const FOR_GOOD: u64 = 30 * 3600;
/// The most requests for one item when nothing goes wrong. A Part Studio with a shape needs these:
/// features, two body details, configuration, variables, parts, the start of the translation, two
/// questions about it, the download, sketches, FeatureScript, and the revision.
const ITEM: usize = 13;
/// The most requests that one call sends before it gives up: the first, two more after server
/// errors, three more after lost connections, and one to see whether anything else works.
const TRIES: usize = 7;
/// The export's own files, which change with every run.
const OWN_FILES: [&str; 10] = [
    "index.html",
    "state.json",
    "state.json.names",
    "state.json.limits",
    "state.json.lock",
    "state.json.recent",
    "state.json.shapes",
    "lifeboat-onshape.log",
    "lifeboat-onshape.log.lock",
    FAILED_LIST,
];
/// Repeated, different only in letter case, and refused by Windows.
const NAMES: [&str; 14] = [
    "Part",
    "Part",
    "part",
    "PART",
    "Part (2)",
    "Gear",
    "CON",
    "aux.x",
    "a:b?<c>|\"d\"",
    "Ends with a dot.",
    "",
    "Straße",
    "STRASSE",
    "A name that is much longer than what is kept of it, so that two of them end up the same 1",
];
const FILE_NAMES: [&str; 17] = [
    "notes.txt",
    "notes.txt",
    "NOTES.TXT",
    "Part.step",
    "Part - Part.step",
    "Part - Part.onshape-bundle",
    "Part - Part.pdf",
    LIKE_A_STEP,
    "nul.txt",
    "com1",
    "a<b>|c*.pdf",
    "ends with a space ",
    "",
    "state.json",
    "lifeboat-onshape.log",
    FAILED_LIST,
    "x.tmp-12-3",
];
/// An uploaded file whose name ends with a dot after ".step" is saved without that dot. It must
/// never take the name that belongs to the STEP file of a bundle: see [`Folder::mistaken`].
const LIKE_A_STEP: &str = "Part - Part.step.";

/// SplitMix64: the same numbers for the same seed everywhere.
pub(super) struct Random(pub(super) u64);
impl Random {
    fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub(super) fn below(&mut self, end: usize) -> usize {
        (self.draw() % end as u64) as usize
    }
    pub(super) fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    pub(super) fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    /// shape: false when it has only sketches, and so no STEP file.
    PartStudio {
        shape: bool,
    },
    Assembly,
    Drawing {
        plain_type: bool,
    },
    File {
        empty: bool,
    },
    /// Not saved: Onshape's type, and the word it is counted under.
    Other(&'static str, &'static str),
}
#[derive(Debug)]
pub(super) struct Tab {
    pub(super) id: String,
    name: &'static str,
    kind: Kind,
    /// The document's version that added it.
    since: usize,
}
impl Tab {
    pub(super) fn is_saved(&self) -> bool {
        !matches!(self.kind, Kind::Other(..))
    }
    fn row(&self) -> Value {
        let (element_type, data_type) = match self.kind {
            Kind::PartStudio { .. } => ("PARTSTUDIO", ""),
            Kind::Assembly => ("ASSEMBLY", ""),
            Kind::Drawing { plain_type: true } => ("DRAWING", ""),
            Kind::Drawing { plain_type: false } => ("APPLICATION", "onshape-app/drawing"),
            Kind::File { .. } => ("BLOB", ""),
            Kind::Other(element_type, _) => (element_type, "onshape-app/other"),
        };
        json!({"id": self.id, "name": self.name, "elementType": element_type, "dataType": data_type})
    }
    /// What a JSON answer about the tab contains, so that a saved file shows its version.
    fn mark(&self, version: usize) -> String {
        format!("{} at {}", self.id, revision(version))
    }
    /// The STEP file, the PDF file, or the uploaded file at a version of the document.
    fn content(&self, version: usize) -> String {
        let mark = self.mark(version);
        match self.kind {
            Kind::Drawing { .. } => format!("%PDF-1.7\n{mark}\n%%EOF\n"),
            Kind::File { empty: true } => String::new(),
            Kind::File { empty: false } => mark,
            _ => format!("ISO-10303-21;\n{mark}\nEND-ISO-10303-21;\n"),
        }
    }
}
pub(super) struct Workspace {
    id: String,
    name: &'static str,
    /// The document's versions it has been at, the current one last.
    pub(super) versions: Vec<usize>,
}
impl Workspace {
    fn version(&self) -> usize {
        *self.versions.last().unwrap()
    }
}
pub(super) struct AccountDocument {
    pub(super) id: String,
    /// The default one first. Several can be at the same version.
    pub(super) workspaces: Vec<Workspace>,
    name: &'static str,
    pub(super) own: bool,
    folder: Option<String>,
    /// The version that each version was made from, by an edit in one workspace. Version 1 has
    /// none, and version 0 does not exist.
    made_from: Vec<usize>,
    /// Deleted, and still listed when it is in the trash.
    gone: bool,
    in_trash: bool,
    pub(super) tabs: Vec<Tab>,
}
impl AccountDocument {
    pub(super) fn is_exported(&self) -> bool {
        self.own && !self.gone
    }
    /// The workspaces to save.
    pub(super) fn looked_at(&self, all_workspaces: bool) -> &[Workspace] {
        let end = if all_workspaces {
            self.workspaces.len()
        } else {
            1
        };
        &self.workspaces[..end]
    }
    /// A tab added in one workspace is only in the versions made from that one.
    pub(super) fn has(&self, tab: &Tab, version: usize) -> bool {
        let mut version = version;
        while version > tab.since {
            version = self.made_from[version];
        }
        version == tab.since
    }
}
struct AccountFolder {
    id: String,
    parent: Option<String>,
}

fn revision(version: usize) -> String {
    format!("r{version}")
}
fn version_of(revision: &str) -> usize {
    revision.strip_prefix('r').unwrap().parse().unwrap()
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Translation {
    /// Asked about this many times before it is ready.
    Slow {
        polls: usize,
    },
    Failed,
    /// Reports a limit. for_all: Onshape then refuses all requests for two hours.
    Limited {
        for_all: bool,
    },
}
#[derive(Clone, Copy, Debug)]
pub(super) enum Fault {
    /// stated: Onshape says when the limit ends.
    Limit {
        seconds: u64,
        stated: bool,
    },
    /// A server error, or no connection without a status.
    Broken {
        status: Option<u16>,
        seconds: u64,
        one_tab: bool,
    },
    Window {
        failed_starts: usize,
    },
    /// Of the next translation that is started.
    Translation(Translation),
    Edit {
        new_tab: bool,
    },
    Delete {
        to_trash: bool,
    },
    /// A limit, and a document deleted before it ends: the rest of the list moves up meanwhile.
    DeleteDuringLimit,
    /// From now on no translation is ready within the 10 minutes an export waits for it.
    AllSlow,
    Stop,
}

struct Limited {
    until: Duration,
    stated: bool,
}
struct Broken {
    until: Duration,
    status: Option<u16>,
    /// Only requests with this in their path, or all.
    part: Option<String>,
}
struct Job {
    polls: usize,
    /// Why it fails, if it does.
    failure: Option<&'static str>,
    content: String,
}

pub(super) struct Account<'a> {
    seed: u64,
    clock: &'a TestClock,
    pub(super) random: Random,
    pub(super) documents: Vec<AccountDocument>,
    folders: Vec<AccountFolder>,
    /// The account's own list also has what is in folders. Onshape does not say.
    flat: bool,
    /// The most entries Onshape sends in one page of a list.
    page_size: usize,
    tabs_made: usize,
    events: Vec<String>,

    // Of the current run.
    pub(super) run: usize,
    requests: usize,
    /// Faults to come, the next one last, each with the request it comes before.
    planned: Vec<(usize, Fault)>,
    started: Vec<Fault>,
    limited: Option<Limited>,
    broken: Option<Broken>,
    window_closed: bool,
    failed_starts: usize,
    translation: Option<Translation>,
    all_slow: bool,
    /// Whether the run saves all workspaces, or only the default ones.
    pub(super) all_workspaces: bool,
    workspaces_made: usize,
    /// For each workspace of each document: the place in its versions when the run began.
    pub(super) versions: Vec<Vec<usize>>,
    jobs: Vec<Job>,
    /// Requests that were answered.
    answered: Vec<String>,
    cancel: Arc<AtomicBool>,
    /// Stops the run at this step of writing files.
    stop_at_file: Option<usize>,
}
impl<'a> Account<'a> {
    pub(super) fn new(seed: u64, clock: &'a TestClock) -> Self {
        let mut account = Self {
            seed,
            clock,
            random: Random(seed),
            documents: Vec::new(),
            folders: Vec::new(),
            flat: false,
            page_size: 20,
            tabs_made: 0,
            events: Vec::new(),
            run: 0,
            requests: 0,
            planned: Vec::new(),
            started: Vec::new(),
            limited: None,
            broken: None,
            window_closed: false,
            failed_starts: 0,
            translation: None,
            all_slow: false,
            all_workspaces: false,
            workspaces_made: 0,
            versions: Vec::new(),
            jobs: Vec::new(),
            answered: Vec::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            stop_at_file: None,
        };
        account.flat = account.random.one_in(2);
        account.page_size = account.random.pick(&[2, 2, 5, 20]);
        for n in 0..account.random.pick(&[0, 0, 1, 4]) {
            let parent = account.any_folder();
            account.folders.push(AccountFolder {
                id: id(5000 + n),
                parent,
            });
        }
        // Mostly small accounts: a large one takes longer and finds little more.
        let most = account.random.pick(&[3, 3, 6, 6, 12, 30]);
        for n in 0..=account.random.below(most) {
            let folder = account.any_folder();
            let mut document = AccountDocument {
                id: id(n),
                workspaces: vec![account.new_workspace(1)],
                name: account.random.pick(&NAMES),
                own: !account.random.one_in(5),
                folder,
                made_from: vec![0, 0],
                gone: false,
                in_trash: false,
                tabs: Vec::new(),
            };
            for _ in 0..account.random.below(5) {
                document.tabs.push(account.new_tab(1));
            }
            for _ in 0..account.random.pick(&[0, 0, 1, 1, 3]) {
                account.branch(&mut document, true);
            }
            account.documents.push(document);
        }
        account
    }
    /// A folder made so far, or none for the account's own list.
    fn any_folder(&mut self) -> Option<String> {
        let n = self.random.below(self.folders.len() + 1);
        self.folders.get(n).map(|folder| folder.id.clone())
    }
    fn new_workspace(&mut self, version: usize) -> Workspace {
        self.workspaces_made += 1;
        Workspace {
            id: id(1000 + self.workspaces_made),
            name: self.random.pick(&NAMES),
            versions: vec![version],
        }
    }
    /// Now and then adds a workspace to a document, as it may be between two runs.
    fn maybe_branch(&mut self, may_edit: bool) {
        if self.random.one_in(3) {
            let n = self.random.below(self.documents.len());
            let mut document = self.documents.remove(n);
            self.branch(&mut document, may_edit);
            self.documents.insert(n, document);
        }
    }
    /// Adds a workspace at the version of another one, and mostly edits it.
    fn branch(&mut self, document: &mut AccountDocument, may_edit: bool) {
        let from = self.random.below(document.workspaces.len());
        let version = document.workspaces[from].version();
        let workspace = self.new_workspace(version);
        document.workspaces.push(workspace);
        if may_edit && !self.random.one_in(3) {
            let new_tab = self.random.one_in(2);
            let last = document.workspaces.len() - 1;
            self.edit(document, last, new_tab);
        }
    }
    /// Edits one workspace, which gives it a version of its own.
    fn edit(&mut self, document: &mut AccountDocument, workspace: usize, new_tab: bool) -> usize {
        let version = document.made_from.len();
        let workspace = &mut document.workspaces[workspace];
        document.made_from.push(workspace.version());
        workspace.versions.push(version);
        if new_tab {
            document.tabs.push(self.new_tab(version));
        }
        version
    }
    pub(super) fn new_tab(&mut self, since: usize) -> Tab {
        self.tabs_made += 1;
        let mut name = self.random.pick(&NAMES);
        let kind = match self.random.below(7) {
            0 | 1 => Kind::PartStudio {
                shape: self.random.one_in(2),
            },
            2 => Kind::Assembly,
            3 => Kind::Drawing {
                plain_type: self.random.one_in(2),
            },
            4 | 5 => {
                name = if self.random.one_in(4) {
                    LIKE_A_STEP
                } else {
                    self.random.pick(&FILE_NAMES)
                };
                Kind::File {
                    empty: self.random.one_in(8),
                }
            }
            _ => self.random.pick(&[
                Kind::Other("PUBLICATION", "publication"),
                Kind::Other("BILLOFMATERIALS", "bill_of_materials"),
                Kind::Other("APPLICATION", "application"),
            ]),
        };
        Tab {
            id: id(10_000 + self.tabs_made),
            name,
            kind,
            since,
        }
    }

    /// Prepares the next run, with or without faults. Returns whether it waits by itself.
    pub(super) fn begin(&mut self, faults: bool) -> bool {
        self.run += 1;
        self.requests = 0;
        self.planned.clear();
        self.started.clear();
        self.limited = None;
        self.broken = None;
        self.window_closed = false;
        self.failed_starts = 0;
        self.translation = None;
        self.all_slow = false;
        self.versions = self
            .documents
            .iter()
            .map(|d| d.workspaces.iter().map(|w| w.versions.len() - 1).collect())
            .collect();
        self.jobs.clear();
        self.answered.clear();
        self.stop_at_file = None;
        // Alone in their run, because other faults would hide what these two lead to.
        let alone = match self.random.below(8) {
            0 if faults => {
                // Many pages, and then a request for one of them after the first: the request
                // before the first page asks who is signed in.
                self.page_size = 2;
                let at = 3 + self.random.below(self.pages().div_ceil(2));
                Some((at, Fault::DeleteDuringLimit))
            }
            1 if faults => Some((1, Fault::AllSlow)),
            _ => None,
        };
        let deletes = matches!(alone, Some((_, Fault::DeleteDuringLimit)));
        let wait = faults && (deletes || self.random.one_in(2));
        self.events.push(format!(
            "run {}, faults: {faults}, waits: {wait}, all workspaces: {}",
            self.run, self.all_workspaces
        ));
        if !faults {
            return wait;
        }
        if let Some(planned) = alone {
            self.planned.push(planned);
            return wait;
        }
        for _ in 0..=self.random.below(4) {
            // While the lists are read, or anywhere in the run.
            let most = if self.random.one_in(2) {
                self.lists()
            } else {
                self.work() / 2
            };
            let at = 1 + self.random.below(most);
            let fault = self.any_fault();
            self.planned.push((at, fault));
        }
        self.planned.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        if self.random.one_in(6) {
            let most = 10 * self.items() + 1;
            let steps = self.random.below(most);
            self.stop_at_file = Some(steps);
            self.events
                .push(format!("  stops at step {steps} of writing files"));
        }
        wait
    }
    fn any_fault(&mut self) -> Fault {
        match self.random.below(10) {
            0 => Fault::Limit {
                seconds: self.random.pick(&[30, 600, 3000, 7200]),
                stated: true,
            },
            1 => Fault::Limit {
                seconds: self.random.pick(&[30, 600, 7200]),
                stated: false,
            },
            2 | 3 => Fault::Broken {
                status: self.random.pick(&[Some(500), Some(503), None]),
                seconds: self.random.pick(&[3, 20, 300, 5 * 3600, FOR_GOOD]),
                one_tab: self.random.one_in(3),
            },
            4 => Fault::Window {
                failed_starts: self.random.below(2),
            },
            5 => {
                let translations = [
                    Translation::Slow { polls: 5 },
                    Translation::Slow { polls: 30 },
                    // Longer than the 10 minutes an export waits for it.
                    Translation::Slow { polls: 1000 },
                    Translation::Failed,
                    Translation::Limited { for_all: false },
                    Translation::Limited { for_all: true },
                ];
                Fault::Translation(self.random.pick(&translations))
            }
            6 | 7 => Fault::Edit {
                new_tab: self.random.one_in(2),
            },
            8 => Fault::Delete {
                to_trash: self.random.one_in(2),
            },
            _ => Fault::Stop,
        }
    }
    /// The place of an own document that still exists.
    fn any_document(&mut self) -> Option<usize> {
        let own: Vec<usize> = (0..self.documents.len())
            .filter(|n| self.documents[*n].is_exported())
            .collect();
        if own.is_empty() {
            None
        } else {
            Some(self.random.pick(&own))
        }
    }
    pub(super) fn start(&mut self, fault: Fault) {
        let now = self.clock.monotonic();
        let mut target = String::new();
        match fault {
            Fault::Limit { seconds, stated } => {
                self.limited = Some(Limited {
                    until: now + Duration::from_secs(seconds),
                    stated,
                });
            }
            Fault::Broken {
                status,
                seconds,
                one_tab,
            } => {
                let mut part = None;
                if one_tab {
                    if let Some(n) = self.any_document() {
                        let tabs = &self.documents[n].tabs;
                        if !tabs.is_empty() {
                            let tab = &tabs[self.random.below(tabs.len())];
                            target = format!(" for tab {} of document {n}", tab.id);
                            part = Some(format!("/e/{}", tab.id));
                        }
                    }
                }
                self.broken = Some(Broken {
                    until: now + Duration::from_secs(seconds),
                    status,
                    part,
                });
            }
            Fault::Window { failed_starts } => {
                self.window_closed = true;
                self.failed_starts = failed_starts;
            }
            Fault::Translation(translation) => self.translation = Some(translation),
            Fault::Edit { new_tab } => {
                if let Some(n) = self.any_document() {
                    let mut document = self.documents.remove(n);
                    let workspace = self.random.below(document.workspaces.len());
                    let version = self.edit(&mut document, workspace, new_tab);
                    self.documents.insert(n, document);
                    target = format!(
                        " of document {n}, workspace {workspace}, now {}",
                        revision(version)
                    );
                }
            }
            Fault::Delete { to_trash } => {
                if let Some(n) = self.any_document() {
                    self.documents[n].gone = true;
                    self.documents[n].in_trash = to_trash;
                    target = format!(" of document {n}");
                }
            }
            Fault::DeleteDuringLimit => {
                self.limited = Some(Limited {
                    until: now + Duration::from_secs(self.random.pick(&[600, 7200])),
                    stated: true,
                });
                // The first one, so that all others move up.
                if let Some(n) = self.documents.iter().position(AccountDocument::is_exported) {
                    self.documents[n].gone = true;
                    target = format!(" of document {n}");
                }
            }
            Fault::AllSlow => self.all_slow = true,
            Fault::Stop => self.cancel.store(true, Ordering::Relaxed),
        }
        self.events
            .push(format!("  request {}: {fault:?}{target}", self.requests));
        self.started.push(fault);
    }

    /// Tabs to save, also those of documents that are deleted or not the account's. A tab counts
    /// once for each workspace that has it.
    pub(super) fn items(&self) -> usize {
        let mut items = 0;
        for document in &self.documents {
            for workspace in document.looked_at(self.all_workspaces) {
                let version = workspace.version();
                items += document
                    .tabs
                    .iter()
                    .filter(|tab| tab.is_saved() && document.has(tab, version))
                    .count();
            }
        }
        items
    }
    /// Workspaces to save, also those of documents that are deleted or not the account's.
    fn workspaces(&self) -> usize {
        self.documents
            .iter()
            .map(|document| document.looked_at(self.all_workspaces).len())
            .sum()
    }
    /// Requests for the workspaces of a document: one for each, or none.
    fn searches(&self) -> usize {
        if self.all_workspaces {
            self.documents.len()
        } else {
            0
        }
    }
    /// Pages of the account's own list and of each folder: one for each, and one more for every
    /// full page. An entry is in at most two of these lists.
    fn pages(&self) -> usize {
        let folders = self.folders.len();
        folders + 1 + 2 * (self.documents.len() + folders) / self.page_size
    }
    /// The most requests before any item, without a fault: who is signed in (twice), the pages,
    /// the workspaces of each document, and the revision and the tabs of each workspace, both once
    /// more before its first drawing.
    fn lists(&self) -> usize {
        2 + self.pages() + self.searches() + 4 * self.workspaces()
    }
    /// The most requests of a run without a fault.
    pub(super) fn work(&self) -> usize {
        self.lists() + ITEM * self.items()
    }
    /// The most requests this run may send, with the faults so far.
    ///
    /// Without a fault: [`Account::work`]. Each fault may then add two things.
    ///
    /// 1. Repeated work. A fault makes the export wait at most once, and pause once more when its
    ///    end falls between two tries. After each of these the export may read again: the pages, the
    ///    revision of each workspace (for each item when that is refused), one list of tabs, and one
    ///    item from its start.
    /// 2. Refused requests. A limit without a time is asked about after 1, 2, 4, 8, 16, 32, and 60
    ///    minutes, so 10 are enough for 2 hours. While nothing works, an export that does not wait
    ///    may try each page, and two calls for each workspace and each item. One that waits asks once
    ///    a minute. A translation is asked about 20 times in 40 seconds, and then every 10 seconds
    ///    up to 10 minutes: under 80 times.
    fn budget(&self) -> usize {
        let listed = self.pages() + self.searches() + self.workspaces() + self.items();
        let repeated = 2 * (listed + 2 * self.workspaces() + ITEM + 2);
        let refused = |fault: &Fault| match *fault {
            Fault::Limit { .. }
            | Fault::DeleteDuringLimit
            | Fault::Translation(Translation::Limited { .. }) => 10,
            Fault::AllSlow => 80 * self.items(),
            Fault::Broken { seconds, .. } => 2 * TRIES * listed + seconds as usize / 60 + 2,
            Fault::Translation(Translation::Slow { .. }) => 80,
            Fault::Window { .. } => 2,
            _ => 0,
        };
        let faults: usize = self.started.iter().map(|f| repeated + refused(f)).sum();
        self.work() + faults
    }

    fn reply(&mut self, path: &str, query: &str) -> Result<Response, String> {
        self.requests += 1;
        let requests = self.requests;
        while let Some((_, fault)) = self.planned.pop_if(|(at, _)| *at <= requests) {
            self.start(fault);
        }
        let budget = self.budget();
        assert!(
            self.requests <= budget,
            "more than {budget} requests: {path}"
        );
        self.refusal(path)
            .or_else(|| {
                self.answered.push(path.to_owned());
                self.answer(path, query)
            })
            .unwrap()
    }
    /// The answer while a fault lasts.
    fn refusal(&self, path: &str) -> Answer {
        if self.window_closed {
            return closed_window();
        }
        let now = self.clock.monotonic();
        if let Some(limited) = self.limited.as_ref().filter(|l| now < l.until) {
            return if limited.stated {
                limit((limited.until - now).as_secs().max(1))
            } else {
                answer(429, String::new(), None)
            };
        }
        let broken = self.broken.as_ref().filter(|b| {
            now < b.until
                && b.part
                    .as_ref()
                    .is_none_or(|part| path.contains(part.as_str()))
        })?;
        match broken.status {
            Some(status) => answer(status, String::new(), None),
            None => Some(Err("page script failed: TypeError: Failed to fetch".into())),
        }
    }
    /// The answer when nothing is wrong.
    pub(super) fn answer(&mut self, path: &str, query: &str) -> Answer {
        let not_found = || answer(404, String::new(), None);
        let json = |value: Value| answer(200, value.to_string(), None);
        let parts: Vec<&str> = path.split('/').skip(1).collect();
        match parts.as_slice() {
            ["users", "sessioninfo"] => json(json!({"id": ME, "name": "Test"})),
            ["documents"] => json(self.page(query)),
            ["translations", job] => {
                let n = job_number(job);
                self.jobs[n].polls = self.jobs[n].polls.saturating_sub(1);
                json(self.job(n))
            }
            ["documents", "d", _, "externaldata", job] => {
                answer(200, self.jobs[job_number(job)].content.clone(), None)
            }
            ["documents", "d", document_id, "workspaces"] => {
                assert!(self.all_workspaces, "not asked for: {path}");
                let document = self.documents.iter().find(|d| d.id == *document_id);
                let document = document.unwrap();
                assert!(document.own, "asked for someone else's document: {path}");
                if document.gone {
                    return not_found();
                }
                let rows = document.workspaces.iter().rev();
                json(
                    rows.map(|w| json!({"id": w.id, "name": w.name, "type": "workspace"}))
                        .collect(),
                )
            }
            [kind, "d", document_id, at, state, rest @ ..] => {
                let document = self
                    .documents
                    .iter()
                    .find(|document| document.id == *document_id)
                    .unwrap();
                assert!(document.own, "asked for someone else's document: {path}");
                if document.gone {
                    return not_found();
                }
                let version: usize = if *at == "m" {
                    state[1..].parse().unwrap()
                } else {
                    let mut looked_at = document.looked_at(self.all_workspaces).iter();
                    let workspace = looked_at.find(|workspace| workspace.id == *state);
                    workspace.expect("a workspace to save").version()
                };
                let mut tabs = document
                    .tabs
                    .iter()
                    .filter(|tab| document.has(tab, version));
                let (tab, rest) = match rest {
                    ["currentmicroversion"] => {
                        return json(json!({"microversion": revision(version)}))
                    }
                    ["elements"] => return json(tabs.map(Tab::row).collect()),
                    ["e", tab_id, rest @ ..] => (tabs.find(|tab| tab.id == *tab_id), rest),
                    _ => panic!("unexpected request: {path}"),
                };
                let Some(tab) = tab else {
                    return not_found();
                };
                let shape = matches!(tab.kind, Kind::PartStudio { shape: true });
                let mark = tab.mark(version);
                match (*kind, rest) {
                    ("blobelements", []) => answer(200, tab.content(version), None),
                    (_, ["translations"] | ["export", "step"]) => {
                        let content = tab.content(version);
                        json(self.translate(content))
                    }
                    (_, ["features"]) => {
                        let feature = if shape {
                            json!({"featureType": "extrude", "featureId": "f",
                                "parameters": [{"parameterId": "operationType", "value": "NEW"}]})
                        } else {
                            json!({"featureType": "newSketch", "featureId": "f"})
                        };
                        json(json!({"features": [feature], "state": mark}))
                    }
                    ("parts", []) if shape => json(json!([{"partId": "p"}])),
                    ("parts", []) => json(json!([])),
                    // Onshape has no configuration for some tabs.
                    (_, ["configuration"]) if !shape => not_found(),
                    _ => json(json!({"state": mark})),
                }
            }
            _ => panic!("unexpected request: {path}"),
        }
    }
    /// One page of the account's own list, or of the folder that the query names.
    fn page(&self, query: &str) -> Value {
        let field = |name: &str| query.split('&').find_map(|part| part.strip_prefix(name));
        let parent = field("parentId=");
        let start: usize = field("offset=").unwrap().parse().unwrap();
        let is_here = |folder: &Option<String>| {
            folder.as_deref() == parent || (parent.is_none() && self.flat)
        };
        let folders = self
            .folders
            .iter()
            .filter(|folder| is_here(&folder.parent))
            .map(|folder| json!({"id": folder.id, "isContainer": true}));
        let documents = self
            .documents
            .iter()
            .filter(|document| is_here(&document.folder) && (!document.gone || document.in_trash))
            .map(|document| {
                json!({"id": document.id, "name": document.name, "trash": document.gone,
                    "owner": {"id": if document.own { ME } else { "someone else" }},
                    "defaultWorkspace": {"id": document.workspaces[0].id}})
            });
        let entries: Vec<Value> = folders.chain(documents).collect();
        let end = entries.len().min(start + self.page_size);
        let items = &entries[start.min(end)..end];
        let next = (end < entries.len()).then(|| {
            let folder = parent.map_or_else(String::new, |id| format!("&parentId={id}"));
            format!("https://cad.onshape.com/api/documents?filter=0&offset={end}&limit=20{folder}")
        });
        json!({"items": items, "next": next})
    }
    /// Starts a translation of the document as it is now.
    fn translate(&mut self, content: String) -> Value {
        let (polls, failure) = match self.translation.take() {
            None if self.all_slow => (1000, None),
            None => (self.random.below(3), None),
            Some(Translation::Slow { polls }) => (polls, None),
            Some(Translation::Failed) => (1, Some("The shape has an error.")),
            Some(Translation::Limited { for_all }) => {
                if for_all {
                    self.limited = Some(Limited {
                        until: self.clock.monotonic() + Duration::from_secs(7200),
                        stated: false,
                    });
                }
                // Failed at once: the limit would also refuse the question about it.
                let reason = if for_all {
                    "Daily limit reached"
                } else {
                    "Size limit reached"
                };
                (0, Some(reason))
            }
        };
        self.jobs.push(Job {
            polls,
            failure,
            content,
        });
        self.job(self.jobs.len() - 1)
    }
    fn job(&self, n: usize) -> Value {
        let job = &self.jobs[n];
        let name = format!("job{n}");
        if job.polls > 0 {
            json!({"id": name, "requestState": "ACTIVE"})
        } else if let Some(reason) = job.failure {
            json!({"id": name, "requestState": "FAILED", "failureReason": reason})
        } else {
            json!({"id": name, "requestState": "DONE", "resultExternalDataIds": [name]})
        }
    }

    /// What must be true after every run. Returns the folder as it is now.
    pub(super) fn check_run(&self, dir: &Path, summary: &Summary, before: &Folder) -> Folder {
        let after = Folder::read(dir);
        for (name, bytes) in &before.files {
            assert!(
                after.files.get(name) == Some(bytes),
                "{name} was changed or lost"
            );
        }
        // A run stopped between a bundle and its STEP file leaves a bundle that the next run finds.
        let new = after.state.len() - before.state.len();
        let most = summary.saved + usize::from(summary.stopped);
        assert!(
            (summary.saved..=most).contains(&new),
            "{} counted as saved, {new} new",
            summary.saved
        );
        let mut names = BTreeSet::new();
        for record in after.state.iter() {
            let own = self
                .documents
                .iter()
                .any(|document| document.own && document.id == record.document);
            assert!(own, "saved someone else's document {}", record.document);
            let name = file_key(&record.path);
            assert!(names.insert(name.clone()), "{name} is recorded twice");
            if let Some(step) = record.step_path.as_ref() {
                let name = file_key(step);
                assert!(names.insert(name.clone()), "{name} is recorded twice");
            }
        }
        let files: BTreeSet<String> = after.files.keys().cloned().collect();
        assert_eq!(names, files, "the records, and the files in the folder");
        self.check_new_content(summary, before, &after);
        self.check_no_early_end(summary);
        self.check_complete(summary, &after);
        after
    }
    /// Each new file has the content of the revision it is recorded at, also after an edit.
    fn check_new_content(&self, summary: &Summary, before: &Folder, after: &Folder) {
        for record in after.state.iter() {
            if before.files.contains_key(&file_key(&record.path)) {
                continue;
            }
            // The next run adds the STEP file that a stopped run did not write.
            if summary.stopped && record.step_path.is_none() {
                continue;
            }
            let tab = self
                .documents
                .iter()
                .flat_map(|document| &document.tabs)
                .find(|tab| tab.id == record.element)
                .unwrap();
            let version = version_of(&record.microversion);
            after.check_content(record, tab, version);
            // Named after the workspace it is from: none for the default one.
            let document = self.documents.iter().find(|d| d.id == record.document);
            let n = record.workspace.as_ref().map_or(0, |id| {
                let mut workspaces = document.unwrap().workspaces.iter();
                workspaces.position(|w| w.id == *id).unwrap()
            });
            assert!(
                n == 0 || self.all_workspaces,
                "not asked for: {}",
                record.element
            );
            assert!(record.workspace.is_none() || n > 0, "the default workspace");
            let workspace = &document.unwrap().workspaces[n];
            assert!(workspace.versions.contains(&version), "r{version}");
            let name = record.path.file_name().unwrap().to_string_lossy();
            assert_eq!(name.contains("workspace "), n > 0, "{name}");
        }
    }
    /// Trouble with single tabs or documents, however many, never ends the run.
    fn check_no_early_end(&self, summary: &Summary) {
        let single = self.started.iter().all(|fault| match fault {
            Fault::Translation(Translation::Limited { for_all }) => !for_all,
            Fault::Translation(_) | Fault::AllSlow | Fault::Edit { .. } | Fault::Delete { .. } => {
                true
            }
            _ => false,
        });
        if single {
            assert_eq!(summary.halted, None, "one tab after another ended the run");
        }
    }
    /// A run that ended by itself and reports no trouble has saved everything there was when it
    /// began, whatever happened on the way.
    fn check_complete(&self, summary: &Summary, folder: &Folder) {
        // After a deletion the rest of the list moves up, and Onshape does not say so. The export
        // allows for that only when it had to wait.
        let moved = self.started.iter().any(|fault| match fault {
            Fault::Delete { to_trash } => !to_trash,
            Fault::DeleteDuringLimit => self.started.len() > 1,
            _ => false,
        });
        // A document that was listed and then deleted is reported as failed.
        let deleted = usize::from(matches!(self.started[..], [Fault::DeleteDuringLimit]));
        let trouble = summary.failed > deleted || summary.folders_not_opened > 0;
        if moved || trouble || summary.stopped || summary.halted.is_some() {
            return;
        }
        for (document, began) in self.documents.iter().zip(&self.versions) {
            if !document.is_exported() {
                continue;
            }
            let workspaces = document.looked_at(self.all_workspaces);
            for (workspace, began) in workspaces.iter().zip(began) {
                // The versions that this workspace was at during the run.
                let versions = &workspace.versions[*began..];
                for tab in &document.tabs {
                    let saved = folder.state.iter().any(|record| {
                        record.element == tab.id
                            && versions.contains(&version_of(&record.microversion))
                    });
                    assert!(
                        saved || !tab.is_saved() || !document.has(tab, versions[0]),
                        "not saved, and not reported: {tab:?} of document {}, workspace {}",
                        document.id,
                        workspace.id
                    );
                }
            }
        }
    }
    /// What must be true after a run without a fault.
    fn check_all_saved(&self, dir: &Path, summary: &Summary, folder: &Folder) {
        let mut items = 0;
        let mut not_saved: BTreeMap<String, usize> = BTreeMap::new();
        for document in self.documents.iter().filter(|d| d.is_exported()) {
            // Workspaces at the same version share its files.
            let versions: BTreeSet<usize> = document
                .looked_at(self.all_workspaces)
                .iter()
                .map(Workspace::version)
                .collect();
            for tab in &document.tabs {
                let mut versions = versions
                    .iter()
                    .filter(|v| document.has(tab, **v))
                    .peekable();
                if let Kind::Other(_, word) = tab.kind {
                    // Once for the document, however many of its workspaces have it.
                    if versions.peek().is_some() {
                        *not_saved.entry(word.to_owned()).or_default() += 1;
                    }
                    continue;
                }
                for version in versions {
                    items += 1;
                    let current = revision(*version);
                    let records: Vec<_> = folder
                        .state
                        .iter()
                        .filter(|record| {
                            record.document == document.id
                                && record.element == tab.id
                                && record.microversion == current
                        })
                        .collect();
                    assert_eq!(records.len(), 1, "records at {current} of {tab:?}");
                    folder.check_content(records[0], tab, *version);
                }
            }
        }
        assert_eq!(summary.halted, None);
        assert!(!summary.stopped);
        assert_eq!(summary.saved + summary.skipped, items);
        assert_eq!((summary.renamed, summary.failed), (0, 0));
        assert_eq!(summary.not_saved, not_saved);
        assert_eq!(summary.folders_not_opened, 0);
        let state_file = dir.join("state.json");
        if state_file.is_file() {
            let report = verify(&state_file).unwrap();
            assert!(report.ok(), "{report:?}");
        }
    }
}
impl Drop for Account<'_> {
    fn drop(&mut self) {
        if thread::panicking() && self.run > 0 {
            eprintln!(
                "LIFEBOAT_SEEDS={0}-{0} repeats this: {1} documents, {2} folders\n{3}",
                self.seed,
                self.documents.len(),
                self.folders.len(),
                self.events.join("\n")
            );
        }
    }
}
fn job_number(job: &str) -> usize {
    job.strip_prefix("job").unwrap().parse().unwrap()
}

impl Transport for Account<'_> {
    fn set_cancel(&mut self, cancel: Arc<AtomicBool>) {
        // Also without a stop: one left from the run before must not count these steps.
        let stop = self.stop_at_file.take().map(|step| (step, cancel.clone()));
        fault::CANCEL.with(|slot| *slot.borrow_mut() = stop);
        self.cancel = cancel;
    }
    fn alive(&mut self) -> bool {
        !self.window_closed
    }
    fn restart(&mut self) -> Result<(), String> {
        if self.failed_starts > 0 {
            self.failed_starts -= 1;
            return Err("The browser did not start.".into());
        }
        self.window_closed = false;
        Ok(())
    }
    fn download_origin(
        &mut self,
        _: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        let result = self.reply(path, "");
        write_download(&result, output);
        result
    }
    fn call(
        &mut self,
        _: &str,
        path: &str,
        query: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.reply(path, query)
    }
}

/// The output folder: what is recorded, and each file but the export's own.
pub(super) struct Folder {
    pub(super) state: resume::State,
    files: BTreeMap<String, Vec<u8>>,
}
/// A file's name, equal for names that some disks take for the same.
fn file_key(path: &Path) -> String {
    name_key::key(&path.file_name().unwrap().to_string_lossy())
}
impl Folder {
    pub(super) fn read(dir: &Path) -> Self {
        let dir = output_folder(dir).unwrap();
        let mut state = resume::load(Some(&dir.join("state.json"))).unwrap();
        assert_eq!(state.notice, None);
        resume::recover(&dir, &mut state);
        let shapes: Vec<Value> = std::fs::read(dir.join("state.json.shapes"))
            .map(|bytes| serde_json::from_slice(&bytes).unwrap())
            .unwrap_or_default();
        let shapes: BTreeSet<_> = shapes
            .iter()
            .filter_map(|shape| shape["step"]["path"].as_str())
            .map(|path| file_key(Path::new(path)))
            .collect();
        let mut files = BTreeMap::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy();
            if OWN_FILES.contains(&&*name) || name.ends_with(".history.html") {
                continue;
            }
            // Saved before its history, which is not saved yet, or is saved at a later revision.
            let recorded = |record: &resume::Record| {
                let step = record.step_path.as_deref().map(file_key);
                file_key(&record.path) == file_key(&path) || step == Some(file_key(&path))
            };
            if shapes.contains(&file_key(&path)) && !state.iter().any(|record| recorded(record)) {
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            let other = files.insert(file_key(&path), bytes);
            assert!(other.is_none(), "{name} differs from another only in case");
        }
        Self { state, files }
    }
    /// Whether an uploaded file is recorded as this bundle's STEP file. This must never happen.
    fn mistaken(&self, record: &resume::Record) -> bool {
        record.step_path.as_ref().is_some_and(|step| {
            let step = file_key(step);
            self.state
                .iter()
                .any(|other| other.uploaded && file_key(&other.path) == step)
        })
    }
    fn check_content(&self, record: &resume::Record, tab: &Tab, version: usize) {
        let content = tab.content(version).into_bytes();
        let saved = &self.files[&file_key(&record.path)];
        let Kind::PartStudio { shape } = tab.kind else {
            assert!(*saved == content, "wrong content of {tab:?}");
            assert_eq!(record.step_path, None);
            return;
        };
        let member = |name: &str| {
            bundle::read_member(&record.path, &format!("partstudios/{}/{name}", tab.id)).unwrap()
        };
        for name in ["features.json", "sketches.json", "variables.json"] {
            let value: Value = serde_json::from_slice(&member(name).unwrap()).unwrap();
            assert_eq!(value["state"], tab.mark(version), "{name} of {tab:?}");
        }
        let step = shape.then_some(content);
        assert!(member("export.step") == step, "wrong STEP in {tab:?}");
        assert!(
            !self.mistaken(record),
            "an uploaded file is the STEP file of {tab:?}"
        );
        let beside = record.step_path.as_ref().map(|p| &self.files[&file_key(p)]);
        assert!(beside == step.as_ref(), "wrong STEP file of {tab:?}");
    }
}

fn check_account(seed: u64) {
    let dir = tmp_dir("random-account");
    let clock = TestClock::new();
    let mut account = Account::new(seed, &clock);
    let mut folder = Folder::read(&dir);
    // The same number of seeds ends with each choice. The runs with faults switch between them.
    let all_workspaces = seed % 2 == 0;
    for _ in 0..=account.random.below(3) {
        let choice = account.random.one_in(2);
        account.all_workspaces = choice;
        account.maybe_branch(true);
        let wait = account.begin(true);
        let result = run_all(&dir, &mut account, &clock, wait, choice);
        folder = account.check_run(&dir, &result.summary, &folder);
        // Longer than the 24 hours and 10 minutes after a limit of a day.
        clock.sleep(Duration::from_secs(25 * 3600));
    }

    account.all_workspaces = all_workspaces;
    let wait = account.begin(false);
    let result = run_all(&dir, &mut account, &clock, wait, all_workspaces);
    folder = account.check_run(&dir, &result.summary, &folder);
    account.check_all_saved(&dir, &result.summary, &folder);

    // A new workspace at a saved version downloads nothing.
    account.maybe_branch(false);
    let wait = account.begin(false);
    let result = run_all(&dir, &mut account, &clock, wait, all_workspaces);
    let again = account.check_run(&dir, &result.summary, &folder);
    account.check_all_saved(&dir, &result.summary, &again);
    assert_eq!(result.summary.saved, 0);
    assert_eq!(again.files.len(), folder.files.len());
    for path in &account.answered {
        let is_list = path == "/users/sessioninfo"
            || path == "/documents"
            || (all_workspaces && path.ends_with("/workspaces"))
            || path.ends_with("/currentmicroversion")
            || path.ends_with("/elements");
        assert!(is_list, "asked again for {path}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// FROM-TO, both included.
pub(super) fn seed_range(text: &str) -> Option<(u64, u64)> {
    let (from, to) = text.split_once('-')?;
    let (from, to) = (from.trim().parse().ok()?, to.trim().parse().ok()?);
    (from <= to).then_some((from, to))
}

#[test]
fn random_accounts_are_saved_whole_after_random_faults() {
    let (from, to) = match std::env::var("LIFEBOAT_SEEDS") {
        Ok(text) => seed_range(&text).expect("LIFEBOAT_SEEDS must be FROM-TO, such as 1-500"),
        Err(_) => (1, SEEDS),
    };
    thread::scope(|scope| {
        for worker in 0..WORKERS {
            scope.spawn(move || {
                for seed in (from..=to).skip(worker).step_by(WORKERS) {
                    check_account(seed);
                }
            });
        }
    });
}
