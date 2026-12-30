//! A page for people beside each saved history: `<name>.history.html`. It lists every feature with
//! the values that were typed. It is made from the `.onshape-bundle` alone, so nothing is asked of
//! Onshape. A page that cannot be made costs the export nothing.
//!
//! Names and values come from other people. All of them go through [`Page::text`], and none ever
//! becomes a link. A field this module does not know is shown under its own name.
use super::*;
use std::collections::BTreeSet;

const START: &str = "<!DOCTYPE html>\n";
/// Follows [`START`] in every page written here, with the format, the size, and the checksum of
/// the rest, and the size of the history: `<!-- cad-lifeboat history page 1 SIZE CRC HISTORY -->`.
/// So a page that a person changed is told from one that is still as it was written. Only the
/// latter is ever replaced.
const MARKER: &str = "<!-- cad-lifeboat history page ";
/// Raise it when the page changes, so that pages of an earlier version are made again.
const FORMAT: u32 = 1;
const STYLE: &str = include_str!("history_page.css");

/// The largest member of an archive that is read.
const MOST_JSON: u64 = 64 * 1024 * 1024;
/// The most memory one member may take once it is parsed, as [`memory`] estimates it.
const MOST_MEMORY: usize = 512 * 1024 * 1024;
/// Where a page stops taking features.
const MOST_PAGE: usize = 16 * 1024 * 1024;
/// The most of a page that one feature takes, and that each part after the features takes.
const MOST_FEATURE: usize = 256 * 1024;
const MOST_SECTION: usize = 1024 * 1024;
/// The most characters of one name or value.
const MOST_TEXT: usize = 2_000;
const FOLDER_IN_USE: &str =
    "An export is using this folder. Wait for it to finish, or stop it, then try again.";
/// Lists in lists: how many levels are shown.
const DEPTH: usize = 8;
/// The most entries of one list inside a value.
const MOST_ENTRIES: usize = 200;

/// Why a page was not made.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Trouble {
    Damaged,
    /// Whole, but not a history as this version knows it.
    Unknown,
    TooLarge,
    /// The disk did not give the file. That says nothing about the history itself.
    NotRead(String),
    NotWritten(String),
}
impl Trouble {
    /// What the log says: fixed words, never a name.
    pub(crate) fn outcome(&self) -> &'static str {
        OUTCOMES[match self {
            Self::Damaged => 0,
            Self::Unknown => 1,
            Self::TooLarge => 2,
            Self::NotWritten(_) => 3,
            Self::NotRead(_) => 4,
        }]
    }
}
pub(crate) const OUTCOMES: [&str; 5] = [
    "no history page: damaged",
    "no history page: not known",
    "no history page: too large",
    "no history page: not written",
    "no history page: not read",
];
impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Damaged => f.write_str("The saved history is damaged, so it cannot be read."),
            Self::Unknown => f.write_str(
                "This file is not a history that this version of CAD Lifeboat can read.",
            ),
            Self::TooLarge => f.write_str("The saved history is too large for a page."),
            Self::NotRead(error) => write!(
                f,
                "The saved history could not be opened. Check the disk and the permissions of the folder, then try again. ({error})"
            ),
            Self::NotWritten(error) if disk::is_full(error) => {
                f.write_str("The page could not be written, because the disk is full.")
            }
            Self::NotWritten(error) => write!(
                f,
                "The page could not be written. Check the disk and the permissions of the folder, then try again. ({error})"
            ),
        }
    }
}

/// What became of a page.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Made {
    Written,
    /// It was there already.
    Current,
    /// A person put it there or changed it.
    Kept,
}

/// Whether a saved file is a history, by its name.
pub(crate) fn is_history(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "onshape-bundle")
}

/// Where the page of a history is.
pub(crate) fn beside(history: &Path) -> PathBuf {
    history.with_extension("history.html")
}

/// What the first lines of a page say about it.
struct Head {
    format: u32,
    /// Of what follows the first lines.
    size: u64,
    crc: u32,
    /// The size of the history it was made from.
    history: Option<u64>,
    start: u64,
}

/// None for a file that did not begin as a page of ours.
fn head(page: &Path) -> Option<Head> {
    use std::io::Read;
    if !std::fs::symlink_metadata(page).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let mut start = Vec::new();
    std::fs::File::open(page)
        .and_then(|file| file.take(256).read_to_end(&mut start))
        .ok()?;
    let text = String::from_utf8_lossy(&start);
    let rest = text.strip_prefix(START)?.strip_prefix(MARKER)?;
    let (numbers, _) = rest.split_once(" -->\n")?;
    let mut numbers_in = numbers.split(' ');
    let head = Head {
        format: numbers_in.next()?.parse().ok()?,
        size: numbers_in.next()?.parse().ok()?,
        crc: u32::from_str_radix(numbers_in.next()?, 16).ok()?,
        history: match numbers_in.next() {
            Some(size) => Some(size.parse().ok()?),
            None => None,
        },
        start: (START.len() + MARKER.len() + numbers.len() + " -->\n".len()) as u64,
    };
    numbers_in.next().is_none().then_some(head)
}

/// Whether there is a page of ours to read, also one that a person changed.
pub(crate) fn readable(page: &Path) -> bool {
    head(page).is_some()
}

/// Whether nobody changed the page since it was written here.
fn unchanged(page: &Path, head: &Head) -> bool {
    let whole = head.start.saturating_add(head.size);
    // No page of ours is as large as this.
    if whole > 4 * MOST_PAGE as u64
        || !std::fs::metadata(page).is_ok_and(|meta| meta.len() == whole)
    {
        return false;
    }
    std::fs::read(page).is_ok_and(|bytes| {
        bytes
            .get(head.start as usize..)
            .is_some_and(|rest| bundle::crc32(rest) == head.crc)
    })
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

#[derive(Debug, PartialEq, Eq)]
enum Found {
    Missing,
    Current,
    /// Ours. It is older than its history, was made before that was completed, or an earlier
    /// version of this module wrote it.
    Old,
    /// A person put it there or changed it.
    Theirs,
}

fn look(history: &Path, page: &Path) -> Found {
    match std::fs::symlink_metadata(page) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Found::Missing,
        Err(_) => return Found::Theirs,
        Ok(_) => {}
    }
    let Some(head) = head(page) else {
        return Found::Theirs;
    };
    let older = matches!(
        (modified(page), modified(history)),
        (Some(page), Some(history)) if page < history
    );
    // Dates alone do not tell when a history was completed where it is (see `old_histories`): both
    // can have the same one, or the clock was set back. A completed one has another size.
    let saved = std::fs::metadata(history).ok().map(|meta| meta.len());
    let another = saved.is_some() && head.history != saved;
    if head.format >= FORMAT && !older && !another {
        Found::Current
    } else if unchanged(page, &head) {
        Found::Old
    } else {
        Found::Theirs
    }
}

