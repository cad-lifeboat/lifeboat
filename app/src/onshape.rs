//! The Onshape half of the window, and the job queue for other programs (lifeboat_core::jobs).
//!
//! The export itself is the `onshape-export` crate (crates/onshape-export): it drives the
//! person's own Chrome or Edge, with Lifeboat's own profile folder, and fetches from the signed-in
//! Onshape tab. No API key; the password never passes through Lifeboat.

use crate::{backup, unattended};
use lifeboat_core::jobs::{self, Exporter, Request};
use lifeboat_core::schedule::Outcome;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_notification::NotificationExt;

/// One export at a time, from the window or from a job.
#[derive(Default)]
pub struct OnshapeState {
    running: Mutex<Option<Running>>,
    history: Mutex<History>,
    quitting: AtomicBool,
    /// A person's Stop is final even when Quit follows before the worker ends.
    stopped: AtomicBool,
    browser: Arc<onshape_export::BrowserCleanup>,
}

struct Running {
    cancel: Arc<AtomicBool>,
    /// Milliseconds between requests, for the window's own export only: a job brings its own pace.
    pace: Option<Arc<AtomicU64>>,
    /// While true, the export asks Onshape for nothing. The browser stays open.
    pause: Arc<AtomicBool>,
    /// Where it saves, once that is known.
    folder: Option<PathBuf>,
}

/// Whether the export that runs now, also one of a job, saves into this folder. Its lock is taken
/// only after its browser window has opened.
pub fn exports_into(app: &AppHandle, folder: &std::path::Path) -> bool {
    let state = app.state::<OnshapeState>();
    let running = state.running.lock().unwrap();
    let used = running.as_ref().and_then(|running| running.folder.as_ref());
    used.and_then(|used| onshape_export::output_folder(used).ok())
        .is_some_and(|used| used == folder)
}

pub fn profile_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("onshape-browser-profile"))
}

/// Where a folder's progress is kept, so a rerun into it skips the Part Studios already saved.
pub const STATE_FILE: &str = ".onshape-export-state.json";

fn exporter(
    app: &AppHandle,
    pace: Option<Arc<AtomicU64>>,
    pause: Arc<AtomicBool>,
    quiet: Option<Arc<AtomicBool>>,
) -> Result<Box<dyn Exporter>, String> {
    Ok(Box::new(Library {
        pace,
        pause,
        quiet,
        profile_dir: profile_dir(app)?,
        app: app.clone(),
        browser: app.state::<OnshapeState>().browser.clone(),
    }))
}

pub fn available() -> bool {
    true
}

struct Library {
    pace: Option<Arc<AtomicU64>>,
    pause: Arc<AtomicBool>,
    /// Set for a backup that started by itself: nobody waits at the browser window. Set to true when
    /// it ended because the person has to sign in.
    quiet: Option<Arc<AtomicBool>>,
    app: AppHandle,
    profile_dir: PathBuf,
    browser: Arc<onshape_export::BrowserCleanup>,
}

/// A message for a person who is not looking at the window, and a mark on the app's icon.
pub fn notify(app: &AppHandle, title: &str, body: &str) {
    let _ = app.notification().builder().title(title).body(body).show();
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.request_user_attention(Some(tauri::UserAttentionType::Critical));
    }
}

/// How long nobody signed in before the message comes again.
const REMIND: Duration = Duration::from_secs(3600);

/// A moment by the running time and by the time of day. Some systems do not count sleep in the first,
/// and the person can change the second.
#[derive(Clone, Copy)]
struct Moment {
    ran: Instant,
    wall: SystemTime,
}

impl Moment {
    fn now() -> Self {
        Self {
            ran: Instant::now(),
            wall: SystemTime::now(),
        }
    }

    /// The longer of the two, so that hours of sleep count.
    fn since(self, earlier: Self) -> Duration {
        let wall = self.wall.duration_since(earlier.wall).unwrap_or_default();
        self.ran.saturating_duration_since(earlier.ran).max(wall)
    }
}

/// Whether the message is due. Then the next one is due after `every` from now, however many were
/// missed while the computer slept.
fn due(asked: &mut Moment, now: Moment, every: Duration) -> bool {
    let due = now.since(*asked) >= every;
    if due {
        *asked = now;
    }
    due
}

/// Asks for the sign-in again every hour while the export waits for it. An export of days stands
/// still until somebody has seen the message.
struct SignInReminder {
    remind: Arc<dyn Fn() + Send + Sync>,
    every: Duration,
    /// When the person was asked last. An outage in between does not begin the hour again.
    asked: Arc<Mutex<Moment>>,
    /// The wait that goes on now. None between two of them.
    waiting: Mutex<Option<Arc<AtomicBool>>>,
}

impl SignInReminder {
    fn new(every: Duration, remind: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            remind: Arc::new(remind),
            every,
            asked: Arc::new(Mutex::new(Moment::now())),
            waiting: Mutex::new(None),
        }
    }

    /// The person is asked for the sign-in now.
    fn asked(&self) {
        *self.asked.lock().unwrap() = Moment::now();
    }

    /// The export is, or is not, waiting for a sign-in now.
    fn set(&self, needed: bool) {
        let mut waiting = self.waiting.lock().unwrap();
        if needed == waiting.is_some() {
            return;
        }
        if let Some(over) = waiting.take() {
            over.store(false, Ordering::SeqCst);
            return;
        }
        let goes_on = Arc::new(AtomicBool::new(true));
        *waiting = Some(goes_on.clone());
        let (remind, asked, every) = (self.remind.clone(), self.asked.clone(), self.every);
        std::thread::spawn(move || {
            while goes_on.load(Ordering::SeqCst) {
                let due = due(&mut asked.lock().unwrap(), Moment::now(), every);
                if due {
                    remind();
                }
                std::thread::sleep(every.min(Duration::from_secs(1)));
            }
        });
    }
}

/// An outage or a retry is still the same request for a sign-in.
#[derive(Default)]
struct SignInAction(std::cell::Cell<bool>);

impl SignInAction {
    fn show(&self, needed: bool, retrying: bool) -> bool {
        if needed {
            !self.0.replace(true)
        } else {
            if !retrying {
                self.0.set(false);
            }
            false
        }
    }
}

fn remind_of_sign_in(app: &AppHandle) {
    notify(
        app,
        "Your export is waiting for you",
        "Sign in to Onshape again. The export then goes on by itself, and nothing is lost.",
    );
}

impl Drop for SignInReminder {
    fn drop(&mut self) {
        self.set(false);
    }
}

fn window_geometry(app: &AppHandle) -> Option<onshape_export::WindowGeometry> {
    let window = app.get_webview_window("main")?;
    let position = window.outer_position().ok()?;
    let size = window.outer_size().ok()?;
    let monitor = window.current_monitor().ok()??;
    let area = monitor.work_area();
    Some(onshape_export::WindowGeometry {
        app: onshape_export::WindowRect {
            x: position.x as f64,
            y: position.y as f64,
            width: size.width as f64,
            height: size.height as f64,
        },
        work_area: onshape_export::WindowRect {
            x: area.position.x as f64,
            y: area.position.y as f64,
            width: area.size.width as f64,
            height: area.size.height as f64,
        },
        scale_factor: monitor.scale_factor(),
    })
}

