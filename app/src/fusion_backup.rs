//! "Keep this backup up to date" for Fusion. The dates, the message before a start, and what became
//! of an export are in `lifeboat_core::fusion_backup`; here are the clock, the notifications, and
//! the window's commands. It has a thread of its own, so the Onshape backup and this one never wait
//! for each other.
use crate::{fusion_export, onshape, unattended};
use lifeboat_core::fusion;
use lifeboat_core::fusion_backup::{self, Answer, Ask, Event, Place, View};
use lifeboat_core::schedule::{Every, Stored};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter, Manager};

/// The message on the screen. Whoever holds it may also change the settings.
static ASKING: Mutex<Option<Ask>> = Mutex::new(None);

fn with<T>(app: &AppHandle, work: impl FnOnce(&Place, &mut Option<Ask>) -> T) -> Result<T, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let home = super::home()?;
    let installed = fusion_export::installed_version();
    let mut asking = ASKING.lock().unwrap();
    Ok(work(
        &Place {
            dir: &dir,
            home: &home,
            installed: installed.as_deref(),
            now: SystemTime::now(),
            alive: &fusion::process_alive,
        },
        &mut asking,
    ))
}

/// When the export started whose end was told last.
static TOLD: Mutex<Option<u64>> = Mutex::new(None);

/// Tell the person and the window what happened.
fn tell(app: &AppHandle, event: Option<Event>) {
    let Some(event) = event else {
        return;
    };
    if let Event::Ended { last, ran } = &event {
        // While the settings cannot be saved, every look finds the same end again.
        let since = last.at.saturating_sub(*ran);
        if TOLD.lock().unwrap().replace(since) == Some(since) {
            return;
        }
    }
    if let Some((title, text)) = event.words() {
        onshape::notify(app, title, &text);
    }
    let _ = app.emit("fusion-backup", ());
}

fn update_login(app: &AppHandle) {
    if let Ok(dir) = app.path().app_data_dir() {
        unattended::update_login(&dir);
    }
}

#[tauri::command]
pub fn fusion_backup_status(app: AppHandle) -> Result<View, String> {
    with(&app, |place, asking| fusion_backup::view(place, asking))
}

/// Keep the export that ended last up to date.
#[tauri::command]
pub fn fusion_backup_on(app: AppHandle, every: Every, start_by_itself: bool) -> Result<(), String> {
    with(&app, |place, asking| {
        fusion_backup::switch_on(place, asking, every, start_by_itself)
    })??;
    update_login(&app);
    Ok(())
}

#[tauri::command]
pub fn fusion_backup_off(app: AppHandle) -> Result<(), String> {
    with(&app, fusion_backup::switch_off)??;
    update_login(&app);
    Ok(())
}

#[tauri::command]
pub fn fusion_backup_by_itself(app: AppHandle, start_by_itself: bool) -> Result<(), String> {
    with(&app, |place, asking| {
        fusion_backup::set_start_by_itself(place, asking, start_by_itself)
    })?
}

/// The Start button of the Fusion page wrote this job.
pub fn started(app: &AppHandle, id: &str, folder: &Path) {
    let ended = with(app, |place, asking| {
        fusion_backup::started(place, asking, id, folder)
    });
    tell(app, ended.ok().flatten());
}

/// "Start now" or "Back up now", "In an hour", and "Skip this time".
#[tauri::command]
pub fn fusion_backup_answer(app: AppHandle, answer: Answer) -> Result<(), String> {
    with(&app, |place, asking| {
        fusion_backup::answer(place, asking, answer)
    })?
}

/// Looks every 30 seconds. The wall clock is read each time, so a date that passed while the
/// computer slept is seen after it wakes.
pub fn start_timer(app: AppHandle) {
    // The app may have moved since it was switched on, and damaged settings mean off.
    if let Ok(dir) = app.path().app_data_dir() {
        if fusion_backup::load(&dir) != Stored::Off {
            unattended::update_login(&dir);
        }
    }
    std::thread::spawn(move || {
        // The window is there first, so that a message has a place.
        std::thread::sleep(Duration::from_secs(20));
        while !onshape::quitting(&app) {
            if let Ok(event) = with(&app, fusion_backup::look) {
                tell(&app, event);
            }
            std::thread::sleep(Duration::from_secs(30));
        }
    });
}
