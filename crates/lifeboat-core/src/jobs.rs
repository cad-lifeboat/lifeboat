//! Onshape export jobs from other programs on this computer (docs/job-protocol.md).
//!
//! Same layout and rules as the Fusion add-in's job protocol, in Lifeboat's own folders so the
//! two never take each other's jobs:
//!
//! ```text
//! ~/.cad-export/agents/lifeboat-onshape.json     Lifeboat announces itself (heartbeat, busy)
//! ~/.cad-export/onshape-jobs/<id>.json           a job (written by the other program)
//! ~/.cad-export/onshape-jobs/<id>.status.json    its state and progress (written by Lifeboat)
//! ~/.cad-export/onshape-jobs/<id>.cancel         a request to cancel it (the other program)
//! ```

use serde::Serialize;
use serde_json::{json, Map, Value};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const PROTOCOL: u32 = 1;
pub const AGENT_ID: &str = "lifeboat-onshape";
pub const JOBS_FOLDER: &str = "onshape-jobs";
pub const FEATURES: &[&str] = &[
    "export",
    "documents",
    "step",
    "cancel",
    "canceled",
    "paused_until",
    "saved",
    "pace",
    "limit",
    "drawings",
];
const MAX_DOCUMENTS: usize = 500;

// Bound both queue scanning and execution, including ignored extension fields.
pub(crate) const MAX_JOB_BYTES: usize = 1024 * 1024;

/// The first MAX_JOB_BYTES + 1 bytes of a regular file, never following a link: a longer result
/// means that the file is over the limit.
pub(crate) fn read_regular(path: &Path) -> std::io::Result<Vec<u8>> {
    retry_shared_read(
        || read_regular_once(path),
        || {
            std::thread::sleep(Duration::from_millis(100));
        },
    )
}

