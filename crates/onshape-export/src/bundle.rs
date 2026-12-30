use super::*;
fn needs_topology(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().any(needs_topology),
        Value::Object(m) => {
            let t = m.get("btType").and_then(Value::as_str).unwrap_or("");
            (t.contains("Query") && !t.contains("Parameter") && !t.contains("Sketch"))
                || m.values().any(needs_topology)
        }
        _ => false,
    }
}

// Extended paths keep the selected folder's trailing dots and spaces literal.
#[cfg(any(windows, test))]
pub(crate) fn windows_output_path(path: &str) -> Result<String, String> {
    let path = path.replace('/', "\\");
    if path.starts_with(r"\\?\") {
        return Ok(path);
    }
    if let Some(rest) = path.strip_prefix(r"\\") {
        if rest.split('\\').take(2).count() == 2 && !rest.split('\\').take(2).any(str::is_empty) {
            return Ok(format!(r"\\?\UNC\{rest}"));
        }
    } else if path.as_bytes().get(1) == Some(&b':')
        && path.as_bytes().get(2) == Some(&b'\\')
        && path.as_bytes()[0].is_ascii_alphabetic()
    {
        return Ok(format!(r"\\?\{path}"));
    }
    Err("Choose an absolute drive or shared folder path.".into())
}

#[cfg(test)]
pub(crate) fn output_collision<'a>(stem: &str, names: impl Iterator<Item = &'a str>) -> bool {
    let bundle = name_key::key(&format!("{stem}.onshape-bundle"));
    let step = name_key::key(&format!("{stem}.step"));
    names.map(name_key::key).any(|n| n == bundle || n == step)
}

pub(crate) struct OutputNames {
    dir: PathBuf,
    keys: std::collections::HashSet<String>,
    /// The names given out since the last [`OutputNames::give_back`], with their keys. Names that
    /// are reserved together are in one entry.
    given: Vec<Vec<(String, PathBuf)>>,
}

#[cfg(test)]
thread_local! {
    static LISTED_ENTRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl OutputNames {
    pub(crate) fn new(dir: &Path) -> Result<Self, String> {
        let mut keys = std::collections::HashSet::new();
        for entry in std::fs::read_dir(dir).map_err(save_error)? {
            let entry = entry.map_err(save_error)?;
            #[cfg(test)]
            LISTED_ENTRIES.with(|count| count.set(count.get() + 1));
            keys.insert(name_key::key(&entry.file_name().to_string_lossy()));
        }
        Ok(Self {
            dir: dir.to_owned(),
            keys,
            given: Vec::new(),
        })
    }

    /// Never gives out these names (as keys) again.
    pub(crate) fn keep(&mut self, keys: impl IntoIterator<Item = String>) {
        self.keys.extend(keys);
    }

    /// Frees the names that were given out for files that never came: the save failed, or it was
    /// put aside and will ask for its name again. A file that is there keeps its name, and so does
    /// the other half of its pair.
    pub(crate) fn give_back(&mut self) {
        for names in self.given.drain(..) {
            let used = names
                .iter()
                .any(|(_, path)| std::fs::symlink_metadata(path).is_ok());
            if !used {
                for (key, _) in names {
                    self.keys.remove(&key);
                }
            }
        }
    }

    pub(crate) fn output_path(&mut self, stem: &str, extension: &str) -> PathBuf {
        // A bundle and its STEP share a stem, so they are reserved together. A drawing's files and a Parasolid file stand alone and may have a
        // model's name.
        let alone = [extension];
        let reserved: &[&str] = if matches!(extension, "pdf" | "dwg" | "dxf" | "x_t" | "zip") {
            &alone
        } else {
            &["onshape-bundle", "step"]
        };
        let mut candidate = stem.to_owned();
        let mut n = 2;
        loop {
            let names: Vec<String> = reserved
                .iter()
                .map(|extension| format!("{candidate}.{extension}"))
                .collect();
            let keys: Vec<String> = names.iter().map(|name| name_key::key(name)).collect();
            // A file that another program added after the listing counts as taken too.
            let added = names
                .iter()
                .any(|name| std::fs::symlink_metadata(self.dir.join(name)).is_ok());
            if !added && !keys.iter().any(|key| self.keys.contains(key)) {
                self.keys.extend(keys.iter().cloned());
                let paths = names.iter().map(|name| self.dir.join(name));
                self.given.push(keys.into_iter().zip(paths).collect());
                return self.dir.join(format!("{candidate}.{extension}"));
            }
            candidate = format!("{stem} ({n})");
            n += 1;
        }
    }

    /// A free name for one file saved as it is.
    pub(crate) fn output_file(&mut self, stem: &str, extension: Option<&str>) -> PathBuf {
        // These share a stem with a bundle or its STEP file, so they keep the pair's rule.
        if let Some(extension) = extension.filter(|e| {
            ["onshape-bundle", "step"]
                .iter()
                .any(|own| e.eq_ignore_ascii_case(own))
        }) {
            return self.output_path(stem, extension);
        }
        let suffix = extension.map(|e| format!(".{e}")).unwrap_or_default();
        let mut name = format!("{stem}{suffix}");
        let mut n = 2;
        loop {
            // A file that another program added after the listing counts as taken too.
            let added = std::fs::symlink_metadata(self.dir.join(&name)).is_ok();
            let key = name_key::key(&name);
            if !added && self.keys.insert(key.clone()) {
                let path = self.dir.join(name);
                self.given.push(vec![(key, path.clone())]);
                return path;
            }
            name = format!("{stem} ({n}){suffix}");
            n += 1;
        }
    }
}

#[cfg(test)]
pub(crate) fn output_path(dir: &Path, stem: &str, extension: &str) -> Result<PathBuf, String> {
    Ok(OutputNames::new(dir)?.output_path(stem, extension))
}

/// Start of the message when the document got a new revision during the export of an item.
pub(crate) const CHANGED: &str = "The document changed while it was being exported";
/// Call after the bytes of an item came from a workspace link: they are of revision `mid` only if
/// the workspace is still at it. A version or a microversion never changes.
pub(crate) fn still_at(f: &mut Fetcher<'_>, link: &Link, mid: &str) -> Result<(), String> {
    if link.kind == "w" && current_revision(f, link)? != mid {
        return Err(changed());
    }
    Ok(())
}
fn changed() -> String {
    format!("{CHANGED}. Click Resume to export it again.")
}
pub(crate) fn save_error(error: impl std::fmt::Display) -> String {
    let error = error.to_string();
    if fetch::ends_run(&error) {
        return error;
    }
    if disk::is_full(&error) {
        return disk::FULL.into();
    }
    // The device or the network share is gone. "Not found" is not listed: it can also be about a
    // single file, so the export checks for the output folder itself then.
    let unavailable: &[&str] = if cfg!(windows) {
        &[
            "os error 21)",
            "os error 53)",
            "os error 55)",
            "os error 64)",
            "os error 67)",
            "os error 1167)",
        ]
    } else {
        &[
            "os error 5)",
            "os error 6)",
            "os error 19)",
            "os error 116)",
            "os error 107)",
        ]
    };
    if error == disk::UNAVAILABLE || unavailable.iter().any(|code| error.contains(code)) {
        return disk::UNAVAILABLE.into();
    }
    // "File too large" (os error 27) on Unix, ERROR_FILE_TOO_LARGE (os error 223) on Windows.
    let too_large = error.to_ascii_lowercase().contains("too large")
        || error.contains("os error 27)")
        || error.contains("os error 223)");
    if too_large {
        format!("The disk cannot save a file this large (FAT32 limits files to less than 4 GB). Choose a folder on exFAT or another disk that supports larger files. ({error})")
    } else {
        format!(
            "Could not save the export. Check the folder and free space, then try again. ({error})"
        )
    }
}

/// A path as the person reads it: without the \\?\ prefix Windows long paths use internally.
pub fn display_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

pub(crate) fn safe_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut s = s.trim().trim_matches(['.', ' ']).to_owned();
    s = s
        .chars()
        .scan(0usize, |bytes, c| {
            *bytes += c.len_utf8();
            (*bytes <= 160).then_some(c)
        })
        .take(80)
        .collect();
    s = s.trim_end_matches(['.', ' ']).to_owned();
    let base = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (base.len() == 4
            && (base.starts_with("COM") || base.starts_with("LPT"))
            && matches!(base.as_bytes()[3], b'1'..=b'9'))
        || ["COM¹", "COM²", "COM³", "LPT¹", "LPT²", "LPT³"].contains(&base.as_str())
    {
        s.insert(0, '_');
    }
    let s: String = s.chars().take(80).collect();
    let s = s.trim_end_matches(['.', ' ']);
    if s.is_empty() {
        "onshape".into()
    } else {
        s.to_owned()
    }
}

