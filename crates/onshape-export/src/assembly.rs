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
    let mut worked = Duration::ZERO;
    while job["requestState"] == "ACTIVE" {
        if worked >= Duration::from_secs(600) {
            return Err(" Translation timed out after 10 minutes. Try again.".into());
        }
        let id = job["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or(" Onshape did not provide a translation job id.")?
            .to_owned();
        let asked = clock.now();
        f.sleep(Duration::from_secs(2))?;
        job = f.json("GET", &format!("/translations/{id}"), "", None)?;
        // A long wait before the answer (a limit, a sign-in, no connection) is not Onshape's time.
        let answered = clock.now().duration_since(asked).unwrap_or_default();
        worked += answered.min(Duration::from_secs(60));
    }
    let ids = job["resultExternalDataIds"].as_array();
    if job["requestState"] != "DONE" {
        return Err(fetch::translation_failure(&job));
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
    )
    .map_err(bundle::save_error)?;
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
    let path = f.output_path(&opts.out_dir, &stem, "step")?;
    let mut pending =
        PendingFile::new(&path).map_err(|e| format!("Could not save the STEP file: {e}"))?;
    translate(f, link, tab["id"].as_str().unwrap_or(""), pending.file(), clock)
        .map_err(|e| if fetch::ends_run(&e) { e } else { format!("Onshape could not export the assembly {tab_name} to STEP. Check that the assembly has no errors and that you can open all referenced documents, then try again. {}", e.trim()) })?;

    // A workspace edited during the export is not a failure: the record keeps the revision the export
    // started from, so the next run sees the newer one and exports again.
    f.check()?;
    pending.commit_new(&path).map_err(bundle::save_error)?;
    Ok(path)
}