impl Exporter for Library {
    fn export(
        &self,
        request: &Request,
        events: &dyn Fn(Value),
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        // The window's own export has asked this before it was noted as running.
        if self.pace.is_none() {
            let (out, own) = (request.output_dir.clone(), crate::own_folders(&self.app));
            let stopped = || cancel.load(Ordering::SeqCst);
            onshape_export::look_into(&request.output_dir, &stopped, move || {
                lifeboat_core::output::refuse_own_folder(&out, &own)
            })
            .unwrap_or(Ok(()))?;
        }
        let state = self.app.state::<OnshapeState>();
        if let Some(running) = state.running.lock().unwrap().as_mut() {
            running.folder = Some(request.output_dir.clone());
        }
        let mut options =
            onshape_export::Options::new(self.profile_dir.clone(), request.output_dir.clone());
        options.window_geometry = window_geometry(&self.app);
        options.browser_cleanup = Some(self.browser.clone());
        // Closed only by the person, or when the app quits: closing it can end the sign-in.
        options.keep_browser_open = true;
        options.saved_sign_in = signs_in_by_itself(&self.profile_dir);
        options.pause = Some(self.pause.clone());
        // Only the window's own export: a job has its own requester.
        if self.pace.is_some() {
            options.hold_file = self
                .profile_dir
                .parent()
                .map(|dir| dir.join("onshape-hold.json"));
        }
        options.state_file = Some(request.output_dir.join(STATE_FILE));
        options.save_step = request.step;
        options.assembly_definitions = true;
        options.part_properties = true;
        options.save_drawings = request.drawings;
        options.drawing_formats = onshape_export::DrawingFormats {
            dwg: request.drawing_dwg,
            dxf: request.drawing_dxf,
        };
        options.configurations = request.configurations;
        options.shape_formats = onshape_export::ShapeFormats {
            parasolid: request.shape_parasolid,
        };
        options.all_workspaces = request.all_workspaces;
        options.document_info = true;
        options.documents = onshape_export::Choice {
            only: None,
            skip: request.skip_documents.iter().cloned().collect(),
            newest_first: request.newest_first,
        };
        options.folders = request.folders.into();
        options.company_documents = request.company_documents;
        options.linked_documents = request.linked_documents;
        options.host = request.address.clone();
        options.named_versions = request
            .versions
            .as_deref()
            .and_then(onshape_export::NamedVersions::parse)
            .unwrap_or_default();
        options.wait_for_allowance = request.wait_for_allowance;
        options.shapes_first = request.all_documents && request.wait_for_allowance;
        options.min_interval = min_interval(request.slow);
        options.live_interval = self.pace.clone();
        let _awake = unattended::Awake::new();
        let started = Instant::now();
        let app = self.app.clone();
        let reminder = SignInReminder::new(REMIND, move || remind_of_sign_in(&app));
        let disk_told = std::cell::Cell::new(false);
        let begun = std::cell::Cell::new(false);
        let sign_in = SignInAction::default();
        let forward = |event: onshape_export::Event| {
            // Before the first overview, also when a backup started by itself.
            let silent = matches!(&event, onshape_export::Event::Step { text } if text == onshape_export::NOT_ANSWERING);
            if let Some((title, body)) = disk_message("disk_gone").filter(|_| silent) {
                notify(&self.app, title, body);
            }
            if let onshape_export::Event::Overview(view) = &event {
                let needed = view.state == "sign_in";
                if sign_in.show(needed, view.state == "waiting") && self.quiet.is_none() {
                    if let Some(window) = self.app.get_webview_window("main") {
                        let _ = window.unminimize();
                        let _ = window.show();
                    }
                }
                reminder.set(self.quiet.is_none() && needed);
                let kind = view.wait.as_ref().map(|wait| wait.kind.as_str());
                let message = kind.and_then(disk_message);
                // Once each time, also when a disk that was away comes back full.
                if let Some((title, body)) = message.filter(|_| !disk_told.get()) {
                    notify(&self.app, title, body);
                }
                disk_told.set(message.is_some());
                // Only the window's own export goes on after a restart.
                let progress = request.output_dir.join(STATE_FILE);
                let stopped = || cancel.load(Ordering::SeqCst);
                if self.pace.is_some()
                    && !begun.get()
                    && message.is_none()
                    && onshape_export::look_into(&request.output_dir, &stopped, move || {
                        progress.is_file()
                    }) == Some(true)
                {
                    begun.set(true);
                    if let Ok(dir) = self.app.path().app_data_dir() {
                        unattended::begun(&dir);
                    }
                }
            }
            // Nobody is there to sign in: end, and ask the person to come.
            if matches!(event, onshape_export::Event::SignInNeeded) {
                if let Some(signed_out) = &self.quiet {
                    signed_out.store(true, Ordering::SeqCst);
                    cancel.store(true, Ordering::SeqCst);
                    notify(&self.app, "Please sign in to Onshape", SIGN_IN);
                    return;
                }
            }
            if matches!(event, onshape_export::Event::SignInNeeded) {
                reminder.asked();
            }
            // At the start, the person is still there and sees the browser open.
            if matches!(event, onshape_export::Event::SignInNeeded)
                && started.elapsed() > Duration::from_secs(120)
            {
                notify(
                    &self.app,
                    "Please sign in to Onshape",
                    "Onshape has ended your sign-in. The export waits and loses nothing. It goes on by itself when you have signed in again.",
                );
            }
            if let Ok(value) = serde_json::to_value(&event) {
                events(value);
            }
        };
        let summary = if request.all_documents {
            // Start is the agreement: the export begins as soon as the documents are counted.
            onshape_export::export_all(&options, &forward, cancel.clone(), &|_| true)?
        } else {
            onshape_export::export(&request.documents, &options, &forward, cancel.clone())?
        };
        if !summary.stopped && started.elapsed() > Duration::from_secs(600) {
            notify(
                &self.app,
                if summary.halted.is_some() {
                    "The export has stopped"
                } else {
                    "The export is done"
                },
                "Open CAD Lifeboat to see what was saved.",
            );
        }
        summary_outcome(&summary)
    }
}

/// What a person can do when the export waits for its output folder: title and text of a
/// notification. None for every other wait.
fn disk_message(kind: &str) -> Option<(&'static str, &'static str)> {
    match kind {
        "disk_gone" => Some((
            "The backup folder cannot be reached",
            "The folder CAD Lifeboat saves into is not there now, or it does not answer. The export waits, and goes on by itself when the folder is back.",
        )),
        "disk_full" => Some((
            "Your backup disk is full",
            "Free some space on it. The export waits, and then goes on by itself.",
        )),
        "disk_unwritable" => Some((
            "Your backup folder takes no files",
            "Check that the disk is not locked. The export waits, and then goes on by itself.",
        )),
        _ => None,
    }
}

const SIGN_IN: &str =
    "Your backup is waiting. Open CAD Lifeboat and click Back up now, then sign in to Onshape.";

/// The last export of the window that ran to its end. None while an export runs.
pub fn finished_export(app: &AppHandle) -> Option<(Request, Outcome)> {
    let state = app.state::<OnshapeState>();
    let running = state.running.lock().unwrap();
    if running.is_some() {
        return None;
    }
    let history = state.history.lock().unwrap();
    let outcome = match history.latest.get("ended")?.event["state"].as_str()? {
        "done" => Outcome::Done,
        "failed" => Outcome::Failed,
        _ => return None,
    };
    Some((history.request.clone()?, outcome))
}

pub fn quitting(app: &AppHandle) -> bool {
    app.state::<OnshapeState>().quitting.load(Ordering::SeqCst)
}

/// Use the same counted guidance for direct exports and queued jobs.
fn summary_outcome(summary: &onshape_export::Summary) -> Result<(), String> {
    export_outcome(
        summary.saved,
        summary.failed,
        summary.stopped,
        summary.halted.as_deref(),
        summary.folders_not_opened,
    )
    .map_err(|message| {
        let guidance = summary.failure_guidance();
        // A stop names its own reason, which the job queue reads (the allowance's end time).
        if guidance.is_empty() || summary.halted.is_some() {
            message
        } else {
            format!("{message}\n{guidance}")
        }
    })
}

/// Seconds to wait between requests: longer when the person chose the slow pace.
fn min_interval(slow: bool) -> Duration {
    Duration::from_secs(if slow { 6 } else { 2 })
}