/// The name, without its extension, of the file of a tab. `workspace` is the name of a workspace
/// beside the default one, and is then a part of it.
pub(crate) fn tab_file_stem(document: &str, workspace: Option<&str>, tab: &str) -> String {
    match workspace {
        None => safe_name(&format!("{document} - {tab}")),
        Some(workspace) => joined_name([document, workspace_label(workspace).as_str(), tab]),
    }
}
/// The part of a file name that says which workspace the file is from.
pub(crate) fn workspace_label(workspace: &str) -> String {
    match workspace.trim() {
        "" => "workspace without a name".into(),
        name => format!("workspace {name}"),
    }
}
/// The parts as one safe name. When that is too long, the longest parts lose their ends, so that
/// all of them can still be read.
pub(crate) fn joined_name<const N: usize>(parts: [&str; N]) -> String {
    let mut parts = parts.map(|part| part.chars().take(80).collect::<String>());
    loop {
        let name = parts.join(" - ");
        if name.len() <= 160 && name.chars().count() <= 80 {
            return safe_name(&name);
        }
        if let Some(longest) = parts.iter_mut().max_by_key(|part| part.len()) {
            longest.pop();
        }
    }
}

/// What is asked for when a Part Studio is exported to STEP.
pub(crate) fn step_request() -> Value {
    json!({
        "storeInDocument": false, "notifyUser": false, "triggerAutoDownload": false, "grouping": true,
        "isYAxisUp": false, "excludeHiddenEntities": false, "stepVersionString": "AP242", "stepUnit": "METER"
    })
}

/// Where the STEP file of a Part Studio is asked for.
fn step_path(link: &Link, eid: &str) -> String {
    format!(
        "/partstudios/d/{}/{}/{}/e/{eid}/export/step",
        link.document_id, link.kind, link.workspace_or_version_id
    )
}

