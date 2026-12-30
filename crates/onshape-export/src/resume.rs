use super::*;
/// What a tab was when its file was saved: see the module `unchanged`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SavedTab {
    /// The revision of the tab itself, not that of its document.
    pub revision: String,
    /// Its name in Onshape.
    pub name: String,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Record {
    pub document: String,
    pub element: String,
    pub microversion: String,
    pub path: PathBuf,
    #[serde(default)]
    pub step_path: Option<PathBuf>,
    /// An uploaded file saved as it is: it may be empty, and its contents are never read as a
    /// bundle or STEP file, whatever its name says.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uploaded: bool,
    /// The id of the workspace the file is named after, when that is not the default one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// Only for an uploaded file or a Feature Studio. Older versions of the app ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<SavedTab>,
    /// Steps before the end mark and steps in all, when the mark was before the last step: the
    /// STEP file holds the design only up to there. The history also has the finished shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_mark: Option<[usize; 2]>,
    /// The last snapshot of this history is known to hold every step, or it has none. Up to
    /// version 0.2.0 that snapshot was taken at the end mark: see `old_histories`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub end_checked: bool,
    /// With an end mark: this history is known to have the snapshot after its last step. Up to
    /// version 0.2.2 it could be left out: see `old_histories`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub finish_checked: bool,
}
impl Record {
    /// Whether nothing is missing at the end of this history, as far as an export looked.
    pub(crate) fn end_known(&self) -> bool {
        self.end_checked && (self.end_mark.is_none() || self.finish_checked)
    }
}
fn default_host() -> String {
    "cad.onshape.com".into()
}
fn is_default_host(host: &String) -> bool {
    host == "cad.onshape.com"
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct HostedRecord {
    #[serde(default = "default_host", skip_serializing_if = "is_default_host")]
    pub host: String,
    #[serde(flatten)]
    pub record: Record,
}
impl std::ops::Deref for HostedRecord {
    type Target = Record;
    fn deref(&self) -> &Record {
        &self.record
    }
}
impl std::ops::DerefMut for HostedRecord {
    fn deref_mut(&mut self) -> &mut Record {
        &mut self.record
    }
}
/// Assembly tabs that hold nothing, so there is no file to record: host, document, tab, and
/// revision. Kept beside the progress file, which lists only files.
#[derive(Default)]
pub(crate) struct Empties {
    path: Option<PathBuf>,
    tabs: HashSet<[String; 4]>,
}
impl Empties {
    /// A missing or damaged list is an empty one: those tabs are asked for again.
    pub(crate) fn load(state_file: Option<&Path>) -> Self {
        let path = state_file.map(|state_file| Beside::Empty.path(state_file));
        let tabs = path
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self { path, tabs }
    }
    pub(crate) fn contains(&self, host: &str, d: &str, e: &str, m: &str) -> bool {
        self.tabs.contains(&[host, d, e, m].map(str::to_owned))
    }
    pub(crate) fn add(&mut self, host: &str, d: &str, e: &str, m: &str) -> Result<(), String> {
        self.tabs.insert([host, d, e, m].map(str::to_owned));
        store(self.path.as_deref(), &self.tabs)
    }
}

/// The shape of a Part Studio that is saved before its history.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Shape {
    pub host: String,
    pub document: String,
    pub element: String,
    pub microversion: String,
    /// None: the Part Studio has no parts, so there is no STEP file.
    pub step: Option<StepFile>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepFile {
    pub path: PathBuf,
    pub size: u64,
    pub crc32: u32,
}
/// Part Studios of which only the shape is saved so far. Kept beside the progress file and not in
/// it: a tab in the progress file is complete, also for versions of the app without this list.
#[derive(Default)]
pub(crate) struct Shapes {
    path: Option<PathBuf>,
    rows: Vec<Shape>,
    places: std::collections::HashMap<[String; 4], usize>,
}
impl Shapes {
    /// A missing or damaged list is an empty one: those shapes are asked for again.
    pub(crate) fn load(state_file: Option<&Path>) -> Self {
        let path = state_file.map(|state_file| Beside::Shapes.path(state_file));
        let rows: Vec<Shape> = path
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let mut shapes = Self {
            path,
            ..Self::default()
        };
        for row in rows {
            shapes.put(row);
        }
        shapes
    }
    fn put(&mut self, shape: Shape) {
        let key = [
            shape.host.clone(),
            shape.document.clone(),
            shape.element.clone(),
            shape.microversion.clone(),
        ];
        if let Some(&place) = self.places.get(&key) {
            self.rows[place] = shape;
        } else {
            self.places.insert(key, self.rows.len());
            self.rows.push(shape);
        }
    }
    pub(crate) fn add(&mut self, shape: Shape) -> Result<(), String> {
        self.put(shape);
        store(self.path.as_deref(), &self.rows)
    }
    pub(crate) fn rows(&self) -> &[Shape] {
        &self.rows
    }
    /// The saved shape of a tab at one revision, if its file is still there with its size.
    pub(crate) fn get(&self, host: &str, d: &str, e: &str, m: &str) -> Option<&Shape> {
        let place = self.places.get(&[host, d, e, m].map(str::to_owned))?;
        let shape = &self.rows[*place];
        let there = shape.step.as_ref().is_none_or(|step| {
            std::fs::metadata(&step.path).is_ok_and(|m| m.is_file() && m.len() == step.size)
        });
        there.then_some(shape)
    }
}

const UNREADABLE: &str = "The list of saved files could not be read completely. Saved files are kept; some may be saved again under a new name.";

#[derive(Default)]
pub(crate) struct State {
    records: Vec<HostedRecord>,
    pub(crate) notice: Option<&'static str>,
    sizes: std::collections::HashMap<PathBuf, u64>,
    by_key: std::collections::HashMap<[String; 4], Vec<usize>>,
    /// The records with a [`SavedTab`]: host, document, tab, and the revision of the tab itself.
    by_tab: std::collections::HashMap<[String; 4], Vec<usize>>,
}
impl std::ops::Deref for State {
    type Target = Vec<HostedRecord>;
    fn deref(&self) -> &Self::Target {
        &self.records
    }
}
impl Serialize for State {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        #[derive(Serialize)]
        struct Row<'a> {
            #[serde(flatten)]
            record: &'a HostedRecord,
            #[serde(skip_serializing_if = "Option::is_none")]
            file_size: Option<&'a u64>,
        }
        let mut seq = serializer.serialize_seq(Some(self.records.len()))?;
        for record in &self.records {
            seq.serialize_element(&Row {
                record,
                file_size: self.sizes.get(&record.path),
            })?;
        }
        seq.end()
    }
}

