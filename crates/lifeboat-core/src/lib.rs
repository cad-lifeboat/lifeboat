//! Lifeboat's work without a window. The app (`app/`) shows it; tests drive it directly.

pub mod fusion;
pub mod fusion_backup;
pub mod fusion_export;
pub mod fusion_failures;
pub mod fusion_progress;
pub mod jobs;
pub mod schedule;
pub mod version;

/// A remembered output must still exist: recreating it could write onto a mount point
/// after its removable drive was disconnected. Folder creation belongs in the picker.
pub fn require_output_folder(path: &std::path::Path) -> Result<(), String> {
    if !path.is_absolute() || !path.is_dir() {
        return Err("The output folder is no longer available. Reconnect the drive or choose an existing folder.".into());
    }
    Ok(())
}

#[cfg(test)]
mod output_tests {
    #[test]
    fn unavailable_outputs_are_never_created() {
        let root = tempfile::tempdir().unwrap();
        assert!(super::require_output_folder(root.path()).is_ok());
        let missing = root.path().join("unplugged").join("export");
        assert!(super::require_output_folder(&missing).is_err());
        assert!(!missing.parent().unwrap().exists());
        assert!(super::require_output_folder(std::path::Path::new("relative")).is_err());
        let file = root.path().join("file");
        std::fs::write(&file, b"").unwrap();
        assert!(super::require_output_folder(&file).is_err());
    }
}
