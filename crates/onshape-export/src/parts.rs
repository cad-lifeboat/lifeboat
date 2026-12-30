//! Part properties and parts lists, saved as CSV files that any spreadsheet opens.
//!
//! A STEP file has next to nothing of part numbers, descriptions, materials, vendors, or the
//! person's own properties. Each document gets `<document> - parts.csv`, one row for each part,
//! and each assembly `<assembly>.bom.csv`, its parts list as Onshape gives it.
//!
//! Onshape's list of parts, which is saved with a Part Studio, does not have to say what the
//! person's own properties are. So each Part Studio with parts costs one more request, unless that
//! list shows that there are none. Each assembly costs one request. These come after all shapes,
//! drawings, and files, and before the histories.
use super::*;
use definitions::Done;
use resume::SavedRecords;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
};

/// After this many refusals or failures in a row, no more are asked for in this run.
const GIVE_UP_AFTER: usize = 5;
/// Onshape is told not to make a parts list: the export only reads.
pub(crate) const BOM_QUERY: &str = "indented=true&multiLevel=false&generateIfAbsent=false";
/// Columns that every file of parts has, next to the name of each part.
const STANDARD: [&str; 4] = ["Part number", "Description", "Revision", "Material"];

/// Host, document, tab, and then the workspace of a Part Studio or the revision of an assembly.
type Key = [String; 4];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Part {
    id: String,
    name: String,
    /// Properties by their names.
    values: Vec<(String, String)>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Studio {
    revision: String,
    document: String,
    tab: String,
    workspace: Option<String>,
    /// The saved file, below the output folder.
    file: Option<String>,
    parts: Vec<Part>,
    /// Nothing more is to be asked for.
    done: bool,
    /// Onshape does not give the properties.
    refused: bool,
}

impl Studio {
    /// What the file of parts says when it may lack properties.
    fn note(&self) -> Option<&'static str> {
        if self.refused {
            Some("Onshape did not give all properties.")
        } else if !self.done {
            Some("Not all properties are read yet. A later run asks again.")
        } else {
            None
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Bom {
    /// The STEP file of the assembly, below the output folder.
    file: Option<String>,
    columns: Vec<String>,
    rows: Vec<Vec<String>>,
}

/// One line of the side file. A later line replaces an earlier one with the same key.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Line {
    Studio {
        key: Key,
        studio: Studio,
    },
    /// `bom` is None when there is no parts list to be had.
    Assembly {
        key: Key,
        bom: Option<Bom>,
    },
    /// A CSV file that was written. The key of a file of parts has no tab.
    File {
        key: Key,
        name: String,
        sha256: String,
    },
}

/// A CSV file, for the overview page.
pub(crate) struct Csv {
    pub host: String,
    pub document: String,
    /// The tab and revision of an assembly. None: the parts of the whole document.
    pub assembly: Option<(String, String)>,
    /// Below the output folder.
    pub file: String,
}

/// Kept beside the progress file and not in it, so that older versions read that file as before.
/// Lines are only added to it: it holds the parts themselves and can grow large.
#[derive(Default)]
pub(crate) struct Lists {
    enabled: bool,
    path: Option<PathBuf>,
    out_dir: PathBuf,
    studios: BTreeMap<Key, Studio>,
    assemblies: BTreeMap<Key, Option<Bom>>,
    /// Name and checksum of each file that was written.
    written: BTreeMap<Key, (String, String)>,
    /// Documents whose files may have to be written.
    changed: BTreeSet<(String, String)>,
    /// The side file ends in the middle of a line.
    torn: bool,
    /// Lines that wait for a disk that is away.
    kept: Vec<u8>,
    failures_in_a_row: usize,
}

fn side_path(state_file: &Path) -> PathBuf {
    Beside::Parts.path(state_file)
}

impl Lists {
    pub(crate) fn new(opts: &Options) -> Self {
        let mut all = Self {
            enabled: opts.part_properties,
            path: opts.state_file.as_deref().map(side_path),
            out_dir: opts.out_dir.clone(),
            ..Self::default()
        };
        if all.enabled {
            all.read();
        }
        all
    }

    /// A missing list is an empty one, and a damaged line is left out.
    fn read(&mut self) {
        let Some(bytes) = self.path.as_ref().and_then(|path| std::fs::read(path).ok()) else {
            return;
        };
        self.torn = bytes.last().is_some_and(|byte| *byte != b'\n');
        for line in bytes.split(|byte| *byte == b'\n') {
            match serde_json::from_slice(line) {
                Ok(Line::Studio { key, studio }) => {
                    self.studios.insert(key, studio);
                }
                Ok(Line::Assembly { key, bom }) => {
                    self.assemblies.insert(key, bom);
                }
                Ok(Line::File { key, name, sha256 }) => {
                    self.written.insert(key, (name, sha256));
                }
                Err(_) => {}
            }
        }
    }

    fn append(&mut self, line: &Line) -> Result<(), String> {
        if self.path.is_none() {
            return Ok(());
        }
        serde_json::to_writer(&mut self.kept, line).map_err(bundle::save_error)?;
        self.kept.push(b'\n');
        self.write_lines()
    }

    /// Writes the lines that are not in the side file yet. While an export waits for its disk, they
    /// are kept, and that is no error here.
    fn write_lines(&mut self) -> Result<(), String> {
        let lines = std::mem::take(&mut self.kept);
        let Some(path) = self.path.as_ref().filter(|_| !lines.is_empty()) else {
            return Ok(());
        };
        let start: &[u8] = if self.torn { b"\n" } else { b"" };
        let written = disk::guard(path)
            .and_then(|()| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
            })
            .and_then(|mut file| file.write_all(&[start, lines.as_slice()].concat()));
        self.torn = written.is_err();
        match written {
            Err(e) if disk::report(&e) => {
                self.kept = lines;
                Ok(())
            }
            written => written.map_err(bundle::save_error),
        }
    }

    fn put_studio(&mut self, key: Key, studio: Studio) -> Result<(), String> {
        if self.studios.get(&key) == Some(&studio) {
            return Ok(());
        }
        self.studios.insert(key.clone(), studio.clone());
        self.append(&Line::Studio { key, studio })
    }

    fn put_bom(&mut self, key: Key, bom: Option<Bom>) -> Result<(), String> {
        self.assemblies.insert(key.clone(), bom.clone());
        self.append(&Line::Assembly { key, bom })
    }

    fn may_ask(&self) -> bool {
        self.failures_in_a_row < GIVE_UP_AFTER
    }

    /// The list of parts that came with the shape of a Part Studio, before its history.
    pub(crate) fn note_shape(
        &mut self,
        item: &Item,
        listed: &str,
        state: &resume::State,
        shapes: &resume::Shapes,
    ) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        let key = studio_key(item);
        let known = self.studios.get(&key);
        if known.is_some_and(|studio| studio.revision == item.document.mid) {
            return Ok(());
        }
        let Some((parts, ask)) = listed_parts(listed) else {
            return Ok(());
        };
        let studio = self.studio(item, state, shapes, parts, !ask);
        self.changed.insert(document_of(&key));
        self.put_studio(key, studio)
    }

    fn studio(
        &self,
        item: &Item,
        state: &resume::State,
        shapes: &resume::Shapes,
        parts: Vec<Part>,
        done: bool,
    ) -> Studio {
        Studio {
            revision: item.document.mid.clone(),
            document: item.document.name.clone(),
            tab: item.tab["name"]
                .as_str()
                .unwrap_or("Part Studio")
                .to_owned(),
            workspace: item.document.workspace.clone(),
            file: self.saved_file(item, state, shapes),
            parts,
            done,
            refused: false,
        }
    }

    fn saved_file(
        &self,
        item: &Item,
        state: &resume::State,
        shapes: &resume::Shapes,
    ) -> Option<String> {
        let link = &item.document.link;
        let eid = item.tab["id"].as_str().unwrap_or("");
        let tab: [&str; 4] = [&link.host, &link.document_id, eid, &item.document.mid];
        definitions::saved_file(state, shapes, tab, &self.out_dir)
    }

    /// Takes in what is already here about a saved tab. True when something has to be asked for.
    pub(crate) fn wanted(
        &mut self,
        item: &Item,
        state: &resume::State,
        shapes: &resume::Shapes,
    ) -> Result<bool, String> {
        if !self.enabled {
            return Ok(false);
        }
        let link = &item.document.link;
        let mid = &item.document.mid;
        let eid = item.tab["id"].as_str().unwrap_or("");
        self.changed
            .insert((link.host.clone(), link.document_id.clone()));
        if item.tab["elementType"] == "ASSEMBLY" {
            let known = self.assemblies.contains_key(&assembly_key(item));
            return Ok(!known && self.may_ask());
        }
        let key = studio_key(item);
        let known = self.studios.get(&key).filter(|s| s.revision == *mid);
        let known = known.cloned();
        let refused = known.as_ref().is_some_and(|studio| studio.refused);
        // Without its parts, a tab that is not finished may have a saved list of them by now.
        let unlisted = known
            .as_ref()
            .is_some_and(|s| s.parts.is_empty() && (!s.done || s.refused));
        if let Some(known) = known.as_ref().filter(|_| !unlisted) {
            // Names follow the tab, and a history can give it another file.
            let mut now = self.studio(item, state, shapes, known.parts.clone(), known.done);
            now.refused = refused;
            let done = now.done;
            self.put_studio(key, now)?;
            return Ok(!done && self.may_ask());
        }
        let records = state.matching(&link.host, &link.document_id, eid, mid);
        let listed = records.iter().find_map(|record| {
            let member = format!("partstudios/{eid}/parts.json");
            let data = bundle::read_member(&record.path, &member).ok()??;
            listed_parts(std::str::from_utf8(&data).ok()?)
        });
        if let Some((parts, ask)) = listed {
            let mut studio = self.studio(item, state, shapes, parts, !ask || refused);
            studio.refused = ask && refused;
            let done = studio.done;
            self.put_studio(key, studio)?;
            return Ok(!done && self.may_ask());
        }
        // Nothing saved says what the parts are. A shape without a file has none.
        let shape = shapes.get(&link.host, &link.document_id, eid, mid);
        let saved = !records.is_empty() || shape.is_some_and(|shape| shape.step.is_some());
        if !saved || refused {
            return Ok(false);
        }
        // Noted, so that the file of parts does not leave the tab out if no answer comes.
        let studio = self.studio(item, state, shapes, Vec::new(), false);
        self.put_studio(key, studio)?;
        Ok(self.may_ask())
    }

    /// Asks for what [`Lists::wanted`] found missing. An error ends the run. `used`: the tab is here
    /// only because a design uses it.
    pub(crate) fn ask(
        &mut self,
        f: &mut Fetcher<'_>,
        item: &Item,
        state: &resume::State,
        shapes: &resume::Shapes,
        used: bool,
    ) -> Result<Done, String> {
        let link = &item.document.link;
        let did = &link.document_id;
        let mid = &item.document.mid;
        let eid = item.tab["id"].as_str().unwrap_or("");
        let assembly = item.tab["elementType"] == "ASSEMBLY";
        let answer = if assembly {
            let path = format!("/assemblies/d/{did}/m/{mid}/e/{eid}/bom");
            f.json("GET", &path, BOM_QUERY, None)
        } else {
            let path = format!("/metadata/d/{did}/m/{mid}/e/{eid}/p");
            f.json("GET", &path, "", None)
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(e) => return self.not_saved(f, item, state, shapes, used, e),
        };
        let unreadable = "Onshape sent an answer that could not be read.".to_owned();
        if assembly {
            let Some((columns, rows)) = bom_table(&answer) else {
                self.failures_in_a_row = 0;
                self.put_bom(assembly_key(item), None)?;
                let tab = item.tab["name"].as_str().unwrap_or("Assembly");
                return Ok(Done {
                    result: "no parts list",
                    bytes: None,
                    note: Some(format!(
                        "{tab}: Onshape has no parts list for this assembly. The design is saved."
                    )),
                });
            };
            let bom = Bom {
                file: self.saved_file(item, state, shapes),
                columns,
                rows,
            };
            self.put_bom(assembly_key(item), Some(bom))?;
        } else {
            let key = studio_key(item);
            let known = self.studios.get(&key).filter(|s| s.revision == *mid);
            let listed = known.map(|s| s.parts.clone()).unwrap_or_default();
            let Some(parts) = with_names(listed, &answer) else {
                return self.not_saved(f, item, state, shapes, used, unreadable);
            };
            let studio = self.studio(item, state, shapes, parts, true);
            self.put_studio(key, studio)?;
        }
        self.failures_in_a_row = 0;
        Ok(Done {
            result: "parts list",
            bytes: None,
            note: None,
        })
    }

    /// Never a failure of the export: the design is saved.
    fn not_saved(
        &mut self,
        f: &mut Fetcher<'_>,
        item: &Item,
        state: &resume::State,
        shapes: &resume::Shapes,
        used: bool,
        error: String,
    ) -> Result<Done, String> {
        let later = |note: String| Done {
            result: "parts list later",
            bytes: None,
            note: Some(note),
        };
        if let Some(message) = kinds::limit(Kind::Parts, &error) {
            self.failures_in_a_row = GIVE_UP_AFTER;
            return Ok(later(message.into()));
        }
        if fetch::ends_run(&error) {
            return Err(error);
        }
        f.check()?;
        // A refusal about a document of somebody else says nothing about others.
        let counts = !(used && definitions::would_not_give(&error));
        if counts {
            self.failures_in_a_row += 1;
        }
        let tab = item.tab["name"].as_str().unwrap_or("This tab");
        let assembly = item.tab["elementType"] == "ASSEMBLY";
        let what = if assembly {
            "the parts list"
        } else {
            "all part properties"
        };
        let mut done = if definitions::would_not_give(&error) {
            if assembly {
                self.put_bom(assembly_key(item), None)?;
            } else {
                let key = studio_key(item);
                let known = self.studios.get(&key);
                let mut studio = match known.filter(|s| s.revision == item.document.mid) {
                    Some(known) => known.clone(),
                    None => self.studio(item, state, shapes, Vec::new(), true),
                };
                studio.done = true;
                studio.refused = true;
                self.put_studio(key, studio)?;
            }
            Done {
                result: "no parts list",
                bytes: None,
                note: Some(format!(
                    "{tab}: Onshape does not give {what}. The design is saved."
                )),
            }
        } else {
            later(format!("{tab}: {what} could not be saved this time. The design is saved. A later run tries again."))
        };
        if counts && self.failures_in_a_row == GIVE_UP_AFTER {
            if let Some(note) = &mut done.note {
                note.push_str(" After 5 of these in a row, no more are asked for in this run.");
            }
        }
        Ok(done)
    }

    /// Writes the files of documents that changed. No requests. A failure costs the export
    /// nothing: a later run writes the file.
    pub(crate) fn flush(&mut self, f: &mut Fetcher<'_>, layout: &mut folders::Layout) {
        let _ = self.write_lines();
        for (host, document) in std::mem::take(&mut self.changed) {
            self.write_parts(f, layout, &host, &document);
            self.write_boms(f, &host, &document);
            // Written once more when the disk is back.
            if disk::settled().is_err() || disk::guard(&self.out_dir).is_err() {
                self.changed.insert((host, document));
            }
        }
    }

    fn write_parts(
        &mut self,
        f: &mut Fetcher<'_>,
        layout: &mut folders::Layout,
        host: &str,
        document: &str,
    ) {
        let mut studios: Vec<(&Key, &Studio)> = self
            .studios
            .iter()
            .filter(|(key, _)| key[0] == host && key[1] == document)
            .collect();
        studios
            .sort_by(|a, b| (&a.1.workspace, &a.1.tab, a.0).cmp(&(&b.1.workspace, &b.1.tab, b.0)));
        let key = [host, document, "", ""].map(str::to_owned);
        let none = studios
            .iter()
            .all(|(_, studio)| studio.parts.is_empty() && studio.note().is_none());
        if none && !self.written.contains_key(&key) {
            return;
        }
        let Some((_, first)) = studios.first() else {
            return;
        };
        let name = first.document.clone();
        let bytes = parts_csv(studios.iter().map(|(_, studio)| *studio));
        let out_dir = self.out_dir.clone();
        self.write(f, key, &bytes, || {
            let dir = layout.document_dir(host, document, &name).ok()?;
            let stem = bundle::joined_name([name.as_str(), "parts"]);
            Some((dir.unwrap_or(out_dir), stem))
        });
    }

    fn write_boms(&mut self, f: &mut Fetcher<'_>, host: &str, document: &str) {
        let boms: Vec<(Key, String, Vec<u8>)> = self
            .assemblies
            .iter()
            .filter(|(key, _)| key[0] == host && key[1] == document)
            .filter_map(|(key, bom)| {
                let bom = bom.as_ref()?;
                let bytes = csv(&bom.columns, &bom.rows);
                Some((key.clone(), bom.file.clone()?, bytes))
            })
            .collect();
        for (key, step, bytes) in boms {
            let step = self.path_of(&step);
            self.write(f, key, &bytes, || {
                let step = step?;
                let stem = format!("{}.bom", step.file_stem()?.to_string_lossy());
                Some((step.parent()?.to_owned(), stem))
            });
        }
    }

    /// Where a file of ours is. Only a name inside the output folder is followed.
    fn path_of(&self, name: &str) -> Option<PathBuf> {
        folders::inside(name).then(|| {
            let mut path = self.out_dir.clone();
            path.extend(name.split('/'));
            path
        })
    }

    /// Updates a file of ours where it is, as long as the person has not changed it. Otherwise a
    /// new one is made. `place` gives its folder and name without the extension.
    fn write(
        &mut self,
        f: &mut Fetcher<'_>,
        key: Key,
        bytes: &[u8],
        place: impl FnOnce() -> Option<(PathBuf, String)>,
    ) {
        let sha256 = digest(bytes);
        if let Some((name, written)) = self.written.get(&key).cloned() {
            if let Some(path) = self.path_of(&name) {
                match std::fs::read(&path) {
                    // Nothing new to say since we wrote it, also when the person has changed it.
                    Ok(_) if written == sha256 => return,
                    Ok(there) if digest(&there) == written => {
                        if write_new_over(f, &key, &sha256, &path, bytes) {
                            self.note_file(key, name, sha256);
                            f.noted();
                        }
                        return;
                    }
                    Ok(there) if there == bytes => return self.note_file(key, name, sha256),
                    Err(e)
                        if e.kind() == std::io::ErrorKind::NotFound
                            && write_new(f, &key, &sha256, &path, bytes) =>
                    {
                        self.note_file(key, name, sha256);
                        f.noted();
                        return;
                    }
                    _ => {}
                }
            }
        }
        let Some((dir, stem)) = place() else {
            return;
        };
        // One written by a run that could not note it is not written a second time.
        let mut path = dir.join(format!("{stem}.csv"));
        if !std::fs::read(&path).is_ok_and(|there| there == bytes) {
            let Ok(free) = f.output_file(&dir, &stem, Some("csv")) else {
                return;
            };
            if !write_new(f, &key, &sha256, &free, bytes) {
                return;
            }
            path = free;
        }
        if let Some(name) = below_folder(&path, &self.out_dir) {
            self.note_file(key, name, sha256);
            f.noted();
        }
    }

    fn note_file(&mut self, key: Key, name: String, sha256: String) {
        self.written
            .insert(key.clone(), (name.clone(), sha256.clone()));
        let _ = self.append(&Line::File { key, name, sha256 });
    }
}