fn pace_millis(slow: bool) -> u64 {
    min_interval(slow).as_millis() as u64
}

/// Turns the export summary into the result the window shows. A stop the person asked for is fine.
fn export_outcome(
    saved: usize,
    failed: usize,
    stopped: bool,
    halted: Option<&str>,
    folders_not_opened: usize,
) -> Result<(), String> {
    if let Some(reason) = halted {
        if reason.starts_with("Onshape's request allowance") {
            return Err(format!("{}{reason}", onshape_export::LIMIT_REACHED));
        }
        return Err(format!(
            "Saved {}. {reason} See lifeboat-onshape.log for details.",
            plural(saved, "tab")
        ));
    }
    if stopped || (failed == 0 && folders_not_opened == 0) {
        return Ok(());
    }
    let saved = plural(saved, "tab");
    let mut message = if failed > 0 {
        format!(
            "Saved {saved}; {failed} could not be saved. Run it again to retry them. {} in the output folder has the reason for each.",
            onshape_export::FAILED_LIST
        )
    } else {
        format!("Saved {saved}.")
    };
    // Documents may be missing, so the request stays unfinished, and Resume tries the folders again.
    if folders_not_opened > 0 {
        message = format!(
            "{message} {} Run it again to retry.",
            onshape_export::not_opened_text(folders_not_opened)
        );
    }
    Err(message)
}

/// The typed Onshape address as a host name, or None for cad.onshape.com. A pasted page address
/// is cut to its host. No site but Onshape's is accepted.
fn onshape_address(text: &str) -> Result<Option<String>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let rest = text.strip_prefix("https://").unwrap_or(text);
    let host = rest.split('/').next().unwrap_or_default();
    let host = onshape_export::valid_host(host)
        .ok_or("The Onshape address must look like name.onshape.com.")?;
    Ok(Some(host).filter(|host| host != "cad.onshape.com"))
}

/// Extracts pasted addresses and reports errors using the original line numbers.
fn clean_links(links: &[String]) -> Result<Vec<String>, String> {
    onshape_export::parse_pasted_links(&links.join("\n"))
}

/// The first event of a window export. It carries the checked links, which the window keeps to
/// resume the export after a restart.
fn started_event(request: &Request) -> Value {
    json!({"type": "started", "documents": request.documents})
}

/// The last event of a window export: stopped, done, or failed. The limit tag the job queue reads is not shown.
fn ended_event(result: Result<(), String>, stopped: bool) -> Value {
    match result {
        _ if stopped => {
            json!({"type": "ended", "state": "canceled", "message": "Stopped. The documents saved so far are kept. Start the export again to carry on."})
        }
        Ok(()) => json!({"type": "ended", "state": "done"}),
        Err(message) => {
            let message = message
                .strip_prefix(onshape_export::LIMIT_REACHED)
                .unwrap_or(&message);
            json!({"type": "ended", "state": "failed", "message": message})
        }
    }
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

#[tauri::command]
pub fn onshape_available() -> bool {
    available()
}

#[derive(Clone, Serialize)]
pub struct WindowEvent {
    sequence: usize,
    /// None for an export started in the window; the job id for one another program asked for.
    job: Option<String>,
    requester: Option<String>,
    /// The folder a job saves into (the window knows its own).
    output_dir: Option<String>,
    event: Value,
}

// Keep the request once, recent diagnostics, and the state needed to rebuild
// the current screen. Saved paths and failed items must survive eviction of recent events.
#[derive(Default)]
struct History {
    sequence: usize,
    request: Option<Request>,
    recent: VecDeque<WindowEvent>,
    latest: BTreeMap<String, WindowEvent>,
    saved: Vec<WindowEvent>,
}

#[derive(Clone, Serialize)]
pub struct WindowHistory {
    request: Option<Request>,
    events: Vec<WindowEvent>,
}

impl History {
    fn start(&mut self, request: Option<Request>) {
        self.request = request;
        self.recent.clear();
        self.latest.clear();
        self.saved.clear();
    }

    fn push(&mut self, mut event: WindowEvent) -> WindowEvent {
        self.sequence += 1;
        event.sequence = self.sequence;
        let kind = event.event["type"].as_str().unwrap_or("").to_owned();
        if matches!(
            kind.as_str(),
            "saved" | "no_step" | "end_mark" | "failed_item"
        ) {
            self.saved.push(event.clone());
        } else {
            self.latest.insert(kind.clone(), event.clone());
        }
        // A job status already contains its entire saved list, and an overview all documents.
        // Retain only the latest snapshot instead of hundreds of copies of the growing list.
        if !matches!(kind.as_str(), "job_status" | "overview" | "now") {
            self.recent.push_back(event.clone());
            if self.recent.len() > 500 {
                self.recent.pop_front();
            }
        }
        event
    }

    fn snapshot(&self) -> WindowHistory {
        let mut events = BTreeMap::new();
        for event in self
            .recent
            .iter()
            .chain(self.latest.values())
            .chain(self.saved.iter())
        {
            events.insert(event.sequence, event.clone());
        }
        WindowHistory {
            request: self.request.clone(),
            events: events.into_values().collect(),
        }
    }
}

fn publish(app: &AppHandle, event: WindowEvent) {
    let state = app.state::<OnshapeState>();
    let mut history = state.history.lock().unwrap();
    let event = history.push(event);
    let _ = app.emit("onshape-event", event);
}

#[tauri::command]
pub fn onshape_history(state: State<'_, OnshapeState>) -> WindowHistory {
    state.history.lock().unwrap().snapshot()
}

/// The export that was running when the app or the computer went down, for the window to start.
#[tauri::command]
pub async fn onshape_unfinished(app: AppHandle) -> Option<Value> {
    if exporting(&app) {
        return None;
    }
    let dir = app.path().app_data_dir().ok()?;
    let notes = dir.clone();
    crate::in_folder(unattended::output_dir(&dir)?, move || {
        unattended::to_go_on(&notes, STATE_FILE)
    })
    .await
    .unwrap_or_else(|| unattended::away(&dir))
}

fn exporting(app: &AppHandle) -> bool {
    let state = app.state::<OnshapeState>();
    let running = state.running.lock().unwrap();
    running.is_some()
}

/// The person does not want the unfinished export to go on: not now, and not at the next login.
#[tauri::command]
pub async fn onshape_forget_unfinished(app: AppHandle) {
    if exporting(&app) {
        return;
    }
    let Ok(dir) = app.path().app_data_dir() else {
        return;
    };
    let Ok(_claim) = claim_export(&dir) else {
        return;
    };
    if let Some(out) = unattended::output_dir(&dir) {
        // Another window of the app can be running it. A folder that does not answer keeps nobody
        // from giving the export up.
        let progress = out.join(STATE_FILE);
        let in_use = crate::in_folder(out, move || onshape_export::progress_in_use(&progress));
        if in_use.await == Some(true) || exporting(&app) {
            return;
        }
    }
    unattended::forget(&dir);
}

/// Whether an export into this folder sorts its files into folders, for the checkbox.
#[tauri::command]
pub async fn onshape_folders(output_dir: String) -> bool {
    let folder = PathBuf::from(output_dir);
    let sorts = crate::in_folder(folder.clone(), move || {
        onshape_export::sorts_into_folders(&folder)
    });
    sorts.await == Some(true)
}

/// Start an export from the window. Events arrive as "onshape-event".
/// all_documents exports everything the account owns instead of the links. all_workspaces,
/// skip_documents (the ids of documents left unchecked), newest_first, company_documents,
/// linked_documents, and address count only with it. create_folder: the window's own suggested
/// folder is still in the form, so it is made if nobody made it yet. whole_documents: a link to a
/// tab stands for its document. A resumed export and a backup never send these two.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // One argument per choice in the window.
pub async fn onshape_start(
    app: AppHandle,
    links: Vec<String>,
    output_dir: String,
    step: bool,
    drawings: Option<bool>,
    drawing_formats: Option<String>,
    configurations: Option<bool>,
    shape_formats: Option<String>,
    slow: Option<bool>,
    wait_for_allowance: Option<bool>,
    all_documents: Option<bool>,
    all_workspaces: Option<bool>,
    skip_documents: Option<Vec<String>>,
    newest_first: Option<bool>,
    quiet: Option<bool>,
    folders: Option<bool>,
    company_documents: Option<bool>,
    linked_documents: Option<bool>,
    address: Option<String>,
    versions: Option<String>,
    create_folder: Option<bool>,
    whole_documents: Option<bool>,
) -> Result<(), String> {
    let all_documents = all_documents.unwrap_or(false);
    let documents = if all_documents {
        Vec::new()
    } else if whole_documents.unwrap_or(false) {
        onshape_export::whole_documents(&clean_links(&links)?)
    } else {
        clean_links(&links)?
    };
    let address = match address.filter(|_| all_documents) {
        Some(text) => onshape_address(&text)?,
        None => None,
    };
    let output_dir = onshape_export::output_folder(&PathBuf::from(output_dir))?;
    if !output_dir.is_absolute() {
        return Err("Choose a folder to save into.".into());
    }
    let formats = match drawing_formats {
        Some(list) if drawings.unwrap_or(true) => onshape_export::DrawingFormats::parse(&list)?,
        _ => Default::default(),
    };
    let shapes = match shape_formats {
        Some(list) if step => onshape_export::ShapeFormats::parse(&list)?,
        _ => Default::default(),
    };
    let request = Request {
        documents,
        output_dir,
        step,
        drawings: drawings.unwrap_or(true),
        drawing_dwg: formats.dwg,
        drawing_dxf: formats.dxf,
        configurations: configurations.unwrap_or(false),
        shape_parasolid: shapes.parasolid,
        slow: slow.unwrap_or(false),
        wait_for_allowance: wait_for_allowance.unwrap_or(true),
        all_documents,
        all_workspaces: all_documents && all_workspaces.unwrap_or(false),
        skip_documents: skip_documents.filter(|_| all_documents).unwrap_or_default(),
        newest_first: all_documents && newest_first.unwrap_or(false),
        folders,
        company_documents: all_documents && company_documents.unwrap_or(false),
        linked_documents: all_documents && linked_documents.unwrap_or(false),
        address,
        versions: versions.filter(|v| onshape_export::NamedVersions::parse(v).is_some()),
    };
    if create_folder.unwrap_or(false) {
        let folder = request.output_dir.clone();
        crate::in_folder(folder.clone(), move || make_suggested(&folder))
            .await
            .ok_or(crate::NO_ANSWER)??;
    }
    start_aside(app, request, quiet.unwrap_or(false), false).await
}

/// The folder of the form, when it is the one the window suggests.
fn make_suggested(folder: &std::path::Path) -> Result<(), String> {
    make_suggested_in(&crate::home()?, folder)
}

fn make_suggested_in(home: &std::path::Path, folder: &std::path::Path) -> Result<(), String> {
    let suggested = onshape_export::output_folder(&crate::suggested_folder(home, "Onshape"))?;
    lifeboat_core::output::make_suggested(folder, &suggested)
}

/// [`start_export`] for the window, which stays usable while the folder is looked at.
pub async fn start_aside(
    app: AppHandle,
    request: Request,
    quiet: bool,
    announce: bool,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || start_export(&app, request, quiet, announce))
        .await
        .map_err(crate::failed)?
}

