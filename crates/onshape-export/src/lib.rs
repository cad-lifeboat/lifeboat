use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
mod account_check;
mod arriving;
mod assembly;
mod beside;
mod browser;
mod bundle;
mod choose;
mod configurations;
mod definitions;
mod disk;
mod document_info;
mod documents;
mod drawing;
mod drawing_formats;
mod empty;
pub use empty::empty_tabs_text;
mod fetch;
mod files;
mod folders;
mod helper;
mod history_page;
mod history_savings;
mod kinds;
mod limits;
mod linked;
pub use linked::{linked_documents_text, LinkedDocuments};
mod links;
mod more_configurations;
mod moved;
#[cfg(test)]
mod moved_tests;
mod name_key;
mod named_versions;
mod old_histories;
#[cfg(test)]
mod old_histories_tests;
pub mod overview;
mod parts;
mod run_log;
mod saved_sign_in;
mod shape_formats;
mod studios;
mod summary_page;
mod text;
pub use text::join_list;
mod resume;
#[cfg(test)]
mod test_support;
mod time;
mod translation;
mod unchanged;
mod verify;
pub use account_check::{check_account, check_account_with_transport};
use beside::Beside;
pub use browser::{find_browser, show_browser, BrowserCleanup, WindowGeometry, WindowRect};
pub use choose::{
    list_documents, list_documents_with_transport, Choice, DocumentChoices, ListedDocument,
};
pub use disk::NOT_ANSWERING;
pub use documents::not_opened_text;
pub use drawing_formats::DrawingFormats;
pub use fetch::{Clock, Fetcher, Response, Sink, SystemClock, Transport, LIMIT_REACHED};
pub use files::not_saved_text;
pub use folders::{sorts_into_folders, Folders};
pub use helper::look_into;
pub use history_page::{make_history_pages, HistoryPages, NotMade};
use kinds::{Aside, Kind};
pub use links::{parse_link, parse_pasted_links, valid_host, whole_documents, Link};
pub use more_configurations::{more_configurations_text, MoreConfigurations};
pub use named_versions::NamedVersions;
pub use resume::in_use as progress_in_use;
pub use run_log::FAILED_LIST;
pub use shape_formats::ShapeFormats;
pub use summary_page::find as summary_page_in;
use time::utc_now;
#[cfg(test)]
use verify::verify;
use verify::SideFile;
pub use verify::{
    check_folder, verify_folder, BadFile, Fault, FileList, FolderCheck, VerifyReport,
};
pub const BUNDLE_SCHEMA: &str = "onshape-bundle/1";
#[derive(Serialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Step {
        text: String,
    },
    /// `total` is 0 until every document was looked at, because the number of items is unknown.
    Progress {
        n: usize,
        total: usize,
    },
    /// Transport attempts, including retries and sign-in probes; chunks are not new attempts.
    Request {
        count: u32,
    },
    /// Daily allowance reported by Onshape; absent headers produce no event.
    Allowance {
        day: String,
        remaining: u64,
        low: bool,
        dropping_fast: bool,
    },
    SignInNeeded,
    /// Internal, never sent to the caller of an export; it ends up in the overview.
    /// What the export waits for: `onshape`, `network`, `sign_in`, a kind of [`overview::Wait`], or
    /// empty when the wait is over.
    Waiting {
        cause: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        until: Option<String>,
    },
    /// Internal, never sent to the caller of an export: another program holds the export.
    Held {
        reason: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        until: Option<String>,
    },
    /// Internal, never sent to the caller of an export: what is left of Onshape's limits.
    Limits(Vec<overview::Limit>),
    /// Internal, never sent to the caller of an export: the browser window is open again.
    BrowserOpened,
    /// What is done right now, for a window: see [`overview::Now`]. The command line leaves it out.
    Now(overview::Now),
    /// Internal, never sent to the caller of an export.
    /// The short pauses did not help, so a longer break for Onshape's limit begins.
    LongBreak,
    /// Internal, never sent to the caller of an export: the person had paused it for this long.
    Idle(Duration),
    /// Where the export is, for a window: see [`overview::Overview`]. The command line leaves it out.
    Overview(Box<overview::Overview>),
    /// The account's document list was read to its end: counts only, before anything is exported.
    Listed {
        /// Documents to export.
        documents: usize,
        /// Of those, the ones a company or school owns. Only when they were asked for.
        #[serde(skip_serializing_if = "Option::is_none")]
        company: Option<usize>,
        /// The Onshape address of the list, when it is not cad.onshape.com.
        #[serde(skip_serializing_if = "Option::is_none")]
        host: Option<String>,
        /// Left out because another account owns them.
        not_owned: usize,
        /// Left out because they are in the trash.
        trashed: usize,
        /// Folders found; what is in them is counted above.
        folders: usize,
        /// Folders that could not be opened, so documents in them may be missing.
        folders_not_opened: usize,
    },
    Paused {
        until: String,
    },
    Saved {
        path: PathBuf,
    },
    /// The saved files were checked at the end of the export.
    Checked {
        /// Files looked at.
        checked: usize,
        /// Files that were missing or damaged, and were saved once more.
        not_right: usize,
        /// Tabs whose files are still not right. Each is listed as a failure.
        not_repaired: usize,
    },
    NoStep {
        part_studio: String,
    },
    /// A Part Studio whose history has its end mark before the last step. Onshape's STEP file, and
    /// so the saved one, holds only the steps before it. The saved history has the finished shape.
    EndMark {
        document: String,
        tab: String,
        /// Steps before the end mark.
        step: usize,
        /// Steps in all.
        steps: usize,
        link: String,
    },
    Error {
        plain: String,
    },
    /// One document or tab that was not saved. An `Error` with the same reason, or one that ends
    /// the run, follows it.
    FailedItem {
        document: String,
        /// Empty when the whole document failed.
        tab: String,
        reason: String,
        link: String,
    },
    Finished {
        renamed: usize,
        skipped: usize,
        saved: usize,
        failed: usize,
        stopped: bool,
        /// Why the run halted: a fixed code, never the message. Absent otherwise.
        #[serde(skip_serializing_if = "Option::is_none")]
        halted: Option<&'static str>,
        /// Folders that could not be opened, so documents in them may be missing.
        folders_not_opened: usize,
        /// Tabs left out, counted per type. The type cannot be saved, or saving it is turned off. Absent when none.
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        not_saved: BTreeMap<String, usize>,
        /// Tabs with nothing in them. No STEP file is saved for them. Absent when none.
        #[serde(skip_serializing_if = "is_zero")]
        empty_tabs: usize,
        /// Tabs whose configurations all came back with the default shape, so none was saved.
        /// Absent when none.
        #[serde(skip_serializing_if = "is_zero")]
        same_shape_tabs: usize,
        /// Saved designs that use documents which are not in the backup, or not at the revision
        /// that is used. A note, never a failure. Absent when none.
        #[serde(skip_serializing_if = "Option::is_none")]
        linked_documents: Option<LinkedDocuments>,
        /// Configurations in Onshape that are not in the output folder, of all tabs saved there.
        /// Absent when every one is saved.
        #[serde(skip_serializing_if = "Option::is_none")]
        configurations: Option<MoreConfigurations>,
    },
}
fn is_zero(n: &usize) -> bool {
    *n == 0
}
/// Prepare a selected output folder for filesystem operations.
pub fn output_folder(path: &Path) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        bundle::windows_output_path(&path.to_string_lossy()).map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        Ok(path.to_path_buf())
    }
}

/// The name of `path` below the folder `root`, with "/", or None outside it. Windows knows two
/// forms of the same path, and an earlier version may have noted the other one.
pub(crate) fn below_folder(path: &Path, root: &Path) -> Option<String> {
    let path = output_folder(path).ok()?;
    let name = path.strip_prefix(output_folder(root).ok()?).ok()?;
    let parts: Vec<_> = name.iter().map(|part| part.to_string_lossy()).collect();
    Some(parts.join("/"))
}

#[derive(Clone)]
pub struct Options {
    pub profile_dir: PathBuf,
    pub out_dir: PathBuf,
    pub state_file: Option<PathBuf>,
    /// Minimum time between transport attempt starts, including retries and downloads.
    pub min_interval: Duration,
    /// The same time in milliseconds, when it may change while the export runs. It then replaces
    /// `min_interval`, from the next request on.
    pub live_interval: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// Wait and carry on when Onshape's request allowance runs out, the connection is lost, or the
    /// browser window is closed, instead of stopping.
    pub wait_for_allowance: bool,
    pub headless: bool,
    /// Leave the browser open, with its sign-in, when the export ends for whatever reason.
    /// `browser_cleanup` closes it when the app quits.
    pub keep_browser_open: bool,
    /// When Onshape asks to sign in, try once with the password that this browser has saved. It is
    /// never read. Off here; the window has it on.
    pub saved_sign_in: bool,
    /// While this is true, nothing is asked of Onshape. The browser stays as it is.
    pub pause: Option<Arc<AtomicBool>>,
    /// Another program on this computer holds the export with this file: see `docs/hold.md`.
    pub hold_file: Option<PathBuf>,
    pub window_geometry: Option<WindowGeometry>,
    pub save_step: bool,
    /// Also save the list of parts and mates of each assembly, as JSON beside its STEP file. One
    /// more request for each assembly. Only with `save_step`.
    pub assembly_definitions: bool,
    /// Also save the properties of all parts, and the parts list of each assembly, as CSV files
    /// that a spreadsheet opens. At most one more request for each tab.
    pub part_properties: bool,
    /// Save the STEP file of every Part Studio, and everything else that Onshape gives out quickly,
    /// before the first history. Onshape allows only about 100 histories, then it needs hours. Only
    /// with `save_step` and `wait_for_allowance`.
    pub shapes_first: bool,
    /// Also save one STEP file for each configuration of a Part Studio or assembly, at most 50 for
    /// each tab. Each is one more translation. Only with `save_step`.
    pub configurations: bool,
    /// Save drawing tabs as PDF. Each drawing costs several requests.
    pub save_drawings: bool,
    /// Formats to save each drawing in beside PDF, one more translation each. Only with
    /// `save_drawings`.
    pub drawing_formats: DrawingFormats,
    /// Formats to save each Part Studio and assembly in beside STEP, one more translation each.
    /// Only with `save_step`.
    pub shape_formats: ShapeFormats,
    /// Also save the workspaces of each document beside its default one. Only for [`export_all`]:
    /// a link names its workspace. Costs one more request for each document, and two more for each
    /// workspace found, beside what its tabs need.
    pub all_workspaces: bool,
    /// Save what each document is (name, versions, tabs, and more) in a small file of its own.
    /// Costs up to two requests for each new or changed document.
    pub document_info: bool,
    /// The documents to take, and their order. Only for [`export_all`].
    pub documents: Choice,
    /// Sort the files into folders: one for each document, inside its Onshape folders.
    pub folders: Folders,
    /// `out_dir` is the folder of one document, so file names leave the document's name out.
    own_folder: bool,
    /// Also the documents that a company or school owns and the account can open. Only for
    /// [`export_all`].
    pub company_documents: bool,
    /// Also save the tabs of other documents that saved assemblies and Part Studios use, at the
    /// revision they use, and what those use in turn. They come after the documents themselves,
    /// and their histories last. Costs up to three requests for each such document, and what the
    /// tabs need.
    pub linked_documents: bool,
    /// The Onshape address whose list [`export_all`] reads: `<name>.onshape.com`. None is
    /// cad.onshape.com.
    pub host: Option<String>,
    /// Also save the STEP files, drawings, and uploaded files of named versions, after the current
    /// state of all documents. No histories of versions. Costs one request
    /// for each document, one for each version that is new, and what its tabs need.
    pub named_versions: NamedVersions,
    pub browser_cleanup: Option<Arc<BrowserCleanup>>,
}
impl Options {
    pub fn new(profile_dir: PathBuf, out_dir: PathBuf) -> Self {
        Self {
            profile_dir,
            out_dir,
            state_file: None,
            min_interval: Duration::from_secs(2),
            live_interval: None,
            wait_for_allowance: false,
            headless: false,
            keep_browser_open: false,
            saved_sign_in: false,
            pause: None,
            hold_file: None,
            window_geometry: None,
            save_step: true,
            assembly_definitions: false,
            part_properties: false,
            shapes_first: false,
            configurations: false,
            save_drawings: true,
            drawing_formats: DrawingFormats::default(),
            shape_formats: ShapeFormats::default(),
            all_workspaces: false,
            document_info: false,
            documents: Choice::default(),
            folders: Folders::Unused,
            own_folder: false,
            company_documents: false,
            linked_documents: false,
            host: None,
            named_versions: NamedVersions::None,
            browser_cleanup: None,
        }
    }
    /// Where a try to sign in is noted, when one is wanted.
    fn tried_sign_in(&self) -> Option<saved_sign_in::Tried> {
        self.saved_sign_in
            .then(|| saved_sign_in::Tried::of(&self.profile_dir))
    }
}
#[derive(Default, Debug)]
pub struct Summary {
    pub halted: Option<String>,
    pub failure_reasons: std::collections::BTreeMap<&'static str, usize>,
    pub saved: usize,
    pub failed: usize,
    pub skipped: usize,
    pub renamed: usize,
    pub stopped: bool,
    /// Saved files looked at by the check at the end of the export.
    pub checked: usize,
    /// Of those, the files that were missing or damaged.
    pub not_right: usize,
    /// Folders Onshape would not list, so documents in them may be missing.
    pub folders_not_opened: usize,
    /// Tabs left out, counted per type. The type cannot be saved, or saving it is turned off.
    pub not_saved: BTreeMap<String, usize>,
    /// Tabs with nothing in them. They are not counted as saved or as failed.
    pub empty_tabs: usize,
    /// Tabs whose configurations all came back with the default shape, so none was saved.
    pub same_shape_tabs: usize,
    /// Saved designs that use documents which the backup lacks. None when there are none.
    pub linked_documents: Option<LinkedDocuments>,
    /// Configurations in Onshape that are not in the output folder. None when every one is saved.
    pub configurations: Option<MoreConfigurations>,
}
// Classify at the halt site, before adding any user-facing context.
#[derive(Clone, Copy)]
enum HaltCode {
    Limit,
    DiskFull,
    BrowserClosed,
    Network,
    ListIncomplete,
    Other,
}
impl HaltCode {
    fn refusal(error: &str) -> Self {
        if error.starts_with("Could not reach Onshape")
            || error.starts_with("Onshape is unavailable")
        {
            Self::Network
        } else {
            Self::Other
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Limit => "limit",
            Self::DiskFull => "disk_full",
            Self::BrowserClosed => "browser_closed",
            Self::Network => "network",
            Self::ListIncomplete => "list_incomplete",
            Self::Other => "other",
        }
    }
}

fn summary_outcome(summary: &Summary, halt_code: HaltCode) -> String {
    let state = if summary.stopped {
        "stopped".to_owned()
    } else if summary.halted.is_some() {
        format!("halted={}", halt_code.as_str())
    } else {
        "finished".to_owned()
    };
    let not_saved = if summary.not_saved.is_empty() {
        String::new()
    } else {
        let counts: Vec<_> = summary
            .not_saved
            .iter()
            .map(|(kind, count)| format!("{kind}:{count}"))
            .collect();
        format!("not_saved={};", counts.join(","))
    };
    let empty = match summary.empty_tabs {
        0 => String::new(),
        tabs => format!("empty_tabs={tabs};"),
    };
    let same_shape = match summary.same_shape_tabs {
        0 => String::new(),
        tabs => format!("same_shape_tabs={tabs};"),
    };
    format!(
        "summary saved={};failed={};skipped={};renamed={};{not_saved}{empty}{same_shape}{state}",
        summary.saved, summary.failed, summary.skipped, summary.renamed,
    )
}

/// The text with exactly one period at its end.
fn sentence(text: &str) -> String {
    format!("{}.", text.trim_end_matches('.'))
}
impl Summary {
    fn record_failure(&mut self, error: &str) {
        let reason = if disk::is_full(error) {
            "the output disk is full. Free some space or choose another folder."
        } else if error == disk::UNAVAILABLE {
            "the output folder was no longer available. Reconnect the disk or network folder."
        } else if error.starts_with(documents::NO_WORKSPACE) {
            "Onshape's list gave no workspace for the document. Open it in Onshape and export it with its link."
        } else if error.starts_with("A saved file was ") {
            "a saved file was still missing or damaged after it was saved again. Check the disk, then run the export again."
        } else if error.starts_with(documents::NOT_LISTED) {
            "the other workspaces of the document could not be listed, so they are missing. Run the export again to retry."
        } else if error.starts_with(fetch::NOT_FOUND) {
            "Onshape couldn't find the document. The link may be wrong, the document may have been deleted, or it isn't shared with the Onshape account you're signed in as. Open the link in a browser to check."
        } else if error.contains("refused access") {
            "Onshape refused access: the Onshape account you're signed in as has no access to the document."
        } else if error.contains("Could not reach Onshape") {
            "Onshape could not be reached. Check your connection."
        } else if error.contains("Onshape is unavailable") {
            "Onshape was not available. Try again later."
        } else if error.contains("document link") {
            "the link is not an Onshape document link. Copy it from the address bar."
        } else {
            "another error. lifeboat-onshape-failed.txt in the output folder has the reason for each."
        };
        *self.failure_reasons.entry(reason).or_default() += 1;
    }