/// Whether a history has no page, or an old one that can be made again. A history that is gone
/// needs none.
pub(crate) fn lacks_page(history: &Path) -> bool {
    let gone = |e: std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    if std::fs::metadata(history).is_err_and(gone) {
        return false;
    }
    matches!(look(history, &beside(history)), Found::Missing | Found::Old)
}

/// Makes the page of one history when it is missing or old. `uploaded` tells whether a file is one
/// of the person's own from Onshape: such a file stays, even when it is a copy of a page of ours.
pub(crate) fn make(history: &Path, uploaded: &dyn Fn(&Path) -> bool) -> Result<Made, Trouble> {
    let page = beside(history);
    let replace = match look(history, &page) {
        Found::Current => return Ok(Made::Current),
        Found::Theirs => return Ok(Made::Kept),
        Found::Old if uploaded(&page) => return Ok(Made::Kept),
        Found::Old => true,
        Found::Missing => false,
    };
    let html = html(history)?;
    write(&page, &html, replace, history).map_err(|e| Trouble::NotWritten(e.to_string()))?;
    Ok(Made::Written)
}

fn write(page: &Path, html: &str, replace: bool, history: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut pending = PendingFile::new(page)?;
    pending.file().write_all(html.as_bytes())?;
    // A history whose date is ahead of this clock would make its page look old for ever.
    if let Some(saved) = modified(history) {
        let now = pending.file().metadata().and_then(|meta| meta.modified());
        if now.is_ok_and(|now| now < saved) {
            let _ = pending.file().set_modified(saved);
        }
    }
    if replace {
        pending.commit(page)
    } else {
        pending.commit_new(page)
    }
}

/// The history at `old` is now at `new`: its page goes with it, also one that a person changed. A
/// file that is already there stays.
pub(crate) fn follow_rename(old: &Path, new: &Path) {
    let (old, new) = (beside(old), beside(new));
    if readable(&old) && std::fs::symlink_metadata(&new).is_err() {
        let _ = std::fs::rename(old, new);
    }
}

/// At the end of an export: the pages of all histories in the output folder that have none, also
/// of those that earlier versions saved. `failed` gets each one that could not be made.
pub(crate) fn make_missing(
    out_dir: &Path,
    state: &resume::State,
    cancel: &AtomicBool,
    events: &dyn Fn(Event),
    failed: &mut dyn FnMut(&resume::HostedRecord, &Trouble),
) {
    let uploads: HashSet<&Path> = state
        .iter()
        .filter(|record| record.uploaded)
        .map(|record| record.path.as_path())
        .collect();
    let wanted: Vec<&resume::HostedRecord> = state
        .iter()
        .filter(|record| !record.uploaded && is_history(&record.path))
        // A progress file can also name files of another output folder.
        .filter(|record| below_folder(&record.path, out_dir).is_some())
        .filter(|record| lacks_page(&record.path))
        .filter(|record| !moved::leads_outside(&record.path, out_dir))
        .collect();
    if wanted.is_empty() {
        return;
    }
    let pages = match wanted.len() {
        1 => "a page to read 1 history".to_owned(),
        n => format!("pages to read {n} histories"),
    };
    events(Event::Step {
        text: format!("Writing {pages}…"),
    });
    for record in wanted {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        if let Err(trouble) = make(&record.path, &|page| uploads.contains(page)) {
            failed(record, &trouble);
            // The next ones would fail in the same way.
            let full = matches!(&trouble, Trouble::NotWritten(error) if disk::is_full(error));
            if full || disk::missing(out_dir) {
                return;
            }
        }
    }
}

/// What [`make_history_pages`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryPages {
    /// Saved histories in the folder.
    pub histories: usize,
    pub made: usize,
    /// Pages that were there already and are not older than their histories.
    pub already_there: usize,
    /// Pages that a person changed or put there.
    pub kept: usize,
    pub not_made: Vec<NotMade>,
    /// Folders inside that could not be opened, or not be read to the end.
    pub folders_not_opened: usize,
    /// There is an overview page, and only the next export links the new pages in it.
    pub overview_waits: bool,
    /// Stopped before the last history. The counts are of those before.
    pub stopped: bool,
}

/// A history without a page, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotMade {
    /// The name of the history, from the folder.
    pub file: String,
    pub reason: String,
}

/// The files in `folder` that a progress file lists as uploaded ones.
fn uploads_in(folder: &Path, state_file: &Path) -> HashSet<PathBuf> {
    let rows: Vec<Value> = std::fs::read(state_file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let sorted = folders::document_folders_in(folder, state_file);
    rows.iter()
        .filter(|row| row["uploaded"] == true)
        .filter_map(|row| {
            let recorded = Path::new(row["path"].as_str()?);
            let host = row["host"].as_str().unwrap_or("cad.onshape.com");
            let key = folders::document_key(host, row["document"].as_str().unwrap_or(""));
            let own = sorted.get(&key).map(String::as_str);
            let (inner, _) = verify::below(recorded, folder, own);
            Some(verify::place(recorded, folder, &inner, None))
        })
        .collect()
}

/// Makes the missing and old pages of a backup folder, without a browser or a sign-in. Works
/// without the progress file too. Nothing else in the folder changes but the overview page, which
/// gets the links. `progress` gets the number of histories looked at and the total. `cancel` ends
/// it after the page that is being made.
pub fn make_history_pages(
    folder: &Path,
    state_file: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<HistoryPages, String> {
    let full = |path: &Path| {
        let path = std::path::absolute(path).map_err(|_| verify::NO_FOLDER.to_owned())?;
        output_folder(&path)
    };
    let (folder, state_file) = (full(folder)?, full(state_file)?);
    std::fs::read_dir(&folder).map_err(|_| verify::NO_FOLDER.to_owned())?;
    // Held to the end, so that no export starts in this folder meanwhile.
    let in_use = |()| FOLDER_IN_USE.to_owned();
    let _state_lock = resume::hold_for_reading(&Beside::Lock.path(&state_file)).map_err(in_use)?;
    let _log_lock =
        resume::hold_for_reading(&folder.join("lifeboat-onshape.log.lock")).map_err(in_use)?;
    let uploads = uploads_in(&folder, &state_file);
    let mut report = HistoryPages::default();
    let mut histories = Vec::new();
    let mut to_open = vec![folder.clone()];
    while let Some(next) = to_open.pop() {
        if cancel.load(Ordering::Relaxed) {
            report.stopped = true;
            return Ok(report);
        }
        let Ok(entries) = std::fs::read_dir(&next) else {
            report.folders_not_opened += 1;
            continue;
        };
        for entry in entries {
            // What the folder does not say can be a history too.
            let known = entry.and_then(|entry| Ok((entry.file_type()?, entry)));
            let Ok((kind, entry)) = known else {
                report.folders_not_opened += 1;
                continue;
            };
            // Links are not followed.
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path();
            if kind.is_dir() {
                to_open.push(path);
            } else if kind.is_file() && is_history(&path) && !uploads.contains(&path) {
                histories.push(path);
            }
        }
    }
    histories.sort();
    report.histories = histories.len();
    progress(0, report.histories);
    for (n, history) in histories.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            report.stopped = true;
            break;
        }
        match make(&history, &|page| uploads.contains(page)) {
            Ok(Made::Written) => report.made += 1,
            Ok(Made::Current) => report.already_there += 1,
            Ok(Made::Kept) => report.kept += 1,
            Err(trouble) => report.not_made.push(NotMade {
                file: below_folder(&history, &folder).unwrap_or_default(),
                reason: trouble.to_string(),
            }),
        }
        progress(n + 1, report.histories);
    }
    if report.made > 0 && summary_page::find(&folder).is_some() {
        report.overview_waits = !refresh_overview(&folder, &state_file);
    }
    Ok(report)
}