/// Windows refuses to open a file that another program is writing: access denied (5), sharing
/// violation (32), or lock violation (33).
fn in_use(error: &std::io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

// At most 300 ms of waiting, and no extra work on successful reads.
fn retry_shared_read<T>(
    mut read: impl FnMut() -> std::io::Result<T>,
    mut wait: impl FnMut(),
) -> std::io::Result<T> {
    for attempt in 0..=3 {
        match read() {
            Err(e) if in_use(&e) && attempt < 3 => wait(),
            result => return result,
        }
    }
    unreachable!()
}

fn read_regular_once(path: &Path) -> std::io::Result<Vec<u8>> {
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err(std::io::Error::other("Not a regular file"));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // Open the reparse point itself.
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.file_type().is_file() || metadata.file_type().is_symlink() {
        return Err(std::io::Error::other("Not a regular file"));
    }
    let mut bytes = Vec::new();
    file.take((MAX_JOB_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(crate) fn read_job(path: &Path) -> Result<Value, String> {
    let bytes = read_regular(path)
        .map_err(|_| "The job file must be a readable regular file, not a link.".to_string())?;
    parse_job_bytes(&bytes)
}

fn read_submission_with(
    mut read: impl FnMut() -> std::io::Result<Vec<u8>>,
    mut wait: impl FnMut(),
) -> Result<Value, String> {
    for attempt in 0..=3 {
        let bytes = read()
            .map_err(|_| "The job file must be a readable regular file, not a link.".to_string())?;
        let result = parse_job_bytes(&bytes);
        // Only unexpected EOF suggests a requester is still writing.
        if result
            .as_ref()
            .is_err_and(|e| e == "The job file is incomplete.")
            && attempt < 3
        {
            wait();
            continue;
        }
        return result;
    }
    unreachable!()
}

fn parse_job_bytes(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > MAX_JOB_BYTES {
        return Err("The job file exceeds the 1 MiB limit.".into());
    }
    // Value normally keeps the last duplicate key. Reject ambiguity instead, at every depth.
    // Windows PowerShell 5 writes UTF-8 with a byte-order mark: accept it.
    let json = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let mut deserializer = serde_json::Deserializer::from_slice(json);
    let value =
        <UniqueValue as serde::Deserialize>::deserialize(&mut deserializer).map_err(|e| {
            if e.is_eof() {
                "The job file is incomplete.".to_string()
            } else {
                "The job file must be valid UTF-8 JSON without duplicate keys.".to_string()
            }
        })?;
    deserializer
        .end()
        .map_err(|_| "The job file has data after the JSON value.".to_string())?;
    Ok(value.0)
}

struct UniqueValue(Value);

impl<'de> serde::Deserialize<'de> for UniqueValue {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = UniqueValue;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("JSON without duplicate keys")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<UniqueValue, A::Error> {
                let mut object = Map::new();
                while let Some((key, value)) = map.next_entry::<String, UniqueValue>()? {
                    if object.insert(key, value.0).is_some() {
                        return Err(serde::de::Error::custom("Duplicate key"));
                    }
                }
                Ok(UniqueValue(Value::Object(object)))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<UniqueValue, A::Error> {
                let mut values = Vec::new();
                while let Some(value) = seq.next_element::<UniqueValue>()? {
                    values.push(value.0);
                }
                Ok(UniqueValue(Value::Array(values)))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<UniqueValue, E> {
                Ok(UniqueValue(json!(v)))
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<UniqueValue, E> {
                Ok(UniqueValue(json!(v)))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<UniqueValue, E> {
                Ok(UniqueValue(json!(v)))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<UniqueValue, E> {
                Ok(UniqueValue(json!(v)))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<UniqueValue, E> {
                Ok(UniqueValue(json!(v)))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<UniqueValue, E> {
                Ok(UniqueValue(Value::Null))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

fn safe_output(path: &Path) -> bool {
    // The requester runs as the same person, so the system's own permissions guard system
    // folders. What is refused here is what cannot mean a real folder: a relative path, a
    // `..` step that walks out of the folder it names, a NUL, or the root itself. Network
    // folders and folders reached through links (a NAS, /home on some systems) are allowed.
    !path.to_string_lossy().contains('\0')
        && path.is_absolute()
        && path.parent().is_some()
        && !path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
}

pub fn root(home: &Path) -> PathBuf {
    home.join(".cad-export")
}

pub fn jobs_dir(home: &Path) -> PathBuf {
    root(home).join(JOBS_FOLDER)
}

pub fn agent_file(home: &Path) -> PathBuf {
    root(home).join("agents").join(format!("{AGENT_ID}.json"))
}

fn ensure_dir(path: &Path) -> std::io::Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn tmp_beside(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    path.with_file_name(format!(".{name}.{}-{n}-{nanos}.tmp", std::process::id()))
}

/// Write the whole file to a dot-named temporary beside it, then rename it into place.
pub fn write_atomic(path: &Path, value: &Value) -> std::io::Result<()> {
    let tmp = tmp_beside(path);
    {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(
            serde_json::to_string_pretty(value)
                .unwrap_or_default()
                .as_bytes(),
        )?;
        file.write_all(b"\n")?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Create `path` with `value` only if it does not exist (the claim). False when it exists.
fn create_exclusive(path: &Path, value: &Value) -> std::io::Result<bool> {
    let tmp = tmp_beside(path);
    {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(
            serde_json::to_string_pretty(value)
                .unwrap_or_default()
                .as_bytes(),
        )?;
        file.write_all(b"\n")?;
        file.sync_all()?;
    }
    let result = match fs::hard_link(&tmp, path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(_) => {
            // No hard links on this drive: an exclusive create, then the content.
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
            {
                Ok(mut file) => {
                    file.write_all(&fs::read(&tmp)?)?;
                    Ok(true)
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
                Err(e) => Err(e),
            }
        }
    };
    let _ = fs::remove_file(&tmp);
    result
}

pub fn now_iso() -> String {
    iso(SystemTime::now())
}

pub fn iso(time: SystemTime) -> String {
    let d = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs() as i64;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}+00:00",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        d.subsec_millis()
    )
}

// ---------------------------------------------------------------------------------------------
// The job file

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Job {
    pub id: String,
    pub requested: String,
    pub requester: String,
    pub output_dir: PathBuf,
    pub documents: Vec<String>,
    pub step: bool,
    /// Also save drawings as PDF: the job's `"drawings": true`. Off unless asked for, so a
    /// requester that does not know the field gets the same files and requests as before.
    pub drawings: bool,
    /// Slower pace (a longer wait between requests to Onshape): the job's `"pace": "slow"`.
    pub slow: bool,
}

impl Job {
    pub fn request(&self) -> Request {
        Request {
            documents: self.documents.clone(),
            output_dir: self.output_dir.clone(),
            step: self.step,
            drawings: self.drawings,
            drawing_dwg: false,
            drawing_dxf: false,
            configurations: false,
            shape_parasolid: false,
            slow: self.slow,
            wait_for_allowance: false,
            all_documents: false,
            all_workspaces: false,
            skip_documents: Vec::new(),
            newest_first: false,
            folders: None,
            company_documents: false,
            linked_documents: false,
            address: None,
            versions: None,
        }
    }
}

pub fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !id.ends_with(".status")
        && !id.ends_with(".cancel")
}

/// An Onshape link as the address bar shows it with a document open, checked by the export
/// library itself (cad.onshape.com or a company's <name>.onshape.com; w, v, or m; optional tab).
pub fn valid_document_link(link: &str) -> bool {
    onshape_export::parse_link(link).is_some()
}

/// Read and check a job. Err(message) names what is wrong, for the status file.
pub fn parse_job(id: &str, value: &Value) -> Result<Job, String> {
    let Some(object) = value.as_object() else {
        return Err("The job is not a JSON object.".into());
    };
    for key in object.keys() {
        if !key.starts_with("x-")
            && ![
                "protocol",
                "id",
                "requested",
                "requester",
                "action",
                "output_dir",
                "documents",
                "step",
                "drawings",
                "pace",
            ]
            .contains(&key.as_str())
        {
            return Err(format!("Unknown field \"{key}\"."));
        }
    }
    let text = |key: &str| object.get(key).and_then(Value::as_str);
    if object.get("id").and_then(Value::as_str) != Some(id) {
        return Err("\"id\" must equal the file name without .json.".into());
    }
    let requested = text("requested")
        .ok_or("\"requested\" is missing.")?
        .to_owned();
    if value.to_string().len() > MAX_JOB_BYTES {
        return Err("The job contains too much text.".into());
    }
    let requester = match object.get("requester") {
        None => String::new(),
        Some(Value::String(s)) if s.chars().count() <= 200 => s.clone(),
        Some(_) => return Err("\"requester\" must be text of at most 200 characters.".into()),
    };
    match object.get("action") {
        None => {}
        Some(Value::String(s)) if s == "export" => {}
        Some(_) => return Err("\"action\" must be \"export\".".into()),
    }
    let output_dir = PathBuf::from(text("output_dir").ok_or("\"output_dir\" is missing.")?);
    if !safe_output(&output_dir) {
        return Err("\"output_dir\" must be an absolute folder path without \"..\" steps.".into());
    }
    let documents: Vec<String> = match object.get("documents") {
        Some(Value::Array(items)) if !items.is_empty() && items.len() <= MAX_DOCUMENTS => items
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| "\"documents\" must hold links (text).".to_string())
            })
            .collect::<Result<_, _>>()?,
        _ => {
            return Err(format!(
                "\"documents\" must be a list of 1 to {MAX_DOCUMENTS} Onshape links."
            ))
        }
    };
    if let Some(bad) = documents.iter().position(|link| !valid_document_link(link)) {
        return Err(format!(
            "Document {} is not an Onshape document link.",
            bad + 1
        ));
    }
    let step = match object.get("step") {
        None => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("\"step\" must be true or false.".into()),
    };
    let drawings = match object.get("drawings") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("\"drawings\" must be true or false.".into()),
    };
    let slow = match object.get("pace") {
        None => false,
        Some(Value::String(s)) if s == "normal" => false,
        Some(Value::String(s)) if s == "slow" => true,
        Some(_) => return Err("\"pace\" must be \"normal\" or \"slow\".".into()),
    };
    Ok(Job {
        id: id.to_owned(),
        requested,
        requester,
        output_dir,
        documents,
        step,
        drawings,
        slow,
    })
}

/// Unclaimed jobs, oldest first (by `requested`, then file time, then id).
pub fn pending(home: &Path) -> Vec<(String, PathBuf)> {
    let dir = jobs_dir(home);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut found: Vec<(String, SystemTime, String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name.ends_with(".tmp") || name.ends_with(".status.json") {
            continue;
        }
        let Some(id) = name.strip_suffix(".json") else {
            continue;
        };
        if dir.join(format!("{id}.status.json")).exists() {
            continue;
        }
        let path = entry.path();
        let requested = read_job(&path)
            .ok()
            .and_then(|v| {
                v.get("requested")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        let modified = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(UNIX_EPOCH);
        found.push((requested, modified, id.to_owned(), path));
    }
    found.sort();
    found
        .into_iter()
        .map(|(_, _, id, path)| (id, path))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The status file

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Queued,
    Running,
    Paused,
    Done,
    Failed,
    Canceled,
}

impl State {
    pub fn is_final(self) -> bool {
        matches!(self, State::Done | State::Failed | State::Canceled)
    }
}

/// One job's status, written atomically on every change.
pub struct Status {
    path: PathBuf,
    value: Map<String, Value>,
}

impl Status {
    fn new(dir: &Path, id: &str) -> Status {
        let mut value = Map::new();
        value.insert("protocol".into(), json!(PROTOCOL));
        value.insert("id".into(), json!(id));
        value.insert("agent".into(), json!(AGENT_ID));
        value.insert("state".into(), json!(State::Queued));
        value.insert("reason".into(), Value::Null);
        value.insert("message".into(), json!("Waiting to start."));
        value.insert("updated".into(), json!(now_iso()));
        value.insert("started".into(), Value::Null);
        value.insert("finished".into(), Value::Null);
        value.insert("progress".into(), json!({"done": 0, "total": null}));
        value.insert("paused_until".into(), Value::Null);
        value.insert("resume_at".into(), Value::Null);
        value.insert("saved".into(), json!([]));
        Status {
            path: dir.join(format!("{id}.status.json")),
            value,
        }
    }

    pub fn value(&self) -> Value {
        Value::Object(self.value.clone())
    }

    fn set(&mut self, key: &str, value: Value) {
        self.value.insert(key.into(), value);
    }

    pub fn state(&self) -> State {
        match self.value.get("state").and_then(Value::as_str) {
            Some("running") => State::Running,
            Some("paused") => State::Paused,
            Some("done") => State::Done,
            Some("failed") => State::Failed,
            Some("canceled") => State::Canceled,
            _ => State::Queued,
        }
    }

    fn write(&mut self) {
        self.set("updated", json!(now_iso()));
        if let Some(parent) = self.path.parent() {
            if ensure_dir(parent).is_err() {
                return;
            }
        }
        let _ = write_atomic(&self.path, &self.value());
    }

    /// Apply one event from the exporter and write the file.
    pub fn apply(&mut self, event: &Value) {
        let kind = event.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "step" => {
                if let Some(text) = event
                    .get("text")
                    .or_else(|| event.get("message"))
                    .and_then(Value::as_str)
                {
                    self.set("message", json!(text));
                }
            }
            "progress" => {
                let done = event
                    .get("n")
                    .or_else(|| event.get("done"))
                    .cloned()
                    .unwrap_or(json!(0));
                // The exporter sends 0 while it does not know the number of items.
                let total = event
                    .get("total")
                    .filter(|total| **total != 0)
                    .cloned()
                    .unwrap_or(Value::Null);
                self.set("progress", json!({"done": done, "total": total}));
                if self.state() == State::Paused {
                    self.set("state", json!(State::Running));
                    self.set("paused_until", Value::Null);
                }
            }
            "paused" => {
                let until = event.get("until").cloned().unwrap_or(Value::Null);
                self.set("state", json!(State::Paused));
                self.set("paused_until", until.clone());
                self.set(
                    "message",
                    json!("Onshape asked to slow down; carrying on by itself later."),
                );
            }
            "resumed" => {
                self.set("state", json!(State::Running));
                self.set("paused_until", Value::Null);
            }
            "saved" => {
                if let Some(path) = event.get("path").cloned() {
                    if let Some(Value::Array(saved)) = self.value.get_mut("saved") {
                        saved.push(path);
                    }
                }
            }
            "no_step" => {
                if let Some(name) = event.get("part_studio").and_then(Value::as_str) {
                    self.set(
                        "message",
                        json!(format!("{name} has only sketches, so it has no STEP file.")),
                    );
                }
            }
            "sign_in_needed" => {
                self.set(
                    "message",
                    json!("Sign in to Onshape in the browser window CAD Lifeboat opened."),
                );
            }
            "error" => {
                if let Some(text) = event
                    .get("plain")
                    .or_else(|| event.get("message"))
                    .and_then(Value::as_str)
                {
                    self.set("message", json!(text));
                }
            }
            _ => return,
        }
        self.write();
    }

    /// The export stopped because Onshape's allowance (or a long wait) ran out: a failed job
    /// with reason "limit", the plain message, and `resume_at` when Onshape said when.
    fn finish_limit(&mut self, plain: &str) {
        let resume_at = limit_resume_at(plain);
        self.set(
            "resume_at",
            resume_at.map(|t| json!(t)).unwrap_or(Value::Null),
        );
        self.finish(State::Failed, Some("limit"), plain);
    }

    pub fn finish(&mut self, state: State, reason: Option<&str>, message: &str) {
        self.set("state", json!(state));
        self.set("reason", reason.map(|r| json!(r)).unwrap_or(Value::Null));
        self.set("message", json!(message));
        self.set("paused_until", Value::Null);
        self.set("finished", json!(now_iso()));
        self.write();
    }
}

/// The time after "until " in an allowance message, when it is a real UTC time.
fn limit_resume_at(message: &str) -> Option<String> {
    let (_, rest) = message.split_once("until ")?;
    let word = rest
        .split_whitespace()
        .next()?
        .trim_end_matches(['.', ',', ')', ';']);
    crate::fusion::parse_utc(word).map(|_| word.to_owned())
}

// ---------------------------------------------------------------------------------------------
// The agent file

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    /// An export started from Lifeboat's own window.
    Window,
    Job,
}

pub struct Agent {
    home: PathBuf,
    version: String,
    started: String,
    pub busy: Mutex<Option<(Busy, Option<String>)>>,
    ownership: Mutex<Option<fs::File>>,
    running: Mutex<()>,
}

impl Agent {
    pub fn new(home: &Path, version: &str) -> Agent {
        Agent {
            home: home.to_path_buf(),
            version: version.into(),
            started: now_iso(),
            busy: Mutex::new(None),
            ownership: Mutex::new(None),
            running: Mutex::new(()),
        }
    }

    pub fn write(&self) -> std::io::Result<()> {
        ensure_dir(&root(&self.home))?;
        ensure_dir(&root(&self.home).join("agents"))?;
        ensure_dir(&jobs_dir(&self.home))?;
        let mut ownership = self.ownership.lock().unwrap();
        if ownership.is_none() {
            // Keep this inode: removing a lock file could let two owners lock different files.
            let file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(
                    root(&self.home)
                        .join("agents")
                        .join(".lifeboat-onshape.lock"),
                )?;
            file.try_lock().map_err(std::io::Error::other)?;
            *ownership = Some(file);
            self.interrupt_abandoned();
        }
        let busy = self.busy.lock().unwrap().clone();
        let job = busy.as_ref().and_then(|(_, id)| id.clone());
        let value = json!({
            "protocol": PROTOCOL,
            "protocols": [PROTOCOL],
            "agent": AGENT_ID,
            "exporter": AGENT_ID,
            "version": self.version,
            "pid": std::process::id(),
            "started": self.started,
            "updated": now_iso(),
            "busy": match busy { Some((Busy::Window, _)) => json!("window"), Some((Busy::Job, _)) => json!("job"), None => Value::Null },
            "job": job,
            "jobs_dir": jobs_dir(&self.home).display().to_string(),
            "features": FEATURES,
        });
        write_atomic(&agent_file(&self.home), &value)
    }

    fn interrupt_abandoned(&self) {
        let dir = jobs_dir(&self.home);
        let Ok(entries) = fs::read_dir(&dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".status.json") else {
                continue;
            };
            if !valid_id(id) {
                continue;
            }
            let Some(Value::Object(value)) = read_job(&entry.path()).ok() else {
                continue;
            };
            if !matches!(
                value.get("state").and_then(Value::as_str),
                Some("queued" | "running" | "paused")
            ) {
                continue;
            }
            let mut status = Status {
                path: entry.path(),
                value,
            };
            status.finish(
                State::Failed,
                Some("interrupted"),
                "CAD Lifeboat stopped before the export finished. The files saved so far are kept.",
            );
        }
    }

    pub fn remove(&self) {
        let mut ownership = self.ownership.lock().unwrap();
        if ownership.is_some() {
            let _ = fs::remove_file(agent_file(&self.home));
            *ownership = None;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Running jobs

/// Runs one Onshape export. An error that starts with `onshape_export::LIMIT_REACHED` means the
/// export halted for Onshape's allowance or a long wait: the job ends with reason "limit". Events are JSON objects with a "type" (step, progress, paused,
/// resumed, saved, sign_in_needed, error, finished); the exporter stops soon after `cancel`.
pub trait Exporter: Send + Sync {
    fn export(
        &self,
        request: &Request,
        events: &dyn Fn(Value),
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String>;
}

/// What to export: the same for a job and for an export from Lifeboat's own window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Request {
    pub documents: Vec<String>,
    pub output_dir: PathBuf,
    /// Also write <name>.step beside each <name>.onshape-bundle (taken from the bundle).
    pub step: bool,
    /// Also save drawings as PDF (several requests each).
    pub drawings: bool,
    /// With `drawings`: also each drawing as DWG, and as DXF. Only the window asks for these.
    pub drawing_dwg: bool,
    pub drawing_dxf: bool,
    /// Also one STEP file for each configuration. Only the window asks for this.
    pub configurations: bool,
    /// With `step`: also each Part Studio and assembly as Parasolid. Only the window asks for this.
    pub shape_parasolid: bool,
    /// Wait longer between requests to Onshape (6 s instead of 2 s).
    pub slow: bool,
    pub wait_for_allowance: bool,
    /// Every document the signed-in account owns, instead of `documents`. Only the window asks
    /// for this: a job always names its documents.
    pub all_documents: bool,
    /// Also the workspaces beside the default one of each document. Only with `all_documents`: a
    /// link names its workspace.
    pub all_workspaces: bool,
    /// Ids of documents the person left unchecked. Only with `all_documents`.
    pub skip_documents: Vec<String>,
    /// The most recently changed documents first. Only with `all_documents`.
    pub newest_first: bool,
    /// Sort the files into folders. None: what is stored for the output folder, or else folders
    /// for a new one. A job makes no choice.
    pub folders: Option<bool>,
    /// Also the documents a company or school owns. Only with `all_documents`.
    pub company_documents: bool,
    /// Also the tabs of other documents that the saved designs use. Only with `all_documents`.
    pub linked_documents: bool,
    /// The Onshape address of the list, when it is not cad.onshape.com. Only with `all_documents`.
    pub address: Option<String>,
    /// Named versions to save too: a number for the newest ones, or "all". Only the window asks
    /// for this.
    pub versions: Option<String>,
}

/// What a finished job wrote: Part Studios, then assemblies, drawings, and uploaded files. A STEP
/// file beside its bundle is the same Part Studio.
fn saved_sentence(saved: Option<&Value>) -> String {
    let paths: Vec<&Path> = saved
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(Path::new)
        .collect();
    let is = |path: &Path, wanted: &str| path.extension().is_some_and(|e| e == wanted);
    let bundles: std::collections::HashSet<&Path> = paths
        .iter()
        .copied()
        .filter(|path| is(path, "onshape-bundle"))
        .collect();
    let others = paths
        .iter()
        .filter(|path| {
            !is(path, "onshape-bundle")
                && !(is(path, "step")
                    && bundles.contains(path.with_extension("onshape-bundle").as_path()))
        })
        .count();
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    let n = bundles.len();
    let studios = format!("Saved {n} Part Studio{}", plural(n));
    if others == 0 {
        format!("{studios}.")
    } else {
        format!("{studios} and {others} other file{}.", plural(others))
    }
}

/// " Not saved: 2 drawing tabs." from a `finished` event, or empty when nothing was left out.
fn not_saved_sentence(event: &Value) -> String {
    let counts: std::collections::BTreeMap<String, usize> =
        serde_json::from_value(event["not_saved"].clone()).unwrap_or_default();
    if counts.is_empty() {
        String::new()
    } else {
        format!(" Not saved: {}.", onshape_export::not_saved_text(&counts))
    }
}

/// Claim the oldest pending job and run it. Returns the finished status, or None when there was
/// nothing to do (or someone else claimed it first).
pub fn run_next(
    home: &Path,
    agent: &Agent,
    exporter: &dyn Exporter,
    notify: &dyn Fn(&Job, &Value),
) -> Option<Value> {
    let _running = agent.running.try_lock().ok()?;
    agent.write().ok()?;
    let (id, path) = pending(home).into_iter().next()?;
    let dir = jobs_dir(home);
    if !valid_id(&id) {
        // Not a name a job can have: answer it so it is not picked up again.
        let mut status = Status::new(&dir, &id);
        if create_exclusive(&status.path, &status.value()).ok()? {
            status.finish(State::Failed, Some("invalid_job"), "The job's file name is not a valid job id. Ask the app that sent it to create a new export job.");
        }
        return Some(status.value());
    }
    let mut status = Status::new(&dir, &id);
    if !create_exclusive(&status.path, &status.value()).unwrap_or(false) {
        return None;
    }
    let parsed = read_submission_with(
        || read_regular(&path),
        || {
            std::thread::sleep(Duration::from_millis(100));
        },
    );
    let job = match parsed {
        Ok(value) => {
            if !value.is_object() {
                status.finish(
                    State::Failed,
                    Some("invalid_job"),
                    "The job is not a JSON object.",
                );
                return Some(status.value());
            }
            let protocol = value.get("protocol");
            if !protocol.is_some_and(|p| p.is_i64() || p.is_u64()) {
                status.finish(
                    State::Failed,
                    Some("invalid_job"),
                    "\"protocol\" must be an integer.",
                );
                return Some(status.value());
            }
            if protocol.and_then(Value::as_u64) != Some(PROTOCOL as u64) {
                status.finish(
                    State::Failed,
                    Some("unsupported_protocol"),
                    "This version of CAD Lifeboat speaks job protocol 1.",
                );
                return Some(status.value());
            }
            match parse_job(&id, &value) {
                Ok(job) => job,
                Err(message) => {
                    status.finish(State::Failed, Some("invalid_job"), &message);
                    return Some(status.value());
                }
            }
        }
        Err(message) => {
            status.finish(State::Failed, Some("invalid_job"), &message);
            return Some(status.value());
        }
    };
    let cancel_file = dir.join(format!("{id}.cancel"));
    if cancel_file.exists() {
        status.finish(
            State::Canceled,
            Some("canceled"),
            "Canceled. The documents saved so far are kept.",
        );
        return Some(status.value());
    }
    if !safe_output(&job.output_dir) || fs::create_dir_all(&job.output_dir).is_err() {
        status.finish(
            State::Failed,
            Some("output_unwritable"),
            "CAD Lifeboat cannot create or write the output folder. Choose a folder you can write to and submit the export again.",
        );
        return Some(status.value());
    }

    *agent.busy.lock().unwrap() = Some((Busy::Job, Some(id.clone())));
    let _ = agent.write();
    status.set("state", json!(State::Running));
    status.set("started", json!(now_iso()));
    status.set("message", json!("Exporting."));
    status.write();
    notify(&job, &status.value());

    // Notification can let the requester cancel before the exporter starts.
    let cancel = Arc::new(AtomicBool::new(cancel_file.exists()));
    let status = Mutex::new(status);
    let not_saved = Mutex::new(String::new());
    let result = {
        let events = |event: Value| {
            if cancel_file.exists() {
                cancel.store(true, Ordering::SeqCst);
            }
            if event["type"] == "finished" {
                *not_saved.lock().unwrap() = not_saved_sentence(&event);
            }
            let mut status = status.lock().unwrap();
            status.apply(&event);
            notify(&job, &status.value());
        };
        // A watcher notices a cancel file while the exporter is quiet (waiting out a pause).
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    if cancel_file.exists() {
                        cancel.store(true, Ordering::SeqCst);
                    }
                    let _ = agent.write();
                    status.lock().unwrap().write();
                    std::thread::sleep(Duration::from_millis(500));
                }
            });
            let result = if cancel.load(Ordering::SeqCst) || cancel_file.exists() {
                cancel.store(true, Ordering::SeqCst);
                Err("Canceled before starting.".into())
            } else {
                exporter.export(&job.request(), &events, &cancel)
            };
            done.store(true, Ordering::SeqCst);
            result
        })
    };
    let mut status = status.into_inner().unwrap();
    let not_saved = not_saved.into_inner().unwrap();
    let canceled = cancel.load(Ordering::SeqCst) || cancel_file.exists();
    match result {
        _ if canceled => status.finish(
            State::Canceled,
            Some("canceled"),
            "Canceled. The documents saved so far are kept.",
        ),
        Ok(()) => {
            let saved = saved_sentence(status.value.get("saved"));
            status.finish(State::Done, None, &format!("{saved}{not_saved}"));
        }
        Err(message) => match message.strip_prefix(onshape_export::LIMIT_REACHED) {
            Some(plain) => status.finish_limit(plain),
            None => status.finish(
                State::Failed,
                Some("error"),
                &format!("{message}{not_saved}"),
            ),
        },
    }
    *agent.busy.lock().unwrap() = None;
    let _ = agent.write();
    notify(&job, &status.value());
    Some(status.value())
}

#[cfg(test)]
mod regression_tests {
    use super::*;

    #[test]
    fn end_message_counts_other_files_and_tabs_left_out() {
        for (paths, expected) in [
            (json!([]), "Saved 0 Part Studios."),
            (
                json!(["/o/A.onshape-bundle", "/o/A.step"]),
                "Saved 1 Part Studio.",
            ),
            (
                json!([
                    "/o/A.onshape-bundle",
                    "/o/A.step",
                    "/o/B.step",
                    "/o/manual.pdf"
                ]),
                "Saved 1 Part Studio and 2 other files.",
            ),
            (
                json!(["/o/manual.pdf"]),
                "Saved 0 Part Studios and 1 other file.",
            ),
        ] {
            assert_eq!(saved_sentence(Some(&paths)), expected);
        }
        assert_eq!(not_saved_sentence(&json!({"type":"finished"})), "");
        assert_eq!(
            not_saved_sentence(
                &json!({"type":"finished", "not_saved":{"drawing":2,"feature_studio":1}})
            ),
            " Not saved: 2 drawing tabs and 1 feature studio tab."
        );
    }
    #[test]
    fn exclusive_claim_has_one_winner_under_race() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("race.status.json");
        let barrier = std::sync::Barrier::new(16);
        let winners = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..16 {
                scope.spawn(|| {
                    barrier.wait();
                    if create_exclusive(&path, &json!({"state": "queued"})).unwrap() {
                        winners.fetch_add(1, Ordering::SeqCst);
                    }
                });
            }
        });
        assert_eq!(winners.load(Ordering::SeqCst), 1);
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap()["state"],
            "queued"
        );
    }

    #[test]
    fn status_recreates_deleted_jobs_folder() {
        let home = tempfile::tempdir().unwrap();
        let dir = jobs_dir(home.path());
        fs::create_dir_all(&dir).unwrap();
        let mut status = Status::new(&dir, "test");
        status.write();
        fs::remove_dir_all(&dir).unwrap();
        status.finish(State::Done, None, "Saved.");
        let value: Value = serde_json::from_slice(&fs::read(&status.path).unwrap()).unwrap();
        assert_eq!(value["state"], "done");
    }
    #[test]
    fn atomic_writes_use_dot_named_temps_and_leave_only_complete_json() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("status.json");
        let tmp = tmp_beside(&path);
        assert_eq!(tmp.parent(), path.parent());
        let name = tmp.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with('.') && name.ends_with(".tmp"));
        for n in 0..10 {
            write_atomic(&path, &json!({"n": n, "text": "é"})).unwrap();
            let bytes = fs::read(&path).unwrap();
            assert!(!bytes.starts_with(&[0xef, 0xbb, 0xbf]));
            assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap()["n"], n);
        }
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 1);
    }

    #[test]
    fn status_schema_pause_resume_saved_and_terminal_states() {
        let home = tempfile::tempdir().unwrap();
        let mut status = Status::new(home.path(), "schema");
        let value = status.value();
        assert_eq!(value["protocol"], 1);
        assert_eq!(value["id"], "schema");
        assert_eq!(value["agent"], AGENT_ID);
        assert_eq!(value["state"], "queued");
        for key in ["reason", "started", "finished", "paused_until"] {
            assert!(value[key].is_null(), "{key}");
        }
        assert_eq!(value["progress"], json!({"done": 0, "total": null}));
        // The exporter does not know the number of items yet.
        status.apply(&json!({"type":"progress", "n":3, "total":0}));
        assert_eq!(
            status.value()["progress"],
            json!({"done": 3, "total": null})
        );
        assert_eq!(value["saved"], json!([]));
        assert!(value["message"].is_string());
        assert!(crate::fusion::parse_utc(value["updated"].as_str().unwrap()).is_some());
        status.apply(&json!({"type":"paused", "until":"2026-11-29T10:05:00Z"}));
        assert_eq!(status.state(), State::Paused);
        assert_eq!(status.value()["paused_until"], "2026-11-29T10:05:00Z");
        status.apply(&json!({"type":"resumed"}));
        assert_eq!(status.state(), State::Running);
        assert!(status.value()["paused_until"].is_null());
        status.apply(&json!({"type":"saved", "path":"one.onshape-bundle"}));
        status.apply(&json!({"type":"saved", "path":"one.step"}));
        status.apply(&json!({"type":"no_step", "part_studio":"Sketches"}));
        assert!(status.value()["message"]
            .as_str()
            .unwrap()
            .contains("only sketches"));
        for state in [State::Done, State::Failed, State::Canceled] {
            assert!(state.is_final());
            status.finish(state, Some("error"), "Finished.");
            assert_eq!(status.state(), state);
            assert_eq!(
                status.value()["saved"],
                json!(["one.onshape-bundle", "one.step"])
            );
            assert!(
                crate::fusion::parse_utc(status.value()["finished"].as_str().unwrap()).is_some()
            );
        }
        for state in [State::Queued, State::Running, State::Paused] {
            assert!(!state.is_final());
        }
    }
}

