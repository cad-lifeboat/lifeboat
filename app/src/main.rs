// No console window behind the app on Windows (release builds).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backup;
mod check;
mod fusion_backup;
mod fusion_export;
mod onshape;
mod unattended;

use lifeboat_core::fusion;
use lifeboat_core::output::NO_ANSWER;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_window_state::StateFlags;

#[derive(Default)]
struct AppState {
    /// The release chosen by the last status check; installed by fusion_install.
    offer: Mutex<Option<fusion::Offer>>,
}

/// An unexpected error: what to do first, then the detail.
fn failed(e: impl std::fmt::Display) -> String {
    format!("CAD Lifeboat could not complete this action. Try again; if it keeps happening, restart CAD Lifeboat. ({e})")
}

/// What `look` finds in this folder, or None when the folder does not answer. The window stays
/// usable meanwhile.
async fn in_folder<T: Send + 'static>(
    folder: PathBuf,
    look: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    tauri::async_runtime::spawn_blocking(move || {
        onshape_export::look_into(&folder, &|| false, look)
    })
    .await
    .ok()
    .flatten()
}

/// The folders the app keeps for itself, and the one it is installed in. An uninstaller can delete
/// them, so no design is saved there.
fn own_folders(app: &AppHandle) -> Vec<PathBuf> {
    let path = app.path();
    [
        path.app_data_dir(),
        path.app_local_data_dir(),
        path.app_config_dir(),
        path.app_cache_dir(),
        path.app_log_dir(),
    ]
    .into_iter()
    .flatten()
    .chain(
        std::env::current_exe()
            .ok()
            .and_then(|exe| install_folder(&exe)),
    )
    .collect()
}

/// The folder of the program, or the whole app on a Mac. Never the top of a disk.
fn install_folder(exe: &Path) -> Option<PathBuf> {
    let bundle = exe
        .ancestors()
        .nth(3)
        .filter(|app| app.extension().is_some_and(|end| end == "app"));
    bundle
        .or(exe.parent())
        .filter(|folder| folder.parent().is_some())
        .map(Path::to_path_buf)
}

/// Why nothing can be saved into the folder the person just chose, or None. A folder that does not
/// answer is left to the start of the export, which looks again.
#[tauri::command]
async fn save_folder_problem(app: AppHandle, path: String) -> Option<String> {
    let own = own_folders(&app);
    let folder = PathBuf::from(path);
    in_folder(folder.clone(), move || {
        lifeboat_core::output::refuse_own_folder(&folder, &own).err()
    })
    .await
    .flatten()
}

#[derive(Serialize)]
struct AppInfo {
    version: &'static str,
    os: &'static str,
}

#[tauri::command]
fn app_info() -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        os: std::env::consts::OS,
    }
}

/// A newer CAD Lifeboat on GitHub, asked once when the app opens. Offline is no error for the person.
#[tauri::command]
async fn newer_version() -> Option<lifeboat_core::update::Newer> {
    tauri::async_runtime::spawn_blocking(|| {
        lifeboat_core::update::newer(&fusion::NetHttp::new(), env!("CARGO_PKG_VERSION"))
            .ok()
            .flatten()
    })
    .await
    .ok()
    .flatten()
}

#[derive(Serialize)]
struct FusionStatus {
    /// Fusion runs on this system (macOS, Windows).
    supported: bool,
    addins_dir: Option<String>,
    installed: Option<fusion::Installed>,
    agent: fusion::Agent,
    offer: Option<fusion::Offer>,
    plan: Option<fusion::Plan>,
}

fn home() -> Result<PathBuf, String> {
    fusion::home_dir().ok_or_else(|| "CAD Lifeboat could not find your home folder. Restart the app from your normal user account.".to_string())
}

/// What is installed, whether Fusion runs it, and what Lifeboat would install. Asks GitHub once
/// (the latest release's info; the release list only when the latest can't be used).
#[tauri::command]
async fn fusion_status(
    state: State<'_, AppState>,
    check_online: bool,
) -> Result<FusionStatus, String> {
    let status = tauri::async_runtime::spawn_blocking(move || -> Result<FusionStatus, String> {
        let home = home()?;
        let agent = fusion::agent(&home);
        let Some(addins) = fusion::addins_dir() else {
            return Ok(FusionStatus {
                supported: false,
                addins_dir: None,
                installed: None,
                agent,
                offer: None,
                plan: None,
            });
        };
        let installed = fusion::installed(&addins);
        let offer = if check_online {
            fusion::choose_offer(&fusion::NetHttp::new())
        } else {
            fusion::Offer::built_in(None)
        };
        let plan = fusion::plan(installed.as_ref(), &offer.version);
        Ok(FusionStatus {
            supported: true,
            addins_dir: Some(addins.display().to_string()),
            installed,
            agent,
            offer: Some(offer),
            plan: Some(plan),
        })
    })
    .await
    .map_err(failed)??;
    *state.offer.lock().unwrap() = status.offer.clone();
    Ok(status)
}

