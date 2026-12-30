//! "Keep this backup up to date": once the date has come and the app runs, all documents are
//! exported again into the same folder with the same options. The dates are in
//! `lifeboat_core::schedule`; the export itself is the window's own, so only changed and new
//! documents are fetched.
use crate::{onshape, unattended};
use lifeboat_core::jobs::{self, Request};
use lifeboat_core::schedule::{self, Backup, Every, Last, Outcome, Stored};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};

/// The window, the timer, and the end of an export all change the settings.
static SETTINGS: Mutex<()> = Mutex::new(());

fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_data_dir().map_err(|e| e.to_string())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Change the backup that is switched on, and save it when `change` says so. None when off.
fn update(dir: &Path, change: impl FnOnce(&mut Backup) -> bool) -> Option<Backup> {
    let _settings = SETTINGS.lock().unwrap();
    let Stored::On(mut backup) = schedule::load(dir) else {
        return None;
    };
    if change(&mut backup) {
        let _ = schedule::save(dir, &backup);
    }
    Some(backup)
}

/// An export started. It is the backup when it saves all documents into the backup's folder.
pub fn began(dir: &Path, request: &Request) {
    update(dir, |backup| {
        let covers = backup.covers(request);
        if covers {
            backup.begin(now());
        }
        covers
    });
}

/// An export ended.
pub fn ended(dir: &Path, request: &Request, outcome: Outcome) {
    update(dir, |backup| {
        let covers = backup.covers(request);
        if covers {
            backup.note(outcome, now());
        }
        covers
    });
}

/// What the window shows.
#[derive(Serialize)]
pub struct View {
    /// `off`, `on`, or `damaged`: the settings cannot be read, so the backup is off.
    state: &'static str,
    every: Option<Every>,
    /// Seconds since 1970; the window shows them in the person's time zone.
    next: Option<u64>,
    last: Option<Last>,
    output_dir: Option<String>,
    folder_missing: bool,
    /// The folder is one of the app's own, from before those were refused: no backup starts.
    folder_refused: bool,
    /// The export that just finished is one of this backup, so there is nothing to offer.
    covers_finished: bool,
    /// Some documents are unchecked.
    some_left_out: bool,
}

/// Whether the folder of the backup is there, with something in it. One that does not answer is not.
async fn folder_there(backup: &Backup) -> bool {
    let backup = backup.clone();
    crate::in_folder(backup.output_dir.clone(), move || backup.folder_there()).await == Some(true)
}

/// Whether the folder of the backup is one that uninstalling the app can delete.
async fn folder_refused(app: &AppHandle, backup: &Backup) -> bool {
    let (folder, own) = (backup.output_dir.clone(), crate::own_folders(app));
    let look = move || lifeboat_core::output::refuse_own_folder(&folder, &own).is_err();
    crate::in_folder(backup.output_dir.clone(), look).await == Some(true)
}

#[tauri::command]
pub async fn backup_status(app: AppHandle) -> Result<View, String> {
    let dir = data_dir(&app)?;
    let backup = update(&dir, |backup| backup.correct(now()));
    let state = match &backup {
        Some(_) => "on",
        None if schedule::load(&dir) == Stored::Damaged => "damaged",
        None => "off",
    };
    let covers_finished = onshape::finished_export(&app)
        .zip(backup.as_ref())
        .is_some_and(|((request, _), backup)| backup.covers(&request));
    let folder_missing = match &backup {
        Some(backup) => !folder_there(backup).await,
        None => false,
    };
    let folder_refused = match &backup {
        Some(backup) => folder_refused(&app, backup).await,
        None => false,
    };
    Ok(View {
        covers_finished,
        some_left_out: backup
            .as_ref()
            .is_some_and(|b| !b.skip_documents.is_empty()),
        state,
        every: backup.as_ref().map(|b| b.every),
        next: backup.as_ref().map(|b| b.next),
        last: backup.as_ref().and_then(|b| b.last),
        folder_missing,
        folder_refused,
        output_dir: backup.map(|b| b.output_dir.display().to_string()),
    })
}

