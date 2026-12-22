use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
mod assembly;
mod browser;
mod bundle;
mod disk;
mod fetch;
mod links;
mod name_key;
pub mod overview;
mod run_log;
mod text;
pub use text::join_list;
mod resume;
#[cfg(test)]
mod test_support;
mod time;
mod verify;
pub use browser::{find_browser, show_browser, BrowserCleanup, WindowGeometry, WindowRect};
pub use fetch::{Clock, Fetcher, Response, Sink, SystemClock, Transport, LIMIT_REACHED};
pub use links::{parse_link, parse_pasted_links, valid_host, Link};
use time::utc_now;
pub use verify::{verify, VerifyReport};
pub const BUNDLE_SCHEMA: &str = "onshape-bundle/1";
#[derive(Serialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Step {
        text: String,
    },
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
    /// What the export waits for: `onshape`, `network`, `sign_in`, or empty when the wait is over.
    Waiting {
        cause: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        until: Option<String>,
    },
    /// Internal, never sent to the caller of an export.
    /// The short pauses did not help, so a longer break for Onshape's limit begins.
    LongBreak,
    /// Where the export is, for a window: see [`overview::Overview`]. The command line leaves it out.
    Overview(Box<overview::Overview>),
    Paused {
        until: String,
    },
    Saved {
        path: PathBuf,
    },
    NoStep {
        part_studio: String,
    },
    Error {
        plain: String,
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
    },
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
    /// While this is true, nothing is asked of Onshape. The browser stays as it is.
    pub pause: Option<Arc<AtomicBool>>,
    pub window_geometry: Option<WindowGeometry>,
    pub save_step: bool,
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
            pause: None,
            window_geometry: None,
            save_step: true,
            browser_cleanup: None,
        }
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
}
// Classify at the halt site, before adding any user-facing context.
#[derive(Clone, Copy)]
enum HaltCode {
    Limit,
    DiskFull,
    BrowserClosed,
    Network,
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
    format!(
        "summary saved={};failed={};skipped={};renamed={};{state}",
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
            "another error. lifeboat-onshape.log has the details."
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
    if profiles.contains(&p) || browser_running(&p) {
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
pub fn export(
    links: &[String],
    opts: &Options,
    events: &dyn Fn(Event),
    cancel: Arc<AtomicBool>,
) -> Result<Summary, String> {
    let result: Result<Summary, String> = (|| {
        std::fs::create_dir_all(&opts.profile_dir)
            .map_err(|_| "Could not create the sign-in folder.")?;
        let p = std::fs::canonicalize(&opts.profile_dir)
            .map_err(|_| "Could not open the sign-in folder.")?;
        {
            let mut ps = PROFILES.lock().unwrap();
            if ps.contains(&p) || !opts.keep_browser_open && browser_running(&p) {
                return Err("Close the browser using this sign-in folder and try again.".into());
            }
            ps.push(p.clone());
        }
        struct Guard(PathBuf);
        impl Drop for Guard {
            fn drop(&mut self) {
                PROFILES.lock().unwrap().retain(|p| p != &self.0);
            }
        }
        let _guard = Guard(p);
        events(Event::Step {
            text: "Opening Onshape in the browser…".into(),
        });
        let mut session = browser::Session::open(opts)?;
        export_with_transport(links, opts, events, cancel, &mut session, &SystemClock)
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
        });
    }
    result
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
    let normalized = Options {
        profile_dir: opts.profile_dir.clone(),
        out_dir: output_folder(&opts.out_dir)?,
        state_file: opts.state_file.as_deref().map(output_folder).transpose()?,
        min_interval: opts.min_interval,
        live_interval: opts.live_interval.clone(),
        wait_for_allowance: opts.wait_for_allowance,
        headless: opts.headless,
        keep_browser_open: opts.keep_browser_open,
        pause: opts.pause.clone(),
        window_geometry: opts.window_geometry,
        save_step: opts.save_step,
        browser_cleanup: opts.browser_cleanup.clone(),
    };
    let opts = &normalized;
    std::fs::create_dir_all(&opts.out_dir)
        .map_err(|_| "Could not open the chosen output folder.")?;
    let _state_lock = resume::lock(opts.state_file.as_deref())?;
    disk::check(&opts.out_dir, free_space, events, true)?;
    let log = std::cell::RefCell::new(run_log::RunLog::open(&opts.out_dir, events));
    let report = std::cell::RefCell::new(overview::Report::default());
    let show = |can_wait: bool| {
        let event = report.borrow_mut().event(clock.monotonic(), can_wait);
        if let Some(event) = event {
            events(event);
        }
    };
    let forward = |event: Event| {
        match &event {
            Event::Waiting { cause, until } => {
                report
                    .borrow_mut()
                    .wait(cause, until.clone(), clock.monotonic());
                show(false);
                return;
            }
            Event::LongBreak => {
                report.borrow_mut().long_break();
                return;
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
    let mut refusal: Option<(String, usize)> = None;
    let mut f = Fetcher::new(
        transport,
        clock,
        &forward,
        cancel.clone(),
        opts.min_interval,
    );
    f.wait_for_allowance = opts.wait_for_allowance;
    f.live_interval = opts.live_interval.clone();
    f.pause_request = opts.pause.clone();
    let run = (|| -> Result<(), String> {
        std::fs::create_dir_all(&opts.out_dir)
            .map_err(|_| "Could not open the chosen output folder.")?;
        cleanup_temps(&opts.out_dir).map_err(|_| "Could not clean up unfinished export files.")?;
        if let Some(parent) = opts.state_file.as_deref().and_then(Path::parent) {
            cleanup_temps(parent).map_err(|_| "Could not clean up unfinished progress files.")?;
        }
        let mut state = resume::load(opts.state_file.as_deref())?;
        if let Some(text) = state.notice {
            events(Event::Step { text: text.into() });
        }
        resume::recover(&opts.out_dir, &mut state);
        let mut groups: Vec<(String, Vec<Link>)> = Vec::new();
        for raw in links {
            let Some(link) = parse_link(raw) else {
                summary.failed += 1;
                summary.record_failure("Invalid document link");
                events(Event::Error {
                    plain: format!(
                        "Use an Onshape document link: {}",
                        join_list(
                            &[
                                "https://cad.onshape.com/documents/…",
                                "your company's https://<company>.onshape.com/documents/…"
                            ],
                            "or"
                        )
                    ),
                });
                continue;
            };
            if let Some((_, group)) = groups.iter_mut().find(|(host, _)| host == &link.host) {
                group.push(link);
            } else {
                groups.push((link.host.clone(), vec![link]));
            }
        }
        let mut skipped_assemblies = false;
        for (host, group) in groups {
            f.use_host(&host)?;
            f.wait_for_sign_in(false)?;
            report.borrow_mut().counting();
            show(false);
            let mut work = Vec::new();
            // The documents in order, each with its number of tabs to save.
            let mut listed: Vec<(String, String, usize)> = Vec::new();
            // The revision each document is exported at, and `f.waits` when it was read.
            let mut revisions = std::collections::HashMap::new();
            for link in group {
                let started = clock.now();
                let waits = f.waits;
                let found = (|| -> Result<_, String> {
                    let mid = current_revision(&mut f, &link)?;
                    let name =
                        f.json("GET", &format!("/documents/{}", link.document_id), "", None)?
                            ["name"]
                            .as_str()
                            .unwrap_or("onshape")
                            .to_owned();
                    let tabs = list_elements(&mut f, &link, &mid)?;
                    Ok((mid, name, tabs))
                })();
                match found {
                    Ok((mid, name, tabs)) => {
                        refusal = None;
                        revisions.insert(document_key(&link), (mid.clone(), waits));
                        if !listed.iter().any(|(id, ..)| *id == link.document_id) {
                            listed.push((link.document_id.clone(), name.clone(), 0));
                        }
                        for tab in tabs {
                            if tab["elementType"] == "ASSEMBLY" && !opts.save_step {
                                if !skipped_assemblies {
                                    events(Event::Step {
                                        text: "Skipping assemblies: STEP files are turned off."
                                            .into(),
                                    });
                                    skipped_assemblies = true;
                                }
                                continue;
                            }
                            if !work
                                .iter()
                                .any(|(l, m, _, t): &(Link, String, String, Value)| {
                                    l.document_id == link.document_id
                                        && m == &mid
                                        && t["id"] == tab["id"]
                                })
                            {
                                work.push((link.clone(), mid.clone(), name.clone(), tab));
                                if let Some(document) =
                                    listed.iter_mut().find(|(id, ..)| *id == link.document_id)
                                {
                                    document.2 += 1;
                                }
                            }
                        }
                    }
                    Err(e) => {
                        f.check()?;
                        if fetch::ends_run(&e) {
                            return Err(e);
                        }
                        item_log(
                            &mut log.borrow_mut(),
                            clock,
                            (
                                &link.host,
                                &link.document_id,
                                link.element_id.as_deref().unwrap_or(""),
                            ),
                            "failed",
                            None,
                            started,
                        )?;
                        summary.failed += 1;
                        summary.record_failure(&e);
                        if fetch::only_this_item(&e) {
                            refusal = None;
                        } else if refusal.as_ref().is_some_and(|(message, _)| message == &e) {
                            refusal.as_mut().unwrap().1 += 1;
                        } else {
                            refusal = Some((e.clone(), 1));
                        }
                        if refusal.as_ref().is_some_and(|(_, count)| *count == 5) {
                            let plain = format!("Onshape refused the last 5 requests the same way, so the export stopped here: {} What was saved is kept; run it again later to carry on from here.", sentence(&e));
                            halt_code = HaltCode::refusal(&e);
                            summary.halted = Some(plain.clone());
                            events(Event::Error { plain });
                            return Ok(());
                        }
                        report.borrow_mut().unreadable(&e);
                        events(Event::Error { plain: e });
                    }
                }
            }
            let total = work.len();
            let first_document = report
                .borrow_mut()
                .found(listed.iter().map(|(_, name, tabs)| (name.clone(), *tabs)));
            show(false);
            f.total_items = Some(total);
            if total > 200 {
                events(Event::Step { text: format!("Found {total} Part Studios and assemblies. Onshape limits how many requests an account can make per day; {}", if opts.wait_for_allowance { "a run this size may wait for the next day and carry on by itself." } else { "a run this size may stop partway and carry on in a later run." }) });
            }
            for (n, (link, mut mid, name, tab)) in work.into_iter().enumerate() {
                f.total_items = Some(total.saturating_sub(summary.skipped));
                f.check()?;
                disk::check(&opts.out_dir, free_space, events, false)?;
                let started = clock.now();
                let eid = tab["id"].as_str().unwrap_or("");
                let identity = (link.host.as_str(), link.document_id.as_str(), eid);
                let place = listed
                    .iter()
                    .position(|(id, ..)| *id == link.document_id)
                    .unwrap_or_default();
                report.borrow_mut().item(
                    first_document + place,
                    tab["name"].as_str().unwrap_or("Part Studio"),
                    clock.monotonic(),
                );
                show(true);
                // Another item, or a wait, may have shown that the document changed since it was
                // listed. A version or a microversion never changes.
                if let Some((current, waits)) = revisions.get_mut(&document_key(&link)) {
                    if *waits != f.waits && link.kind == "w" {
                        let now = f.waits;
                        match current_revision(&mut f, &link) {
                            Ok(revision) => (*current, *waits) = (revision, now),
                            Err(e) if fetch::ends_run(&e) => return Err(e),
                            // The item itself gives the reason.
                            Err(_) => f.check()?,
                        }
                    }
                    mid.clone_from(current);
                }
                if resume::saved_host(&state, &link.host, &link.document_id, eid, &mid) {
                    let stem = bundle::safe_name(&format!(
                        "{name} - {}",
                        tab["name"].as_str().unwrap_or("Part Studio")
                    ));
                    let renamed = match resume::rename_saved(
                        &mut state,
                        opts.state_file.as_deref(),
                        &link.host,
                        &link.document_id,
                        eid,
                        &mid,
                        &stem,
                    ) {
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
                            report.borrow_mut().item_done(Err(&e), clock.monotonic());
                            events(Event::Error { plain: e });
                            continue;
                        }
                    };
                    if opts.save_step {
                        let record = state
                            .saved_record_mut(&link.host, &link.document_id, eid, &mid)
                            .unwrap();
                        if let Some(path) = resume::restore_step(record)? {
                            events(Event::Saved {
                                path: bundle::display_path(&path),
                            });
                        }
                        resume::store(opts.state_file.as_deref(), &state)?;
                    }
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
                    } else {
                        summary.skipped += 1;
                    }
                    report.borrow_mut().item_done(Ok(false), clock.monotonic());
                    refusal = None;
                } else {
                    events(Event::Step {
                        text: format!(
                            "Saving {}…",
                            tab["name"].as_str().unwrap_or("the Part Studio")
                        ),
                    });
                    // What Onshape was preparing before a long wait may be gone after it: an item that
                    // fails across a wait gets one more try. So does one whose document changed.
                    let mut tried_again = false;
                    let mut waited_for_limit = false;
                    let result = loop {
                        let waits = f.waits;
                        let result = if tab["elementType"] == "ASSEMBLY" {
                            assembly::save(&mut f, &link, &name, &tab, opts).and_then(|path| {
                                let size = std::fs::metadata(&path)
                                    .map_err(|_| "Could not check the saved STEP file.")?
                                    .len();
                                Ok((path, None, false, size))
                            })
                        } else {
                            bundle::save(&mut f, &link, &mid, &name, &tab, opts)
                        };
                        if let Err(e) = &result {
                            // A translation reports a limit in its answer, not as a refusal.
                            let limited = opts.wait_for_allowance
                                && e.starts_with(fetch::LIMIT_REACHED)
                                && !e.contains(fetch::TWO_EMPTY_WAITS);
                            let changed = e.starts_with(bundle::CHANGED);
                            let again = (f.waits > waits || changed)
                                && !tried_again
                                && !fetch::ends_run(e)
                                && disk::halt_reason(e).is_none();
                            if limited && waited_for_limit {
                                // Another limit, such as a size: a fault of this item only.
                                break Err(fetch::item_limit(e));
                            }
                            if limited {
                                waited_for_limit = true;
                                if let Err(e) = f.wait_for_limit() {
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
                                            mid.clone_from(&revision);
                                            revisions.insert(document_key(&link), (revision, now));
                                        }
                                        Err(e) if fetch::ends_run(&e) => break Err(e),
                                        Err(_) if changed => break result,
                                        Err(_) => f.check()?,
                                    }
                                }
                                continue;
                            }
                        }
                        break result;
                    };
                    match result {
                        Ok((path, step_path, sketch_only, file_size)) => {
                            state.push_written(
                                resume::HostedRecord {
                                    host: link.host.clone(),
                                    record: resume::Record {
                                        document: link.document_id.clone(),
                                        element: eid.into(),
                                        microversion: mid.clone(),
                                        path: path.clone(),
                                        step_path: step_path.clone(),
                                    },
                                },
                                file_size,
                            );
                            summary.saved += 1;
                            f.saved_items = summary.saved;
                            report.borrow_mut().item_done(Ok(true), clock.monotonic());
                            resume::store(opts.state_file.as_deref(), &state)?;
                            item_log(
                                &mut log.borrow_mut(),
                                clock,
                                identity,
                                "saved",
                                Some(file_size),
                                started,
                            )?;
                            refusal = None;
                            events(Event::Saved {
                                path: bundle::display_path(&path),
                            });
                            if let Some(path) = step_path {
                                events(Event::Saved {
                                    path: bundle::display_path(&path),
                                });
                            }
                            if sketch_only {
                                let part_studio =
                                    tab["name"].as_str().unwrap_or("Part Studio").to_owned();
                                events(Event::Step { text: format!("{part_studio} has only sketches, so there is no STEP file for it.") });
                                events(Event::NoStep { part_studio });
                            }
                        }
                        Err(e) => {
                            f.check()?;
                            if disk::halt_reason(&e).is_some() || !opts.out_dir.is_dir() {
                                return Err(e);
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
                            // The message names the assembly: compare the reasons without it.
                            let reason = match tab["name"].as_str() {
                                Some(tab_name) if tab["elementType"] == "ASSEMBLY" => {
                                    e.replacen(&format!("assembly {tab_name} "), "assembly ", 1)
                                }
                                _ => e.clone(),
                            };
                            if fetch::only_this_item(&e) {
                                refusal = None;
                            } else if refusal.as_ref().is_some_and(|(r, _)| r == &reason) {
                                refusal.as_mut().unwrap().1 += 1;
                            } else {
                                refusal = Some((reason, 1));
                            }
                            if refusal.as_ref().is_some_and(|(_, count)| *count == 5) {
                                let plain = format!("Onshape refused the last 5 requests the same way, so the export stopped here: {} What was saved is kept; run it again later to carry on from here.", sentence(&e));
                                halt_code = HaltCode::refusal(&e);
                                summary.halted = Some(plain.clone());
                                events(Event::Error { plain });
                                return Ok(());
                            }
                            events(Event::Error { plain: e });
                        }
                    }
                }
                events(Event::Progress { n: n + 1, total });
                show(true);
            }
        }
        Ok(())
    })();
    summary.stopped = cancel.load(Ordering::Relaxed);
    if run.is_ok() && summary.halted.is_none() && !summary.stopped {
        report.borrow_mut().finish();
    }
    show(false);
    if let Err(e) = run {
        if !summary.stopped {
            let gone = (!opts.out_dir.is_dir()).then_some(disk::UNAVAILABLE);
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
                    "1 Part Studio".to_owned()
                } else {
                    format!("{} Part Studios", summary.saved)
                };
                let message = format!("{reason} Saved {saved}; {continuation} and it carries on where it stopped. See lifeboat-onshape.log for details.");
                halt_code = HaltCode::Limit;
                summary.halted = Some(message.clone());
                events(Event::Error { plain: message });
            } else if fetch::ends_run(&e) {
                halt_code = if e.starts_with(fetch::WINDOW_CLOSED) {
                    HaltCode::BrowserClosed
                } else {
                    HaltCode::Network
                };
                summary.halted = Some(e.clone());
                events(Event::Error { plain: e });
            } else {
                summary.failed += 1;
                summary.record_failure(&e);
                events(Event::Error { plain: e });
            }
        }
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
    events(Event::Finished {
        renamed: summary.renamed,
        skipped: summary.skipped,
        saved: summary.saved,
        failed: summary.failed,
        stopped: summary.stopped,
        halted: (summary.halted.is_some() && !summary.stopped).then(|| halt_code.as_str()),
    });
    Ok(summary)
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
    // the window shows the full reason. Summary text contains counts and fixed states.
    let result =
        if result.starts_with("summary ") || matches!(result, "saved" | "skipped" | "renamed") {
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
        .into_iter()
        .filter(|t| t["elementType"] == "PARTSTUDIO")
        .collect())
}
fn list_elements(f: &mut Fetcher<'_>, link: &Link, mid: &str) -> Result<Vec<Value>, String> {
    let rows = f.json(
        "GET",
        &format!("/documents/d/{}/m/{mid}/elements", link.document_id),
        "",
        None,
    )?;
    let all: Vec<Value> = rows
        .as_array()
        .ok_or("Onshape did not provide the document tabs. Open the document in Onshape to check access, then try again.")?
        .iter()
        .filter(|t| t["elementType"] == "PARTSTUDIO" || t["elementType"] == "ASSEMBLY")
        .cloned()
        .collect();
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
            return Err("The selected tab cannot be exported. Copy a link to a Part Studio or assembly tab instead.".into());
        }
        return Ok(selected);
    }
    Ok(all)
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
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(Self {
            path,
            file: Some(file),
        })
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
        self.file().sync_all()?;
        drop(self.file.take());
        if no_replace {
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
        // Make publication durable (Unix; Windows has no directory handle for this).
        #[cfg(unix)]
        {
            let parent = destination
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            std::fs::File::open(parent)?.sync_all()?;
        }
        Ok(())
    }
}
impl Drop for PendingFile {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = std::fs::remove_file(&self.path);
    }
}
fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut pending = PendingFile::new(path)?;
    #[cfg(test)]
    let mut output = fault::Writer(pending.file());
    #[cfg(not(test))]
    let output = pending.file();
    #[cfg(test)]
    let output = &mut output;
    output.write_all(data)?;
    pending.commit(path)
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
mod tests;

#[cfg(test)]
mod hosts_tests;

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
                    {"id": "0123456789abcdef01234568", "elementType": "PARTSTUDIO"}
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
    fn drawing_or_missing_selection_does_not_export_other_tabs() {
        let mut transport = Tabs;
        let mut f = Fetcher::new(
            &mut transport,
            &SystemClock,
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        for id in ["0123456789abcdef01234567", "0123456789abcdef01234569"] {
            let link = parse_link(&format!("https://cad.onshape.com/documents/0123456789abcdef01234567/w/0123456789abcdef01234567/e/{id}")).unwrap();
            let result = list_elements(&mut f, &link, "revision");
            let error = result.unwrap_err();
            assert!(error.contains("Copy a link") || error.contains("copy a fresh link"));
            assert_eq!(error.lines().count(), 1);
        }
    }
}

#[cfg(test)]
mod http_retry_tests;
#[cfg(test)]
mod unattended_tests;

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