/// Held through startup and export, before either app copy can claim a queued job.
/// This is separate from the browser lock, which the exporter takes later itself.
fn claim_export(dir: &std::path::Path) -> Result<std::fs::File, String> {
    std::fs::create_dir_all(dir).map_err(crate::failed)?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("onshape-export.lock"))
        .map_err(crate::failed)?;
    file.try_lock()
        .map_err(|_| onshape_export::PROFILE_IN_USE.to_string())?;
    Ok(file)
}

fn job_slot(dir: &std::path::Path, profile: &std::path::Path) -> Option<std::fs::File> {
    let claim = claim_export(dir).ok()?;
    (!onshape_export::profile_in_use(profile)).then_some(claim)
}

/// Whether an export can save into this folder now. Stop ends the look.
fn usable_folder(
    app: &AppHandle,
    folder: &std::path::Path,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let stopped = || cancel.load(Ordering::SeqCst);
    let out = folder.to_path_buf();
    let own = crate::own_folders(app);
    onshape_export::look_into(folder, &stopped, move || {
        lifeboat_core::output::refuse_own_folder(&out, &own)?;
        lifeboat_core::require_output_folder(&out)
    })
    .ok_or(crate::NO_ANSWER)??;
    crate::check::refuse_export(app, folder)?;
    // Another app window or the command can be exporting into this folder.
    let progress = folder.join(STATE_FILE);
    let in_use = onshape_export::look_into(folder, &stopped, move || {
        onshape_export::progress_in_use(&progress)
    });
    if in_use.ok_or(crate::NO_ANSWER)? {
        return Err(
            "An export is already running for this folder. Wait for it to finish, or stop it."
                .into(),
        );
    }
    Ok(())
}

fn export_unless_stopped<T>(cancel: &AtomicBool, export: impl FnOnce() -> T) -> Option<T> {
    (!cancel.load(Ordering::SeqCst)).then(export)
}

/// The one way an export of the window starts, also for a backup. `quiet`: it started by itself.
/// `announce` tells the window what was started, when it did not ask for it itself. It can wait for
/// the folder, so never call it on the window's own thread. Stop works during that wait, too. A
/// folder that cannot be used refuses the start and leaves an earlier unfinished export as it was.
pub fn start_export(
    app: &AppHandle,
    request: Request,
    quiet: bool,
    announce: bool,
) -> Result<(), String> {
    let app = app.clone();
    let dir = app.path().app_data_dir().map_err(crate::failed)?;
    let claim;
    let pace = Arc::new(AtomicU64::new(pace_millis(request.slow)));
    let pause = Arc::new(AtomicBool::new(false));
    let signed_out = quiet.then(|| Arc::new(AtomicBool::new(false)));
    let exporter = exporter(&app, Some(pace.clone()), pause.clone(), signed_out.clone())?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let state = app.state::<OnshapeState>();
        let mut running = state.running.lock().unwrap();
        if running.is_some() || state.quitting.load(Ordering::SeqCst) {
            return Err("An export is already running. Wait for it to finish, or stop it.".into());
        }
        claim = claim_export(&dir)?;
        // Another copy of the app or the command. Before this export is noted as the unfinished one.
        if onshape_export::profile_in_use(&profile_dir(&app)?) {
            return Err(onshape_export::PROFILE_IN_USE.into());
        }
        state.stopped.store(false, Ordering::SeqCst);
        *running = Some(Running {
            cancel: cancel.clone(),
            pace: Some(pace),
            pause,
            folder: Some(request.output_dir.clone()),
        });
    }
    let usable = usable_folder(&app, &request.output_dir, &cancel);
    let state = app.state::<OnshapeState>();
    // Stop during that look ends the export like any other Stop, whatever the look found.
    let remembered = {
        let mut running = state.running.lock().unwrap();
        let stopped = cancel.load(Ordering::SeqCst);
        if let (Err(reason), false) = (usable, stopped) {
            *running = None;
            return Err(reason);
        }
        state.history.lock().unwrap().start(Some(request.clone()));
        if !stopped {
            unattended::remember(&dir, &request);
            if quiet {
                unattended::change(&dir, "quiet", true);
            }
            backup::began(&dir, &request);
        }
        !stopped
    };
    std::thread::spawn(move || {
        let emit = |event: Value| {
            publish(
                &app,
                WindowEvent {
                    sequence: 0,
                    job: None,
                    requester: None,
                    output_dir: Some(request.output_dir.display().to_string()),
                    event,
                },
            );
        };
        let mut started = started_event(&request);
        if announce {
            started["request"] = unattended::record(&request);
        }
        emit(started);
        let began = Instant::now();
        if let Some(agent) = app.try_state::<Arc<jobs::Agent>>() {
            *agent.busy.lock().unwrap() = Some((jobs::Busy::Window, None));
            let _ = agent.write();
        }
        let result = export_unless_stopped(&cancel, || exporter.export(&request, &emit, &cancel))
            .unwrap_or(Ok(()));
        let signed_out = signed_out.is_some_and(|flag| flag.load(Ordering::SeqCst));
        let stopped = cancel.load(Ordering::SeqCst) && !signed_out;
        let result = if signed_out {
            Err(SIGN_IN.to_string())
        } else {
            result
        };
        let outcome = match &result {
            _ if signed_out => Outcome::SignIn,
            _ if stopped => Outcome::Stopped,
            Ok(()) => Outcome::Done,
            Err(_) => Outcome::Failed,
        };
        // After 10 minutes the export itself says how it ended.
        if quiet && outcome == Outcome::Failed && began.elapsed() <= Duration::from_secs(600) {
            notify(
                &app,
                "The backup did not finish",
                "Open CAD Lifeboat to see why.",
            );
        }
        let state = app.state::<OnshapeState>();
        let mut running = state.running.lock().unwrap();
        *running = None;
        // When the app quits, the export goes on the next time it is opened.
        let by_person = state.stopped.load(Ordering::SeqCst);
        if by_person || remembered && !state.quitting.load(Ordering::SeqCst) {
            // A backup that was stopped this early has had its turn, too.
            if !remembered {
                backup::began(&dir, &request);
            }
            backup::ended(&dir, &request, outcome);
            if remembered {
                unattended::forget(&dir);
            }
        }
        // Before the window hears of the end, so that Resume finds the way free.
        drop(claim);
        emit(ended_event(result, stopped));
        if let Some(agent) = app.try_state::<Arc<jobs::Agent>>() {
            *agent.busy.lock().unwrap() = None;
            let _ = agent.write();
        }
        drop(running);
    });
    Ok(())
}

