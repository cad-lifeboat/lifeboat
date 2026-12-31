//! Save one drawing tab as a PDF.
use super::*;
use std::io::{Read, Seek, SeekFrom};

/// Whether a row of the document's tab list is a drawing: either an application tab with the
/// drawing data type, or the plain DRAWING type. Both are accepted until a real export shows
/// which one Onshape sends.
pub(crate) fn is_drawing(tab: &Value) -> bool {
    tab["elementType"] == "DRAWING"
        || (tab["elementType"] == "APPLICATION" && tab["dataType"] == "onshape-app/drawing")
}

/// The first and last `len` bytes of a file, without reading the middle.
pub(crate) fn ends(file: &mut std::fs::File, len: u64) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
    let size = file.metadata()?.len();
    let (mut head, mut tail) = (Vec::new(), Vec::new());
    file.rewind()?;
    file.by_ref().take(len).read_to_end(&mut head)?;
    file.seek(SeekFrom::Start(size.saturating_sub(len)))?;
    file.take(len).read_to_end(&mut tail)?;
    Ok((head, tail))
}

/// Check the start and end of a PDF. Only whitespace may follow the end marker.
pub(crate) fn valid_pdf(file: &mut std::fs::File) -> bool {
    ends(file, 1024).is_ok_and(|(head, tail)| {
        head.starts_with(b"%PDF-") && tail.trim_ascii_end().ends_with(b"%%EOF")
    })
}

/// What is asked for when a drawing is translated to PDF, DWG, or DXF.
pub(crate) fn request(format: &str) -> Value {
    json!({
        "formatName": format, "storeInDocument": false, "notifyUser": false,
        "triggerAutoDownload": false, "currentSheetOnly": false
    })
}

// POST /drawings/d/{did}/{w|v}/{wvid}/e/{eid}/translations.
// This request shape is verified against Onshape only during a real export.
fn translate(
    f: &mut Fetcher<'_>,
    link: &Link,
    eid: &str,
    file: &mut std::fs::File,
) -> Result<(), String> {
    let (kind, at) = link.workspace_or_version();
    translation::run(
        f,
        &link.document_id,
        &format!(
            "/drawings/d/{}/{kind}/{at}/e/{eid}/translations",
            link.document_id
        ),
        request("PDF"),
        "PDF",
        file,
    )?;
    if !valid_pdf(file) {
        return Err(" Onshape sent a damaged PDF file, so it was not saved.".into());
    }
    Ok(())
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
    let tab_name = tab["name"].as_str().unwrap_or("Drawing");
    let stem = folders::stem(opts.own_folder, name, workspace, tab_name);
    save_as(f, link, mid, &stem, tab, opts)
}

/// The same under a given file name, without its extension.
pub(crate) fn save_as(
    f: &mut Fetcher<'_>,
    link: &Link,
    mid: &str,
    stem: &str,
    tab: &Value,
    opts: &Options,
) -> Result<PathBuf, String> {
    let tab_name = tab["name"].as_str().unwrap_or("Drawing");
    let path = f.output_path(&opts.out_dir, stem, "pdf")?;
    let mut pending =
        PendingFile::new(&path).map_err(|e| format!("Could not save the PDF file: {e}"))?;
    translate(f, link, tab["id"].as_str().unwrap_or(""), pending.file()).map_err(|e| {
        if fetch::ends_run(&e) {
            e
        } else {
            format!("Onshape could not export the drawing {tab_name} to PDF. Check that the drawing opens in Onshape without errors, then try again. {}", e.trim())
        }
    })?;

    bundle::still_at(f, link, mid)?;
    f.check()?;
    f.publish(vec![(pending, path.clone())])
        .map_err(bundle::save_error)?;
    Ok(path)
}