    /// Counted guidance without names for the window and saved job result.
    pub fn failure_guidance(&self) -> String {
        self.failure_reasons
            .iter()
            .map(|(reason, count)| format!("{count} failed: {reason}"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}
static PROFILES: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
pub fn delete_profile(p: &Path) -> std::io::Result<()> {
    let profiles = PROFILES.lock().unwrap();
    let p = std::fs::canonicalize(p)?;
    if profiles.contains(&p) || profile_in_use(&p) || browser_running(&p) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "The browser is still open.",
        ));
    }
    std::fs::remove_dir_all(p)
}
fn browser_running(p: &Path) -> bool {
    for _ in 0..4 {
        match browser::probe_port_timeout(p, Duration::from_millis(250)) {
            browser::Probe::Ours(_) => return true,
            browser::Probe::Gone => return false,
            browser::Probe::Unclear => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    // Still unclear: only an open port counts. A file left by a crash must not block exports.
    std::fs::read_to_string(p.join("DevToolsActivePort"))
        .ok()
        .and_then(|s| s.lines().next()?.parse::<u16>().ok())
        .is_some_and(|port| {
            std::net::TcpStream::connect_timeout(
                &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
                Duration::from_millis(250),
            )
            .is_ok()
        })
}
/// What to export.
#[derive(Clone, Copy)]
enum Source<'a> {
    Links(&'a [String]),
    /// Every document the signed-in account owns. Called with their number before the export
    /// starts; false ends the run without exporting.
    Owned(&'a dyn Fn(usize) -> bool),
}
pub fn export(
    links: &[String],
    opts: &Options,
    events: &dyn Fn(Event),
    cancel: Arc<AtomicBool>,
) -> Result<Summary, String> {
    export_in_browser(Source::Links(links), opts, events, cancel)
}
/// Export every document the signed-in account owns. `confirm` gets the number of documents once
/// the whole list is read; nothing is exported when it returns false. It may block, and should
/// then return when `cancel` is set. It is not called for an empty list.
pub fn export_all(
    opts: &Options,
    events: &dyn Fn(Event),
    cancel: Arc<AtomicBool>,
    confirm: &dyn Fn(usize) -> bool,
) -> Result<Summary, String> {
    export_in_browser(Source::Owned(confirm), opts, events, cancel)
}
fn export_in_browser(
    source: Source<'_>,
    opts: &Options,
    events: &dyn Fn(Event),
    cancel: Arc<AtomicBool>,
) -> Result<Summary, String> {
    let result: Result<Summary, String> = (|| {
        let _profile = claim_profile(opts)?;
        events(Event::Step {
            text: "Opening Onshape in the browser…".into(),
        });
        let mut session = open_window(opts, events, &cancel)?;
        export_source(
            source,
            opts,
            events,
            cancel,
            &mut session,
            &SystemClock,
            &disk::available,
        )
    })();
    if let Err(e) = &result {
        events(Event::Error { plain: e.clone() });
        events(Event::Finished {
            renamed: 0,
            skipped: 0,
            saved: 0,
            failed: 1,
            stopped: false,
            halted: None,
            folders_not_opened: 0,
            not_saved: BTreeMap::new(),
            empty_tabs: 0,
            same_shape_tabs: 0,
            linked_documents: None,
            configurations: None,
        });
    }
    result
}
/// Holds the sign-in folder for one use of the browser: in this program by its path, against another
/// copy of the app or the command by a lock on a file in it, which ends with the program.
struct ProfileClaim(PathBuf, #[allow(dead_code)] Option<std::fs::File>);
impl Drop for ProfileClaim {
    fn drop(&mut self) {
        PROFILES.lock().unwrap().retain(|p| p != &self.0);
    }
}
fn claim_profile(opts: &Options) -> Result<ProfileClaim, String> {
    std::fs::create_dir_all(&opts.profile_dir)
        .map_err(|_| "Could not create the sign-in folder.")?;
    let p = std::fs::canonicalize(&opts.profile_dir)
        .map_err(|_| "Could not open the sign-in folder.")?;
    let mut ps = PROFILES.lock().unwrap();
    if ps.contains(&p) || !opts.keep_browser_open && browser_running(&p) {
        return Err("Close the browser using this sign-in folder and try again.".into());
    }
    // Two programs in one browser would share its Onshape page and could get each other's answers.
    let lock = open_profile_lock(&p);
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while lock.as_ref().is_some_and(is_locked) {
        // A program that another thread starts just now can hold a copy of the lock for a moment.
        if std::time::Instant::now() >= deadline {
            return Err(PROFILE_IN_USE.into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    ps.push(p.clone());
    Ok(ProfileClaim(p, lock))
}
pub const PROFILE_IN_USE: &str = "Another CAD Lifeboat window or command is using Onshape now. Wait for it to finish, or stop it there.";
fn open_profile_lock(profile: &Path) -> Option<std::fs::File> {
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(profile.join("lifeboat.lock"))
        .ok()
}
/// Takes the lock, unless another holds it. Some drives cannot lock: go on there as before.
fn is_locked(file: &std::fs::File) -> bool {
    matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
}
/// Whether an export, a list of documents, or a check uses this sign-in folder now, also in another
/// copy of the app or the command.
pub fn profile_in_use(profile: &Path) -> bool {
    open_profile_lock(profile).as_ref().is_some_and(is_locked)
}
/// The browser window for a run. With waiting on, a window that does not open is tried again for
/// an hour, unless there is no browser to open.
fn open_window<'a>(
    opts: &'a Options,
    events: &dyn Fn(Event),
    cancel: &AtomicBool,
) -> Result<browser::Session<'a>, String> {
    let mut tries = 0;
    loop {
        match browser::Session::open(opts) {
            Ok(session) => return Ok(session),
            Err(e) if !opts.wait_for_allowance || tries == 60 || find_browser().is_none() => {
                return Err(e);
            }
            Err(e) => events(Event::Step {
                text: format!("{e} Trying again in 1 min."),
            }),
        }
        tries += 1;
        for _ in 0..600 {
            if cancel.load(Ordering::Relaxed) {
                return Err("Export stopped.".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}
/// Injectable browser request and time interfaces for embedding and offline testing.
pub fn export_with_transport(
    links: &[String],
    opts: &Options,
    events: &dyn Fn(Event),
    cancel: Arc<AtomicBool>,
    transport: &mut dyn Transport,
    clock: &dyn Clock,
) -> Result<Summary, String> {
    export_with_free_space(
        links,
        opts,
        events,
        cancel,
        transport,
        clock,
        &disk::available,
    )
}

/// [`export_all`] with an injectable browser request and time interface.
pub fn export_all_with_transport(
    opts: &Options,
    events: &dyn Fn(Event),
    cancel: Arc<AtomicBool>,
    transport: &mut dyn Transport,
    clock: &dyn Clock,
    confirm: &dyn Fn(usize) -> bool,
) -> Result<Summary, String> {
    export_source(
        Source::Owned(confirm),
        opts,
        events,
        cancel,
        transport,
        clock,
        &disk::available,
    )
}

/// Export with an injectable free-space probe, in bytes available to this user.
#[allow(clippy::too_many_arguments)]
pub fn export_with_free_space(
    links: &[String],
    opts: &Options,
    events: &dyn Fn(Event),
    cancel: Arc<AtomicBool>,
    transport: &mut dyn Transport,
    clock: &dyn Clock,
    free_space: &dyn Fn(&Path) -> std::io::Result<u64>,
) -> Result<Summary, String> {
    export_source(
        Source::Links(links),
        opts,
        events,
        cancel,
        transport,
        clock,
        free_space,
    )
}

fn export_source(
    source: Source<'_>,
    opts: &Options,
    events: &dyn Fn(Event),
    cancel: Arc<AtomicBool>,
    transport: &mut dyn Transport,
    clock: &dyn Clock,
    free_space: &dyn Fn(&Path) -> std::io::Result<u64>,
) -> Result<Summary, String> {
    let normalized = Options {
        profile_dir: opts.profile_dir.clone(),
        out_dir: output_folder(&opts.out_dir)?,
        state_file: opts.state_file.as_deref().map(output_folder).transpose()?,
        min_interval: opts.min_interval,
        live_interval: opts.live_interval.clone(),
        wait_for_allowance: opts.wait_for_allowance,
        headless: opts.headless,
        keep_browser_open: opts.keep_browser_open,
        saved_sign_in: opts.saved_sign_in,
        pause: opts.pause.clone(),
        hold_file: opts.hold_file.clone(),
        window_geometry: opts.window_geometry,
        save_step: opts.save_step,
        // The list of parts says which documents an assembly uses.
        assembly_definitions: opts.assembly_definitions || opts.linked_documents,
        part_properties: opts.part_properties,
        shapes_first: opts.shapes_first && opts.save_step && opts.wait_for_allowance,
        configurations: opts.configurations && opts.save_step,
        save_drawings: opts.save_drawings,
        drawing_formats: opts.drawing_formats,
        shape_formats: opts.shape_formats,
        all_workspaces: opts.all_workspaces,
        document_info: opts.document_info,
        documents: opts.documents.clone(),
        folders: opts.folders,
        own_folder: false,
        company_documents: opts.company_documents,
        linked_documents: opts.linked_documents,
        host: opts.host.clone(),
        named_versions: opts.named_versions,
        browser_cleanup: opts.browser_cleanup.clone(),
    };
    let opts = &normalized;
    // Never any other site: refused before anything is made or asked.
    if opts
        .host
        .as_deref()
        .is_some_and(|h| valid_host(h).is_none())
    {
        return Err("The Onshape address must look like name.onshape.com.".into());
    }
    disk::reach(opts, events, &cancel)?;
    std::fs::create_dir_all(&opts.out_dir)
        .map_err(|_| "Could not open the chosen output folder.")?;
    // Held to the end, like the lock.
    let lock = resume::lock(opts.state_file.as_deref())?;
    let _watching = disk::watch(opts, lock, events, &cancel)?;
    // The page in the output folder that lists what was exported hears of every failed item.
    let page = std::cell::RefCell::new(summary_page::Summaries::load(opts.state_file.as_deref()));
    let outer = events;
    let noted = |event: Event| {
        page.borrow_mut().note(&event);
        outer(event);
    };
    let events: &dyn Fn(Event) = &noted;
    if let Err(e) = disk::check(&opts.out_dir, free_space, events, true) {
        // A full disk is waited for before the first request.
        if !disk::watched() {
            return Err(e);
        }
    }
    let report = std::cell::RefCell::new(overview::Report::new(clock));
    let opened = {
        let told = |event: Event| {
            if let Event::Waiting { cause, until } = &event {
                // Nothing is open yet that would have to be opened again.
                if *cause != fetch::DISK_BACK {
                    let now = clock.monotonic();
                    report.borrow_mut().wait(cause, until.clone(), now);
                    let view = report.borrow_mut().event(now, false);
                    if let Some(view) = view {
                        events(view);
                    }
                }
                return;
            }
            events(event);
        };
        let mut early = Fetcher::new(
            &mut *transport,
            clock,
            &told,
            cancel.clone(),
            opts.min_interval,
        );
        early.wait_for_allowance = opts.wait_for_allowance;
        early.free_space = Some(free_space);
        open_when_ready(&mut early, opts, events)
    };
    let mut layout = match opened {
        Ok(layout) => layout,
        // Stopped while it waited for the disk: nothing was begun.
        Err(_) if disk::watched() && cancel.load(Ordering::Relaxed) => {
            let summary = Summary {
                stopped: true,
                ..Summary::default()
            };
            events(finished(&summary, HaltCode::Other));
            return Ok(summary);
        }
        Err(e) => return Err(e),
    };
    disk::started();
    let log = std::cell::RefCell::new(run_log::RunLog::open(&opts.out_dir, events));
    if opts.shapes_first {
        report.borrow_mut().shapes_first();
    }
    let recent = opts
        .state_file
        .as_deref()
        .map(|state_file| Beside::Recent.path(state_file));
    if let Some(lines) = recent
        .as_ref()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    {
        report.borrow_mut().happened_before(lines);
    }
    let show = |can_wait: bool| {
        // Only for the window: a list that cannot be written costs the export nothing.
        if let Some(lines) = report.borrow_mut().new_lines() {
            let _ = resume::store(recent.as_deref(), &lines);
        }
        let event = report.borrow_mut().event(clock.monotonic(), can_wait);
        if let Some(event) = event {
            events(event);
        }
    };
    let break_length = std::cell::Cell::new(None);
    let forward = |event: Event| {
        match &event {
            Event::Waiting { cause, .. } if *cause == fetch::DISK_BACK => {
                log.borrow_mut().reopen();
                return;
            }
            Event::Waiting { cause, until } => {
                report
                    .borrow_mut()
                    .wait(cause, until.clone(), clock.monotonic());
                show(false);
                return;
            }
            Event::Idle(time) => {
                report.borrow_mut().idle(*time, clock.monotonic());
                show(false);
                return;
            }
            Event::LongBreak => {
                report.borrow_mut().long_break(break_length.get());
                return;
            }
            Event::Held { reason, until } => {
                report
                    .borrow_mut()
                    .held(reason, until.clone(), clock.monotonic());
                show(false);
                return;
            }
            Event::Limits(limits) => {
                report.borrow_mut().limits(limits.clone());
                show(true);
                return;
            }
            Event::BrowserOpened => {
                report.borrow_mut().browser_opened();
                show(false);
                return;
            }
            // The window hears it, too.
            Event::SignInNeeded => report.borrow_mut().asked_to_sign_in(),
            Event::Now(now) if now.retry_at.is_some() => {
                report.borrow_mut().tried_again();
                show(true);
            }
            _ => {}
        }
        if let Event::Step { text } = &event {
            if text.contains("Carries on at ") {
                log.borrow_mut()
                    .append(&format!("{}\twait\t{text}\n", time::iso(clock.now())));
            }
        }
        events(event);
    };
    let run_started = clock.now();
    let mut summary = Summary::default();
    let mut halt_code = HaltCode::Other;
    let mut f = Fetcher::new(
        transport,
        clock,
        &forward,
        cancel.clone(),
        opts.min_interval,
    );
    f.wait_for_allowance = opts.wait_for_allowance;
    f.free_space = Some(free_space);
    f.limits = limits::Limits::load_shared(opts.state_file.as_deref(), &opts.profile_dir);
    f.break_length = Some(&break_length);
    f.live_interval = opts.live_interval.clone();
    f.watch_sign_in = opts.keep_browser_open && opts.wait_for_allowance;
    f.saved_sign_in = opts.tried_sign_in();
    f.pause_request = opts.pause.clone();
    f.hold_file = opts.hold_file.clone();
    f.own_list = matches!(source, Source::Owned(_));
    f.company_documents = opts.company_documents;
    f.listing = f.own_list;
    if let Some(state_file) = opts.state_file.as_deref() {
        f.arriving = Some(arriving::List::new(&opts.out_dir, state_file));
    }
    let mut about = document_info::Documents::new(opts);
    let mut lists = parts::Lists::new(opts);
    // What is saved, also for the page written after the run.
    let mut state = resume::State::default();
    let mut empties = resume::Empties::default();
    let mut shapes = resume::Shapes::default();
    let mut loaded = false;
    // Histories whose missing page has its line in the log.
    let mut no_page: HashSet<PathBuf> = HashSet::new();
    let run = (|| -> Result<(), String> {
        // Not once more when a disk can come back: it was made above, and may be away by now.
        if !disk::watched() {
            std::fs::create_dir_all(&opts.out_dir)
                .map_err(|_| "Could not open the chosen output folder.")?;
        }
        // Without the disk, every list looks empty, and an empty one would replace the saved one.
        if f.disk_ready()? {
            about = document_info::Documents::new(opts);
            lists = parts::Lists::new(opts);
            f.limits = limits::Limits::load_shared(opts.state_file.as_deref(), &opts.profile_dir);
            *page.borrow_mut() = summary_page::Summaries::load(opts.state_file.as_deref());
        }
        (state, empties, shapes) = loop {
            let saved = f.with_disk(|| read_saved(opts, &layout))?;
            if !disk_again(&mut f, &saved)? {
                break saved?;
            }
        };
        if let Some(text) = state.notice {
            events(Event::Step { text: text.into() });
        }
        loaded = true;
        let mut definitions =
            f.with_disk(|| definitions::Definitions::load(opts.state_file.as_deref()))?;
        let mut told_histories = false;
        let mut told_meanwhile = false;
        let mut refused_studios = studios::Refused::default();
        let mut formats = f.with_disk(|| {
            drawing_formats::Formats::load(opts.state_file.as_deref(), opts.drawing_formats)
        })?;
        // Without STEP files there is nothing to put them beside.
        let beside_step = if opts.save_step {
            opts.shape_formats
        } else {
            ShapeFormats::default()
        };
        let mut shapes_as =
            f.with_disk(|| shape_formats::Formats::load(opts.state_file.as_deref(), beside_step))?;
        let mut versions = f.with_disk(|| named_versions::Saver::new(opts))?;
        let mut configured = f.with_disk(|| {
            configurations::Configurations::load(opts.state_file.as_deref(), opts.configurations)
        })?;
        let mut groups: Vec<(String, VecDeque<Look>)> = Vec::new();
        let links = match source {
            Source::Links(links) => {
                log.borrow().forget_failed_items();
                links
            }
            Source::Owned(confirm) => {
                f.use_host(opts.host.as_deref().unwrap_or(documents::LIST_HOST))?;
                let host = f.host().to_owned();
                // Before the first request: a paused export has a page with Resume too.
                show(false);
                f.wait_for_sign_in(false)?;
                report.borrow_mut().counting();
                show(false);
                events(Event::Step {
                    text: "Reading the list of your documents…".into(),
                });
                let mut list = match documents::list_owned(&mut f, events) {
                    Ok(list) => list,
                    Err(e) if e.starts_with(documents::LIST_CUT_OFF) => {
                        halt_code = HaltCode::ListIncomplete;
                        summary.halted = Some(e.clone());
                        events(Event::Error { plain: e });
                        return Ok(());
                    }
                    Err(e) => return Err(e),
                };
                events(Event::Listed {
                    documents: list.documents.len(),
                    company: opts
                        .company_documents
                        .then(|| list.documents.iter().filter(|d| d.company).count()),
                    host: (host != documents::LIST_HOST).then(|| host.clone()),
                    not_owned: list.not_owned,
                    trashed: list.trashed,
                    folders: list.folder_count(),
                    folders_not_opened: list.folders_not_opened,
                });
                f.listing = false;
                summary.folders_not_opened = list.folders_not_opened;
                let missing = opts.documents.apply(&mut list.documents);
                if !opts.documents.takes_all() {
                    events(Event::Step {
                        text: format!("Chosen documents to export: {}", list.documents.len()),
                    });
                }
                let none = list.documents.is_empty();
                if none && missing.is_empty() || !none && !confirm(list.documents.len()) {
                    return Ok(());
                }
                f.check()?;
                log.borrow().forget_failed_items();
                layout.tree = std::mem::take(&mut list.tree);
                for id in &missing {
                    let e = "The list of your documents has no document with this id. Export it with its link.";
                    item_log(
                        &mut log.borrow_mut(),
                        clock,
                        (&host, id, ""),
                        "failed",
                        None,
                        clock.now(),
                    )?;
                    summary.failed += 1;
                    summary.record_failure(e);
                    let address = format!("https://{host}/documents/{id}");
                    name_failure(&mut log.borrow_mut(), events, [id, "", &address], e);
                    events(Event::Error { plain: e.into() });
                }
                for document in &list.documents {
                    report
                        .borrow_mut()
                        .document(&document.id, Some(&document.name));
                    page.borrow_mut()
                        .document(&host, &document.id, &document.name);
                }
                show(false);
                let mut group = VecDeque::new();
                // After the default workspace of every document.
                let mut others = Vec::new();
                for document in list.documents {
                    about.keep(&document.id, &document.entry);
                    if opts.all_workspaces {
                        others.push(Look::ForWorkspaces {
                            document: document.id.clone(),
                            name: document.name.clone(),
                            default: document
                                .link
                                .as_ref()
                                .map(|link| link.workspace_or_version_id.clone()),
                        });
                    }
                    if let Some(link) = document.link {
                        group.push_back(Look::AtDocument(link, Some(document.name)));
                        continue;
                    }
                    let e = format!(
                        "{} {}. Open it in Onshape and export it with its link.",
                        documents::NO_WORKSPACE,
                        document.name
                    );
                    item_log(
                        &mut log.borrow_mut(),
                        clock,
                        (&host, &document.id, ""),
                        "failed",
                        None,
                        clock.now(),
                    )?;
                    summary.failed += 1;
                    summary.record_failure(&e);
                    document_failed(&report, &document.id, &e);
                    let address = format!("https://{host}/documents/{}", document.id);
                    let names = [document.name.as_str(), "", &address];
                    name_failure(&mut log.borrow_mut(), events, names, &e);
                    events(Event::Error { plain: e });
                }
                group.extend(others);
                groups.push((host, group));
                &[]
            }
        };
        for raw in links {
            let Some(link) = parse_link(raw) else {
                summary.failed += 1;
                summary.record_failure("Invalid document link");
                let plain = format!(
                    "Use an Onshape document link: {}",
                    join_list(
                        &[
                            "https://cad.onshape.com/documents/…",
                            "your company's https://<company>.onshape.com/documents/…"
                        ],
                        "or"
                    )
                );
                name_failure(&mut log.borrow_mut(), events, [raw, "", ""], &plain);
                events(Event::Error { plain });
                continue;
            };
            report.borrow_mut().document(&link.document_id, None);
            if let Some((_, group)) = groups.iter_mut().find(|(host, _)| host == &link.host) {
                group.push_back(Look::AtDocument(link, None));
            } else {
                let host = link.host.clone();
                groups.push((host, VecDeque::from([Look::AtDocument(link, None)])));
            }
        }
        let mut found = Found::default();
        // Counts of the whole run: they are compared with all saved and skipped items.
        let mut done = 0;
        let mut told_total = false;
        // The saved tabs of this run, for the check of their files at its end.
        let mut kept: Vec<Kept> = Vec::new();
        // Tabs saved once more by that check: host, document, state in the link, and tab.
        let mut redone: HashSet<[String; 4]> = HashSet::new();
        let mut not_repaired = 0;
        let mut aside = Aside::default();
        let mut linked = f.with_disk(|| linked::Follow::new(opts))?;
        let hosts = groups.len();
        for (n, (host, mut to_look)) in groups.into_iter().enumerate() {
            let last_host = n + 1 == hosts;
            let mut current_host = host.clone();
            f.use_host(&host)?;
            show(false);
            f.wait_for_sign_in(false)?;
            report.borrow_mut().counting();
            show(false);
            f.total_items = None;
            // The revision each document is exported at, and `f.waits` when it was read.
            let mut revisions = HashMap::new();
            let count = |wanted: fn(&Look) -> bool| to_look.iter().filter(|l| wanted(l)).count();
            let documents = count(|look| matches!(look, Look::AtDocument(..)));
            let searches = count(|look| matches!(look, Look::ForWorkspaces { .. }));
            let (mut looked, mut searched) = (0, 0);
            // Counted apart: documents that can be listed say nothing about their tabs.
            let mut refused_documents = InARow::default();
            let mut refused_items = InARow::default();
            let mut refused_workspaces = InARow::default();
            let mut refused_linked = InARow::default();
            // Why no more workspaces beside the default ones are looked at.
            let mut skip_workspaces: Option<String> = None;
            let mut edited: Option<Document> = None;
            // Documents whose revision was read again before their first drawing.
            let mut drawings_begun = HashSet::new();
            let mut histories_ordered = false;
            loop {
                // An edit may have added tabs to a document whose tabs are already known.
                if let Some(document) = edited.take() {
                    match list_elements(&mut f, &document.link, &document.mid) {
                        Ok(tabs) => {
                            let seen = document_info::Seen {
                                link: &document.link,
                                mid: &document.mid,
                                name: &document.name,
                                workspace: document.workspace.as_deref(),
                                tabs: &tabs,
                            };
                            if unchanged::carry_over(&mut state, &layout, &seen) {
                                resume::store(opts.state_file.as_deref(), &state)?;
                            }
                            let local = document_info::Local {
                                state: &state,
                                shapes: &shapes,
                                empties: &empties,
                            };
                            about.add_tabs(&local, &seen);
                            page.borrow_mut().listed(&document, &tabs, opts);
                            found.add(&document, tabs, opts, events, &mut summary.not_saved)
                        }
                        Err(e) => {
                            f.check()?;
                            if fetch::ends_run(&e) {
                                return Err(e);
                            }
                            let link = &document.link;
                            item_log(
                                &mut log.borrow_mut(),
                                clock,
                                (&link.host, &link.document_id, ""),
                                "failed",
                                None,
                                clock.now(),
                            )?;
                            summary.failed += 1;
                            summary.record_failure(&e);
                            document_failed(&report, &link.document_id, &e);
                            let address = address(link, "");
                            let shown =
                                shown_document(&document.name, document.workspace.as_deref());
                            let names = [shown.as_str(), "", &address];
                            name_failure(&mut log.borrow_mut(), events, names, &e);
                            events(Event::Error { plain: e });
                        }
                    }
                }
                for (id, tab) in found.new.drain(..) {
                    let mut report = report.borrow_mut();
                    let place = report.document(&id, None);
                    report.tab_found(place, tab);
                }
                if page.borrow_mut().due(clock.monotonic()) {
                    let mut page = page.borrow_mut();
                    // Not all of a large folder at once: the rest comes with the next page.
                    page.look_at_configurations(&state, Duration::from_secs(2));
                    page.write(&opts.out_dir, &state, &shapes, &empties, clock.now());
                }
                // The wait of these is over. Their documents can have changed meanwhile.
                if !found.without_step.is_empty() && aside.open(Some(Kind::Shapes), clock.now()) {
                    let mut back = std::mem::take(&mut found.without_step);
                    found.histories.append(&mut back);
                    f.waits += 1;
                }
                // Each document's models and files are saved before the next document is looked
                // at, so a run that ends early keeps its progress. Drawings come last: if the
                // allowance runs out, it was not spent on them.
                let (mut history, mut second_try) = (false, false);
                let mut from = Queue::Models;
                // Only with the shapes first: a history asks for more kinds than its shape.
                let lanes = opts.shapes_first && opts.wait_for_allowance;
                let now = clock.now();
                let saved = |item: &Item| {
                    let link = &item.document.link;
                    let revision = revisions.get(&document_key(link));
                    let mid = revision.map_or(&item.document.mid, |(mid, _)| mid);
                    let eid = item.tab["id"].as_str().unwrap_or("");
                    let known = shapes.get(&link.host, &link.document_id, eid, mid);
                    known.is_some()
                        || resume::saved_host(&state, &link.host, &link.document_id, eid, mid)
                };
                let ahead = found.models.len() + kinds::EACH * to_look.len();
                let one_each = !to_look.is_empty() && ahead > kinds::MANY;
                let main = |queue: &mut VecDeque<Item>| {
                    if lanes {
                        aside.main(queue, now, &found.with_shape, one_each, saved)
                    } else {
                        queue.pop_front()
                    }
                };
                // What every design needs once comes before a second format, a configuration, or an
                // earlier version of it. Those are for the time the histories have to wait. Without
                // waiting, a limit on the histories ends the run, so the others go first.
                let extras_left = lanes
                    && (formats.left() || shapes_as.left() || configured.left() || versions.left());
                let histories_now = lanes && !found.histories.is_empty() && aside.open(None, now);
                let extra = |kind| !histories_now && aside.open(Some(kind), now);
                let item = if let Some(item) = main(&mut found.models) {
                    item
                } else if let Some(look) = to_look.pop_front() {
                    let started = clock.now();
                    let waits = f.waits;
                    let (link, known_name, workspace) = match look {
                        Look::AtDocument(link, name) => {
                            looked += 1;
                            if matches!(source, Source::Owned(_)) {
                                events(Event::Step {
                                    text: format!("Looking at document {looked} of {documents}…"),
                                });
                            }
                            (link, name, None)
                        }
                        Look::ForWorkspaces {
                            document,
                            name,
                            default,
                        } => {
                            searched += 1;
                            events(Event::Step {
                                text: format!(
                                    "Looking for other workspaces of document {searched} of {searches}…"
                                ),
                            });
                            let answer = match &skip_workspaces {
                                Some(reason) => Err(reason.clone()),
                                None => documents::other_workspaces(
                                    &mut f,
                                    &document,
                                    default.as_deref(),
                                ),
                            };
                            let e = match answer {
                                Ok(others) => {
                                    refused_workspaces.clear();
                                    for (link, workspace) in others.into_iter().rev() {
                                        to_look.push_front(Look::AtWorkspace {
                                            link,
                                            name: name.clone(),
                                            workspace,
                                        });
                                    }
                                    continue;
                                }
                                Err(e) => e,
                            };
                            f.check()?;
                            if fetch::ends_run(&e) {
                                return Err(e);
                            }
                            if f.wait_for_allowance && refused_workspaces.another_try(&e, &e) {
                                f.wait_after_refusals(&e)?;
                                searched -= 1;
                                to_look.push_front(Look::ForWorkspaces {
                                    document,
                                    name,
                                    default,
                                });
                                continue;
                            }
                            let address = match &default {
                                Some(id) => format!("https://{host}/documents/{document}/w/{id}"),
                                None => format!("https://{host}/documents/{document}"),
                            };
                            let shown = format!("{name} (other workspaces)");
                            let plain = format!("{}. {e}", documents::NOT_LISTED);
                            item_log(
                                &mut log.borrow_mut(),
                                clock,
                                (&host, &document, "workspaces"),
                                "failed",
                                None,
                                started,
                            )?;
                            summary.failed += 1;
                            summary.record_failure(&plain);
                            document_failed(&report, &document, &plain);
                            let names = [shown.as_str(), "", address.as_str()];
                            name_failure(&mut log.borrow_mut(), events, names, &plain);
                            events(Event::Error { plain });
                            if skip_workspaces.is_some() {
                                continue;
                            }
                            if refused_workspaces.stops_run(&mut f, &e, &e)? {
                                // Without an answer from Onshape, nothing else can be saved either.
                                if fetch::server_fault(&e) {
                                    let plain = refused_text(&e);
                                    halt_code = HaltCode::refusal(&e);
                                    summary.halted = Some(plain.clone());
                                    events(Event::Error { plain });
                                    return Ok(());
                                }
                                skip_workspaces = Some(skipped_text(&e));
                            }
                            continue;
                        }
                        Look::AtWorkspace {
                            link,
                            name,
                            workspace,
                        } => (link, Some(name), Some(workspace)),
                    };
                    let shown_name = known_name
                        .as_deref()
                        .map(|name| shown_document(name, workspace.as_deref()));
                    let kept_name = known_name.clone();
                    let listed = (|| -> Result<_, String> {
                        if let Some(reason) =
                            skip_workspaces.as_ref().filter(|_| workspace.is_some())
                        {
                            return Err(reason.clone());
                        }
                        let mid = current_revision(&mut f, &link)?;
                        // The answer about the document, when this had to ask for its name.
                        let mut answer = Value::Null;
                        let name = match known_name {
                            Some(name) => name,
                            None => {
                                answer = f.json(
                                    "GET",
                                    &format!("/documents/{}", link.document_id),
                                    "",
                                    None,
                                )?;
                                answer["name"].as_str().unwrap_or("onshape").to_owned()
                            }
                        };
                        let tabs = list_elements(&mut f, &link, &mid)?;
                        if !opts.save_drawings
                            && link.element_id.is_some()
                            && tabs.0.iter().any(drawing::is_drawing)
                        {
                            return Err("The selected tab is a drawing, and saving drawings is turned off. Turn it on, or copy a link to a Part Studio, assembly, or uploaded file tab.".into());
                        }
                        Ok((mid, name, tabs, answer))
                    })();
                    match listed {
                        Ok((mid, name, tabs, answer)) => {
                            if workspace.is_some() {
                                refused_workspaces.clear();
                            } else {
                                refused_documents.clear();
                            }
                            revisions.insert(document_key(&link), (mid.clone(), waits));
                            let seen = document_info::Seen {
                                link: &link,
                                mid: &mid,
                                name: &name,
                                workspace: workspace.as_deref(),
                                tabs: &tabs,
                            };
                            if unchanged::carry_over(&mut state, &layout, &seen) {
                                resume::store(opts.state_file.as_deref(), &state)?;
                            }
                            let local = document_info::Local {
                                state: &state,
                                shapes: &shapes,
                                empties: &empties,
                            };
                            let listed = about.look(&mut f, &mut layout, &local, &seen, answer)?;
                            versions.listed(&link, listed);
                            versions.want(&link, &name);
                            let document = Document {
                                link,
                                mid,
                                name,
                                workspace,
                            };
                            page.borrow_mut().listed(&document, &tabs, opts);
                            found.add(&document, tabs, opts, events, &mut summary.not_saved);
                            let mut report = report.borrow_mut();
                            let place =
                                report.document(&document.link.document_id, Some(&document.name));
                            report.looked(place);
                        }
                        Err(e) => {
                            f.check()?;
                            if fetch::ends_run(&e) {
                                return Err(e);
                            }
                            let row = if workspace.is_none() {
                                &mut refused_documents
                            } else {
                                &mut refused_workspaces
                            };
                            if f.wait_for_allowance && row.another_try(&e, &e) {
                                f.wait_after_refusals(&e)?;
                                to_look.push_front(match workspace {
                                    None => {
                                        looked -= 1;
                                        Look::AtDocument(link, kept_name)
                                    }
                                    Some(workspace) => Look::AtWorkspace {
                                        link,
                                        name: kept_name.unwrap_or_default(),
                                        workspace,
                                    },
                                });
                                continue;
                            }
                            let eid = link.element_id.as_deref().unwrap_or("");
                            item_log(
                                &mut log.borrow_mut(),
                                clock,
                                (&link.host, &link.document_id, eid),
                                "failed",
                                None,
                                started,
                            )?;
                            summary.failed += 1;
                            summary.record_failure(&e);
                            document_failed(&report, &link.document_id, &e);
                            let address = address(&link, eid);
                            let names = [shown_name.as_deref().unwrap_or(&address), "", &address];
                            name_failure(&mut log.borrow_mut(), events, names, &e);
                            let refused = if workspace.is_none() {
                                refused_documents.stops_run(&mut f, &e, &e)?
                            } else {
                                skip_workspaces.is_none()
                                    && refused_workspaces.stops_run(&mut f, &e, &e)?
                            };
                            // Trouble with these must not cost the drawings of the default ones.
                            if refused && workspace.is_some() && !fetch::server_fault(&e) {
                                skip_workspaces = Some(skipped_text(&e));
                            } else if refused {
                                let plain = refused_text(&e);
                                halt_code = HaltCode::refusal(&e);
                                summary.halted = Some(plain.clone());
                                events(Event::Error { plain });
                                return Ok(());
                            }
                            events(Event::Error { plain: e });
                        }
                    }
                    continue;
                } else if let Some(item) = main(&mut found.drawings) {
                    from = Queue::Drawings;
                    item
                } else if let Some(item) = main(&mut found.workspace_drawings) {
                    from = Queue::WorkspaceDrawings;
                    item
                } else if let Some(item) = main(&mut found.failed_shapes) {
                    (from, second_try) = (Queue::FailedShapes, true);
                    item
                } else if let Some(item) = aside.studio(&mut found.studios, clock.now()) {
                    from = Queue::Studios;
                    item
                } else if let Some(job) =
                    extra(Kind::DrawingFormats).then(|| formats.pop()).flatten()
                {
                    aside.begin(&mut f, Some(Kind::DrawingFormats), false);
                    let mut lent = drawing_formats::Run {
                        f: &mut f,
                        opts,
                        events,
                        log: &log,
                        clock,
                        free_space,
                        summary: &mut summary,
                        not_repaired: &mut not_repaired,
                        host: &mut current_host,
                    };
                    let saved = formats.save(&mut lent, job.clone());
                    if aside.end(&mut f, Some(Kind::DrawingFormats), events)
                        || disk_again(&mut f, &saved)?
                    {
                        formats.put_back(job);
                        continue;
                    }
                    saved?;
                    show(true);
                    continue;
                } else if let Some(job) =
                    extra(Kind::ShapeFormats).then(|| shapes_as.pop()).flatten()
                {
                    aside.begin(&mut f, Some(Kind::ShapeFormats), false);
                    let mut lent = drawing_formats::Run {
                        f: &mut f,
                        opts,
                        events,
                        log: &log,
                        clock,
                        free_space,
                        summary: &mut summary,
                        not_repaired: &mut not_repaired,
                        host: &mut current_host,
                    };
                    let saved = shapes_as.save(&mut lent, job.clone());
                    if aside.end(&mut f, Some(Kind::ShapeFormats), events)
                        || disk_again(&mut f, &saved)?
                    {
                        shapes_as.put_back(job);
                        continue;
                    }
                    saved?;
                    show(true);
                    continue;
                } else if let Some(item) = aside
                    .open(Some(Kind::Definitions), clock.now())
                    .then(|| found.definitions.pop_front())
                    .flatten()
                {
                    let link = &item.document.link;
                    let eid = item.tab["id"].as_str().unwrap_or("");
                    let wanted = f.with_disk(|| definitions.wanted(&item, &state))?;
                    let Some(step) = wanted else {
                        let list = definitions.file(&item);
                        page.borrow_mut().parts_list(&item, list.as_deref());
                        linked.source(link, eid, list);
                        continue;
                    };
                    f.check()?;
                    disk::check(&opts.out_dir, free_space, events, false)?;
                    if link.host != current_host {
                        f.use_host(&link.host)?;
                        f.wait_for_sign_in(false)?;
                        current_host.clone_from(&link.host);
                    }
                    let tab_name = item.tab["name"].as_str().unwrap_or("the assembly");
                    events(Event::Step {
                        text: format!("Saving the list of parts of {tab_name}…"),
                    });
                    let started = clock.now();
                    let used = linked.holds(link, eid);
                    aside.begin(&mut f, Some(Kind::Definitions), false);
                    let done =
                        definitions.save(&mut f, &item, &step, (&state, &shapes), opts, used);
                    if aside.end(&mut f, Some(Kind::Definitions), events)
                        || disk_again(&mut f, &done)?
                    {
                        found.definitions.push_front(item);
                        continue;
                    }
                    let done = done?;
                    if let Some(done) = done {
                        if let Some(text) = done.note {
                            events(Event::Step { text });
                        }
                        item_log(
                            &mut log.borrow_mut(),
                            clock,
                            (&link.host, &link.document_id, eid),
                            done.result,
                            done.bytes,
                            started,
                        )?;
                    }
                    let list = definitions.file(&item);
                    page.borrow_mut().parts_list(&item, list.as_deref());
                    linked.source(link, eid, list);
                    show(true);
                    continue;
                } else if let Some(item) = aside
                    .open(Some(Kind::Parts), clock.now())
                    .then(|| found.parts.pop_front())
                    .flatten()
                {
                    if f.with_disk(|| lists.wanted(&item, &state, &shapes))?? {
                        let link = &item.document.link;
                        f.check()?;
                        disk::check(&opts.out_dir, free_space, events, false)?;
                        if link.host != current_host {
                            f.use_host(&link.host)?;
                            f.wait_for_sign_in(false)?;
                            current_host.clone_from(&link.host);
                        }
                        let tab_name = item.tab["name"].as_str().unwrap_or("a tab");
                        events(Event::Step {
                            text: format!("Saving the part properties of {tab_name}…"),
                        });
                        let started = clock.now();
                        let eid = item.tab["id"].as_str().unwrap_or("");
                        let used = linked.holds(link, eid);
                        aside.begin(&mut f, Some(Kind::Parts), false);
                        let done = lists.ask(&mut f, &item, &state, &shapes, used);
                        if aside.end(&mut f, Some(Kind::Parts), events)
                            || disk_again(&mut f, &done)?
                        {
                            found.parts.push_front(item);
                            continue;
                        }
                        let done = done?;
                        if let Some(text) = done.note {
                            events(Event::Step { text });
                        }
                        item_log(
                            &mut log.borrow_mut(),
                            clock,
                            (&link.host, &link.document_id, eid),
                            done.result,
                            done.bytes,
                            started,
                        )?;
                    }
                    if found.parts.is_empty() {
                        lists.flush(&mut f, &mut layout);
                    }
                    show(true);
                    continue;
                } else if let Some(item) = extra(Kind::Configurations)
                    .then(|| configured.pop())
                    .flatten()
                {
                    f.disk_ready()?;
                    aside.begin(&mut f, Some(Kind::Configurations), false);
                    let mut lent = configurations::Run {
                        f: &mut f,
                        opts,
                        events,
                        log: &log,
                        clock,
                        free_space,
                        same_shape_tabs: &mut summary.same_shape_tabs,
                        host: &mut current_host,
                        state: &state,
                        shapes: &shapes,
                    };
                    let saved = configured.save(&mut lent, item.clone());
                    if aside.end(&mut f, Some(Kind::Configurations), events)
                        || disk_again(&mut f, &saved)?
                    {
                        configured.put_back(item);
                        continue;
                    }
                    saved?;
                    show(true);
                    continue;
                } else if let Some((at, lane)) = (!histories_now)
                    .then(|| versions.next_open(&aside, clock.now()))
                    .flatten()
                {
                    f.disk_ready()?;
                    disk::check(&opts.out_dir, free_space, events, false)?;
                    aside.begin(&mut f, Some(lane), false);
                    let stepped = versions.step(
                        at,
                        &mut named_versions::Run {
                            f: &mut f,
                            opts,
                            events,
                            log: &log,
                            clock,
                            summary: &mut summary,
                            state: &mut state,
                            shapes: &shapes,
                            empties: &empties,
                            layout: &mut layout,
                        },
                    );
                    // What failed keeps its place there.
                    if !aside.end(&mut f, Some(lane), events) && !disk_again(&mut f, &stepped)? {
                        stepped?;
                    }
                    show(true);
                    continue;
                } else if let Some(wanted) =
                    linked.next_after_reading(&mut f, &found, &page, events)?
                {
                    if wanted.host != current_host {
                        f.use_host(&wanted.host)?;
                        f.wait_for_sign_in(false)?;
                        current_host.clone_from(&wanted.host);
                    }
                    let started = clock.now();
                    events(Event::Step {
                        text: "Looking at another document that your designs use…".into(),
                    });
                    let name = page.borrow().name(&wanted.host, &wanted.document);
                    let looked = loop {
                        let looked = linked.look(&mut f, &found, &wanted, name.clone());
                        if !disk_again(&mut f, &looked)? {
                            break looked;
                        }
                    };
                    let e = match looked {
                        Ok((document, tabs)) => {
                            refused_linked.clear();
                            let tabs = (tabs, Vec::new());
                            page.borrow_mut().listed_use(&document, &tabs, opts);
                            found.add(&document, tabs, opts, events, &mut summary.not_saved);
                            let mut report = report.borrow_mut();
                            let place =
                                report.document(&document.link.document_id, Some(&document.name));
                            report.looked(place);
                            continue;
                        }
                        Err(e) => e,
                    };
                    f.check()?;
                    if fetch::ends_run(&e) {
                        return Err(e);
                    }
                    if linked::no_access(&e) {
                        linked.no_access(&wanted);
                        page.borrow_mut().no_access(&wanted.host, &wanted.document);
                        events(Event::Step {
                            text: "Onshape did not let your account open a document that your designs use. The overview page names those designs.".into(),
                        });
                        continue;
                    }
                    item_log(
                        &mut log.borrow_mut(),
                        clock,
                        (&wanted.host, &wanted.document, ""),
                        "failed",
                        None,
                        started,
                    )?;
                    summary.failed += 1;
                    summary.record_failure(&e);
                    document_failed(&report, &wanted.document, &e);
                    let address = linked::address(&wanted);
                    let names = [address.as_str(), "", address.as_str()];
                    let own = page.borrow().failed_itself(&wanted.host, &wanted.document);
                    name_failure(&mut log.borrow_mut(), events, names, &e);
                    if !own {
                        page.borrow_mut().use_failed(&wanted.host, &wanted.document);
                    }
                    // Trouble with these must not cost the histories of the person's own ones.
                    let stop = refused_linked.stops_run(&mut f, &e, &e)?
                        || matches!(&refused_linked.last, Some((_, count)) if *count >= 5);
                    events(Event::Error { plain: e });
                    if stop {
                        linked.give_up();
                        events(Event::Step {
                            text: "5 documents in a row that your designs use could not be opened, so this export looks at no more of them. A later one tries again.".into(),
                        });
                    }
                    show(true);
                    continue;
                } else if !histories_ordered && !found.histories.is_empty() {
                    histories_ordered = true;
                    history_savings::prepare(
                        &mut found.histories,
                        &state,
                        opts.documents.newest_first,
                        &mut report.borrow_mut(),
                    );
                    continue;
                } else if let Some(item) = aside
                    .open(None, clock.now())
                    .then(|| {
                        found.next_history(lanes.then_some((&shapes, &state)), |link, eid| {
                            linked.holds(link, eid)
                        })
                    })
                    .flatten()
                {
                    (from, history) = (Queue::Histories, true);
                    // Some of the first round can still wait for a limit of its own.
                    if !found.first_round_done() {
                        if !told_meanwhile {
                            told_meanwhile = true;
                            events(Event::Step {
                                text: "Meanwhile, the histories of the Part Studios follow. Onshape counts them by themselves.".into(),
                            });
                        }
                    } else if !told_histories {
                        told_histories = true;
                        about.flush(&mut f);
                        report.borrow_mut().histories(clock.monotonic());
                        show(false);
                        events(Event::Step {
                            text: "The first round is done. Now the histories of the Part Studios follow. Onshape allows only so many of them at a time, so a large account takes days.".into(),
                        });
                    }
                    item
                } else if aside.wait(&mut f)? {
                    continue;
                } else {
                    // The last workspace often holds nothing new, so no item tells the total.
                    if searches > 0 {
                        events(Event::Progress {
                            n: done,
                            total: found.count,
                        });
                    }
                    let others = formats.unchecked() || shapes_as.unchecked();
                    if !last_host || (kept.is_empty() && !others) {
                        break;
                    }
                    // All documents are through. Only local files are read here.
                    let batch = std::mem::take(&mut kept);
                    let first_look = redone.is_empty();
                    let total = batch.len();
                    if first_look {
                        events(Event::Step {
                            text: "Checking the saved files…".into(),
                        });
                    }
                    let mut looked_at = HashSet::new();
                    let mut uploads = HashSet::new();
                    let mut take_out = HashSet::new();
                    let mut wrong = Vec::new();
                    for (checking, saved) in batch.into_iter().enumerate() {
                        f.check()?;
                        f.while_paused()?;
                        report.borrow_mut().checking(
                            checking + 1,
                            total,
                            summary.checked,
                            summary.not_right,
                        );
                        show(checking != 0);
                        let link = &saved.item.document.link;
                        let eid = saved.item.tab["id"].as_str().unwrap_or("");
                        let key = [
                            link.host.as_str(),
                            &link.document_id,
                            eid,
                            &saved.item.document.mid,
                        ];
                        if !looked_at.insert(key.map(str::to_owned)) {
                            continue;
                        }
                        let mut restored = Vec::new();
                        let tab = f.with_disk(|| {
                            let tab = verify::check_tab(&mut state, key, opts.save_step);
                            // A look that is done once more finds these files again.
                            if let Ok(tab) = &tab {
                                restored.extend(tab.restored.iter().cloned());
                            }
                            tab
                        })??;
                        // A folder that is gone says nothing about the files in it.
                        if tab.not_right > 0 && !disk::watched() && !opts.out_dir.is_dir() {
                            return Err(disk::UNAVAILABLE.into());
                        }
                        // One uploaded file can stand for several revisions of its document. It
                        // counts once, but each tab that needs it is saved again without it.
                        let new_uploads = tab
                            .uploaded
                            .iter()
                            .filter(|path| uploads.insert((*path).clone()))
                            .count();
                        if first_look && (tab.uploaded.is_empty() || new_uploads > 0) {
                            summary.checked += tab.files;
                            summary.not_right += tab.not_right;
                        }
                        for path in &restored {
                            events(Event::Saved {
                                path: bundle::display_path(path),
                            });
                        }
                        take_out.extend(tab.take_out);
                        if !tab.right {
                            wrong.push((saved, tab.missing));
                        }
                    }
                    report
                        .borrow_mut()
                        .checking(total, total, summary.checked, summary.not_right);
                    show(false);
                    state.take_out(&take_out);
                    resume::store(opts.state_file.as_deref(), &state)?;
                    let mut again = 0;
                    for (saved, missing) in wrong {
                        let Kept { item, counted } = saved;
                        let link = &item.document.link;
                        let eid = item.tab["id"].as_str().unwrap_or("");
                        let count = match counted {
                            Counted::Saved => &mut summary.saved,
                            Counted::Skipped => &mut summary.skipped,
                            Counted::Renamed => &mut summary.renamed,
                            Counted::Empty => &mut summary.empty_tabs,
                        };
                        *count -= 1;
                        let place = report.borrow_mut().document(&link.document_id, None);
                        let new = matches!(counted, Counted::Saved | Counted::Empty);
                        let key = [
                            link.host.as_str(),
                            &link.document_id,
                            &link.workspace_or_version_id,
                            eid,
                        ];
                        if redone.insert(key.map(str::to_owned)) {
                            again += 1;
                            done -= 1;
                            report
                                .borrow_mut()
                                .item_again(place, &shown_tab(link, eid), new);
                            if drawing::is_drawing(&item.tab) {
                                found.drawings.push_back(item);
                            } else {
                                found.models.push_back(item);
                            }
                            continue;
                        }
                        let reason = if missing {
                            "A saved file was missing, also after saving it again."
                        } else {
                            "A saved file was damaged, also after saving it again."
                        };
                        not_repaired += 1;
                        let mark = document_info::Mark::Failed(reason.into());
                        about.mark(link, &item.document.mid, eid, mark);
                        summary.failed += 1;
                        summary.record_failure(reason);
                        report
                            .borrow_mut()
                            .item_lost(place, &shown_tab(link, eid), new, reason);
                        let address = address(link, eid);
                        let shown =
                            shown_document(&item.document.name, item.document.workspace.as_deref());
                        let names = [
                            shown.as_str(),
                            item.tab["name"].as_str().unwrap_or(""),
                            &address,
                        ];
                        name_failure(&mut log.borrow_mut(), events, names, reason);
                        events(Event::Error {
                            plain: reason.into(),
                        });
                    }
                    if again > 0 {
                        let tabs = if again == 1 { "tab" } else { "tabs" };
                        events(Event::Step {
                            text: format!(
                                "Saving {again} {tabs} again: a saved file was missing or damaged."
                            ),
                        });
                        continue;
                    }
                    let mut lent = drawing_formats::Run {
                        f: &mut f,
                        opts,
                        events,
                        log: &log,
                        clock,
                        free_space,
                        summary: &mut summary,
                        not_repaired: &mut not_repaired,
                        host: &mut current_host,
                    };
                    formats.check(&mut lent)?;
                    shapes_as.check(&mut lent)?;
                    if summary.not_right > 0 {
                        log.borrow_mut().append(&format!(
                            "{}\tcheck\tchecked={};not_right={};not_repaired={not_repaired}\n",
                            time::iso(clock.now()),
                            summary.checked,
                            summary.not_right,
                        ));
                    }
                    events(Event::Checked {
                        checked: summary.checked,
                        not_right: summary.not_right,
                        not_repaired,
                    });
                    break;
                };
                let total = (last_host && to_look.is_empty()).then_some(found.count);
                if !told_total && total.is_some_and(|total| total - done > 200) {
                    told_total = true;
                    events(Event::Step { text: format!("Found {} Part Studios, assemblies, drawings, Feature Studios, Variable Studios, and uploaded files. Onshape limits how many requests an account can make per day; {}", found.count, if opts.wait_for_allowance { "a run this size may wait for Onshape and carry on by itself." } else { "a run this size may stop partway and carry on in a later run." }) });
                }
                done += 1;
                let Item {
                    document:
                        Document {
                            link,
                            mut mid,
                            name,
                            workspace,
                        },
                    tab,
                } = item;
                let workspace = workspace.as_deref();
                let shown_name = shown_document(&name, workspace);
                let listed_mid = mid.clone();
                let without_file = summary.skipped + summary.renamed + summary.empty_tabs;
                // Files of named versions are saved ones too, beside the tabs found.
                f.total_items =
                    total.map(|total| total.saturating_sub(without_file) + versions.saved);
                f.disk_ready()?;
                f.check()?;
                disk::check(&opts.out_dir, free_space, events, false)?;
                // Only a tab saved again after the check can be of another host.
                if link.host != current_host {
                    f.use_host(&link.host)?;
                    f.wait_for_sign_in(false)?;
                    current_host.clone_from(&link.host);
                }
                let started = clock.now();
                // A studio is recorded like an uploaded file: only its size is ever checked.
                let uploaded = tab["elementType"] == "BLOB" || studios::is_studio(&tab);
                let eid = tab["id"].as_str().unwrap_or("");
                let identity = (link.host.as_str(), link.document_id.as_str(), eid);
                let address = address(&link, eid);
                let names = [
                    shown_name.as_str(),
                    tab["name"].as_str().unwrap_or(""),
                    &address,
                ];
                // Here only because a design uses it: then a refusal is a note, and no failure.
                let used = linked.holds(&link, eid);
                let refused = |e: &str| used && linked::no_access(e);
                let not_given = || {
                    page.borrow_mut().not_given(&link, eid);
                    report.borrow_mut().item_done(Ok(false), clock.monotonic());
                    events(Event::Step {
                        text: format!(
                            "{}: Onshape does not let your account save this tab, which another design uses. It is a note on the overview page.",
                            tab["name"].as_str().unwrap_or("Part Studio")
                        ),
                    });
                    show(true);
                };
                // The parts list of a document is about its current state.
                let old_parts = used
                    && tab["elementType"] == "PARTSTUDIO"
                    && revisions.keys().any(|(id, _)| *id == link.document_id);
                let place = report.borrow_mut().document(&link.document_id, None);
                report.borrow_mut().item(
                    place,
                    &shown_tab(&link, eid),
                    tab["name"].as_str().unwrap_or("Part Studio"),
                    clock.monotonic(),
                );
                show(true);
                // Another item, or a wait, may have shown that the document changed since it was
                // listed. Drawings are saved long after that, so the first one of a document always
                // looks. A version or a microversion never changes.
                let first_drawing =
                    drawing::is_drawing(&tab) && drawings_begun.insert(document_key(&link));
                let mut list_first = false;
                // The row of now of the one tab that a link names.
                let mut fresh = None;
                if let Some((current, waits)) = revisions.get_mut(&document_key(&link)) {
                    if (*waits != f.waits || first_drawing) && link.kind == "w" {
                        let now = f.waits;
                        match current_revision(&mut f, &link) {
                            Ok(revision) => {
                                if *current != revision {
                                    edited = look_again(&link, &name, workspace, &revision);
                                    let kind = tab["elementType"].as_str().unwrap_or("");
                                    list_first = unchanged::own_content(kind);
                                }
                                if list_first && edited.is_none() {
                                    match list_elements(&mut f, &link, &revision) {
                                        Ok((tabs, _)) => fresh = tabs.into_iter().next(),
                                        Err(e) if fetch::ends_run(&e) => return Err(e),
                                        // The item itself gives the reason.
                                        Err(_) => f.check()?,
                                    }
                                    if let Some(row) = &mut fresh {
                                        row["listedAt"] = json!(revision);
                                    }
                                    list_first = fresh.is_some();
                                }
                                (*current, *waits) = (revision, now);
                            }
                            Err(e) if fetch::ends_run(&e) => return Err(e),
                            // The item itself gives the reason.
                            Err(_) => f.check()?,
                        }
                    }
                    mid.clone_from(current);
                }
                // The edit may have been elsewhere in the document: the new list of tabs tells
                // whether this one has to be fetched at all.
                if list_first {
                    done -= 1;
                    let queue = if studios::is_studio(&tab) {
                        &mut found.studios
                    } else {
                        &mut found.models
                    };
                    let document = Document {
                        workspace: workspace.map(str::to_owned),
                        link,
                        mid: listed_mid,
                        name,
                    };
                    let tab = fresh.unwrap_or(tab);
                    queue.push_front(Item { document, tab });
                    continue;
                }
                page.borrow_mut().trying(&link, eid, &mid);
                // Together, so that a disk that goes away in this moment hides no unchanged file.
                let mut carried = false;
                let saved_before = f.with_disk(|| {
                    carried |= unchanged::carry_tab(&mut state, &link, &mid, workspace, &tab);
                    resume::saved_host(&state, &link.host, &link.document_id, eid, &mid)
                })?;
                if carried {
                    resume::store(opts.state_file.as_deref(), &state)?;
                }
                // A history without the finished shape is completed where it is, in the round of
                // the histories.
                let mut short = if saved_before && tab["elementType"] == "PARTSTUDIO" {
                    let at = [
                        link.host.as_str(),
                        link.document_id.as_str(),
                        eid,
                        mid.as_str(),
                    ];
                    short_history(&mut f, &mut state, opts.state_file.as_deref(), at)?
                } else {
                    None
                };
                // Only its last snapshot is missing: it says already what the design uses, also
                // when that snapshot cannot be had now.
                if let Some(short) = &short {
                    linked.source(&link, eid, Some(short.path.clone()));
                }
                if short.is_some() && opts.shapes_first && !history {
                    report.borrow_mut().shape_done(
                        place,
                        &shown_tab(&link, eid),
                        Ok(false),
                        clock.monotonic(),
                    );
                    show(true);
                    done -= 1;
                    let workspace = workspace.map(str::to_owned);
                    let document = Document {
                        link,
                        mid: listed_mid,
                        name,
                        workspace,
                    };
                    found.histories.push_back(Item { document, tab });
                    continue;
                }
                // One that cannot be read at all is no longer in the progress file: saved anew.
                let saved_before = saved_before
                    && resume::saved_host(&state, &link.host, &link.document_id, eid, &mid);
                let shape_only = opts.shapes_first
                    && !history
                    && tab["elementType"] == "PARTSTUDIO"
                    && !saved_before;
                // The document changed since its shape was saved. The new shape is asked for with the
                // others: a limit on those would hold up every history.
                let needs_shape = history
                    && lanes
                    && f.with_disk(|| found.needs_shape(&shapes, &state, &link, eid, &mid))?;
                if needs_shape {
                    done -= 1;
                    let workspace = workspace.map(str::to_owned);
                    let document = Document {
                        link,
                        mid: listed_mid,
                        name,
                        workspace,
                    };
                    found.models.push_back(Item { document, tab });
                    continue;
                }
                if shape_only {
                    let known = f.with_disk(|| {
                        let shape = shapes.get(&link.host, &link.document_id, eid, &mid);
                        shape.is_some()
                    })?;
                    if !known && lanes {
                        aside.begin(&mut f, Some(Kind::Shapes), false);
                    }
                    let mut waited_for_limit = std::mem::take(&mut f.waited_before);
                    // The list of parts that comes with the shape.
                    let mut listed = None;
                    let result = loop {
                        let known = f.with_disk(|| {
                            let shape = shapes.get(&link.host, &link.document_id, eid, &mid);
                            shape.is_some()
                        })?;
                        if known {
                            break Ok(false);
                        }
                        let row = |step: Option<resume::StepFile>| resume::Shape {
                            host: link.host.clone(),
                            document: link.document_id.clone(),
                            element: eid.into(),
                            microversion: mid.clone(),
                            step,
                        };
                        let mut note =
                            |step: &resume::StepFile| shapes.add(row(Some(step.clone())));
                        let result = layout
                            .options(opts, &link.host, &link.document_id, &name)
                            .and_then(|at| {
                                let stem = folders::stem(
                                    at.own_folder,
                                    &name,
                                    workspace,
                                    tab["name"].as_str().unwrap_or("Part Studio"),
                                );
                                bundle::save_shape(
                                    &mut f,
                                    &link,
                                    &mid,
                                    &stem,
                                    &tab,
                                    &at,
                                    &mut note,
                                    &mut listed,
                                )
                            });
                        let e = match result {
                            Ok(step) => {
                                match &step {
                                    Some(step) => events(Event::Saved {
                                        path: bundle::display_path(&step.path),
                                    }),
                                    None => shapes.add(row(None))?,
                                }
                                item_log(
                                    &mut log.borrow_mut(),
                                    clock,
                                    identity,
                                    "shape",
                                    step.map(|step| step.size),
                                    started,
                                )?;
                                refused_items.clear();
                                break Ok(true);
                            }
                            Err(e) => e,
                        };
                        if f.disk_again(&e)? {
                            continue;
                        }
                        f.check()?;
                        let gone = disk::gone(&opts.out_dir);
                        let broken = disk::halt_reason(&e)
                            .or(gone)
                            .or_else(|| disk::unwritable(&opts.out_dir));
                        if let Some(reason) = broken {
                            name_failure(&mut log.borrow_mut(), events, names, reason);
                            return Err(if gone.is_some() { e } else { reason.to_owned() });
                        }
                        // The same rules as for a whole tab below.
                        if fetch::translation_limit(&e) {
                            if f.only_this_limit(&e, waited_for_limit)? {
                                break Err(e);
                            }
                            waited_for_limit = true;
                            match f.wait_for_limit() {
                                Err(e) if f.is_aside() => break Err(e),
                                waited => waited?,
                            }
                            continue;
                        }
                        if f.is_aside() {
                            break Err(e);
                        }
                        if fetch::ends_run(&e) {
                            return Err(e);
                        }
                        if refused(&e) {
                            break Err(e);
                        }
                        let reason = refusal_reason(&tab, &e);
                        if refused_items.another_try(&e, &reason) {
                            f.wait_after_refusals(&e)?;
                            continue;
                        }
                        refused_items.stops_run(&mut f, &e, &reason)?;
                        break Err(e);
                    };
                    if !known && lanes && aside.end(&mut f, Some(Kind::Shapes), events) {
                        done -= 1;
                        let workspace = workspace.map(str::to_owned);
                        let document = Document {
                            link,
                            mid: listed_mid,
                            name,
                            workspace,
                        };
                        found.queue_of(from).push_front(Item { document, tab });
                        continue;
                    }
                    if matches!(&result, Err(e) if refused(e)) {
                        not_given();
                        continue;
                    }
                    found.begun(&link, &tab, false);
                    // One that failed is tried again after all others, and then with its history,
                    // which gives the reason.
                    let failed = result.is_err();
                    let again = failed && !second_try;
                    if opts.part_properties && result.is_ok() && !old_parts {
                        let document = Document {
                            link: link.clone(),
                            mid: mid.clone(),
                            name: name.clone(),
                            workspace: workspace.map(str::to_owned),
                        };
                        let item = Item {
                            document,
                            tab: tab.clone(),
                        };
                        if let Some(text) = &listed {
                            lists.note_shape(&item, text, &state, &shapes)?;
                        }
                        found.parts.push_back(item);
                    }
                    if result.is_ok() {
                        configured.queue(&link, &mid, &name, &tab, used);
                        about.mark(&link, &listed_mid, eid, document_info::Mark::Shape);
                        let step = shapes
                            .get(&link.host, &link.document_id, eid, &mid)
                            .and_then(|shape| shape.step.as_ref());
                        if let Some(step) = step {
                            shapes_as.queue(shape_formats::Job {
                                link: link.clone(),
                                mid: mid.clone(),
                                document: shown_name.clone(),
                                tab: tab.clone(),
                                step: step.path.clone(),
                                used,
                            });
                        }
                    }
                    report.borrow_mut().shape_done(
                        place,
                        &shown_tab(&link, eid),
                        result,
                        clock.monotonic(),
                    );
                    show(true);
                    done -= 1;
                    let workspace = workspace.map(str::to_owned);
                    let document = Document {
                        link,
                        mid: listed_mid,
                        name,
                        workspace,
                    };
                    let item = Item { document, tab };
                    if again {
                        found.failed_shapes.push_back(item);
                    } else if failed {
                        let eid = item.tab["id"].as_str().unwrap_or("");
                        let shown = shown_tab(&item.document.link, eid);
                        found.without_shape.insert(shown);
                        found.histories.push_back(item);
                    } else {
                        found.histories.push_back(item);
                    }
                    continue;
                }
                // How this tab was counted, when it has files.
                let mut counted = None;
                let mut saved_before = saved_before;
                // An uploaded file or a studio stands alone: nothing of it is written here.
                if saved_before && opts.save_step && !uploaded {
                    let restored = loop {
                        // None: the file was removed in this moment. The check at the end finds
                        // that.
                        let record =
                            state.saved_record_mut(&link.host, &link.document_id, eid, &mid);
                        let missing = record.is_none();
                        let damaged_path = record.as_ref().map(|record| record.path.clone());
                        let restored = record
                            .map_or(Ok(resume::RestoredStep::Unchanged), resume::restore_step);
                        if missing && f.disk_ready()? || disk_again(&mut f, &restored)? {
                            continue;
                        }
                        let restored = restored?;
                        if restored == resume::RestoredStep::Damaged {
                            if let Some(path) = damaged_path {
                                state.take_out(&HashSet::from([path]));
                            }
                            saved_before = false;
                            short = None;
                        }
                        break restored;
                    };
                    if let resume::RestoredStep::Written(path) = restored {
                        events(Event::Saved {
                            path: bundle::display_path(&path),
                        });
                    }
                    resume::store(opts.state_file.as_deref(), &state)?;
                }
                if saved_before && short.is_none() {
                    found.begun(&link, &tab, true);
                    found.settle(&link, eid, &listed_mid, Some(&mid));
                    // The name follows the place the file is in, not the choice of this run.
                    let in_folder = state
                        .saved_record_mut(&link.host, &link.document_id, eid, &mid)
                        .is_some_and(|record| {
                            layout.holds(&link.host, &link.document_id, &record.path)
                        });
                    let stem = folders::stem(
                        in_folder,
                        &name,
                        workspace,
                        tab["name"].as_str().unwrap_or("Part Studio"),
                    );
                    // A file named after another workspace at this revision keeps its name.
                    let own_name = state
                        .saved_record_mut(&link.host, &link.document_id, eid, &mid)
                        .is_some_and(|record| {
                            let named_after =
                                workspace.map(|_| link.workspace_or_version_id.as_str());
                            record.workspace.as_deref() == named_after
                        });
                    let mut finished = false;
                    let renamed = loop {
                        if !own_name {
                            break Ok(false);
                        }
                        let progress = opts.state_file.as_deref();
                        let renamed = resume::rename_saved(
                            &mut state,
                            progress,
                            &link.host,
                            &link.document_id,
                            eid,
                            &mid,
                            &stem,
                        );
                        match renamed {
                            Err(e) if f.disk_again(&e)? => {
                                // One that was begun is finished from its plan.
                                if progress.is_some_and(|path| resume::journal(path).exists()) {
                                    state = resume::load(progress)?;
                                    finished = true;
                                }
                            }
                            renamed => break renamed.map(|renamed| renamed || finished),
                        }
                    };
                    let renamed = match renamed {
                        Ok(renamed) => renamed,
                        Err(e) => {
                            summary.failed += 1;
                            item_log(
                                &mut log.borrow_mut(),
                                clock,
                                identity,
                                "failed",
                                None,
                                started,
                            )?;
                            summary.record_failure(&e);
                            name_failure(&mut log.borrow_mut(), events, names, &e);
                            report.borrow_mut().item_done(Err(&e), clock.monotonic());
                            let mark = document_info::Mark::Failed(e.clone());
                            about.mark(&link, &listed_mid, eid, mark);
                            events(Event::Error { plain: e });
                            continue;
                        }
                    };
                    item_log(
                        &mut log.borrow_mut(),
                        clock,
                        identity,
                        if renamed { "renamed" } else { "skipped" },
                        None,
                        started,
                    )?;
                    if renamed {
                        summary.renamed += 1;
                        counted = Some(Counted::Renamed);
                    } else {
                        summary.skipped += 1;
                        counted = Some(Counted::Skipped);
                    }
                    refused_items.clear();
                    let end_mark = state
                        .saved_record_mut(&link.host, &link.document_id, eid, &mid)
                        .and_then(|record| record.end_mark);
                    // Said again by every export: what is saved is still not the whole part.
                    report.borrow_mut().item_done(Ok(false), clock.monotonic());
                    tell_end_mark(events, &report, names, end_mark);
                } else if empties.contains(&link.host, &link.document_id, eid, &mid) {
                    found.settle(&link, eid, &listed_mid, Some(&mid));
                    item_log(
                        &mut log.borrow_mut(),
                        clock,
                        identity,
                        "skipped",
                        None,
                        started,
                    )?;
                    summary.empty_tabs += 1;
                    about.mark(&link, &listed_mid, eid, document_info::Mark::Empty);
                    refused_items.clear();
                    report.borrow_mut().item_done(Ok(false), clock.monotonic());
                } else {
                    let shown = tab["name"].as_str().unwrap_or("the Part Studio");
                    events(Event::Step {
                        text: if short.is_some() {
                            format!("Completing the saved history of {shown}…")
                        } else {
                            format!("Saving {shown}…")
                        },
                    });
                    // What Onshape was preparing before a long wait may be gone after it: an item that
                    // fails across a wait gets one more try. So does one whose document changed.
                    let mut tried_again = false;
                    // Everything with a limit of its own can be put aside for it.
                    let lane = if studios::is_studio(&tab) {
                        Some(Some(studios::kind(&tab)))
                    } else if history {
                        Some(None)
                    } else {
                        kinds::main_lane(&tab).filter(|_| lanes).map(Some)
                    };
                    if let Some(lane) = lane {
                        aside.begin(&mut f, lane, extras_left);
                    }
                    let mut waited_for_limit = std::mem::take(&mut f.waited_before);
                    waited_for_limit |=
                        history && found.refused_step.remove(&shown_tab(&link, eid));
                    let mut holds_nothing = false;
                    let mut end_mark = None;
                    let mut new_shape = false;
                    // The last snapshot of a short history, once Onshape sent it.
                    let mut snapshot = None;
                    let result = loop {
                        let waits = f.waits;
                        // After a wait the document can be at another revision: that one is saved
                        // as a whole.
                        if short.as_ref().is_some_and(|short| short.mid != mid) {
                            short = None;
                        }
                        // The folder is made only for a tab that is saved now.
                        let place = if short.is_some() {
                            Ok(std::borrow::Cow::Borrowed(opts))
                        } else {
                            layout.options(opts, &link.host, &link.document_id, &name)
                        };
                        // Used only when the folder could be made: see the error below.
                        let at: &Options = place.as_deref().unwrap_or(opts);
                        f.expect(arriving::Note::Tab {
                            host: link.host.clone(),
                            document: link.document_id.clone(),
                            element: eid.into(),
                            microversion: mid.clone(),
                            uploaded,
                            workspace: match &short {
                                Some(old) => old.workspace.clone(),
                                None => workspace.map(|_| link.workspace_or_version_id.clone()),
                            },
                            step: short.as_ref().and_then(|old| {
                                let step = old.step_path.as_ref()?;
                                (step.parent() == old.path.parent())
                                    .then(|| file_name_of(step))
                                    .flatten()
                            }),
                            tab: unchanged::saved_tab(&tab, &mid),
                        });
                        let single = match &place {
                            Err(e) => Some(Err(e.clone())),
                            Ok(_) if tab["elementType"] == "ASSEMBLY" => Some(assembly::save(
                                &mut f, &link, &mid, &name, workspace, &tab, at,
                            )),
                            Ok(_) if drawing::is_drawing(&tab) => Some(
                                drawing::save(&mut f, &link, &mid, &name, workspace, &tab, at)
                                    .map(Some),
                            ),
                            Ok(_) if studios::is_studio(&tab) => {
                                let tab_name = tab["name"].as_str().unwrap_or("Studio");
                                let stem = folders::stem(at.own_folder, &name, workspace, tab_name);
                                Some(
                                    refused_studios
                                        .save(&mut f, &link, &mid, &stem, &tab, at)
                                        .map(Some),
                                )
                            }
                            Ok(_) => None,
                        };
                        let result = if let Some(old) = &short {
                            let record = (eid, old.path.as_path());
                            let put = old_histories::repair(
                                &mut f,
                                &link,
                                &mid,
                                record,
                                old.short,
                                &mut snapshot,
                            );
                            if put == Ok(false) {
                                // It is damaged, which nobody looked at before: saved anew.
                                state.take_out(&HashSet::from([old.path.clone()]));
                                short = None;
                                continue;
                            }
                            end_mark = old.short.end_mark;
                            put.and_then(|_| {
                                let size = disk::size_of(
                                    &old.path,
                                    "Could not check the saved bundle file.",
                                )?;
                                Ok(Some((old.path.clone(), old.step_path.clone(), false, size)))
                            })
                        } else if let Some(saved) = single {
                            // No file: an assembly with nothing in it.
                            saved.and_then(|path| {
                                let Some(path) = path else {
                                    return Ok(None);
                                };
                                let size = disk::size_of(&path, "Could not check the saved file.")?;
                                Ok(Some((path, None, false, size)))
                            })
                        } else if uploaded {
                            files::save(&mut f, &link, &mid, workspace, &tab, at)
                                .map(|(path, size)| Some((path, None, false, size)))
                        } else {
                            let shape = shapes
                                .get(&link.host, &link.document_id, eid, &mid)
                                .and_then(|shape| shape.step.clone());
                            let old_bundles = history_savings::bundles_of(
                                &state,
                                &link.host,
                                &link.document_id,
                                eid,
                            );
                            bundle::save_with(
                                &mut f,
                                &link,
                                &mid,
                                &name,
                                workspace,
                                &tab,
                                at,
                                shape.as_ref(),
                                &old_bundles,
                                &mut holds_nothing,
                                &mut end_mark,
                            )
                            .map(Some)
                        };
                        if disk_again(&mut f, &result)? {
                            continue;
                        }
                        if let Err(e) = &result {
                            // A translation reports a limit in its answer, not as a refusal. It can
                            // be the account's, or one of this item only, such as its size: see
                            // `Fetcher::only_this_limit`.
                            let limited = fetch::translation_limit(e);
                            if limited && f.only_this_limit(e, waited_for_limit)? {
                                break Err(fetch::item_limit(e, waited_for_limit));
                            }
                            let limited = limited && opts.wait_for_allowance;
                            let changed = e.starts_with(bundle::CHANGED);
                            let again = (f.waits > waits || changed)
                                && !tried_again
                                && !fetch::ends_run(e)
                                && disk::halt_reason(e).is_none();
                            if limited {
                                waited_for_limit = true;
                                if let Err(e) = f.for_step(|f| f.wait_for_limit()) {
                                    break Err(e);
                                }
                            }
                            if limited || again {
                                f.check()?;
                                tried_again |= again;
                                if link.kind == "w" {
                                    let now = f.waits;
                                    match current_revision(&mut f, &link) {
                                        Ok(revision) => {
                                            if mid != revision {
                                                edited =
                                                    look_again(&link, &name, workspace, &revision);
                                            }
                                            mid.clone_from(&revision);
                                            revisions.insert(document_key(&link), (revision, now));
                                        }
                                        Err(e) if fetch::ends_run(&e) => break Err(e),
                                        Err(_) if changed => break result,
                                        Err(_) => f.check()?,
                                    }
                                }
                                // See above: a changed document needs a new shape first.
                                new_shape = history
                                    && lanes
                                    && found.needs_shape(&shapes, &state, &link, eid, &mid);
                                if new_shape {
                                    break result;
                                }
                                continue;
                            }
                            if opts.wait_for_allowance
                                && !studios::is_studio(&tab)
                                && !fetch::ends_run(e)
                                && !refused(e)
                                && disk::halt_reason(e).is_none()
                                && (disk::watched() || disk::writable(&opts.out_dir))
                                && refused_items.another_try(e, &refusal_reason(&tab, e))
                            {
                                if let Err(e) = f.wait_after_refusals(e) {
                                    break Err(e);
                                }
                                continue;
                            }
                        }
                        break result;
                    };
                    // Only the STEP file of this history has to wait: the others go on.
                    let for_step = f.aside_for_step();
                    if lane.is_some_and(|lane| aside.end(&mut f, lane, events)) || new_shape {
                        if for_step == Some(true) {
                            found.refused_step.insert(shown_tab(&link, eid));
                        }
                        done -= 1;
                        let workspace = workspace.map(str::to_owned);
                        let document = Document {
                            link,
                            mid: listed_mid,
                            name,
                            workspace,
                        };
                        if new_shape {
                            found.models.push_back(Item { document, tab });
                        } else if for_step.is_some() {
                            found.without_step.push_back(Item { document, tab });
                        } else {
                            found.queue_of(from).push_front(Item { document, tab });
                        }
                        continue;
                    }
                    found.begun(&link, &tab, true);
                    match result {
                        Ok(None) => {
                            empties.add(&link.host, &link.document_id, eid, &mid)?;
                            about.mark(&link, &listed_mid, eid, document_info::Mark::Empty);
                            found.settle(&link, eid, &listed_mid, Some(&mid));
                            // Done, with nothing to write.
                            summary.empty_tabs += 1;
                            report.borrow_mut().item_empty(clock.monotonic());
                            item_log(
                                &mut log.borrow_mut(),
                                clock,
                                identity,
                                "empty",
                                None,
                                started,
                            )?;
                            refused_items.clear();
                            events(Event::Step {
                                text: format!(
                                    "{}: empty assembly, so there is no STEP file for it.",
                                    tab["name"].as_str().unwrap_or("Assembly")
                                ),
                            });
                        }
                        Ok(Some((path, step_path, sketch_only, file_size))) => {
                            if short.is_some() {
                                state.take_out(&HashSet::from([path.clone()]));
                            }
                            state.push_written(
                                resume::HostedRecord {
                                    host: link.host.clone(),
                                    record: resume::Record {
                                        document: link.document_id.clone(),
                                        element: eid.into(),
                                        microversion: mid.clone(),
                                        path: path.clone(),
                                        step_path: step_path.clone(),
                                        uploaded,
                                        workspace: match &short {
                                            Some(old) => old.workspace.clone(),
                                            None => workspace
                                                .map(|_| link.workspace_or_version_id.clone()),
                                        },
                                        end_mark,
                                        end_checked: tab["elementType"] == "PARTSTUDIO"
                                            && !uploaded,
                                        tab: unchanged::saved_tab(&tab, &mid),
                                        // Every history that is saved or completed now has it.
                                        finish_checked: end_mark.is_some(),
                                    },
                                },
                                file_size,
                            );
                            found.settle(&link, eid, &listed_mid, Some(&mid));
                            if holds_nothing {
                                summary.empty_tabs += 1;
                                counted = Some(Counted::Empty);
                            } else {
                                summary.saved += 1;
                                counted = Some(Counted::Saved);
                            }
                            f.saved_items = summary.saved;
                            report.borrow_mut().item_done(Ok(true), clock.monotonic());
                            resume::store(opts.state_file.as_deref(), &state)?;
                            f.noted();
                            item_log(
                                &mut log.borrow_mut(),
                                clock,
                                identity,
                                "saved",
                                Some(file_size),
                                started,
                            )?;
                            if !uploaded && history_page::is_history(&path) {
                                let own = |page: &Path| {
                                    state.iter().any(|r| r.uploaded && r.path == page)
                                };
                                if let Err(trouble) = history_page::make(&path, &own) {
                                    let outcome = trouble.outcome();
                                    let mut log = log.borrow_mut();
                                    item_log(&mut log, clock, identity, outcome, None, started)?;
                                    no_page.insert(path.clone());
                                }
                            }
                            refused_items.clear();
                            events(Event::Saved {
                                path: bundle::display_path(&path),
                            });
                            let told = shapes
                                .get(&link.host, &link.document_id, eid, &mid)
                                .and_then(|shape| shape.step.as_ref())
                                .map(|step| step.path.clone());
                            // The STEP file of a history that was completed is an earlier one.
                            let new_step = step_path
                                .filter(|path| Some(path) != told.as_ref() && short.is_none());
                            if let Some(path) = new_step {
                                events(Event::Saved {
                                    path: bundle::display_path(&path),
                                });
                            }
                            if uploaded && file_size == 0 {
                                events(Event::Step {
                                    text: format!(
                                        "{} is an empty file in Onshape, so an empty file was saved.",
                                        tab["name"].as_str().unwrap_or("The uploaded file")
                                    ),
                                });
                            }
                            if holds_nothing {
                                events(Event::Step {
                                    text: format!(
                                        "{}: empty Part Studio, so there is no STEP file for it.",
                                        tab["name"].as_str().unwrap_or("Part Studio")
                                    ),
                                });
                            } else if sketch_only {
                                let part_studio =
                                    tab["name"].as_str().unwrap_or("Part Studio").to_owned();
                                let reason = if end_mark.is_some() {
                                    "has no part before its end mark"
                                } else {
                                    "has only sketches"
                                };
                                events(Event::Step {
                                    text: format!(
                                        "{part_studio} {reason}, so there is no STEP file for it."
                                    ),
                                });
                                events(Event::NoStep { part_studio });
                            }
                            tell_end_mark(events, &report, names, end_mark);
                        }
                        Err(e) => {
                            f.check()?;
                            let gone = disk::gone(&opts.out_dir);
                            let broken = disk::halt_reason(&e)
                                .or(gone)
                                .or_else(|| disk::unwritable(&opts.out_dir));
                            if let Some(reason) = broken {
                                name_failure(&mut log.borrow_mut(), events, names, reason);
                                // The end of the run finds a folder that is gone by itself.
                                return Err(if gone.is_some() { e } else { reason.to_owned() });
                            }
                            if refused(&e) {
                                if studios::is_studio(&tab) {
                                    refused_studios.uncount(&tab);
                                }
                                if short.is_some() {
                                    // Its files are saved, and they stay.
                                    report.borrow_mut().item_done(Ok(false), clock.monotonic());
                                    events(Event::Step {
                                        text: format!(
                                            "{}: Onshape does not let your account open this tab, which another design uses, so the end of its saved history is still missing. The saved file stays, and a later run asks again.",
                                            tab["name"].as_str().unwrap_or("Part Studio")
                                        ),
                                    });
                                    show(true);
                                } else {
                                    not_given();
                                }
                                continue;
                            }
                            item_log(
                                &mut log.borrow_mut(),
                                clock,
                                identity,
                                "failed",
                                None,
                                started,
                            )?;
                            if fetch::ends_run(&e) {
                                return Err(e);
                            }
                            summary.failed += 1;
                            summary.record_failure(&e);
                            report.borrow_mut().item_done(Err(&e), clock.monotonic());
                            name_failure(&mut log.borrow_mut(), events, names, &e);
                            let mark = document_info::Mark::Failed(e.clone());
                            about.mark(&link, &listed_mid, eid, mark);
                            let reason = refusal_reason(&tab, &e);
                            // Studios are given up on by themselves: see `studios::Refused`.
                            if !studios::is_studio(&tab)
                                && refused_items.stops_run(&mut f, &e, &reason)?
                            {
                                let plain = refused_text(&e);
                                halt_code = HaltCode::refusal(&e);
                                summary.halted = Some(plain.clone());
                                events(Event::Error { plain });
                                return Ok(());
                            }
                            found.settle(&link, eid, &listed_mid, None);
                            events(Event::Error { plain: e });
                        }
                    }
                }
                page.borrow_mut().done(&link, eid, &mid);
                // An assembly with its STEP file, also one saved by an earlier version.
                if opts.assembly_definitions
                    && counted.is_some()
                    && tab["elementType"] == "ASSEMBLY"
                {
                    let document = Document {
                        link: link.clone(),
                        mid: mid.clone(),
                        name: name.clone(),
                        workspace: workspace.map(str::to_owned),
                    };
                    found.definitions.push_back(Item {
                        document,
                        tab: tab.clone(),
                    });
                }
                if opts.part_properties
                    && counted.is_some()
                    && !old_parts
                    && (tab["elementType"] == "PARTSTUDIO" || tab["elementType"] == "ASSEMBLY")
                {
                    let document = Document {
                        link: link.clone(),
                        mid: mid.clone(),
                        name: name.clone(),
                        workspace: workspace.map(str::to_owned),
                    };
                    found.parts.push_back(Item {
                        document,
                        tab: tab.clone(),
                    });
                }
                if counted.is_some() {
                    configured.queue(&link, &mid, &name, &tab, used);
                }
                if counted.is_some() && drawing::is_drawing(&tab) {
                    // The other formats get the name of the PDF.
                    let pdf = state
                        .saved_record_mut(&link.host, &link.document_id, eid, &mid)
                        .and_then(|record| {
                            let stem = record.path.file_stem()?.to_str()?.to_owned();
                            Some((record.path.parent()?.to_owned(), stem))
                        });
                    if let Some((dir, stem)) = pdf {
                        formats.queue(drawing_formats::Job {
                            link: link.clone(),
                            mid: mid.clone(),
                            document: shown_name.clone(),
                            tab: tab.clone(),
                            stem,
                            dir,
                        });
                    }
                }
                if counted.is_some() && !uploaded && !drawing::is_drawing(&tab) {
                    // The STEP file of a Part Studio is beside its bundle; that of an assembly
                    // is its record. One with only sketches has none.
                    let step = state
                        .saved_record_mut(&link.host, &link.document_id, eid, &mid)
                        .and_then(|record| {
                            let own = record.path.extension().is_some_and(|e| e == "step");
                            record
                                .step_path
                                .clone()
                                .or_else(|| own.then(|| record.path.clone()))
                        });
                    if let Some(step) = step {
                        shapes_as.queue(shape_formats::Job {
                            link: link.clone(),
                            mid: mid.clone(),
                            document: shown_name.clone(),
                            tab: tab.clone(),
                            step,
                            used,
                        });
                    }
                }
                if counted.is_some() && tab["elementType"] == "PARTSTUDIO" {
                    let bundle = state
                        .saved_record_mut(&link.host, &link.document_id, eid, &mid)
                        .map(|record| record.path.clone());
                    linked.source(&link, eid, bundle);
                }
                if let Some(counted) = counted {
                    about.mark(&link, &listed_mid, eid, document_info::Mark::Saved);
                    let document = Document {
                        link: link.clone(),
                        mid: mid.clone(),
                        name: name.clone(),
                        workspace: workspace.map(str::to_owned),
                    };
                    let tab = tab.clone();
                    kept.push(Kept {
                        item: Item { document, tab },
                        counted,
                    });
                }
                events(Event::Progress {
                    n: done,
                    total: total.unwrap_or(0),
                });
                show(true);
            }
        }
        // The files that say what was saved, and every list that is still kept, while a disk that
        // fails is still waited for. After this they are written only when something changed.
        while disk::watched() {
            about.flush(&mut f);
            lists.flush(&mut f, &mut layout);
            if !f.disk_ready()? {
                break;
            }
        }
        Ok(())
    })();
    if disk::finish(free_space) {
        log.borrow_mut().reopen();
    }
    // Also after a run that ended early: what it saved is in the files. No requests. A folder that
    // does not answer would hold up the end: the next export writes them.
    if disk::answers() {
        about.flush(&mut f);
        lists.flush(&mut f, &mut layout);
        layout.tidy();
    }
    summary.stopped = cancel.load(Ordering::Relaxed);
    if run.is_ok() && summary.halted.is_none() && !summary.stopped {
        report.borrow_mut().finish();
    }
    show(false);
    if let Err(e) = run {
        if !summary.stopped {
            let gone = disk::missing(&opts.out_dir).then_some(disk::UNAVAILABLE);
            if let Some(reason) = disk::halt_reason(&e).or(gone) {
                summary.failed += 1;
                summary.record_failure(reason);
                halt_code = if reason == disk::FULL {
                    HaltCode::DiskFull
                } else {
                    HaltCode::Other
                };
                summary.halted = Some(reason.into());
                events(Event::Error {
                    plain: reason.into(),
                });
            } else if let Some(reason) = e.strip_prefix(fetch::LIMIT_REACHED) {
                let continuation = if reason.contains("nearly used up") {
                    "run it again tomorrow"
                } else if reason.contains("until ") {
                    "run it again after that"
                } else {
                    "run it again later"
                };
                let saved = if summary.saved == 1 {
                    "1 tab".to_owned()
                } else {
                    format!("{} tabs", summary.saved)
                };
                let message = if f.listing {
                    format!("{reason} The list of your documents was not read to the end, so nothing was exported; {continuation}. The list is then read from the start.")
                } else {
                    format!("{reason} Saved {saved}; {continuation} and it carries on where it stopped. See lifeboat-onshape.log for details.")
                };
                halt_code = HaltCode::Limit;
                summary.halted = Some(message.clone());
                events(Event::Error { plain: message });
            } else if fetch::ends_run(&e) {
                halt_code = HaltCode::BrowserClosed;
                summary.halted = Some(e.clone());
                events(Event::Error { plain: e });
            } else {
                summary.failed += 1;
                summary.record_failure(&e);
                events(Event::Error { plain: e });
            }
        }
    }
    // Before the overview is written, which links to these pages. A failed one costs a log line.
    let writable = !matches!(halt_code, HaltCode::DiskFull) && !disk::missing(&opts.out_dir);
    if loaded && !summary.stopped && writable {
        let mut failed = |record: &resume::HostedRecord, trouble: &history_page::Trouble| {
            if no_page.contains(&record.path) {
                return;
            }
            let identity = (
                record.host.as_str(),
                record.document.as_str(),
                record.element.as_str(),
            );
            let (outcome, now) = (trouble.outcome(), clock.now());
            let _ = item_log(&mut log.borrow_mut(), clock, identity, outcome, None, now);
        };
        history_page::make_missing(&opts.out_dir, &state, &cancel, events, &mut failed);
    }
    if log.borrow().has_failed_items() {
        events(Event::Step {
            text: format!(
                "{FAILED_LIST} in the output folder lists each item that failed, with its reason."
            ),
        });
    }
    if summary.folders_not_opened > 0 {
        let text = documents::not_opened_text(summary.folders_not_opened);
        log.borrow_mut()
            .append(&format!("{}\tfolders\t{text}\n", time::iso(clock.now())));
        events(Event::Step { text });
    }
    let log_result = item_log(
        &mut log.borrow_mut(),
        clock,
        ("", "", ""),
        &summary_outcome(&summary, halt_code),
        None,
        run_started,
    );
    if let Err(e) = log_result {
        if let Some(reason) = disk::halt_reason(&e) {
            if summary.halted.as_deref() != Some(reason) {
                summary.failed += 1;
                summary.record_failure(reason);
                summary.halted = Some(reason.into());
                halt_code = if reason == disk::FULL {
                    HaltCode::DiskFull
                } else {
                    HaltCode::Other
                };
                events(Event::Error {
                    plain: reason.into(),
                });
            }
        } else {
            return Err(e);
        }
    }
    // Without the saved progress, an older page is better than a new one.
    if loaded && disk::answers() {
        let mut page = page.borrow_mut();
        // What is not read in this time counts as not known, and the next export goes on with it.
        let time = if summary.stopped { 2 } else { 60 };
        page.look_at_configurations(&state, Duration::from_secs(time));
        summary.configurations = page.write(&opts.out_dir, &state, &shapes, &empties, clock.now());
        let local = document_info::Local {
            state: &state,
            shapes: &shapes,
            empties: &empties,
        };
        let linked = page.linked(&opts.out_dir, &local);
        // In a folder that went away, everything looks as if it is not in the backup.
        summary.linked_documents = linked.filter(|_| !disk::missing(&opts.out_dir));
    }
    if disk::finish(free_space) {
        log.borrow_mut().reopen();
    }
    if disk::unwritten() {
        events(Event::Step {
            text: disk::UNWRITTEN.into(),
        });
    }
    events(finished(&summary, halt_code));
    Ok(summary)
}
fn finished(summary: &Summary, halt_code: HaltCode) -> Event {
    Event::Finished {
        renamed: summary.renamed,
        skipped: summary.skipped,
        saved: summary.saved,
        failed: summary.failed,
        stopped: summary.stopped,
        halted: (summary.halted.is_some() && !summary.stopped).then(|| halt_code.as_str()),
        folders_not_opened: summary.folders_not_opened,
        not_saved: summary.not_saved.clone(),
        empty_tabs: summary.empty_tabs,
        same_shape_tabs: summary.same_shape_tabs,
        linked_documents: summary.linked_documents,
        configurations: summary.configurations.clone(),
    }
}
/// Makes the folder ready for the lists to be read. A disk that is full now, or that goes away
/// meanwhile, is waited for, and then all of this is done once more: each part of it can be.
fn open_when_ready(
    f: &mut Fetcher<'_>,
    opts: &Options,
    events: &dyn Fn(Event),
) -> Result<folders::Layout, String> {
    loop {
        f.disk_ready()?;
        let opened = open_folder(opts, events);
        if !disk_again(f, &opened)? && !f.disk_ready()? {
            return opened;
        }
    }
}
fn open_folder(opts: &Options, events: &dyn Fn(Event)) -> Result<folders::Layout, String> {
    let state_file = opts.state_file.as_deref();
    // A backup folder that was moved or copied goes on with its own files.
    if let Some(state_file) = state_file {
        if moved::follow(&opts.out_dir, state_file)? {
            events(Event::Step {
                text: "This folder was moved or copied. The export goes on with the files in it."
                    .into(),
            });
        }
    }
    // Before the run writes anything: a folder with saved files stays as it is.
    let sorted = folders::sorted(opts.folders, &opts.out_dir, state_file);
    let layout = folders::Layout::open(opts.folders, sorted, &opts.out_dir, state_file)?;
    // Before any list is loaded, and before temporary files are cleaned up.
    if let Some(state_file) = state_file {
        arriving::take_over(&opts.out_dir, state_file)?;
    }
    Ok(layout)
}
/// What is saved already. It can be read once more when the disk went away meanwhile.
fn read_saved(
    opts: &Options,
    layout: &folders::Layout,
) -> Result<(resume::State, resume::Empties, resume::Shapes), String> {
    let state_file = opts.state_file.as_deref();
    cleanup_temps(&opts.out_dir).map_err(|_| "Could not clean up unfinished export files.")?;
    if let Some(parent) = state_file.and_then(Path::parent) {
        cleanup_temps(parent).map_err(|_| "Could not clean up unfinished progress files.")?;
    }
    let mut saved_in = layout.document_folders();
    for folder in &saved_in {
        cleanup_temps(folder).map_err(|_| "Could not clean up unfinished export files.")?;
    }
    saved_in.insert(0, opts.out_dir.clone());
    let mut state = resume::load(state_file)?;
    if let Some(state_file) = state_file {
        moved::leave_outside(&mut state, &opts.out_dir, state_file);
    }
    resume::recover_all(&saved_in, &mut state);
    let empties = resume::Empties::load(state_file);
    Ok((state, empties, resume::Shapes::load(state_file)))
}
/// Whether something failed because of the disk. Then the disk is back now, and it is done again.
fn disk_again<T>(f: &mut Fetcher<'_>, result: &Result<T, String>) -> Result<bool, String> {
    match result {
        Err(e) => f.disk_again(e),
        Ok(_) => Ok(false),
    }
}
/// How the overview tells the tabs of a document and its workspaces apart.
fn shown_tab(link: &Link, tab: &str) -> String {
    format!("{}/{tab}", link.workspace_or_version_id)
}
/// Shows in the overview that a document, or a part of it, could not be listed.
fn document_failed(report: &std::cell::RefCell<overview::Report>, id: &str, reason: &str) {
    let mut report = report.borrow_mut();
    let place = report.document(id, None);
    report.document_failed(place, reason);
}
/// What to ask Onshape about next, once everything found so far is saved.
enum Look {
    /// The tabs of a document. Its name is known when it comes from the account's list, which
    /// saves a request.
    AtDocument(Link, Option<String>),
    /// Which workspaces a document has beside its default one.
    ForWorkspaces {
        document: String,
        name: String,
        default: Option<String>,
    },
    /// The tabs of a workspace beside the default one.
    AtWorkspace {
        link: Link,
        name: String,
        workspace: String,
    },
}
/// A document at the revision its tabs were listed at.
#[derive(Clone)]
struct Document {
    link: Link,
    mid: String,
    name: String,
    /// The name of the workspace, when it is not the default one.
    workspace: Option<String>,
}
/// How the window and the list of failed items name a document.
fn shown_document(name: &str, workspace: Option<&str>) -> String {
    match workspace {
        Some(workspace) => format!("{name} (workspace {workspace})"),
        None => name.to_owned(),
    }
}
#[derive(Clone)]
struct Item {
    document: Document,
    tab: Value,
}
/// The queue of [`Found`] that an item was taken from, for one that is put aside.
#[derive(Clone, Copy)]
enum Queue {
    Models,
    Drawings,
    WorkspaceDrawings,
    FailedShapes,
    Studios,
    Histories,
}
#[derive(Clone, Copy, PartialEq)]
enum Counted {
    Saved,
    Skipped,
    Renamed,
    /// A Part Studio with nothing in it: its history is saved.
    Empty,
}
/// A tab with saved files, and how the run counted it.
struct Kept {
    item: Item,
    counted: Counted,
}
/// The tabs found so far, and those still to export.
#[derive(Default)]
struct Found {
    models: VecDeque<Item>,
    drawings: VecDeque<Item>,
    /// Drawings of workspaces beside the default ones: after all others.
    workspace_drawings: VecDeque<Item>,
    /// Part Studios whose shape was not saved at the first try: before the first history.
    failed_shapes: VecDeque<Item>,
    /// Feature Studios and Variable Studios: after all shapes, drawings, and files.
    studios: VecDeque<Item>,
    /// Saved assemblies whose list of parts may be missing: before the first history.
    definitions: VecDeque<Item>,
    /// Saved tabs whose part properties may be missing: before the first history.
    parts: VecDeque<Item>,
    /// Part Studios of which only the shape is saved: after everything else.
    histories: VecDeque<Item>,
    /// Histories that wait only for a STEP file of their own.
    without_step: VecDeque<Item>,
    /// Those of them whose STEP file Onshape refused: it has been waited for once.
    refused_step: HashSet<String>,
    /// The documents of which one Part Studio has its shape, and its history.
    with_shape: HashSet<String>,
    /// Part Studios whose shape failed twice: it is asked for once more with the history.
    without_shape: HashSet<String>,
    with_history: HashSet<String>,
    /// Tabs to export, finished ones included.
    count: usize,
    /// Host, document, state in the link (such as a workspace), and tab.
    seen: HashSet<[String; 4]>,
    /// The tabs that are saved or will be, by host, document, revision, and tab. Each has the same
    /// tab of other links at that revision: see [`Found::settle`].
    by_revision: HashMap<[String; 4], Vec<Item>>,
    /// Links to the same document count its tabs once: host, document, and tab.
    left_out: HashSet<[String; 3]>,
    told_assemblies: bool,
    told_drawings: bool,
    /// The document of each tab queued since the overview last counted them.
    new: Vec<(String, overview::Tab)>,
}
impl Found {
    fn queue_of(&mut self, queue: Queue) -> &mut VecDeque<Item> {
        match queue {
            Queue::Models => &mut self.models,
            Queue::Drawings => &mut self.drawings,
            Queue::WorkspaceDrawings => &mut self.workspace_drawings,
            Queue::FailedShapes => &mut self.failed_shapes,
            Queue::Studios => &mut self.studios,
            Queue::Histories => &mut self.histories,
        }
    }

    /// The next history. With `shaped`, first those whose shape is saved: the others also ask for
    /// STEP files, and a limit on those would then hold up every history. One that is saved and
    /// only short needs none. Those of documents that are only here because a design uses them
    /// (`used`) come after them.
    fn next_history(
        &mut self,
        shaped: Option<(&resume::Shapes, &resume::State)>,
        used: impl Fn(&Link, &str) -> bool,
    ) -> Option<Item> {
        let at = shaped.and_then(|(shapes, state)| {
            let has_shape = |item: &Item| {
                let Document { link, mid, .. } = &item.document;
                let eid = item.tab["id"].as_str().unwrap_or("");
                let shape = shapes.get(&link.host, &link.document_id, eid, mid);
                shape.is_some()
                    || resume::saved_host(state, &link.host, &link.document_id, eid, mid)
            };
            let own = |item: &Item| {
                let eid = item.tab["id"].as_str().unwrap_or("");
                !used(&item.document.link, eid) && has_shape(item)
            };
            kinds::next_place(&self.histories, &self.with_history, own)
                .or_else(|| kinds::next_place(&self.histories, &self.with_history, has_shape))
        });
        self.histories.remove(at.unwrap_or(0))
    }

    /// Nothing of the first round is left, also nothing that waits for a limit. Before that, no
    /// other document may take a share of what Onshape gives out in a day.
    fn first_round_done(&self) -> bool {
        [
            &self.models,
            &self.drawings,
            &self.workspace_drawings,
            &self.failed_shapes,
        ]
        .iter()
        .all(|queue| queue.is_empty())
    }

    /// Whether the shape at this revision is still to be asked for in the first round.
    fn needs_shape(
        &self,
        shapes: &resume::Shapes,
        state: &resume::State,
        link: &Link,
        eid: &str,
        mid: &str,
    ) -> bool {
        let (host, document) = (&link.host, &link.document_id);
        shapes.get(host, document, eid, mid).is_none()
            && !resume::saved_host(state, host, document, eid, mid)
            && !self.without_shape.contains(&shown_tab(link, eid))
    }

    /// This document has the shape of one of its Part Studios or an assembly, or also a history.
    /// One that failed counts too: the others come before its next one.
    fn begun(&mut self, link: &Link, tab: &Value, history: bool) {
        if history && tab["elementType"] == "PARTSTUDIO" {
            self.with_history.insert(link.document_id.clone());
        }
        if matches!(kinds::main_lane(tab), Some(Kind::Shapes | Kind::Assemblies)) {
            self.with_shape.insert(link.document_id.clone());
        }
    }

    /// Adds the tabs of a document that are not known yet: those to save, and those of other types.
    fn add(
        &mut self,
        document: &Document,
        (tabs, mut left_out): (Vec<Value>, Vec<Value>),
        opts: &Options,
        events: &dyn Fn(Event),
        not_saved: &mut BTreeMap<String, usize>,
    ) {
        let link = &document.link;
        let id = |tab: &Value| tab["id"].as_str().unwrap_or("").to_owned();
        for mut tab in tabs {
            if tab["elementType"] == "ASSEMBLY" && !opts.save_step {
                if !self.told_assemblies {
                    events(Event::Step {
                        text: "Skipping assemblies: STEP files are turned off.".into(),
                    });
                    self.told_assemblies = true;
                }
                left_out.push(tab);
                continue;
            }
            if drawing::is_drawing(&tab) && !opts.save_drawings {
                if !self.told_drawings {
                    events(Event::Step {
                        text: "Skipping drawings: PDF files are turned off.".into(),
                    });
                    self.told_drawings = true;
                }
                left_out.push(tab);
                continue;
            }
            // By link for a tab seen before an edit, by revision for two links to the same state.
            let [by_revision, by_link] = [&document.mid, &link.workspace_or_version_id].map(|at| {
                [
                    link.host.clone(),
                    link.document_id.clone(),
                    at.clone(),
                    id(&tab),
                ]
            });
            if !self.seen.insert(by_link) {
                self.listed_again(document, tab);
                continue;
            }
            // The revision of the tab in this row is that of this document revision only.
            tab["listedAt"] = json!(document.mid);
            let item = Item {
                document: document.clone(),
                tab,
            };
            if let Some(others) = self.by_revision.get_mut(&by_revision) {
                others.push(item);
                continue;
            }
            self.by_revision.insert(by_revision, Vec::new());
            self.queue(item);
        }
        for tab in left_out {
            let key = [link.host.clone(), link.document_id.clone(), id(&tab)];
            if self.left_out.insert(key) {
                *not_saved.entry(files::tab_type(&tab)).or_default() += 1;
            }
        }
    }
    /// A tab that is known was listed again after an edit. An uploaded file or a Feature Studio that
    /// still waits for its turn is saved as it is now, so its name and revision are those of now.
    /// The other kinds keep the row they were found with.
    fn listed_again(&mut self, document: &Document, mut tab: Value) {
        if !unchanged::own_content(tab["elementType"].as_str().unwrap_or("")) {
            return;
        }
        let link = &document.link;
        let waiting = self
            .models
            .iter_mut()
            .chain(&mut self.studios)
            .find(|item| {
                let other = &item.document.link;
                item.tab["id"] == tab["id"]
                    && other.document_id == link.document_id
                    && other.workspace_or_version_id == link.workspace_or_version_id
                    && other.host == link.host
            });
        if let Some(item) = waiting {
            tab["listedAt"] = json!(document.mid);
            item.tab = tab;
        }
    }
    fn queue(&mut self, item: Item) {
        self.count += 1;
        let kind = match item.tab["elementType"].as_str() {
            _ if drawing::is_drawing(&item.tab) => "drawing",
            Some("ASSEMBLY") => "assembly",
            Some("BLOB") => "file",
            Some("FEATURESTUDIO") => "feature_studio",
            Some("VARIABLESTUDIO") => "variable_studio",
            _ => "part_studio",
        };
        let link = &item.document.link;
        self.new.push((
            link.document_id.clone(),
            overview::Tab {
                id: shown_tab(link, item.tab["id"].as_str().unwrap_or("")),
                name: item.tab["name"]
                    .as_str()
                    .unwrap_or("Part Studio")
                    .to_owned(),
                state: "later",
                kind,
                shape: false,
            },
        ));
        if drawing::is_drawing(&item.tab) {
            if item.document.workspace.is_some() {
                self.workspace_drawings.push_back(item);
            } else {
                self.drawings.push_back(item);
            }
        } else if studios::is_studio(&item.tab) {
            self.studios.push_back(item);
        } else {
            self.models.push_back(item);
        }
    }
    /// A tab of `link`, listed at one revision, was saved at another one, or not at all (None). A
    /// workspace moves on, so only a file confirmed at the listed revision also counts for other
    /// links to that revision. Otherwise the first of those is exported itself.
    fn settle(&mut self, link: &Link, eid: &str, listed: &str, saved: Option<&str>) {
        if link.kind != "w" || saved == Some(listed) {
            return;
        }
        let key = |revision: &str| {
            [link.host.as_str(), &link.document_id, revision, eid].map(str::to_owned)
        };
        if let Some(revision) = saved {
            self.by_revision.entry(key(revision)).or_default();
        }
        let mut others = self.by_revision.remove(&key(listed)).unwrap_or_default();
        if !others.is_empty() {
            let next = others.remove(0);
            self.by_revision.insert(key(listed), others);
            self.queue(next);
        }
    }
}
/// The document to list again after an edit. A link to one tab asks for no other.
fn look_again(
    link: &Link,
    name: &str,
    workspace: Option<&str>,
    revision: &str,
) -> Option<Document> {
    link.element_id.is_none().then(|| Document {
        link: link.clone(),
        mid: revision.to_owned(),
        name: name.to_owned(),
        workspace: workspace.map(str::to_owned),
    })
}
/// Failures in a row for the same reason.
#[derive(Default)]
struct InARow {
    last: Option<(String, usize)>,
    /// Hours waited for this row.
    hours: usize,
}
/// Hourly tries of one item before it is left as failed and the next one gets its turn.
const HOURLY_TRIES: usize = 24;
impl InARow {
    fn clear(&mut self) {
        *self = Self::default();
    }
    /// With waiting on: whether this one, refused like the five before it, gets another try in an
    /// hour. After many hours without a change, one hour for each following one.
    fn another_try(&mut self, error: &str, reason: &str) -> bool {
        let more = !fetch::only_this_item(error)
            && !fetch::server_fault(error)
            && matches!(&self.last, Some((last, count)) if last == reason && *count >= 5);
        if !more {
            return false;
        }
        if self.hours == HOURLY_TRIES {
            self.hours -= 1;
            return false;
        }
        self.hours += 1;
        true
    }
    /// Counts one more failure. True when it is the fifth for the same reason and going on could
    /// only use up the allowance. Never with waiting on: see [`InARow::another_try`]. `reason` is the error without the item's name.
    fn stops_run(
        &mut self,
        f: &mut Fetcher<'_>,
        error: &str,
        reason: &str,
    ) -> Result<bool, String> {
        if fetch::only_this_item(error) {
            self.clear();
            return Ok(false);
        }
        let count = match &mut self.last {
            Some((last, count)) if last == reason => {
                *count += 1;
                *count
            }
            _ => {
                self.hours = 0;
                self.last = Some((reason.to_owned(), 1));
                1
            }
        };
        if count < 5 {
            return Ok(false);
        }
        // Onshape answers, so the fault lies in these items, and every run would stop at them.
        if fetch::server_fault(error) && f.session_works()? {
            self.clear();
            return Ok(false);
        }
        Ok(!f.wait_for_allowance)
    }
}
/// The reason without the name of the assembly or drawing that the message has in it.
fn refusal_reason(tab: &Value, error: &str) -> String {
    match tab["name"].as_str() {
        Some(tab_name) if tab["elementType"] == "ASSEMBLY" => {
            error.replacen(&format!("assembly {tab_name} "), "assembly ", 1)
        }
        Some(tab_name) if drawing::is_drawing(tab) => {
            error.replacen(&format!("drawing {tab_name} "), "drawing ", 1)
        }
        _ => error.to_owned(),
    }
}
fn refused_text(error: &str) -> String {
    format!("Onshape refused the last 5 requests the same way, so the export stopped here: {} What was saved is kept; run it again later to carry on from here.", sentence(error))
}
/// Why a workspace was not looked at after five refusals in a row.
fn skipped_text(error: &str) -> String {
    format!("Onshape refused the last 5 requests about other workspaces the same way, so the rest of them were not asked for: {}", sentence(error))
}
/// Where to open a document, or one of its tabs, in Onshape.
fn address(link: &Link, eid: &str) -> String {
    let Link {
        host,
        document_id,
        kind,
        workspace_or_version_id,
        ..
    } = link;
    let tab = if eid.is_empty() {
        String::new()
    } else {
        format!("/e/{eid}")
    };
    format!("https://{host}/documents/{document_id}/{kind}/{workspace_or_version_id}{tab}")
}
/// Names a failed item, given as document, tab, and link, in the window and in the local list.
/// The log never gets a name.
fn name_failure(
    log: &mut run_log::RunLog<'_>,
    events: &dyn Fn(Event),
    [document, tab, link]: [&str; 3],
    reason: &str,
) {
    log.failed_item([document, tab, reason, link]);
    events(Event::FailedItem {
        document: document.to_owned(),
        tab: tab.to_owned(),
        reason: reason.to_owned(),
        link: link.to_owned(),
    });
}
/// The words for a design whose STEP file goes only up to its end mark, with a whole history.
/// `fixed`: see [`never_changes`].
pub fn end_mark_text(step: usize, steps: usize, fixed: bool) -> String {
    if fixed {
        return format!(
            "A STEP file from Onshape goes only as far as step {step} of {steps}, because the end mark \
             in Onshape stood there in this version of the design. The saved history has the finished \
             shape. A version never changes, so another export gives the same STEP file."
        );
    }
    format!(
        "A STEP file from Onshape goes only as far as step {step} of {steps}, because the end mark \
         in Onshape stands there. The saved history has the finished shape. For a STEP file of the \
         whole part, drag the end mark to the end and export again."
    )
}
/// The same while nobody has looked yet whether the history has the finished shape.
pub(crate) fn unchecked_end_mark_text(step: usize, steps: usize) -> String {
    format!(
        "A STEP file from Onshape goes only as far as step {step} of {steps}, because the end mark \
         in Onshape stands there. The saved history can lack the finished shape. The next export \
         into this folder adds it if the design did not change since."
    )
}
/// Whether this address is of a version or a revision, such as one that another design uses.
/// Moving the end mark now does not change what is saved of it.
pub fn never_changes(link: &str) -> bool {
    link.contains("/v/") || link.contains("/m/")
}
fn file_name_of(path: &Path) -> Option<String> {
    Some(path.file_name()?.to_str()?.to_owned())
}
/// A history saved up to version 0.2.2 without the shape after its last step.
struct ShortHistory {
    mid: String,
    path: PathBuf,
    step_path: Option<PathBuf>,
    workspace: Option<String>,
    short: old_histories::Short,
}
/// Looks once into the saved history of a tab at one revision. None: nothing is missing in it.
fn short_history(
    f: &mut Fetcher<'_>,
    state: &mut resume::State,
    progress: Option<&Path>,
    [host, document, element, mid]: [&str; 4],
) -> Result<Option<ShortHistory>, String> {
    use old_histories::Look;
    loop {
        let record = state.saved_record_mut(host, document, element, mid);
        let Some(record) =
            record.filter(|record| !record.end_known() && old_histories::is_history(record))
        else {
            return Ok(None);
        };
        match old_histories::look(&record.path) {
            Ok(Look::Whole(end_mark)) => {
                record.end_mark = end_mark;
                record.end_checked = true;
                record.finish_checked = end_mark.is_some();
                resume::store(progress, state)?;
                return Ok(None);
            }
            Ok(Look::Short(short)) => {
                return Ok(Some(ShortHistory {
                    mid: mid.to_owned(),
                    path: record.path.clone(),
                    step_path: record.step_path.clone(),
                    workspace: record.workspace.clone(),
                    short,
                }))
            }
            // The file stays, and its tab is saved anew.
            Ok(Look::Damaged) => {
                let path = record.path.clone();
                state.take_out(&HashSet::from([path]));
                resume::store(progress, state)?;
            }
            Err(e) if f.disk_again(&e)? => {}
            Err(_) => return Ok(None),
        }
    }
}
fn tell_end_mark(
    events: &dyn Fn(Event),
    report: &std::cell::RefCell<overview::Report>,
    [document, tab, link]: [&str; 3],
    end_mark: Option<[usize; 2]>,
) {
    if let Some([step, steps]) = end_mark {
        let text = end_mark_text(step, steps, never_changes(link));
        report.borrow_mut().end_mark(tab, &text);
        events(Event::EndMark {
            document: document.to_owned(),
            tab: tab.to_owned(),
            step,
            steps,
            link: link.to_owned(),
        });
    }
}
fn item_log(
    log: &mut run_log::RunLog<'_>,
    clock: &dyn Clock,
    identity: (&str, &str, &str),
    result: &str,
    bytes: Option<u64>,
    started: SystemTime,
) -> Result<(), String> {
    // Error text can quote Onshape's reply, so callers pass fixed outcomes only;
    // the window and the list of failed items give the full reason. Summary text contains counts
    // and fixed states.
    let result = if result.starts_with("summary ")
        || matches!(result, "saved" | "shape" | "empty" | "skipped" | "renamed")
        || matches!(result, "definition" | "no definition" | "definition later")
        || matches!(result, "parts list" | "no parts list" | "parts list later")
        || matches!(
            result,
            "configuration" | "same shape" | "no configuration" | "configuration later"
        )
        || history_page::OUTCOMES.contains(&result)
    {
        result
    } else {
        "failed"
    };
    let mut hash = Sha256::new();
    hash.update(identity.0.as_bytes());
    hash.update([0]);
    hash.update(identity.1.as_bytes());
    hash.update([0]);
    hash.update(identity.2.as_bytes());
    let digest = hash.finalize();
    let id = format!(
        "{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    );
    let now = clock.now();
    let elapsed = now
        .duration_since(started)
        .unwrap_or_default()
        .as_secs_f64();
    let bytes = bytes.map_or_else(|| "-".into(), |size| size.to_string());
    log.append(&format!(
        "{}\t{id}\t{result}\t{bytes}\t{elapsed:.3}\n",
        time::iso(now),
    ));
    #[cfg(test)]
    fault::point();
    Ok(())
}
fn document_key(link: &Link) -> (String, String) {
    (
        link.document_id.clone(),
        link.workspace_or_version_id.clone(),
    )
}
fn current_revision(f: &mut Fetcher<'_>, link: &Link) -> Result<String, String> {
    if link.kind == "m" {
        return Ok(link.workspace_or_version_id.clone());
    }
    let answer = f.json(
        "GET",
        &format!(
            "/documents/d/{}/{}/{}/currentmicroversion",
            link.document_id, link.kind, link.workspace_or_version_id
        ),
        "",
        None,
    )?;
    Ok(answer["microversion"]
        .as_str()
        .ok_or("Onshape did not provide a document revision. Open the document in Onshape to check access, then try again.")?
        .to_owned())
}
/// Lists selected Part Studios at an immutable document revision.
pub fn list_part_studios(
    f: &mut Fetcher<'_>,
    link: &Link,
    mid: &str,
) -> Result<Vec<Value>, String> {
    f.use_host(&link.host)?;
    Ok(list_elements(f, link, mid)?
        .0
        .into_iter()
        .filter(|t| t["elementType"] == "PARTSTUDIO")
        .collect())
}
/// The tabs to save, and the tabs of types this app does not save. A link to one tab gives only it.
fn list_elements(
    f: &mut Fetcher<'_>,
    link: &Link,
    mid: &str,
) -> Result<(Vec<Value>, Vec<Value>), String> {
    let rows = f.json(
        "GET",
        &format!("/documents/d/{}/m/{mid}/elements", link.document_id),
        "",
        None,
    )?;
    let (all, others): (Vec<Value>, Vec<Value>) = rows
        .as_array()
        .ok_or("Onshape did not provide the document tabs. Open the document in Onshape to check access, then try again.")?
        .iter()
        .cloned()
        .partition(|t| {
            ["PARTSTUDIO", "ASSEMBLY", "BLOB"]
                .iter()
                .any(|kind| t["elementType"] == *kind)
                || studios::is_studio(t)
                || drawing::is_drawing(t)
        });
    if let Some(e) = &link.element_id {
        if !rows
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == e.as_str())
        {
            return Err("The selected tab is no longer available. Open the document in Onshape and copy a fresh link to the tab you want.".into());
        }
        let selected: Vec<_> = all.into_iter().filter(|t| t["id"] == e.as_str()).collect();
        if selected.is_empty() {
            return Err("The selected tab cannot be exported. Copy a link to a Part Studio, assembly, drawing, Feature Studio, Variable Studio, or uploaded file tab instead.".into());
        }
        return Ok((selected, Vec::new()));
    }
    Ok((all, others))
}
fn live_processes() -> Option<std::collections::HashSet<u32>> {
    #[cfg(windows)]
    let output =
        browser::helper_output(std::process::Command::new("tasklist").args(["/FO", "CSV", "/NH"]))
            .ok()?;
    #[cfg(not(windows))]
    let output =
        browser::helper_output(std::process::Command::new("ps").args(["-e", "-o", "pid="])).ok()?;
    if !output.status.success() {
        return None;
    }
    let live: std::collections::HashSet<u32> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            #[cfg(windows)]
            let line = line.split("\",\"").nth(1)?.trim_matches('"');
            line.trim().parse().ok()
        })
        .collect();
    live.contains(&std::process::id()).then_some(live)
}

fn cleanup_temps(dir: &Path) -> std::io::Result<()> {
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let mut processes = None;
    for entry in entries {
        let entry = entry?;
        let meta = match entry.metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if !meta.is_file() {
            continue;
        }
        let path = entry.path();
        let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some((pid, n)) = ext.strip_prefix("tmp-").and_then(|s| s.split_once('-')) else {
            continue;
        };
        let (Ok(pid), Ok(_)) = (pid.parse::<u32>(), n.parse::<u64>()) else {
            continue;
        };
        let old = meta
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > Duration::from_secs(86400));
        let dead = pid != std::process::id()
            && processes
                .get_or_insert_with(live_processes)
                .as_ref()
                .is_some_and(|live| !live.contains(&pid));
        if old || dead {
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}

struct PendingFile {
    path: PathBuf,
    file: Option<std::fs::File>,
}
impl PendingFile {
    fn new(destination: &Path) -> std::io::Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let mut name = destination.as_os_str().to_os_string();
        name.push(format!(
            ".tmp-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let path = PathBuf::from(name);
        disk::guard(&path)?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        let pending = Self {
            path,
            file: Some(file),
        };
        // The disk may have gone in this moment. Then the file goes too.
        disk::guard(&pending.path)?;
        Ok(pending)
    }
    fn file(&mut self) -> &mut std::fs::File {
        self.file.as_mut().unwrap()
    }
    fn commit(self, destination: &Path) -> std::io::Result<()> {
        self.publish(destination, false)
    }
    fn commit_new(self, destination: &Path) -> std::io::Result<()> {
        self.publish(destination, true)
    }
    fn publish(mut self, destination: &Path, no_replace: bool) -> std::io::Result<()> {
        #[cfg(test)]
        fault::point();
        if no_replace {
            disk::settled()?;
        }
        self.file().sync_all()?;
        drop(self.file.take());
        if no_replace {
            #[cfg(test)]
            fault::step();
            // A link appears whole or not at all and never replaces a file, also when the app is
            // killed here. Dropping self removes the temporary name.
            if let Err(error) = std::fs::hard_link(&self.path, destination) {
                if std::fs::symlink_metadata(destination).is_ok() {
                    return Err(std::io::ErrorKind::AlreadyExists.into());
                }
                if error.kind() == std::io::ErrorKind::NotFound {
                    return Err(error);
                }
                // FAT, exFAT, and some network drives have no links.
                std::fs::rename(&self.path, destination)?;
            }
        } else {
            std::fs::rename(&self.path, destination)?;
        }
        #[cfg(test)]
        fault::point();
        #[cfg(test)]
        if no_replace {
            fault::step();
        }
        // Make publication durable (Unix; Windows has no directory handle for this).
        #[cfg(unix)]
        {
            let parent = destination
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let kept = std::fs::File::open(parent).and_then(|folder| folder.sync_all());
            if let Err(error) = kept {
                if no_replace {
                    disk::undo(destination, &bundle::save_error(&error));
                }
                return Err(error);
            }
        }
        if no_replace {
            disk::saved(destination);
        }
        Ok(())
    }
}
impl Drop for PendingFile {
    fn drop(&mut self) {
        // A killed app cleans up nothing.
        #[cfg(test)]
        if fault::dead() {
            return;
        }
        // Both would hang too, and with them the export.
        if disk::silent() {
            disk::put_off(self.file.take(), &self.path);
            return;
        }
        drop(self.file.take());
        if let Err(error) = std::fs::remove_file(&self.path) {
            disk::left(&self.path, &error);
        }
    }
}
/// Writes a file of our own. While an export waits for its disk, the content is kept and written
/// when the disk is back, and that is no error here.
fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    match write_now(path, data) {
        Err(error) if disk::keep(path, data, &error) => Ok(()),
        result => result,
    }
}
fn write_now(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    disk::writing(path, data);
    let mut pending = PendingFile::new(path)?;
    #[cfg(test)]
    let mut output = fault::Writer(pending.file());
    #[cfg(not(test))]
    let output = pending.file();
    #[cfg(test)]
    let output = &mut output;
    output.write_all(data)?;
    pending.commit(path)?;
    disk::wrote(path);
    Ok(())
}
// Thread-local so unrelated tests cannot consume an interruption point.
#[cfg(test)]
mod fault {
    use std::cell::{Cell, RefCell};
    type CancelPoint = (usize, std::sync::Arc<std::sync::atomic::AtomicBool>);
    thread_local! {
        pub static COUNTER: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
        pub static CANCEL: RefCell<Option<CancelPoint>> = const { RefCell::new(None) };
    }
    thread_local! {
        /// The app dies, hard, at this many steps from now: before or after a file gets its name.
        pub static DIE: Cell<Option<usize>> = const { Cell::new(None) };
        static DEAD: Cell<bool> = const { Cell::new(false) };
        /// The disk has no room: nothing more is written into bundles and lists.
        pub static FULL: Cell<bool> = const { Cell::new(false) };
    }
    /// What a test catches. Nothing is written after it.
    pub struct Died;
    pub fn step() {
        DIE.with(|die| match die.get() {
            Some(0) => {
                die.set(None);
                DEAD.with(|dead| dead.set(true));
                std::panic::resume_unwind(Box::new(Died));
            }
            Some(left) => die.set(Some(left - 1)),
            None => {}
        });
    }
    pub fn dead() -> bool {
        DEAD.with(Cell::get)
    }
    pub fn revive() {
        DEAD.with(|dead| dead.set(false));
    }
    pub fn point() {
        CANCEL.with(|slot| {
            if let Some((left, flag)) = slot.borrow_mut().as_mut() {
                if *left == 0 {
                    flag.store(true, super::Ordering::Relaxed);
                } else {
                    *left -= 1;
                }
            }
        });
        COUNTER.with(|counter| {
            if let Some((seen, stop)) = counter.get() {
                counter.set(Some((seen + 1, stop)));
                if seen == stop && std::env::var_os("ONSHAPE_KILL_CHILD").is_some() {
                    use std::io::Write;
                    println!("kill-ready");
                    std::io::stdout().flush().unwrap();
                    // The parent kills us here. No unwinding or PendingFile::drop runs.
                    let mut line = String::new();
                    std::io::stdin().read_line(&mut line).unwrap();
                }
                assert_ne!(seen, stop, "injected export interruption");
            }
        });
    }
    pub struct Writer<T>(pub T);
    impl<T: std::io::Write> std::io::Write for Writer<T> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            point();
            if FULL.with(Cell::get) {
                return Err(std::io::Error::from_raw_os_error(28));
            }
            // Interrupt with a genuinely partial pending file as well.
            let n = self.0.write(&bytes[..bytes.len().div_ceil(2)])?;
            point();
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0.flush()
        }
    }
}

#[cfg(test)]
mod check_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod hosts_tests;

#[cfg(test)]
mod account_check_tests;
#[cfg(test)]
mod document_info_tests;
#[cfg(test)]
mod empty_assembly_tests;
#[cfg(test)]
mod named_versions_tests;
#[cfg(test)]
mod together_tests;

#[cfg(test)]
mod definitions_tests;
#[cfg(test)]
mod parts_tests;

#[cfg(test)]
mod all_documents_tests;
#[cfg(test)]
mod all_on_tests;
#[cfg(test)]
mod arriving_tests;

#[cfg(test)]
mod unattended_review_tests;

#[cfg(all(test, unix))]
mod disk_wait_tests;
#[cfg(test)]
mod drawing_formats_tests;
#[cfg(test)]
mod drawing_tests;
#[cfg(test)]
mod shape_formats_tests;

#[cfg(test)]
mod files_tests;

#[cfg(test)]
mod combined_tests;
#[cfg(test)]
mod configurations_tests;

#[cfg(test)]
mod waiting_tests;

#[cfg(test)]
mod random_account_tests;

#[cfg(test)]
mod listing_tests {
    use super::*;
    struct Tabs;
    impl Transport for Tabs {
        fn call(
            &mut self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<Value>,
            _: bool,
        ) -> Result<Response, String> {
            Ok(Response {
                status: 200,
                text: serde_json::json!([
                    {"id": "0123456789abcdef01234567", "elementType": "DRAWING"},
                    {"id": "0123456789abcdef01234568", "elementType": "PARTSTUDIO"},
                    {"id": "0123456789abcdef0123456a", "elementType": "APPLICATION", "dataType": "onshape-app/drawing"},
                    {"id": "0123456789abcdef0123456b", "elementType": "APPLICATION", "dataType": "onshape-app/other"},
                    {"id": "0123456789abcdef0123456c", "elementType": "BLOB"}
                ])
                .to_string(),
                retry_after: None,
                remaining: None,
            })
        }
    }
    #[test]
    fn closed_browser_is_returned_to_the_app() {
        struct Closed;
        impl Transport for Closed {
            fn call(
                &mut self,
                _: &str,
                _: &str,
                _: &str,
                _: Option<Value>,
                _: bool,
            ) -> Result<Response, String> {
                Err("The browser window was closed. Click Resume to open it again.".into())
            }
        }
        let out = std::env::temp_dir().join(format!("onshape-closed-{}", std::process::id()));
        let opts = Options::new(out.join("profile"), out.clone());
        let result = export_with_transport(
            &["https://cad.onshape.com/documents/0123456789abcdef01234567/m/0123456789abcdef01234568".into()],
            &opts, &|_| {}, Arc::new(AtomicBool::new(false)), &mut Closed, &SystemClock,
        );
        let halted = result.unwrap().halted.unwrap();
        assert!(halted.contains("The browser window was closed"));
        assert!(halted.contains("Resume"));
        let _ = std::fs::remove_dir_all(out);
    }

    #[test]
    fn microversion_links_do_not_resolve_a_workspace() {
        struct Revision;
        impl Transport for Revision {
            fn call(
                &mut self,
                _: &str,
                path: &str,
                _: &str,
                _: Option<Value>,
                _: bool,
            ) -> Result<Response, String> {
                assert!(!path.ends_with("currentmicroversion"));
                Ok(Response {
                    status: 200,
                    text: if path.ends_with("/elements") {
                        "[]"
                    } else {
                        "{}"
                    }
                    .into(),
                    retry_after: None,
                    remaining: None,
                })
            }
        }
        let out = std::env::temp_dir().join(format!("onshape-microversion-{}", std::process::id()));
        let mut opts = Options::new(out.join("profile"), out);
        opts.min_interval = Duration::ZERO;
        let summary = export_with_transport(&["https://cad.onshape.com/documents/0123456789abcdef01234567/m/0123456789abcdef01234568".into()], &opts, &|_| {}, Arc::new(AtomicBool::new(false)), &mut Revision, &SystemClock).unwrap();
        assert_eq!(summary.failed, 0);
    }
    #[test]
    fn a_selected_tab_never_exports_other_tabs() {
        let mut transport = Tabs;
        let mut f = Fetcher::new(
            &mut transport,
            &SystemClock,
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        let base =
            "https://cad.onshape.com/documents/0123456789abcdef01234567/w/0123456789abcdef01234567";
        // Both ways Onshape can name a drawing tab, and an uploaded file, select that tab alone.
        for id in [
            "0123456789abcdef01234567",
            "0123456789abcdef0123456a",
            "0123456789abcdef0123456c",
        ] {
            let link = parse_link(&format!("{base}/e/{id}")).unwrap();
            let (tabs, others) = list_elements(&mut f, &link, "revision").unwrap();
            assert_eq!((tabs.len(), others.len()), (1, 0));
            assert_eq!(tabs[0]["id"], id);
        }
        let (all, others) = list_elements(&mut f, &parse_link(base).unwrap(), "revision").unwrap();
        assert_eq!((all.len(), others.len()), (4, 1));
        // Another application's tab and a missing one.
        for id in ["0123456789abcdef0123456b", "0123456789abcdef01234569"] {
            let link = parse_link(&format!("{base}/e/{id}")).unwrap();
            let result = list_elements(&mut f, &link, "revision");
            let error = result.unwrap_err();
            assert!(error.contains("Copy a link") || error.contains("copy a fresh link"));
            assert_eq!(error.lines().count(), 1);
        }
    }
}

#[cfg(test)]
mod history_savings_tests;
#[cfg(test)]
mod http_retry_tests;
#[cfg(test)]
mod missing_tests;
#[cfg(test)]
mod random_unattended_tests;
#[cfg(test)]
mod right_now_tests;
#[cfg(test)]
mod shapes_tests;
#[cfg(test)]
mod studios_tests;
#[cfg(test)]
mod unattended_tests;
#[cfg(test)]
mod unchanged_tests;

#[cfg(test)]
mod failure_summary_tests {
    use super::*;

    #[test]
    fn mixed_failure_counts_are_bounded_and_names_stay_in_log() {
        let errors = [
            "Onshape refused access to this document: the Onshape account you're signed in as (Test Person) has no access to it.",
            "Could not reach Onshape after three retries.",
            "Onshape is unavailable after two retries.",
            "An unexpected response for private-tab-name",
        ];
        for total in [1, 5, 200] {
            let mut summary = Summary::default();
            for n in 0..total {
                summary.failed += 1;
                summary.record_failure(errors[n % errors.len()]);
            }
            assert_eq!(summary.failure_reasons.values().sum::<usize>(), total);
            let guidance = summary.failure_guidance();
            assert_eq!(guidance.lines().count(), total.min(errors.len()));
            assert!(!guidance.contains("private-tab-name"));
            assert!(guidance.len() < 600);
            for (n, error) in errors.iter().enumerate().take(total) {
                let mut one = Summary::default();
                one.record_failure(error);
                let reason = one.failure_reasons.keys().next().unwrap();
                assert_eq!(summary.failure_reasons[reason], (total + 3 - n) / 4);
            }
        }
    }
}

#[cfg(test)]
mod profile_probe_regressions {
    use super::*;

    #[test]
    fn second_export_is_refused_without_opening_a_browser() {
        let dir = test_support::tmp_dir("overlapping-export");
        let canonical = std::fs::canonicalize(&dir).unwrap();
        PROFILES.lock().unwrap().push(canonical.clone());
        let options = Options::new(dir.clone(), dir.join("output"));
        let result = export(&[], &options, &|_| {}, Arc::new(AtomicBool::new(false)));
        PROFILES.lock().unwrap().retain(|p| p != &canonical);
        let error = result.unwrap_err();
        assert_eq!(error.lines().count(), 1);
        assert!(error.contains("Close the browser"));
    }

    #[test]
    fn another_program_in_the_same_browser_is_refused() {
        let dir = test_support::tmp_dir("two-programs");
        let mut options = Options::new(dir.clone(), dir.join("output"));
        options.keep_browser_open = true; // As the window does.
        assert!(!profile_in_use(&dir));
        // A lock on a file of its own counts like one of another program.
        let other = open_profile_lock(&dir).unwrap();
        other.try_lock().unwrap();
        assert!(profile_in_use(&dir));
        let result = export(&[], &options, &|_| {}, Arc::new(AtomicBool::new(false)));
        assert_eq!(result.unwrap_err(), PROFILE_IN_USE);
        assert!(delete_profile(&dir).is_err());
        drop(other);
        let claim = claim_profile(&options).unwrap();
        assert!(profile_in_use(&dir));
        drop(claim);
        assert!(!profile_in_use(&dir));
        delete_profile(&dir).unwrap();
    }

    #[test]
    fn only_an_open_port_counts_when_the_answer_is_unclear() {
        let dir =
            std::env::temp_dir().join(format!("lifeboat-profile-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("DevToolsActivePort");
        std::fs::write(&file, b"").unwrap();
        assert!(!browser_running(&dir));
        // Accepts connections and never answers.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::fs::write(&file, format!("{port}\n/devtools/browser/x\n")).unwrap();
        assert!(browser_running(&dir));
        let options = Options::new(dir.clone(), dir.join("output"));
        let error = export(&[], &options, &|_| {}, Arc::new(AtomicBool::new(false))).unwrap_err();
        assert_eq!(error.lines().count(), 1);
        assert!(error.contains("Close the browser"));
        assert!(file.exists()); // Never remove a running browser's control file.
        drop(listener);
        assert!(!browser_running(&dir));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
