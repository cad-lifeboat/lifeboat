//! A saved file and the list that names it are written one after the other. A power cut or a
//! killed app in between must not leave a file that no list names, which the next export would
//! save again beside it. So before a finished file gets its name, what is about to be noted is
//! written down in `<state>.pending`, and the next export takes over what arrived.
use super::*;

/// What the list of one kind gets once the files have their names.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Note {
    /// A tab in the progress file: an assembly, a drawing, an uploaded file, or a studio.
    Tab {
        host: String,
        document: String,
        element: String,
        microversion: String,
        uploaded: bool,
        workspace: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<resume::SavedTab>,
        /// The STEP file beside a history that is completed where it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<String>,
    },
    /// The list of parts and mates of an assembly.
    Definition { tab: [String; 4] },
    /// A drawing in another format than PDF.
    Drawing { tab: [String; 4], format: String },
    /// A shape in another format than STEP.
    Shape { tab: [String; 4] },
    /// A file of a named version: host, document, and version, and the tab.
    Version { at: [String; 3], element: String },
    /// A CSV file of part properties or of a parts list.
    List { key: [String; 4], sha256: String },
    /// The file that says what a document is.
    Document {
        host: String,
        document: String,
        sha256: String,
    },
}

/// One file that is about to get its name. Both names are below the output folder, with `/`, so
/// they stay right when the folder is moved.
#[derive(Serialize, Deserialize)]
struct OnItsWay {
    name: String,
    temporary: String,
    size: u64,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    note: Note,
    /// Files that are noted together, such as the sheets of one drawing.
    files: Vec<OnItsWay>,
}

/// Where the entry of one export goes.
pub(crate) struct List {
    root: PathBuf,
    path: PathBuf,
}

impl List {
    pub(crate) fn new(root: &Path, state_file: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            path: Beside::Pending.path(state_file),
        }
    }

    /// False when a file is not below the output folder: it then gets no entry.
    fn write(&self, note: Note, files: &[(PendingFile, PathBuf)]) -> std::io::Result<bool> {
        let mut rows = Vec::new();
        for (file, path) in files {
            let size = match &file.file {
                Some(open) => open.metadata()?.len(),
                None => return Ok(false),
            };
            let (Some(name), Some(temporary)) = (
                below_folder(path, &self.root),
                below_folder(&file.path, &self.root),
            ) else {
                return Ok(false);
            };
            rows.push(OnItsWay {
                name,
                temporary,
                size,
            });
        }
        let entry = Entry { note, files: rows };
        write_now(&self.path, &serde_json::to_vec(&entry)?)?;
        Ok(true)
    }

    /// Every file that was published is noted.
    fn done(&self) {
        // One that stays is harmless: taking it over again changes nothing.
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Fetcher<'_> {
    /// What the next [`Fetcher::publish`] is to be noted as.
    pub(crate) fn expect(&mut self, note: Note) {
        self.expected = Some(note);
    }

    /// The published files are in their list now.
    pub(crate) fn noted(&self) {
        // While their list is only kept for later, the entry says what arrived.
        if disk::settled().is_err() {
            return;
        }
        if let Some(list) = &self.arriving {
            list.done();
        }
    }

    /// Gives finished files their names, without replacing any. The entry is on disk before the
    /// first one has its name.
    pub(crate) fn publish(&mut self, files: Vec<(PendingFile, PathBuf)>) -> std::io::Result<()> {
        let note = self.expected.take();
        // The entry of the file before is still needed while its list is only kept for later.
        disk::settled()?;
        let entry = match (&self.arriving, note) {
            // Without an entry the file is still worth saving.
            (Some(list), Some(note)) => match list.write(note, &files) {
                // On a disk that fails, a file without one could be saved a second time.
                Err(e) if disk::report(&e) => return Err(e),
                written => written.unwrap_or(false),
            },
            _ => false,
        };
        let mut named: Vec<PathBuf> = Vec::new();
        for (file, path) in files {
            if let Err(e) = file.commit_new(&path) {
                let error = bundle::save_error(&e);
                if disk::trouble(&error).is_some() {
                    // All of them are saved once more. The entry stays for an export that is
                    // stopped before that.
                    for path in &named {
                        disk::undo(path, &error);
                    }
                    return Err(e);
                }
                // What is at that name may be the person's: it is never taken over.
                if let Some(list) = self.arriving.as_ref().filter(|_| entry) {
                    list.done();
                }
                return Err(e);
            }
            named.push(path);
        }
        Ok(())
    }

    /// The same for a file of our own that is written again where it is.
    pub(crate) fn publish_over(&mut self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        let mut pending = PendingFile::new(path)?;
        pending.file().write_all(bytes)?;
        self.replace(pending, path)
    }

    /// The same for one that is written already.
    pub(crate) fn replace(&mut self, pending: PendingFile, path: &Path) -> std::io::Result<()> {
        let note = self.expected.take();
        let files = [(pending, path.to_path_buf())];
        if let (Some(list), Some(note)) = (&self.arriving, note) {
            let _ = list.write(note, &files);
        }
        #[cfg(test)]
        fault::step();
        for (file, path) in files {
            file.commit(&path)?;
            #[cfg(test)]
            fault::step();
        }
        Ok(())
    }
}