/// Writes the overview page of a finished backup again, so that it links to the pages. Its lists
/// must be whole, and must name the files in this folder. Otherwise the answer is false, and the
/// next export writes it.
fn refresh_overview(folder: &Path, state_file: &Path) -> bool {
    // Loading the progress file would finish an interrupted rename.
    if !state_file.is_file() || resume::journal(state_file).exists() {
        return false;
    }
    let summaries = summary_page::Summaries::load(Some(state_file));
    let Ok(state) = resume::load(Some(state_file)) else {
        return false;
    };
    let elsewhere = |record: &resume::HostedRecord| below_folder(&record.path, folder).is_none();
    if summaries.is_empty() || state.notice.is_some() || state.iter().any(elsewhere) {
        return false;
    }
    let shapes = resume::Shapes::load(Some(state_file));
    let empties = resume::Empties::load(Some(state_file));
    let Some(page) = summary_page::find(folder) else {
        return false;
    };
    let before = std::fs::read(&page).ok();
    summaries.write(folder, &state, &shapes, &empties, SystemTime::now());
    // Nothing says that writing failed, but a page with new links differs from the one before.
    std::fs::read(&page).ok() != before
}

/// About how many bytes the parsed JSON takes. A small object costs the most, far more than its
/// text: a file of many of them must not fill the memory.
fn memory(json: &[u8]) -> usize {
    json.iter()
        .map(|byte| match byte {
            b'{' => 640,
            b',' | b'[' => 128,
            _ => 1,
        })
        .sum()
}

/// One JSON file of the archive. None: the archive has no such file.
fn member(history: &Path, name: &str) -> Result<Option<Value>, Trouble> {
    let bytes = match bundle::read_member_within(history, name, MOST_JSON) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(None),
        Err(bundle::WithinError::TooLarge) => return Err(Trouble::TooLarge),
        Err(bundle::WithinError::Member(bundle::MemberError::Damaged)) => {
            return Err(Trouble::Damaged)
        }
        Err(bundle::WithinError::Member(bundle::MemberError::Io(e))) => {
            return Err(Trouble::NotRead(e.to_string()))
        }
    };
    if memory(&bytes) > MOST_MEMORY {
        return Err(Trouble::TooLarge);
    }
    // The parser itself refuses lists that are nested too deep.
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| Trouble::Damaged)
}

/// A part of the archive that can be missing, damaged, or too large: then the page says so. The
/// outer error is one of the disk. No page is made then: it would say for good what is only true
/// now.
fn optional(
    history: &Path,
    files: &Value,
    part: &str,
) -> Result<Result<Option<Value>, Trouble>, Trouble> {
    let Some(name) = files[part].as_str() else {
        return Ok(Ok(None));
    };
    match member(history, name) {
        Err(Trouble::NotRead(e)) => Err(Trouble::NotRead(e)),
        Ok(None) => Ok(Err(Trouble::Damaged)),
        other => Ok(other),
    }
}

fn is_sketch(feature: &Value) -> bool {
    feature["featureType"] == "newSketch"
}

/// The type of a feature in plain words. None for one that is not known here.
fn plain_type(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "newSketch" => "Sketch",
        "extrude" => "Extrude",
        "revolve" => "Revolve",
        "fillet" => "Fillet",
        "helix" => "Helix",
        "assignVariable" => "Variable",
        "derived" | "importDerived" => "Derived part",
        "importForeign" => "Imported file",
        _ => return None,
    })
}

/// Null, or empty.
fn nothing(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        Value::Bool(_) | Value::Number(_) => false,
    }
}

type Fields = serde_json::Map<String, Value>;

/// What a value is set to: as it was typed if that is there, with its unit.
fn typed(fields: &Fields) -> Option<(&'static str, &Value)> {
    ["expression", "value"].into_iter().find_map(|key| {
        let value = fields.get(key)?;
        let single = !value.is_array() && !value.is_object();
        (single && !nothing(value)).then_some((key, value))
    })
}

/// How many faces, edges, or other things of the model were picked for this value. They are codes
/// that only Onshape can read, so the number says more. None when something was typed in it.
fn picked(fields: &Fields) -> Option<usize> {
    let queries = fields.get("queries")?.as_array()?;
    let mut found = Vec::new();
    for value in fields.values() {
        collect(value, DEPTH, &mut found);
    }
    (typed(fields).is_none() && found.is_empty()).then_some(queries.len())
}

/// Every text that was typed in this value or in the lists inside it. False when it did not look
/// at all of them.
fn collect<'v>(value: &'v Value, depth: usize, found: &mut Vec<&'v str>) -> bool {
    let list = value.is_array() || value.is_object();
    if !list || nothing(value) {
        return true;
    }
    if depth == 0 || found.len() >= MOST_ENTRIES {
        return false;
    }
    let mut whole = true;
    match value {
        Value::Array(items) => {
            for item in items {
                whole &= collect(item, depth - 1, found);
            }
        }
        Value::Object(fields) => {
            let expression = fields.get("expression").and_then(Value::as_str);
            found.extend(expression.filter(|text| !text.trim().is_empty()));
            for value in fields.values() {
                whole &= collect(value, depth - 1, found);
            }
        }
        _ => {}
    }
    whole
}

/// What a number can have in it that is no unit: functions, constants, and the `e` of `1e3`.
const NO_UNITS: [&str; 19] = [
    "abs", "acos", "asin", "atan", "ceil", "cos", "e", "exp", "floor", "log", "max", "min", "mod",
    "pi", "pow", "round", "sin", "sqrt", "tan",
];