/// Every CSV file that is noted beside this state file. Only reads.
pub(crate) fn saved_files(state_file: &Path) -> Vec<Csv> {
    let mut lists = Lists {
        path: Some(side_path(state_file)),
        ..Lists::default()
    };
    lists.read();
    lists
        .written
        .into_iter()
        .filter(|(_, (name, _))| folders::inside(name))
        .map(|([host, document, element, revision], (file, _))| Csv {
            host,
            document,
            assembly: (!element.is_empty()).then_some((element, revision)),
            file,
        })
        .collect()
}

fn studio_key(item: &Item) -> Key {
    let link = &item.document.link;
    [
        link.host.clone(),
        link.document_id.clone(),
        item.tab["id"].as_str().unwrap_or("").to_owned(),
        link.workspace_or_version_id.clone(),
    ]
}

fn assembly_key(item: &Item) -> Key {
    let mut key = studio_key(item);
    key[3].clone_from(&item.document.mid);
    key
}

fn document_of(key: &Key) -> (String, String) {
    (key[0].clone(), key[1].clone())
}

fn note_as(key: &Key, sha256: &str) -> arriving::Note {
    arriving::Note::List {
        key: key.clone(),
        sha256: sha256.into(),
    }
}

fn write_new(f: &mut Fetcher<'_>, key: &Key, sha256: &str, path: &Path, bytes: &[u8]) -> bool {
    f.expect(note_as(key, sha256));
    PendingFile::new(path)
        .and_then(|mut pending| {
            pending.file().write_all(bytes)?;
            f.publish(vec![(pending, path.to_path_buf())])
        })
        .inspect_err(|e| {
            disk::report(e);
        })
        .is_ok()
}

