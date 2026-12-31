use super::*;
use std::io::{Read, Seek};

/// Larger files are kept without being read: an empty assembly takes a few thousand bytes.
const LIMIT: u64 = 64 * 1024;

/// What a STEP file may hold and still be without a shape: names, dates, units, and the origin.
/// Any other entry keeps the file.
const WITHOUT_SHAPE: &[&str] = &[
    "APPLICATION_CONTEXT",
    "APPLICATION_PROTOCOL_DEFINITION",
    "APPLIED_DATE_AND_TIME_ASSIGNMENT",
    "APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT",
    "AXIS2_PLACEMENT_3D",
    "CALENDAR_DATE",
    "CARTESIAN_POINT",
    "CONVERSION_BASED_UNIT",
    "COORDINATED_UNIVERSAL_TIME_OFFSET",
    "DATE_AND_TIME",
    "DATE_TIME_ROLE",
    "DESIGN_CONTEXT",
    "DIMENSIONAL_EXPONENTS",
    "DIRECTION",
    "DRAUGHTING_MODEL",
    "GEOMETRIC_REPRESENTATION_CONTEXT",
    "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT",
    "GLOBAL_UNIT_ASSIGNED_CONTEXT",
    "LENGTH_MEASURE_WITH_UNIT",
    "LENGTH_UNIT",
    "LOCAL_TIME",
    "MAPPED_ITEM",
    "MASS_UNIT",
    "MEASURE_WITH_UNIT",
    "MECHANICAL_CONTEXT",
    "NAMED_UNIT",
    "ORGANIZATION",
    "PERSON",
    "PERSON_AND_ORGANIZATION",
    "PERSON_AND_ORGANIZATION_ROLE",
    "PLANE_ANGLE_MEASURE_WITH_UNIT",
    "PLANE_ANGLE_UNIT",
    "PRODUCT",
    "PRODUCT_CATEGORY",
    "PRODUCT_CATEGORY_RELATIONSHIP",
    "PRODUCT_CONTEXT",
    "PRODUCT_DEFINITION",
    "PRODUCT_DEFINITION_CONTEXT",
    "PRODUCT_DEFINITION_FORMATION",
    "PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE",
    "PRODUCT_DEFINITION_SHAPE",
    "PRODUCT_RELATED_PRODUCT_CATEGORY",
    "REPRESENTATION_CONTEXT",
    "REPRESENTATION_MAP",
    "SHAPE_DEFINITION_REPRESENTATION",
    "SHAPE_REPRESENTATION",
    "SI_UNIT",
    "SOLID_ANGLE_UNIT",
    "UNCERTAINTY_MEASURE_WITH_UNIT",
];

/// Whether a STEP file is whole and holds one product with no shape and nothing placed in it, as
/// Onshape writes for an assembly tab with nothing in it. Anything unclear is not empty.
pub(crate) fn is_empty_step(data: &[u8]) -> bool {
    let Some(statements) = statements(data) else {
        return false;
    };
    if statements.first().is_none_or(|s| s != "ISO-10303-21")
        || statements.last().is_none_or(|s| s != "END-ISO-10303-21")
    {
        return false;
    }
    let Some(start) = statements.iter().position(|s| s == "DATA") else {
        return false;
    };
    let entities = &statements[start + 1..];
    // One data section, with only the end of the file after it.
    let Some(end) = entities.iter().position(|s| s == "ENDSEC") else {
        return false;
    };
    if end + 2 != entities.len() {
        return false;
    }
    let (mut products, mut origins, mut shown) = (0, HashSet::new(), Vec::new());
    for statement in &entities[..end] {
        let Some((id, body)) = statement.split_once('=') else {
            return false;
        };
        let Some((names, listed)) = entity(body) else {
            return false;
        };
        if !id.starts_with('#')
            || names.is_empty()
            || !names.iter().all(|name| WITHOUT_SHAPE.contains(name))
        {
            return false;
        }
        match names[..] {
            ["PRODUCT"] => products += 1,
            ["AXIS2_PLACEMENT_3D"] => {
                origins.insert(id);
            }
            ["SHAPE_REPRESENTATION"] => shown.extend(listed),
            _ if names.contains(&"SHAPE_REPRESENTATION") => return false,
            _ => {}
        }
    }
    // A point listed as a shape of its own is geometry.
    products == 1 && shown.iter().all(|item| origins.contains(item))
}

