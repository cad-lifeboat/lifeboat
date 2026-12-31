//! Feature Studios and Variable Studios. A Feature Studio is code a person wrote, saved as a `.fs`
//! file with the text exactly as Onshape has it. A Variable Studio is saved as the JSON with its
//! variables. Both come after all shapes, drawings, and files, and before the histories.
//!
//! Their records in the progress file are those of uploaded files: any version of the app checks
//! only that the file is there with its size, and never reads it as a bundle or STEP file.
use super::*;
use std::io::Write;

/// After this many refusals or failures in a row, no more of one kind are asked for in this run.
const GIVE_UP_AFTER: usize = 5;

/// Onshape's `elementType` of the tabs saved here.
pub(crate) fn is_studio_kind(kind: &str) -> bool {
    matches!(kind, "FEATURESTUDIO" | "VARIABLESTUDIO")
}

pub(crate) fn is_studio(tab: &Value) -> bool {
    tab["elementType"].as_str().is_some_and(is_studio_kind)
}

/// Which of the two kinds a studio tab is.
pub(crate) fn kind(tab: &Value) -> Kind {
    if tab["elementType"] == "VARIABLESTUDIO" {
        Kind::VariableStudios
    } else {
        Kind::FeatureStudios
    }
}

/// Failures in a row for each of the two kinds of studios.
#[derive(Default)]
pub(crate) struct Refused([usize; 2]);

impl Refused {
    /// [`save_as`], but not asked for after too many failures of this kind in a row. A failure here
    /// never stops the export: the histories still follow.
    pub(crate) fn save(
        &mut self,
        f: &mut Fetcher<'_>,
        link: &Link,
        mid: &str,
        stem: &str,
        tab: &Value,
        opts: &Options,
    ) -> Result<PathBuf, String> {
        let kind = usize::from(tab["elementType"] == "VARIABLESTUDIO");
        let what = ["Feature Studios", "Variable Studios"][kind];
        if self.0[kind] >= GIVE_UP_AFTER {
            return Err(format!(
                "Not asked for: {GIVE_UP_AFTER} {what} in a row could not be saved. A later run tries again."
            ));
        }
        let error = match save_as(f, link, mid, stem, tab, opts) {
            Ok(path) => {
                self.0[kind] = 0;
                return Ok(path);
            }
            Err(error) => error,
        };
        // How strictly Onshape limits these is not known. A limit of theirs ends only them.
        let limited = [Kind::FeatureStudios, Kind::VariableStudios][kind];
        if let Some(message) = kinds::limit(limited, &error) {
            self.0[kind] = GIVE_UP_AFTER;
            return Err(message.into());
        }
        // A disk that fails says nothing about studios.
        if !fetch::ends_run(&error) && disk::trouble(&error).is_none() {
            self.0[kind] += 1;
        }
        Err(error)
    }

    /// The last refusal was about a document of somebody else, which says nothing about others.
    pub(crate) fn uncount(&mut self, tab: &Value) {
        let kind = usize::from(tab["elementType"] == "VARIABLESTUDIO");
        self.0[kind] = self.0[kind].saturating_sub(1);
    }
}

/// Asks for one studio and saves it as a new file with this name, without its extension.
pub(crate) fn save_as(
    f: &mut Fetcher<'_>,
    link: &Link,
    mid: &str,
    stem: &str,
    tab: &Value,
    opts: &Options,
) -> Result<PathBuf, String> {
    let eid = tab["id"].as_str().filter(|id| !id.is_empty()).ok_or(
        "Onshape did not identify this tab. Open it in Onshape to check that it loads, then try again.",
    )?;
    let (data, extension) = if tab["elementType"] == "VARIABLESTUDIO" {
        let (kind, at) = link.workspace_or_version();
        let path = format!(
            "/variables/d/{}/{kind}/{at}/e/{eid}/variables",
            link.document_id
        );
        let answer = f.json("GET", &path, "", None)?;
        let data = serde_json::to_vec_pretty(&answer).map_err(bundle::save_error)?;
        (data, "variables.json")
    } else {
        let path = format!("/featurestudios/d/{}/m/{mid}/e/{eid}", link.document_id);
        let mut answer = f.json("GET", &path, "", None)?;
        let Some(Value::String(text)) = answer.get_mut("contents").map(Value::take) else {
            return Err("Onshape sent no text for this Feature Studio. Open it in Onshape to check that it loads, then try again.".into());
        };
        (text.into_bytes(), "fs")
    };
    f.check()?;
    let path = f.output_file(&opts.out_dir, stem, Some(extension))?;
    PendingFile::new(&path)
        .and_then(|mut pending| {
            pending.file().write_all(&data)?;
            f.publish(vec![(pending, path.clone())])
        })
        .map_err(bundle::save_error)?;
    Ok(path)
}