/// Has Onshape make the STEP file of a Part Studio, and loads it into a new file beside `out`.
fn export_step(
    f: &mut Fetcher<'_>,
    link: &Link,
    eid: &str,
    out: &Path,
) -> Result<PendingFile, String> {
    let did = &link.document_id;
    let job = f.json("POST", &step_path(link, eid), "", Some(step_request()))?;
    let job = f.translated(job).map_err(|e| {
        // The messages of the wait itself begin with a space, to follow this sentence.
        if e.starts_with(' ') {
            format!("Onshape could not export the shape to STEP.{e}")
        } else {
            e
        }
    })?;
    let ids = job["resultExternalDataIds"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if job["requestState"] != "DONE" || ids.len() != 1 {
        let reason = fetch::translation_failure(&job);
        if reason.starts_with(fetch::LIMIT_REACHED) {
            return Err(reason);
        }
        return Err(format!("Onshape could not export the shape to STEP. Check that the Part Studio has no errors, then try again. {reason}"));
    }
    let mut pending =
        PendingFile::new(out).map_err(|e| format!("Could not save the download. Check free disk space and output folder permissions, then try again. ({e})"))?;
    f.download(
        &format!(
            "/documents/d/{did}/externaldata/{}",
            ids[0].as_str().unwrap_or("")
        ),
        pending.file(),
    )
    .map_err(save_error)?;
    if pending.file().metadata().map_err(save_error)?.len() == 0 {
        return Err(
            "Onshape sent an empty STEP file, so it was not saved. Try again later.".into(),
        );
    }
    Ok(pending)
}

/// The size and checksum of a whole file, read in pieces.
fn measure(f: &Fetcher<'_>, file: &mut std::fs::File) -> Result<(u64, u32), String> {
    use std::io::{Read, Seek};
    let unreadable = |e: std::io::Error| format!("Could not read the STEP file: {e}");
    file.rewind().map_err(unreadable)?;
    let (mut crc, mut size) = (0xffff_ffff, 0u64);
    let mut buffer = [0; 65536];
    loop {
        f.check()?;
        let n = file.read(&mut buffer).map_err(unreadable)?;
        if n == 0 {
            return Ok((size, !crc));
        }
        crc = crc32_update(crc, &buffer[..n]);
        size += n as u64;
    }
}

/// Saves only the STEP file of a Part Studio. None of its requests is of a kind that takes hours to
/// come back, so all shapes of an account can be saved before the first history. `note` keeps where
/// the file goes. `stem`: the name of the file without its extension.
#[allow(clippy::too_many_arguments)]
pub(crate) fn save_shape(
    f: &mut Fetcher<'_>,
    link: &Link,
    mid: &str,
    stem: &str,
    tab_row: &Value,
    opts: &Options,
    note: &mut dyn FnMut(&resume::StepFile) -> Result<(), String>,
    listed_parts: &mut Option<String>,
) -> Result<Option<resume::StepFile>, String> {
    let did = &link.document_id;
    let eid = tab_row["id"]
        .as_str()
        .ok_or("Onshape did not identify the Part Studio. Open it in Onshape to check that it loads, then try again.")?;
    let parts = f.call(
        "GET",
        &format!("/parts/d/{did}/m/{mid}/e/{eid}"),
        "includeSurfaces=true",
        None,
        true,
        false,
    )?;
    let no_parts = parts.as_deref().is_some_and(|parts| {
        serde_json::from_str::<Value>(parts)
            .ok()
            .is_some_and(|v| v.as_array().is_some_and(Vec::is_empty))
    });
    listed_parts.clone_from(&parts);
    if no_parts {
        return Ok(None);
    }
    let mut pending = export_step(f, link, eid, &opts.out_dir.join("shape.step"))?;
    still_at(f, link, mid)?;
    let listed = parts
        .and_then(|parts| serde_json::from_str::<Value>(&parts).ok())
        .is_some_and(|v| v.as_array().is_some_and(|a| !a.is_empty()));
    if !listed && assembly::empty_file(pending.file()) {
        return Ok(None);
    }
    let (size, crc32) = measure(f, pending.file())?;
    // A name stays taken, so one that fails above must not have one yet.
    let path = f
        .output_path(&opts.out_dir, stem, "onshape-bundle")?
        .with_extension("step");
    let step = resume::StepFile { path, size, crc32 };
    // Noted first: a stop in between leaves a note without a file, which counts for nothing. A file
    // without a note would be downloaded again.
    note(&step)?;
    pending.commit_new(&step.path).map_err(save_error)?;
    Ok(Some(step))
}

/// A copy of the shape saved before, or None when the file is not what was saved.
fn reuse(f: &Fetcher<'_>, step: &resume::StepFile) -> Result<Option<PendingFile>, String> {
    let Ok(mut saved) = std::fs::File::open(&step.path) else {
        // Without the disk, the file only seems to be missing.
        disk::guard(&step.path).map_err(save_error)?;
        return Ok(None);
    };
    let mut copy = PendingFile::new(&step.path).map_err(save_error)?;
    std::io::copy(&mut saved, copy.file()).map_err(save_error)?;
    let same = measure(f, copy.file())? == (step.size, step.crc32);
    Ok(same.then_some(copy))
}

#[cfg(test)]
pub(crate) fn save(
    f: &mut Fetcher<'_>,
    link: &Link,
    mid: &str,
    name: &str,
    workspace: Option<&str>,
    tab_row: &Value,
    opts: &Options,
) -> Result<(PathBuf, Option<PathBuf>, bool, u64), String> {
    save_with(
        f,
        link,
        mid,
        name,
        workspace,
        tab_row,
        opts,
        None,
        &[],
        &mut false,
        &mut None,
    )
}
/// Saves a Part Studio. `shape`: its STEP file, when that was saved before. `old_bundles`: those
/// saved of it before, for [`history_savings`]. `holds_nothing` is set when there is nothing in it,
/// so that no STEP file is saved. `end_mark` is set when the history's end mark is before the end.
#[allow(clippy::too_many_arguments)]
pub(crate) fn save_with(
    f: &mut Fetcher<'_>,
    link: &Link,
    mid: &str,
    name: &str,
    workspace: Option<&str>,
    tab_row: &Value,
    opts: &Options,
    shape: Option<&resume::StepFile>,
    old_bundles: &[PathBuf],
    holds_nothing: &mut bool,
    end_mark: &mut Option<[usize; 2]>,
) -> Result<(PathBuf, Option<PathBuf>, bool, u64), String> {
    let did = &link.document_id;
    let wid = &link.workspace_or_version_id;
    let kind = &link.kind;
    let eid = tab_row["id"]
        .as_str()
        .ok_or("Onshape did not identify the Part Studio. Open it in Onshape to check that it loads, then try again.")?;
    let base = format!("/partstudios/d/{did}/m/{mid}/e/{eid}");
    let prefix = format!("partstudios/{eid}");
    let mut files: Vec<(String, Vec<u8>, &str)> = Vec::new();
    let mut paths = serde_json::Map::new();
    let mut omitted = Vec::new();

    // Without waiting, a STEP file that cannot come yet ends the run: nothing is asked for before.
    if shape.is_none() {
        f.may_ask(&step_path(link, eid))?;
    }
    let revision = history_savings::tab_revision(tab_row, mid);
    let old =
        revision.and_then(|revision| history_savings::earlier(old_bundles, link, eid, revision));
    // Body details asked for to compare them with the earlier ones, by rollback bar.
    let mut bodies = std::collections::HashMap::new();
    let old = match old {
        Some(old) if history_savings::same_bodies(f, &base, &old, &mut bodies)? => Some(old),
        _ => None,
    };
    let (old_features, old_featurescript) = match old {
        Some(old) => (Some(old.features), old.featurescript),
        None => (None, None),
    };
    // Where a reused answer was asked for.
    let mut features_from = None;
    let features_text = match old_features {
        Some(old) => {
            features_from = Some((old.microversion, old.source));
            old.text
        }
        None => history_savings::once(
            f,
            "GET",
            &format!("{base}/features"),
            history_savings::FEATURES_QUERY,
            None,
        )?,
    };
    let answer = serde_json::from_str::<Value>(&features_text).ok();
    // A real feature list says which form it has.
    let versioned = answer
        .as_ref()
        .is_some_and(|v| v["serializationVersion"].is_string());
    let rollback = answer.as_ref().and_then(|v| v["rollbackIndex"].as_u64());
    let list = answer
        .and_then(|v| v["features"].as_array().cloned())
        .ok_or(
            "Onshape sent a feature list this app cannot read. Update CAD Lifeboat and try again.",
        )?;
    *end_mark = history_savings::end_mark(rollback, list.len());
    files.push((
        format!("{prefix}/features.json"),
        features_text.into_bytes(),
        "m",
    ));
    paths.insert("features".into(), json!(format!("{prefix}/features.json")));

    let mut wanted = std::collections::BTreeSet::new();
    for (i, feat) in list.iter().enumerate() {
        let on = feat["suppressed"] != true;
        if on && needs_topology(feat) {
            wanted.insert(i);
        }
        let ftype = feat["featureType"].as_str().unwrap_or("");
        let is_new = feat["parameters"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|p| p["parameterId"] == "operationType" && p["value"] == "NEW");
        if on
            && (matches!(ftype, "derived" | "importDerived")
                || (matches!(ftype, "extrude" | "revolve") && is_new))
        {
            wanted.insert(i);
            wanted.insert(i + 1);
        }
    }
    // The STEP file stops at the end mark. This snapshot has the finished shape then, whatever the
    // last step is.
    if end_mark.is_some() {
        wanted.insert(list.len());
    }
    for &i in &wanted {
        let bar = history_savings::rollback_bar(i, list.len());
        let t = match bodies.remove(&bar) {
            Some(asked) => asked,
            None => f.text(
                "GET",
                &format!("{base}/bodydetails"),
                &history_savings::bodydetails_query(&bar),
                None,
            )?,
        };
        files.push((
            format!("{prefix}/bodydetails/{i}.json"),
            t.into_bytes(),
            "m",
        ));
    }
    let indices: Vec<usize> = wanted.into_iter().collect();
    files.push((
        format!("{prefix}/bodydetails/index.json"),
        serde_json::to_vec(&indices).unwrap(),
        "m",
    ));
    paths.insert(
        "bodydetails".into(),
        json!(format!("{prefix}/bodydetails/index.json")),
    );

    if let Some(t) = f.call(
        "GET",
        &format!("/elements/d/{did}/m/{mid}/e/{eid}/configuration"),
        "",
        None,
        true,
        false,
    )? {
        files.push((format!("{prefix}/configuration.json"), t.into_bytes(), "m"));
        paths.insert(
            "configuration".into(),
            json!(format!("{prefix}/configuration.json")),
        );
    } else {
        omitted.push(json!({"member": format!("{prefix}/configuration.json"), "status": 404,
            "source": format!("/elements/d/{did}/m/{mid}/e/{eid}/configuration"), "microversion": mid,
            "note": "Onshape did not provide configuration data."}));
    }
    if let Some(t) = f.call(
        "GET",
        &format!("/variables/d/{did}/{kind}/{wid}/e/{eid}/variables"),
        "includeValuesAndReferencedVariables=true",
        None,
        true,
        false,
    )? {
        files.push((format!("{prefix}/variables.json"), t.into_bytes(), "w"));
        paths.insert(
            "variables".into(),
            json!(format!("{prefix}/variables.json")),
        );
    } else {
        omitted.push(json!({"member": format!("{prefix}/variables.json"), "status": 404,
            "source": format!("/variables/d/{did}/{kind}/{wid}/e/{eid}/variables"), "microversion": mid,
            "note": "Onshape did not provide variable data."}));
    }
    // Optional: a Part Studio still saves when Onshape will not list its parts.
    let parts = f.call(
        "GET",
        &format!("/parts/d/{did}/m/{mid}/e/{eid}"),
        "includeSurfaces=true",
        None,
        true,
        false,
    )?;
    let no_parts = parts.as_deref().is_some_and(|parts| {
        serde_json::from_str::<Value>(parts)
            .ok()
            .is_some_and(|v| v.as_array().is_some_and(Vec::is_empty))
    });
    let some_parts = parts.as_deref().is_some_and(|parts| {
        serde_json::from_str::<Value>(parts)
            .ok()
            .is_some_and(|v| v.as_array().is_some_and(|a| !a.is_empty()))
    });
    if let Some(parts) = parts {
        files.push((format!("{prefix}/parts.json"), parts.into_bytes(), "m"));
        paths.insert("parts".into(), json!(format!("{prefix}/parts.json")));
    } else {
        omitted.push(
            json!({"member": format!("{prefix}/parts.json"), "status": 404,
            "source": format!("/parts/d/{did}/m/{mid}/e/{eid}"), "microversion": mid,
            "note": "Onshape did not list the parts."}),
        );
    }
    let sketch_only = no_parts
        || !list.is_empty()
            && list.iter().all(|x| {
                x["suppressed"] == true
                    || x["parentSuppressed"] == true
                    || matches!(
                        x["featureType"].as_str(),
                        Some("newSketch" | "assignVariable")
                    )
            });
    let stem = folders::stem(
        opts.own_folder,
        name,
        workspace,
        tab_row["name"].as_str().unwrap_or("Part Studio"),
    );
    let mut reused = None;
    if let Some(shape) = shape.filter(|_| !sketch_only) {
        reused = reuse(f, shape)?;
    }
    // The bundle gets the name of the STEP file that is already there.
    let beside = shape
        .filter(|_| reused.is_some())
        .map(|shape| shape.path.with_extension("onshape-bundle"))
        .filter(|path| std::fs::symlink_metadata(path).is_err());
    // Without that name, the STEP file is written once more beside the bundle.
    let in_place = beside.is_some();
    let out = match beside {
        Some(path) => path,
        None => f.output_path(&opts.out_dir, &stem, "onshape-bundle")?,
    };
    let mut step = None;
    let mut shapeless = false;
    if !sketch_only {
        step = match reused {
            Some(pending) => Some(pending),
            None => {
                let mut pending = f.for_step(|f| export_step(f, link, eid, &out))?;
                // Only when Onshape did not list any part: a file without a shape is left out.
                shapeless = !some_parts && assembly::empty_file(pending.file());
                (!shapeless).then_some(pending)
            }
        };
        if step.is_some() {
            paths.insert("step".into(), json!(format!("{prefix}/export.step")));
        }
    }
    // With the end mark up, there can be a part after it: only the STEP file has none.
    let no_part_yet = shapeless && end_mark.is_some();
    *holds_nothing = shapeless && !no_part_yet || no_parts && list.is_empty();
    let sketches = f.text("GET", &format!("{base}/sketches"), "", None)?;
    files.push((
        format!("{prefix}/sketches.json"),
        sketches.into_bytes(),
        "m",
    ));
    paths.insert("sketches".into(), json!(format!("{prefix}/sketches.json")));

    let script = script(&list);
    let mut featurescript_from = None;
    // Nothing is evaluated where there is no feature and no part.
    if history_savings::on() && versioned && no_parts && list.is_empty() {
        omitted.push(
            json!({"member": format!("{prefix}/featurescript-final.json"), "status": 0,
            "source": format!("{base}/featurescript"), "microversion": mid,
            "note": "Not asked for: the Part Studio has no feature and no part."}),
        );
    } else {
        let request = crc32(script.as_bytes());
        let fs = match old_featurescript.filter(|old| old.request == request) {
            Some(old) => {
                featurescript_from = Some((old.microversion, old.source));
                old.text
            }
            None => history_savings::once(
                f,
                "POST",
                &format!("{base}/featurescript"),
                "",
                Some(json!({"script": script, "queries": {}})),
            )?,
        };
        paths.insert(
            "featurescript".into(),
            json!(format!("{prefix}/featurescript-final.json")),
        );
        files.push((
            format!("{prefix}/featurescript-final.json"),
            fs.into_bytes(),
            "m",
        ));
    }

    // A revision never changes, and Onshape has no such address for one.
    if link.kind != "m" {
        let now = f.json(
            "GET",
            &format!("/documents/d/{did}/{kind}/{wid}/currentmicroversion"),
            "",
            None,
        )?;
        if now["microversion"] != mid {
            return Err(changed());
        }
    }

    let mut sources = serde_json::Map::new();
    for (n, data, kind) in &files {
        let source = if n.ends_with("/configuration.json") {
            format!("/elements/d/{did}/m/{mid}/e/{eid}/configuration")
        } else if n.ends_with("/variables.json") {
            format!(
                "/variables/d/{did}/{kind}/{wid}/e/{eid}/variables",
                kind = link.kind
            )
        } else if n.ends_with("/parts.json") {
            format!("/parts/d/{did}/m/{mid}/e/{eid}")
        } else if n.ends_with("/featurescript-final.json") {
            format!("{base}/featurescript")
        } else if n.contains("/bodydetails/") {
            format!("{base}/bodydetails")
        } else if n.ends_with("/sketches.json") {
            format!("{base}/sketches")
        } else {
            format!("{base}/features")
        };
        sources.insert(n.clone(), json!({"microversion": mid, "path_kind": kind, "source": source, "size": data.len(), "crc32": crc32(data)}));
    }
    if revision.is_some() {
        let asked = [
            (
                "features.json",
                history_savings::FEATURES_QUERY,
                features_from,
            ),
            (
                "featurescript-final.json",
                script.as_str(),
                featurescript_from,
            ),
        ];
        for (file, request, from) in asked {
            if let Some(source) = sources.get_mut(&format!("{prefix}/{file}")) {
                source["request_crc32"] = json!(crc32(request.as_bytes()));
                if let Some((microversion, address)) = from {
                    source["reused_from"] = json!(microversion);
                    source["microversion"] = json!(microversion);
                    source["source"] = json!(address);
                }
            }
        }
    }
    if let Some(step) = step.as_mut() {
        let (size, crc) = measure(f, step.file())?;
        sources.insert(
            format!("{prefix}/export.step"),
            json!({"microversion": mid, "path_kind": link.kind, "source": format!("/partstudios/d/{did}/{kind}/{wid}/e/{eid}/export/step"), "size": size, "crc32": crc}),
        );
    }
    sources.insert(
        "manifest.json".into(),
        json!({"microversion": mid, "path_kind": "m", "source": "generated"}),
    );
    let mut manifest = json!({
        "schema": BUNDLE_SCHEMA, "fetched_at": utc_now(), "fetcher": format!("onshape-export {}", env!("CARGO_PKG_VERSION")),
        "api_version": "v10",
        "document": {"host": link.host, "id": did, "name": name, "workspace_or_version": link.kind, "wvid": wid, "microversion": mid},
        "root_element": eid,
        "elements": [{"id": eid, "name": tab_row["name"], "type": "PARTSTUDIO", "files": paths}],
        "external": [], "omitted": omitted, "calls": f.requests, "consistent": true, "file_sources": sources});
    // Tells a later run which revision of the tab this history is of.
    if let Some(revision) = revision {
        manifest["elements"][0]["microversionId"] = json!(revision);
    }
    // The STEP file and the final FeatureScript answer hold the design only up to this mark. The
    // last snapshot has all of it.
    if let Some([step, steps]) = *end_mark {
        manifest["elements"][0]["end_mark"] = json!({"after_step": step, "steps": steps});
    }
    // Tells a later run which workspace the file is named after.
    if let Some(workspace) = workspace {
        manifest["document"]["workspace_name"] = json!(workspace);
    }
    let mut members: Vec<(String, Vec<u8>)> = vec![(
        "manifest.json".into(),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )];
    members.extend(files.into_iter().map(|(n, b, _)| (n, b)));
    f.check()?;
    let mut archive = PendingFile::new(&out).map_err(save_error)?;
    let step_name = format!("{prefix}/export.step");
    zip_to(
        archive.file(),
        &members,
        step.as_mut().map(|s| (step_name.as_str(), s.file())),
        &|| f.check().map_err(std::io::Error::other),
    )
    .map_err(save_error)?;
    f.check()?;
    archive.commit_new(&out).map_err(save_error)?;
    let file_size = disk::size_of(&out, "Could not check the saved bundle file.")?;
    let step_path = if opts.save_step {
        if let Some(step) = step {
            let path = out.with_extension("step");
            f.check()?;
            if !in_place {
                step.commit_new(&path).map_err(|e| {
                    let e = save_error(e);
                    // Both are saved once more when the disk is back.
                    disk::undo(&out, &e);
                    e
                })?;
            }
            Some(path)
        } else {
            None
        }
    } else {
        None
    };
    history_savings::forget(f, &base);
    Ok((out, step_path, sketch_only || no_part_yet, file_size))
}
/// The FeatureScript that lists the faces and edges of all parts, and what each feature created.
pub(crate) fn script(features: &[Value]) -> String {
    let fids: Vec<String> = features
        .iter()
        .filter_map(|x| x["featureId"].as_str())
        .map(|s| json!(s).to_string())
        .collect();
    format!(
        r#"function(context is Context, queries is map) {{
  var out = {{"bodies": [], "created": {{}}}};
  for (var b in evaluateQuery(context, qAllModifiableSolidBodies())) {{
    var faces = [];
    for (var f in evaluateQuery(context, qOwnedByBody(b, EntityType.FACE)))
      faces = append(faces, {{"id": transientQueriesToStrings(f), "s": toString(try silent(evSurfaceDefinition(context, {{"face": f}})))}});
    var edges = [];
    for (var e in evaluateQuery(context, qOwnedByBody(b, EntityType.EDGE)))
      edges = append(edges, {{"id": transientQueriesToStrings(e), "c": toString(try silent(evCurveDefinition(context, {{"edge": e}}))),
                             "ends": toString(try silent(evEdgeTangentLines(context, {{"edge": e, "parameters": [0, 1]}})))}});
    out.bodies = append(out.bodies, {{"id": transientQueriesToStrings(b), "faces": faces, "edges": edges}});
  }}
  for (var fid in [{}]) out.created[fid] = transientQueriesToStrings(evaluateQuery(context, qCreatedBy(makeId(fid))));
  return out;
}}"#,
        fids.join(", ")
    )
}
pub(crate) fn crc32(data: &[u8]) -> u32 {
    !crc32_update(0xffff_ffff, data)
}
fn crc32_update(mut c: u32, data: &[u8]) -> u32 {
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    c
}

