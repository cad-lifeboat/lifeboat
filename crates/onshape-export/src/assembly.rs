use super::*;

// POST /assemblies/d/{did}/{w|v}/{wvid}/e/{eid}/translations.
// This request shape is verified against Onshape only during a real export.
fn translate(
    f: &mut Fetcher<'_>,
    link: &Link,
    eid: &str,
    file: &mut std::fs::File,
) -> Result<(), String> {
    translation::run(
        f,
        &link.document_id,
        &format!(
            "/assemblies/d/{}/{}/{}/e/{eid}/translations",
            link.document_id, link.kind, link.workspace_or_version_id
        ),
        json!({
            "formatName": "STEP", "storeInDocument": false, "notifyUser": false,
            "triggerAutoDownload": false, "includeExportIds": false,
            "stepVersionString": "AP242", "stepUnit": "METER"
        }),
        "STEP",
        file,
    )
}

pub(crate) fn save(
    f: &mut Fetcher<'_>,
    link: &Link,
    mid: &str,
    name: &str,
    workspace: Option<&str>,
    tab: &Value,
    opts: &Options,
) -> Result<PathBuf, String> {
    let tab_name = tab["name"].as_str().unwrap_or("Assembly");
    let stem = bundle::tab_file_stem(name, workspace, tab_name);
    let path = f.output_path(&opts.out_dir, &stem, "step")?;
    let mut pending =
        PendingFile::new(&path).map_err(|e| format!("Could not save the STEP file: {e}"))?;
    translate(f, link, tab["id"].as_str().unwrap_or(""), pending.file())
        .map_err(|e| if fetch::ends_run(&e) { e } else { format!("Onshape could not export the assembly {tab_name} to STEP. Check that the assembly has no errors and that you can open all referenced documents, then try again. {}", e.trim()) })?;

    bundle::still_at(f, link, mid)?;
    f.check()?;
    pending.commit_new(&path).map_err(bundle::save_error)?;
    Ok(path)
}