/// Change the pace of the window's own export while it runs, from its next request on. The history
/// keeps it too, so that Resume uses it. False when no such export runs.
#[tauri::command]
pub fn onshape_pace(app: AppHandle, state: State<'_, OnshapeState>, slow: bool) -> bool {
    let running = state.running.lock().unwrap();
    let Some(pace) = running.as_ref().and_then(|running| running.pace.as_ref()) else {
        return false;
    };
    pace.store(pace_millis(slow), Ordering::SeqCst);
    if let Some(request) = state.history.lock().unwrap().request.as_mut() {
        request.slow = slow;
    }
    if let Ok(dir) = app.path().app_data_dir() {
        unattended::change(&dir, "slow", slow);
    }
    true
}

/// Pause or resume the running export. It takes effect before the next request; the browser and
/// the browser stay. False when nothing runs.
#[tauri::command]
pub fn onshape_pause(app: AppHandle, state: State<'_, OnshapeState>, paused: bool) -> bool {
    match state.running.lock().unwrap().as_ref() {
        Some(running) => running.pause.store(paused, Ordering::SeqCst),
        None => return false,
    }
    if let Ok(dir) = app.path().app_data_dir() {
        unattended::change(&dir, "paused", paused);
    }
    publish(
        &app,
        WindowEvent {
            sequence: 0,
            job: None,
            requester: None,
            output_dir: None,
            event: json!({"type": "pause", "paused": paused}),
        },
    );
    true
}

/// Bring the browser window of the export to the front, for a sign-in. False when it is not open.
#[tauri::command]
pub async fn onshape_show_browser(app: AppHandle) -> Result<bool, String> {
    let profile = profile_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || onshape_export::show_browser(&profile))
        .await
        .map_err(|e| e.to_string())
}

/// Stop the running export (the window's own, or a job's: the job then ends as canceled).
#[tauri::command]
pub fn onshape_stop(app: AppHandle, state: State<'_, OnshapeState>) -> bool {
    state.stop(app.path().app_data_dir().ok().as_deref())
}

impl OnshapeState {
    fn stop(&self, dir: Option<&std::path::Path>) -> bool {
        let running = self.running.lock().unwrap();
        let Some(running) = running.as_ref() else {
            return false;
        };
        self.stopped.store(true, Ordering::SeqCst);
        running.cancel.store(true, Ordering::SeqCst);
        // Do this now: Quit may end the app before the worker returns.
        // While the folder is still looked at, the note can be about another export: that one stays.
        if let Some(dir) = dir.filter(|_| running.pace.is_some()) {
            if unattended::output_dir(dir) == running.folder {
                unattended::forget(dir);
            }
        }
        true
    }
}

fn sign_in_delete_error(in_use: bool) -> &'static str {
    if in_use {
        "Another copy of CAD Lifeboat is using your saved sign-in. Close that copy first, then try again."
    } else {
        "CAD Lifeboat could not delete its browser profile. Close the browser window CAD Lifeboat opened, then try again."
    }
}

/// Beside the browser profile, not in it: "Forget my Onshape sign-in" keeps the choice.
fn sign_in_by_hand(profile: &Path) -> PathBuf {
    profile.with_file_name("onshape-sign-in-by-hand")
}
/// Whether an export, a list, or a backup may sign in again with the password that CAD Lifeboat's
/// own browser has saved. On, unless the person turned it off.
fn signs_in_by_itself(profile: &Path) -> bool {
    !sign_in_by_hand(profile).exists()
}
/// The checkbox "Sign in again by itself": `on` changes it. The answer is how it stands. A running
/// export goes on as it began.
#[tauri::command]
pub fn onshape_sign_in_again(app: AppHandle, on: Option<bool>) -> Result<bool, String> {
    let profile = profile_dir(&app)?;
    let note = sign_in_by_hand(&profile);
    match on {
        Some(false) => {
            if let Some(dir) = note.parent() {
                std::fs::create_dir_all(dir).map_err(crate::failed)?;
            }
            std::fs::write(&note, "").map_err(crate::failed)?;
        }
        Some(true) if note.exists() => std::fs::remove_file(&note).map_err(crate::failed)?,
        _ => {}
    }
    Ok(signs_in_by_itself(&profile))
}

/// Delete Lifeboat's own browser profile: Onshape asks to sign in again next time.
#[tauri::command]
pub fn onshape_forget_sign_in(
    app: AppHandle,
    state: State<'_, OnshapeState>,
) -> Result<bool, String> {
    if state.running.lock().unwrap().is_some() {
        return Err("Stop the export first.".into());
    }
    let dir = profile_dir(&app)?;
    if !dir.exists() {
        return Ok(false);
    }
    let data = app.path().app_data_dir().map_err(crate::failed)?;
    let _claim = claim_export(&data).map_err(|error| {
        if error == onshape_export::PROFILE_IN_USE {
            sign_in_delete_error(true).to_string()
        } else {
            error
        }
    })?;
    if onshape_export::profile_in_use(&dir) {
        return Err(sign_in_delete_error(true).into());
    }
    state.browser.close();
    onshape_export::delete_profile(&dir).map_err(|error| {
        sign_in_delete_error(error.kind() == std::io::ErrorKind::WouldBlock).to_string()
    })?;
    Ok(true)
}