/// Is the add-in switched on in a running Fusion? Reads one local file; the window asks every
/// few seconds while it shows the step the person does in Fusion. The serialized agent also
/// carries the optional long-running Fusion call for the progress panel.
#[tauri::command]
fn fusion_agent() -> Result<fusion::Agent, String> {
    Ok(fusion::agent(&home()?))
}

#[tauri::command]
fn fusion_result() -> Result<Option<fusion::JobResult>, String> {
    Ok(fusion::latest_job_result(&home()?))
}

/// What the last finished export could not save, from the list in its folder. Read once at the
/// end; a large list takes a moment, so it runs off the window's thread.
#[tauri::command]
async fn fusion_failures() -> Result<Option<lifeboat_core::fusion_failures::Failures>, String> {
    let home = home()?;
    tauri::async_runtime::spawn_blocking(move || {
        fusion::latest_job_result(&home)
            .and_then(|result| lifeboat_core::fusion_failures::read(&result))
    })
    .await
    .map_err(failed)
}

#[tauri::command]
fn fusion_open_output(report: bool) -> Result<(), String> {
    let result = fusion::latest_job_result(&home()?)
        .ok_or("No finished Fusion export is available. Finish an export in Fusion first.")?;
    let path = fusion::finished_output_path(&result, report)?;
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(failed)
}

#[tauri::command]
fn fusion_job_progress() -> Result<Option<fusion::JobProgress>, String> {
    Ok(fusion::running_job_progress(&home()?))
}

#[derive(Clone, Serialize)]
struct Progress {
    phase: String,
    done: u64,
    total: Option<u64>,
}

#[tauri::command]
async fn fusion_install(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<fusion::Done, String> {
    let offer = state
        .offer
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| "Check for the add-in first.".to_string())?;
    let previous_dir = app
        .path()
        .app_data_dir()
        .map_err(failed)?
        .join("previous-add-ins");
    let emitter = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let home = home()?;
        let addins = fusion::addins_dir()
            .ok_or_else(|| "Fusion does not run on this computer.".to_string())?;
        let target = fusion::Target {
            addins: &addins,
            home: &home,
            previous_dir: &previous_dir,
        };
        let mut last_emit = std::time::Instant::now() - std::time::Duration::from_secs(1);
        let mut progress = |phase: &str, done: u64, total: Option<u64>| {
            let final_step = total.map(|t| done >= t).unwrap_or(false);
            if final_step || last_emit.elapsed().as_millis() >= 100 {
                last_emit = std::time::Instant::now();
                let _ = emitter.emit(
                    "fusion-progress",
                    Progress {
                        phase: phase.into(),
                        done,
                        total,
                    },
                );
            }
        };
        fusion::install_offer(&fusion::NetHttp::new(), &offer, &target, &mut progress)
            .map_err(failed)
    })
    .await
    .map_err(failed)?
}

/// Pick a folder; None when the person cancels.
#[tauri::command]
async fn choose_folder(
    app: AppHandle,
    start: Option<String>,
    title: Option<String>,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let title = title.unwrap_or_else(|| "Choose where to save your designs".into());
        let mut dialog = app.dialog().file().set_title(title);
        if let Some(start) = start.filter(|s| std::path::Path::new(s).is_dir()) {
            dialog = dialog.set_directory(start);
        }
        dialog
            .blocking_pick_folder()
            .and_then(|p| p.into_path().ok())
            .map(|p| p.display().to_string())
    })
    .await
    .map_err(failed)
}

#[tauri::command]
fn default_folder(name: String) -> Result<String, String> {
    Ok(suggested_folder(&home()?, &name).display().to_string())
}

/// Where the window suggests to save. Nothing makes it before an export starts there.
fn suggested_folder(home: &std::path::Path, name: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == ' ')
        .collect();
    home.join("Documents").join("Lifeboat").join(safe)
}

/// Open an available folder in Finder / Explorer / the file manager.
#[tauri::command]
async fn open_folder(path: String) -> Result<(), String> {
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        return Err(
            "The folder address is incomplete. Choose a folder using the folder picker.".into(),
        );
    }
    let folder = path.clone();
    let problem = in_folder(path.clone(), move || {
        lifeboat_core::output::problem(&folder)
    })
    .await
    .ok_or(NO_ANSWER)?;
    if let Some(problem) = problem {
        return Err(problem);
    }
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(failed)
}

/// The page in an output folder that lists what an Onshape export saved.
fn overview_page(path: &str) -> Option<PathBuf> {
    let folder = PathBuf::from(path);
    if !folder.is_absolute() {
        return None;
    }
    onshape_export::summary_page_in(&folder)
}

#[tauri::command]
async fn has_overview(path: String) -> bool {
    in_folder(PathBuf::from(&path), move || overview_page(&path).is_some()).await == Some(true)
}