/// A ZIP with stored entries.
#[cfg(test)]
pub(crate) fn zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    zip_to(&mut out, entries, None, &|| Ok(())).unwrap();
    out
}

/// One file of an archive.
struct Part<'a> {
    name: &'a str,
    crc: u32,
    len: u32,
    data: Data<'a>,
}
enum Data<'a> {
    Bytes(&'a [u8]),
    /// From this place of a file on.
    Piece(&'a std::fs::File, u64),
}

fn too_large() -> std::io::Error {
    std::io::Error::other("The export is too large for this archive format.")
}

impl<'a> Part<'a> {
    fn of(name: &'a str, data: &'a [u8]) -> std::io::Result<Self> {
        Ok(Self {
            name,
            crc: crc32(data),
            len: u32::try_from(data.len()).map_err(|_| too_large())?,
            data: Data::Bytes(data),
        })
    }
}

fn zip_to(
    out: &mut dyn std::io::Write,
    entries: &[(String, Vec<u8>)],
    step: Option<(&str, &mut std::fs::File)>,
    check: &dyn Fn() -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut parts = entries
        .iter()
        .map(|(name, data)| Part::of(name, data))
        .collect::<std::io::Result<Vec<_>>>()?;
    let mut buffer = [0u8; 65536];
    if let Some((name, file)) = step {
        file.seek(SeekFrom::Start(0))?;
        let mut crc = 0xffff_ffff;
        loop {
            check()?;
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            crc = crc32_update(crc, &buffer[..n]);
        }
        parts.push(Part {
            name,
            crc: !crc,
            len: u32::try_from(file.metadata()?.len()).map_err(|_| too_large())?,
            data: Data::Piece(file, 0),
        });
    }
    write_parts(out, &parts, check)
}

/// Writes a copy of a saved archive in which some files have other contents. The others keep
/// their bytes and checksums, and all keep their order. `added` is a new file: the name of the one
/// it goes before, its own name, and its contents.
pub(crate) fn rewrite(
    path: &Path,
    replaced: &[(String, Vec<u8>)],
    added: Option<(&str, &str, &[u8])>,
    out: &mut dyn std::io::Write,
    check: &dyn Fn() -> std::io::Result<()>,
) -> Result<(), MemberError> {
    use std::io::{Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let mut members = Vec::new();
    while let Some(member) = next_member(&mut file, len)? {
        file.seek(SeekFrom::Start(member.start + u64::from(member.len)))?;
        let name = String::from_utf8(member.name.clone()).map_err(|_| MemberError::Damaged)?;
        members.push((name, member));
    }
    let new = |name: &str| replaced.iter().find(|(other, _)| other == name);
    let has = |name: &str| members.iter().any(|(other, _)| other == name);
    if replaced.iter().any(|(name, _)| !has(name))
        || added.is_some_and(|(before, name, _)| !has(before) || has(name))
    {
        return Err(MemberError::Damaged);
    }
    let mut parts = Vec::with_capacity(members.len() + 1);
    for (name, member) in &members {
        if let Some((_, added, data)) = added.filter(|(before, ..)| before == name) {
            parts.push(Part::of(added, data)?);
        }
        parts.push(match new(name) {
            Some((_, data)) => Part::of(name, data)?,
            None => Part {
                name,
                crc: member.crc,
                len: member.len,
                data: Data::Piece(&file, member.start),
            },
        });
    }
    write_parts(out, &parts, check)?;
    Ok(())
}

fn write_parts(
    out: &mut dyn std::io::Write,
    parts: &[Part<'_>],
    check: &dyn Fn() -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    #[cfg(test)]
    let mut out = fault::Writer(out);
    #[cfg(test)]
    use std::io::Write;
    let invalid = too_large;
    let mut buffer = [0u8; 65536];
    let count = u16::try_from(parts.len()).map_err(|_| invalid())?;
    let (mut off, mut central) = (0u32, Vec::new());
    for part in parts {
        check()?;
        let Part { name, crc, len, .. } = *part;
        let n = name.as_bytes();
        let head = |sig: u32, central: bool| {
            let mut h = Vec::new();
            h.extend(sig.to_le_bytes());
            if central {
                h.extend(20u16.to_le_bytes());
            }
            h.extend(20u16.to_le_bytes());
            h.extend(0x0800u16.to_le_bytes());
            h.extend(0u16.to_le_bytes());
            h.extend(0x0021_0000u32.to_le_bytes());
            h.extend(crc.to_le_bytes());
            h.extend(len.to_le_bytes());
            h.extend(len.to_le_bytes());
            h.extend((n.len() as u16).to_le_bytes());
            h.extend(0u16.to_le_bytes());
            if central {
                // Comment length, disk number, internal attributes, external attributes.
                h.extend([0u8; 6]);
                h.extend(0u32.to_le_bytes());
                h.extend(off.to_le_bytes());
            }
            h.extend(n);
            h
        };
        let local = head(0x0403_4b50, false);
        out.write_all(&local)?;
        match part.data {
            Data::Bytes(data) => out.write_all(data)?,
            Data::Piece(mut file, start) => {
                file.seek(SeekFrom::Start(start))?;
                let mut left = len as usize;
                while left > 0 {
                    check()?;
                    let want = left.min(buffer.len());
                    file.read_exact(&mut buffer[..want])?;
                    out.write_all(&buffer[..want])?;
                    left -= want;
                }
            }
        }
        central.extend(head(0x0201_4b50, true));
        off = off
            .checked_add(u32::try_from(local.len()).map_err(|_| invalid())?)
            .and_then(|n| n.checked_add(len))
            .ok_or_else(invalid)?;
    }
    let cd_len = u32::try_from(central.len()).map_err(|_| invalid())?;
    off.checked_add(cd_len).ok_or_else(invalid)?;
    out.write_all(&central)?;
    out.write_all(&0x0605_4b50u32.to_le_bytes())?;
    out.write_all(&[0u8; 4])?;
    out.write_all(&count.to_le_bytes())?;
    out.write_all(&count.to_le_bytes())?;
    out.write_all(&cd_len.to_le_bytes())?;
    out.write_all(&off.to_le_bytes())?;
    out.write_all(&0u16.to_le_bytes())
}

/// Reads stored local entries produced by `zip`, rejecting truncated or corrupt data.
#[cfg(test)]
pub(crate) fn stored_member<'a>(zip: &'a [u8], name: &str) -> Result<Option<&'a [u8]>, String> {
    let invalid = || "The saved bundle cannot be read.".to_owned();
    let mut offset = 0usize;
    loop {
        let sig = zip.get(offset..offset + 4).ok_or_else(invalid)?;
        if sig == 0x02014b50u32.to_le_bytes() {
            return Ok(None);
        }
        if sig != 0x04034b50u32.to_le_bytes() {
            return Err(invalid());
        }
        let h = zip.get(offset..offset + 30).ok_or_else(invalid)?;
        let u16_at = |i| u16::from_le_bytes([h[i], h[i + 1]]) as usize;
        let u32_at = |i| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
        if u16_at(6) != 0x0800 || u16_at(8) != 0 || u32_at(18) != u32_at(22) {
            return Err(invalid());
        }
        let start = offset
            .checked_add(30 + u16_at(26) + u16_at(28))
            .ok_or_else(invalid)?;
        let end = start.checked_add(u32_at(18) as usize).ok_or_else(invalid)?;
        let entry_name = zip
            .get(offset + 30..offset + 30 + u16_at(26))
            .ok_or_else(invalid)?;
        let data = zip.get(start..end).ok_or_else(invalid)?;
        if crc32(data) != u32_at(14) {
            return Err(invalid());
        }
        if entry_name == name.as_bytes() {
            return Ok(Some(data));
        }
        offset = end;
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static BUNDLE_OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Check the fixed ZIP end record written by this exporter without reading payloads.
pub(crate) fn valid_tail(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    #[cfg(test)]
    BUNDLE_OPENS.with(|count| count.set(count.get() + 1));
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return false;
    };
    if len < 22 || file.seek(SeekFrom::End(-22)).is_err() {
        return false;
    }
    let mut tail = [0; 22];
    if file.read_exact(&mut tail).is_err() {
        return false;
    }
    let u16_at = |i| u16::from_le_bytes(tail[i..i + 2].try_into().unwrap());
    let u32_at = |i| u32::from_le_bytes(tail[i..i + 4].try_into().unwrap()) as u64;
    tail[..4] == 0x06054b50u32.to_le_bytes()
        && u16_at(4) == 0
        && u16_at(6) == 0
        && u16_at(8) == u16_at(10)
        && u16_at(10) > 0
        && u16_at(20) == 0
        && u32_at(12) + u32_at(16) == len - 22
}

/// Whether every member of a stored archive has the checksum written beside it. Reads in pieces.
/// `None` when `cancel` is set before the end.
pub(crate) fn members_match(path: &Path, cancel: &AtomicBool) -> Option<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return Some(false);
    };
    let mut buffer = [0u8; 65536];
    let mut members = 0usize;
    loop {
        let mut h = [0; 30];
        if file.read_exact(&mut h[..4]).is_err() {
            return Some(false);
        }
        if h[..4] == 0x02014b50u32.to_le_bytes() {
            return Some(members > 0);
        }
        if h[..4] != 0x04034b50u32.to_le_bytes() || file.read_exact(&mut h[4..]).is_err() {
            return Some(false);
        }
        let u16_at = |i: usize| u16::from_le_bytes([h[i], h[i + 1]]);
        let u32_at = |i: usize| u32::from_le_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]);
        let skip = i64::from(u16_at(26)) + i64::from(u16_at(28));
        // Only stored members are written.
        if u16_at(8) != 0 || file.seek(SeekFrom::Current(skip)).is_err() {
            return Some(false);
        }
        let mut left = u64::from(u32_at(18));
        let mut crc = 0xffff_ffff;
        while left > 0 {
            if cancel.load(Ordering::SeqCst) {
                return None;
            }
            let want = left.min(buffer.len() as u64) as usize;
            if file.read_exact(&mut buffer[..want]).is_err() {
                return Some(false);
            }
            helper::heard();
            crc = crc32_update(crc, &buffer[..want]);
            left -= want as u64;
        }
        if !crc != u32_at(14) {
            return Some(false);
        }
        members += 1;
    }
}