impl State {
    fn index_record(&mut self, record: &HostedRecord) {
        self.by_key
            .entry([
                record.host.clone(),
                record.document.clone(),
                record.element.clone(),
                record.microversion.clone(),
            ])
            .or_default()
            .push(self.records.len());
        if let Some(tab) = &record.tab {
            self.index_tab(record, tab, self.records.len());
        }
    }
    fn index_tab(&mut self, record: &HostedRecord, tab: &SavedTab, index: usize) {
        let key = [
            record.host.clone(),
            record.document.clone(),
            record.element.clone(),
            tab.revision.clone(),
        ];
        self.by_tab.entry(key).or_default().push(index);
    }
    /// The saved files of this revision of the tab itself, whatever the revision of the document
    /// was. Only those that are still there with their size, with that size, the oldest first.
    pub(crate) fn of_tab(
        &self,
        host: &str,
        d: &str,
        e: &str,
        revision: &str,
    ) -> Vec<(&HostedRecord, u64)> {
        self.by_tab
            .get(&[host, d, e, revision].map(str::to_owned))
            .into_iter()
            .flatten()
            .map(|&index| &self.records[index])
            .filter_map(|record| Some((record, self.size(&record.path)?)))
            .filter(|(record, size)| valid_record(record, Some(*size)))
            .collect()
    }
    /// Notes what the tab of a record was when its file was saved.
    pub(crate) fn note_tab(&mut self, index: usize, tab: SavedTab) {
        let record = self.records[index].clone();
        self.index_tab(&record, &tab, index);
        self.records[index].record.tab = Some(tab);
    }

    /// For tests only: changing a record's document, tab, or version would leave `by_key` wrong.
    #[cfg(test)]
    pub(crate) fn records_mut(&mut self) -> &mut [HostedRecord] {
        &mut self.records
    }