/// Keep the export that just finished up to date.
#[tauri::command]
pub async fn backup_on(app: AppHandle, every: Every) -> Result<(), String> {
    const FIRST: &str = "Finish an export of all documents you own first.";
    let dir = data_dir(&app)?;
    let (mut request, outcome) = onshape::finished_export(&app).ok_or(FIRST)?;
    // Without a choice, the backup keeps what the folder got.
    if request.folders.is_none() {
        let folder = request.output_dir.clone();
        let sorts = crate::in_folder(request.output_dir.clone(), move || {
            onshape_export::sorts_into_folders(&folder)
        });
        request.folders = Some(sorts.await.ok_or(crate::NO_ANSWER)?);
    }
    let backup = Backup::after(&request, every, outcome, now()).ok_or(FIRST)?;
    {
        let _settings = SETTINGS.lock().unwrap();
        schedule::save(&dir, &backup)
            .map_err(|e| format!("The backup could not be switched on. ({e})"))?;
    }
    unattended::update_login(&dir);
    Ok(())
}

#[tauri::command]
pub fn backup_off(app: AppHandle) -> Result<(), String> {
    let dir = data_dir(&app)?;
    {
        let _settings = SETTINGS.lock().unwrap();
        schedule::remove(&dir)
            .map_err(|e| format!("The backup could not be switched off. ({e})"))?;
    }
    unattended::update_login(&dir);
    Ok(())
}

/// The person is there: the browser window is shown, so they can sign in.
#[tauri::command]
pub async fn backup_now(app: AppHandle) -> Result<(), String> {
    let dir = data_dir(&app)?;
    let Stored::On(backup) = schedule::load(&dir) else {
        return Err("The backup is switched off.".into());
    };
    if !folder_there(&backup).await {
        return Err("The folder of this backup is not there, or it is empty. Connect your backup disk again. If you emptied the folder yourself, start a new export of all documents into it.".into());
    }
    onshape::start_aside(app, backup.request(), false, true).await
}

/// Looks every 30 seconds whether the backup is due. The wall clock is read each time, so a date
/// that passed while the computer slept is seen after it wakes.
pub fn start_timer(app: AppHandle) {
    if let Ok(dir) = data_dir(&app) {
        // The app may have moved since it was switched on, and damaged settings mean off.
        if schedule::load(&dir) != Stored::Off {
            unattended::update_login(&dir);
        }
    }
    std::thread::spawn(move || {
        // First the window goes on with an export that was running when the app closed.
        std::thread::sleep(Duration::from_secs(60));
        while !onshape::quitting(&app) {
            start_when_due(&app);
            std::thread::sleep(Duration::from_secs(30));
        }
    });
}

fn start_when_due(app: &AppHandle) {
    let Ok(dir) = data_dir(app) else {
        return;
    };
    let Some(backup) = update(&dir, |backup| backup.correct(now())) else {
        return;
    };
    // An unfinished export goes first, and so does a job of another program.
    let waiting_job =
        lifeboat_core::fusion::home_dir().is_some_and(|home| !jobs::pending(&home).is_empty());
    if !backup.due(now()) || waiting_job || unattended::unfinished(&dir).is_some() {
        return;
    }
    // Without its drive, the place of the folder can be an empty folder on another disk.
    let there = {
        let backup = backup.clone();
        onshape_export::look_into(&backup.output_dir.clone(), &|| false, move || {
            backup.folder_there()
        })
    };
    if there != Some(true) {
        return;
    }
    // Refused while another export runs. The date stays due, so the next look tries again.
    let refused = onshape::start_export(app, backup.request(), true, true).err();
    // Set up by an earlier version. It cannot work before the person chooses another folder, so
    // this one has had its turn, and the person hears of it.
    if refused.as_deref() == Some(lifeboat_core::output::OWN_FOLDER) {
        update(&dir, |backup| {
            backup.note(Outcome::Failed, now());
            true
        });
        onshape::notify(
            app,
            "The backup did not start",
            "It saves into a folder that uninstalling CAD Lifeboat can delete. Export all your documents into another folder, then switch the backup on there.",
        );
    }
}
