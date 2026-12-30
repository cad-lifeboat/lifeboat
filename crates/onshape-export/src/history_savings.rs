//! Fewer of the requests that Onshape gives out slowly: the feature list and the faces and edges
//! (`featurescript`) of a Part Studio. A history is never made weaker for it. What cannot be shown
//! to be the same as before is asked for again: the body details, which Onshape gives out more
//! freely, must be what they were.
use super::*;
use std::collections::{HashMap, VecDeque};

/// The query of the feature list.
pub(crate) const FEATURES_QUERY: &str =
    "rollbackBarIndex=-1&includeGeometryIds=true&noSketchGeometry=false";

#[cfg(test)]
thread_local! {
    /// Lets a test count and compare an export without the savings.
    pub(crate) static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn on() -> bool {
    #[cfg(test)]
    if OFF.with(std::cell::Cell::get) {
        return false;
    }
    true
}

/// The revision of the tab itself, when its row is of the document revision `mid`.
pub(crate) fn tab_revision<'a>(tab: &'a Value, mid: &str) -> Option<&'a str> {
    tab["microversionId"]
        .as_str()
        .filter(|revision| !revision.is_empty() && tab["listedAt"] == mid)
}

/// Whether the feature list shows that nothing outside its own tab takes part in the Part Studio:
/// no derived or imported part or custom feature. Nothing in it refers to another tab or document,
/// and no variable (a Variable Studio could set it). Each length and angle names its unit, so the
/// units of the workspace play no part.
pub(crate) fn stands_alone(answer: &Value) -> bool {
    fn own(value: &Value) -> bool {
        match value {
            Value::Array(items) => items.iter().all(own),
            Value::Object(map) if !has_units(map) => false,
            Value::Object(map) => map.iter().all(|(key, value)| {
                let text = value.as_str().unwrap_or("");
                match key.as_str() {
                    "namespace" => text.is_empty(),
                    "btType" => !text.contains("Reference") && !text.contains("Import"),
                    "featureType" => text != "derived" && !text.starts_with("import"),
                    "expression" => !text.contains('#'),
                    _ => own(value),
                }
            }),
            _ => true,
        }
    }
    let standard = |import: &Value| {
        let path = import["path"].as_str().unwrap_or("");
        path.starts_with("onshape/std/")
    };
    answer["isComplete"] != false
        && answer["imports"]
            .as_array()
            .is_none_or(|imports| imports.iter().all(standard))
        && answer["features"].as_array().is_some_and(|features| {
            features
                .iter()
                .all(|feature| feature["featureType"].is_string() && own(feature))
        })
}

const UNITS: [&str; 24] = [
    "mm",
    "cm",
    "m",
    "millimeter",
    "millimeters",
    "centimeter",
    "centimeters",
    "meter",
    "meters",
    "in",
    "inch",
    "inches",
    "ft",
    "foot",
    "feet",
    "yd",
    "yard",
    "yards",
    "deg",
    "degree",
    "degrees",
    "rad",
    "radian",
    "radians",
];

/// False for a quantity that is not a count and whose expression leaves the unit to the workspace.
pub(crate) fn has_units(map: &serde_json::Map<String, Value>) -> bool {
    let kind = map.get("btType").and_then(Value::as_str).unwrap_or("");
    let count = map.get("isInteger").and_then(Value::as_bool) == Some(true);
    if !kind.contains("Quantity") || count {
        return true;
    }
    let text = map.get("expression").and_then(Value::as_str).unwrap_or("");
    let text = text.trim();
    // Nothing and zero are the same in every unit.
    text.is_empty()
        || text.parse() == Ok(0.0_f64)
        || text
            .split(|c: char| !c.is_ascii_alphabetic())
            .any(|word| UNITS.contains(&word))
}

/// Where a body details snapshot is asked for: before the feature `index`, or after the last one.
/// Never -1: for Onshape that is where the user left the end mark, which can be before the end.
pub(crate) fn rollback_bar(index: usize, features: usize) -> String {
    index.min(features).to_string()
}

