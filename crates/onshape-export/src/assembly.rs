use super::*;

// POST /assemblies/d/{did}/{w|v}/{wvid}/e/{eid}/translations.
// This request shape is verified against Onshape only during a real export.
fn translate(
    f: &mut Fetcher<'_>,
    link: &Link,
    eid: &str,
    file: &mut std::fs::File,
) -> Result<(), String> {
    let mut job = f.json(
        "POST",
        &format!(
            "/assemblies/d/{}/{}/{}/e/{eid}/translations",
            link.document_id, link.kind, link.workspace_or_version_id
        ),
        "",
        Some(json!({
            "formatName": "STEP", "storeInDocument": false, "notifyUser": false,
            "triggerAutoDownload": false, "includeExportIds": false,
            "stepVersionString": "AP242", "stepUnit": "METER"
        })),
    )?;
    let mut polls = 0;
    while job["requestState"] == "ACTIVE" && polls < 20 {
        polls += 1;
        let id = job["id"].as_str().unwrap_or("");
        job = f.json("GET", &format!("/translations/{id}"), "", None)?;
    }
    let ids = job["resultExternalDataIds"].as_array();
    if job["requestState"] != "DONE" || ids.is_none_or(|ids| ids.len() != 1) {
        return Err(job["requestState"]
            .as_str()
            .map(|s| format!(" (Onshape answered {s})"))
            .unwrap_or_default());
    }
    f.download(
        &format!(
            "/documents/d/{}/externaldata/{}",
            link.document_id,
            ids.unwrap()[0].as_str().unwrap_or("")
        ),
        file,
    )
}

pub(crate) fn save(
    f: &mut Fetcher<'_>,
    link: &Link,
    name: &str,
    tab: &Value,
    opts: &Options,
) -> Result<PathBuf, String> {
    let tab_name = tab["name"].as_str().unwrap_or("Assembly");
    let stem = bundle::safe_name(&format!("{name} - {tab_name}"));
    let mut path = opts.out_dir.join(format!("{stem}.step"));
    let mut n = 2;
    while path.exists() || path.with_extension("onshape-bundle").exists() {
        path = opts.out_dir.join(format!("{stem} ({n}).step"));
        n += 1;
    }
    let mut pending =
        PendingFile::new(&path).map_err(|e| format!("Could not save the STEP file: {e}"))?;
    translate(f, link, tab["id"].as_str().unwrap_or(""), pending.file())
        .map_err(|e| format!("Onshape could not export the assembly {tab_name} to STEP. Check that the assembly has no errors, then try again.{e}"))?;
    f.check()?;
    pending
        .commit(&path)
        .map_err(|_| "Could not save the STEP file in the chosen folder.")?;
    Ok(path)
}