/// The same for a file of ours that is written again where it is.
fn write_new_over(f: &mut Fetcher<'_>, key: &Key, sha256: &str, path: &Path, bytes: &[u8]) -> bool {
    f.expect(note_as(key, sha256));
    f.publish_over(path, bytes)
        .inspect_err(|e| {
            disk::report(e);
        })
        .is_ok()
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A property value as text. Empty when there is nothing that can be read.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(true) => "Yes".into(),
        Value::Bool(false) => "No".into(),
        Value::Number(number) => number.to_string(),
        Value::Object(map) => ["displayName", "name", "value"]
            .iter()
            .find_map(|key| map.get(*key).and_then(Value::as_str))
            .unwrap_or_default()
            .to_owned(),
        Value::Array(rows) => {
            let texts = rows.iter().map(text).filter(|text| !text.is_empty());
            texts.collect::<Vec<_>>().join(", ")
        }
        Value::Null => String::new(),
    }
}

fn set(values: &mut Vec<(String, String)>, name: &str, value: String) {
    if value.is_empty() {
        return;
    }
    match values.iter_mut().find(|(known, _)| known == name) {
        Some(known) => known.1 = value,
        None => values.push((name.to_owned(), value)),
    }
}

/// The parts of Onshape's list of parts, and whether to ask for more about them. The person's own
/// properties are only known to be none when each part says so: a list without that field says
/// nothing. Those that it has, it names only by their ids.
fn listed_parts(answer: &str) -> Option<(Vec<Part>, bool)> {
    let answer: Value = serde_json::from_str(answer).ok()?;
    let rows = answer.as_array()?;
    let parts = rows
        .iter()
        .map(|row| {
            let mut values = Vec::new();
            for (field, name) in [
                ("partNumber", "Part number"),
                ("description", "Description"),
                ("revision", "Revision"),
                ("material", "Material"),
                ("vendor", "Vendor"),
                ("project", "Project"),
                ("productLine", "Product line"),
                ("title1", "Title 1"),
                ("title2", "Title 2"),
                ("title3", "Title 3"),
            ] {
                set(&mut values, name, text(&row[field]));
            }
            Part {
                id: text(&row["partId"]),
                name: text(&row["name"]),
                values,
            }
        })
        .collect();
    let ask = rows.iter().any(|row| {
        let own = row["customProperties"].as_object();
        own.is_none_or(|own| own.values().any(|value| !text(value).is_empty()))
    });
    Some((parts, ask))
}

