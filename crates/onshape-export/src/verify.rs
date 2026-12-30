//! Checks of saved files against the saved-progress file: of a whole folder, which only reads (for
//! the command and for the window), and of the tabs of one export at its end.
use super::*;
use std::io::{BufReader, Read, Seek, SeekFrom};

/// Counts from [`verify`]. A file falls in at most one problem count.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct VerifyReport {
    /// Recorded files examined (each distinct path once).
    pub checked: usize,
    /// Recorded files that are no longer on disk.
    pub missing: usize,
    /// Recorded files whose size differs from the recorded size, or that are no longer files.
    pub changed: usize,
    /// Bundles with a damaged directory, member, or checksum.
    pub bad_bundles: usize,
    /// STEP files without a valid ISO-10303-21 header and ending.
    pub bad_step: usize,
    /// Drawing PDFs without a valid %PDF- header and %%EOF ending.
    pub bad_pdf: usize,
    /// Parasolid files without the header of one.
    pub bad_parasolid: usize,
    /// Other exported formats without their known header.
    pub bad_formats: usize,
    /// An interrupted rename left a valid plan beside the state file. Running the export again
    /// finishes it. Files it moves are looked up at their old or new path.
    pub rename_pending: bool,
    /// Lists beside the progress file that could not be read.
    pub lists_unreadable: usize,
    /// Histories without the shape after their last step, from version 0.2.2 or earlier. The files
    /// are not damaged, and an export into the folder completes those of unchanged designs.
    pub short_histories: usize,
    /// The same of earlier revisions, with a later history of the same tab in the folder.
    pub short_older_histories: usize,
}
impl VerifyReport {
    /// True when no recorded file has a problem.
    pub fn ok(&self) -> bool {
        let damaged =
            self.bad_bundles + self.bad_step + self.bad_pdf + self.bad_parasolid + self.bad_formats;
        self.missing + self.changed + damaged + self.lists_unreadable == 0
    }
}

const UNREADABLE: &str =
    "Could not read the saved progress file. Pass --state FILE with the file the export used.";

fn has_extension(path: &Path, wanted: &str) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case(wanted))
}

/// Check the start and end of a STEP file without reading the middle.
fn valid_step(path: &Path) -> bool {
    std::fs::File::open(path).is_ok_and(|mut file| whole_step(&mut file))
}

pub(crate) fn whole_step(file: &mut std::fs::File) -> bool {
    drawing::ends(file, 256).is_ok_and(|(head, tail)| {
        head.trim_ascii_start().starts_with(b"ISO-10303-21;")
            && tail.trim_ascii_end().ends_with(b"END-ISO-10303-21;")
    })
}

/// Walk the zip central directory: every entry must be well formed and point at a local header.
fn valid_directory(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return false;
    };
    let mut tail = [0; 22];
    if len < 22 || file.seek(SeekFrom::End(-22)).is_err() || file.read_exact(&mut tail).is_err() {
        return false;
    }
    let count = u16::from_le_bytes([tail[10], tail[11]]) as usize;
    let size = u32::from_le_bytes(tail[12..16].try_into().unwrap()) as u64;
    let start = u32::from_le_bytes(tail[16..20].try_into().unwrap()) as u64;
    if start.checked_add(size) != Some(len - 22) {
        return false;
    }
    let (mut offset, mut seen) = (start, 0usize);
    while offset < start + size {
        helper::heard();
        let mut head = [0; 46];
        if offset + 46 > start + size
            || file.seek(SeekFrom::Start(offset)).is_err()
            || file.read_exact(&mut head).is_err()
            || head[..4] != 0x02014b50u32.to_le_bytes()
        {
            return false;
        }
        let field = |i: usize| u64::from(u16::from_le_bytes([head[i], head[i + 1]]));
        let local = u64::from(u32::from_le_bytes(head[42..46].try_into().unwrap()));
        offset += 46 + field(28) + field(30) + field(32);
        let mut signature = [0; 4];
        if offset > start + size
            || local >= start
            || file.seek(SeekFrom::Start(local)).is_err()
            || file.read_exact(&mut signature).is_err()
            || signature != 0x04034b50u32.to_le_bytes()
        {
            return false;
        }
        seen += 1;
    }
    seen == count
}

/// Read the rename plan beside the state file without changing it. A missing or damaged plan
/// gives `None`.
fn pending_rename(state_file: &Path) -> Option<resume::Rename> {
    let bytes = std::fs::read(resume::journal(state_file)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// What is wrong with one saved file.
enum Problem {
    Missing,
    Changed,
    Bundle,
    Step,
    Pdf,
    Parasolid,
    Format,
}

/// Look at one saved file: whether it is there, then its recorded size, then how its format begins
/// and ends. Bundle members are read in pieces, with their checksums.
fn problem(path: &Path, size: Option<u64>, uploaded: bool) -> Option<Problem> {
    let found = file_problem(path, size, uploaded);
    if found.is_none() && !uploaded && has_extension(path, "onshape-bundle") {
        (bundle::members_match(path, &AtomicBool::new(false)) != Some(true))
            .then_some(Problem::Bundle)
    } else {
        found
    }
}

/// Presence, size, and format boundaries, before the cancellable reading of bundle members.
fn file_problem(path: &Path, size: Option<u64>, uploaded: bool) -> Option<Problem> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Some(Problem::Missing);
    };
    if !meta.is_file() || size.is_some_and(|size| size != meta.len()) {
        Some(Problem::Changed)
    } else if uploaded {
        // The person's own file: only its presence and size can be checked.
        None
    } else if has_extension(path, "onshape-bundle") {
        (!bundle::valid_tail(path) || !valid_directory(path)).then_some(Problem::Bundle)
    } else if has_extension(path, "step") {
        (!valid_step(path)).then_some(Problem::Step)
    } else if has_extension(path, "pdf") {
        let valid = std::fs::File::open(path).is_ok_and(|mut file| drawing::valid_pdf(&mut file));
        (!valid).then_some(Problem::Pdf)
    } else if has_extension(path, "x_t") {
        let valid =
            std::fs::File::open(path).is_ok_and(|mut file| shape_formats::valid_text(&mut file));
        (!valid).then_some(Problem::Parasolid)
    } else if ["dwg", "dxf", "zip"]
        .iter()
        .any(|ext| has_extension(path, ext))
    {
        let valid = std::fs::File::open(path).is_ok_and(|file| {
            let mut start = Vec::new();
            file.take(65_536).read_to_end(&mut start).is_ok()
                && drawing_formats::content(&start).is_some_and(|kind| has_extension(path, kind))
        });
        (!valid).then_some(Problem::Format)
    } else {
        None
    }
}

/// The same checks for files in the passes that save a format again.
pub(crate) fn format_file_right(path: &Path, size: u64) -> bool {
    problem(path, Some(size), false).is_none()
}