/// Whether what was typed is a plain number (`12`, `3 / 4`, `sqrt(2)`) for a value that is not a
/// count. A length or an angle then has the unit that is set in the document.
fn without_unit(fields: &Fields, set: &str, value: &Value) -> bool {
    let plain = |text: &str| {
        !text.contains(['#', '°', '"', '\''])
            && text
                .split(|c: char| !c.is_alphabetic())
                .filter(|word| !word.is_empty())
                .all(|word| NO_UNITS.contains(&word.to_lowercase().as_str()))
    };
    set == "expression" && value.as_str().is_some_and(plain) && !history_savings::has_units(fields)
}

/// The entries of a list of objects. None for anything else.
fn entries(value: &Value) -> Option<&Vec<Value>> {
    value
        .as_array()
        .filter(|items| !items.is_empty() && items.iter().all(Value::is_object))
}

/// The field that says what kind an entry of a sketch is, and what it says. Its name is not known
/// here, so it is the field whose own name ends in "Type". Without one, the type of the record.
fn kind_of(entry: &Value) -> (&str, &str) {
    let fields = entry.as_object();
    let text = |key: &str| fields?.get(key)?.as_str().filter(|text| !text.is_empty());
    let own = fields
        .into_iter()
        .flatten()
        .map(|(key, _)| key.as_str())
        .find(|key| key.ends_with("Type") && *key != "btType" && text(key).is_some());
    own.into_iter()
        .chain(["btType", "typeName"])
        .find_map(|key| Some((key, text(key)?)))
        .unwrap_or(("", "no kind given"))
}

/// Follows a typed number without a unit. The end of the page says what it means.
const NO_UNIT: &str = " <span class=\"note\">(typed without a unit)</span>";

/// Fields with the names they are shown under.
type Rows<'v> = Vec<(String, &'v Value)>;

/// The saved sketch data by the feature it belongs to, and everything that belongs to none.
fn sketch_data<'v>(
    answer: &'v Value,
    sketches: &HashSet<&str>,
) -> (HashMap<&'v str, Vec<&'v Fields>>, Rows<'v>) {
    let (mut of, mut left) = (HashMap::<_, Vec<_>>::new(), Vec::new());
    let mut sort = |list: &str, items: &'v [Value]| {
        for (n, item) in items.iter().enumerate() {
            let feature = item["featureId"].as_str();
            match (
                feature.filter(|id| sketches.contains(*id)),
                item.as_object(),
            ) {
                (Some(id), Some(fields)) => of.entry(id).or_default().push(fields),
                _ if nothing(item) => {}
                _ => left.push((format!("{list} {}", n + 1), item)),
            }
        }
    };
    let mut single = Vec::new();
    match answer {
        Value::Array(items) => sort("Entry", items),
        Value::Object(fields) => {
            for (key, value) in fields {
                match value.as_array() {
                    Some(items) => sort(key, items),
                    None if nothing(value) => {}
                    None => single.push((key.clone(), value)),
                }
            }
        }
        other => single.push(("Entry".to_owned(), other)),
    }
    left.extend(single);
    (of, left)
}

/// `2026-12-23T14:05:00Z` for people. Any other text stays as it is.
fn shown_date(date: &str) -> String {
    match (date.get(..10), date.get(10..11), date.get(11..16)) {
        (Some(day), Some("T"), Some(time)) if date.ends_with('Z') => {
            format!("{day} at {time} UTC")
        }
        _ => date.to_owned(),
    }
}

fn count(n: usize, one: &str, more: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { more })
}

/// The page while it is written.
struct Page {
    html: String,
    /// The length at which the part that is written now has to stop.
    end: usize,
}

impl Page {
    /// Text of this program only: it is not escaped.
    fn raw(&mut self, html: &str) {
        self.html.push_str(html);
    }

    /// From here on there is room for this much more.
    fn room(&mut self, most: usize) {
        self.end = self.html.len() + most;
    }

    fn full(&self) -> bool {
        self.html.len() >= self.end
    }

    /// Any text, so that it can be nothing but text.
    fn text(&mut self, text: &str) {
        for (n, c) in text.chars().enumerate() {
            if n == MOST_TEXT {
                let all = text.chars().count();
                self.raw(&format!("… (cut here; it has {all} characters)"));
                return;
            }
            match c {
                '&' => self.raw("&amp;"),
                '<' => self.raw("&lt;"),
                '>' => self.raw("&gt;"),
                '"' => self.raw("&quot;"),
                '\'' => self.raw("&#39;"),
                '\n' | '\t' => self.html.push(c),
                // Half of the line end that some systems write.
                '\r' => {}
                c if c.is_control() => self.html.push('\u{fffd}'),
                c => self.html.push(c),
            }
        }
    }

    /// Text from the design. Letters that turn the writing direction end with it.
    fn name(&mut self, text: &str) {
        self.raw("<bdi>");
        self.text(text);
        self.raw("</bdi>");
    }

    fn note(&mut self, text: &str) {
        self.raw("<p class=\"note\">");
        self.text(text);
        self.raw("</p>\n");
    }

    /// Says how many entries of a list are not on the page.
    fn rest(&mut self, left: usize) {
        self.raw("<li class=\"note\">… and ");
        self.raw(&left.to_string());
        self.raw(" more, only in the archive</li>");
    }

    /// The same as the last row of a table.
    fn rest_row(&mut self, columns: usize, left: usize) {
        self.raw(&format!(
            "<tr><td colspan=\"{columns}\" class=\"note\">… and {left} more, only in the archive</td></tr>\n"
        ));
    }

    fn table(&mut self, columns: &[&str]) {
        self.raw("<table><thead><tr>");
        for column in columns {
            self.raw("<th scope=\"col\">");
            self.text(column);
            self.raw("</th>");
        }
        self.raw("</tr></thead><tbody>\n");
    }

    fn end_table(&mut self) {
        self.raw("</tbody></table>\n");
    }

    /// Starts a row and its first cell, and ends with the start of the second.
    fn row(&mut self, name: &str) {
        self.row_with_id(name, None);
    }

    /// The same, with the short name that typed values use for it, when that is another one.
    fn row_with_id(&mut self, name: &str, id: Option<&str>) {
        self.raw("<tr><th scope=\"row\">");
        self.name(name);
        if let Some(id) = id.filter(|id| *id != name) {
            self.raw(" <span class=\"note\">(");
            self.name(id);
            self.raw(")</span>");
        }
        self.raw("</th><td>");
    }

    fn end_row(&mut self) {
        self.raw("</td></tr>\n");
    }

