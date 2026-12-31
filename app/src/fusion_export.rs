//! The window's Start and Stop for a Fusion export (lifeboat-core's fusion_export.rs).

use crate::fusion_backup;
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
    // The timer of the backup can be waiting for its folder, so not on the window's thread.
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let id = fusion_export::start(&super::home()?, installed_version().as_deref(), &folder)?;
        fusion_backup::started(&app, &id, &folder);
        Ok(())
    })
    .await
    .map_err(super::failed)?
}

/// The version of the add-in in Fusion's folder.
pub fn installed_version() -> Option<String> {
    fusion::installed(&fusion::addins_dir()?)?.version
}

#[tauri::command]
pub fn fusion_export_current() -> Result<Option<fusion_export::Current>, String> {
    Ok(fusion_export::current(&super::home()?))
}

#[tauri::command]
pub fn fusion_export_stop() -> Result<fusion_export::Stopped, String> {
    fusion_export::stop(&super::home()?)
}