/// Read one stored member, seeking past other payloads.
pub(crate) fn read_member(path: &Path, name: &str) -> Result<Option<Vec<u8>>, String> {
    read_member_checked(path, name).map_err(|_| "The saved bundle cannot be read.".to_owned())
}

#[derive(Debug)]
pub(crate) enum MemberError {
    Damaged,
    Io(std::io::Error),
}
impl From<std::io::Error> for MemberError {
    fn from(error: std::io::Error) -> Self {
        if error.kind() == std::io::ErrorKind::UnexpectedEof {
            Self::Damaged
        } else {
            Self::Io(error)
        }
    }
}

/// Keep disk errors distinct from malformed bytes so repair never downloads over an unreadable disk.
pub(crate) fn read_member_checked(path: &Path, name: &str) -> Result<Option<Vec<u8>>, MemberError> {
    #[cfg(test)]
    BUNDLE_OPENS.with(|count| count.set(count.get() + 1));
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    read_member_from(&mut file, len, name)
}

/// One file in a saved archive.
struct Member {
    name: Vec<u8>,
    crc: u32,
    len: u32,
    start: u64,
}

/// The file whose header is here, or none after the last one. The next read is its first byte.
fn next_member(
    file: &mut (impl std::io::Read + std::io::Seek),
    len: u64,
) -> Result<Option<Member>, MemberError> {
    use std::io::SeekFrom;
    let mut h = [0; 30];
    file.read_exact(&mut h[..4])?;
    if h[..4] == 0x02014b50u32.to_le_bytes() {
        return Ok(None);
    }
    if h[..4] != 0x04034b50u32.to_le_bytes() {
        return Err(MemberError::Damaged);
    }
    file.read_exact(&mut h[4..])?;
    let u16_at = |i| u16::from_le_bytes(h[i..i + 2].try_into().unwrap());
    let u32_at = |i| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
    if u16_at(6) != 0x0800 || u16_at(8) != 0 || u32_at(18) != u32_at(22) {
        return Err(MemberError::Damaged);
    }
    let mut name = vec![0; u16_at(26) as usize];
    file.read_exact(&mut name)?;
    file.seek(SeekFrom::Current(u16_at(28) as i64))?;
    let start = file.stream_position()?;
    let size = u32_at(18);
    if start
        .checked_add(u64::from(size))
        .is_none_or(|end| end > len)
    {
        return Err(MemberError::Damaged);
    }
    Ok(Some(Member {
        name,
        crc: u32_at(14),
        len: size,
        start,
    }))
}