    fn value(&mut self, value: &Value, depth: usize) {
        match value {
            _ if nothing(value) => self.raw("<span class=\"note\">nothing</span>"),
            Value::String(text) => self.name(text),
            Value::Bool(true) => self.raw("yes"),
            Value::Bool(false) => self.raw("no"),
            Value::Number(number) => self.raw(&number.to_string()),
            Value::Array(_) | Value::Object(_) if depth == 0 => self.raw(
                "<span class=\"note\">more lists, nested too deep for this page, only in the archive</span>",
            ),
            Value::Array(items) => {
                self.raw("<ul>");
                for (n, item) in items.iter().enumerate() {
                    if n == MOST_ENTRIES || self.full() {
                        self.rest(items.len() - n);
                        break;
                    }
                    self.raw("<li>");
                    self.value(item, depth - 1);
                    self.raw("</li>");
                }
                self.raw("</ul>");
            }
            Value::Object(fields) => {
                // A value with a name of its own, inside a list.
                let id = fields.get("parameterId").and_then(Value::as_str);
                let set = typed(fields).filter(|_| id.is_some());
                if let Some(id) = id {
                    self.raw("<b>");
                    self.name(id);
                    self.raw("</b>");
                }
                if let Some((_, value)) = set {
                    self.raw(": ");
                    self.value(value, 0);
                }
                if set.is_some_and(|(set, value)| without_unit(fields, set, value)) {
                    self.raw(NO_UNIT);
                }
                let others: Vec<_> = fields
                    .iter()
                    .filter(|(key, value)| {
                        let shown = id.is_some() && *key == "parameterId"
                            || set.is_some_and(|(set, _)| set == key.as_str());
                        !shown && !nothing(value)
                    })
                    .map(|(key, value)| (key.as_str(), value))
                    .collect();
                if !others.is_empty() {
                    self.fields(&others, depth - 1);
                } else if id.is_none() {
                    self.raw("<span class=\"note\">nothing</span>");
                }
            }
            Value::Null => {}
        }
    }

    /// Fields under their own names. A long list without a typed value is folded.
    fn fields(&mut self, fields: &[(&str, &Value)], depth: usize) {
        self.raw("<ul>");
        for (n, (key, value)) in fields.iter().enumerate() {
            if n == MOST_ENTRIES || self.full() {
                self.rest(fields.len() - n);
                break;
            }
            self.raw("<li>");
            let long = value.as_array().filter(|items| items.len() > 3);
            if let Some(items) = long {
                let mut set = Vec::new();
                collect(value, depth, &mut set);
                self.raw(if set.is_empty() {
                    "<details><summary>"
                } else {
                    "<details open><summary>"
                });
                self.name(key);
                self.raw(&format!(": {} entries</summary>", items.len()));
                self.value(value, depth);
                self.raw("</details>");
            } else {
                self.raw("<span class=\"key\">");
                self.name(key);
                self.raw("</span>: ");
                self.value(value, depth);
            }
            self.raw("</li>");
        }
        self.raw("</ul>");
    }

    /// Everything that has no place of its own, folded, under its own name.
    fn more(&mut self, title: &str, rows: &[(String, &Value)]) {
        if rows.is_empty() {
            return;
        }
        self.raw("<details><summary>");
        self.raw(title);
        self.raw(&format!(" ({})</summary><table><tbody>\n", rows.len()));
        for (n, (name, value)) in rows.iter().enumerate() {
            if self.full() {
                self.rest_row(2, rows.len() - n);
                break;
            }
            self.row(name);
            self.value(value, DEPTH);
            self.end_row();
        }
        self.end_table();
        self.raw("</details>\n");
    }