/// Adds what Onshape's metadata says to each part, by the names of the properties. Without a list
/// of parts, the metadata gives the parts themselves.
fn with_names(mut parts: Vec<Part>, answer: &Value) -> Option<Vec<Part>> {
    let items = answer["items"].as_array()?;
    let unlisted = parts.is_empty();
    for item in items {
        let id = text(&item["partId"]);
        let known = parts.iter().position(|part| part.id == id);
        let place = match known {
            Some(place) => place,
            None if unlisted => {
                parts.push(Part {
                    id,
                    name: String::new(),
                    values: Vec::new(),
                });
                parts.len() - 1
            }
            None => continue,
        };
        let part = &mut parts[place];
        for property in item["properties"].as_array().into_iter().flatten() {
            let value = text(&property["value"]);
            match property["name"].as_str() {
                Some("Name") if !value.is_empty() => part.name = value,
                // Colors say nothing in a list.
                Some("Name" | "Appearance") | None => {}
                Some(name) => set(&mut part.values, name, value),
            }
        }
    }
    Some(parts)
}

/// Where a column of a parts list goes: the item and quantity first, then the usual ones.
fn rank(label: &str) -> usize {
    match label.to_lowercase().as_str() {
        "item" | "item number" => 0,
        "quantity" | "qty" => 1,
        "name" => 2,
        "part number" => 3,
        "description" => 4,
        "revision" => 5,
        "material" => 6,
        _ => 7,
    }
}

