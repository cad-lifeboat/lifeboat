//! What a finished Fusion export could not save: the `failed` entries of the `manifest.json`
//! beside its result (the add-in's docs/manifest-schema.md). The names stay on this computer.

use crate::fusion::JobResult;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::Read;

/// A list larger than this is not read; the report in the folder still has everything.
const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;
/// The window shows at most this many.
const MAX_ITEMS: usize = 500;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Failure {
    pub name: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Failures {
    /// The job's end time, so that the window knows which export this belongs to.
    pub finished: Option<String>,
    pub total: usize,
    pub items: Vec<Failure>,
}

#[derive(Deserialize)]
struct Manifest {
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(default)]
    status: Value,
    #[serde(default)]
    name: Value,
    #[serde(default)]
    error: Value,
}

/// None when there is no list to read.
pub fn read(result: &JobResult) -> Option<Failures> {
    let path = result.result_path.as_ref().filter(|p| p.is_absolute())?;
    let manifest = path.parent()?.join("manifest.json");
    // A link could point anywhere.
    if !fs::symlink_metadata(&manifest).ok()?.file_type().is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(&manifest)
        .ok()?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return None;
    }
    let manifest: Manifest = serde_json::from_slice(&bytes).ok()?;
    let short = |text: &str| text.chars().take(300).collect::<String>();
    let mut total = 0;
    let mut items = Vec::new();
    for entry in manifest.entries {
        if entry.status != "failed" {
            continue;
        }
        total += 1;
        if items.len() < MAX_ITEMS {
            items.push(Failure {
                name: short(entry.name.as_str().unwrap_or("An item without a name")),
                reason: entry.error.as_str().map(short),
            });
        }
    }
    Some(Failures {
        finished: result.finished.clone(),
        total,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(folder: &std::path::Path) -> JobResult {
        let mut result: JobResult =
            serde_json::from_value(serde_json::json!({"finished": "2026-11-23T09:36:12Z"}))
                .unwrap();
        result.result_path = Some(folder.join("autorun-result.json"));
        result
    }

    #[test]
    fn only_failed_entries_are_listed_and_a_missing_or_broken_list_is_none() {
        let folder = std::env::temp_dir().join(format!("lb-failures-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(read(&result(&folder)), None);
        fs::write(folder.join("manifest.json"), "{").unwrap();
        assert_eq!(read(&result(&folder)), None);
        fs::write(
            folder.join("manifest.json"),
            r#"{"entries":[{"status":"done","name":"A"},
                {"status":"failed","name":"B","error":"No solid","extra":1},
                {"status":"failed","name":7,"error":null},{"status":"skipped"}]}"#,
        )
        .unwrap();
        let failures = read(&result(&folder)).unwrap();
        assert_eq!(failures.total, 2);
        assert_eq!(failures.finished.as_deref(), Some("2026-11-23T09:36:12Z"));
        assert_eq!(
            failures.items[0],
            Failure {
                name: "B".into(),
                reason: Some("No solid".into())
            }
        );
        assert_eq!(failures.items[1].name, "An item without a name");
        fs::remove_dir_all(&folder).unwrap();
    }
}