    /// What one value of a feature is set to. Its other fields go into `more`.
    fn parameter<'v>(&mut self, parameter: &'v Value, name: &str, more: &mut Rows<'v>) {
        let Some(fields) = parameter.as_object() else {
            self.value(parameter, DEPTH);
            return;
        };
        let set = typed(fields);
        if let Some(picked) = picked(fields) {
            self.raw(&count(picked, "selection", "selections"));
            self.raw(" in the model");
            for (key, value) in fields {
                let named = key == "parameterId" && value.is_string();
                if !named && !nothing(value) {
                    more.push((format!("{name} › {key}"), value));
                }
            }
            return;
        }
        if let Some((_, value)) = set {
            self.value(value, 0);
        }
        if set.is_some_and(|(set, value)| without_unit(fields, set, value)) {
            self.raw(NO_UNIT);
        }
        // Without a typed text, a number needs the fields beside it: one of them can be its unit.
        let bare = set.is_none_or(|(set, value)| set == "value" && value.is_number());
        let mut inside = Vec::new();
        for (key, value) in fields {
            let named = key == "parameterId" && value.is_string();
            if named || nothing(value) || set.is_some_and(|(set, _)| set == key.as_str()) {
                continue;
            }
            let list = value.is_array() || value.is_object();
            if list || bare && key != "btType" {
                inside.push((key.as_str(), value));
            } else {
                more.push((format!("{name} › {key}"), value));
            }
        }
        if !inside.is_empty() {
            self.fields(&inside, DEPTH);
        } else if set.is_none() {
            self.raw("<span class=\"note\">nothing</span>");
        }
    }

    /// The entries of one list of a sketch by their kind, with the values that were typed.
    fn kinds(&mut self, list: &str, items: &[Value]) {
        // By kind: how many, what was typed, and whether that is all of it.
        let mut groups: BTreeMap<&str, (usize, Vec<&str>, bool)> = BTreeMap::new();
        let mut others: BTreeSet<&str> = BTreeSet::new();
        for item in items {
            let (field, kind) = kind_of(item);
            let group = groups.entry(kind).or_insert((0, Vec::new(), true));
            group.0 += 1;
            group.2 &= collect(item, DEPTH, &mut group.1);
            let keys = item.as_object().into_iter().flatten();
            others.extend(
                keys.map(|(key, value)| (key.as_str(), value))
                    .filter(|(key, value)| ![field, "expression"].contains(key) && !nothing(value))
                    .map(|(key, _)| key),
            );
        }
        self.raw("<h4>");
        self.name(list);
        self.raw("</h4>\n");
        self.table(&["Kind", "How many", "Typed values"]);
        // Dimensions first: they are what a person typed.
        let mut groups: Vec<_> = groups.into_iter().collect();
        groups.sort_by_key(|(_, (_, set, _))| set.is_empty());
        let all = groups.len();
        for (n, (kind, (entries, set, whole))) in groups.into_iter().enumerate() {
            if self.full() {
                self.rest_row(3, all - n);
                break;
            }
            self.row(kind);
            self.raw(&entries.to_string());
            self.raw("</td><td>");
            for (n, text) in set.iter().enumerate() {
                if n > 0 {
                    self.raw(", ");
                }
                self.name(text);
            }
            if !whole {
                self.raw(" … There may be more in the archive.");
            }
            self.end_row();
        }
        self.end_table();
        if !others.is_empty() {
            let shown: Vec<&str> = others.iter().copied().take(40).collect();
            self.raw("<p class=\"note\">Counted here, not listed. The archive also has for them: ");
            self.name(&shown.join(", "));
            if others.len() > shown.len() {
                self.raw(", and other fields");
            }
            self.raw("</p>\n");
        }
    }

    fn feature(&mut self, feature: &Value, sketches: &[&Fields]) {
        let Some(fields) = feature.as_object() else {
            self.raw("<li>");
            self.value(feature, DEPTH);
            self.raw("</li>\n");
            return;
        };
        let text = |key: &str| {
            let text = fields.get(key).and_then(Value::as_str);
            text.filter(|text| !text.trim().is_empty())
        };
        let off = feature["suppressed"] == true || feature["parentSuppressed"] == true;
        self.raw(if off {
            "<li class=\"off\"><h3>"
        } else {
            "<li><h3>"
        });
        match text("name") {
            Some(name) => self.name(name),
            None => self.raw("(no name)"),
        }
        self.raw("</h3>\n<p class=\"kind\">");
        let custom = text("namespace").is_some();
        match text("featureType") {
            Some(kind) => match plain_type(kind).filter(|_| !custom) {
                Some(plain) => self.raw(plain),
                None => {
                    self.name(kind);
                    if custom {
                        self.raw(" (a custom feature)");
                    }
                }
            },
            None => self.raw("No type given"),
        }
        self.raw(if feature["suppressed"] == true {
            " · <b>Suppressed</b>"
        } else if off {
            " · <b>Suppressed</b> with the feature it belongs to"
        } else if feature["suppressed"] == false {
            " · Not suppressed"
        } else {
            " · The archive does not say whether it is suppressed"
        });
        self.raw("</p>\n");

        let mut more = Vec::new();
        let mut lists = Vec::new();
        for (key, value) in fields {
            let shown = match key.as_str() {
                "name" | "featureType" => value.is_string(),
                "suppressed" | "parentSuppressed" => value.is_boolean(),
                "parameters" => value.is_array(),
                _ => false,
            };
            if shown || nothing(value) {
                continue;
            }
            match entries(value).filter(|_| is_sketch(feature)) {
                Some(items) => lists.push((key.clone(), items)),
                None => more.push((key.clone(), value)),
            }
        }
        for sketch in sketches {
            for (key, value) in *sketch {
                if key == "featureId" || nothing(value) {
                    continue;
                }
                let name = format!("sketch data › {key}");
                match entries(value) {
                    Some(items) => lists.push((name, items)),
                    None => more.push((name, value)),
                }
            }
        }
        let parameters = feature["parameters"].as_array();
        if let Some(parameters) = parameters.filter(|list| !list.is_empty()) {
            self.table(&["Name of the value", "Set to"]);
            for (n, parameter) in parameters.iter().enumerate() {
                if self.full() {
                    self.rest_row(2, parameters.len() - n);
                    break;
                }
                let id = parameter["parameterId"].as_str();
                let name = match id.filter(|id| !id.trim().is_empty()) {
                    Some(id) => id.to_owned(),
                    None => format!("Value {}", n + 1),
                };
                self.row(&name);
                self.parameter(parameter, &name, &mut more);
                self.end_row();
            }
            self.end_table();
        } else if lists.is_empty() {
            self.note("No values are saved with this feature.");
        }
        for (n, (name, items)) in lists.iter().enumerate() {
            if self.full() {
                let left = count(lists.len() - n, "more list", "more lists");
                self.note(&format!("This sketch has {left}, only in the archive."));
                break;
            }
            self.kinds(name, items);
        }
        self.more("Other fields of this feature", &more);
        self.raw("</li>\n");
    }

    /// Says why a part of the history is not on the page.
    fn absent(&mut self, trouble: Option<&Trouble>) {
        self.note(match trouble {
            None => "Onshape did not give this part when the history was saved.",
            Some(Trouble::TooLarge) => {
                "This part is too large for this page. It is in the archive."
            }
            Some(_) => "This part of the archive is damaged, so it cannot be shown.",
        });
    }

    fn variables(&mut self, answer: &Value) {
        let one = std::slice::from_ref(answer);
        let groups = answer.as_array().map_or(one, Vec::as_slice);
        let mut more = Vec::new();
        let mut rows: Vec<&Value> = Vec::new();
        for (n, group) in groups.iter().enumerate() {
            let Some(variables) = group["variables"].as_array() else {
                if !nothing(group) {
                    more.push((format!("Entry {}", n + 1), group));
                }
                continue;
            };
            rows.extend(variables);
            for (key, value) in group.as_object().into_iter().flatten() {
                if key != "variables" && !nothing(value) {
                    more.push((format!("Entry {} › {key}", n + 1), value));
                }
            }
        }
        if rows.is_empty() {
            self.note("No variables are listed.");
        } else {
            self.table(&["Name", "Typed as", "Value"]);
            for (n, variable) in rows.iter().copied().enumerate() {
                if self.full() {
                    self.rest_row(3, rows.len() - n);
                    break;
                }
                let name = variable["name"].as_str().unwrap_or("(no name)");
                self.row(name);
                for key in ["expression", "value"] {
                    if key == "value" {
                        self.raw("</td><td>");
                    }
                    if !nothing(&variable[key]) {
                        self.value(&variable[key], DEPTH);
                    }
                }
                self.end_row();
                for (key, value) in variable.as_object().into_iter().flatten() {
                    let shown = match key.as_str() {
                        "name" => value.is_string(),
                        "expression" | "value" => true,
                        _ => false,
                    };
                    if !shown && !nothing(value) {
                        more.push((format!("{name} › {key}"), value));
                    }
                }
                if !variable.is_object() {
                    more.push((format!("Variable {}", n + 1), variable));
                }
            }
            self.end_table();
        }
        self.more("Other fields of the variables", &more);
    }

    /// Read as tolerantly as the choices of a configuration are: see `configurations::Choices`.
    fn configuration(&mut self, answer: &Value) {
        let list = |key: &str| {
            answer[key]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
        };
        let (parameters, current) = (
            list("configurationParameters"),
            list("currentConfiguration"),
        );
        let mut more = Vec::new();
        if !answer.is_object() && !nothing(answer) {
            more.push(("Entry".to_owned(), answer));
        }
        // The names people know the options by.
        let names: HashMap<&str, &str> = parameters
            .iter()
            .map(|parameter| parameter.get("message").unwrap_or(parameter))
            .filter_map(|body| {
                let name = body["parameterName"].as_str()?;
                let id = body["parameterId"].as_str()?;
                (!name.trim().is_empty()).then_some((id, name))
            })
            .collect();
        for (key, value) in answer.as_object().into_iter().flatten() {
            let shown = matches!(
                key.as_str(),
                "configurationParameters" | "currentConfiguration"
            );
            if !(shown && value.is_array()) && !nothing(value) {
                more.push((key.clone(), value));
            }
        }
        if parameters.is_empty() {
            // Anything else than an empty list is an answer in a form that is not known here.
            self.note(if answer["configurationParameters"].is_array() {
                "This Part Studio has no configuration options."
            } else {
                "No configuration options are listed."
            });
        } else {
            self.table(&["Option", "Kind", "Default", "Choices"]);
        }
        for (n, parameter) in parameters.iter().enumerate() {
            if self.full() {
                self.rest_row(4, parameters.len() - n);
                break;
            }
            self.option(parameter, n, &mut more);
        }
        if !parameters.is_empty() {
            self.end_table();
        }
        if !current.is_empty() {
            self.raw("<h4>Set to, when the history was saved</h4>\n");
            self.table(&["Option", "Set to"]);
            for (n, set) in current.iter().enumerate() {
                if self.full() {
                    self.rest_row(2, current.len() - n);
                    break;
                }
                // Read as tolerantly as the options: the setting can be in a record around it.
                let around = set;
                let set = set.get("message").unwrap_or(set);
                let id = set["parameterId"].as_str().unwrap_or("(no name)");
                let name = names.get(id).copied().unwrap_or(id);
                self.row_with_id(name, Some(id));
                self.value(&set["parameterValue"], DEPTH);
                self.end_row();
                if !set.is_object() && !nothing(set) {
                    more.push((format!("Setting {}", n + 1), set));
                }
                let outer = around
                    .as_object()
                    .filter(|_| around.get("message").is_some());
                let outer = outer
                    .into_iter()
                    .flatten()
                    .filter(|(key, _)| *key != "message");
                for (key, value) in set.as_object().into_iter().flatten().chain(outer) {
                    let shown = match key.as_str() {
                        "parameterId" => value.is_string(),
                        "parameterValue" => true,
                        _ => false,
                    };
                    if !shown && !nothing(value) {
                        more.push((format!("{name} › {key}"), value));
                    }
                }
            }
            self.end_table();
        }
        self.more("Other fields of the configuration", &more);
    }

    /// One configuration option as a row of four cells.
    fn option<'v>(&mut self, parameter: &'v Value, n: usize, more: &mut Rows<'v>) {
        let body = parameter.get("message").unwrap_or(parameter);
        let text = |value: &'v Value, key: &str| {
            let text = value[key].as_str();
            text.filter(|text| !text.trim().is_empty())
        };
        let name = text(body, "parameterName").or_else(|| text(body, "parameterId"));
        let name = name.map_or_else(|| format!("Option {}", n + 1), str::to_owned);
        if !body.is_object() && !nothing(parameter) {
            more.push((name.clone(), parameter));
        }
        // `shown`: the texts that have a place in the row. In another form they are listed too.
        let mut others = |of: &str, value: &'v Value, shown: &[&str]| {
            for (key, value) in value.as_object().into_iter().flatten() {
                let placed = match key.as_str() {
                    // Shown in any form, or a record that is looked into by itself.
                    "defaultValue" | "message" => true,
                    "options" => value.is_array(),
                    _ => value.is_string(),
                };
                if !(placed && shown.contains(&key.as_str())) && !nothing(value) {
                    more.push((format!("{of} › {key}"), value));
                }
            }
        };
        self.row_with_id(&name, text(body, "parameterId"));
        let kind = [parameter, body]
            .into_iter()
            .flat_map(|of| [text(of, "btType"), text(of, "typeName")])
            .flatten()
            .next();
        match kind {
            Some(kind) if kind.contains("Enum") => self.raw("List"),
            Some(kind) if kind.contains("Boolean") => self.raw("Checkbox"),
            Some(kind) if kind.contains("Quantity") => self.raw("Number"),
            Some(kind) => self.name(kind),
            None => {}
        }
        self.raw("</td><td>");
        let options = body["options"].as_array().map(Vec::as_slice);
        let options = options.unwrap_or_default();
        let inside = |option: &'v Value| option.get("message").unwrap_or(option);
        // The default names a choice. People know that by its shown name.
        let default = &body["defaultValue"];
        let named = options.iter().map(inside).find_map(|option| {
            let is_default = option["option"].is_string() && option["option"] == *default;
            text(option, "optionName").filter(|_| is_default)
        });
        match named {
            Some(shown) => self.name(shown),
            None if nothing(default) => {
                // A number has its default beside its limits, with the unit.
                let range = &body["rangeAndDefault"];
                let range = range.get("message").unwrap_or(range);
                let default = &range["defaultValue"];
                if !nothing(default) {
                    self.value(default, DEPTH);
                    if let Some(units) = text(range, "units") {
                        self.raw(" ");
                        self.name(units);
                    }
                }
            }
            None => self.value(default, DEPTH),
        }
        self.raw("</td><td>");
        if !options.is_empty() {
            self.raw("<ul>");
            for (n, option) in options.iter().enumerate() {
                if n == MOST_ENTRIES || self.full() {
                    self.rest(options.len() - n);
                    break;
                }
                let choice = inside(option);
                let value = text(choice, "option");
                let shown = text(choice, "optionName").or(value);
                self.raw("<li>");
                match shown {
                    Some(shown) => self.name(shown),
                    None => self.value(option, DEPTH),
                }
                if let Some(value) = value.filter(|value| Some(*value) != shown) {
                    self.raw(" <span class=\"note\">(");
                    self.name(value);
                    self.raw(")</span>");
                }
                self.raw("</li>");
                if let Some(shown) = shown {
                    let of = format!("{name} › {shown}");
                    others(&of, choice, &["option", "optionName"]);
                    if option.get("message").is_some() {
                        others(&of, option, &["message"]);
                    }
                }
            }
            self.raw("</ul>");
        }
        self.end_row();
        let known = ["parameterId", "parameterName", "defaultValue"];
        let known = [&known[..], &["options", "btType", "typeName"]].concat();
        others(&name, body, &known);
        // The names of the record around it.
        if parameter.get("message").is_some() {
            others(&name, parameter, &["message", "btType", "typeName"]);
        }
    }
}

