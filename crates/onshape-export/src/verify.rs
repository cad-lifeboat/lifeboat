//! Read-only check of an output folder against its saved-progress file.
use super::*;
use std::io::{Read, Seek, SeekFrom};

/// Counts from [`verify`]. A file falls in at most one problem count.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct VerifyReport {
    /// Recorded files examined (each distinct path once).
    pub checked: usize,
    /// Recorded files that are no longer on disk.
    pub missing: usize,
    /// Recorded files whose size differs from the recorded size, or that are no longer files.
    pub changed: usize,
    /// Bundles with a damaged end record or zip directory.
    pub bad_bundles: usize,
    /// STEP files without a valid ISO-10303-21 header and ending.
    pub bad_step: usize,
}
impl VerifyReport {
    /// True when no recorded file has a problem.
    pub fn ok(&self) -> bool {
        self.missing + self.changed + self.bad_bundles + self.bad_step == 0
    }
}

const UNREADABLE: &str =
    "Could not read the saved progress file. Pass --state FILE with the file the export used.";

fn has_extension(path: &Path, wanted: &str) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case(wanted))
}

/// Check the start and end of a STEP file without reading the middle.
fn valid_step(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return false;
    };
    let mut head = Vec::new();
    if file.by_ref().take(256).read_to_end(&mut head).is_err()
        || !head.trim_ascii_start().starts_with(b"ISO-10303-21;")
    {
        return false;
    }
    let mut tail = Vec::new();
    if file.seek(SeekFrom::Start(len.saturating_sub(256))).is_err()
        || file.read_to_end(&mut tail).is_err()
    {
        return false;
    }
    tail.trim_ascii_end().ends_with(b"END-ISO-10303-21;")
}

/// Walk the zip central directory: every entry must be well formed and point at a local header.
fn valid_directory(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return false;
    };
    let mut tail = [0; 22];
    if len < 22 || file.seek(SeekFrom::End(-22)).is_err() || file.read_exact(&mut tail).is_err() {
        return false;
    }
    let count = u16::from_le_bytes([tail[10], tail[11]]) as usize;
    let size = u32::from_le_bytes(tail[12..16].try_into().unwrap()) as u64;
    let start = u32::from_le_bytes(tail[16..20].try_into().unwrap()) as u64;
    if start.checked_add(size) != Some(len - 22) {
        return false;
    }
    let mut central = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_err()
        || file.by_ref().take(size).read_to_end(&mut central).is_err()
        || central.len() as u64 != size
    {
        return false;
    }
    let (mut offset, mut seen) = (0usize, 0usize);
    while offset < central.len() {
        let Some(head) = central.get(offset..offset + 46) else {
            return false;
        };
        if head[..4] != 0x02014b50u32.to_le_bytes() {
            return false;
        }
        let field = |i: usize| u16::from_le_bytes([head[i], head[i + 1]]) as usize;
        let local = u32::from_le_bytes(head[42..46].try_into().unwrap()) as u64;
        offset += 46 + field(28) + field(30) + field(32);
        let mut signature = [0; 4];
        if offset > central.len()
            || local >= start
            || file.seek(SeekFrom::Start(local)).is_err()
            || file.read_exact(&mut signature).is_err()
            || signature != 0x04034b50u32.to_le_bytes()
        {
            return false;
        }
        seen += 1;
    }
    seen == count
}

