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
) -> Result<(), String> {
    let job = f.json("POST", path, "", Some(body))?;
    let job = f.translated(job)?;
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