/// The page of a history, from the archive alone.
fn html(history: &Path) -> Result<String, Trouble> {
    // Read first: it tells a file that the disk does not give from a damaged one.
    let manifest = member(history, "manifest.json")?;
    if !bundle::valid_tail(history) {
        return Err(Trouble::Damaged);
    }
    let manifest = manifest.ok_or(Trouble::Unknown)?;
    if manifest["schema"] != BUNDLE_SCHEMA {
        return Err(Trouble::Unknown);
    }
    let tab = &manifest["elements"][0];
    let files = &tab["files"];
    let name = files["features"].as_str().ok_or(Trouble::Unknown)?;
    let answer = member(history, name)?.ok_or(Trouble::Damaged)?;
    let features = answer["features"].as_array().ok_or(Trouble::Unknown)?;

    let mut page = Page {
        html: String::new(),
        end: usize::MAX,
    };
    let end_mark = history_savings::end_mark(answer["rollbackIndex"].as_u64(), features.len());
    front(&mut page, &manifest, features, end_mark, history);

    let sketches = optional(history, files, "sketches")?;
    let ids: HashSet<&str> = features
        .iter()
        .filter(|feature| is_sketch(feature))
        .filter_map(|feature| feature["featureId"].as_str())
        .collect();
    let (of_sketch, sketch_rest) = match &sketches {
        Ok(Some(answer)) => sketch_data(answer, &ids),
        _ => Default::default(),
    };
    page.raw("<h2 id=\"features\">Features</h2>\n");
    if answer["isComplete"] == false {
        page.raw("<p><b>Onshape marked this list of features as not complete.</b> Some features or values can be missing here and in the archive.</p>\n");
    }
    if features.is_empty() {
        page.note("This Part Studio has no features.");
    } else {
        page.raw("<ol class=\"features\">\n");
        let mut left = 0;
        for (n, feature) in features.iter().enumerate() {
            if page.html.len() >= MOST_PAGE {
                left = features.len() - n;
                break;
            }
            page.room(MOST_FEATURE);
            let id = feature["featureId"].as_str().unwrap_or("");
            let data = of_sketch.get(id).map(Vec::as_slice).unwrap_or_default();
            page.feature(feature, data);
        }
        page.raw("</ol>\n");
        if left > 0 {
            page.raw("<p><b>This page is full.</b> ");
            page.raw(&count(left, "more feature is", "more features are"));
            page.raw(" only in the archive.</p>\n");
        }
    }
    page.room(MOST_SECTION);
    match &sketches {
        Ok(Some(_)) => page.more("Other sketch data", &sketch_rest),
        Ok(None) if ids.is_empty() => {}
        other => {
            page.raw("<h4>Sketch data</h4>\n");
            page.absent(other.as_ref().err());
        }
    }
    let about: Rows<'_> = answer
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, value)| *key != "features" && !nothing(value))
        .map(|(key, value)| (key.clone(), value))
        .collect();
    page.room(MOST_SECTION);
    page.more("Other fields of the feature list", &about);

    let parts: [(&str, &str, Show); 2] = [
        ("variables", "Variables", Page::variables),
        (
            "configuration",
            "Configuration options",
            Page::configuration,
        ),
    ];
    for (part, title, show) in parts {
        page.raw(&format!("<h2 id=\"{part}\">{title}</h2>\n"));
        page.room(MOST_SECTION);
        match optional(history, files, part)? {
            Ok(Some(answer)) => show(&mut page, &answer),
            other => page.absent(other.as_ref().err()),
        }
    }
    page.raw(FOOT);
    let rest = page.html;
    let crc = bundle::crc32(rest.as_bytes());
    let saved = std::fs::metadata(history).map_err(|e| Trouble::NotRead(e.to_string()))?;
    let (size, saved) = (rest.len(), saved.len());
    let first = format!("{START}{MARKER}{FORMAT} {size} {crc:08x} {saved} -->\n");
    Ok(first + &rest)
}

