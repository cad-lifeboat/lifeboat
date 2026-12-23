//! Checks of saved files against the saved-progress file: of a whole folder, which only reads, and
//! of the tabs of one export at its end.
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
    /// Drawing PDFs without a valid %PDF- header and %%EOF ending.
    pub bad_pdf: usize,
    /// An interrupted rename left a valid plan beside the state file. Running the export again
    /// finishes it. Files it moves are looked up at their old or new path.
    pub rename_pending: bool,
}
impl VerifyReport {
    /// True when no recorded file has a problem.
    pub fn ok(&self) -> bool {
        self.missing + self.changed + self.bad_bundles + self.bad_step + self.bad_pdf == 0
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
    drawing::ends(&mut file, 256).is_ok_and(|(head, tail)| {
        head.trim_ascii_start().starts_with(b"ISO-10303-21;")
            && tail.trim_ascii_end().ends_with(b"END-ISO-10303-21;")
    })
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

/// Read the rename plan beside the state file without changing it. A missing or damaged plan
/// gives `None`.
fn pending_rename(state_file: &Path) -> Option<resume::Rename> {
    let bytes = std::fs::read(resume::journal(state_file)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Where a recorded file is now: its recorded path, or the other end of a pending move.
fn locate(path: PathBuf, plan: Option<&resume::Rename>) -> PathBuf {
    if std::fs::metadata(&path).is_ok() {
        return path;
    }
    plan.and_then(|plan| {
        plan.moves.iter().find_map(|(old, new)| {
            let other = if *old == path {
                new
            } else if *new == path {
                old
            } else {
                return None;
            };
            std::fs::metadata(other).is_ok().then(|| other.clone())
        })
    })
    .unwrap_or(path)
}

/// What is wrong with one saved file.
enum Problem {
    Missing,
    Changed,
    Bundle,
    Step,
    Pdf,
}

/// Look at one saved file: whether it is there, then its recorded size, then how its format begins
/// and ends. Nothing but the zip directory is held in memory.
fn problem(path: &Path, size: Option<u64>, uploaded: bool) -> Option<Problem> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Some(Problem::Missing);
    };
    if !meta.is_file() || size.is_some_and(|size| size != meta.len()) {
        Some(Problem::Changed)
    } else if uploaded {
        // The person's own file: only its presence and size can be checked.
        None
    } else if has_extension(path, "onshape-bundle") {
        (!bundle::valid_tail(path) || !valid_directory(path)).then_some(Problem::Bundle)
    } else if has_extension(path, "step") {
        (!valid_step(path)).then_some(Problem::Step)
    } else if has_extension(path, "pdf") {
        let valid = std::fs::File::open(path).is_ok_and(|mut file| drawing::valid_pdf(&mut file));
        (!valid).then_some(Problem::Pdf)
    } else {
        None
    }
}

/// The files of one saved tab, looked at when its export ends.
#[derive(Default)]
pub(crate) struct TabCheck {
    /// Files looked at.
    pub files: usize,
    /// Files that are missing or damaged.
    pub not_right: usize,
    /// STEP files written again from their bundle, without asking Onshape.
    pub restored: Vec<PathBuf>,
    /// The records to take out of the saved progress: a file of theirs is not right. No file is
    /// removed.
    pub take_out: Vec<PathBuf>,
    /// One of those files is missing.
    pub missing: bool,
    /// A record with all its files right is left.
    pub right: bool,
}

/// Check the files of one tab at one revision: host, document, tab, and revision.
pub(crate) fn check_tab(
    state: &mut resume::State,
    [host, document, element, mid]: [&str; 4],
    save_step: bool,
) -> Result<TabCheck, String> {
    let mut tab = TabCheck::default();
    for index in state.indices(host, document, element, mid) {
        let size = state.size_at(index);
        let record = state.record_mut(index);
        let found = problem(&record.path, size, record.uploaded);
        tab.files += 1;
        let mut wrong = usize::from(found.is_some());
        let mut missing = matches!(found, Some(Problem::Missing));
        let step = record
            .step_path
            .clone()
            .filter(|step| save_step && !record.uploaded && *step != record.path);
        if let Some(step) = step {
            tab.files += 1;
            match problem(&step, None, false) {
                None => {}
                Some(Problem::Missing) if found.is_none() => {
                    // The bundle holds a copy.
                    tab.not_right += 1;
                    match resume::restore_step(record)? {
                        Some(path) if problem(&path, None, false).is_none() => {
                            tab.restored.push(path);
                        }
                        _ => {
                            tab.missing = true;
                            tab.take_out.push(record.path.clone());
                            continue;
                        }
                    }
                }
                Some(found) => {
                    wrong += 1;
                    missing |= matches!(found, Problem::Missing);
                }
            }
        }
        tab.not_right += wrong;
        if wrong == 0 {
            tab.right = true;
        } else {
            tab.missing |= missing;
            tab.take_out.push(record.path.clone());
        }
    }
    Ok(tab)
}

/// Check every file recorded in `state_file`. Reads only; counts files, never names.
pub fn verify(state_file: &Path) -> Result<VerifyReport, String> {
    // Windows long paths need a full path, so a relative folder is resolved first.
    let state_file = std::path::absolute(state_file).map_err(|_| UNREADABLE.to_owned())?;
    let state_file = output_folder(&state_file)?;
    let bytes = std::fs::read(&state_file).map_err(|_| UNREADABLE.to_owned())?;
    let rows: Vec<Value> = serde_json::from_slice(&bytes).map_err(|_| UNREADABLE.to_owned())?;
    let plan = pending_rename(&state_file);
    let mut report = VerifyReport {
        rename_pending: plan.is_some(),
        ..Default::default()
    };
    let mut seen = std::collections::HashSet::new();
    for row in &rows {
        let path = row
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| UNREADABLE.to_owned())?;
        let step = row.get("step_path").and_then(Value::as_str);
        let size = row.get("file_size").and_then(Value::as_u64);
        let uploaded = row.get("uploaded").and_then(Value::as_bool) == Some(true);
        for (path, size) in [(Some(path), size), (step, None)] {
            let Some(path) = path.map(PathBuf::from) else {
                continue;
            };
            if !seen.insert(path.clone()) {
                continue;
            }
            report.checked += 1;
            let path = locate(path, plan.as_ref());
            match problem(&path, size, uploaded) {
                None => {}
                Some(Problem::Missing) => report.missing += 1,
                Some(Problem::Changed) => report.changed += 1,
                Some(Problem::Bundle) => report.bad_bundles += 1,
                Some(Problem::Step) => report.bad_step += 1,
                Some(Problem::Pdf) => report.bad_pdf += 1,
            }
        }
    }
    // Files of named versions are listed beside the progress file, not in it.
    for (path, size, uploaded) in named_versions::listed_files(&state_file) {
        if !seen.insert(path.clone()) {
            continue;
        }
        report.checked += 1;
        match problem(&path, Some(size), uploaded) {
            None => {}
            Some(Problem::Missing) => report.missing += 1,
            Some(Problem::Changed) => report.changed += 1,
            Some(Problem::Bundle) => report.bad_bundles += 1,
            Some(Problem::Step) => report.bad_step += 1,
            Some(Problem::Pdf) => report.bad_pdf += 1,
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
                bad_step: 2,
                ..Default::default()
            }
        );
        assert!(!report.ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn drawing_pdfs_are_checked_at_both_ends() {
        let dir = tmp_dir("verify-pdf");
        let cases: [(&str, &[u8], usize); 5] = [
            ("good.pdf", b"%PDF-1.7\nbody\n%%EOF", 0),
            ("space.pdf", b"%PDF-1.7\nbody\n%%EOF\r\n \n", 0),
            ("cut.pdf", b"%PDF-1.7\nbody", 1),
            ("junk.pdf", b"%PDF-1.7\n%%EOF junk", 1),
            ("html.pdf", b"<html>%PDF-1.7\n%%EOF", 1),
        ];
        for (name, bytes, bad_pdf) in cases {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            let file = state(&dir, vec![row(&path, None, Some(bytes.len() as u64))]);
            let report = verify(&file).unwrap();
            assert_eq!(
                report,
                VerifyReport {
                    checked: 1,
                    bad_pdf,
                    ..Default::default()
                },
                "{name}"
            );
            assert_eq!(report.ok(), bad_pdf == 0);
        }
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

    /// Every file in the folder with its bytes, to prove verify changed nothing.
    fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut all: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    std::fs::read(e.path()).unwrap(),
                )
            })
            .collect();
        all.sort();
        all
    }
    /// A saved pair named `old`, a state file recording it, and a plan moving it to `new`.
    /// `moved` says how many of the two moves already happened.
    fn pending(name: &str, moved: usize, plan: Option<&[u8]>) -> (PathBuf, PathBuf) {
        let dir = tmp_dir(name);
        let bytes = bundle_bytes();
        let pair = |stem: &str| {
            (
                dir.join(format!("{stem}.onshape-bundle")),
                dir.join(format!("{stem}.step")),
            )
        };
        let (old, old_step) = pair("old");
        let (new, new_step) = pair("new");
        std::fs::write(&old, &bytes).unwrap();
        std::fs::write(&old_step, STEP).unwrap();
        let file = state(
            &dir,
            vec![row(&old, Some(&old_step), Some(bytes.len() as u64))],
        );
        let moves = [(&old, &new), (&old_step, &new_step)];
        for (from, to) in moves.iter().take(moved) {
            std::fs::rename(from, to).unwrap();
        }
        let plan = match plan {
            Some(raw) => raw.to_vec(),
            None => json!({"moves": moves, "state": []})
                .to_string()
                .into_bytes(),
        };
        std::fs::write(resume::journal(&file), plan).unwrap();
        (dir, file)
    }

    #[test]
    fn pending_rename_before_the_first_move() {
        let (dir, file) = pending("verify-rename-0", 0, None);
        let before = snapshot(&dir);
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 2,
                rename_pending: true,
                ..Default::default()
            }
        );
        assert_eq!(snapshot(&dir), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pending_rename_between_the_two_moves() {
        let (dir, file) = pending("verify-rename-1", 1, None);
        let before = snapshot(&dir);
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 2,
                rename_pending: true,
                ..Default::default()
            }
        );
        assert_eq!(snapshot(&dir), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pending_rename_after_both_moves() {
        let (dir, file) = pending("verify-rename-2", 2, None);
        let before = snapshot(&dir);
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 2,
                rename_pending: true,
                ..Default::default()
            }
        );
        assert!(report.ok());
        assert_eq!(snapshot(&dir), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_rename_plan_is_ignored() {
        let (dir, file) = pending("verify-rename-bad", 2, Some(b"{\"moves\": [[\"a\""));
        let before = snapshot(&dir);
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 2,
                missing: 2,
                ..Default::default()
            }
        );
        assert_eq!(snapshot(&dir), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn no_rename_plan_leaves_moved_files_missing() {
        let (dir, file) = pending("verify-rename-none", 2, None);
        std::fs::remove_file(resume::journal(&file)).unwrap();
        let before = snapshot(&dir);
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 2,
                missing: 2,
                ..Default::default()
            }
        );
        assert!(!report.rename_pending);
        assert_eq!(snapshot(&dir), before);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
