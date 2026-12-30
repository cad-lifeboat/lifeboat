//! Parasolid files of Part Studios and assemblies, beside their STEP files. Each one is one more
//! translation. The STEP file stays the record of the shape. The further files are listed in a
//! second file beside the progress file, with `.formats` added to its name, so that older
//! versions can still read the progress file.
use super::drawing_formats::{Run, SavedFile};
use super::*;
use std::io::{Read, Seek};

/// The formats to save each shape in beside STEP.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeFormats {
    pub parasolid: bool,
}

impl ShapeFormats {
    /// Read a list such as `step,parasolid`. STEP is always saved, so the list has to name it.
    pub fn parse(list: &str) -> Result<Self, String> {
        const WRONG: &str = "Shape formats are a list of step and parasolid that includes step, such as step,parasolid. STEP is always saved.";
        let mut formats = Self::default();
        let mut step = false;
        for name in list.split(',') {
            match name.trim().to_ascii_lowercase().as_str() {
                "step" => step = true,
                "parasolid" => formats.parasolid = true,
                _ => return Err(WRONG.into()),
            }
        }
        if step {
            Ok(formats)
        } else {
            Err(WRONG.into())
        }
    }
}

/// One Part Studio or assembly in one format, at one revision.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Row {
    host: String,
    document: String,
    element: String,
    microversion: String,
    format: String,
    files: Vec<SavedFile>,
}

const FORMAT: &str = "parasolid";

/// A missing or damaged list is an empty one: those files are asked for again.
fn read_rows(path: &Path) -> Vec<Row> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Every file listed beside this state file. Only reads.
pub(crate) fn side_files(state_file: &Path) -> Vec<SideFile> {
    read_rows(&Beside::Formats.path(state_file))
        .into_iter()
        .flat_map(|row| {
            let tab = (row.host, row.document, row.element, row.microversion);
            row.files.into_iter().map(move |file| SideFile {
                host: tab.0.clone(),
                document: tab.1.clone(),
                element: tab.2.clone(),
                microversion: tab.3.clone(),
                path: file.path,
                size: file.size,
                uploaded: false,
            })
        })
        .collect()
}

/// A Part Studio or assembly whose STEP file is saved.
#[derive(Clone)]
pub(crate) struct Job {
    pub link: Link,
    /// The revision of the STEP file.
    pub mid: String,
    /// The document's name as failed items show it.
    pub document: String,
    pub tab: Value,
    /// The STEP file: the other format goes beside it, under the same name.
    pub step: PathBuf,
    /// The tab is here only because a design uses it.
    pub used: bool,
}

impl Job {
    fn element(&self) -> &str {
        self.tab["id"].as_str().unwrap_or("")
    }
    fn tab_name(&self) -> &str {
        self.tab["name"].as_str().unwrap_or("Part Studio")
    }
    fn is(&self, row: &Row) -> bool {
        row.format == FORMAT
            && row.element == self.element()
            && row.microversion == self.mid
            && row.document == self.link.document_id
            && row.host == self.link.host
    }
}

/// The further formats of the shapes of one export.
#[derive(Default)]
pub(crate) struct Formats {
    wanted: ShapeFormats,
    path: Option<PathBuf>,
    rows: Vec<Row>,
    /// Host, document, tab, and revision of each shape taken in this run.
    queued: HashSet<[String; 4]>,
    waiting: VecDeque<Job>,
    /// The shapes of this run with their files, for the check at its end.
    kept: Vec<Job>,
    /// The last refusal, and how often in a row it came.
    refused: (String, usize),
    told: bool,
    /// Onshape's request limit was reached: no more are asked for in this run.
    limited: bool,
    /// The check at the end is saving a damaged file again.
    repairing: bool,
}

/// Refusals in a row for the same reason before the format is no longer asked for.
const REFUSALS: usize = 5;

/// Whether a saved file is there with its size and still begins as it should.
fn right(file: &SavedFile) -> bool {
    file.right()
}

/// Whether a file begins like a Parasolid file in text form (`.x_t`).
pub(crate) fn valid_text(file: &mut std::fs::File) -> bool {
    let mut start = Vec::new();
    file.rewind().is_ok()
        && file.take(64).read_to_end(&mut start).is_ok()
        && content(&start) == Some("x_t")
}

/// What a file is, from its first bytes: its extension. None: neither Parasolid text nor a ZIP,
/// such as an error page.
pub(crate) fn content(start: &[u8]) -> Option<&'static str> {
    if start.starts_with(b"PK\x03\x04") {
        return Some("zip");
    }
    let text = start.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(start);
    text.starts_with(b"**ABCDEFG").then_some("x_t")
}