/// Where the end mark stands: the steps before it, then all steps, when it is before the end:
/// Onshape's STEP file then holds only the steps before it.
pub(crate) fn end_mark(rollback: Option<u64>, features: usize) -> Option<[usize; 2]> {
    let at = usize::try_from(rollback?).ok()?;
    (at < features).then_some([at, features])
}

pub(crate) fn bodydetails_query(bar: &str) -> String {
    format!("rollbackBarIndex={bar}&includeGeometricData=true")
}

/// An answer without the fields that only name a revision of the document.
fn without_revisions(value: Value) -> Value {
    match value {
        Value::Array(items) => items.into_iter().map(without_revisions).collect(),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(key, _)| !key.to_ascii_lowercase().contains("microversion"))
                .map(|(key, value)| (key, without_revisions(value)))
                .collect(),
        ),
        other => other,
    }
}

/// Asks for the body details of the earlier bundle at this document revision. True when every one
/// is what it was. The answers go into `asked` by rollback bar, so none is asked for twice.
pub(crate) fn same_bodies(
    f: &mut Fetcher<'_>,
    base: &str,
    old: &OldHistory,
    asked: &mut HashMap<String, String>,
) -> Result<bool, String> {
    for (bar, before) in &old.bodies {
        let now = f.text(
            "GET",
            &format!("{base}/bodydetails"),
            &bodydetails_query(bar),
            None,
        )?;
        let same =
            serde_json::from_str::<Value>(&now).is_ok_and(|now| without_revisions(now) == *before);
        asked.insert(bar.clone(), now);
        if !same {
            return Ok(false);
        }
    }
    Ok(true)
}

/// One answer of Onshape in a bundle saved before.
pub(crate) struct OldAnswer {
    pub text: String,
    /// The document revision and the address it was asked at.
    pub microversion: String,
    pub source: String,
    /// The checksum of what was asked, so that an answer to another question is not taken.
    pub request: u32,
}

pub(crate) struct OldHistory {
    pub features: OldAnswer,
    pub featurescript: Option<OldAnswer>,
    /// The body details by rollback bar, without the fields that name a revision. Never empty.
    pub bodies: Vec<(String, Value)>,
}

/// The bundles saved before of one Part Studio. Its revision and workspace can be others.
pub(crate) fn bundles_of(
    state: &resume::State,
    host: &str,
    document: &str,
    element: &str,
) -> Vec<PathBuf> {
    state
        .iter()
        .filter(|r| !r.uploaded && r.host == host)
        .filter(|r| r.document == document && r.element == element)
        .map(|r| r.path.clone())
        .collect()
}

/// The history that was saved of this revision of the tab, if it cannot have changed since.
pub(crate) fn earlier(
    bundles: &[PathBuf],
    link: &Link,
    element: &str,
    revision: &str,
) -> Option<OldHistory> {
    if !on() {
        return None;
    }
    let mut newest_first = bundles.iter().rev();
    newest_first.find_map(|path| read(path, link, element, revision))
}