/// Writes one part of the archive into the page.
type Show = fn(&mut Page, &Value);

/// Everything above the features. `end_mark`: the steps before it and all steps, when it was before
/// the end.
fn front(
    page: &mut Page,
    manifest: &Value,
    features: &[Value],
    end_mark: Option<[usize; 2]>,
    history: &Path,
) {
    let document = &manifest["document"];
    let tab = &manifest["elements"][0];
    let text = |value: &Value, other: &str| {
        let text = value.as_str().filter(|text| !text.trim().is_empty());
        text.unwrap_or(other).to_owned()
    };
    let tab_name = text(&tab["name"], "Part Studio");
    let document_name = text(&document["name"], "(no name)");
    page.raw(HEAD);
    page.raw("<title>");
    page.text(&format!("{tab_name} - {document_name} - History"));
    page.raw("</title>\n<style>\n");
    page.raw(STYLE);
    page.raw("</style>\n</head>\n<body>\n<main>\n<h1>History of ");
    page.name(&tab_name);
    page.raw("</h1>\n<dl>\n");
    let off =
        |feature: &&Value| feature["suppressed"] == true || feature["parentSuppressed"] == true;
    let mut number = count(features.len(), "feature", "features");
    let suppressed = features.iter().filter(off).count();
    if suppressed > 0 {
        number.push_str(&format!(", {suppressed} of them suppressed"));
    }
    let workspace = document["workspace_name"].as_str().map(str::to_owned);
    let rows = [
        ("Document", Some(document_name)),
        ("Workspace", workspace),
        ("Tab", Some(tab_name)),
        (
            "Date saved",
            Some(shown_date(&text(&manifest["fetched_at"], "not given"))),
        ),
        ("Features", Some(number)),
    ];
    for (name, value) in rows {
        let Some(value) = value else {
            continue;
        };
        page.raw("<dt>");
        page.raw(name);
        page.raw("</dt><dd>");
        page.name(&value);
        page.raw("</dd>\n");
    }
    page.raw("</dl>\n<div class=\"limits\">\n<p><b>What this page is not:</b> it is no CAD file. It shows the history as text: each feature, and the values as they were typed. No program can open it as a model.</p>\n<p>");
    let beside = history.with_extension("step").is_file();
    page.raw(if beside {
        "The STEP file with the same name, beside this page, has the shape. Most 3D design programs open it."
    } else if tab["files"]["step"].is_string() {
        "The shape is in the archive beside this page, as a file named export.step. Most 3D design programs open it."
    } else {
        "No shape was saved with this history, so there is no STEP file for it."
    });
    let shape = beside || tab["files"]["step"].is_string();
    if let Some([step, steps]) = end_mark.filter(|_| shape) {
        page.raw(&format!(
            " It has the design only as far as step {step} of {steps}, because the end mark in Onshape stood there. This page lists all steps."
        ));
    }
    page.raw("</p>\n<p>The archive is the .onshape-bundle file with the same name. It is a ZIP file with everything that was saved, so a copy renamed to .zip can be looked into.</p>\n</div>\n");
    page.raw("<nav aria-label=\"On this page\"><a href=\"#features\">Features</a><a href=\"#variables\">Variables</a><a href=\"#configuration\">Configuration options</a></nav>\n");
}

const HEAD: &str = r#"<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<meta name="referrer" content="no-referrer">
"#;

const FOOT: &str = r#"<h2>About this page</h2>
<p class="note">Types and fields that CAD Lifeboat does not know are shown under the names Onshape gives them. Fields with nothing in them are left out. For a length or an angle that was typed without a unit, Onshape uses the unit set in the document, and this page cannot tell which one that is. This page has names and values from your design, so keep it on your computer.</p>
<p class="note screen">Some browsers print folded parts only when they are open.</p>
</main>
</body>
</html>
"#;

#[cfg(test)]
#[path = "history_page_tests.rs"]
mod tests;
