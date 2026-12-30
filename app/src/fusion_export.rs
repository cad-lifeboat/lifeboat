//! The window's Start and Stop for a Fusion export (lifeboat-core's fusion_export.rs).

use lifeboat_core::{fusion, fusion_export};
use std::path::PathBuf;
use tauri::AppHandle;

#[tauri::command]
pub async fn fusion_export_start(app: AppHandle, output_dir: String) -> Result<(), String> {
    let folder = PathBuf::from(output_dir);
    if folder.is_absolute() {
        let look = folder.clone();
        let own = super::own_folders(&app);
        super::in_folder(folder.clone(), move || {
            lifeboat_core::output::refuse_own_folder(&look, &own)?;
            lifeboat_core::require_output_folder(&look)
        })
        .await
        .ok_or(super::NO_ANSWER)??;
    }
    let installed = fusion::addins_dir()
        .and_then(|addins| fusion::installed(&addins))
        .and_then(|installed| installed.version);
    fusion_export::start(&super::home()?, installed.as_deref(), &folder)
}

#[tauri::command]
pub fn fusion_export_current() -> Result<Option<fusion_export::Current>, String> {
    Ok(fusion_export::current(&super::home()?))
}

#[tauri::command]
pub fn fusion_export_stop() -> Result<fusion_export::Stopped, String> {
    fusion_export::stop(&super::home()?)
}