    pub(crate) fn saved_record_mut(
        &mut self,
        host: &str,
        d: &str,
        e: &str,
        m: &str,
    ) -> Option<&mut Record> {
        let index = self
            .by_key
            .get(&[host.into(), d.into(), e.into(), m.into()])?
            .iter()
            .copied()
            .find(|&i| valid_record(&self.records[i], self.size(&self.records[i].path)))?;
        Some(&mut self.records[index].record)
    }
    /// Every record of a tab at one revision, also those whose files are not right.
    pub(crate) fn indices(&self, host: &str, d: &str, e: &str, m: &str) -> Vec<usize> {
        self.by_key
            .get(&[host.into(), d.into(), e.into(), m.into()])
            .cloned()
            .unwrap_or_default()
    }
    pub(crate) fn size_at(&self, index: usize) -> Option<u64> {
        self.sizes.get(&self.records[index].path).copied()
    }
    pub(crate) fn record_mut(&mut self, index: usize) -> &mut Record {
        &mut self.records[index].record
    }
    /// Forget the records of these files, so that their tabs are saved again. No file is removed.
    pub(crate) fn take_out(&mut self, paths: &HashSet<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let records = std::mem::take(&mut self.records);
        self.by_key.clear();
        self.by_tab.clear();
        for record in records {
            if paths.contains(&record.path) {
                self.sizes.remove(&record.path);
            } else {
                self.index_record(&record);
                self.records.push(record);
            }
        }
    }
    pub(crate) fn push(&mut self, record: HostedRecord) {
        if let Ok(meta) = std::fs::metadata(&record.path) {
            self.sizes.insert(record.path.clone(), meta.len());
        }
        self.index_record(&record);
        self.records.push(record);
    }
    pub(crate) fn push_written(&mut self, record: HostedRecord, size: u64) {
        self.sizes.insert(record.path.clone(), size);
        self.index_record(&record);
        self.records.push(record);
    }
}
// Lock a separate file: atomic progress replacement changes the state file's inode.
// Keep the lock file in place so all processes continue locking the same inode.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
fn open_lock(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(Beside::Lock.path(path))
}
/// Whether another export holds this progress file now. The export itself still takes the lock:
/// this only refuses a second one before it starts.
pub fn in_use(path: &Path) -> bool {
    open_lock(path).is_ok_and(|file| file.try_lock().is_err())
}
/// Hold off exports while a folder is only read, without writing anything: a shared lock on a lock
/// file that is already there. `Ok(None)` without that file. `Err` while an export holds it.
pub(crate) fn hold_for_reading(lock_file: &Path) -> Result<Option<std::fs::File>, ()> {
    let Ok(file) = std::fs::File::open(lock_file) else {
        return Ok(None);
    };
    // As in `lock`: a program that is just being started can hold a copy for a moment.
    let deadline = std::time::Instant::now() + LOCK_WAIT;
    loop {
        match file.try_lock_shared() {
            Err(std::fs::TryLockError::WouldBlock) => {
                if std::time::Instant::now() >= deadline {
                    return Err(());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            // Some drives cannot lock. The check only reads, so it goes on.
            Ok(()) | Err(std::fs::TryLockError::Error(_)) => return Ok(Some(file)),
        }
    }
}
/// The lock, when nobody holds it at this moment.
pub(crate) fn lock_now(path: &Path) -> Option<std::fs::File> {
    let file = open_lock(path).ok()?;
    file.try_lock().is_ok().then_some(file)
}
pub(crate) fn lock(path: Option<&Path>) -> Result<Option<std::fs::File>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    // No lock file (a folder that cannot be written): run as before; saving progress reports it.
    let Ok(file) = open_lock(path) else {
        return Ok(None);
    };
    // A child process another thread is starting can hold a copy of the lock until it runs its
    // program (a moment). Another export holds it for minutes: wait briefly before refusing.
    let deadline = std::time::Instant::now() + LOCK_WAIT;
    while file.try_lock().is_err() {
        if std::time::Instant::now() >= deadline {
            return Err("Cannot resume: another export is using this progress file. Wait for it to finish, then try again.".to_owned());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(Some(file))
}
#[derive(Serialize, Deserialize)]
pub(crate) struct Rename {
    pub(crate) moves: Vec<(PathBuf, PathBuf)>,
    state: Value,
}
const RENAME_ERROR: &str = "Could not rename saved files. Close files using them and try again.";
pub(crate) fn journal(path: &Path) -> PathBuf {
    Beside::Rename.path(path)
}
fn finish_rename(path: &Path, plan: &Rename) -> Result<(), String> {
    for (old, new) in &plan.moves {
        if old.exists() {
            if new.exists() {
                // Only recovery can reach this case: the no-clobber link was made before
                // interruption. Never replace either file if its contents have changed.
                if std::fs::read(old).map_err(|_| RENAME_ERROR)?
                    != std::fs::read(new).map_err(|_| RENAME_ERROR)?
                {
                    return Err(RENAME_ERROR.into());
                }
            } else {
                match std::fs::hard_link(old, new) {
                    Ok(()) => std::fs::remove_file(old).map_err(|_| RENAME_ERROR)?,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        return Err(RENAME_ERROR.into())
                    }
                    // No hard links on this drive (FAT, exFAT, some network shares).
                    Err(_) => std::fs::rename(old, new).map_err(|_| RENAME_ERROR)?,
                }
                continue;
            }
            std::fs::remove_file(old).map_err(|_| RENAME_ERROR)?;
        } else if !new.is_file() {
            return Err(RENAME_ERROR.into());
        }
    }
    // The page to read a history goes with it. An uploaded file is never touched.
    for (old, new) in &plan.moves {
        let page = history_page::beside(old);
        let uploaded = |row: &Value| row["uploaded"] == true && row["path"] == json!(page);
        let rows = plan.state.as_array().map(Vec::as_slice).unwrap_or_default();
        if history_page::is_history(old) && !rows.iter().any(uploaded) {
            history_page::follow_rename(old, new);
        }
    }
    store_now(path, &plan.state)?;
    std::fs::remove_file(journal(path)).map_err(|_| RENAME_ERROR)?;
    Ok(())
}

/// Whether this end of a file name is only the number that a further file of that name gets.
pub(crate) fn is_number(end: &str) -> bool {
    end.strip_prefix(" (")
        .and_then(|end| end.strip_suffix(')'))
        .is_some_and(|number| number.parse::<usize>().is_ok())
}

/// Move a saved pair without downloading or rewriting its payload. Persist the complete
/// destination state first so a stopped run can finish either half of the pair.
pub(crate) fn rename_saved(
    state: &mut State,
    progress: Option<&Path>,
    host: &str,
    document: &str,
    element: &str,
    mid: &str,
    stem: &str,
) -> Result<bool, String> {
    let Some(record) = state.saved_record_mut(host, document, element, mid) else {
        return Ok(false);
    };
    // Only a saved bundle (with its STEP beside it) is renamed; other records keep their name.
    if record.uploaded || record.path.extension().and_then(|s| s.to_str()) != Some("onshape-bundle")
    {
        return Ok(false);
    }
    let old_stem = record
        .path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    // Keep collision suffixes stable across runs.
    if old_stem == stem || old_stem.strip_prefix(stem).is_some_and(is_number) {
        return Ok(false);
    }
    // Without a progress file there is no journal to make the move safe; keep the old name.
    let Some(progress) = progress else {
        return Ok(false);
    };
    let dir = record.path.parent().ok_or(RENAME_ERROR)?;
    let extension = record
        .path
        .extension()
        .and_then(|s| s.to_str())
        .ok_or(RENAME_ERROR)?;
    let destination = bundle::OutputNames::new(dir)?.output_path(stem, extension);
    let mut moves = vec![(record.path.clone(), destination.clone())];
    if let Some(step) = &record.step_path {
        if step.exists() {
            moves.push((step.clone(), destination.with_extension("step")));
        }
    }
    // Check the whole pair before moving either file. A clash is retried next run.
    if moves.iter().any(|(_, new)| new.exists()) {
        return Err(RENAME_ERROR.into());
    }
    let mut next = serde_json::to_value(&*state).map_err(bundle::save_error)?;
    for row in next.as_array_mut().unwrap() {
        if row["host"].as_str().unwrap_or("cad.onshape.com") == host
            && row["document"] == document
            && row["element"] == element
            && row["microversion"] == mid
        {
            row["path"] = json!(destination);
            if moves.len() > 1 {
                row["step_path"] = json!(destination.with_extension("step"));
            }
        }
    }
    let plan = Rename { moves, state: next };
    store_now(&journal(progress), &plan)?;
    finish_rename(progress, &plan)?;
    *state = load(Some(progress))?;
    Ok(true)
}
pub(crate) fn load(p: Option<&Path>) -> Result<State, String> {
    if let Some(path) = p {
        match std::fs::read(journal(path)) {
            Ok(bytes) => {
                let plan: Rename = serde_json::from_slice(&bytes).map_err(|_| RENAME_ERROR)?;
                finish_rename(path, &plan)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(RENAME_ERROR.into()),
        }
    }
    match p {
        None => Ok(State::default()),
        Some(p) => match std::fs::read(p) {
            Ok(b) => {
                // Keep complete rows even when the last write was interrupted.
                let rows = serde_json::from_slice::<Vec<Value>>(&b).unwrap_or_else(|_| {
                    let mut rows = Vec::new();
                    let mut rest = b.trim_ascii_start();
                    if rest.first() != Some(&b'[') {
                        return rows;
                    }
                    rest = &rest[1..];
                    loop {
                        let mut stream =
                            serde_json::Deserializer::from_slice(rest).into_iter::<Value>();
                        let Some(Ok(row)) = stream.next() else { break };
                        rows.push(row);
                        rest = &rest[stream.byte_offset()..];
                        rest = rest.trim_ascii_start();
                        if rest.first() != Some(&b',') {
                            break;
                        }
                        rest = &rest[1..];
                    }
                    rows
                });
                let mut state = State::default();
                if serde_json::from_slice::<Vec<Value>>(&b).is_err() {
                    state.notice = Some(UNREADABLE);
                }
                for row in rows {
                    let Ok(record) = serde_json::from_value::<HostedRecord>(row.clone()) else {
                        state.notice = Some(UNREADABLE);
                        continue;
                    };
                    let Ok(meta) = std::fs::metadata(&record.path) else {
                        // A damaged list says more; keep that notice.
                        state
                            .notice
                            .get_or_insert("A saved file is missing; it will be exported again.");
                        continue;
                    };
                    let size = row
                        .get("file_size")
                        .and_then(Value::as_u64)
                        .unwrap_or(meta.len());
                    if meta.len() != size || !valid_record(&record, Some(size)) {
                        continue;
                    }
                    state.push_written(record, size);
                }
                Ok(state)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(_) => Err("Could not read the saved progress file.".into()),
        },
    }
}
// Historical callers can still use plain records; loaded progress also carries sizes.
pub(crate) trait SavedRecords {
    fn records(&self) -> &[HostedRecord];
    fn matching(&self, host: &str, d: &str, e: &str, m: &str) -> Vec<&HostedRecord> {
        self.records()
            .iter()
            .filter(|r| record_matches(r, host, d, e, m))
            .collect()
    }
    fn size(&self, _path: &Path) -> Option<u64> {
        None
    }
}
impl SavedRecords for State {
    fn matching(&self, host: &str, d: &str, e: &str, m: &str) -> Vec<&HostedRecord> {
        self.by_key
            .get(&[host.into(), d.into(), e.into(), m.into()])
            .into_iter()
            .flatten()
            .map(|&i| &self.records[i])
            .filter(|r| record_matches(r, host, d, e, m))
            .collect()
    }

    fn records(&self) -> &[HostedRecord] {
        &self.records
    }
    fn size(&self, path: &Path) -> Option<u64> {
        self.sizes.get(path).copied()
    }
}
impl SavedRecords for [HostedRecord] {
    fn records(&self) -> &[HostedRecord] {
        self
    }
}
impl<const N: usize> SavedRecords for [HostedRecord; N] {
    fn records(&self) -> &[HostedRecord] {
        self
    }
}
impl SavedRecords for Vec<HostedRecord> {
    fn records(&self) -> &[HostedRecord] {
        self
    }
}
#[cfg(test)]
pub(crate) fn saved<S: SavedRecords + ?Sized>(s: &S, d: &str, e: &str, m: &str) -> bool {
    saved_host(s, "cad.onshape.com", d, e, m)
}
pub(crate) fn saved_host<S: SavedRecords + ?Sized>(
    s: &S,
    host: &str,
    d: &str,
    e: &str,
    m: &str,
) -> bool {
    s.matching(host, d, e, m)
        .iter()
        .any(|r| valid_record(r, s.size(&r.path)))
}
fn record_matches(r: &HostedRecord, host: &str, d: &str, e: &str, m: &str) -> bool {
    #[cfg(test)]
    COMPARISONS.with(|count| count.set(count.get() + 1));
    r.host == host && r.document == d && r.element == e && r.microversion == m
}
#[cfg(test)]
thread_local! {
    static COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn store<T: Serialize + ?Sized>(p: Option<&Path>, s: &T) -> Result<(), String> {
    if let Some(p) = p {
        atomic_write(
            p,
            &serde_json::to_vec_pretty(s).map_err(bundle::save_error)?,
        )
        .map_err(bundle::save_error)?;
    }
    Ok(())
}

/// The same for a step that the next one builds on: never kept for later while a disk is away.
fn store_now<T: Serialize + ?Sized>(path: &Path, s: &T) -> Result<(), String> {
    let data = serde_json::to_vec_pretty(s).map_err(bundle::save_error)?;
    write_now(path, &data).map_err(bundle::save_error)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RestoredStep {
    Unchanged,
    Written(PathBuf),
    Damaged,
}

/// Local repair only: no transport or request is needed. Damage needs a new export; disk errors do not.
pub(crate) fn restore_step(record: &mut Record) -> Result<RestoredStep, String> {
    // An assembly's STEP, a drawing's PDF, and an uploaded file stand alone: there is no bundle to
    // restore from.
    if record.uploaded
        || matches!(
            record.path.extension().and_then(|s| s.to_str()),
            Some("step" | "pdf")
        )
    {
        return Ok(RestoredStep::Unchanged);
    }
    let path = record
        .step_path
        .clone()
        .unwrap_or_else(|| record.path.with_extension("step"));
    // Trusted when present: comparing it with the bundle would read every file on each resume.
    match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() && meta.len() > 0 => {
            record.step_path = Some(path);
            return Ok(RestoredStep::Unchanged);
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(bundle::save_error(error)),
    }
    let step = match bundle::read_member_checked(
        &record.path,
        &format!("partstudios/{}/export.step", record.element),
    ) {
        Ok(step) => step,
        Err(bundle::MemberError::Damaged) => return Ok(RestoredStep::Damaged),
        Err(bundle::MemberError::Io(error)) => return Err(bundle::save_error(error)),
    };
    if let Some(step) = step {
        atomic_write(&path, &step).map_err(bundle::save_error)?;
        record.step_path = Some(path.clone());
        Ok(RestoredStep::Written(path))
    } else {
        Ok(RestoredStep::Unchanged)
    }
}

fn valid_record(record: &Record, size: Option<u64>) -> bool {
    if record.uploaded {
        return std::fs::metadata(&record.path)
            .is_ok_and(|meta| meta.is_file() && size.is_none_or(|size| meta.len() == size));
    }
    valid_file(&record.path, size)
}

fn valid_file(path: &Path, size: Option<u64>) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    size.is_none_or(|size| meta.len() == size)
        && meta.is_file()
        && meta.len() > 0
        && (path.extension().and_then(|s| s.to_str()) != Some("onshape-bundle")
            || bundle::valid_tail(path))
}

#[cfg(test)]
pub(crate) fn recover(dir: &Path, state: &mut State) {
    recover_all(&[dir.to_path_buf()], state);
}

/// Takes in complete bundles of these folders that the progress file does not name.
pub(crate) fn recover_all(folders: &[PathBuf], state: &mut State) {
    // Loaded rows already passed size and tail validation. Recover only orphans;
    // lookup still validates the file before treating a tab as saved.
    let known: std::collections::HashSet<_> = state.iter().map(|r| r.path.clone()).collect();
    let entries = folders
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("onshape-bundle")
            || known.contains(&path)
            || !valid_file(&path, None)
        {
            continue;
        }
        let Ok(Some(manifest)) = bundle::read_member(&path, "manifest.json") else {
            continue;
        };
        let Ok(m) = serde_json::from_slice::<Value>(&manifest) else {
            continue;
        };
        let (Some(document), Some(element), Some(mid)) = (
            m["document"]["id"].as_str(),
            m["root_element"].as_str(),
            m["document"]["microversion"].as_str(),
        ) else {
            continue;
        };
        // Only a bundle of a workspace beside the default one has this name.
        let workspace = m["document"]["workspace_name"]
            .as_str()
            .and_then(|_| m["document"]["wvid"].as_str())
            .map(str::to_owned);
        let host = m["document"]["host"].as_str().unwrap_or("cad.onshape.com");
        let end_mark = end_mark_in(&m);
        if !saved_host(state, host, document, element, mid) {
            state.push(HostedRecord {
                host: host.into(),
                record: Record {
                    document: document.into(),
                    element: element.into(),
                    microversion: mid.into(),
                    path,
                    step_path: None,
                    uploaded: false,
                    workspace,
                    tab: None,
                    end_mark,
                    end_checked: false,
                    finish_checked: false,
                },
            });
        }
    }
}

/// Where the end mark stood when this manifest was written, if it stood before the end.
pub(crate) fn end_mark_in(manifest: &Value) -> Option<[usize; 2]> {
    let mark = &manifest["elements"][0]["end_mark"];
    let part = |name: &str| usize::try_from(mark[name].as_u64()?).ok();
    part("after_step")
        .zip(part("steps"))
        .map(<[usize; 2]>::from)
}

/// The same for a saved file. Only a history says it.
pub(crate) fn end_mark_of(path: &Path) -> Option<[usize; 2]> {
    if path.extension().and_then(|s| s.to_str()) != Some("onshape-bundle") {
        return None;
    }
    let manifest = bundle::read_member(path, "manifest.json").ok()??;
    end_mark_in(&serde_json::from_slice(&manifest).ok()?)
}

#[cfg(test)]
mod unit_tests {
    use super::*;
    use crate::test_support::tmp_dir;

    fn bundle_file(dir: &Path, name: &str, entries: &[(&str, &[u8])]) -> PathBuf {
        let entries: Vec<(String, Vec<u8>)> = entries
            .iter()
            .map(|(n, d)| ((*n).to_owned(), d.to_vec()))
            .collect();
        let path = dir.join(name);
        std::fs::write(&path, bundle::zip(&entries)).unwrap();
        path
    }
    fn record(path: &Path) -> HostedRecord {
        HostedRecord {
            host: "cad.onshape.com".into(),
            record: Record {
                document: "d".into(),
                element: "e".into(),
                microversion: "m".into(),
                path: path.to_path_buf(),
                step_path: None,
                uploaded: false,
                workspace: None,
                tab: None,
                end_mark: None,
                end_checked: false,
                finish_checked: false,
            },
        }
    }
    const MANIFEST: &[u8] =
        br#"{"document":{"id":"d1","microversion":"m1","host":"acme.onshape.com"},"root_element":"e1"}"#;

    #[test]
    fn interrupted_rename_finishes_linked_pair_on_next_load() {
        let dir = tmp_dir("interrupted-rename");
        let old = bundle_file(&dir, "old.onshape-bundle", &[("manifest.json", b"{}")]);
        let old_step = dir.join("old.step");
        std::fs::write(&old_step, b"STEPDATA").unwrap();
        let bytes = std::fs::read(&old).unwrap();
        let new = dir.join("new.onshape-bundle");
        let new_step = dir.join("new.step");
        let progress = dir.join("state.json");
        let mut state = State::default();
        let mut row = record(&old);
        row.step_path = Some(old_step.clone());
        state.push(row);
        store(Some(&progress), &state).unwrap();
        let mut next = serde_json::to_value(&state).unwrap();
        next[0]["path"] = json!(new);
        next[0]["step_path"] = json!(new_step);
        let plan = Rename {
            moves: vec![
                (old.clone(), new.clone()),
                (old_step.clone(), new_step.clone()),
            ],
            state: next,
        };
        store(Some(&journal(&progress)), &plan).unwrap();
        // Exact crash boundary: the bundle link exists but its old name still exists.
        std::fs::hard_link(&old, &new).unwrap();
        let recovered = load(Some(&progress)).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].path, new);
        assert_eq!(recovered[0].step_path.as_ref(), Some(&new_step));
        assert_eq!(std::fs::read(&new).unwrap(), bytes);
        assert_eq!(std::fs::read(&new_step).unwrap(), b"STEPDATA");
        assert!(!old.exists());
        assert!(!old_step.exists());
        assert!(!journal(&progress).exists());
        assert_eq!(load(Some(&progress)).unwrap()[0].path, new);
    }

    #[test]
    fn default_host_is_left_out_of_the_file_and_filled_on_read() {
        assert!(is_default_host(&default_host()));
        assert!(!is_default_host(&"acme.onshape.com".to_owned()));
        let dir = tmp_dir("host");
        let mut a = record(&dir.join("a"));
        let mut b = record(&dir.join("b"));
        b.host = "acme.onshape.com".into();
        a.step_path = None;
        let a = serde_json::to_value(&a).unwrap();
        let b = serde_json::to_value(&b).unwrap();
        assert!(a.get("host").is_none());
        assert_eq!(b["host"], "acme.onshape.com");
        // A progress file written before hosts existed has no host.
        let old: HostedRecord = serde_json::from_value(serde_json::json!({
            "document": "d", "element": "e", "microversion": "m", "path": "/x"
        }))
        .unwrap();
        assert_eq!(old.host, "cad.onshape.com");
        assert!(old.step_path.is_none());
    }

    #[test]
    fn push_measures_the_file_and_push_written_trusts_the_caller() {
        let dir = tmp_dir("push");
        let file = dir.join("a.step");
        std::fs::write(&file, b"12345").unwrap();
        let mut state = State::default();
        state.push(record(&file));
        state.push(record(&dir.join("missing.step")));
        let mut other = record(&dir.join("b.step"));
        other.element = "e2".into();
        state.push_written(other, 99);
        assert_eq!(state.len(), 3);
        let json = serde_json::to_value(&state).unwrap();
        assert_eq!(json[0]["file_size"], 5);
        assert!(json[1].get("file_size").is_none());
        assert_eq!(json[2]["file_size"], 99);
        assert_eq!(state.size(&file), Some(5));
    }

    #[test]
    fn files_are_found_by_the_revision_of_their_tab() {
        let dir = tmp_dir("of-tab");
        let paths = ["a.txt", "b.txt"].map(|name| dir.join(name));
        let tab = SavedTab {
            revision: "r".into(),
            name: "notes.txt".into(),
        };
        let mut state = State::default();
        for path in &paths {
            std::fs::write(path, b"abc").unwrap();
            let mut row = record(path);
            row.uploaded = true;
            state.push(row);
        }
        let found = |state: &State| -> Vec<PathBuf> {
            let rows = state.of_tab("cad.onshape.com", "d", "e", "r");
            rows.iter().map(|(row, _)| row.path.clone()).collect()
        };
        assert!(found(&state).is_empty());
        state.note_tab(0, tab.clone());
        state.note_tab(1, tab.clone());
        assert_eq!(found(&state), paths);
        // The same after the list was written and read again.
        let progress = dir.join("progress.json");
        store(Some(&progress), &state).unwrap();
        let mut state = load(Some(&progress)).unwrap();
        assert_eq!(state[1].tab.as_ref(), Some(&tab));
        assert_eq!(found(&state), paths);
        // The places of the records change when one is taken out.
        state.take_out(&HashSet::from([paths[0].clone()]));
        assert_eq!(found(&state), paths[1..]);
        // Another size: not the file that was saved.
        std::fs::write(&paths[1], b"abcd").unwrap();
        assert!(found(&state).is_empty());
        assert!(state.of_tab("cad.onshape.com", "d", "e", "x").is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn store_without_a_path_is_a_no_op_and_with_one_round_trips() {
        store(None, &vec![1, 2, 3]).unwrap();
        let dir = tmp_dir("store");
        let file = dir.join("a.step");
        std::fs::write(&file, b"abc").unwrap();
        let progress = dir.join("progress.json");
        let mut state = State::default();
        state.push(record(&file));
        store(Some(&progress), &state).unwrap();
        let loaded = load(Some(&progress)).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].path, file);
        assert_eq!(loaded.size(&file), Some(3));
        // A folder that does not exist cannot be written.
        let err = store(Some(&dir.join("no/such/progress.json")), &state).unwrap_err();
        assert!(err.starts_with("Could not save the export."), "{err}");
    }

    #[test]
    fn load_handles_missing_unreadable_and_empty_files() {
        assert_eq!(load(None).unwrap().len(), 0);
        let dir = tmp_dir("load-edge");
        assert_eq!(load(Some(&dir.join("none.json"))).unwrap().len(), 0);
        // A folder where the file should be is a read error, not an empty state.
        assert_eq!(
            load(Some(&dir)).err().as_deref(),
            Some("Could not read the saved progress file.")
        );
        for text in ["", "{}", "not json", "[", "null"] {
            let p = dir.join("p.json");
            std::fs::write(&p, text).unwrap();
            assert_eq!(load(Some(&p)).unwrap().len(), 0, "{text:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_progress_is_preserved() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp_dir("permission-edge");
        let path = dir.join("state.json");
        let bytes = b"[]";
        std::fs::write(&path, bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Privileged test runners can still read mode 000; assert refusal where enforced.
        let denied = std::fs::read(&path).is_err();
        let result = load(Some(&path));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        if denied {
            assert!(result.is_err());
        }
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn load_drops_rows_that_do_not_match_the_disk() {
        let dir = tmp_dir("load-rows");
        let good = dir.join("good.step");
        let wrong_size = dir.join("wrong.step");
        let empty = dir.join("empty.step");
        let bad_bundle = dir.join("bad.onshape-bundle");
        let no_size = dir.join("nosize.step");
        for (p, d) in [
            (&good, &b"1234"[..]),
            (&wrong_size, b"1234"),
            (&empty, b""),
            (&bad_bundle, b"not a zip, but long enough to look real"),
            (&no_size, b"123456"),
        ] {
            std::fs::write(p, d).unwrap();
        }
        let row = |p: &Path, size: Option<u64>| {
            let mut v = serde_json::json!({
                "document": "d", "element": "e", "microversion": "m", "path": p
            });
            if let Some(size) = size {
                v["file_size"] = size.into();
            }
            v
        };
        let rows = serde_json::json!([
            row(&good, Some(4)),
            row(&wrong_size, Some(5)),
            row(&empty, Some(0)),
            row(&bad_bundle, None),
            row(&no_size, None),
            row(&dir.join("gone.step"), Some(1)),
            {"document": "d"},
            "text"
        ]);
        let progress = dir.join("progress.json");
        std::fs::write(&progress, rows.to_string()).unwrap();
        let state = load(Some(&progress)).unwrap();
        let kept: Vec<_> = state.iter().map(|r| r.path.clone()).collect();
        assert_eq!(kept, vec![good.clone(), no_size.clone()]);
        assert_eq!(state.size(&no_size), Some(6));
    }

    #[test]
    fn valid_file_checks_kind_size_and_bundle_tail() {
        let dir = tmp_dir("valid");
        let step = dir.join("a.step");
        std::fs::write(&step, b"abc").unwrap();
        assert!(valid_file(&step, None));
        assert!(valid_file(&step, Some(3)));
        assert!(!valid_file(&step, Some(4)));
        assert!(!valid_file(&dir.join("missing.step"), None));
        assert!(!valid_file(&dir, None));
        let empty = dir.join("empty.step");
        std::fs::write(&empty, b"").unwrap();
        assert!(!valid_file(&empty, None));
        let junk = dir.join("junk.onshape-bundle");
        std::fs::write(&junk, vec![7u8; 100]).unwrap();
        assert!(!valid_file(&junk, None));
        let good = bundle_file(&dir, "good.onshape-bundle", &[("manifest.json", b"{}")]);
        assert!(valid_file(&good, None));
        let size = std::fs::metadata(&good).unwrap().len();
        assert!(valid_file(&good, Some(size)));
        assert!(!valid_file(&good, Some(size + 1)));
    }

    #[test]
    fn saved_host_needs_matching_host_ids_and_a_valid_file() {
        let dir = tmp_dir("saved");
        let file = dir.join("a.step");
        std::fs::write(&file, b"abc").unwrap();
        let mut state = State::default();
        state.push(record(&file));
        assert!(saved_host(&state, "cad.onshape.com", "d", "e", "m"));
        assert!(!saved_host(&state, "acme.onshape.com", "d", "e", "m"));
        assert!(!saved_host(&state, "cad.onshape.com", "x", "e", "m"));
        assert!(!saved_host(&state, "cad.onshape.com", "d", "x", "m"));
        assert!(!saved_host(&state, "cad.onshape.com", "d", "e", "x"));
        // A recorded size that no longer matches the file is not a save.
        std::fs::write(&file, b"abcdef").unwrap();
        assert!(!saved_host(&state, "cad.onshape.com", "d", "e", "m"));
        std::fs::remove_file(&file).unwrap();
        assert!(!saved_host(&state, "cad.onshape.com", "d", "e", "m"));
    }

    #[test]
    fn restore_step_branches() {
        let dir = tmp_dir("restore");
        // A record that is itself a STEP file has nothing to restore.
        let mut step_record = record(&dir.join("a.step")).record;
        assert_eq!(
            restore_step(&mut step_record).unwrap(),
            RestoredStep::Unchanged
        );
        assert!(step_record.step_path.is_none());

        // A bundle with the STEP member, and no sidecar yet: written next to the bundle.
        let bundle = bundle_file(
            &dir,
            "one.onshape-bundle",
            &[("partstudios/e/export.step", b"STEPDATA")],
        );
        let mut r = record(&bundle).record;
        let restored = restore_step(&mut r).unwrap();
        let sidecar = dir.join("one.step");
        assert_eq!(restored, RestoredStep::Written(sidecar.clone()));
        assert_eq!(r.step_path.as_deref(), Some(sidecar.as_path()));
        assert_eq!(std::fs::read(&sidecar).unwrap(), b"STEPDATA");

        // Now the sidecar exists and is trusted: no second restore.
        assert_eq!(restore_step(&mut r).unwrap(), RestoredStep::Unchanged);

        // An empty sidecar is replaced from the bundle.
        std::fs::write(&sidecar, b"").unwrap();
        r.step_path = None;
        assert_eq!(
            restore_step(&mut r).unwrap(),
            RestoredStep::Written(sidecar.clone())
        );
        assert_eq!(std::fs::read(&sidecar).unwrap(), b"STEPDATA");

        // A recorded step_path elsewhere is used instead of the default name.
        let custom = dir.join("custom.step");
        r.step_path = Some(custom.clone());
        assert_eq!(
            restore_step(&mut r).unwrap(),
            RestoredStep::Written(custom.clone())
        );
        assert!(custom.is_file());

        // A bundle without the member restores nothing.
        let plain = bundle_file(&dir, "two.onshape-bundle", &[("manifest.json", b"{}")]);
        let mut r = record(&plain).record;
        assert_eq!(restore_step(&mut r).unwrap(), RestoredStep::Unchanged);
        assert!(r.step_path.is_none());
        assert!(!dir.join("two.step").exists());

        // Malformed bytes need a new export, rather than stopping every later run.
        let junk = dir.join("junk.onshape-bundle");
        std::fs::write(&junk, b"junk").unwrap();
        let mut r = record(&junk).record;
        assert_eq!(restore_step(&mut r).unwrap(), RestoredStep::Damaged);
    }

    #[test]
    fn a_size_timeout_keeps_the_completed_file_when_the_disk_answers_again() {
        let dir = tmp_dir("size-timeout");
        let mut opts = Options::new(dir.join("profile"), dir.clone());
        opts.wait_for_allowance = true;
        opts.state_file = Some(dir.join("state.json"));
        let path = dir.join("saved.step");
        std::fs::write(&path, b"completed backup").unwrap();
        let mut state = State::default();
        state.push(record(&path));
        store(opts.state_file.as_deref(), &state).unwrap();
        let cancel = Arc::default();
        let watching = disk::watch(&opts, None, &|_| {}, &cancel).unwrap();
        disk::started();
        let folder = disk::slow::Folder::begin(Duration::from_millis(50));
        folder.hang();
        assert!(disk::size_of(&path, "Could not check the saved file.").is_err());
        assert!(disk::silent());
        disk::slow::end();
        let free = |_: &Path| Ok(1 << 40);
        // After the late answer has finished, looking again normally flushes queued removals.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while disk::silent() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert_eq!(disk::look(&free), Ok(()));
        assert_eq!(std::fs::read(&path).unwrap(), b"completed backup");
        assert!(saved(
            &load(opts.state_file.as_deref()).unwrap(),
            "d",
            "e",
            "m"
        ));
        assert_eq!(
            disk::size_of(&path, "Could not check the saved file.").unwrap(),
            16
        );
        drop(watching);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unreadable_bundle_is_not_damage() {
        let dir = tmp_dir("restore-unreadable");
        let path = dir.join("unreadable.onshape-bundle");
        std::fs::create_dir(&path).unwrap();
        let mut r = record(&path).record;
        assert!(restore_step(&mut r).is_err());
        assert!(r.step_path.is_none());
        assert!(!path.with_extension("step").exists());
        assert!(path.is_dir());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recover_adopts_only_complete_bundles_with_a_manifest() {
        let dir = tmp_dir("recover");
        let good = bundle_file(&dir, "good.onshape-bundle", &[("manifest.json", MANIFEST)]);
        bundle_file(&dir, "no-manifest.onshape-bundle", &[("other", b"x")]);
        bundle_file(&dir, "bad-json.onshape-bundle", &[("manifest.json", b"{")]);
        bundle_file(
            &dir,
            "missing-field.onshape-bundle",
            &[("manifest.json", br#"{"document":{"id":"d"}}"#)],
        );
        bundle_file(&dir, "wrong-ext.zip", &[("manifest.json", MANIFEST)]);
        std::fs::write(dir.join("junk.onshape-bundle"), vec![1u8; 64]).unwrap();
        let mut state = State::default();
        recover(&dir, &mut state);
        assert_eq!(state.len(), 1);
        assert_eq!(state[0].host, "acme.onshape.com");
        assert_eq!(state[0].document, "d1");
        assert_eq!(state[0].element, "e1");
        assert_eq!(state[0].microversion, "m1");
        assert_eq!(state[0].path, good);
        // A second pass does not add the same file again.
        recover(&dir, &mut state);
        assert_eq!(state.len(), 1);
        // Nor does a different file for a revision that is already saved.
        std::fs::copy(&good, dir.join("copy.onshape-bundle")).unwrap();
        recover(&dir, &mut state);
        assert_eq!(state.len(), 1);
        // A folder that cannot be read changes nothing.
        recover(&dir.join("gone"), &mut state);
        assert_eq!(state.len(), 1);
    }

    #[test]
    fn recover_and_lookup_counts_for_two_thousand_bundles() {
        let dir = tmp_dir("recover-scale");
        for i in 0..2000 {
            let manifest =
                format!(r#"{{"document":{{"id":"d{i}","microversion":"m"}},"root_element":"e"}}"#);
            bundle_file(
                &dir,
                &format!("{i}.onshape-bundle"),
                &[("manifest.json", manifest.as_bytes())],
            );
        }
        let mut state = State::default();
        bundle::BUNDLE_OPENS.with(|count| count.set(0));
        COMPARISONS.with(|count| count.set(0));
        recover(&dir, &mut state);
        assert_eq!(state.len(), 2000);
        bundle::BUNDLE_OPENS.with(|count| assert_eq!(count.get(), 4000));
        COMPARISONS.with(|count| assert_eq!(count.get(), 0));
        let progress = dir.join("progress.json");
        store(Some(&progress), &state).unwrap();
        let mut state = load(Some(&progress)).unwrap();
        bundle::BUNDLE_OPENS.with(|count| count.set(0));
        recover(&dir, &mut state);
        bundle::BUNDLE_OPENS.with(|count| assert_eq!(count.get(), 0));
        for i in 0..2000 {
            assert!(saved_host(
                &state,
                "cad.onshape.com",
                &format!("d{i}"),
                "e",
                "m"
            ));
        }
        COMPARISONS.with(|count| assert_eq!(count.get(), 2000));
        // Known paths still undergo validation at load and lookup. A changed size
        // or a damaged tail of the same size must never count as saved.
        let changed = dir.join("0.onshape-bundle");
        std::fs::write(&changed, b"changed").unwrap();
        let damaged = dir.join("1.onshape-bundle");
        let mut bytes = std::fs::read(&damaged).unwrap();
        let end = bytes.len() - 22;
        bytes[end] = 0;
        std::fs::write(&damaged, bytes).unwrap();
        assert!(!saved_host(&state, "cad.onshape.com", "d0", "e", "m"));
        assert!(!saved_host(&state, "cad.onshape.com", "d1", "e", "m"));
        let mut state = load(Some(&progress)).unwrap();
        assert_eq!(state.len(), 1998);
        bundle::BUNDLE_OPENS.with(|count| count.set(0));
        recover(&dir, &mut state);
        bundle::BUNDLE_OPENS.with(|count| assert_eq!(count.get(), 2));
        assert_eq!(state.len(), 1998);
    }

    #[test]
    fn recover_defaults_the_host_for_old_manifests() {
        let dir = tmp_dir("recover-host");
        bundle_file(
            &dir,
            "a.onshape-bundle",
            &[(
                "manifest.json",
                br#"{"document":{"id":"d","microversion":"m"},"root_element":"e"}"#,
            )],
        );
        let mut state = State::default();
        recover(&dir, &mut state);
        assert_eq!(state.len(), 1);
        assert_eq!(state[0].host, "cad.onshape.com");
    }
}

#[cfg(test)]
mod rename_tests {
    use super::*;

    #[test]
    fn rename_pair_clash_and_interrupted_move() {
        let dir = crate::test_support::tmp_dir("rename-pair");
        let progress = dir.join("state");
        let old = dir.join("old.onshape-bundle");
        std::fs::write(
            &old,
            bundle::zip(&[("manifest.json".to_owned(), b"{}".to_vec())]),
        )
        .unwrap();
        let payload = std::fs::read(&old).unwrap();
        let mut state = State::default();
        state.push(HostedRecord {
            host: "cad.onshape.com".into(),
            record: Record {
                document: "d".into(),
                element: "e".into(),
                microversion: "m".into(),
                path: old.clone(),
                step_path: None,
                uploaded: false,
                workspace: None,
                tab: None,
                end_mark: None,
                end_checked: false,
                finish_checked: false,
            },
        });
        store(Some(&progress), &state).unwrap();
        // Existing names reserve both extensions with the usual portable rules.
        std::fs::write(dir.join("new.step"), b"keep").unwrap();
        assert!(rename_saved(
            &mut state,
            Some(&progress),
            "cad.onshape.com",
            "d",
            "e",
            "m",
            "new"
        )
        .unwrap());
        assert_eq!(state[0].path, dir.join("new (2).onshape-bundle"));
        assert_eq!(std::fs::read(dir.join("new.step")).unwrap(), b"keep");
        assert!(!old.exists());
        assert!(!rename_saved(
            &mut state,
            Some(&progress),
            "cad.onshape.com",
            "d",
            "e",
            "m",
            "new"
        )
        .unwrap());
        // A new revision must go through the normal export branch.
        assert!(!saved_host(&state, "cad.onshape.com", "d", "e", "next"));
        let old = state[0].path.clone();
        let new = dir.join("final.onshape-bundle");
        let mut next = serde_json::to_value(&state).unwrap();
        next[0]["path"] = json!(new);
        let plan = Rename {
            moves: vec![(old.clone(), new.clone())],
            state: next,
        };
        store(Some(&journal(&progress)), &plan).unwrap();
        std::fs::hard_link(&old, &new).unwrap();
        // Resume after the destination was created but before the source was removed.
        let recovered = load(Some(&progress)).unwrap();
        assert_eq!(recovered[0].path, new);
        assert!(!old.exists());
        assert_eq!(std::fs::read(&recovered[0].path).unwrap(), payload);
    }

    #[test]
    fn every_rename_crash_boundary_finishes_without_losing_a_file() {
        // Check before the plan, after every file operation, and after the state write.
        for boundary in 0..8 {
            let dir = crate::test_support::tmp_dir("rename-boundary");
            let progress = dir.join("state");
            let old = dir.join("old.onshape-bundle");
            let new = dir.join("new.onshape-bundle");
            let old_step = old.with_extension("step");
            let new_step = new.with_extension("step");
            let bytes = bundle::zip(&[("manifest.json".into(), b"{}".to_vec())]);
            std::fs::write(&old, &bytes).unwrap();
            std::fs::write(&old_step, b"STEPDATA").unwrap();
            let mut state = State::default();
            state.push(HostedRecord {
                host: "cad.onshape.com".into(),
                record: Record {
                    document: "d".into(),
                    element: "e".into(),
                    microversion: "m".into(),
                    path: old.clone(),
                    step_path: Some(old_step.clone()),
                    uploaded: false,
                    workspace: None,
                    tab: None,
                    end_mark: None,
                    end_checked: false,
                    finish_checked: false,
                },
            });
            store(Some(&progress), &state).unwrap();
            let mut next = serde_json::to_value(&state).unwrap();
            next[0]["path"] = json!(new);
            next[0]["step_path"] = json!(new_step);
            let plan = Rename {
                moves: vec![
                    (old.clone(), new.clone()),
                    (old_step.clone(), new_step.clone()),
                ],
                state: next,
            };
            if boundary >= 1 {
                store_now(&journal(&progress), &plan).unwrap();
            }
            if boundary >= 2 {
                std::fs::hard_link(&old, &new).unwrap();
            }
            if boundary >= 3 {
                std::fs::remove_file(&old).unwrap();
            }
            if boundary >= 4 {
                std::fs::hard_link(&old_step, &new_step).unwrap();
            }
            if boundary >= 5 {
                std::fs::remove_file(&old_step).unwrap();
            }
            if boundary >= 6 {
                store_now(&progress, &plan.state).unwrap();
            }
            if boundary >= 7 {
                std::fs::remove_file(journal(&progress)).unwrap();
            }
            let recovered = load(Some(&progress)).unwrap();
            assert_eq!(recovered.len(), 1, "boundary {boundary}");
            let (bundle, step) = if boundary == 0 {
                (&old, &old_step)
            } else {
                (&new, &new_step)
            };
            assert_eq!(&recovered[0].path, bundle);
            assert_eq!(recovered[0].step_path.as_ref(), Some(step));
            assert_eq!(std::fs::read(bundle).unwrap(), bytes);
            assert_eq!(std::fs::read(step).unwrap(), b"STEPDATA");
            assert!(!journal(&progress).exists());
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
            assert_eq!(load(Some(&progress)).unwrap().len(), 1);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn interrupted_rename_clash_keeps_both_files_for_retry() {
        let dir = crate::test_support::tmp_dir("rename-clash");
        let progress = dir.join("state");
        let old = dir.join("old.step");
        let new = dir.join("new.step");
        std::fs::write(&old, b"saved").unwrap();
        std::fs::write(&new, b"other").unwrap();
        let plan = Rename {
            moves: vec![(old.clone(), new.clone())],
            state: json!([]),
        };
        store(Some(&journal(&progress)), &plan).unwrap();
        assert!(load(Some(&progress)).is_err());
        assert_eq!(std::fs::read(old).unwrap(), b"saved");
        assert_eq!(std::fs::read(new).unwrap(), b"other");
        assert!(journal(&progress).exists());
    }
}