/// The columns and rows of Onshape's bill of materials, in either of the forms it has had.
fn bom_table(answer: &Value) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    let table = if answer["bomTable"].is_object() {
        &answer["bomTable"]
    } else {
        answer
    };
    let rows = table["rows"].as_array().or(table["items"].as_array())?;
    // The label of each column, and the two keys a row may have its value under.
    let mut columns: Vec<(String, String, String)> = table["headers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|header| {
            let id = text(&header["id"]);
            let property = text(&header["propertyName"]);
            let label = [text(&header["name"]), property.clone(), id.clone()]
                .into_iter()
                .find(|label| !label.is_empty())
                .unwrap_or_default();
            (label, id, property)
        })
        .collect();
    // Without headers, what the rows themselves name.
    if columns.is_empty() {
        for row in rows {
            for key in row.as_object().into_iter().flat_map(|row| row.keys()) {
                let inner = ["headerIdToValue", "itemSource", "rowId"].contains(&key.as_str());
                if !inner && !columns.iter().any(|column| column.0 == *key) {
                    columns.push((key.clone(), key.clone(), key.clone()));
                }
            }
        }
    }
    if columns.is_empty() {
        columns = ["Item", "Quantity"]
            .map(|label| (label.to_owned(), String::new(), String::new()))
            .into();
    }
    columns.sort_by_key(|column| rank(&column.0));
    let rows = rows
        .iter()
        .map(|row| {
            columns
                .iter()
                .map(|(_, id, property)| {
                    let by_id = &row["headerIdToValue"][id.as_str()];
                    let value = if by_id.is_null() {
                        &row[property.as_str()]
                    } else {
                        by_id
                    };
                    text(value)
                })
                .collect()
        })
        .collect();
    let labels = columns.into_iter().map(|column| column.0).collect();
    Some((labels, rows))
}

