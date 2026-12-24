//! Drawings as DWG and DXF, beside their PDF. Each format is one more translation of a drawing.
//! The PDF stays the drawing's record in the progress file. The further files are listed in a
//! second file beside it, with `.drawings` added to its name, so that older versions can still
//! read the progress file.
use super::*;
use std::io::{Read, Seek};

/// The formats to save each drawing in beside PDF.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawingFormats {
    pub dwg: bool,
    pub dxf: bool,
}

impl DrawingFormats {
    /// Read a list such as `pdf,dwg`. PDF is always saved, so the list has to name it.
    pub fn parse(list: &str) -> Result<Self, String> {
        const WRONG: &str = "Drawing formats are a list of pdf, dwg, and dxf that includes pdf, such as pdf,dwg. PDF is always saved.";
        let mut formats = Self::default();
        let mut pdf = false;
        for name in list.split(',') {
            match name.trim().to_ascii_lowercase().as_str() {
                "pdf" => pdf = true,
                "dwg" => formats.dwg = true,
                "dxf" => formats.dxf = true,
                _ => return Err(WRONG.into()),
            }
        }
        if pdf {
            Ok(formats)
        } else {
            Err(WRONG.into())
        }
    }

    fn names(self) -> impl Iterator<Item = &'static str> {
        [(self.dwg, "dwg"), (self.dxf, "dxf")]
            .into_iter()
            .filter_map(|(wanted, name)| wanted.then_some(name))
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct SavedFile {
    pub(crate) path: PathBuf,
    pub(crate) size: u64,
}

impl SavedFile {
    pub(crate) fn there(&self) -> bool {
        std::fs::metadata(&self.path).is_ok_and(|m| m.is_file() && m.len() == self.size)
    }
}

/// One drawing in one format, at one revision.
#[derive(Clone, Serialize, Deserialize)]
struct Row {
    host: String,
    document: String,
    element: String,
    microversion: String,
    format: String,
    /// Usually one. Onshape may give several, for instance one for each sheet.
    files: Vec<SavedFile>,
}

impl Row {
    fn is(&self, job: &Job, format: &str) -> bool {
        self.format == format
            && self.element == job.element()
            && self.microversion == job.mid
            && self.document == job.link.document_id
            && self.host == job.link.host
    }
}

fn side_file(state_file: &Path) -> PathBuf {
    Beside::Drawings.path(state_file)
}

/// A missing or damaged list is an empty one: those files are asked for again.
fn read_rows(path: &Path) -> Vec<Row> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Every file listed beside this state file. Only reads.
pub(crate) fn side_files(state_file: &Path) -> Vec<SideFile> {
    read_rows(&side_file(state_file))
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

/// A drawing whose PDF is saved.
#[derive(Clone)]
pub(crate) struct Job {
    pub link: Link,
    /// The revision of the PDF.
    pub mid: String,
    /// The document's name as failed items show it.
    pub document: String,
    pub tab: Value,
    /// The name of the PDF without its extension.
    pub stem: String,
    /// The folder of the PDF: the other formats go beside it.
    pub dir: PathBuf,
}

impl Job {
    fn element(&self) -> &str {
        self.tab["id"].as_str().unwrap_or("")
    }
    fn tab_name(&self) -> &str {
        self.tab["name"].as_str().unwrap_or("Drawing")
    }
}

/// What the export lends for saving and checking.
pub(crate) struct Run<'a, 'f, 'l> {
    pub f: &'a mut Fetcher<'f>,
    pub opts: &'a Options,
    pub events: &'a dyn Fn(Event),
    pub log: &'a std::cell::RefCell<run_log::RunLog<'l>>,
    pub clock: &'a dyn Clock,
    pub free_space: &'a dyn Fn(&Path) -> std::io::Result<u64>,
    pub summary: &'a mut Summary,
    /// Items in a row that failed with a limit although Onshape answered other requests.
    pub own_limits: &'a mut usize,
    pub not_repaired: &'a mut usize,
    /// The website the browser is on.
    pub host: &'a mut String,
}

/// The further formats of one export.
#[derive(Default)]
pub(crate) struct Formats {
    wanted: DrawingFormats,
    path: Option<PathBuf>,
    rows: Vec<Row>,
    /// Host, document, tab, and revision of each drawing taken in this run.
    queued: HashSet<[String; 4]>,
    waiting: VecDeque<Job>,
    /// Files of this run's drawings, for the check at its end.
    kept: Vec<(Job, &'static str)>,
    /// The last refusal of each format, and how often in a row it came.
    refused: HashMap<&'static str, (String, usize)>,
    told: bool,
    /// Onshape's request limit was reached: no more are asked for in this run.
    limited: bool,
    /// The check at the end is saving a damaged file again.
    repairing: bool,
}

/// Refusals in a row for the same reason before a format is no longer asked for.
const REFUSALS: usize = 5;

impl Formats {
    pub(crate) fn load(state_file: Option<&Path>, wanted: DrawingFormats) -> Self {
        let path = state_file.map(side_file);
        let rows = path.as_deref().map(read_rows).unwrap_or_default();
        Self {
            wanted,
            path,
            rows,
            ..Self::default()
        }
    }

