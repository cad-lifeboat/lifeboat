//! Up to version 0.2.0 the last snapshot of a history was asked for with the rollback bar -1. That
//! is where the person left the end mark, not the end: with the mark up, the steps after it are in
//! no snapshot. A design that does not change is never saved again, so each of these files is
//! looked at once. One that is short gets the right snapshot, with one request, where it is.
//!
//! Up to version 0.2.2 a history with the mark up could also have no snapshot after its last step,
//! when that step asked for none (such as an extrude that adds to a part). The finished shape is
//! then in no file, so that snapshot is added in the same way.
use super::*;

/// What a saved history says about its last snapshot. Nothing is asked of Onshape for this.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Look {
    /// It holds every step, or there is none. With the end mark, when that is before the end.
    Whole(Option<[usize; 2]>),
    /// It ends at the mark, the file does not say where it ends, or the mark is up and there is no
    /// snapshot after the last step.
    Short(Short),
    /// The file cannot be read.
    Damaged,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Short {
    pub steps: usize,
    pub end_mark: Option<[usize; 2]>,
    /// There is no snapshot after the last step, so it is added and not replaced.
    pub missing: bool,
}

/// Whether this is a saved history: only those have snapshots.
pub(crate) fn is_history(record: &resume::Record) -> bool {
    !record.uploaded
        && record
            .path
            .extension()
            .is_some_and(|e| e == "onshape-bundle")
}

/// Whether the file is from a version that asks for the end itself: 0.2.1 or later.
fn asks_for_the_end(manifest: &Value) -> bool {
    let fetcher = manifest["fetcher"].as_str().unwrap_or("");
    let Some(version) = fetcher.strip_prefix("onshape-export ") else {
        return false;
    };
    let release = version.split(['-', '+']).next().unwrap_or("");
    let numbers: Option<Vec<u64>> = release.split('.').map(|n| n.parse().ok()).collect();
    numbers.is_some_and(|numbers| numbers.len() == 3 && numbers >= vec![0, 2, 1])
}

/// An error is one of the disk.
pub(crate) fn look(path: &Path) -> Result<Look, String> {
    match look_in(path) {
        Ok(look) => Ok(look),
        Err(bundle::MemberError::Damaged) => Ok(Look::Damaged),
        Err(bundle::MemberError::Io(error)) => Err(bundle::save_error(error)),
    }
}

fn look_in(path: &Path) -> Result<Look, bundle::MemberError> {
    let damaged = || bundle::MemberError::Damaged;
    let json = |name: &str| -> Result<Option<Value>, bundle::MemberError> {
        bundle::read_member_checked(path, name)?
            .map(|bytes| serde_json::from_slice(&bytes).map_err(|_| damaged()))
            .transpose()
    };
    let manifest = json("manifest.json")?.ok_or_else(damaged)?;
    let marked = resume::end_mark_in(&manifest);
    let right = manifest["repaired_by"].is_string() || asks_for_the_end(&manifest);
    if marked.is_none() && right {
        return Ok(Look::Whole(None));
    }
    let element = manifest["root_element"].as_str().ok_or_else(damaged)?;
    let index = format!("partstudios/{element}/bodydetails/index.json");
    let has_snapshot = |snapshots: &Option<Value>, steps: usize| {
        let all = snapshots.as_ref().and_then(Value::as_array);
        all.is_some_and(|all| all.iter().any(|at| at.as_u64() == Some(steps as u64)))
    };
    // The snapshot can only be added to a list of them that the manifest knows.
    let missing = |snapshots: &Option<Value>, end_mark: [usize; 2]| {
        let listed = snapshots.as_ref().is_some_and(Value::is_array);
        if !listed || !manifest["file_sources"][&index].is_object() {
            return Err(damaged());
        }
        Ok(Look::Short(Short {
            steps: end_mark[1],
            end_mark: Some(end_mark),
            missing: true,
        }))
    };
    // Only a file whose last snapshot is right, or that has none, names the mark.
    if let Some(mark) = marked {
        let snapshots = json(&index)?;
        return if has_snapshot(&snapshots, mark[1]) {
            Ok(Look::Whole(marked))
        } else {
            missing(&snapshots, mark)
        };
    }
    let Some(list) = json(&format!("partstudios/{element}/features.json"))? else {
        return Ok(Look::Whole(None));
    };
    let steps = list["features"].as_array().ok_or_else(damaged)?.len();
    let bar = list["rollbackIndex"].as_u64();
    let end_mark = history_savings::end_mark(bar, steps);
    let snapshots = json(&index)?;
    let has_last = has_snapshot(&snapshots, steps);
    if let Some(mark) = end_mark.filter(|_| !has_last) {
        return missing(&snapshots, mark);
    }
    if !has_last || (bar.is_some() && end_mark.is_none()) {
        return Ok(Look::Whole(end_mark));
    }
    // Without this entry the snapshot cannot be replaced.
    let last = format!("partstudios/{element}/bodydetails/{steps}.json");
    if !manifest["file_sources"][&last].is_object() {
        return Err(damaged());
    }
    Ok(Look::Short(Short {
        steps,
        end_mark,
        missing: false,
    }))
}

