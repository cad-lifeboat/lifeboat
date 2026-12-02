use super::*;

// POST /assemblies/d/{did}/{w|v}/{wvid}/e/{eid}/translations.
// This request shape is verified against Onshape only during a real export.
fn translate(
    f: &mut Fetcher<'_>,
    link: &Link,
    eid: &str,
    file: &mut std::fs::File,
    clock: &dyn Clock,
) -> Result<(), String> {
    let started = clock.now();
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
    loop {
        if clock.now().duration_since(started).unwrap_or_default() >= Duration::from_secs(600) {
            return Err(" Translation timed out after 10 minutes. Try again.".into());
        }
        if job["requestState"] != "ACTIVE" {
            break;
        }
        let id = job["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or(" Onshape did not provide a translation job id.")?
            .to_owned();
        f.sleep(Duration::from_secs(2))?;
        job = f.json("GET", &format!("/translations/{id}"), "", None)?;
    }
    let ids = job["resultExternalDataIds"].as_array();
    if job["requestState"] != "DONE" {
        return Err(job["requestState"]
            .as_str()
            .map(|s| format!(" (Onshape answered {s})"))
            .unwrap_or_default());
    }
    if ids.is_none_or(|ids| ids.len() != 1) {
        return Err(" Onshape did not provide one STEP result.".into());
    }
    let id = ids.unwrap()[0]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or(" Onshape did not provide one STEP result.")?;
    f.download(
        &format!("/documents/d/{}/externaldata/{}", link.document_id, id),
        file,
    )?;
    if file
        .metadata()
        .map_err(|_| " Could not check the STEP file.")?
        .len()
        == 0
    {
        return Err(" Onshape returned an empty STEP file.".into());
    }
    Ok(())
}

pub(crate) fn save(
    f: &mut Fetcher<'_>,
    link: &Link,
    name: &str,
    tab: &Value,
    opts: &Options,
    clock: &dyn Clock,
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
    translate(f, link, tab["id"].as_str().unwrap_or(""), pending.file(), clock)
        .map_err(|e| format!("Onshape could not export the assembly {tab_name} to STEP. Check that the assembly has no errors and that you can open all referenced documents, then try again. {}", e.trim()))?;

    // A workspace edited during the export is not a failure: the record keeps the revision the export
    // started from, so the next run sees the newer one and exports again.
    f.check()?;
    pending
        .commit(&path)
        .map_err(|_| "Could not save the STEP file in the chosen folder.")?;
    Ok(path)
}