    pub(crate) fn queue(&mut self, job: Job) {
        if self.wanted == DrawingFormats::default() {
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

    fn row(&self, job: &Job, format: &str) -> Option<&Row> {
        self.rows.iter().find(|row| row.is(job, format))
    }

    /// Whether every file of this format is still there with its size.
    fn saved(&self, job: &Job, format: &str) -> bool {
        self.row(job, format)
            .is_some_and(|row| row.files.iter().all(SavedFile::there))
    }

    /// Save the formats of one drawing that are not saved yet.
    pub(crate) fn save(&mut self, run: &mut Run<'_, '_, '_>, job: Job) -> Result<(), String> {
        for format in self.wanted.names() {
            if !run.f.with_disk(|| self.saved(&job, format))? {
                let given_up = self.limited
                    || self
                        .refused
                        .get(format)
                        .is_some_and(|(_, count)| *count >= REFUSALS);
                if given_up || !self.save_one(run, &job, format)? {
                    continue;
                }
            }
            // A job that was put aside comes a second time.
            let kept = self.kept.iter().any(|(kept, as_format)| {
                *as_format == format && kept.mid == job.mid && kept.element() == job.element()
            });
            if !kept {
                self.kept.push((job.clone(), format));
            }
        }
        Ok(())
    }

    /// Ask for one format. False: it failed, and is listed with its reason, or a
    /// request limit ended this kind. An error ends the run.
    fn save_one(
        &mut self,
        run: &mut Run<'_, '_, '_>,
        job: &Job,
        format: &'static str,
    ) -> Result<bool, String> {
        run.f.check()?;
        disk::check(&run.opts.out_dir, run.free_space, run.events, false)?;
        if job.link.host != *run.host {
            run.f.use_host(&job.link.host)?;
            run.f.wait_for_sign_in(false)?;
            run.host.clone_from(&job.link.host);
        }
        let upper = format.to_ascii_uppercase();
        let tab_name = job.tab_name();
        if !self.told {
            (run.events)(Event::Step {
                text: "Now the drawings in the other formats you chose. Each format is one more translation per drawing.".into(),
            });
            self.told = true;
        }
        (run.events)(Event::Step {
            text: format!("Saving {tab_name} as {upper}…"),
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
            let e = match translate(run.f, job, format) {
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
            // The same rules as for a whole tab: one limit can be that of the item, a second one
            // in a row is the account's.
            if fetch::translation_limit(&e) {
                let wait = run.opts.wait_for_allowance;
                if run.f.session_works()? && (waited || *run.own_limits == 0 || !wait) {
                    *run.own_limits += 1;
                    break Err(fetch::item_limit(&e, waited));
                }
                if wait {
                    waited = true;
                    run.f.wait_for_limit()?;
                    continue;
                }
            }
            if let Some(message) = kinds::limit(Kind::DrawingFormats, &e) {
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
                        "{tab_name}: the document changed, so the {upper} file is left for a later run."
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
                self.rows.retain(|row| !row.is(job, format));
                self.rows.push(Row {
                    host: job.link.host.clone(),
                    document: job.link.document_id.clone(),
                    element: job.element().into(),
                    microversion: job.mid.clone(),
                    format: format.into(),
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
                *run.own_limits = 0;
                self.refused.remove(format);
                Ok(true)
            }
            Err(e) => {
                let plain = format!(
                    "Onshape could not export the drawing {tab_name} to {upper}. Its PDF is saved. {}",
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
                // A translation that ends as FAILED counts like a refused request: it may be a
                // format Onshape cannot make.
                if fetch::only_this_item(&e) && !e.ends_with(fetch::TRANSLATION_FAILED) {
                    self.refused.remove(format);
                } else {
                    let row = self.refused.entry(format).or_default();
                    if row.0 != e {
                        *row = (e, 0);
                    }
                    row.1 += 1;
                    if row.1 == REFUSALS {
                        (run.events)(Event::Step {
                            text: format!("Onshape refused the last {REFUSALS} {upper} files the same way, so no more are asked for in this export. The PDFs are not affected."),
                        });
                    }
                }
                Ok(false)
            }
        }
    }

    /// Look at the files of this run's drawings once more, and save a format again when one of
    /// its files is missing or has another size. No file is removed.
    pub(crate) fn check(&mut self, run: &mut Run<'_, '_, '_>) -> Result<(), String> {
        self.repairing = true;
        for (job, format) in std::mem::take(&mut self.kept) {
            run.f.check()?;
            let (files, not_right) = run.f.with_disk(|| {
                self.row(&job, format).map_or((0, 0), |row| {
                    let wrong = row.files.iter().filter(|file| !file.there()).count();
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
                let saved = self.save_one(run, &job, format);
                if !disk_again(run.f, &saved)? {
                    break saved?;
                }
            };
            if !self.limited && !saved {
                // It failed, and is listed with its reason.
                *run.not_repaired += 1;
            } else if self.limited || !run.f.with_disk(|| self.saved(&job, format))? {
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

/// What a file is, from its first bytes: its extension. None: not a drawing and not a ZIP, such
/// as an error page.
pub(crate) fn content(start: &[u8]) -> Option<&'static str> {
    if start.starts_with(b"PK\x03\x04") {
        Some("zip")
    } else if start.starts_with(b"AC10") {
        Some("dwg")
    } else if start.starts_with(b"AutoCAD Binary DXF") || text_dxf(start) {
        Some("dxf")
    } else {
        None
    }
}

/// A DXF as text is pairs of a group code and a value, one to a line. After any comments (999)
/// it opens with its first section.
fn text_dxf(start: &[u8]) -> bool {
    let start = start.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(start);
    let mut lines = start.split(|&byte| byte == b'\n').map(<[u8]>::trim_ascii);
    loop {
        match lines.find(|line| !line.is_empty()) {
            // The comment itself.
            Some(b"999") => {
                lines.next();
            }
            Some(b"0") => return lines.next() == Some(&b"SECTION"[..]),
            _ => return false,
        }
    }
}

// POST /drawings/d/{did}/{w|v}/{wvid}/e/{eid}/translations, as for the PDF. What Onshape answers
// for DWG and DXF is verified only during a real export, so every file it names is kept as it
// came, if it begins like a DWG, a DXF, or a ZIP. Its extension follows what it is.
fn translate(f: &mut Fetcher<'_>, job: &Job, format: &str) -> Result<Vec<SavedFile>, String> {
    let upper = format.to_ascii_uppercase();
    let link = &job.link;
    let started = f.json(
        "POST",
        &format!(
            "/drawings/d/{}/{}/{}/e/{}/translations",
            link.document_id,
            link.kind,
            link.workspace_or_version_id,
            job.element()
        ),
        "",
        Some(drawing::request(&upper)),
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
        return Err(format!("Onshape did not provide a {upper} result."));
    }
    // All of them are downloaded before the first gets its name.
    let mut pending = Vec::new();
    let beside = job.dir.join(format!("{}.{format}", job.stem));
    for id in &ids {
        let mut file = PendingFile::new(&beside).map_err(bundle::save_error)?;
        f.download(
            &format!("/documents/d/{}/externaldata/{id}", link.document_id),
            file.file(),
        )
        .map_err(bundle::save_error)?;
        let size = file.file().metadata().map_err(bundle::save_error)?.len();
        if size == 0 {
            return Err(format!("Onshape returned an empty {upper} file."));
        }
        let mut start = Vec::new();
        file.file().rewind().map_err(bundle::save_error)?;
        // Enough for the comments a DXF may open with.
        file.file()
            .take(65_536)
            .read_to_end(&mut start)
            .map_err(bundle::save_error)?;
        let Some(kind) = content(&start) else {
            return Err(format!(
                "Onshape sent something that is not a {upper} file, so it was not saved."
            ));
        };
        pending.push((file, size, kind));
    }
    bundle::still_at(f, link, &job.mid)?;
    f.check()?;
    let count = pending.len();
    let mut files = Vec::new();
    let mut arrivals = Vec::new();
    for (n, (file, size, kind)) in pending.into_iter().enumerate() {
        let mut stem = job.stem.clone();
        if count > 1 {
            stem = format!("{stem} - {} of {count}", n + 1);
        }
        // DWG and DXF files can come in a ZIP each, so its name says which this is.
        if kind == "zip" {
            stem = format!("{stem} {upper}");
        }
        let path = f.output_path(&job.dir, &stem, kind)?;
        arrivals.push((file, path.clone()));
        files.push(SavedFile { path, size });
    }
    f.expect(arriving::Note::Drawing {
        tab: [
            job.link.host.clone(),
            job.link.document_id.clone(),
            job.element().into(),
            job.mid.clone(),
        ],
        format: format.into(),
    });
    f.publish(arrivals).map_err(bundle::save_error)?;
    Ok(files)
}

/// Notes the files of a drawing that were published and not noted.
pub(crate) fn take_over(
    state_file: &Path,
    tab: [String; 4],
    format: String,
    files: Vec<(PathBuf, u64)>,
) -> Result<(), String> {
    let path = side_file(state_file);
    let mut rows = read_rows(&path);
    let [host, document, element, microversion] = tab;
    rows.retain(|row| {
        row.format != format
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
        format,
        files: files
            .into_iter()
            .map(|(path, size)| SavedFile { path, size })
            .collect(),
    });
    resume::store(Some(&path), &rows)
}