fn read_member_from(
    file: &mut (impl std::io::Read + std::io::Seek),
    len: u64,
    name: &str,
) -> Result<Option<Vec<u8>>, MemberError> {
    match find_member(file, len, name)? {
        Some(member) => member_data(file, &member).map(Some),
        None => Ok(None),
    }
}

/// The most members an archive can say it has.
const MOST_MEMBERS: usize = 65_535;

/// The file with this name. The next read is its first byte.
fn find_member(
    file: &mut (impl std::io::Read + std::io::Seek),
    len: u64,
    name: &str,
) -> Result<Option<Member>, MemberError> {
    // One more than the members: after the last one comes the list of them.
    for _ in 0..=MOST_MEMBERS {
        let Some(member) = next_member(file, len)? else {
            return Ok(None);
        };
        if member.name == name.as_bytes() {
            return Ok(Some(member));
        }
        file.seek(std::io::SeekFrom::Current(i64::from(member.len)))?;
    }
    Err(MemberError::Damaged)
}

/// The contents of the file that [`find_member`] found.
fn member_data(file: &mut impl std::io::Read, member: &Member) -> Result<Vec<u8>, MemberError> {
    use std::io::Read;
    let mut data = Vec::new();
    file.take(u64::from(member.len)).read_to_end(&mut data)?;
    if data.len() as u64 != u64::from(member.len) || crc32(&data) != member.crc {
        return Err(MemberError::Damaged);
    }
    Ok(data)
}

/// The error of [`read_member_within`].
#[derive(Debug)]
pub(crate) enum WithinError {
    TooLarge,
    Member(MemberError),
}
impl From<MemberError> for WithinError {
    fn from(error: MemberError) -> Self {
        Self::Member(error)
    }
}
impl From<std::io::Error> for WithinError {
    fn from(error: std::io::Error) -> Self {
        Self::Member(error.into())
    }
}

/// The same as [`read_member_checked`], for a member of at most `most` bytes. A larger one is not
/// read.
pub(crate) fn read_member_within(
    path: &Path,
    name: &str,
    most: u64,
) -> Result<Option<Vec<u8>>, WithinError> {
    #[cfg(test)]
    BUNDLE_OPENS.with(|count| count.set(count.get() + 1));
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let Some(member) = find_member(&mut file, len, name)? else {
        return Ok(None);
    };
    if u64::from(member.len) > most {
        return Err(WithinError::TooLarge);
    }
    Ok(Some(member_data(&mut file, &member)?))
}

#[cfg(test)]
mod unit_tests {
    use super::*;
    use crate::test_support::tmp_dir;
    use serde_json::json;

    fn entries(list: &[(&str, &[u8])]) -> Vec<(String, Vec<u8>)> {
        list.iter()
            .map(|(n, d)| ((*n).to_owned(), d.to_vec()))
            .collect()
    }

    #[test]
    fn topology_is_needed_for_query_parameters_only() {
        assert!(!needs_topology(
            &json!({"btType": "BTMParameterQueryList-148"})
        ));
        assert!(needs_topology(&json!({"btType": "BTMIndividualQuery-138"})));
        assert!(needs_topology(
            &json!({"a": [{"b": {"btType": "BTMIndividualQuery-138"}}]})
        ));
        assert!(needs_topology(&json!([1, "x", {"btType": "BTMQuery"}])));
        assert!(!needs_topology(&json!({"btType": "BTMSketchCurveQuery"})));
        assert!(!needs_topology(&json!({"btType": "BTMFeature-134"})));
        assert!(!needs_topology(&json!({"btType": 5, "x": null})));
        assert!(!needs_topology(&json!("Query")));
        assert!(!needs_topology(&json!(null)));
        assert!(!needs_topology(&json!({})));
        // Parameter and sketch queries never count, even side by side.
        assert!(!needs_topology(&json!([
            {"btType": "BTMParameterQueryList-148"},
            {"btType": "BTMIndividualSketchRegionQuery-140"}
        ])));
    }