/// None also for a bundle that is gone or damaged: then Onshape is asked.
fn read(path: &Path, link: &Link, element: &str, revision: &str) -> Option<OldHistory> {
    let member = |name: &str| bundle::read_member(path, name).ok().flatten();
    let manifest: Value = serde_json::from_slice(&member("manifest.json")?).ok()?;
    let tab = &manifest["elements"][0];
    if manifest["document"]["host"] != link.host.as_str()
        || manifest["document"]["id"] != link.document_id.as_str()
        || tab["id"] != element
        || tab["microversionId"] != revision
    {
        return None;
    }
    // A member as it was saved, and where it is from.
    let saved = |file: &str| -> Option<(String, &Value)> {
        let name = format!("partstudios/{element}/{file}");
        let source = &manifest["file_sources"][name.as_str()];
        let bytes = member(&name)?;
        if source["size"].as_u64() != Some(bytes.len() as u64)
            || source["crc32"].as_u64() != Some(u64::from(bundle::crc32(&bytes)))
        {
            return None;
        }
        Some((String::from_utf8(bytes).ok()?, source))
    };
    let answer = |file: &str| -> Option<OldAnswer> {
        let (text, source) = saved(file)?;
        Some(OldAnswer {
            text,
            microversion: source["microversion"].as_str()?.to_owned(),
            source: source["source"].as_str()?.to_owned(),
            request: u32::try_from(source["request_crc32"].as_u64()?).ok()?,
        })
    };
    let features = answer("features.json")?;
    let list: Value = serde_json::from_str(&features.text).ok()?;
    if features.request != bundle::crc32(FEATURES_QUERY.as_bytes()) || !stands_alone(&list) {
        return None;
    }
    // Without body details there is nothing to compare, so nothing is reused.
    let indices: Vec<usize> = serde_json::from_str(&saved("bodydetails/index.json")?.0).ok()?;
    let count = list["features"].as_array()?.len();
    let bodies = indices
        .into_iter()
        .map(|index| {
            let (text, _) = saved(&format!("bodydetails/{index}.json"))?;
            let value = without_revisions(serde_json::from_str(&text).ok()?);
            Some((rollback_bar(index, count), value))
        })
        .collect::<Option<Vec<_>>>()
        .filter(|bodies| !bodies.is_empty())?;
    // An evaluation without a result is asked for again.
    let featurescript = answer("featurescript-final.json").filter(|answer| {
        serde_json::from_str::<Value>(&answer.text).is_ok_and(|v| !v["result"].is_null())
    });
    Some(OldHistory {
        features,
        featurescript,
        bodies,
    })
}

/// Asks for a slow answer at a document revision, which never changes. It is kept until its tab is
/// saved, so a further try of that tab does not ask for it again.
pub(crate) fn once(
    f: &mut Fetcher<'_>,
    method: &str,
    path: &str,
    query: &str,
    body: Option<Value>,
) -> Result<String, String> {
    let key = format!("{}{path}", f.host());
    if let Some(answer) = f.answers.get(&key) {
        return Ok(answer.clone());
    }
    let answer = f.text(method, path, query, body)?;
    let usable = serde_json::from_str::<Value>(&answer)
        .is_ok_and(|v| v["features"].is_array() || !v["result"].is_null());
    if usable && on() {
        f.answers.insert(key, answer.clone());
    }
    Ok(answer)
}

/// The tab at `base` is saved.
pub(crate) fn forget(f: &mut Fetcher<'_>, base: &str) {
    f.answers.retain(|key, _| !key.contains(base));
}

/// Before the first history. Tells the overview which histories can be reused, and puts the
/// documents in this order: first those that changed since a history of theirs was saved, then
/// those that need the fewest requests to be complete. Within a document, and between equals, the
/// order stays. With `newest_first` the whole order stays.
pub(crate) fn prepare(
    queue: &mut VecDeque<Item>,
    state: &resume::State,
    newest_first: bool,
    report: &mut overview::Report<'_>,
) {
    if !on() {
        return;
    }
    let document = |item: &Item| {
        let link = &item.document.link;
        (link.host.clone(), link.document_id.clone())
    };
    // Per document: whether it has no earlier history, and how many histories must be asked for.
    let mut needs: HashMap<(String, String), (bool, usize)> = HashMap::new();
    for item in queue.iter() {
        let link = &item.document.link;
        let element = item.tab["id"].as_str().unwrap_or("");
        let before = bundles_of(state, &link.host, &link.document_id, element);
        let old = tab_revision(&item.tab, &item.document.mid)
            .and_then(|revision| earlier(&before, link, element, revision));
        // The body details are still asked for, and can turn out to differ.
        // A saved one is only completed: one request.
        let saved = resume::saved_host(
            state,
            &link.host,
            &link.document_id,
            element,
            &item.document.mid,
        );
        let free = saved || old.is_some_and(|old| old.featurescript.is_some());
        let need = needs.entry(document(item)).or_insert((true, 0));
        need.0 &= before.is_empty();
        if free {
            report.reused(shown_tab(link, element));
        } else {
            need.1 += 1;
        }
    }
    if !newest_first {
        queue
            .make_contiguous()
            .sort_by_key(|item| needs.get(&document(item)).copied());
    }
}