/// Check every file recorded in `state_file`. Reads only; counts files, never names.
pub fn verify(state_file: &Path) -> Result<VerifyReport, String> {
    // Windows long paths need a full path, so a relative folder is resolved first.
    let state_file = std::path::absolute(state_file).map_err(|_| UNREADABLE.to_owned())?;
    let state_file = output_folder(&state_file)?;
    let bytes = std::fs::read(&state_file).map_err(|_| UNREADABLE.to_owned())?;
    let rows: Vec<Value> = serde_json::from_slice(&bytes).map_err(|_| UNREADABLE.to_owned())?;
    let mut report = VerifyReport::default();
    let mut seen = std::collections::HashSet::new();
    for row in &rows {
        let path = row
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| UNREADABLE.to_owned())?;
        let step = row.get("step_path").and_then(Value::as_str);
        let size = row.get("file_size").and_then(Value::as_u64);
        for (path, size) in [(Some(path), size), (step, None)] {
            let Some(path) = path.map(PathBuf::from) else {
                continue;
            };
            if !seen.insert(path.clone()) {
                continue;
            }
            report.checked += 1;
            let Ok(meta) = std::fs::metadata(&path) else {
                report.missing += 1;
                continue;
            };
            if !meta.is_file() || size.is_some_and(|size| size != meta.len()) {
                report.changed += 1;
            } else if has_extension(&path, "onshape-bundle") {
                if !bundle::valid_tail(&path) || !valid_directory(&path) {
                    report.bad_bundles += 1;
                }
            } else if has_extension(&path, "step") && !valid_step(&path) {
                report.bad_step += 1;
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::tmp_dir;

    fn bundle_bytes() -> Vec<u8> {
        bundle::zip(&[
            ("manifest.json".to_owned(), b"{}".to_vec()),
            ("a/export.step".to_owned(), b"ISO-10303-21;".to_vec()),
        ])
    }
    fn state(dir: &Path, rows: Vec<Value>) -> PathBuf {
        let path = dir.join("state.json");
        std::fs::write(&path, Value::Array(rows).to_string()).unwrap();
        path
    }
    fn row(path: &Path, step: Option<&Path>, size: Option<u64>) -> Value {
        let mut v = json!({"document": "d", "element": "e", "microversion": "m", "path": path});
        if let Some(step) = step {
            v["step_path"] = json!(step);
        }
        if let Some(size) = size {
            v["file_size"] = json!(size);
        }
        v
    }
    const STEP: &[u8] = b"ISO-10303-21;\nHEADER;\nENDSEC;\nEND-ISO-10303-21;\n";

    #[test]
    fn a_clean_folder_passes() {
        let dir = tmp_dir("verify-ok");
        let bundle = dir.join("a.onshape-bundle");
        let bytes = bundle_bytes();
        std::fs::write(&bundle, &bytes).unwrap();
        let step = dir.join("a.step");
        std::fs::write(&step, STEP).unwrap();
        let file = state(
            &dir,
            vec![row(&bundle, Some(&step), Some(bytes.len() as u64))],
        );
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 2,
                ..Default::default()
            }
        );
        assert!(report.ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_kind_of_damage_is_counted_once() {
        let dir = tmp_dir("verify-bad");
        let bytes = bundle_bytes();
        let (gone, resized, cut, bad_dir) = (
            dir.join("gone.onshape-bundle"),
            dir.join("resized.onshape-bundle"),
            dir.join("cut.onshape-bundle"),
            dir.join("dir.onshape-bundle"),
        );
        std::fs::write(&resized, [&bytes[..], &b"x"[..]].concat()).unwrap();
        std::fs::write(&cut, &bytes[..bytes.len() - 5]).unwrap();
        // Same length and a valid end record, but the first local header is overwritten.
        let mut broken = bytes.clone();
        broken[0] ^= 0xff;
        std::fs::write(&bad_dir, &broken).unwrap();
        let (no_header, no_end, gone_step) = (
            dir.join("h.step"),
            dir.join("e.step"),
            dir.join("gone.step"),
        );
        std::fs::write(&no_header, b"hello\nEND-ISO-10303-21;").unwrap();
        std::fs::write(&no_end, b"ISO-10303-21;\nDATA;").unwrap();
        let file = state(
            &dir,
            vec![
                row(&gone, None, None),
                row(&resized, None, Some(bytes.len() as u64)),
                row(&cut, None, None),
                row(&bad_dir, None, Some(bytes.len() as u64)),
                row(&no_header, Some(&no_end), None),
                row(&no_header, Some(&gone_step), None),
            ],
        );
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 7,
                missing: 2,
                changed: 1,
                bad_bundles: 2,
                bad_step: 2
            }
        );
        assert!(!report.ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unreadable_state_is_an_error() {
        let dir = tmp_dir("verify-state");
        assert!(verify(&dir.join("absent.json")).is_err());
        let file = dir.join("state.json");
        std::fs::write(&file, b"[{\"document\":").unwrap();
        assert!(verify(&file).is_err());
        std::fs::write(&file, b"[{\"document\":\"d\"}]").unwrap();
        assert!(verify(&file).is_err());
        std::fs::write(&file, b"[]").unwrap();
        assert_eq!(verify(&file).unwrap(), VerifyReport::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn step_files_allow_surrounding_whitespace_only() {
        let dir = tmp_dir("verify-step");
        let step = dir.join("a.step");
        std::fs::write(&step, b"\n ISO-10303-21;\nEND-ISO-10303-21;\r\n\n").unwrap();
        assert!(valid_step(&step));
        std::fs::write(&step, b"").unwrap();
        assert!(!valid_step(&step));
        std::fs::write(&step, b"ISO-10303-21;\nEND-ISO-10303-21; junk").unwrap();
        assert!(!valid_step(&step));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
