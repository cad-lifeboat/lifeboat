//! The list of parts and mates of an assembly, saved as JSON beside its STEP file.
//!
//! A STEP file has the shape of an assembly, but not how it is put together. Onshape gives that in
//! one request: instances, their positions, sub-assemblies, mates, and patterns. How strictly this
//! request is limited is not known, so these come after all shapes, drawings, and files, and before
//! the histories. A STEP file is never fetched again or held back for one.
use super::*;
use resume::SavedRecords;
use std::{collections::HashMap, io::Write};

pub(crate) const QUERY: &str =
    "includeMateFeatures=true&includeMateConnectors=true&includeNonSolids=true";
/// After this many refusals or failures in a row, no more are asked for in this run.
const GIVE_UP_AFTER: usize = 5;

/// Host, document, tab, and revision.
type Key = [String; 4];

#[derive(Serialize, Deserialize)]
pub(super) struct Row {
    tab: Key,
    /// The saved file and its size. None: Onshape does not give this one.
    file: Option<(PathBuf, u64)>,
}

/// What to say and log about one assembly that was asked for.
pub(crate) struct Done {
    pub result: &'static str,
    pub bytes: Option<u64>,
    pub note: Option<String>,
}

/// The assemblies that have their list of parts, or never will. Kept beside the progress file and
/// not in it, so that older versions of the app read that file as before.
#[derive(Default)]
pub(crate) struct Definitions {
    path: Option<PathBuf>,
    rows: HashMap<Key, Option<(PathBuf, u64)>>,
    failures_in_a_row: usize,
}

fn key(item: &Item) -> Key {
    let link = &item.document.link;
    [
        link.host.clone(),
        link.document_id.clone(),
        item.tab["id"].as_str().unwrap_or("").to_owned(),
        item.document.mid.clone(),
    ]
}

impl Definitions {
    /// A missing or damaged list is an empty one.
    pub(crate) fn load(state_file: Option<&Path>) -> Self {
        let path = state_file.map(|state_file| Beside::Definitions.path(state_file));
        let rows: Vec<Row> = path
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            path,
            rows: rows.into_iter().map(|row| (row.tab, row.file)).collect(),
            failures_in_a_row: 0,
        }
    }

    fn remember(&mut self, tab: Key, file: Option<(PathBuf, u64)>) -> Result<(), String> {
        self.rows.insert(tab, file);
        let rows: Vec<Row> = self
            .rows
            .iter()
            .map(|(tab, file)| Row {
                tab: tab.clone(),
                file: file.clone(),
            })
            .collect();
        resume::store(self.path.as_deref(), &rows)
    }

    /// The saved STEP file of this assembly, when its list of parts is still to be asked for.
    pub(crate) fn wanted(&self, item: &Item, state: &resume::State) -> Option<PathBuf> {
        if self.failures_in_a_row >= GIVE_UP_AFTER {
            return None;
        }
        let key = key(item);
        let done = self.rows.get(&key).is_some_and(|file| {
            file.as_ref().is_none_or(|(path, size)| {
                std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == *size)
            })
        });
        if done {
            return None;
        }
        let [host, document, element, microversion] = &key;
        state
            .matching(host, document, element, microversion)
            .into_iter()
            .map(|record| record.path.clone())
            .find(|path| path.extension().is_some_and(|e| e == "step") && path.is_file())
    }

    /// The saved list of parts of this assembly.
    pub(crate) fn file(&self, item: &Item) -> Option<PathBuf> {
        let (path, _) = self.rows.get(&key(item))?.as_ref()?;
        Some(path.clone())
    }

    /// Asks for one list of parts and saves it beside `step`. An error ends the run. `used`: the
    /// assembly is here only because a design uses it.
    pub(crate) fn save(
        &mut self,
        f: &mut Fetcher<'_>,
        item: &Item,
        step: &Path,
        (state, shapes): (&resume::State, &resume::Shapes),
        opts: &Options,
        used: bool,
    ) -> Result<Option<Done>, String> {
        let link = &item.document.link;
        let mid = &item.document.mid;
        let eid = item.tab["id"].as_str().unwrap_or("");
        // One written by a run that could not note it is not asked for again.
        let beside = step.with_extension("assembly.json");
        if let Some(size) = written_before(&beside, link, mid, eid) {
            self.remember(key(item), Some((beside, size)))?;
            return Ok(None);
        }
        let answer = f.json(
            "GET",
            &format!("/assemblies/d/{}/m/{mid}/e/{eid}", link.document_id),
            QUERY,
            None,
        );
        let mut definition = match answer {
            Ok(definition) => definition,
            Err(e) => return self.not_saved(f, item, used, e).map(Some),
        };
        add_saved_files(&mut definition, state, shapes, &link.host, &opts.out_dir);
        let data = serde_json::to_vec_pretty(&json!({
            "document": {"host": link.host, "id": link.document_id, "microversion": mid},
            "element": eid,
            "stepFile": step.file_name().map(|name| name.to_string_lossy()),
            "definition": definition,
        }))
        .map_err(bundle::save_error)?;
        f.check()?;
        let stem = format!(
            "{}.assembly",
            step.file_stem().unwrap_or_default().to_string_lossy()
        );
        // Into the folder of the STEP file, which can be the one of its document.
        let dir = step.parent().unwrap_or(&opts.out_dir);
        let path = f.output_file(dir, &stem, Some("json"))?;
        f.expect(arriving::Note::Definition { tab: key(item) });
        let written = PendingFile::new(&path).and_then(|mut pending| {
            pending.file().write_all(&data)?;
            f.publish(vec![(pending, path.clone())])
        });
        if let Err(e) = written {
            let e = bundle::save_error(e);
            if let Some(reason) = disk::trouble(&e) {
                return Err(reason.into());
            }
            if disk::halt_reason(&e).is_some() {
                return Err(e);
            }
            return self.not_saved(f, item, used, e).map(Some);
        }
        self.failures_in_a_row = 0;
        let size = data.len() as u64;
        self.remember(key(item), Some((path, size)))?;
        f.noted();
        Ok(Some(Done {
            result: "definition",
            bytes: Some(size),
            note: None,
        }))
    }

    /// Never a failure of the export: the STEP file is saved.
    fn not_saved(
        &mut self,
        f: &mut Fetcher<'_>,
        item: &Item,
        used: bool,
        error: String,
    ) -> Result<Done, String> {
        let later = |note: String| Done {
            result: "definition later",
            bytes: None,
            note: Some(note),
        };
        if let Some(message) = kinds::limit(Kind::Definitions, &error) {
            self.failures_in_a_row = GIVE_UP_AFTER;
            return Ok(later(message.into()));
        }
        if fetch::ends_run(&error) {
            return Err(error);
        }
        f.check()?;
        // A refusal about a document of somebody else says nothing about others.
        let counts = !(used && would_not_give(&error));
        if counts {
            self.failures_in_a_row += 1;
        }
        let tab = item.tab["name"].as_str().unwrap_or("Assembly");
        let mut done = if would_not_give(&error) {
            self.remember(key(item), None)?;
            Done {
                result: "no definition",
                bytes: None,
                note: Some(format!("{tab}: Onshape does not give the list of parts and mates of this assembly, so only its STEP file is saved.")),
            }
        } else {
            later(format!("{tab}: the list of parts and mates could not be saved this time. The STEP file is saved. A later run tries again."))
        };
        if counts && self.failures_in_a_row == GIVE_UP_AFTER {
            if let Some(note) = &mut done.note {
                note.push_str(
                    " After 5 of these in a row, no more lists of parts are asked for in this run.",
                );
            }
        }
        Ok(done)
    }
}