#[cfg(test)]
mod link_regressions {
    use super::*;

    #[test]
    fn pasted_links_share_the_export_rule() {
        for kind in ["w", "v", "m"] {
            let link = format!(" <http://cad.onshape.com/documents/ABCDEF0123456789ABCDEF01/{kind}/ABCDEF0123456789ABCDEF02/\n> ");
            assert!(valid_document_link(&link));
            assert_eq!(
                valid_document_link(&link),
                onshape_export::parse_link(&link).is_some()
            );
        }
    }

    #[test]
    fn document_limit_is_500() {
        let link =
            "https://cad.onshape.com/documents/0123456789abcdef01234567/w/0123456789abcdef01234567";
        let mut job = serde_json::json!({
            "id": "limit", "requested": "2026-01-01T00:00:00Z",
            "output_dir": std::env::current_dir().unwrap(),
            "documents": vec![link; 500]
        });
        assert!(parse_job("limit", &job).is_ok());
        job["documents"].as_array_mut().unwrap().push(link.into());
        assert!(parse_job("limit", &job).unwrap_err().contains("500"));
    }
}

#[cfg(test)]
mod input_races {
    use super::*;

    #[test]
    fn deleted_or_replaced_listed_jobs_are_read_safely() {
        let temp = tempfile::tempdir().unwrap();
        let dir = jobs_dir(temp.path());
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("race.json");
        fs::write(&path, "{}").unwrap();
        assert_eq!(pending(temp.path()).len(), 1);
        fs::remove_file(&path).unwrap();
        assert!(read_job(&path).is_err());
        fs::create_dir(&path).unwrap();
        assert!(read_job(&path).is_err());
        fs::remove_dir(&path).unwrap();
        fs::write(&path, r#"{"protocol":1,"protocol":1}"#).unwrap();
        assert!(read_job(&path).is_err());
    }

    #[test]
    fn oversized_sparse_files_are_rejected_before_parsing() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("huge.json");
        let file = fs::File::create(&path).unwrap();
        file.set_len(64 * 1024 * 1024).unwrap();
        assert!(read_job(&path).unwrap_err().contains("1 MiB"));
    }
}