/// The files of one saved tab, looked at when its export ends.
#[derive(Default)]
pub(crate) struct TabCheck {
    /// Files looked at.
    pub files: usize,
    /// Files that are missing or damaged.
    pub not_right: usize,
    /// Those of them that are uploaded files or studios: other revisions can name them too.
    pub uploaded: Vec<PathBuf>,
    /// STEP files written again from their bundle, without asking Onshape.
    pub restored: Vec<PathBuf>,
    /// The records to take out of the saved progress: a file of theirs is not right. No file is
    /// removed.
    pub take_out: Vec<PathBuf>,
    /// One of those files is missing.
    pub missing: bool,
    /// A record with all its files right is left.
    pub right: bool,
}

/// Check the files of one tab at one revision: host, document, tab, and revision.
pub(crate) fn check_tab(
    state: &mut resume::State,
    [host, document, element, mid]: [&str; 4],
    save_step: bool,
) -> Result<TabCheck, String> {
    let mut tab = TabCheck::default();
    for index in state.indices(host, document, element, mid) {
        let size = state.size_at(index);
        let record = state.record_mut(index);
        let found = problem(&record.path, size, record.uploaded);
        tab.files += 1;
        if record.uploaded {
            tab.uploaded.push(record.path.clone());
        }
        let mut wrong = usize::from(found.is_some());
        let mut missing = matches!(found, Some(Problem::Missing));
        let step = record
            .step_path
            .clone()
            .filter(|step| save_step && !record.uploaded && *step != record.path);
        if let Some(step) = step {
            tab.files += 1;
            match problem(&step, None, false) {
                None => {}
                Some(Problem::Missing) if found.is_none() => {
                    // The bundle holds a copy.
                    tab.not_right += 1;
                    match resume::restore_step(record)? {
                        resume::RestoredStep::Written(path)
                            if problem(&path, None, false).is_none() =>
                        {
                            tab.restored.push(path);
                        }
                        _ => {
                            tab.missing = true;
                            tab.take_out.push(record.path.clone());
                            continue;
                        }
                    }
                }
                Some(found) => {
                    wrong += 1;
                    missing |= matches!(found, Problem::Missing);
                }
            }
        }
        tab.not_right += wrong;
        if wrong == 0 {
            tab.right = true;
        } else {
            tab.missing |= missing;
            tab.take_out.push(record.path.clone());
        }
    }
    Ok(tab)
}

/// A file that is listed beside the progress file and not in it.
pub(crate) struct SideFile {
    pub host: String,
    pub document: String,
    pub element: String,
    pub microversion: String,
    pub path: PathBuf,
    pub size: u64,
    pub uploaded: bool,
}

/// Every file that a list beside the progress file names with its size.
pub(crate) fn side_files(state_file: &Path) -> Vec<SideFile> {
    Beside::ALL
        .iter()
        .flat_map(|list| list.files(state_file))
        .collect()
}

/// One file a progress file lists.
struct Listed {
    path: PathBuf,
    size: Option<u64>,
    uploaded: bool,
}

/// The files of the rows of a progress file, each path once.
fn listed(rows: &[Value]) -> Result<Vec<Listed>, String> {
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for row in rows {
        let path = row
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| UNREADABLE.to_owned())?;
        let step = row.get("step_path").and_then(Value::as_str);
        let size = row.get("file_size").and_then(Value::as_u64);
        let uploaded = row.get("uploaded").and_then(Value::as_bool) == Some(true);
        for (path, size) in [(Some(path), size), (step, None)] {
            let Some(path) = path.map(PathBuf::from) else {
                continue;
            };
            if seen.insert(path.clone()) {
                files.push(Listed {
                    path,
                    size,
                    uploaded,
                });
            }
        }
    }
    Ok(files)
}

/// Check every file that `state_file` and the lists beside it name, in `folder`: the same files and
/// the same rules as [`check_folder`], so also a folder that was moved or copied. Reads only; counts
/// files, never names.
pub fn verify_folder(folder: &Path, state_file: &Path) -> Result<VerifyReport, String> {
    // Windows long paths need a full path, so a relative one is resolved first.
    let full = |path: &Path| {
        let path = std::path::absolute(path).map_err(|_| UNREADABLE.to_owned())?;
        output_folder(&path)
    };
    let (folder, state_file) = (full(folder)?, full(state_file)?);
    let file = std::fs::File::open(&state_file).map_err(|_| UNREADABLE.to_owned())?;
    let rows: Vec<Value> = serde_json::from_reader(BufReader::new(helper::Heard(file)))
        .map_err(|_| UNREADABLE.to_owned())?;
    let mut check = FolderCheck::default();
    let targets = listed_targets(&rows, &state_file, &folder, &mut check)?;
    let mut report = VerifyReport {
        rename_pending: check.rename_pending,
        lists_unreadable: check.lists_unreadable,
        ..Default::default()
    };
    let never = AtomicBool::new(false);
    for target in targets {
        let Some(found) = fault(&target, &folder, &never) else {
            break;
        };
        report.checked += 1;
        match found {
            None if !is_short(&target) => {}
            None if target.older => report.short_older_histories += 1,
            None => report.short_histories += 1,
            Some((Problem::Missing, _)) => report.missing += 1,
            Some((Problem::Changed, _)) => report.changed += 1,
            Some((Problem::Bundle, _)) => report.bad_bundles += 1,
            Some((Problem::Step, _)) => report.bad_step += 1,
            Some((Problem::Pdf, _)) => report.bad_pdf += 1,
            Some((Problem::Parasolid, _)) => report.bad_parasolid += 1,
            Some((Problem::Format, _)) => report.bad_formats += 1,
        }
    }
    Ok(report)
}

/// Whether this is a right file with a history that lacks the shape after its last step.
fn is_short(target: &Target) -> bool {
    !target.uploaded
        && target
            .path
            .extension()
            .is_some_and(|e| e == "onshape-bundle")
        && matches!(
            old_histories::look(&target.path),
            Ok(old_histories::Look::Short(_))
        )
}

/// [`verify_folder`] of the folder that holds the progress file.
#[cfg(test)]
pub(crate) fn verify(state_file: &Path) -> Result<VerifyReport, String> {
    verify_folder(state_file.parent().unwrap_or(Path::new(".")), state_file)
}

/// What a check of a folder could compare the files with.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileList {
    /// The progress file says which files there should be, and their sizes.
    Read,
    /// No progress file: the files in the folder are checked by how they are built.
    #[default]
    Missing,
    /// A progress file that cannot be read. The same checks as without one.
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    Missing,
    /// Not the size it had when it was saved.
    Size,
    Damaged,
}

/// A file that is not right.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BadFile {
    /// Its name, from the folder.
    pub file: String,
    pub fault: Fault,
    /// The person's own file, saved as it is.
    pub uploaded: bool,
    /// An export into this folder saves it again.
    pub replaced: bool,
}