/// Every list of parts that is noted beside this state file. Only reads.
pub(crate) fn side_files(state_file: &Path) -> Vec<SideFile> {
    Definitions::load(Some(state_file))
        .rows
        .into_iter()
        .filter_map(|([host, document, element, microversion], file)| {
            let (path, size) = file?;
            Some(SideFile {
                host,
                document,
                element,
                microversion,
                path,
                size,
                uploaded: false,
            })
        })
        .collect()
}

/// Answers that will be the same in a later run.
pub(crate) fn would_not_give(error: &str) -> bool {
    error.starts_with(fetch::NOT_FOUND)
        || error.contains("refused access")
        || error.ends_with("(Onshape answered 410)")
}

/// The size of the file at `path` when it is the list of parts of exactly this tab and revision.
fn written_before(path: &Path, link: &Link, mid: &str, eid: &str) -> Option<u64> {
    let data = std::fs::read(path).ok()?;
    let value: Value = serde_json::from_slice(&data).ok()?;
    let document = &value["document"];
    let same = document["host"] == link.host.as_str()
        && document["id"] == link.document_id.as_str()
        && document["microversion"] == mid
        && value["element"] == eid;
    same.then_some(data.len() as u64)
}

/// Adds `savedFile` to each instance whose document, tab, and revision are saved in the folder.
fn add_saved_files(
    definition: &mut Value,
    state: &resume::State,
    shapes: &resume::Shapes,
    host: &str,
    out_dir: &Path,
) {
    let add = |instances: &mut Value| {
        for instance in instances.as_array_mut().into_iter().flatten() {
            let file = match (
                instance["documentId"].as_str(),
                instance["elementId"].as_str(),
                instance["documentMicroversion"].as_str(),
            ) {
                (Some(d), Some(e), Some(m)) => saved_file(state, shapes, [host, d, e, m], out_dir),
                _ => None,
            };
            if let Some(file) = file {
                instance["savedFile"] = json!(file);
            }
        }
    };
    if let Some(instances) = definition.pointer_mut("/rootAssembly/instances") {
        add(instances);
    }
    let subassemblies = definition
        .get_mut("subAssemblies")
        .and_then(Value::as_array_mut);
    for subassembly in subassemblies.into_iter().flatten() {
        if let Some(instances) = subassembly.get_mut("instances") {
            add(instances);
        }
    }
}

/// The saved file of a tab at one revision: a STEP file when there is one. It is named by its path
/// below the output folder, written with "/".
pub(crate) fn saved_file(
    state: &resume::State,
    shapes: &resume::Shapes,
    [host, d, e, m]: [&str; 4],
    out_dir: &Path,
) -> Option<String> {
    let records: Vec<_> = state
        .matching(host, d, e, m)
        .into_iter()
        .filter(|record| !record.uploaded)
        .collect();
    let steps = records.iter().flat_map(|record| {
        let own = record.path.extension().is_some_and(|e| e == "step");
        [record.step_path.clone(), own.then(|| record.path.clone())]
    });
    let shape = shapes
        .get(host, d, e, m)
        .and_then(|shape| shape.step.as_ref())
        .map(|step| step.path.clone());
    let bundles = records.iter().map(|record| record.path.clone());
    let path = steps
        .flatten()
        .chain(shape)
        .chain(bundles)
        .find(|path| path.is_file())?;
    below_folder(&path, out_dir)
}

/// Notes a list that was published and not noted.
pub(crate) fn take_over(
    state_file: &Path,
    tab: Key,
    path: PathBuf,
    size: u64,
) -> Result<(), String> {
    Definitions::load(Some(state_file)).remember(tab, Some((path, size)))
}