/// Announce Lifeboat to other programs and run their jobs, one at a time, while the app is open.
pub fn start_job_watcher(app: AppHandle) {
    if !available() {
        return; // Never announce an exporter this build does not have.
    }
    let Some(home) = lifeboat_core::fusion::home_dir() else {
        return;
    };
    let agent = Arc::new(jobs::Agent::new(&home, env!("CARGO_PKG_VERSION")));
    let _ = agent.write();
    app.manage(agent.clone());
    std::thread::spawn(move || loop {
        if app.state::<OnshapeState>().quitting.load(Ordering::SeqCst) {
            break;
        }
        let _ = agent.write(); // the heartbeat
        let idle = app
            .state::<OnshapeState>()
            .running
            .lock()
            .unwrap()
            .is_none();
        if idle && !jobs::pending(&home).is_empty() {
            let claim = app
                .path()
                .app_data_dir()
                .ok()
                .zip(profile_dir(&app).ok())
                .and_then(|(dir, profile)| job_slot(&dir, &profile));
            let Some(_claim) = claim else {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            };
            let pause = Arc::new(AtomicBool::new(false));
            if let Ok(exporter) = exporter(&app, None, pause.clone(), None) {
                let cancel_bridge = Arc::new(AtomicBool::new(false));
                let claimed = {
                    let state = app.state::<OnshapeState>();
                    let mut running = state.running.lock().unwrap();
                    if running.is_some() || state.quitting.load(Ordering::SeqCst) {
                        false
                    } else {
                        *running = Some(Running {
                            cancel: cancel_bridge.clone(),
                            pace: None,
                            pause,
                            folder: None,
                        });
                        state.history.lock().unwrap().start(None);
                        true
                    }
                };
                if claimed {
                    let bridged = Bridged {
                        inner: exporter,
                        stop: cancel_bridge,
                    };
                    let notify = |job: &jobs::Job, status: &Value| {
                        publish(
                            &app,
                            WindowEvent {
                                sequence: 0,
                                job: Some(job.id.clone()),
                                requester: Some(job.requester.clone()),
                                output_dir: Some(job.output_dir.display().to_string()),
                                event: json!({"type": "job_status", "status": status}),
                            },
                        );
                    };
                    jobs::run_next(&home, &agent, &bridged, &notify);
                    *app.state::<OnshapeState>().running.lock().unwrap() = None;
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    });
}

/// Lets the window's Stop button cancel a job too: either flag stops the export.
struct Bridged {
    inner: Box<dyn Exporter>,
    stop: Arc<AtomicBool>,
}

impl Exporter for Bridged {
    fn export(
        &self,
        request: &Request,
        events: &dyn Fn(Value),
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        let (stop, job_cancel) = (self.stop.clone(), cancel.clone());
        let done = Arc::new(AtomicBool::new(false));
        let done_watch = done.clone();
        std::thread::spawn(move || {
            while !done_watch.load(Ordering::SeqCst) {
                if stop.load(Ordering::SeqCst) {
                    job_cancel.store(true, Ordering::SeqCst);
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        let result = self.inner.export(request, events, cancel);
        done.store(true, Ordering::SeqCst);
        result
    }
}

/// On quit: Lifeboat no longer takes jobs.
pub fn remove_agent(app: &AppHandle) {
    if let Some(agent) = app.try_state::<Arc<jobs::Agent>>() {
        agent.remove();
    }
}

const EXIT_TIMEOUT: Duration = Duration::from_secs(10);

fn begin_exit(quitting: &AtomicBool) -> bool {
    !quitting.swap(true, Ordering::SeqCst)
}

fn keep_waiting(elapsed: Duration, busy: bool) -> bool {
    busy && elapsed < EXIT_TIMEOUT
}

pub fn stop_browser(app: &AppHandle) {
    app.state::<OnshapeState>().browser.stop();
}

/// ExitRequested covers window close and the macOS application Quit command.
/// Keep the event loop available while the export worker drops its browser.
pub fn request_exit(app: &AppHandle) -> bool {
    let state = app.state::<OnshapeState>();
    if !begin_exit(&state.quitting) {
        stop_browser(app);
        return false;
    }
    let busy = match state.running.try_lock() {
        Ok(running) => {
            if let Some(running) = running.as_ref() {
                running.cancel.store(true, Ordering::SeqCst);
                true
            } else {
                false
            }
        }
        Err(_) => true,
    };
    if !busy {
        stop_browser(app);
        return false;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let started = Instant::now();
        loop {
            let state = app.state::<OnshapeState>();
            let busy = match state.running.try_lock() {
                Ok(running) => {
                    if let Some(running) = running.as_ref() {
                        running.cancel.store(true, Ordering::SeqCst);
                        true
                    } else {
                        false
                    }
                }
                Err(_) => true,
            };
            if !keep_waiting(started.elapsed(), busy) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        stop_browser(&app);
        app.exit(0);
    });
    true
}

/// The list of documents to choose from.
#[path = "onshape_list.rs"]
pub mod list;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_during_startup_is_final_even_if_quit_follows() {
        let dir = std::env::temp_dir().join(format!("lifeboat-stop-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let record = json!({"links": ["a"], "outputDir": dir.join("disk")});
        let save = || std::fs::write(dir.join("running-export.json"), record.to_string()).unwrap();
        let state = OnshapeState::default();
        let cancel = Arc::new(AtomicBool::new(false));
        *state.running.lock().unwrap() = Some(Running {
            cancel: cancel.clone(),
            pace: Some(Arc::new(AtomicU64::new(2000))),
            pause: Arc::new(AtomicBool::new(false)),
            folder: Some(dir.join("disk")),
        });
        save();
        // Quit alone keeps the export recoverable, even before any progress is saved.
        assert!(begin_exit(&state.quitting));
        cancel.store(true, Ordering::SeqCst);
        assert!(unattended::unfinished(&dir).is_some());
        // Stop is final even if the worker has not returned when Quit happens.
        state.quitting.store(false, Ordering::SeqCst);
        cancel.store(false, Ordering::SeqCst);
        assert!(state.stop(Some(&dir)));
        assert!(cancel.load(Ordering::SeqCst));
        assert!(begin_exit(&state.quitting));
        assert!(unattended::unfinished(&dir).is_none());
        // The unfinished export of another folder is not what was stopped.
        std::fs::write(
            dir.join("running-export.json"),
            json!({"links": ["b"], "outputDir": dir.join("other")}).to_string(),
        )
        .unwrap();
        assert!(state.stop(Some(&dir)));
        assert!(unattended::unfinished(&dir).is_some());
        let requests = std::cell::Cell::new(0);
        assert_eq!(export_unless_stopped(&cancel, || requests.set(1)), None);
        assert_eq!(requests.get(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_idle_copy_leaves_jobs_queued_while_another_copy_exports() {
        let dir = std::env::temp_dir().join(format!("lifeboat-app-slot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = claim_export(&dir).unwrap();
        let profile = dir.join("profile");
        assert!(job_slot(&dir, &profile).is_none());
        assert_eq!(
            claim_export(&dir).unwrap_err(),
            onshape_export::PROFILE_IN_USE
        );
        drop(first);
        let next = job_slot(&dir, &profile).unwrap();
        assert!(claim_export(&dir).is_err(), "the job keeps the same slot");
        drop(next);
        // A command holding the browser profile also keeps a job queued.
        std::fs::create_dir_all(&profile).unwrap();
        let browser = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(profile.join("lifeboat.lock"))
            .unwrap();
        browser.try_lock().unwrap();
        assert!(job_slot(&dir, &profile).is_none());
        drop(browser);
        drop(job_slot(&dir, &profile).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_profile_used_elsewhere_explains_which_app_to_close() {
        let busy = sign_in_delete_error(true);
        assert!(busy.contains("Another copy of CAD Lifeboat"));
        assert!(busy.contains("Close that copy first"));
        assert!(!busy.contains("Close the browser"));
        assert!(sign_in_delete_error(false).contains("could not delete"));
    }

    #[test]
    fn a_sign_in_brings_the_window_forward_once_across_retries() {
        let action = SignInAction::default();
        assert!(action.show(true, false));
        for _ in 0..60 {
            assert!(!action.show(true, false));
            assert!(!action.show(false, true));
            assert!(!action.show(true, false));
        }
        // Work resumed. A later sign-in is a new action.
        assert!(!action.show(false, false));
        assert!(action.show(true, false));
    }

    #[test]
    fn a_missing_sign_in_is_asked_for_again_until_it_is_there() {
        let count = Arc::new(AtomicU64::new(0));
        let counted = count.clone();
        let reminder = SignInReminder::new(Duration::from_millis(40), move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let reached = |n: u64| {
            let since = Instant::now();
            while count.load(Ordering::SeqCst) < n && since.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(5));
            }
            count.load(Ordering::SeqCst) >= n
        };
        reminder.asked();
        reminder.set(true);
        assert!(reached(2));
        // An outage, and then the same wait goes on.
        reminder.set(false);
        reminder.set(true);
        assert!(reached(4));
        // Signed in, or the export has ended: at most one that was on its way.
        drop(reminder);
        let last = count.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(400));
        assert!(count.load(Ordering::SeqCst) <= last + 1);
    }

    #[test]
    fn hours_of_sleep_bring_one_message_and_then_one_an_hour() {
        let start = Moment::now();
        // Seconds that the computer ran, and seconds on the clock.
        let at = |ran: u64, wall: u64| Moment {
            ran: start.ran + Duration::from_secs(ran),
            wall: start.wall + Duration::from_secs(wall),
        };
        let mut asked = start;
        assert!(!due(&mut asked, at(3599, 3599), REMIND));
        // Asleep for 5 hours, 18,000 seconds, and awake again: one, not five.
        let count = |asked: &mut Moment, seconds: std::ops::Range<u64>, sleep: u64| {
            seconds
                .filter(|&second| due(asked, at(second, second + sleep), REMIND))
                .count()
        };
        assert_eq!(count(&mut asked, 100..3700, 18_000), 1);
        // The next one comes 3,600 seconds after that one, at second 3,700.
        assert_eq!(count(&mut asked, 3700..7300, 18_000), 1);
        // The clock was set back: the running time still counts.
        assert!(due(&mut asked, at(7300, 0), REMIND));
        assert!(!due(&mut asked, at(7301, 1), REMIND));
    }

    #[test]
    fn a_new_user_who_keeps_the_suggested_folder_can_export() {
        // The window gets the folder as text and sends it back; so does this test.
        let home = std::env::temp_dir().join(format!("lifeboat-new-user-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let shown = crate::suggested_folder(&home, "Onshape")
            .display()
            .to_string();
        let sent = onshape_export::output_folder(&PathBuf::from(shown)).unwrap();
        assert!(sent.is_absolute() && !sent.exists());
        make_suggested_in(&home, &sent).unwrap();
        assert_eq!(lifeboat_core::require_output_folder(&sent), Ok(()));
        std::fs::write(sent.join("design.step"), b"saved").unwrap();
        // A folder the person chose, on a drive that is not connected now, is not made.
        let chosen = home.join("drive").join("Designs");
        make_suggested_in(&home, &chosen).unwrap();
        assert!(!chosen.exists());
        assert!(lifeboat_core::require_output_folder(&chosen).is_err());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_started_backup_tells_the_window_every_choice() {
        let request = Request {
            documents: Vec::new(),
            output_dir: PathBuf::from("exports"),
            step: true,
            drawings: true,
            drawing_dwg: true,
            drawing_dxf: false,
            configurations: false,
            shape_parasolid: true,
            slow: false,
            wait_for_allowance: true,
            all_documents: true,
            all_workspaces: false,
            skip_documents: vec!["left out".into()],
            newest_first: true,
            folders: Some(true),
            company_documents: true,
            linked_documents: true,
            address: Some("acme.onshape.com".into()),
            versions: Some("all".into()),
        };
        let window = unattended::record(&request);
        assert_eq!(window["skipDocuments"], json!(["left out"]));
        assert_eq!(window["newestFirst"], true);
        assert_eq!(window["folders"], true);
        assert_eq!(window["companyDocuments"], true);
        assert_eq!(window["linkedDocuments"], true);
        assert_eq!(window["address"], "acme.onshape.com");
        assert_eq!(window["drawingFormats"], "pdf,dwg");
        assert_eq!(window["shapeFormats"], "step,parasolid");
        assert_eq!(window["versions"], "all");
    }

    #[test]
    fn only_an_onshape_address_is_accepted() {
        for none in ["", "  ", "cad.onshape.com", "https://CAD.onshape.com/"] {
            assert_eq!(onshape_address(none), Ok(None), "{none}");
        }
        for typed in [
            " Acme.onshape.com ",
            "https://acme.onshape.com/documents?x=1",
        ] {
            assert_eq!(onshape_address(typed), Ok(Some("acme.onshape.com".into())));
        }
        for bad in [
            "acme",
            "example.com",
            "acme.onshape.com.example.com",
            "http://acme.onshape.com",
            "user@acme.onshape.com",
            "acme.onshape.com:8080",
        ] {
            assert!(onshape_address(bad).is_err(), "{bad}");
        }
    }

    fn event(kind: &str) -> WindowEvent {
        WindowEvent {
            sequence: 0,
            job: None,
            requester: None,
            output_dir: None,
            event: json!({"type": kind}),
        }
    }

    #[test]
    fn history_bounds_requests_and_preserves_screen_state() {
        let mut history = History::default();
        for kind in ["started", "step", "paused", "saved"] {
            history.push(event(kind));
        }
        for _ in 0..20_000 {
            history.push(event("request"));
        }
        history.push(event("ended"));
        assert_eq!(history.recent.len(), 500);
        let snapshot = history.snapshot();
        for kind in ["started", "step", "paused", "saved", "ended"] {
            assert!(snapshot.events.iter().any(|e| e.event["type"] == kind));
        }
        assert!(snapshot.events.len() <= 506);
    }

    #[test]
    fn failed_items_survive_a_long_run() {
        let mut history = History::default();
        for _ in 0..3 {
            history.push(event("failed_item"));
        }
        for _ in 0..20_000 {
            history.push(event("request"));
        }
        for _ in 0..800 {
            history.push(event("failed_item"));
        }
        let failed = history
            .snapshot()
            .events
            .iter()
            .filter(|e| e.event["type"] == "failed_item")
            .count();
        assert_eq!(failed, 803);
    }

    #[test]
    fn new_run_clears_history_without_reusing_sequences() {
        let mut history = History::default();
        let previous = history.push(event("saved")).sequence;
        history.start(None);
        assert!(history.snapshot().events.is_empty());
        assert!(history.push(event("started")).sequence > previous);
    }

    #[test]
    fn job_status_keeps_only_latest_saved_list() {
        let mut history = History::default();
        for _ in 0..1_000 {
            history.push(event("job_status"));
        }
        assert_eq!(history.snapshot().events.len(), 1);
    }

    #[test]
    fn exit_wait_ends_at_deadline_or_when_idle() {
        assert!(keep_waiting(Duration::from_secs(9), true));
        assert!(!keep_waiting(Duration::from_secs(10), true));
        assert!(!keep_waiting(Duration::ZERO, false));
    }

    #[test]
    fn second_quit_exits_immediately() {
        let quitting = AtomicBool::new(false);
        assert!(begin_exit(&quitting));
        assert!(!begin_exit(&quitting));
    }

    #[test]
    fn snapshot_serializes_request_once() {
        let mut history = History::default();
        history.start(Some(Request {
            documents: vec!["document".into(); 500],
            output_dir: PathBuf::from("exports"),
            step: true,
            drawings: true,
            drawing_dwg: false,
            drawing_dxf: false,
            configurations: false,
            shape_parasolid: false,
            slow: false,
            wait_for_allowance: true,
            all_documents: false,
            all_workspaces: false,
            skip_documents: Vec::new(),
            newest_first: false,
            folders: None,
            company_documents: false,
            linked_documents: false,
            address: None,
            versions: None,
        }));
        for _ in 0..1_000 {
            history.push(event("request"));
        }
        let value = serde_json::to_value(history.snapshot()).unwrap();
        assert_eq!(value["request"]["documents"].as_array().unwrap().len(), 500);
        for event in value["events"].as_array().unwrap() {
            assert!(event.get("request").is_none());
        }
        history.start(None);
        assert!(history.snapshot().request.is_none());
    }

    #[test]
    fn pace_option() {
        assert_eq!(min_interval(false), Duration::from_secs(2));
        assert_eq!(min_interval(true), Duration::from_secs(6));
        // Either the app setting or the job's pace makes it slow.
        let cases = [
            (false, false, 2),
            (true, false, 6),
            (false, true, 6),
            (true, true, 6),
        ];
        for (app, job, secs) in cases {
            assert_eq!(min_interval(app || job), Duration::from_secs(secs));
        }
    }

    #[test]
    fn a_wait_for_the_disk_has_a_notification_and_no_other_wait_has() {
        for kind in ["disk_gone", "disk_full", "disk_unwritable"] {
            let (title, body) = disk_message(kind).unwrap();
            assert!(!title.is_empty() && body.contains("by itself"), "{kind}");
        }
        for kind in ["onshape", "network", "list", "refused", "held", ""] {
            assert!(disk_message(kind).is_none(), "{kind}");
        }
    }

    #[test]
    fn plural_words() {
        assert_eq!(plural(0, "Part Studio"), "0 Part Studios");
        assert_eq!(plural(1, "Part Studio"), "1 Part Studio");
        assert_eq!(plural(2, "Part Studio"), "2 Part Studios");
    }

    #[test]
    fn outcome_clean_run_and_stop_are_ok() {
        assert!(export_outcome(3, 0, false, None, 0).is_ok());
        assert!(export_outcome(3, 2, true, None, 0).is_ok());
        assert!(export_outcome(3, 0, true, None, 1).is_ok());
    }

    #[test]
    fn counted_failures_reach_the_end_message_and_job_result() {
        for total in [1, 5, 200] {
            let mut summary = onshape_export::Summary {
                saved: 2,
                failed: total,
                ..Default::default()
            };
            summary
                .failure_reasons
                .insert("Onshape refused access.", total);
            let result = summary_outcome(&summary);
            let message = result.as_ref().unwrap_err();
            assert!(message.contains(&format!("\n{total} failed: Onshape refused access.")));
            assert!(message.contains("lifeboat-onshape-failed.txt"));
            assert_eq!(
                ended_event(result.clone(), false)["message"],
                message.as_str()
            );
            assert!(result.is_err());
        }
    }

    #[test]
    fn folders_not_opened_leave_the_export_unfinished() {
        let missing = "2 folders could not be opened, so documents in them may be missing. Export those documents with their links. Run it again to retry.";
        let mut summary = onshape_export::Summary {
            saved: 3,
            folders_not_opened: 2,
            ..Default::default()
        };
        let ended = ended_event(summary_outcome(&summary), false);
        assert_eq!(ended["state"], "failed");
        assert_eq!(ended["message"], format!("Saved 3 tabs. {missing}"));
        summary.failed = 1;
        let message = summary_outcome(&summary).unwrap_err();
        assert!(message.starts_with("Saved 3 tabs; 1 could not be saved."));
        assert!(message.ends_with(missing));
    }

    #[test]
    fn outcome_failures_ask_for_a_rerun() {
        let e = export_outcome(1, 2, false, None, 0).unwrap_err();
        assert!(e.starts_with("Saved 1 tab; 2 could not be saved."));
        assert!(e.contains("lifeboat-onshape-failed.txt"));
    }

    #[test]
    fn outcome_allowance_halt_is_tagged_for_the_job_queue() {
        let reason = "Onshape's request allowance is used up.";
        assert_eq!(
            export_outcome(5, 0, false, Some(reason), 0),
            Err(format!("{}{reason}", onshape_export::LIMIT_REACHED))
        );
    }

    #[test]
    fn outcome_other_halt_preserves_guidance() {
        let e = export_outcome(2, 0, true, Some("refused"), 0).unwrap_err();
        assert!(e.starts_with("Saved 2 tabs. refused"));
        assert!(!e.contains("refused;"));
        assert!(!e.starts_with(onshape_export::LIMIT_REACHED));
    }

    #[test]
    fn links_are_trimmed_and_blank_lines_dropped() {
        let good = "https://cad.onshape.com/documents/0123456789abcdef01234567/w/0123456789abcdef01234567/e/0123456789abcdef01234567";
        let got = clean_links(&["".into(), format!("  {good}  "), "   ".into()]).unwrap();
        assert_eq!(got, vec![good.to_owned()]);
    }

    #[test]
    fn pasted_prose_and_errors_use_the_shared_parser() {
        let good =
            "https://cad.onshape.com/documents/0123456789abcdef01234567/w/0123456789abcdef01234567";
        assert_eq!(
            clean_links(&[format!("See [document]({good}). {good}!")]).unwrap(),
            vec![good.to_owned()]
        );
        let error = clean_links(&[
            String::new(),
            good.into(),
            "bad".into(),
            String::new(),
            "also bad".into(),
        ])
        .unwrap_err();
        assert!(error.starts_with("Lines 3 and 5 are not Onshape document links."));
    }

    #[test]
    fn links_need_one_and_name_the_bad_line() {
        assert_eq!(
            clean_links(&["  ".into()]),
            Err("Paste at least one Onshape document link.".into())
        );
        let e = clean_links(&["not a link".into()]).unwrap_err();
        assert!(e.starts_with("Line 1 is not an Onshape document link."));
    }

    #[test]
    fn started_event_has_the_checked_links_only() {
        let link =
            "https://cad.onshape.com/documents/0123456789abcdef01234567/w/0123456789abcdef01234567";
        let request = Request {
            documents: clean_links(&[format!("my note {link}?token=private")]).unwrap(),
            output_dir: PathBuf::from("exports"),
            step: true,
            drawings: true,
            drawing_dwg: false,
            drawing_dxf: false,
            configurations: false,
            shape_parasolid: false,
            slow: false,
            wait_for_allowance: true,
            all_documents: false,
            all_workspaces: false,
            skip_documents: Vec::new(),
            newest_first: false,
            folders: None,
            company_documents: false,
            linked_documents: false,
            address: None,
            versions: None,
        };
        assert_eq!(
            started_event(&request),
            json!({"type": "started", "documents": [link]})
        );
    }

    #[test]
    fn ended_event_states() {
        let v = ended_event(Ok(()), false);
        assert_eq!(v, json!({"type": "ended", "state": "done"}));
        let v = ended_event(Err("boom".into()), false);
        assert_eq!(v["state"], "failed");
        assert_eq!(v["message"], "boom");
        // The limit tag is for the job queue; the window shows the plain message.
        let reason = "Onshape's request allowance is used up.";
        let v = ended_event(
            Err(format!("{}{reason}", onshape_export::LIMIT_REACHED)),
            false,
        );
        assert_eq!(v["state"], "failed");
        assert_eq!(v["message"], reason);
        // A stop wins over both a result and an error.
        for result in [Ok(()), Err("boom".to_string())] {
            let v = ended_event(result, true);
            assert_eq!(v["state"], "canceled");
            assert!(v["message"].as_str().unwrap().starts_with("Stopped."));
        }
    }

    #[test]
    fn history_types_are_clone_and_serialize() {
        fn check<T: Clone + Serialize>() {}
        check::<Request>();
        check::<WindowEvent>();
        check::<WindowHistory>();
    }
}
