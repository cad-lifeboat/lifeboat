//! "Check a saved backup": reads a folder and says which files are right. It needs no sign-in and
//! changes nothing. Afterward it can make the missing pages to read the histories. The work itself
//! is in the `onshape-export` crate (verify.rs and history_page.rs).

use crate::onshape::{exports_into, STATE_FILE};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};

/// One check at a time: its folder, and the flag that stops it.
#[derive(Default)]
pub struct CheckState {
    running: Mutex<Option<(PathBuf, Arc<AtomicBool>)>>,
}

/// An export must not write into a folder while it is checked, or while its pages are made. Both
/// hold the lock of a folder that has one; this covers a folder without, and says what is busy.
pub fn refuse_export(app: &AppHandle, folder: &Path) -> Result<(), String> {
    let state = app.state::<CheckState>();
    let running = state.running.lock().unwrap();
    match running.as_ref() {
        Some((checked, _)) if checked == folder => Err(
            "This folder is being checked, or its history pages are being made. Wait for that to finish, or stop it."
                .into(),
        ),
        _ => Ok(()),
    }
}

/// Takes the one place for work on a saved folder. Give it back with [`release`].
fn claim(app: &AppHandle, folder: String) -> Result<(PathBuf, Arc<AtomicBool>), String> {
    let folder = onshape_export::output_folder(&PathBuf::from(folder))?;
    let state = app.state::<CheckState>();
    let mut running = state.running.lock().unwrap();
    if running.is_some() {
        return Err("A check is already running. Wait for it to finish, or stop it.".into());
    }
    if exports_into(app, &folder) {
        return Err(
            "An export is using this folder. Wait for it to finish, or stop it, then try again."
                .into(),
        );
    }
    let cancel = Arc::new(AtomicBool::new(false));
    *running = Some((folder.clone(), cancel.clone()));
    Ok((folder, cancel))
}

fn release(app: &AppHandle) {
    *app.state::<CheckState>().running.lock().unwrap() = None;
}

/// Sends how far it is to the window, as "onshape-check" events: often enough to be seen moving,
/// without an event for every small file.
fn teller(app: &AppHandle) -> impl FnMut(usize, usize) {
    let events = app.clone();
    let mut told = Instant::now();
    move |checked, total| {
        if checked == 0 || checked == total || told.elapsed() > Duration::from_millis(100) {
            told = Instant::now();
            let _ = events.emit("onshape-check", json!({"checked": checked, "total": total}));
        }
    }
}

/// Check a backup folder.
#[tauri::command]
pub async fn onshape_check(
    app: AppHandle,
    folder: String,
) -> Result<onshape_export::FolderCheck, String> {
    let (folder, cancel) = claim(&app, folder)?;
    let mut progress = teller(&app);
    let result = tauri::async_runtime::spawn_blocking(move || {
        onshape_export::check_folder(&folder, STATE_FILE, &cancel, &mut progress)
    })
    .await;
    release(&app);
    result.map_err(|_| "The check stopped unexpectedly. Nothing was changed.".to_string())?
}

/// Make the pages to read the histories of a backup that is already there. No sign-in.
#[tauri::command]
pub async fn onshape_history_pages(
    app: AppHandle,
    folder: String,
) -> Result<onshape_export::HistoryPages, String> {
    let (folder, cancel) = claim(&app, folder)?;
    let mut progress = teller(&app);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let state_file = folder.join(STATE_FILE);
        onshape_export::make_history_pages(&folder, &state_file, &cancel, &mut progress)
    })
    .await;
    release(&app);
    result.map_err(|_| {
        "Making the pages stopped unexpectedly. The saved histories were not changed.".to_string()
    })?
}

/// Stops a check, or the making of pages.
#[tauri::command]
pub fn onshape_check_stop(state: State<'_, CheckState>) {
    if let Some((_, cancel)) = state.running.lock().unwrap().as_ref() {
        cancel.store(true, Ordering::SeqCst);
    }
}
