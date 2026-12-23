//! "Check a saved backup": reads a folder and says which files are right. It needs no sign-in and
//! changes nothing. The checks themselves are in the `onshape-export` crate (verify.rs).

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

/// An export must not write into a folder while it is checked. The check holds the lock of a
/// folder that has one; this covers a folder without, and says which of the two is busy.
pub fn refuse_export(app: &AppHandle, folder: &Path) -> Result<(), String> {
    let state = app.state::<CheckState>();
    let running = state.running.lock().unwrap();
    match running.as_ref() {
        Some((checked, _)) if checked == folder => {
            Err("This folder is being checked. Wait for the check to finish, or stop it.".into())
        }
        _ => Ok(()),
    }
}

/// Check a backup folder. Progress arrives as "onshape-check" events.
#[tauri::command]
pub async fn onshape_check(
    app: AppHandle,
    folder: String,
) -> Result<onshape_export::FolderCheck, String> {
    let folder = onshape_export::output_folder(&PathBuf::from(folder))?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let state = app.state::<CheckState>();
        let mut running = state.running.lock().unwrap();
        if running.is_some() {
            return Err("A check is already running. Wait for it to finish, or stop it.".into());
        }
        if exports_into(&app, &folder) {
            return Err(
                "An export is using this folder. Wait for it to finish, or stop it, then check again."
                    .into(),
            );
        }
        *running = Some((folder.clone(), cancel.clone()));
    }
    let events = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut told = Instant::now();
        onshape_export::check_folder(&folder, STATE_FILE, &cancel, &mut |checked, total| {
            // Often enough to be seen moving, without an event for every small file.
            if checked == 0 || checked == total || told.elapsed() > Duration::from_millis(100) {
                told = Instant::now();
                let _ = events.emit("onshape-check", json!({"checked": checked, "total": total}));
            }
        })
    })
    .await;
    *app.state::<CheckState>().running.lock().unwrap() = None;
    result.map_err(|_| "The check stopped unexpectedly. Nothing was changed.".to_string())?
}

#[tauri::command]
pub fn onshape_check_stop(state: State<'_, CheckState>) {
    if let Some((_, cancel)) = state.running.lock().unwrap().as_ref() {
        cancel.store(true, Ordering::SeqCst);
    }
}