#[tauri::command]
async fn open_overview(path: String) -> Result<(), String> {
    let page = in_folder(PathBuf::from(&path), move || overview_page(&path))
        .await
        .ok_or(NO_ANSWER)?
        .ok_or("The overview is not in the folder.")?;
    tauri_plugin_opener::open_path(page, None::<&str>).map_err(failed)
}

/// Open one of Lifeboat's help pages in the default browser. Only these sites.
#[tauri::command]
fn open_link(url: String) -> Result<(), String> {
    const ALLOWED: &[&str] = &[
        "https://github.com/cad-lifeboat/",
        "https://cad.onshape.com/",
        "https://www.google.com/chrome/",
        "https://www.microsoft.com/edge",
    ];
    if !ALLOWED.iter().any(|prefix| url.starts_with(prefix)) {
        return Err("CAD Lifeboat opens only its own help links.".into());
    }
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(failed)
}

#[tauri::command]
fn set_zoom(window: tauri::WebviewWindow, scale: f64) -> Result<(), String> {
    if !scale.is_finite() || !(0.5..=3.0).contains(&scale) {
        return Err("Invalid zoom level.".into());
    }
    window.set_zoom(scale).map_err(failed)
}

/// The window is made hidden, so that nobody looks at an empty one while the page loads.
fn show_window(window: &tauri::WebviewWindow) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = window.show();
        let _ = window.set_focus();
    });
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        // The window opens where and as large as it was left.
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED)
                .build(),
        )
        .manage(AppState::default())
        .manage(onshape::OnshapeState::default())
        .manage(check::CheckState::default())
        .invoke_handler(tauri::generate_handler![
            app_info,
            newer_version,
            set_zoom,
            fusion_status,
            fusion_agent,
            fusion_result,
            fusion_failures,
            fusion_open_output,
            fusion_job_progress,
            fusion_export::fusion_export_start,
            fusion_export::fusion_export_current,
            fusion_export::fusion_export_stop,
            fusion_install,
            choose_folder,
            save_folder_problem,
            default_folder,
            open_folder,
            has_overview,
            open_overview,
            open_link,
            onshape::onshape_history,
            onshape::onshape_available,
            onshape::onshape_start,
            onshape::list::onshape_list_documents,
            onshape::onshape_folders,
            onshape::onshape_unfinished,
            onshape::onshape_forget_unfinished,
            onshape::onshape_stop,
            onshape::onshape_pace,
            onshape::onshape_pause,
            onshape::onshape_show_browser,
            onshape::onshape_forget_sign_in,
            onshape::onshape_sign_in_again,
            check::onshape_check,
            check::onshape_check_stop,
            check::onshape_history_pages,
            backup::backup_status,
            backup::backup_on,
            backup::backup_off,
            backup::backup_now,
            fusion_backup::fusion_backup_status,
            fusion_backup::fusion_backup_on,
            fusion_backup::fusion_backup_off,
            fusion_backup::fusion_backup_answer,
            fusion_backup::fusion_backup_by_itself,
        ])
        .on_page_load(|webview, load| {
            if load.event() == tauri::webview::PageLoadEvent::Finished {
                if let Some(window) = webview.get_webview_window("main") {
                    show_window(&window);
                }
            }
        })
        .setup(|app| {
            // Also when the page never says that it has loaded.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(15));
                if let Some(window) = handle.get_webview_window("main") {
                    show_window(&window);
                }
            });
            onshape::start_job_watcher(app.handle().clone());
            backup::start_timer(app.handle().clone());
            fusion_backup::start_timer(app.handle().clone());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("CAD Lifeboat could not start")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { api, .. } = &event {
                if onshape::request_exit(app) {
                    api.prevent_exit();
                }
            }
            if let tauri::RunEvent::Exit = event {
                onshape::stop_browser(app);
                onshape::remove_agent(app);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_install_folder_is_the_whole_app_and_never_a_whole_disk() {
        let folder = |exe: &str| install_folder(Path::new(exe));
        assert_eq!(
            folder("/Applications/CAD Lifeboat.app/Contents/MacOS/lifeboat"),
            Some(PathBuf::from("/Applications/CAD Lifeboat.app"))
        );
        assert_eq!(
            folder("/opt/CAD Lifeboat/lifeboat"),
            Some(PathBuf::from("/opt/CAD Lifeboat"))
        );
        assert_eq!(folder("/lifeboat"), None);
        #[cfg(windows)]
        {
            assert_eq!(
                folder(r"C:\Users\me\AppData\Local\CAD Lifeboat\lifeboat.exe"),
                Some(PathBuf::from(r"C:\Users\me\AppData\Local\CAD Lifeboat"))
            );
            assert_eq!(folder(r"D:\lifeboat.exe"), None);
        }
    }
}