fn parts_csv<'a>(studios: impl Iterator<Item = &'a Studio> + Clone) -> Vec<u8> {
    let mut others: Vec<&str> = Vec::new();
    let all = studios.clone().flat_map(|studio| &studio.parts);
    for (name, _) in all.flat_map(|part| &part.values) {
        if !STANDARD.contains(&name.as_str()) && !others.contains(&name.as_str()) {
            others.push(name);
        }
    }
    let named: Vec<&str> = STANDARD.iter().copied().chain(others).collect();
    // Only there when something is missing.
    let noted = studios.clone().any(|studio| studio.note().is_some());
    let columns: Vec<String> = ["Tab", "Part name"]
        .into_iter()
        .chain(named.iter().copied())
        .chain(["Saved file"])
        .chain(noted.then_some("Note"))
        .map(str::to_owned)
        .collect();
    let mut rows = Vec::new();
    for studio in studios {
        let tab = match &studio.workspace {
            Some(workspace) => format!("{} (workspace {workspace})", studio.tab),
            None => studio.tab.clone(),
        };
        // A tab whose parts are not known has one row, which says so.
        let unknown = Part {
            id: String::new(),
            name: String::new(),
            values: Vec::new(),
        };
        let unlisted = studio.parts.is_empty() && studio.note().is_some();
        for part in studio.parts.iter().chain(unlisted.then_some(&unknown)) {
            let value = |wanted: &str| {
                let found = part.values.iter().find(|(name, _)| name == wanted);
                found.map(|(_, value)| value.clone()).unwrap_or_default()
            };
            let mut row = vec![tab.clone(), part.name.clone()];
            row.extend(named.iter().map(|name| value(name)));
            row.push(studio.file.clone().unwrap_or_default());
            if noted {
                row.push(studio.note().unwrap_or_default().to_owned());
            }
            rows.push(row);
        }
    }
    csv(&columns, &rows)
}

