//! The window's Start and Stop for a Fusion export (lifeboat-core's fusion_export.rs).

use lifeboat_core::{fusion, fusion_export};
use std::path::PathBuf;

#[tauri::command]
pub fn fusion_export_start(output_dir: String) -> Result<(), String> {
    let installed = fusion::addins_dir()
        .and_then(|addins| fusion::installed(&addins))
        .and_then(|installed| installed.version);
    fusion_export::start(
        &super::home()?,
        installed.as_deref(),
        &PathBuf::from(output_dir),
    )
}

#[tauri::command]
pub fn fusion_export_current() -> Result<Option<fusion_export::Current>, String> {
    Ok(fusion_export::current(&super::home()?))
}

#[tauri::command]
pub fn fusion_export_stop() -> Result<fusion_export::Stopped, String> {
    fusion_export::stop(&super::home()?)
}
