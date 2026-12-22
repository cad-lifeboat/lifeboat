//! Ask Onshape for one translated file, wait for it, and download it.
use super::*;

/// POST `path`, poll the job it starts, and stream its single result into `file`.
/// `format` names the file kind in messages.
pub(crate) fn run(
    f: &mut Fetcher<'_>,
    document: &str,
    path: &str,
    body: Value,
    format: &str,
    file: &mut std::fs::File,
    clock: &dyn Clock,
) -> Result<(), String> {
    let mut job = f.json("POST", path, "", Some(body))?;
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
        return Err(format!(" Onshape did not provide one {format} result."));
    }
    let id = ids.unwrap()[0]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| format!(" Onshape did not provide one {format} result."))?;
    f.download(&format!("/documents/d/{document}/externaldata/{id}"), file)
        .map_err(bundle::save_error)?;
    if file
        .metadata()
        .map_err(|_| format!(" Could not check the {format} file."))?
        .len()
        == 0
    {
        return Err(format!(" Onshape returned an empty {format} file."));
    }
    Ok(())
}