impl Formats {
    pub(crate) fn load(state_file: Option<&Path>, wanted: ShapeFormats) -> Self {
        let path = state_file.map(|state| Beside::Formats.path(state));
        let rows = path.as_deref().map(read_rows).unwrap_or_default();
        Self {
            wanted,
            path,
            rows,
            ..Self::default()
        }
    }

    pub(crate) fn queue(&mut self, job: Job) {
        if !self.wanted.parasolid {
            return;
        }
        let key = [
            job.link.host.as_str(),
            &job.link.document_id,
            job.element(),
            &job.mid,
        ]
        .map(str::to_owned);
        if self.queued.insert(key) {
            self.waiting.push_back(job);
        }
    }

    pub(crate) fn pop(&mut self) -> Option<Job> {
        self.waiting.pop_front()
    }

    /// Whether something is still to be asked for.
    pub(crate) fn left(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// One that was put aside, to be taken first again.
    pub(crate) fn put_back(&mut self, job: Job) {
        self.waiting.push_front(job);
    }

    pub(crate) fn unchecked(&self) -> bool {
        !self.kept.is_empty()
    }

    fn row(&self, job: &Job) -> Option<&Row> {
        self.rows.iter().find(|row| job.is(row))
    }

    /// Whether every file is still there and right.
    fn saved(&self, job: &Job) -> bool {
        self.row(job).is_some_and(|row| row.files.iter().all(right))
    }

    /// Save the Parasolid file of one shape, unless it is saved.
    pub(crate) fn save(&mut self, run: &mut Run<'_, '_, '_>, job: Job) -> Result<(), String> {
        let given_up = self.limited || self.refused.1 >= REFUSALS;
        let saved = run.f.with_disk(|| self.saved(&job))?;
        if !saved && (given_up || !self.save_one(run, &job)?) {
            return Ok(());
        }
        self.kept.push(job);
        Ok(())
    }

    /// Ask for one file. False: it failed, and is listed with its reason, or it was left out, or a
    /// request limit ended this kind. An error ends the run.
    fn save_one(&mut self, run: &mut Run<'_, '_, '_>, job: &Job) -> Result<bool, String> {
        run.f.check()?;
        disk::check(&run.opts.out_dir, run.free_space, run.events, false)?;
        if job.link.host != *run.host {
            run.f.use_host(&job.link.host)?;
            run.f.wait_for_sign_in(false)?;
            run.host.clone_from(&job.link.host);
        }
        let tab_name = job.tab_name();
        if !self.told {
            (run.events)(Event::Step {
                text: "Now the shapes as Parasolid. This is one more translation for each Part Studio and assembly.".into(),
            });
            self.told = true;
        }
        (run.events)(Event::Step {
            text: format!("Saving {tab_name} as Parasolid…"),
        });
        let address = address(&job.link, job.element());
        let names = [job.document.as_str(), tab_name, &address];
        let identity = (
            job.link.host.as_str(),
            job.link.document_id.as_str(),
            job.element(),
        );
        let started = run.clock.now();
        let (mut tried_again, mut waited) = (false, std::mem::take(&mut run.f.waited_before));
        let result = loop {
            let waits = run.f.waits;
            let e = match translate(run.f, job) {
                Ok(files) => break Ok(files),
                Err(e) => e,
            };
            run.f.check()?;
            // The export waits for the disk, and then saves this once more.
            if let Some(reason) = disk::trouble(&e).filter(|_| !fetch::ends_run(&e)) {
                return Err(reason.into());
            }
            let gone = disk::gone(&run.opts.out_dir);
            let broken = disk::halt_reason(&e)
                .or(gone)
                .or_else(|| disk::unwritable(&run.opts.out_dir));
            if let Some(reason) = broken {
                name_failure(&mut run.log.borrow_mut(), run.events, names, reason);
                return Err(if gone.is_some() { e } else { reason.to_owned() });
            }
            // The same rules as for a whole tab: see `Fetcher::only_this_limit`.
            if fetch::translation_limit(&e) {
                if run.f.only_this_limit(&e, waited)? {
                    break Err(fetch::item_limit(&e, waited));
                }
                if run.opts.wait_for_allowance {
                    waited = true;
                    run.f.wait_for_limit()?;
                    continue;
                }
            }
            if let Some(message) = kinds::limit(Kind::ShapeFormats, &e) {
                self.limited = true;
                (run.events)(Event::Step {
                    text: message.into(),
                });
                return Ok(false);
            }
            if fetch::ends_run(&e) {
                return Err(e);
            }
            // What Onshape was preparing before a long wait may be gone after it.
            if run.f.waits > waits && !tried_again {
                tried_again = true;
                continue;
            }
            break Err(e);
        };
        match result {
            // The document changed since its PDF or STEP file was saved: nothing is wrong, and a
            // later run saves the new revision.
            Err(e) if e.starts_with(bundle::CHANGED) && !self.repairing => {
                (run.events)(Event::Step {
                    text: format!(
                        "{tab_name}: the document changed, so the Parasolid file is left for a later run."
                    ),
                });
                Ok(false)
            }
            // A refusal about a document of somebody else is no failure, and says nothing about
            // others. A file that was saved and is lost now is one.
            Err(e) if job.used && linked::no_access(&e) && !self.repairing => {
                (run.events)(Event::Step {
                    text: format!(
                        "{tab_name}: Onshape does not let your account save the Parasolid file of this tab, which another design uses. Its STEP file is saved."
                    ),
                });
                Ok(false)
            }
            Ok(files) => {
                let size: u64 = files.iter().map(|file| file.size).sum();
                for file in &files {
                    (run.events)(Event::Saved {
                        path: bundle::display_path(&file.path),
                    });
                }
                self.rows.retain(|row| !job.is(row));
                self.rows.push(Row {
                    host: job.link.host.clone(),
                    document: job.link.document_id.clone(),
                    element: job.element().into(),
                    microversion: job.mid.clone(),
                    format: FORMAT.into(),
                    files,
                });
                resume::store(self.path.as_deref(), &self.rows)?;
                run.f.noted();
                item_log(
                    &mut run.log.borrow_mut(),
                    run.clock,
                    identity,
                    "saved",
                    Some(size),
                    started,
                )?;
                self.refused = Default::default();
                Ok(true)
            }
            Err(e) => {
                let plain = format!(
                    "Onshape could not export {tab_name} to Parasolid. Its STEP file is saved. {}",
                    e.trim()
                );
                item_log(
                    &mut run.log.borrow_mut(),
                    run.clock,
                    identity,
                    "failed",
                    None,
                    started,
                )?;
                run.summary.failed += 1;
                run.summary.record_failure(&plain);
                name_failure(&mut run.log.borrow_mut(), run.events, names, &plain);
                (run.events)(Event::Error { plain });
                // A translation that ends as FAILED counts like a refused request: it may be
                // something Onshape cannot do.
                if fetch::only_this_item(&e) && !e.ends_with(fetch::TRANSLATION_FAILED) {
                    self.refused = Default::default();
                } else {
                    if self.refused.0 != e {
                        self.refused = (e, 0);
                    }
                    self.refused.1 += 1;
                    if self.refused.1 == REFUSALS {
                        (run.events)(Event::Step {
                            text: format!("Onshape refused the last {REFUSALS} Parasolid files the same way, so no more are asked for in this export. The STEP files are not affected."),
                        });
                    }
                }
                Ok(false)
            }
        }
    }

    /// Look at the files of this run once more, and save one again when it is missing or damaged.
    /// No file is removed.
    pub(crate) fn check(&mut self, run: &mut Run<'_, '_, '_>) -> Result<(), String> {
        self.repairing = true;
        for job in std::mem::take(&mut self.kept) {
            run.f.check()?;
            let (files, not_right) = run.f.with_disk(|| {
                self.row(&job).map_or((0, 0), |row| {
                    let wrong = row.files.iter().filter(|file| !right(file)).count();
                    (row.files.len(), wrong)
                })
            })?;
            run.summary.checked += files;
            run.summary.not_right += not_right;
            if not_right == 0 {
                continue;
            }
            // A folder that is gone says nothing about the files in it.
            if !disk::watched() && !run.opts.out_dir.is_dir() {
                return Err(disk::UNAVAILABLE.into());
            }
            let saved = loop {
                if self.limited {
                    break false;
                }
                let saved = self.save_one(run, &job);
                if !disk_again(run.f, &saved)? {
                    break saved?;
                }
            };
            if !self.limited && !saved {
                // It failed, and is listed with its reason.
                *run.not_repaired += 1;
            } else if self.limited || !run.f.with_disk(|| self.saved(&job))? {
                let reason = if self.limited {
                    "A saved file was missing or damaged, and Onshape's request limit kept it from being saved again."
                } else {
                    "A saved file was missing or damaged, also after saving it again."
                };
                *run.not_repaired += 1;
                run.summary.failed += 1;
                run.summary.record_failure(reason);
                let address = address(&job.link, job.element());
                let names = [job.document.as_str(), job.tab_name(), &address];
                name_failure(&mut run.log.borrow_mut(), run.events, names, reason);
                (run.events)(Event::Error {
                    plain: reason.into(),
                });
            }
        }
        Ok(())
    }
}

/// What is asked for when a shape is translated to Parasolid.
pub(crate) fn request() -> Value {
    json!({
        "formatName": "PARASOLID", "storeInDocument": false, "notifyUser": false,
        "triggerAutoDownload": false, "grouping": true, "excludeHiddenEntities": false
    })
}

// POST /partstudios/d/{did}/{w|v}/{wvid}/e/{eid}/translations, and the same for an assembly.
// What Onshape answers for Parasolid is verified only during a real export, so every file it names
// is kept as it came when it begins like Parasolid text or like a ZIP. Its extension follows that.
fn translate(f: &mut Fetcher<'_>, job: &Job) -> Result<Vec<SavedFile>, String> {
    let link = &job.link;
    let kind = if job.tab["elementType"] == "ASSEMBLY" {
        "assemblies"
    } else {
        "partstudios"
    };
    let started = f.json(
        "POST",
        &format!(
            "/{kind}/d/{}/{}/{}/e/{}/translations",
            link.document_id,
            link.kind,
            link.workspace_or_version_id,
            job.element()
        ),
        "",
        Some(request()),
    )?;
    let done = f.translated(started)?;
    if done["requestState"] != "DONE" {
        return Err(fetch::translation_failure(&done));
    }
    let ids: Vec<&str> = done["resultExternalDataIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| !id.is_empty())
        .collect();
    if ids.is_empty() {
        return Err("Onshape did not provide a Parasolid result.".into());
    }
    let dir = job.step.parent().unwrap_or(Path::new("."));
    let stem = job.step.file_stem().unwrap_or_default().to_string_lossy();
    // All of them are downloaded before the first gets its name.
    let mut pending = Vec::new();
    let beside = job.step.with_extension("x_t");
    for id in &ids {
        let mut file = PendingFile::new(&beside).map_err(bundle::save_error)?;
        f.download(
            &format!("/documents/d/{}/externaldata/{id}", link.document_id),
            file.file(),
        )
        .map_err(bundle::save_error)?;
        let size = file.file().metadata().map_err(bundle::save_error)?.len();
        if size == 0 {
            return Err("Onshape returned an empty Parasolid file.".into());
        }
        let mut start = Vec::new();
        file.file().rewind().map_err(bundle::save_error)?;
        file.file()
            .take(64)
            .read_to_end(&mut start)
            .map_err(bundle::save_error)?;
        let Some(extension) = content(&start) else {
            return Err(
                "Onshape sent something that is not a Parasolid file, so it was not saved.".into(),
            );
        };
        pending.push((file, size, extension));
    }
    bundle::still_at(f, link, &job.mid)?;
    f.check()?;
    let count = pending.len();
    let mut files = Vec::new();
    let mut arrivals = Vec::new();
    for (n, (file, size, extension)) in pending.into_iter().enumerate() {
        let mut stem = stem.to_string();
        if count > 1 {
            stem = format!("{stem} - {} of {count}", n + 1);
        }
        // A ZIP says in its name what is in it.
        if extension == "zip" {
            stem = format!("{stem} Parasolid");
        }
        let path = f.output_path(dir, &stem, extension)?;
        arrivals.push((file, path.clone()));
        files.push(SavedFile { path, size });
    }
    f.expect(arriving::Note::Shape {
        tab: [
            job.link.host.clone(),
            job.link.document_id.clone(),
            job.element().into(),
            job.mid.clone(),
        ],
    });
    f.publish(arrivals).map_err(bundle::save_error)?;
    Ok(files)
}

/// Notes the files of a shape that were published and not noted.
pub(crate) fn take_over(
    state_file: &Path,
    tab: [String; 4],
    files: Vec<(PathBuf, u64)>,
) -> Result<(), String> {
    let path = Beside::Formats.path(state_file);
    let mut rows = read_rows(&path);
    let [host, document, element, microversion] = tab;
    rows.retain(|row| {
        row.format != FORMAT
            || row.element != element
            || row.microversion != microversion
            || row.document != document
            || row.host != host
    });
    rows.push(Row {
        host,
        document,
        element,
        microversion,
        format: FORMAT.into(),
        files: files
            .into_iter()
            .map(|(path, size)| SavedFile { path, size })
            .collect(),
    });
    resume::store(Some(&path), &rows)
}
