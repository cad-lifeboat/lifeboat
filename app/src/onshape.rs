//! The Onshape half of the window, and the job queue for other programs (lifeboat_core::jobs).
//!
//! The export itself is the `onshape-export` crate (crates/onshape-export): it drives the
//! person's own Chrome or Edge, with Lifeboat's own profile folder, and fetches from the signed-in
//! Onshape tab. No API key; the password never passes through Lifeboat.

use lifeboat_core::jobs::{self, Exporter, Request};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

/// One export at a time, from the window or from a job.
#[derive(Default)]
pub struct OnshapeState {
    running: Mutex<Option<Running>>,
}

struct Running {
    cancel: Arc<AtomicBool>,
}

pub fn profile_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("onshape-browser-profile"))
}

/// Where a folder's progress is kept, so a rerun into it skips the Part Studios already saved.
pub const STATE_FILE: &str = ".onshape-export-state.json";

fn exporter(app: &AppHandle) -> Result<Box<dyn Exporter>, String> {
    Ok(Box::new(Library { profile_dir: profile_dir(app)? }))
}

pub fn available() -> bool {
    true
}

struct Library {
    profile_dir: PathBuf,
}

impl Exporter for Library {
    fn export(&self, request: &Request, events: &dyn Fn(Value), cancel: &Arc<AtomicBool>) -> Result<(), String> {
        let mut options = onshape_export::Options::new(self.profile_dir.clone(), request.output_dir.clone());
        options.state_file = Some(request.output_dir.join(STATE_FILE));
        options.save_step = request.step;
        let forward = |event: onshape_export::Event| {
            if let Ok(value) = serde_json::to_value(&event) {
                events(value);
            }
        };
        let summary = onshape_export::export(&request.documents, &options, &forward, cancel.clone())?;
        if summary.failed > 0 && !summary.stopped {
            return Err(format!(
                "Saved {}; {} could not be saved. Run it again to retry them.",
                plural(summary.saved, "Part Studio"),
                summary.failed
            ));
        }
        Ok(())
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
struct WindowEvent {
    /// None for an export started in the window; the job id for one another program asked for.
    job: Option<String>,
    requester: Option<String>,
    /// The folder a job saves into (the window knows its own).
    output_dir: Option<String>,
    event: Value,
}

/// Start an export from the window. Events arrive as "onshape-event".
#[tauri::command]
pub fn onshape_start(app: AppHandle, state: State<'_, OnshapeState>, links: Vec<String>, output_dir: String, step: bool) -> Result<(), String> {
    let documents: Vec<String> = links.iter().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect();
    if documents.is_empty() {
        return Err("Paste at least one Onshape document link.".into());
    }
    if let Some(bad) = documents.iter().position(|l| !jobs::valid_document_link(l)) {
        return Err(format!("Line {} is not an Onshape document link. Open the document in Onshape and copy the address bar.", bad + 1));
    }
    let output_dir = PathBuf::from(output_dir);
    if !output_dir.is_absolute() {
        return Err("Choose a folder to save into.".into());
    }
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut running = state.running.lock().unwrap();
        if running.is_some() {
            return Err("An export is already running. Wait for it to finish, or stop it.".into());
        }
        *running = Some(Running { cancel: cancel.clone() });
    }
    let exporter = exporter(&app)?;
    let request = Request { documents, output_dir, step };
    std::thread::spawn(move || {
        let emit = |event: Value| {
            let _ = app.emit("onshape-event", WindowEvent { job: None, requester: None, output_dir: None, event });
        };
        if let Some(agent) = app.try_state::<Arc<jobs::Agent>>() {
            *agent.busy.lock().unwrap() = Some((jobs::Busy::Window, None));
            let _ = agent.write();
        }
        let _ = std::fs::create_dir_all(&request.output_dir);
        let result = exporter.export(&request, &emit, &cancel);
        let stopped = cancel.load(Ordering::SeqCst);
        emit(match result {
            _ if stopped => json!({"type": "ended", "state": "canceled", "message": "Stopped. The documents saved so far are kept."}),
            Ok(()) => json!({"type": "ended", "state": "done"}),
            Err(message) => json!({"type": "ended", "state": "failed", "message": message}),
        });
        if let Some(agent) = app.try_state::<Arc<jobs::Agent>>() {
            *agent.busy.lock().unwrap() = None;
            let _ = agent.write();
        }
        *app.state::<OnshapeState>().running.lock().unwrap() = None;
    });
    Ok(())
}

/// Stop the running export (the window's own, or a job's: the job then ends as canceled).
#[tauri::command]
pub fn onshape_stop(state: State<'_, OnshapeState>) -> bool {
    match state.running.lock().unwrap().as_ref() {
        Some(running) => {
            running.cancel.store(true, Ordering::SeqCst);
            true
        }
        None => false,
    }
}

/// Delete Lifeboat's own browser profile: Onshape asks to sign in again next time.
#[tauri::command]
pub fn onshape_forget_sign_in(app: AppHandle, state: State<'_, OnshapeState>) -> Result<bool, String> {
    if state.running.lock().unwrap().is_some() {
        return Err("Stop the export first.".into());
    }
    let dir = profile_dir(&app)?;
    if !dir.exists() {
        return Ok(false);
    }
    onshape_export::delete_profile(&dir).map_err(|_| {
        "CAD Lifeboat could not delete its browser profile. Close the browser window CAD Lifeboat opened, then try again.".to_string()
    })?;
    Ok(true)
}

/// Announce Lifeboat to other programs and run their jobs, one at a time, while the app is open.
pub fn start_job_watcher(app: AppHandle) {
    if !available() {
        return; // Never announce an exporter this build does not have.
    }
    let Some(home) = lifeboat_core::fusion::home_dir() else { return };
    let agent = Arc::new(jobs::Agent::new(&home, env!("CARGO_PKG_VERSION")));
    let _ = agent.write();
    app.manage(agent.clone());
    std::thread::spawn(move || loop {
        let _ = agent.write(); // the heartbeat
        let idle = app.state::<OnshapeState>().running.lock().unwrap().is_none();
        if idle && !jobs::pending(&home).is_empty() {
            if let Ok(exporter) = exporter(&app) {
                let cancel_bridge = Arc::new(AtomicBool::new(false));
                *app.state::<OnshapeState>().running.lock().unwrap() = Some(Running { cancel: cancel_bridge.clone() });
                let bridged = Bridged { inner: exporter, stop: cancel_bridge };
                let notify = |job: &jobs::Job, status: &Value| {
                    let _ = app.emit(
                        "onshape-event",
                        WindowEvent {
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
        std::thread::sleep(Duration::from_secs(2));
    });
}

/// Lets the window's Stop button cancel a job too: either flag stops the export.
struct Bridged {
    inner: Box<dyn Exporter>,
    stop: Arc<AtomicBool>,
}

impl Exporter for Bridged {
    fn export(&self, request: &Request, events: &dyn Fn(Value), cancel: &Arc<AtomicBool>) -> Result<(), String> {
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