/// Before the lists are loaded: note what an earlier export published and could not note. A file
/// that is not there, or has another size, is not touched, and its tab is saved as usual.
pub(crate) fn take_over(root: &Path, state_file: &Path) -> Result<(), String> {
    let list = Beside::Pending.path(state_file);
    let Some(entry) = std::fs::read(&list)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Entry>(&bytes).ok())
    else {
        return Ok(());
    };
    let full = |name: &str| {
        let mut path = root.to_path_buf();
        path.extend(name.split('/'));
        path
    };
    let has = |name: &str, size: u64| {
        std::fs::symlink_metadata(full(name)).is_ok_and(|m| m.is_file() && m.len() == size)
    };
    let safe = entry
        .files
        .iter()
        .all(|file| folders::inside(&file.name) && folders::inside(&file.temporary));
    if safe {
        // Files that are noted together: when one arrived, the others follow it.
        if entry.files.iter().any(|file| has(&file.name, file.size)) {
            for file in &entry.files {
                let free = std::fs::symlink_metadata(full(&file.name)).is_err();
                if free && has(&file.temporary, file.size) {
                    std::fs::rename(full(&file.temporary), full(&file.name))
                        .map_err(bundle::save_error)?;
                }
            }
        }
        if entry.files.iter().all(|file| has(&file.name, file.size)) {
            let files: Vec<(PathBuf, u64)> = entry
                .files
                .iter()
                .map(|file| (full(&file.name), file.size))
                .collect();
            let name = entry.files.first().map(|file| file.name.clone());
            note(state_file, entry.note, files, name.unwrap_or_default())?;
        }
        for file in &entry.files {
            if file.temporary.contains(".tmp-") {
                let _ = std::fs::remove_file(full(&file.temporary));
            }
        }
    }
    let _ = std::fs::remove_file(list);
    Ok(())
}

/// Adds to the list of its kind what the export would have added.
fn note(
    state_file: &Path,
    note: Note,
    files: Vec<(PathBuf, u64)>,
    name: String,
) -> Result<(), String> {
    let Some((path, size)) = files.first().cloned() else {
        return Ok(());
    };
    // A file of our own that was written again keeps its name, so its content is compared.
    let holds = |file: &Path, sha256: &str| {
        std::fs::read(file).is_ok_and(|bytes| {
            let digest = Sha256::digest(&bytes);
            digest
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
                == sha256
        })
    };
    match note {
        Note::Tab {
            host,
            document,
            element,
            microversion,
            uploaded,
            workspace,
            tab,
            step,
        } => {
            let mut state = resume::load(Some(state_file))?;
            if !resume::saved_host(&state, &host, &document, &element, &microversion) {
                // A person's own file can be a history of another export, with its own mark.
                let end_mark = (!uploaded).then(|| resume::end_mark_of(&path)).flatten();
                // A history that was completed where it is keeps its STEP file, and has one record.
                let step_path = step.map(|name| path.with_file_name(name));
                let step_path = step_path.filter(|step| step.is_file());
                state.take_out(&HashSet::from([path.clone()]));
                state.push_written(
                    resume::HostedRecord {
                        host,
                        record: resume::Record {
                            document,
                            element,
                            microversion,
                            path,
                            step_path,
                            uploaded,
                            workspace,
                            tab,
                            end_mark,
                            end_checked: false,
                            finish_checked: false,
                        },
                    },
                    size,
                );
                resume::store(Some(state_file), &state)?;
            }
            Ok(())
        }
        Note::Definition { tab } => definitions::take_over(state_file, tab, path, size),
        Note::Drawing { tab, format } => drawing_formats::take_over(state_file, tab, format, files),
        Note::Shape { tab } => shape_formats::take_over(state_file, tab, files),
        Note::Version { at, element } => {
            named_versions::take_over(state_file, &at, &element, path, size)
        }
        Note::List { key, sha256 } if holds(&path, &sha256) => {
            parts::take_over(state_file, key, name, sha256)
        }
        Note::Document {
            host,
            document,
            sha256,
        } if holds(&path, &sha256) => {
            document_info::take_over(state_file, host, document, name, sha256)
        }
        Note::List { .. } | Note::Document { .. } => Ok(()),
    }
}