/// What [`check_folder`] found. A file is in `bad` at most once.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct FolderCheck {
    pub list: FileList,
    /// Files to look at.
    pub total: usize,
    pub checked: usize,
    pub bad: Vec<BadFile>,
    /// The progress file names the files in another folder: this one was moved or copied.
    pub moved: bool,
    pub rename_pending: bool,
    pub stopped: bool,
    /// Without a progress file: files of kinds that cannot be checked.
    pub not_checked: usize,
    /// Without a progress file: folders inside that could not be opened.
    pub folders_not_opened: usize,
    /// Lists beside the progress file that could not be read.
    pub lists_unreadable: usize,
    /// Histories without the shape after their last step, from version 0.2.2 or earlier. The files
    /// are not damaged, and an export into the folder completes those of unchanged designs.
    pub short_histories: usize,
    /// The same of earlier revisions, with a later history of the same tab in the folder.
    pub short_older_histories: usize,
    /// Histories that are right and have no page to read yet: see [`crate::make_history_pages`].
    pub without_page: usize,
}

pub(crate) const NO_FOLDER: &str = "This folder cannot be read. Choose another one.";
const FOLDER_IN_USE: &str =
    "An export is using this folder. Wait for it to finish, or stop it, then check again.";

/// One file for [`check_folder`] to look at.
#[derive(Clone)]
struct Target {
    path: PathBuf,
    size: Option<u64>,
    uploaded: bool,
    /// Only the shape of a Part Studio so far: an export takes a file of the right size as it is.
    shape: bool,
    /// A history of an earlier revision: the progress file has a later one of the same tab.
    older: bool,
}

/// The file name of a recorded path, also of one written on another system.
pub(crate) fn recorded_name(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// Whether two paths name one folder.
pub(crate) fn same_folder(a: &Path, b: &Path) -> bool {
    a == b
        || matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(a), Ok(b)) if a == b
        )
}

/// Where a recorded file belongs below the folder it was saved into (empty: in that folder
/// itself), and whether that was another folder than the one being checked. `sorted` is the folder
/// that the list of folders names for its document.
pub(crate) fn below(recorded: &Path, folder: &Path, sorted: Option<&str>) -> (PathBuf, bool) {
    if let Some(parent) = recorded.parent() {
        if same_folder(parent, folder) {
            return (PathBuf::new(), false);
        }
        if let Ok(inner) = parent.strip_prefix(folder) {
            // Only plain names: ".." would lead out of the folder again.
            if inner
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
            {
                return (inner.to_path_buf(), false);
            }
        }
    }
    // Also a path written on another system.
    let text = recorded.to_string_lossy().replace('\\', "/");
    let parent = text.rsplit_once('/').map_or("", |(parent, _)| parent);
    let base = sorted.and_then(|sorted| {
        let base = parent.strip_suffix(sorted)?.strip_suffix('/')?;
        Some((sorted, base))
    });
    match base {
        Some((sorted, base)) => {
            let mut inner = PathBuf::new();
            inner.extend(sorted.split('/'));
            (inner, !same_folder(Path::new(base), folder))
        }
        None => (PathBuf::new(), true),
    }
}

/// Where a listed file is in the chosen folder, `inner` folders down: under its own name, or under
/// the other one of an interrupted rename. Never the recorded folder, which can hold another copy.
pub(crate) fn place(
    recorded: &Path,
    folder: &Path,
    inner: &Path,
    plan: Option<&resume::Rename>,
) -> PathBuf {
    let name = recorded_name(recorded);
    let top = folder.join(&name);
    let dir = folder.join(inner);
    let path = if inner.as_os_str().is_empty() {
        top.clone()
    } else {
        dir.join(&name)
    };
    if std::fs::metadata(&path).is_ok() {
        return path;
    }
    // Saved straight into a folder that happens to be named like the one of its document.
    if top != path && top.is_file() {
        return top;
    }
    plan.and_then(|plan| {
        plan.moves.iter().find_map(|(old, new)| {
            let (old, new) = (recorded_name(old), recorded_name(new));
            let other = if old == name {
                new
            } else if new == name {
                old
            } else {
                return None;
            };
            Some(dir.join(other)).filter(|other| other.is_file())
        })
    })
    .unwrap_or(path)
}

/// Use each list's own schema, including its defaults for older backups. Export loaders may
/// recover from a damaged list by treating it as empty; a check must say that it was not read.
fn unreadable_lists(state_file: &Path) -> usize {
    fn readable<T: serde::de::DeserializeOwned>(file: std::fs::File) -> bool {
        serde_json::from_reader::<_, T>(BufReader::new(helper::Heard(file))).is_ok()
    }
    Beside::ALL
        .iter()
        .filter(|list| {
            if !matches!(
                list,
                Beside::Shapes
                    | Beside::Definitions
                    | Beside::Drawings
                    | Beside::Formats
                    | Beside::Configurations
                    | Beside::Versions
                    | Beside::Parts
                    | Beside::Documents
                    | Beside::Folders
            ) {
                return false;
            }
            let file = match std::fs::File::open(list.path(state_file)) {
                Ok(file) => file,
                Err(error) => return error.kind() != std::io::ErrorKind::NotFound,
            };
            !match list {
                Beside::Shapes => readable::<Vec<resume::Shape>>(file),
                Beside::Definitions => readable::<Vec<definitions::Row>>(file),
                Beside::Drawings => readable::<Vec<drawing_formats::Row>>(file),
                Beside::Formats => readable::<Vec<shape_formats::Row>>(file),
                Beside::Configurations => readable::<Vec<configurations::Tab>>(file),
                Beside::Versions => readable::<Vec<named_versions::Row>>(file),
                Beside::Documents => readable::<Vec<document_info::Row>>(file),
                Beside::Folders => readable::<folders::Stored>(file),
                Beside::Parts => parts::readable_list(file),
                _ => unreachable!(),
            }
        })
        .count()
}