/// One cell. A spreadsheet runs a text that begins like a formula, so such a text gets a leading
/// apostrophe.
fn cell(text: &str) -> String {
    let guard = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        "'"
    } else {
        ""
    };
    let text = format!("{guard}{text}");
    if text.contains([',', '"', '\r', '\n']) || text.starts_with(' ') || text.ends_with(' ') {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

/// UTF-8 with a byte order mark, so that spreadsheets read the letters right.
fn csv(columns: &[String], rows: &[Vec<String>]) -> Vec<u8> {
    let mut out = String::from('\u{feff}');
    for row in std::iter::once(columns).chain(rows.iter().map(Vec::as_slice)) {
        let cells: Vec<String> = row.iter().map(|text| cell(text)).collect();
        out.push_str(&cells.join(","));
        out.push_str("\r\n");
    }
    out.into_bytes()
}

/// Notes a CSV file that was written and not noted.
pub(crate) fn take_over(
    state_file: &Path,
    key: Key,
    name: String,
    sha256: String,
) -> Result<(), String> {
    let mut lists = Lists {
        path: Some(side_path(state_file)),
        ..Lists::default()
    };
    lists.read();
    lists.append(&Line::File { key, name, sha256 })
}

/// A check must notice a torn row or an unreadable one.
pub(super) fn readable_list(file: std::fs::File) -> bool {
    use std::io::BufRead;
    std::io::BufReader::new(helper::Heard(file))
        .lines()
        .all(|line| {
            line.is_ok_and(|line| {
                line.trim().is_empty() || serde_json::from_str::<Line>(&line).is_ok()
            })
        })
}