/// Asks for the last snapshot at the end of the history and puts it in the place of the short one,
/// or where it is missing. Everything else in the file stays as it is. `answer` keeps what Onshape
/// sent for another try after a disk was away. False when the file is damaged: then its tab is
/// saved anew.
pub(crate) fn repair(
    f: &mut Fetcher<'_>,
    link: &Link,
    mid: &str,
    record: (&str, &Path),
    short: Short,
    answer: &mut Option<String>,
) -> Result<bool, String> {
    let (eid, path) = record;
    let did = &link.document_id;
    let query = history_savings::bodydetails_query(&history_savings::rollback_bar(
        short.steps,
        short.steps,
    ));
    let address = format!("/partstudios/d/{did}/m/{mid}/e/{eid}/bodydetails");
    let text = match answer {
        Some(text) => text.clone(),
        None => {
            let text = f.text("GET", &address, &query, None)?;
            if !serde_json::from_str::<Value>(&text).is_ok_and(|v| v["bodies"].is_array()) {
                return Err("Onshape sent a snapshot this app cannot read. Update CAD Lifeboat and try again.".into());
            }
            answer.insert(text).clone()
        }
    };
    // What a fresh save writes about it.
    let source = json!({"microversion": mid, "path_kind": "m", "source": address});
    match put(f, path, eid, short, text.into_bytes(), source) {
        Ok(()) => Ok(true),
        Err(bundle::MemberError::Damaged) => Ok(false),
        Err(bundle::MemberError::Io(error)) => {
            f.check()?;
            Err(bundle::save_error(error))
        }
    }
}

fn put(
    f: &mut Fetcher<'_>,
    path: &Path,
    eid: &str,
    short: Short,
    snapshot: Vec<u8>,
    source: Value,
) -> Result<(), bundle::MemberError> {
    let damaged = || bundle::MemberError::Damaged;
    let name = format!("partstudios/{eid}/bodydetails/{}.json", short.steps);
    let bytes = bundle::read_member_checked(path, "manifest.json")?.ok_or_else(damaged)?;
    let mut manifest: Value = serde_json::from_slice(&bytes).map_err(|_| damaged())?;
    let sources = manifest
        .get_mut("file_sources")
        .and_then(Value::as_object_mut)
        .ok_or_else(damaged)?;
    if short.missing {
        sources.insert(name.clone(), source);
    }
    let mut describe = |name: &str, bytes: &[u8]| {
        let source = sources.get_mut(name).and_then(Value::as_object_mut);
        let source = source.ok_or_else(damaged)?;
        source.insert("size".into(), json!(bytes.len()));
        source.insert("crc32".into(), json!(bundle::crc32(bytes)));
        Ok::<_, bundle::MemberError>(())
    };
    let index_name = format!("partstudios/{eid}/bodydetails/index.json");
    let mut index = None;
    if short.missing {
        let bytes = bundle::read_member_checked(path, &index_name)?.ok_or_else(damaged)?;
        let mut indices: Vec<usize> = serde_json::from_slice(&bytes).map_err(|_| damaged())?;
        // It is after the last step, so it is the last one.
        indices.push(short.steps);
        let bytes = serde_json::to_vec(&indices).map_err(|_| damaged())?;
        describe(&index_name, &bytes)?;
        index = Some(bytes);
    }
    describe(&name, &snapshot)?;
    if let Some([step, steps]) = short.end_mark {
        let tab = manifest["elements"].get_mut(0).ok_or_else(damaged)?;
        tab["end_mark"] = json!({"after_step": step, "steps": steps});
    }
    manifest["repaired_by"] = json!(format!("onshape-export {}", env!("CARGO_PKG_VERSION")));
    let mut replaced = vec![(
        "manifest.json".to_owned(),
        serde_json::to_vec_pretty(&manifest).map_err(|_| damaged())?,
    )];
    let added = match index {
        Some(index) => {
            replaced.push((index_name.clone(), index));
            Some((index_name.as_str(), name.as_str(), snapshot.as_slice()))
        }
        None => {
            replaced.push((name.clone(), snapshot.clone()));
            None
        }
    };
    let mut pending = PendingFile::new(path)?;
    bundle::rewrite(path, &replaced, added, pending.file(), &|| {
        f.check().map_err(std::io::Error::other)
    })?;
    // The old file goes only when the new one is right, byte for byte.
    let whole = f.members_match(&pending.path);
    if !whole.map_err(std::io::Error::other)? {
        return Err(damaged());
    }
    f.replace(pending, path)?;
    Ok(())
}
