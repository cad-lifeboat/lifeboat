//! Uploaded files ("blob" tabs), saved as they are, and the tab types this app does not save.
use super::*;

/// The file's own name as a safe stem and extension. The extension is kept apart so that
/// shortening a long name or numbering a duplicate never changes the file type.
fn file_name(name: &str) -> (String, Option<String>) {
    if let Some((stem, extension)) = split_extension(name.trim()) {
        return (bundle::safe_name(stem), Some(extension.to_owned()));
    }
    // Our own unfinished files end like this, and a later run removes those.
    let safe = bundle::safe_name(&name.replace(".tmp-", "_tmp-"));
    // Only the safe form of a name such as "Part.step." or a very long one can end in an extension.
    match split_extension(&safe) {
        Some((stem, extension)) => (bundle::safe_name(stem), Some(extension.to_owned())),
        None => (safe, None),
    }
}
/// The same for a file of a workspace beside the default one: the name of the workspace is added.
fn file_name_in(workspace: &str, name: &str) -> (String, Option<String>) {
    let (stem, extension) = file_name(name);
    let label = bundle::workspace_label(workspace);
    let stem = bundle::joined_name([stem.as_str(), label.as_str()]);
    if extension.is_some() {
        return (stem, extension);
    }
    // The end of the name is now that of the workspace, so look at it as at a file name.
    file_name(&stem)
}
/// The file of a named version: the names of the document and the version come first. No
/// document: the file is in its folder.
pub(crate) fn version_file_name(
    document: Option<&str>,
    version: &str,
    name: &str,
) -> (String, Option<String>) {
    let (stem, extension) = file_name(name);
    let stem = match document {
        Some(document) => bundle::joined_name([document, version, stem.as_str()]),
        None => bundle::joined_name([version, stem.as_str()]),
    };
    if extension.is_some() {
        return (stem, extension);
    }
    file_name(&stem)
}
fn split_extension(name: &str) -> Option<(&str, &str)> {
    name.rsplit_once('.').filter(|(stem, extension)| {
        !stem.trim_matches(['.', ' ']).is_empty()
            && (1..=16).contains(&extension.len())
            && extension.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// Keys of the names this export writes itself in the output folder, maybe only later.
fn own_names(opts: &Options) -> Vec<String> {
    let state = opts.state_file.as_deref();
    let journal = state.map(resume::journal);
    let limits = state.map(limits::file);
    let documents = state.map(document_info::record_file);
    let names = state.map(summary_page::names_file);
    let versions = state.map(named_versions::list_file);
    let beside = [
        ".configurations",
        ".definitions",
        ".drawings",
        ".empty",
        ".folders",
        ".lock",
        ".parts",
        ".recent",
        ".shapes",
    ]
    .map(|suffix| {
        state.map(|state| {
            let mut name = state.as_os_str().to_os_string();
            name.push(suffix);
            PathBuf::from(name)
        })
    });
    [
        Some(Path::new("lifeboat-onshape.log")),
        Some(Path::new(run_log::FAILED_LIST)),
        state,
        journal.as_deref(),
        limits.as_deref(),
        documents.as_deref(),
        names.as_deref(),
        versions.as_deref(),
    ]
    .into_iter()
    .chain(beside.iter().map(Option::as_deref))
    .flatten()
    .filter_map(Path::file_name)
    .map(|name| name_key::key(&name.to_string_lossy()))
    .collect()
}

pub(crate) fn save(
    f: &mut Fetcher<'_>,
    link: &Link,
    mid: &str,
    workspace: Option<&str>,
    tab: &Value,
    opts: &Options,
) -> Result<(PathBuf, u64), String> {
    let name = tab["name"].as_str().unwrap_or("file");
    let (stem, extension) = match workspace {
        Some(workspace) => file_name_in(workspace, name),
        None => file_name(name),
    };
    save_as(f, link, mid, &stem, extension.as_deref(), tab, opts)
}

/// The same under a given file name.
pub(crate) fn save_as(
    f: &mut Fetcher<'_>,
    link: &Link,
    mid: &str,
    stem: &str,
    extension: Option<&str>,
    tab: &Value,
    opts: &Options,
) -> Result<(PathBuf, u64), String> {
    let eid = tab["id"].as_str().filter(|id| !id.is_empty()).ok_or(
        "Onshape did not identify the uploaded file. Open it in Onshape to check that it loads, then try again.",
    )?;
    let own = own_names(opts);
    let path = loop {
        let path = f.output_file(&opts.out_dir, stem, extension)?;
        let key = name_key::key(&path.file_name().unwrap_or_default().to_string_lossy());
        if !own.contains(&key) {
            break path;
        }
    };
    let mut pending = PendingFile::new(&path).map_err(bundle::save_error)?;
    f.download(
        &format!(
            "/blobelements/d/{}/{}/{}/e/{eid}",
            link.document_id, link.kind, link.workspace_or_version_id
        ),
        pending.file(),
    )
    .map_err(|e| {
        // Keep Onshape's own refusals as they are: the caller tells them apart by their text.
        if e.starts_with("Could not save the download") {
            bundle::save_error(e)
        } else {
            e
        }
    })?;
    let size = pending.file().metadata().map_err(bundle::save_error)?.len();
    bundle::still_at(f, link, mid)?;
    f.check()?;
    pending.commit_new(&path).map_err(bundle::save_error)?;
    Ok((path, size))
}

/// A short fixed-form word for a tab's type, safe for the log.
pub(crate) fn tab_type(tab: &Value) -> String {
    let kind = tab["elementType"].as_str().unwrap_or("");
    let known = match kind {
        "FEATURESTUDIO" => "feature_studio",
        "VARIABLESTUDIO" => "variable_studio",
        "BILLOFMATERIALS" => "bill_of_materials",
        "APPLICATION"
            if tab["dataType"]
                .as_str()
                .is_some_and(|data| data.ends_with("/drawing")) =>
        {
            "drawing"
        }
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    let word: String = kind
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(40)
        .collect();
    if word.is_empty() {
        "unknown".into()
    } else {
        word.to_ascii_lowercase()
    }
}

/// "2 drawing tabs and 1 feature studio tab", or empty when everything was saved.
pub fn not_saved_text(counts: &std::collections::BTreeMap<String, usize>) -> String {
    let parts: Vec<String> = counts
        .iter()
        .map(|(kind, count)| {
            format!(
                "{count} {} tab{}",
                kind.replace('_', " "),
                if *count == 1 { "" } else { "s" }
            )
        })
        .collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    join_list(&parts, "and")
}

#[cfg(test)]
mod workspace_name_tests {
    use super::*;

    #[test]
    fn the_workspace_is_in_the_name_and_never_changes_the_file_type() {
        for (workspace, name, stem, extension) in [
            ("B", "notes.txt", "notes - workspace B", Some("txt")),
            ("v1.2", "notes.txt", "notes - workspace v1.2", Some("txt")),
            ("a/b", "LICENSE", "LICENSE - workspace a_b", None),
            // Without a type of its own, the end of the name counts as one, as in file_name.
            ("x.step", "LICENSE", "LICENSE - workspace x", Some("step")),
            (
                "x.tmp-1-2",
                "LICENSE",
                "LICENSE - workspace x_tmp-1-2",
                None,
            ),
        ] {
            let wanted = (stem.to_owned(), extension.map(str::to_owned));
            assert_eq!(file_name_in(workspace, name), wanted);
        }
        let long = "x".repeat(200);
        let (stem, extension) = file_name_in(&long, &format!("{long}.txt"));
        assert!(stem.contains("x - workspace x") && stem.len() <= 80);
        assert_eq!(extension.as_deref(), Some("txt"));
    }
}

#[cfg(test)]
mod own_names_tests {
    use super::*;

    #[test]
    fn every_file_beside_the_progress_file_is_a_name_of_the_export() {
        let mut opts = Options::new("profile".into(), "out".into());
        opts.state_file = Some("out/state.json".into());
        let own = own_names(&opts);
        for suffix in [
            "",
            ".configurations",
            ".definitions",
            ".documents",
            ".drawings",
            ".empty",
            ".folders",
            ".limits",
            ".lock",
            ".names",
            ".parts",
            ".recent",
            ".rename",
            ".shapes",
            ".versions",
        ] {
            let name = name_key::key(&format!("state.json{suffix}"));
            assert!(own.contains(&name), "{suffix}");
        }
    }
}
