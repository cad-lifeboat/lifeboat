//! The window's Start and Stop for a Fusion export (lifeboat-core's fusion_export.rs).

use crate::fusion_backup;
use lifeboat_core::{fusion, fusion_export};
use std::path::PathBuf;
use tauri::AppHandle;

#[tauri::command]
pub fn fusion_export_start(app: AppHandle, output_dir: String) -> Result<(), String> {
    let folder = PathBuf::from(output_dir);
    let id = fusion_export::start(&super::home()?, installed_version().as_deref(), &folder)?;
    fusion_backup::started(&app, &id, &folder);
    Ok(())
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