    #[test]
    fn crc32_matches_the_standard_check_values() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b"a"), 0xE8B7_BE43);
        let big = vec![0xA5u8; 100_000];
        assert_eq!(crc32(&big), !crc32_update(0xffff_ffff, &big));
    }

    #[test]
    fn zip_has_the_tail_that_valid_tail_expects() {
        let dir = tmp_dir("tail");
        let path = dir.join("a.onshape-bundle");
        let bytes = zip(&entries(&[("a.txt", b"hello"), ("b/c.txt", b"")]));
        std::fs::write(&path, &bytes).unwrap();
        assert!(valid_tail(&path));
        // Every strict prefix lost its end record.
        for cut in [0, 10, 21, bytes.len() - 22, bytes.len() - 1] {
            std::fs::write(&path, &bytes[..cut]).unwrap();
            assert!(!valid_tail(&path), "cut at {cut}");
        }
        // Bytes after the end record move it away from the end.
        let mut longer = bytes.clone();
        longer.push(0);
        std::fs::write(&path, &longer).unwrap();
        assert!(!valid_tail(&path));
        // A central directory that does not end where the end record starts.
        let mut shifted = bytes.clone();
        let n = shifted.len();
        shifted[n - 10] ^= 1;
        std::fs::write(&path, &shifted).unwrap();
        assert!(!valid_tail(&path));
        assert!(!valid_tail(&dir.join("missing")));
        assert!(!valid_tail(&dir));
    }

    #[test]
    fn valid_tail_rejects_an_archive_with_no_entries() {
        let dir = tmp_dir("tail-empty");
        let path = dir.join("a.onshape-bundle");
        std::fs::write(&path, zip(&[])).unwrap();
        assert!(!valid_tail(&path));
    }

    #[test]
    fn read_member_finds_each_entry_and_reports_absence() {
        let dir = tmp_dir("member");
        let path = dir.join("a.onshape-bundle");
        std::fs::write(
            &path,
            zip(&entries(&[
                ("one", b"1111"),
                ("two/x", b""),
                ("three", b"333"),
            ])),
        )
        .unwrap();
        assert_eq!(read_member(&path, "one").unwrap().unwrap(), b"1111");
        assert_eq!(read_member(&path, "two/x").unwrap().unwrap(), b"");
        assert_eq!(read_member(&path, "three").unwrap().unwrap(), b"333");
        assert_eq!(read_member(&path, "four").unwrap(), None);
        // Names match whole, not by prefix.
        assert_eq!(read_member(&path, "thre").unwrap(), None);
        // A member that is larger than wanted is not read. The others do not matter.
        let within = |name: &str, most: u64| read_member_within(&path, name, most);
        assert_eq!(within("one", 4).unwrap().unwrap(), b"1111");
        assert!(matches!(within("one", 3), Err(WithinError::TooLarge)));
        assert!(within("four", 3).unwrap().is_none());
        // A file that cannot be opened is not a damaged one.
        assert!(matches!(
            read_member_within(&dir.join("missing"), "one", 4),
            Err(WithinError::Member(MemberError::Io(_)))
        ));
        assert_eq!(within("three", 3).unwrap().unwrap(), b"333");
        let err = read_member(&dir.join("missing"), "one").unwrap_err();
        assert_eq!(err, "The saved bundle cannot be read.");
        std::fs::write(&path, b"").unwrap();
        assert!(read_member(&path, "one").is_err());
    }

    #[test]
    fn member_damage_and_disk_errors_stay_distinct() {
        use std::io::{Cursor, Error, ErrorKind, Read, Seek, SeekFrom};
        struct Unreadable(Cursor<Vec<u8>>, ErrorKind, u8);
        impl Read for Unreadable {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                if self.2 == 0 || self.2 == 1 && self.0.position() >= 31 {
                    Err(Error::from(self.1))
                } else {
                    self.0.read(out)
                }
            }
        }
        impl Seek for Unreadable {
            fn seek(&mut self, from: SeekFrom) -> std::io::Result<u64> {
                if self.2 == 2 {
                    Err(Error::from(self.1))
                } else {
                    self.0.seek(from)
                }
            }
        }
        let bytes = zip(&entries(&[("x", b"payload")]));
        for kind in [
            ErrorKind::TimedOut,
            ErrorKind::PermissionDenied,
            ErrorKind::Other,
        ] {
            for point in 0..3 {
                let mut file = Unreadable(Cursor::new(bytes.clone()), kind, point);
                assert!(matches!(
                    read_member_from(&mut file, bytes.len() as u64, "x"),
                    Err(MemberError::Io(error)) if error.kind() == kind
                ));
            }
        }
        let mut damaged = bytes.clone();
        damaged[31] ^= 1;
        assert!(matches!(
            read_member_from(&mut Cursor::new(damaged), bytes.len() as u64, "x"),
            Err(MemberError::Damaged)
        ));
        assert!(matches!(
            read_member_from(&mut Cursor::new(&bytes[..2]), 2, "x"),
            Err(MemberError::Damaged)
        ));
    }

    #[test]
    fn stored_member_agrees_with_read_member() {
        let dir = tmp_dir("member-agree");
        let path = dir.join("a.onshape-bundle");
        let bytes = zip(&entries(&[("a", b"AAA"), ("b", b"BB")]));
        std::fs::write(&path, &bytes).unwrap();
        for name in ["a", "b", "c"] {
            assert_eq!(
                stored_member(&bytes, name).unwrap().map(<[u8]>::to_vec),
                read_member(&path, name).unwrap()
            );
        }
    }

    #[test]
    fn a_file_is_added_where_it_belongs_and_never_twice() {
        let dir = tmp_dir("member-added");
        let path = dir.join("a.onshape-bundle");
        let bytes = zip(&entries(&[("a", b"old"), ("c", b"C")]));
        std::fs::write(&path, bytes).unwrap();
        let replaced = entries(&[("a", b"newer")]);
        let mut out = Vec::new();
        let added = Some(("c", "b", b"BB".as_slice()));
        rewrite(&path, &replaced, added, &mut out, &|| Ok(())).unwrap();
        let wanted = zip(&entries(&[("a", b"newer"), ("b", b"BB"), ("c", b"C")]));
        assert_eq!(out, wanted);
        // Before a file that is not there, or under a name that is taken.
        for (before, name) in [("d", "b"), ("c", "a")] {
            let mut out = Vec::new();
            let added = Some((before, name, b"BB".as_slice()));
            let result = rewrite(&path, &replaced, added, &mut out, &|| Ok(()));
            assert!(matches!(result, Err(MemberError::Damaged)));
            assert!(out.is_empty());
        }
    }

    #[test]
    fn saving_two_thousand_files_lists_existing_entries_only_once() {
        let dir = tmp_dir("name-scan-count");
        std::fs::write(dir.join("PART.STEP"), b"existing").unwrap();
        std::fs::write(dir.join("unrelated.txt"), b"existing").unwrap();
        LISTED_ENTRIES.with(|count| count.set(0));
        let mut names = OutputNames::new(&dir).unwrap();
        assert_eq!(names.output_path("Part", "step"), dir.join("Part (2).step"));
        assert_eq!(
            names.output_path("PART", "onshape-bundle"),
            dir.join("PART (3).onshape-bundle")
        );
        for i in 0..2_000 {
            let path = names.output_path(&format!("item-{i}"), "step");
            let mut pending = PendingFile::new(&path).unwrap();
            std::io::Write::write_all(pending.file(), b"export").unwrap();
            pending.commit_new(&path).unwrap();
        }
        LISTED_ENTRIES.with(|count| assert_eq!(count.get(), 2));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2_002);
    }

    #[test]
    fn a_name_without_a_file_is_free_again() {
        let dir = tmp_dir("name-given-back");
        let mut names = OutputNames::new(&dir).unwrap();
        for extension in ["step", "x_t"] {
            let wanted = dir.join(format!("Part.{extension}"));
            assert_eq!(names.output_path("Part", extension), wanted);
            names.give_back();
            assert_eq!(names.output_path("Part", extension), wanted);
        }
        let code = dir.join("Part.fs");
        assert_eq!(names.output_file("Part", Some("fs")), code);
        names.give_back();
        assert_eq!(names.output_file("Part", Some("fs")), code);
        // A file that is there keeps its name, and that of its pair, also in another case.
        assert_eq!(names.output_path("Part", "step"), dir.join("Part.step"));
        std::fs::write(dir.join("Part.step"), b"x").unwrap();
        std::fs::write(&code, b"x").unwrap();
        names.give_back();
        // Our own names are never given out.
        names.keep([name_key::key("State.json")]);
        for _ in 0..2 {
            let next = names.output_file("state", Some("json"));
            assert_eq!(next, dir.join("state (2).json"));
            names.give_back();
        }
        let next = names.output_path("PART", "onshape-bundle");
        assert_eq!(next, dir.join("PART (2).onshape-bundle"));
        let next = names.output_file("PART", Some("fs"));
        assert_eq!(next, dir.join("PART (2).fs"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_added_after_name_selection_is_never_overwritten() {
        let dir = tmp_dir("name-race");
        let mut names = OutputNames::new(&dir).unwrap();
        let path = names.output_path("Part", "step");
        let mut pending = PendingFile::new(&path).unwrap();
        std::io::Write::write_all(pending.file(), b"export").unwrap();
        std::fs::write(&path, b"external").unwrap();
        assert_eq!(
            pending.commit_new(&path).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"external");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1); // no temporary file is left
        assert_eq!(names.output_path("Part", "step"), dir.join("Part (2).step"));
        std::fs::write(dir.join("Other.step"), b"external").unwrap();
        assert_eq!(
            names.output_path("Other", "onshape-bundle"),
            dir.join("Other (2).onshape-bundle")
        );
    }

    #[test]
    fn output_names_get_numbered_suffixes_without_regard_to_case() {
        let dir = tmp_dir("names");
        let name = |ext: &str| output_path(&dir, "Part", ext).unwrap();
        assert_eq!(name("step"), dir.join("Part.step"));
        std::fs::write(dir.join("PART.STEP"), b"x").unwrap();
        assert_eq!(name("step"), dir.join("Part (2).step"));
        assert_eq!(name("onshape-bundle"), dir.join("Part (2).onshape-bundle"));
        // A bundle of the same stem blocks the STEP name too.
        std::fs::write(dir.join("part (2).onshape-bundle"), b"x").unwrap();
        assert_eq!(name("step"), dir.join("Part (3).step"));
        // A PDF collides only with another PDF.
        assert_eq!(name("pdf"), dir.join("Part.pdf"));
        std::fs::write(dir.join("PART.PDF"), b"x").unwrap();
        assert_eq!(name("pdf"), dir.join("Part (2).pdf"));
        // Other extensions and other stems do not collide.
        std::fs::write(dir.join("Other.txt"), b"x").unwrap();
        assert_eq!(
            output_path(&dir, "Other", "step").unwrap(),
            dir.join("Other.step")
        );
        let err = output_path(&dir.join("gone"), "Part", "step").unwrap_err();
        assert!(err.starts_with("Could not save the export."), "{err}");
    }

    #[test]
    fn collision_check_is_exact_on_stem_and_known_extensions() {
        assert!(output_collision("A", ["a.step"].into_iter()));
        assert!(output_collision("A", ["A.ONSHAPE-BUNDLE"].into_iter()));
        assert!(!output_collision(
            "A",
            ["a.txt", "a (2).step", "ab.step"].into_iter()
        ));
        assert!(!output_collision("A", std::iter::empty()));
    }

    #[test]
    fn canonical_and_case_equivalent_names_collide() {
        for (a, b) in [
            ("가", "가"),
            ("é", "e\u{301}"),
            ("Å", "Å"),
            ("Straße", "STRASSE"),
            ("Σ", "ς"),
            ("a\u{301}\u{323}", "a\u{323}\u{301}"),
        ] {
            assert_eq!(name_key::key(a), name_key::key(b));
            let dir = tmp_dir("unicode-collision");
            // Existing names may have been decomposed by the filesystem.
            std::fs::write(dir.join(format!("{a}.STEP")), b"existing").unwrap();
            assert_eq!(
                output_path(&dir, b, "onshape-bundle").unwrap(),
                dir.join(format!("{b} (2).onshape-bundle"))
            );
        }
    }

    #[test]
    fn safe_name_maps_characters_and_reserved_names() {
        assert_eq!(safe_name("Bracket v2 - Part_1.5"), "Bracket v2 - Part_1.5");
        assert_eq!(safe_name("a/b\\c:d*e?f\"g<h>i|j"), "a_b_c_d_e_f_g_h_i_j");
        assert_eq!(safe_name("  .name. "), "name");
        assert_eq!(safe_name("日本語 部品"), "日本語 部品");
        assert_eq!(safe_name(""), "onshape");
        assert_eq!(safe_name(" . . "), "onshape");
        for (input, want) in [
            ("CON", "_CON"),
            ("nul", "_nul"),
            ("Aux.txt", "_Aux.txt"),
            ("com1", "_com1"),
            ("LPT9", "_LPT9"),
            ("COM¹", "_COM¹"),
            ("com².txt", "_com².txt"),
            ("LPT³", "_LPT³"),
            ("AUX .txt", "_AUX .txt"),
            ("COM0", "COM0"),
            ("COM10", "COM10"),
            ("CONSOLE", "CONSOLE"),
        ] {
            assert_eq!(safe_name(input), want);
        }
        assert_eq!(safe_name(&"x".repeat(200)).len(), 80);
        assert_eq!(tab_file_stem("Doc", None, "Part"), "Doc - Part");
        let in_workspace = |workspace| tab_file_stem("Doc", Some(workspace), "Part");
        assert_eq!(in_workspace("a/b "), "Doc - workspace a_b - Part");
        assert_eq!(in_workspace(" "), "Doc - workspace without a name - Part");
        // All three parts of a long name can still be read.
        for long in ["x".repeat(200), "界".repeat(80)] {
            let stem = tab_file_stem(&long, Some(&long), "Part");
            assert!(stem.chars().count() <= 80 && stem.len() <= 160, "{stem}");
            assert!(stem.contains(" - workspace "), "{stem}");
            assert!(stem.ends_with(" - Part"), "{stem}");
        }
        // Truncation never leaves a trailing dot or space.
        let name = format!("{}. . .tail", "x".repeat(78));
        assert_eq!(safe_name(&name), "x".repeat(78));
    }

    #[test]
    fn windows_paths_become_extended_paths() {
        for (input, want) in [
            (r"C:\Exports", r"\\?\C:\Exports"),
            ("C:/Exports/Sub", r"\\?\C:\Exports\Sub"),
            (r"\\server\share\dir", r"\\?\UNC\server\share\dir"),
            (r"\\?\C:\Exports", r"\\?\C:\Exports"),
            (r"\\?\UNC\server\share", r"\\?\UNC\server\share"),
            (r"D:\trailing. ", r"\\?\D:\trailing. "),
        ] {
            assert_eq!(windows_output_path(input).unwrap(), want, "{input}");
        }
        for bad in [
            "",
            "relative",
            r"C:",
            r"C:folder",
            r"1:\x",
            r"\\server",
            r"\\server\",
            r"\\\share",
        ] {
            assert_eq!(
                windows_output_path(bad).unwrap_err(),
                "Choose an absolute drive or shared folder path.",
                "{bad}"
            );
        }
    }

    #[test]
    fn save_error_passes_the_limit_message_through_and_classifies_the_rest() {
        let limit = format!("{} more", fetch::LIMIT_REACHED);
        assert_eq!(save_error(&limit), limit);
        for e in [
            "File too large (os error 27)",
            "x (os error 27)",
            "x (os error 223)",
        ] {
            assert!(save_error(e).contains("FAT32"), "{e}");
        }
        assert_eq!(
            save_error("No space left on device (os error 28)"),
            disk::FULL
        );
        let other = save_error("Permission denied (os error 13)");
        assert!(!other.contains("FAT32"));
        assert!(other.contains("free space"));
        assert!(other.starts_with("Could not save the export."));
        assert!(other.ends_with("(Permission denied (os error 13))"));
    }

    #[test]
    fn display_path_strips_only_the_extended_prefix() {
        assert_eq!(display_path(Path::new("/a/b")), Path::new("/a/b"));
        assert_eq!(display_path(Path::new(r"\\?\D:\x")), Path::new(r"D:\x"));
        assert_eq!(
            display_path(Path::new(r"\\?\UNC\h\s\x")),
            Path::new(r"\\h\s\x")
        );
        assert_eq!(display_path(Path::new(r"\\h\s")), Path::new(r"\\h\s"));
    }
}
