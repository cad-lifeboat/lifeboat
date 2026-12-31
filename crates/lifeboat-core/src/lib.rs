//! Lifeboat's work without a window. The app (`app/`) shows it; tests drive it directly.

pub mod fusion;
pub mod fusion_backup;
pub mod fusion_export;
pub mod fusion_failures;
pub mod fusion_progress;
pub mod jobs;
pub mod output;
pub mod schedule;
pub mod update;
pub mod version;

pub use output::{require_backup_folder, require_output_folder};
