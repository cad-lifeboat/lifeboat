//! An export into a backup folder that was moved or copied. The lists beside the progress file
//! name the files where they were first saved. They are made to name the files in this folder, by
//! the rules of the folder check, so that nothing is fetched again and nothing in the first folder
//! is read, renamed, or written.
use super::*;
use std::collections::HashMap;

/// Whether a recorded path names a file in `folder` or below it.
fn inside(path: &Path, folder: &Path) -> bool {
    if below_folder(path, folder).is_some_and(|name| name.split('/').all(|part| part != "..")) {
        return true;
    }
    // The same folder written in another way: other case, or through a link to it.
    let parent = path.parent().map(std::fs::canonicalize);
    matches!(
        (parent, std::fs::canonicalize(folder)),
        (Some(Ok(parent)), Ok(folder)) if parent.starts_with(&folder)
    )
}

/// Whether there is something at `path` that links put outside `folder`.
pub(crate) fn leads_outside(path: &Path, folder: &Path) -> bool {
    matches!(
        (std::fs::canonicalize(path), std::fs::canonicalize(folder)),
        (Ok(path), Ok(folder)) if !path.starts_with(&folder)
    )
}

/// Whether the progress file is in the output folder itself, and so moves with it.
fn goes_with(folder: &Path, state_file: &Path) -> bool {
    state_file
        .parent()
        .is_some_and(|parent| verify::same_folder(parent, folder))
}

fn beside(state_file: &Path, suffix: &str) -> PathBuf {
    let mut name = state_file.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn read(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Note the files of these rows of a progress file, with the key of the document of each.
fn note_rows(rows: &Value, found: &mut HashMap<String, String>) {
    for row in rows.as_array().into_iter().flatten() {
        let host = row["host"].as_str().unwrap_or("cad.onshape.com");
        let key = folders::document_key(host, row["document"].as_str().unwrap_or(""));
        for name in ["path", "step_path"] {
            if let Some(path) = row[name].as_str() {
                found.insert(path.to_owned(), key.clone());
            }
        }
    }
}

/// Put the new path where a list has the old one.
fn replace(value: &mut Value, paths: &HashMap<String, String>) -> bool {
    match value {
        Value::String(text) => match paths.get(text.as_str()) {
            Some(new) => {
                text.clone_from(new);
                true
            }
            None => false,
        },
        Value::Array(values) => values
            .iter_mut()
            .fold(false, |any, value| replace(value, paths) | any),
        Value::Object(values) => values
            .values_mut()
            .fold(false, |any, value| replace(value, paths) | any),
        _ => false,
    }
}

/// Before the lists are loaded: when the progress file is in `folder` and a list names a file
/// outside of it, the list is made to name that file in `folder` (there or not). A list
/// that cannot be read stays as it is. True when a list was changed.
pub(crate) fn follow(folder: &Path, state_file: &Path) -> Result<bool, String> {
    if !goes_with(folder, state_file) {
        return Ok(false);
    }
    let journal = resume::journal(state_file);
    // Every file that a list names, with the key of its document.
    let mut found = HashMap::new();
    if let Some(rows) = read(state_file) {
        note_rows(&rows, &mut found);
    }
    if let Some(plan) = read(&journal) {
        note_rows(&plan["state"], &mut found);
        for names in plan["moves"].as_array().into_iter().flatten() {
            let (Some(old), Some(new)) = (names[0].as_str(), names[1].as_str()) else {
                continue;
            };
            let key = found.get(old).or_else(|| found.get(new)).cloned();
            for name in [old, new] {
                found
                    .entry(name.to_owned())
                    .or_insert_with(|| key.clone().unwrap_or_default());
            }
        }
    }
    let text = |path: &Path| path.to_str().map(str::to_owned);
    for shape in resume::Shapes::load(Some(state_file)).rows() {
        let key = folders::document_key(&shape.host, &shape.document);
        if let Some(path) = shape.step.as_ref().and_then(|step| text(&step.path)) {
            found.insert(path, key);
        }
    }
    // Also the files of the current state that the list of versions names.
    let versions = read(&named_versions::list_file(state_file)).unwrap_or_default();
    for row in versions.as_array().into_iter().flatten() {
        let host = row["host"].as_str().unwrap_or("cad.onshape.com");
        let key = folders::document_key(host, row["document"].as_str().unwrap_or(""));
        for tab in row["tabs"].as_array().into_iter().flatten() {
            if let Some(path) = tab["file"].as_str() {
                found.insert(path.to_owned(), key.clone());
            }
        }
    }
    for file in verify::side_files(state_file) {
        let key = folders::document_key(&file.host, &file.document);
        if let Some(path) = text(&file.path) {
            found.insert(path, key);
        }
    }

    let sorted = folders::document_folders_in(folder, state_file);
    let mut paths = HashMap::new();
    for (old, key) in found {
        let recorded = Path::new(&old);
        if inside(recorded, folder) {
            continue;
        }
        let own = sorted.get(&key).map(String::as_str);
        let (inner, _) = verify::below(recorded, folder, own);
        let mut new = verify::place(recorded, folder, &inner, None);
        if leads_outside(&new, folder) {
            // A name with nothing at it: the file counts as missing and is saved again.
            new = folder
                .join(".not-in-this-folder")
                .join(verify::recorded_name(recorded));
        }
        let new = new
            .to_str()
            .ok_or("The name of the output folder cannot be written to the list of saved files.")?;
        paths.insert(old, new.to_owned());
    }
    if paths.is_empty() {
        return Ok(false);
    }

    let mut changed = false;
    if let Some(mut plan) = read(&journal) {
        if replace(&mut plan, &paths) {
            // A move of a file that is not in this folder cannot be finished here. Its tab is
            // saved again.
            if let Some(moves) = plan["moves"].as_array_mut() {
                moves.retain(|names| {
                    (0..2).any(|end| {
                        names[end]
                            .as_str()
                            .is_some_and(|name| Path::new(name).is_file())
                    })
                });
            }
            resume::store(Some(&journal), &plan)?;
            changed = true;
        }
    }
    let lists = [".shapes", ".definitions", ".drawings", ".versions"]
        .map(|suffix| beside(state_file, suffix));
    for list in std::iter::once(state_file.to_path_buf()).chain(lists) {
        if let Some(mut value) = read(&list) {
            if replace(&mut value, &paths) {
                resume::store(Some(&list), &value)?;
                changed = true;
            }
        }
    }
    Ok(changed)
}

/// For a progress file that is in `folder` and too damaged for [`follow`]: the records that were
/// read from it and name files elsewhere are not used.
pub(crate) fn leave_outside(state: &mut resume::State, folder: &Path, state_file: &Path) {
    if !goes_with(folder, state_file) {
        return;
    }
    let outside = state
        .iter()
        .filter(|record| !inside(&record.path, folder))
        .map(|record| record.path.clone())
        .collect();
    state.take_out(&outside);
}