/// The files that a progress file and the list of shapes beside it name.
fn listed_targets(
    rows: &[Value],
    state_file: &Path,
    folder: &Path,
    check: &mut FolderCheck,
) -> Result<Vec<Target>, String> {
    check.lists_unreadable = unreadable_lists(state_file);
    let plan = pending_rename(state_file);
    check.rename_pending = plan.is_some();
    let mut targets = Vec::new();
    let mut seen = HashSet::new();
    let sorted = folders::document_folders_in(folder, state_file);
    let text = |row: &Value, key: &str| row.get(key).and_then(Value::as_str).map(str::to_owned);
    let host = |row: &Value| text(row, "host").unwrap_or_else(|| "cad.onshape.com".into());
    // The document of each listed file.
    let mut documents: HashMap<String, String> = HashMap::new();
    for row in rows {
        let document = text(row, "document").unwrap_or_default();
        let key = folders::document_key(&host(row), &document);
        for path in [text(row, "path"), text(row, "step_path")] {
            documents.extend(path.map(|path| (path, key.clone())));
        }
    }
    // The progress file is in the order of saving.
    let mut newest = HashSet::new();
    let mut older = HashSet::new();
    for row in rows.iter().rev() {
        let path = text(row, "path").unwrap_or_default();
        if has_extension(Path::new(&path), "onshape-bundle") {
            let tab = ["document", "element", "workspace"].map(|key| text(row, key));
            if !newest.insert((host(row), tab)) {
                older.insert(path);
            }
        }
    }
    for file in listed(rows)? {
        helper::heard();
        let earlier = older.contains(&*file.path.to_string_lossy());
        let document = documents.get(&*file.path.to_string_lossy());
        let own = document.and_then(|key| sorted.get(key));
        let (inner, moved) = below(&file.path, folder, own.map(String::as_str));
        check.moved |= moved;
        let path = place(&file.path, folder, &inner, plan.as_ref());
        if seen.insert(path.clone()) {
            targets.push(Target {
                path,
                size: file.size,
                uploaded: file.uploaded,
                shape: false,
                older: earlier,
            });
        }
    }
    // A tab in the progress file is complete. Its entry in the list of shapes may be out of date.
    let complete: HashSet<_> = rows
        .iter()
        .map(|row| {
            (
                host(row),
                text(row, "document"),
                text(row, "element"),
                text(row, "microversion"),
            )
        })
        .collect();
    for shape in resume::Shapes::load(Some(state_file)).rows() {
        let key = (
            shape.host.clone(),
            Some(shape.document.clone()),
            Some(shape.element.clone()),
            Some(shape.microversion.clone()),
        );
        let Some(step) = shape.step.as_ref().filter(|_| !complete.contains(&key)) else {
            continue;
        };
        let own = sorted.get(&folders::document_key(&shape.host, &shape.document));
        let (inner, moved) = below(&step.path, folder, own.map(String::as_str));
        check.moved |= moved;
        let path = place(&step.path, folder, &inner, plan.as_ref());
        if seen.insert(path.clone()) {
            targets.push(Target {
                path,
                size: Some(step.size),
                uploaded: false,
                shape: true,
                older: false,
            });
        }
    }
    // Lists of parts, further formats of drawings, further formats of shapes, other
    // configurations, and version files.
    for file in side_files(state_file) {
        helper::heard();
        let own = sorted.get(&folders::document_key(&file.host, &file.document));
        let (inner, moved) = below(&file.path, folder, own.map(String::as_str));
        check.moved |= moved;
        let path = place(&file.path, folder, &inner, plan.as_ref());
        if seen.insert(path.clone()) {
            targets.push(Target {
                path,
                size: Some(file.size),
                uploaded: file.uploaded,
                shape: false,
                older: false,
            });
        }
    }
    // The files about the documents and their parts: only their presence, since the person may
    // change them.
    for name in Beside::ALL.iter().flat_map(|list| list.names(state_file)) {
        let mut path = folder.to_path_buf();
        path.extend(name.split('/'));
        if seen.insert(path.clone()) {
            targets.push(Target {
                path,
                size: None,
                uploaded: false,
                shape: false,
                older: false,
            });
        }
    }
    Ok(targets)
}

/// The files in a folder without a progress file whose format can be checked. Links are not
/// followed.
fn found_targets(folder: &Path, cancel: &AtomicBool, check: &mut FolderCheck) -> Vec<Target> {
    let mut paths = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    while let Some(next) = folders.pop() {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&next) else {
            check.folders_not_opened += 1;
            continue;
        };
        for entry in entries {
            helper::heard();
            if cancel.load(Ordering::SeqCst) {
                break;
            }
            let Ok(entry) = entry else {
                check.folders_not_opened += 1;
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                check.not_checked += 1;
                continue;
            };
            // Hidden files and the export's own logs are not saved designs.
            if name.starts_with('.') || name.starts_with("lifeboat-onshape") {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                if ["onshape-bundle", "step", "pdf", "x_t", "dwg", "dxf", "zip"]
                    .iter()
                    .any(|wanted| has_extension(&path, wanted))
                {
                    paths.push(path);
                } else if !(name.ends_with(".history.html") && history_page::readable(&path)) {
                    // The page beside a history is made from it, so it is no saved item.
                    check.not_checked += 1;
                }
            }
        }
    }
    paths.sort();
    paths
        .into_iter()
        .map(|path| Target {
            path,
            size: None,
            uploaded: false,
            shape: false,
            older: false,
        })
        .collect()
}

/// Look at one file of a check of `folder`, with the checksums inside a bundle. The problem, and
/// whether an export into the folder saves the file again. `None` when stopped before the file was
/// read to its end.
fn fault(target: &Target, folder: &Path, cancel: &AtomicBool) -> Option<Option<(Problem, bool)>> {
    // A link that leads out of the folder: what it leads to is no part of this backup.
    if moved::leads_outside(&target.path, folder) {
        return Some(Some((Problem::Missing, false)));
    }
    Some(
        match file_problem(&target.path, target.size, target.uploaded) {
            Some(Problem::Step) => Some((Problem::Step, !target.shape)),
            Some(found) => Some((found, true)),
            None if !target.uploaded && has_extension(&target.path, "onshape-bundle") => {
                // Not promised as replaced: an export reads the bundles of its own tabs only.
                (!bundle::members_match(&target.path, cancel)?).then_some((Problem::Bundle, false))
            }
            None => None,
        },
    )
}

const DISK_NO_ANSWER: &str = "The backup disk does not answer. Check the disk, or the connection to the network folder, then check again. Nothing was changed.";

type ReadLocks = (Option<std::fs::File>, Option<std::fs::File>);

/// All disk work, including locks, list discovery, and closing files, uses the same helper as
/// exports. A late read cannot block Stop or start a second hanging thread for this folder.
struct FolderReader<'a> {
    helper: Arc<helper::Helper>,
    cancel: &'a AtomicBool,
    worker_cancel: Arc<AtomicBool>,
    locks: Option<ReadLocks>,
}
impl FolderReader<'_> {
    fn ask<T: Send + 'static>(
        &self,
        look: impl FnOnce(Arc<AtomicBool>) -> T + Send + 'static,
    ) -> Result<T, String> {
        let first = std::cell::Cell::new(true);
        let stopped = || {
            let initial = first.replace(false);
            let stopped = self.cancel.load(Ordering::SeqCst);
            self.worker_cancel.store(stopped, Ordering::SeqCst);
            stopped && !initial
        };
        let cancel = self.worker_cancel.clone();
        #[cfg(test)]
        let slow = disk::slow::folder();
        #[cfg(test)]
        let limit = slow
            .as_ref()
            .map_or(helper::ANSWERS_WITHIN, |slow| slow.limit);
        #[cfg(not(test))]
        let limit = helper::ANSWERS_WITHIN;
        self.helper
            .ask_heard(limit, &stopped, move || {
                #[cfg(test)]
                if let Some(slow) = slow {
                    slow.wait();
                }
                look(cancel)
            })
            .ok_or_else(|| DISK_NO_ANSWER.to_owned())
    }
}
impl Drop for FolderReader<'_> {
    fn drop(&mut self) {
        if let Some(locks) = self.locks.take() {
            self.helper.later(move || drop(locks));
        }
    }
}