/// The statements of a STEP file, without spaces, comments, and what its strings say. None when a
/// string, a comment, or the last statement has no end.
fn statements(data: &[u8]) -> Option<Vec<String>> {
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut bytes = data.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        match byte {
            // A doubled quote inside a string reads as the end of one and the start of the next.
            b'\'' => {
                bytes.find(|&next| next == b'\'')?;
                current.push('\'');
            }
            b'/' if bytes.peek() == Some(&b'*') => {
                bytes.next();
                let mut previous = 0;
                bytes
                    .find(|&next| std::mem::replace(&mut previous, next) == b'*' && next == b'/')?;
            }
            b';' => statements.push(std::mem::take(&mut current)),
            byte if byte.is_ascii_whitespace() => {}
            byte => current.push(char::from(byte)),
        }
    }
    current.is_empty().then_some(statements)
}

/// The names of one entity, and the references in its lists.
fn entity(body: &str) -> Option<(Vec<&str>, Vec<&str>)> {
    // An entity of several parts has them in parentheses: their names are one level down.
    let level = usize::from(body.starts_with('('));
    let (mut names, mut listed) = (Vec::new(), Vec::new());
    let (mut depth, mut word) = (0_usize, 0);
    if !body.is_ascii() {
        return None;
    }
    for (at, c) in body.char_indices() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '#') {
            continue;
        }
        let token = &body[word..at];
        word = at + 1;
        if c == '(' && depth == level && !token.is_empty() {
            names.push(token);
        }
        if depth > 1 && token.starts_with('#') {
            listed.push(token);
        }
        match c {
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    (depth == 0 && body.ends_with(')')).then_some((names, listed))
}

pub(crate) fn empty_file(file: &mut std::fs::File) -> bool {
    let mut data = Vec::new();
    file.rewind().is_ok()
        && file.take(LIMIT + 1).read_to_end(&mut data).is_ok()
        && data.len() as u64 <= LIMIT
        && is_empty_step(&data)
}

/// What is asked for when an assembly is exported to STEP.
pub(crate) fn step_request() -> Value {
    json!({
        "formatName": "STEP", "storeInDocument": false, "notifyUser": false,
        "triggerAutoDownload": false, "includeExportIds": false,
        "stepVersionString": "AP242", "stepUnit": "METER"
    })
}

// POST /assemblies/d/{did}/{w|v}/{wvid}/e/{eid}/translations.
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
            "/assemblies/d/{}/{kind}/{at}/e/{eid}/translations",
            link.document_id
        ),
        step_request(),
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
) -> Result<Option<PathBuf>, String> {
    let tab_name = tab["name"].as_str().unwrap_or("Assembly");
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
) -> Result<Option<PathBuf>, String> {
    let tab_name = tab["name"].as_str().unwrap_or("Assembly");
    let path = f.output_path(&opts.out_dir, stem, "step")?;
    let mut pending =
        PendingFile::new(&path).map_err(|e| format!("Could not save the STEP file: {e}"))?;
    translate(f, link, tab["id"].as_str().unwrap_or(""), pending.file())
        .map_err(|e| if fetch::ends_run(&e) { e } else { format!("Onshape could not export the assembly {tab_name} to STEP. Check that the assembly has no errors and that you can open all referenced documents, then try again. {}", e.trim()) })?;

    let empty = empty_file(pending.file());

    bundle::still_at(f, link, mid)?;
    f.check()?;
    // Dropping the temporary file removes it.
    if empty {
        return Ok(None);
    }
    f.publish(vec![(pending, path.clone())])
        .map_err(bundle::save_error)?;
    Ok(Some(path))
}