#[cfg(test)]
mod malformed_files {
    use super::*;

    #[test]
    fn bad_jobs_do_not_hide_a_good_neighbor() {
        let temp = tempfile::tempdir().unwrap();
        let dir = jobs_dir(temp.path());
        fs::create_dir_all(&dir).unwrap();
        let good = json!({
            "id": "good", "requested": "2026-12-01", "protocol": 1,
            "output_dir": temp.path().to_str().unwrap(),
            "documents": ["https://cad.onshape.com/documents/0123456789abcdef01234567/w/abcdef0123456789abcdef01"]
        });
        let good_path = dir.join("good.json");
        fs::write(&good_path, format!("\u{feff}{good}")).unwrap();
        for bad in ["", "{", r#"{"n":1e9999}"#, "[]", r#"{"step":"yes"}"#] {
            let path = dir.join("bad.json");
            fs::write(&path, bad).unwrap();
            assert!(read_job(&path).and_then(|v| parse_job("bad", &v)).is_err());
            assert!(pending(temp.path()).iter().any(|(id, _)| id == "good"));
            assert!(parse_job("good", &read_job(&good_path).unwrap()).is_ok());
        }
        let mut unknown = good.clone();
        unknown["unexpected"] = json!(true);
        assert!(parse_job("good", &unknown)
            .unwrap_err()
            .contains("Unknown field"));
        unknown.as_object_mut().unwrap().remove("unexpected");
        unknown["x-future"] = json!({"anything": [1, null]});
        assert!(parse_job("good", &unknown).is_ok());
        for (field, value) in [
            ("documents", json!(42)),
            ("step", json!("yes")),
            ("drawings", json!("yes")),
            ("requested", json!([])),
        ] {
            let mut wrong = good.clone();
            wrong[field] = value;
            assert!(parse_job("good", &wrong).is_err(), "{field}");
        }
    }