/// Check the files of a backup folder for a person: every file the progress file named
/// `state_name` lists, or, without it, every file whose format can be checked. Reads only, needs no
/// sign-in, and writes nothing. `progress` gets the number of files looked at and the total.
pub fn check_folder(
    folder: &Path,
    state_name: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<FolderCheck, String> {
    let folder = std::path::absolute(folder).map_err(|_| NO_FOLDER.to_owned())?;
    let folder = output_folder(&folder)?;
    let mut check = FolderCheck::default();
    if cancel.load(Ordering::SeqCst) {
        check.stopped = true;
        return Ok(check);
    }
    let mut reader = FolderReader {
        helper: helper::Helper::of(&folder),
        cancel,
        worker_cancel: Arc::new(AtomicBool::new(false)),
        locks: None,
    };
    let state_file = folder.join(state_name);
    let place = folder.clone();
    let name = state_name.to_owned();
    let (targets, found, locks) = reader.ask(move |cancel| {
        std::fs::read_dir(&place).map_err(|_| NO_FOLDER.to_owned())?;
        let in_use = |()| FOLDER_IN_USE.to_owned();
        let state_lock =
            resume::hold_for_reading(&place.join(format!("{name}.lock"))).map_err(in_use)?;
        let log_lock =
            resume::hold_for_reading(&place.join("lifeboat-onshape.log.lock")).map_err(in_use)?;
        let mut check = FolderCheck::default();
        let rows = match std::fs::File::open(&state_file) {
            Ok(file) => {
                serde_json::from_reader::<_, Vec<Value>>(BufReader::new(helper::Heard(file)))
                    .map(Some)
                    .map_err(|_| ())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(()),
        };
        let targets = match rows {
            Ok(Some(rows)) => match listed_targets(&rows, &state_file, &place, &mut check) {
                Ok(targets) => {
                    check.list = FileList::Read;
                    targets
                }
                Err(_) => {
                    check = FolderCheck {
                        list: FileList::Unreadable,
                        lists_unreadable: unreadable_lists(&state_file),
                        ..Default::default()
                    };
                    found_targets(&place, &cancel, &mut check)
                }
            },
            other => {
                check.list = if other.is_err() {
                    FileList::Unreadable
                } else {
                    FileList::Missing
                };
                check.lists_unreadable = unreadable_lists(&state_file);
                found_targets(&place, &cancel, &mut check)
            }
        };
        Ok::<_, String>((targets, check, (state_lock, log_lock)))
    })??;
    check = found;
    reader.locks = Some(locks);
    check.total = targets.len();
    progress(0, check.total);
    for target in targets {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        let file = target.clone();
        let place = folder.clone();
        let looked = reader.ask(move |cancel| {
            let found = fault(&file, &place, &cancel)?;
            let history = !file.uploaded && history_page::is_history(&file.path);
            let right = found.is_none();
            let short = right && is_short(&file);
            let lacks_page = right && history && history_page::lacks_page(&file.path);
            Some((found, short, lacks_page))
        })?;
        let Some((found, short, lacks_page)) = looked else {
            break;
        };
        check.checked += 1;
        if short && target.older {
            check.short_older_histories += 1;
        } else if short {
            check.short_histories += 1;
        }
        if lacks_page {
            check.without_page += 1;
        }
        if let Some((found, replaced)) = found {
            let fault = match found {
                Problem::Missing => Fault::Missing,
                Problem::Changed => Fault::Size,
                Problem::Bundle
                | Problem::Step
                | Problem::Pdf
                | Problem::Parasolid
                | Problem::Format => Fault::Damaged,
            };
            let name = target.path.strip_prefix(&folder).unwrap_or(&target.path);
            check.bad.push(BadFile {
                file: name.to_string_lossy().into_owned(),
                fault,
                uploaded: target.uploaded,
                replaced: replaced && check.list == FileList::Read,
            });
        }
        progress(check.checked, check.total);
    }
    check.stopped = cancel.load(Ordering::SeqCst);
    // A folder that went away says nothing about the files in it.
    if !check.stopped {
        reader.ask(move |_| {
            std::fs::read_dir(&folder)
                .map(|_| ())
                .map_err(|_| NO_FOLDER.to_owned())
        })??;
    }
    let locks = reader.locks.take();
    reader.ask(move |_| drop(locks))?;
    Ok(check)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::tmp_dir;

    fn bundle_bytes() -> Vec<u8> {
        bundle::zip(&[
            ("manifest.json".to_owned(), b"{}".to_vec()),
            ("a/export.step".to_owned(), b"ISO-10303-21;".to_vec()),
        ])
    }
    fn state(dir: &Path, rows: Vec<Value>) -> PathBuf {
        let path = dir.join("state.json");
        std::fs::write(&path, Value::Array(rows).to_string()).unwrap();
        path
    }
    fn row(path: &Path, step: Option<&Path>, size: Option<u64>) -> Value {
        let mut v = json!({"document": "d", "element": "e", "microversion": "m", "path": path});
        if let Some(step) = step {
            v["step_path"] = json!(step);
        }
        if let Some(size) = size {
            v["file_size"] = json!(size);
        }
        v
    }
    const STEP: &[u8] = b"ISO-10303-21;\nHEADER;\nENDSEC;\nEND-ISO-10303-21;\n";

    #[test]
    fn a_missing_step_in_a_damaged_bundle_needs_an_export() {
        let dir = tmp_dir("verify-damaged-step");
        let path = dir.join("saved.onshape-bundle");
        let step = path.with_extension("step");
        let mut bytes = bundle::zip(&[("partstudios/e/export.step".into(), STEP.to_vec())]);
        let start = bytes
            .windows(13)
            .position(|w| w == b"ISO-10303-21;")
            .unwrap();
        bytes[start] = b'X';
        std::fs::write(&path, &bytes).unwrap();
        let file = state(
            &dir,
            vec![row(&path, Some(&step), Some(bytes.len() as u64))],
        );
        let mut saved = resume::load(Some(&file)).unwrap();
        assert_eq!(saved.len(), 1);
        let checked = check_tab(&mut saved, ["cad.onshape.com", "d", "e", "m"], true).unwrap();
        // The bundle is damaged, and its STEP file is missing.
        assert_eq!((checked.files, checked.not_right), (2, 2));
        assert!(checked.missing && !checked.right);
        assert_eq!(checked.take_out, [path.clone()]);
        assert!(checked.restored.is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert!(!step.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_clean_folder_passes() {
        let dir = tmp_dir("verify-ok");
        let bundle = dir.join("a.onshape-bundle");
        let bytes = bundle_bytes();
        std::fs::write(&bundle, &bytes).unwrap();
        let step = dir.join("a.step");
        std::fs::write(&step, STEP).unwrap();
        let file = state(
            &dir,
            vec![row(&bundle, Some(&step), Some(bytes.len() as u64))],
        );
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 2,
                ..Default::default()
            }
        );
        assert!(report.ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sorted_files_are_found_in_their_folders_also_after_a_move() {
        let dir = tmp_dir("check-sorted");
        let out = dir.join("out");
        let inside = out.join("Bracket").join("Part.step");
        // Saved before folders, in an output folder named like a document's folder.
        let flat = out.join("Old - Part.step");
        std::fs::create_dir_all(inside.parent().unwrap()).unwrap();
        for file in [&inside, &flat] {
            std::fs::write(file, "ISO-10303-21;\nEND-ISO-10303-21;").unwrap();
        }
        let mut old = row(&flat, None, None);
        old["document"] = json!("old");
        state(&out, vec![row(&inside, None, None), old]);
        std::fs::write(
            out.join("state.json.folders"),
            json!({"sorted": true, "documents": {
                "cad.onshape.com/d": "Bracket",
                "cad.onshape.com/old": "out",
            }})
            .to_string(),
        )
        .unwrap();
        let check =
            |dir: &Path| check_folder(dir, "state.json", &AtomicBool::new(false), &mut |_, _| {});
        let found = check(&out).unwrap();
        assert_eq!((found.checked, found.moved), (2, false));
        assert!(found.bad.is_empty(), "{:?}", found.bad);
        let moved = dir.join("copy");
        std::fs::rename(&out, &moved).unwrap();
        let found = check(&moved).unwrap();
        assert_eq!((found.checked, found.moved), (2, true));
        assert!(found.bad.is_empty(), "{:?}", found.bad);
        std::fs::remove_file(moved.join("Bracket").join("Part.step")).unwrap();
        let found = check(&moved).unwrap();
        assert_eq!(found.bad.len(), 1);
        assert_eq!(found.bad[0].fault, Fault::Missing);
        assert_eq!(
            Path::new(&found.bad[0].file),
            Path::new("Bracket").join("Part.step")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_kind_of_damage_is_counted_once() {
        let dir = tmp_dir("verify-bad");
        let bytes = bundle_bytes();
        let (gone, resized, cut, bad_dir) = (
            dir.join("gone.onshape-bundle"),
            dir.join("resized.onshape-bundle"),
            dir.join("cut.onshape-bundle"),
            dir.join("dir.onshape-bundle"),
        );
        std::fs::write(&resized, [&bytes[..], &b"x"[..]].concat()).unwrap();
        std::fs::write(&cut, &bytes[..bytes.len() - 5]).unwrap();
        // Same length and a valid end record, but the first local header is overwritten.
        let mut broken = bytes.clone();
        broken[0] ^= 0xff;
        std::fs::write(&bad_dir, &broken).unwrap();
        let (no_header, no_end, gone_step) = (
            dir.join("h.step"),
            dir.join("e.step"),
            dir.join("gone.step"),
        );
        std::fs::write(&no_header, b"hello\nEND-ISO-10303-21;").unwrap();
        std::fs::write(&no_end, b"ISO-10303-21;\nDATA;").unwrap();
        let file = state(
            &dir,
            vec![
                row(&gone, None, None),
                row(&resized, None, Some(bytes.len() as u64)),
                row(&cut, None, None),
                row(&bad_dir, None, Some(bytes.len() as u64)),
                row(&no_header, Some(&no_end), None),
                row(&no_header, Some(&gone_step), None),
            ],
        );
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 7,
                missing: 2,
                changed: 1,
                bad_bundles: 2,
                bad_step: 2,
                ..Default::default()
            }
        );
        assert!(!report.ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn drawing_pdfs_are_checked_at_both_ends() {
        let dir = tmp_dir("verify-pdf");
        let cases: [(&str, &[u8], usize); 5] = [
            ("good.pdf", b"%PDF-1.7\nbody\n%%EOF", 0),
            ("space.pdf", b"%PDF-1.7\nbody\n%%EOF\r\n \n", 0),
            ("cut.pdf", b"%PDF-1.7\nbody", 1),
            ("junk.pdf", b"%PDF-1.7\n%%EOF junk", 1),
            ("html.pdf", b"<html>%PDF-1.7\n%%EOF", 1),
        ];
        for (name, bytes, bad_pdf) in cases {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            let file = state(&dir, vec![row(&path, None, Some(bytes.len() as u64))]);
            let report = verify(&file).unwrap();
            assert_eq!(
                report,
                VerifyReport {
                    checked: 1,
                    bad_pdf,
                    ..Default::default()
                },
                "{name}"
            );
            assert_eq!(report.ok(), bad_pdf == 0);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unreadable_state_is_an_error() {
        let dir = tmp_dir("verify-state");
        assert!(verify(&dir.join("absent.json")).is_err());
        let file = dir.join("state.json");
        std::fs::write(&file, b"[{\"document\":").unwrap();
        assert!(verify(&file).is_err());
        std::fs::write(&file, b"[{\"document\":\"d\"}]").unwrap();
        assert!(verify(&file).is_err());
        std::fs::write(&file, b"[]").unwrap();
        assert_eq!(verify(&file).unwrap(), VerifyReport::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn step_files_allow_surrounding_whitespace_only() {
        let dir = tmp_dir("verify-step");
        let step = dir.join("a.step");
        std::fs::write(&step, b"\n ISO-10303-21;\nEND-ISO-10303-21;\r\n\n").unwrap();
        assert!(valid_step(&step));
        std::fs::write(&step, b"").unwrap();
        assert!(!valid_step(&step));
        std::fs::write(&step, b"ISO-10303-21;\nEND-ISO-10303-21; junk").unwrap();
        assert!(!valid_step(&step));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Every file in the folder with its bytes, to prove verify changed nothing.
    fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut all: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    std::fs::read(e.path()).unwrap(),
                )
            })
            .collect();
        all.sort();
        all
    }
    /// A saved pair named `old`, a state file recording it, and a plan moving it to `new`.
    /// `moved` says how many of the two moves already happened.
    fn pending(name: &str, moved: usize, plan: Option<&[u8]>) -> (PathBuf, PathBuf) {
        let dir = tmp_dir(name);
        let bytes = bundle_bytes();
        let pair = |stem: &str| {
            (
                dir.join(format!("{stem}.onshape-bundle")),
                dir.join(format!("{stem}.step")),
            )
        };
        let (old, old_step) = pair("old");
        let (new, new_step) = pair("new");
        std::fs::write(&old, &bytes).unwrap();
        std::fs::write(&old_step, STEP).unwrap();
        let file = state(
            &dir,
            vec![row(&old, Some(&old_step), Some(bytes.len() as u64))],
        );
        let moves = [(&old, &new), (&old_step, &new_step)];
        for (from, to) in moves.iter().take(moved) {
            std::fs::rename(from, to).unwrap();
        }
        let plan = match plan {
            Some(raw) => raw.to_vec(),
            None => json!({"moves": moves, "state": []})
                .to_string()
                .into_bytes(),
        };
        std::fs::write(resume::journal(&file), plan).unwrap();
        (dir, file)
    }

    #[test]
    fn pending_rename_before_the_first_move() {
        let (dir, file) = pending("verify-rename-0", 0, None);
        let before = snapshot(&dir);
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 2,
                rename_pending: true,
                ..Default::default()
            }
        );
        assert_eq!(snapshot(&dir), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pending_rename_between_the_two_moves() {
        let (dir, file) = pending("verify-rename-1", 1, None);
        let before = snapshot(&dir);
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 2,
                rename_pending: true,
                ..Default::default()
            }
        );
        assert_eq!(snapshot(&dir), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pending_rename_after_both_moves() {
        let (dir, file) = pending("verify-rename-2", 2, None);
        let before = snapshot(&dir);
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 2,
                rename_pending: true,
                ..Default::default()
            }
        );
        assert!(report.ok());
        assert_eq!(snapshot(&dir), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_rename_plan_is_ignored() {
        let (dir, file) = pending("verify-rename-bad", 2, Some(b"{\"moves\": [[\"a\""));
        let before = snapshot(&dir);
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 2,
                missing: 2,
                ..Default::default()
            }
        );
        assert_eq!(snapshot(&dir), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn no_rename_plan_leaves_moved_files_missing() {
        let (dir, file) = pending("verify-rename-none", 2, None);
        std::fs::remove_file(resume::journal(&file)).unwrap();
        let before = snapshot(&dir);
        let report = verify(&file).unwrap();
        assert_eq!(
            report,
            VerifyReport {
                checked: 2,
                missing: 2,
                ..Default::default()
            }
        );
        assert!(!report.rename_pending);
        assert_eq!(snapshot(&dir), before);
        std::fs::remove_dir_all(dir).unwrap();
    }

    const NAME: &str = "state.json";
    fn check(dir: &Path) -> FolderCheck {
        check_folder(dir, NAME, &AtomicBool::new(false), &mut |_, _| {}).unwrap()
    }
    fn bad(file: &str, fault: Fault, replaced: bool) -> BadFile {
        BadFile {
            file: file.to_owned(),
            fault,
            uploaded: false,
            replaced,
        }
    }
    /// A bundle with one byte of a member changed: its size and directory stay right.
    fn flipped() -> Vec<u8> {
        let mut bytes = bundle_bytes();
        let at = bytes.windows(2).position(|w| w == b"{}").unwrap();
        bytes[at] = b'[';
        bytes
    }

    #[test]
    fn a_folder_check_reads_the_members_and_changes_nothing() {
        let dir = tmp_dir("check-members");
        let good = dir.join("good.onshape-bundle");
        let flip = dir.join("flip.onshape-bundle");
        let size = bundle_bytes().len() as u64;
        std::fs::write(&good, bundle_bytes()).unwrap();
        std::fs::write(&flip, flipped()).unwrap();
        state(
            &dir,
            vec![
                row(&good, None, Some(size)),
                row(&flip, None, Some(size)),
                row(&dir.join("gone.step"), None, Some(3)),
            ],
        );
        let before = snapshot(&dir);
        let found = check(&dir);
        assert_eq!(found.list, FileList::Read);
        assert_eq!((found.checked, found.total, found.moved), (3, 3, false));
        assert_eq!(
            found.bad,
            [
                bad("flip.onshape-bundle", Fault::Damaged, false),
                bad("gone.step", Fault::Missing, true),
            ]
        );
        // No lock file or anything else was made.
        assert_eq!(snapshot(&dir), before);
        // The command says the same.
        let report = verify(&dir.join(NAME)).unwrap();
        assert_eq!((report.missing, report.bad_bundles), (1, 1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_copied_folder_is_checked_where_it_is() {
        let original = tmp_dir("check-original");
        let copy = tmp_dir("check-copy");
        let step = original.join("a.step");
        std::fs::write(&step, STEP).unwrap();
        state(&copy, vec![row(&step, None, Some(STEP.len() as u64))]);
        // The file is only in the folder that was copied from.
        let found = check(&copy);
        assert!(found.moved);
        assert_eq!(found.bad, [bad("a.step", Fault::Missing, true)]);
        std::fs::write(copy.join("a.step"), STEP).unwrap();
        // A path written on Windows.
        state(&copy, vec![row(Path::new(r"C:\Backup\a.step"), None, None)]);
        let found = check(&copy);
        assert!(found.moved && found.bad.is_empty());
        std::fs::remove_dir_all(original).unwrap();
        std::fs::remove_dir_all(copy).unwrap();
    }

    #[test]
    fn a_folder_without_a_progress_file_is_checked_by_format() {
        let dir = tmp_dir("check-plain");
        std::fs::create_dir(dir.join("inner")).unwrap();
        std::fs::write(dir.join("inner").join("cut.step"), b"ISO-10303-21;").unwrap();
        std::fs::write(dir.join("flip.onshape-bundle"), flipped()).unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        std::fs::write(dir.join("lifeboat-onshape.log"), b"x").unwrap();
        let cut = Path::new("inner").join("cut.step");
        let expected = [
            bad("flip.onshape-bundle", Fault::Damaged, false),
            bad(&cut.to_string_lossy(), Fault::Damaged, false),
        ];
        let found = check(&dir);
        assert_eq!(found.list, FileList::Missing);
        assert_eq!((found.checked, found.not_checked), (2, 1));
        assert_eq!(found.bad, expected);
        std::fs::write(dir.join(NAME), b"[{").unwrap();
        let found = check(&dir);
        assert_eq!(found.list, FileList::Unreadable);
        assert_eq!(found.bad, expected);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_of_a_running_export_is_refused_and_stop_ends_the_check() {
        let dir = tmp_dir("check-lock");
        std::fs::write(dir.join("a.step"), STEP).unwrap();
        let lock = std::fs::File::create(dir.join(format!("{NAME}.lock"))).unwrap();
        lock.try_lock().unwrap();
        let cancel = AtomicBool::new(false);
        let refused = check_folder(&dir, NAME, &cancel, &mut |_, _| {});
        assert_eq!(refused, Err(FOLDER_IN_USE.to_owned()));
        drop(lock);
        // While the check runs, an export cannot take the folder.
        let mut taken = Vec::new();
        check_folder(&dir, NAME, &cancel, &mut |_, _| {
            taken.push(resume::in_use(&dir.join(NAME)));
        })
        .unwrap();
        assert_eq!(taken, [true, true]);
        cancel.store(true, Ordering::SeqCst);
        let found = check_folder(&dir, NAME, &cancel, &mut |_, _| {}).unwrap();
        assert!(found.stopped);
        assert_eq!(found.checked, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unreadable_side_lists_make_the_report_incomplete() {
        let dir = tmp_dir("check-side-lists");
        let step = dir.join("good.step");
        std::fs::write(&step, STEP).unwrap();
        let file = state(&dir, vec![row(&step, None, Some(STEP.len() as u64))]);
        for list in [
            Beside::Shapes,
            Beside::Definitions,
            Beside::Drawings,
            Beside::Formats,
            Beside::Configurations,
            Beside::Versions,
            Beside::Parts,
            Beside::Documents,
            Beside::Folders,
        ] {
            let path = list.path(&file);
            for bytes in [b"[{".as_slice(), b"[{}]".as_slice()] {
                std::fs::write(&path, bytes).unwrap();
                let before = snapshot(&dir);
                let report = verify(&file).unwrap();
                assert_eq!(
                    (report.checked, report.lists_unreadable),
                    (1, 1),
                    "{list:?}"
                );
                assert!(!report.ok());
                let found = check(&dir);
                assert_eq!(found.list, FileList::Read);
                assert_eq!((found.checked, found.lists_unreadable), (1, 1), "{list:?}");
                assert!(found.bad.is_empty());
                assert_eq!(snapshot(&dir), before);
            }
            std::fs::remove_file(path).unwrap();
        }
        // Older backups never had these lists.
        assert!(verify(&file).unwrap().ok());
        assert_eq!(check(&dir).lists_unreadable, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_side_list_that_is_not_a_file_is_not_silently_empty() {
        let dir = tmp_dir("check-side-directory");
        let file = state(&dir, vec![]);
        std::fs::create_dir(Beside::Drawings.path(&file)).unwrap();
        assert_eq!(check(&dir).lists_unreadable, 1);
        assert!(!verify(&file).unwrap().ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_silent_disk_times_out_and_does_not_get_a_second_reader() {
        let dir = tmp_dir("check-silent-disk");
        helper::Helper::of(&output_folder(&dir).unwrap())
            .ask(Duration::from_secs(5), &|| false, || ())
            .unwrap();
        let slow = disk::slow::Folder::begin(Duration::from_millis(50));
        slow.hang();
        let began = std::time::Instant::now();
        assert_eq!(
            check_folder(&dir, NAME, &AtomicBool::new(false), &mut |_, _| {}),
            Err(DISK_NO_ANSWER.to_owned())
        );
        assert!(began.elapsed() < Duration::from_secs(5));
        assert_eq!(
            check_folder(&dir, NAME, &AtomicBool::new(false), &mut |_, _| {}),
            Err(DISK_NO_ANSWER.to_owned())
        );
        assert_eq!(slow.seen(), (1, 1));
        disk::slow::end();
        helper::Helper::of(&output_folder(&dir).unwrap())
            .ask_again(Duration::from_secs(60), &|| false, || ())
            .unwrap();
        assert_eq!(check(&dir).checked, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stop_ends_a_check_when_the_disk_stops_during_a_file_or_at_the_end() {
        for at_end in [false, true] {
            let dir = tmp_dir("check-stop-silent-disk");
            std::fs::write(dir.join("good.step"), STEP).unwrap();
            let slow = disk::slow::Folder::begin(Duration::from_secs(30));
            let cancel = AtomicBool::new(false);
            let began = std::time::Instant::now();
            std::thread::scope(|threads| {
                let slow = &slow;
                let cancel = &cancel;
                threads.spawn(move || {
                    let expected = if at_end { 3 } else { 2 };
                    while slow.seen().0 < expected {
                        assert!(began.elapsed() < Duration::from_secs(5));
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    cancel.store(true, Ordering::SeqCst);
                });
                let result = check_folder(&dir, NAME, cancel, &mut |checked, total| {
                    if (at_end && checked == total) || (!at_end && checked == 0) {
                        slow.hang();
                    }
                });
                assert_eq!(result, Err(DISK_NO_ANSWER.to_owned()));
            });
            assert!(began.elapsed() < Duration::from_secs(5));
            assert_eq!(slow.seen().1, 1);
            disk::slow::end();
            helper::Helper::of(&output_folder(&dir).unwrap())
                .ask_again(Duration::from_secs(60), &|| false, || ())
                .unwrap();
            assert_eq!(std::fs::read(dir.join("good.step")).unwrap(), STEP);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn the_last_piece_of_a_large_member_is_checked() {
        let dir = tmp_dir("check-member-pieces");
        let path = dir.join("large.onshape-bundle");
        let payload = vec![b'q'; 3 * 65_536 + 17];
        let mut bytes = bundle::zip(&[("data".to_owned(), payload.clone())]);
        std::fs::write(&path, &bytes).unwrap();
        let file = state(&dir, vec![row(&path, None, Some(bytes.len() as u64))]);
        assert!(verify(&file).unwrap().ok());
        let start = bytes
            .windows(32)
            .position(|part| part == &payload[..32])
            .unwrap();
        bytes[start + payload.len() - 1] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(matches!(
            problem(&path, Some(bytes.len() as u64), false),
            Some(Problem::Bundle)
        ));
        assert_eq!(verify(&file).unwrap().bad_bundles, 1);
        assert_eq!(
            check(&dir).bad,
            [bad("large.onshape-bundle", Fault::Damaged, false)]
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn known_extra_format_headers_are_checked_also_when_the_size_matches() {
        let dir = tmp_dir("check-extra-headers");
        for (extension, bytes) in [
            ("dwg", b"AC1024body".as_slice()),
            ("dxf", b"0\nSECTION\n2\nHEADER\n".as_slice()),
            ("zip", b"PK\x03\x04body".as_slice()),
        ] {
            let path = dir.join(format!("drawing.{extension}"));
            std::fs::write(&path, bytes).unwrap();
            let file = state(&dir, vec![row(&path, None, Some(bytes.len() as u64))]);
            assert!(verify(&file).unwrap().ok(), "{extension}");
            assert!(format_file_right(&path, bytes.len() as u64));
            let broken = vec![b'?'; bytes.len()];
            std::fs::write(&path, &broken).unwrap();
            assert!(!format_file_right(&path, bytes.len() as u64));
            assert_eq!(verify(&file).unwrap().bad_formats, 1);
            assert_eq!(check(&dir).bad[0].fault, Fault::Damaged);
            // An uploaded file is checked only by its presence and size, whatever its extension.
            let mut uploaded = row(&path, None, Some(bytes.len() as u64));
            uploaded["uploaded"] = json!(true);
            state(&dir, vec![uploaded]);
            assert!(verify(&file).unwrap().ok());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