    #[test]
    fn replacement_during_reads_returns_complete_json_or_an_error() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("race.json");
        write_atomic(&path, &json!({"generation": 0})).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for generation in 1..100 {
                    write_atomic(&path, &json!({"generation": generation})).unwrap();
                }
            });
            for _ in 0..100 {
                if let Ok(value) = read_job(&path) {
                    assert!(value["generation"].as_u64().is_some());
                }
            }
        });
        assert_eq!(read_job(&path).unwrap()["generation"], 99);
    }
}

#[cfg(test)]
mod observation_regressions {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn sharing_violation_is_not_a_missing_file() {
        let mut calls = 0;
        let result = retry_shared_read(
            || {
                calls += 1;
                if calls == 1 {
                    Err(std::io::Error::from_raw_os_error(32))
                } else {
                    Ok(vec![1])
                }
            },
            || {},
        );
        assert_eq!(result.unwrap(), vec![1]);
        assert_eq!(calls, 2);
    }

    #[test]
    fn missing_file_is_immediate() {
        let result: std::io::Result<()> = retry_shared_read(
            || Err(std::io::ErrorKind::NotFound.into()),
            || panic!("a missing file must not wait"),
        );
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::NotFound);
    }
}

#[cfg(test)]
mod submission_regressions {
    use super::*;

    #[test]
    fn incomplete_submission_can_finish_before_it_is_rejected() {
        let mut attempts = 0;
        let result = read_submission_with(
            || {
                attempts += 1;
                Ok(if attempts == 1 {
                    b"{".to_vec()
                } else {
                    b"{}".to_vec()
                })
            },
            || {},
        );
        assert_eq!(result.unwrap(), json!({}));
        assert_eq!(attempts, 2);
    }

    #[test]
    fn complete_invalid_submission_does_not_wait() {
        assert!(read_submission_with(
            || Ok(br#"{"protocol":1,"protocol":1}"#.to_vec()),
            || panic!("complete invalid JSON must not wait"),
        )
        .is_err());
    }
}
