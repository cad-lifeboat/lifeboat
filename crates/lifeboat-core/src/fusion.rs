//! Install or update the Fusion Bulk Export add-in in Fusion's AddIns folder.
//!
//! Follows the add-in's own rules (its docs/job-protocol.md, "Installing the add-in"):
//! - Use the latest release whose `protocol` Lifeboat speaks; otherwise the newest older one that
//!   qualifies; otherwise the copy built into Lifeboat (so it works offline).
//! - Check the zip's SHA-256 before writing anything.
//! - Copy into a temporary folder beside the target, move the old folder aside (Lifeboat keeps it
//!   in its own data folder, not in AddIns, so Fusion lists one add-in), rename the new one in.
//! - Never replace the add-in while it is exporting; never install an older version over a newer.
//! - Only the person can switch it on in Fusion; Lifeboat says how and watches for it.

use crate::fusion_progress::ButtonProgress;
use crate::version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Optional diagnostics written by Fusion Bulk Export into autorun-result.json.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct JobResult {
    #[serde(default)]
    pub folder_available: bool,
    #[serde(default)]
    pub report_available: bool,
    /// Fusion could not read every folder or tool library.
    #[serde(default)]
    pub unread: bool,
    #[serde(skip)]
    pub result_path: Option<PathBuf>,
    #[serde(default)]
    pub state: Option<String>,
    /// When the job ended, from its status file.
    #[serde(default)]
    pub finished: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub stopped_code: Option<String>,
    #[serde(default)]
    pub counts: std::collections::BTreeMap<String, u64>,
    #[serde(default)]
    pub seconds_per_step: Option<std::collections::BTreeMap<String, f64>>,
    #[serde(default)]
    pub stall_max_seconds: Option<f64>,
    #[serde(default)]
    pub stalls_over_5s: Option<u64>,
}

/// Read the most recently finished Fusion job's result, if it is still available.
pub fn latest_job_result(home: &Path) -> Option<JobResult> {
    let jobs = home.join(".cad-export").join("jobs");
    let mut finished = Vec::new();
    for entry in fs::read_dir(jobs).ok()?.flatten() {
        let path = entry.path();
        if !path.to_string_lossy().ends_with(".status.json") {
            continue;
        }
        let status: serde_json::Value = match crate::jobs::read_job(&path).ok() {
            Some(status) => status,
            None => continue,
        };
        if matches!(
            status["state"].as_str(),
            Some("done" | "failed" | "canceled" | "cancelled")
        ) {
            let result = status["result"].as_str().unwrap_or_default();
            finished.push((
                status["finished"].as_str().unwrap_or_default().to_owned(),
                result.to_owned(),
                status.clone(),
            ));
        }
    }
    finished.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    finished.into_iter().rev().find_map(|(_, path, status)| {
        // An array would deserialize as a result with every field missing.
        let mut value = if path.is_empty() {
            serde_json::json!({})
        } else {
            crate::jobs::read_job(Path::new(&path))
                .ok()
                .filter(|v| v.is_object())?
        };
        value["state"] = status["state"].clone();
        value["reason"] = status["reason"].clone();
        value["finished"] = status["finished"].as_str().into();
        value["unread"] = crate::fusion_export::left_unread(&status).into();
        let mut result: JobResult = serde_json::from_value(value).ok()?;
        result.result_path = Some(PathBuf::from(path));
        result.folder_available = finished_output_path(&result, false).is_ok();
        result.report_available = finished_output_path(&result, true).is_ok();
        Some(result)
    })
}

/// Resolve only targets beside the backend-read job result, never a path from the page.
/// Output folders may be reached through links, as allowed by the job protocol.
pub fn finished_output_path(result: &JobResult, report: bool) -> Result<PathBuf, String> {
    let resolve = || -> Option<PathBuf> {
        let result_path = result.result_path.as_ref()?;
        if !result_path.is_absolute() {
            return None;
        }
        let given = result_path.parent()?;
        let folder = given.canonicalize().ok()?;
        if !folder.is_dir() {
            return None;
        }
        // Checked by its real path, but opened as written: on Windows the real path starts with
        // \\?\ and browsers may not open that.
        if !report {
            return Some(given.to_path_buf());
        }
        let index = given.join("index.html");
        // Do not let a report link redirect the safe opener outside this export.
        if !fs::symlink_metadata(&index).ok()?.file_type().is_file() {
            return None;
        }
        if index.canonicalize().ok()?.parent()? != folder {
            return None;
        }
        Some(index)
    };
    resolve().ok_or_else(|| "The export folder or report is no longer available. Check whether it was moved or deleted, or run the export again.".into())
}

/// Progress from the most recently updated running Fusion job.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct JobProgress {
    pub done: Option<u64>,
    pub total: Option<u64>,
    pub failed: Option<u64>,
    pub updated: Option<String>,
    pub started: Option<String>,
    pub step: Option<JobStep>,
    /// CAD Lifeboat asked for this export (fusion_export.rs).
    pub mine: bool,
}

/// Only known step codes and a recent timestamp leave the reader.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct JobStep {
    pub step: String,
    pub started: f64,
    /// A rough estimate for the designs still to export (Fusion Bulk Export after 0.7.0).
    pub minutes_left: Option<u64>,
}

/// What the add-in does for one design.
pub(crate) fn is_design_step(step: &str) -> bool {
    matches!(
        step,
        "references"
            | "link_tree"
            | "open"
            | "inspect"
            | "f3d"
            | "step"
            | "formats"
            | "close"
            | "thumbnail"
    )
}

pub fn read_job_step(output: &Path) -> Option<JobStep> {
    let value = crate::jobs::read_job(&output.join("progress.json")).ok()?;
    let mut progress = JobStep {
        step: value["step"].as_str()?.to_owned(),
        started: value["started"].as_f64()?,
        minutes_left: value["minutes_left"].as_u64(),
    };
    progress.minutes_left = progress.minutes_left.filter(|m| (1..1_000_000).contains(m));
    if !is_design_step(&progress.step) {
        return None;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs_f64();
    if !progress.started.is_finite() || progress.started < now - 86400.0 || progress.started > now {
        return None;
    }
    Some(progress)
}

pub fn running_job_progress(home: &Path) -> Option<JobProgress> {
    let jobs = home.join(".cad-export").join("jobs");
    let mut running = Vec::new();
    for entry in fs::read_dir(jobs).ok()?.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || !name.ends_with(".status.json") {
            continue;
        }
        let Some(status) = crate::jobs::read_job(&path).ok() else {
            continue;
        };
        if status["state"] != "running" {
            continue;
        }
        let updated = status["updated"]
            .as_str()
            .filter(|s| parse_utc(s).is_some());
        running.push((
            updated.and_then(parse_utc),
            path,
            JobProgress {
                done: status["progress"]["done"].as_u64(),
                total: status["progress"]["total"].as_u64(),
                failed: status["counts"]["failed"].as_u64(),
                updated: updated.map(str::to_owned),
                started: status["started"]
                    .as_str()
                    .filter(|s| parse_utc(s).is_some())
                    .map(str::to_owned),
                step: None,
                mine: false,
            },
        ));
    }
    running.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    running.pop().map(|(_, path, mut progress)| {
        // Read only the selected job's output; progress is best effort during writes.
        if let Some(id) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".status.json"))
        {
            if let Ok(job) = crate::jobs::read_job(&path.with_file_name(format!("{id}.json"))) {
                progress.mine = crate::fusion_export::is_ours(&job);
                progress.step = job["output_dir"]
                    .as_str()
                    .and_then(|output| read_job_step(Path::new(output)));
            }
        }
        progress
    })
}

pub const ADDIN_NAME: &str = "FusionBulkExport";
pub const REPO: &str = "cad-lifeboat/fusion-bulk-export";
pub const RELEASE_INFO_NAME: &str = "FusionBulkExport-release.json";
pub const LATEST_RELEASE_INFO_URL: &str =
    "https://github.com/cad-lifeboat/fusion-bulk-export/releases/latest/download/FusionBulkExport-release.json";
pub const RELEASES_API_URL: &str =
    "https://api.github.com/repos/cad-lifeboat/fusion-bulk-export/releases?per_page=30";
/// Zips are downloaded only from this project's own releases.
pub const DOWNLOAD_PREFIX: &str =
    "https://github.com/cad-lifeboat/fusion-bulk-export/releases/download/";
/// Job protocols Lifeboat knows the add-in by. A release with another number is skipped.
pub const SUPPORTED_PROTOCOLS: &[u32] = &[1];

/// The release built into Lifeboat, used when the network or GitHub is not there.
pub const BUILTIN_VERSION: &str = "0.8.0";
pub const BUILTIN_SHA256: &str = "1b1a371b8bebc61b0615ad995a02046e0085d9df1723d79f5f33cc5379a22863";
pub static BUILTIN_ZIP: &[u8] = include_bytes!("../assets/FusionBulkExport-0.8.0.zip");

const MANIFEST: &str = "FusionBulkExport.manifest";
const STAMP: &str = "install-stamp.json";
const BACKUP: &str = ".FusionBulkExport-previous";
const STAGING: &str = ".FusionBulkExport-installing";
const AGENT_FILE: &str = "fusion-bulk-export.json";
/// Release info and the API's release list (with release notes) stay well under this.
const MAX_INFO_BYTES: usize = 4 * 1024 * 1024;
const MAX_ZIP_BYTES: usize = 50 * 1024 * 1024;
const MAX_UNPACKED_BYTES: u64 = 200 * 1024 * 1024;
/// Old add-in folders kept in Lifeboat's data folder after an update.
const KEEP_PREVIOUS: usize = 3;

// ---------------------------------------------------------------------------------------------
// Where things are

/// Fusion's per-user AddIns folder, or None on a system Fusion does not run on (Linux).
pub fn addins_dir() -> Option<PathBuf> {
    addins_dir_for(std::env::consts::OS, &|name| {
        std::env::var_os(name).map(PathBuf::from)
    })
}

pub fn addins_dir_for(os: &str, env: &dyn Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let base = match os {
        // An empty variable would give a relative path, under whatever folder the app started in.
        "windows" => env("APPDATA").filter(|p| !p.as_os_str().is_empty())?,
        "macos" => env("HOME")
            .filter(|p| !p.as_os_str().is_empty())?
            .join("Library")
            .join("Application Support"),
        _ => return None,
    };
    Some(
        base.join("Autodesk")
            .join("Autodesk Fusion 360")
            .join("API")
            .join("AddIns"),
    )
}

/// The person's home folder.
pub fn home_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
}

// ---------------------------------------------------------------------------------------------
// What is installed, and is it running

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Installed {
    pub path: PathBuf,
    /// From install-stamp.json, else the manifest; None when neither can be read.
    pub version: Option<String>,
    /// A link to a developer's checkout: Lifeboat leaves it alone.
    pub is_link: bool,
}

pub fn installed(addins: &Path) -> Option<Installed> {
    let path = addins.join(ADDIN_NAME);
    let meta = fs::symlink_metadata(&path).ok()?;
    let is_link = meta.file_type().is_symlink();
    let version = read_version(&path.join(STAMP)).or_else(|| read_version(&path.join(MANIFEST)));
    Some(Installed {
        path,
        version,
        is_link,
    })
}

fn read_version(file: &Path) -> Option<String> {
    let text = fs::read_to_string(file).ok()?;
    let value: serde_json::Value =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    value.get("version")?.as_str().map(str::to_owned)
}

/// One long-running Fusion API call, reported by the add-in after fifteen minutes.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct FusionCall {
    pub kind: String,
    pub seconds: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Agent {
    /// No agent file: Fusion is closed, or the add-in is not switched on.
    NotRunning,
    /// The add-in is on in a running Fusion. `busy`: "button" or "job" while it exports.
    Running {
        version: Option<String>,
        busy: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        fusion_call: Option<FusionCall>,
        /// How far an export is that has no job file. None when the add-in does not report it.
        #[serde(skip_serializing_if = "Option::is_none")]
        progress: Option<Box<ButtonProgress>>,
    },
}

impl Agent {
    pub fn is_busy(&self) -> bool {
        matches!(self, Agent::Running { busy: Some(_), .. })
    }
}

/// The add-in's agent file (~/.cad-export/agents/fusion-bulk-export.json), read as its protocol
/// says: a fresh heartbeat (under 60 s) means running; a stale one means running only while
/// Fusion's process is still there (Fusion can hold the heartbeat up for minutes).
pub fn agent(home: &Path) -> Agent {
    agent_at(home, SystemTime::now(), &process_alive)
}

pub fn agent_at(home: &Path, now: SystemTime, alive: &dyn Fn(u32) -> bool) -> Agent {
    let file = home.join(".cad-export").join("agents").join(AGENT_FILE);
    let Ok(bytes) = crate::jobs::read_regular(&file) else {
        return Agent::NotRunning;
    };
    if bytes.len() > crate::jobs::MAX_JOB_BYTES {
        return Agent::NotRunning;
    }
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        // Being rewritten right now: it exists, so the add-in is there.
        return Agent::Running {
            version: None,
            busy: None,
            fusion_call: None,
            progress: None,
        };
    };
    let fresh = value
        .get("updated")
        .and_then(|v| v.as_str())
        .and_then(parse_utc)
        .and_then(|updated| now.duration_since(updated).ok())
        .map(|age| age < Duration::from_secs(60))
        .unwrap_or(false);
    if !fresh {
        let pid = value
            .get("pid")
            .and_then(|v| v.as_u64())
            .and_then(|p| u32::try_from(p).ok());
        if !pid.map(alive).unwrap_or(false) {
            return Agent::NotRunning; // Fusion crashed and left the file behind.
        }
    }
    Agent::Running {
        version: value
            .get("version")
            .and_then(|v| v.as_str())
            .map(str::to_owned),
        busy: value
            .get("busy")
            .and_then(|v| v.as_str())
            .map(str::to_owned),
        fusion_call: value
            .get("fusion_call")
            .and_then(|v| serde_json::from_value::<FusionCall>(v.clone()).ok())
            .filter(|call| {
                matches!(
                    call.kind.as_str(),
                    "open" | "export" | "close" | "listing" | "references"
                ) && call.seconds.is_finite()
                    && call.seconds >= 0.0
            }),
        progress: crate::fusion_progress::read(&value, now).map(Box::new),
    }
}

/// "2026-11-23T09:30:11.004000+00:00" (or with Z) -> a time; None when it is not UTC ISO 8601.
pub fn parse_utc(text: &str) -> Option<SystemTime> {
    let text = text.trim();
    let (date, rest) = text.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (year, month, day) = (d.next()??, d.next()??, d.next()??);
    let time_end = rest.find(['Z', '+', '-']).unwrap_or(rest.len());
    let (clock, zone) = rest.split_at(time_end);
    if !(zone == "Z" || zone == "+00:00" || zone.is_empty()) {
        return None;
    }
    let mut t = clock.split(':');
    let hour: i64 = t.next()?.parse().ok()?;
    let minute: i64 = t.next()?.parse().ok()?;
    let seconds: f64 = t.next().unwrap_or("0").parse().ok()?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let max_day = match month {
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if d.next().is_some()
        || t.next().is_some()
        || !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=max_day).contains(&day)
        || !(0..24).contains(&hour)
        || !(0..60).contains(&minute)
        || !seconds.is_finite()
        || !(0.0..60.0).contains(&seconds)
    {
        return None;
    }
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let secs = days * 86400 + hour * 3600 + minute * 60;
    if secs < 0 {
        return None;
    }
    Some(UNIX_EPOCH + Duration::from_secs(secs as u64) + Duration::from_secs_f64(seconds.max(0.0)))
}

#[cfg(unix)]
pub fn process_alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    // Signal 0 checks only. EPERM means it exists but belongs to someone else.
    let result = unsafe { libc::kill(pid as i32, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
fn process_query_unclear(error: u32) -> bool {
    // ERROR_INVALID_PARAMETER is how OpenProcess reports a PID that no longer exists.
    // Access restrictions are not evidence that Fusion has exited.
    error != 87
}

#[cfg(windows)]
pub fn process_alive(pid: u32) -> bool {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return false;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return process_query_unclear(GetLastError());
        }
        let mut code: u32 = 0;
        let ok: BOOL = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        ok == 0 || code == STILL_ACTIVE as u32
    }
}

#[cfg(not(any(unix, windows)))]
pub fn process_alive(_pid: u32) -> bool {
    true
}

// ---------------------------------------------------------------------------------------------
// Which release to install

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct ReleaseInfo {
    pub version: String,
    pub zip_url: String,
    pub sha256: String,
    pub protocol: u32,
    #[serde(default)]
    pub min_fusion: Option<String>,
}

impl ReleaseInfo {
    /// Why Lifeboat would not use this release, or None when it can.
    pub fn problem(&self) -> Option<String> {
        if !version::is_plain(&self.version) {
            return Some(format!(
                "its version {:?} is not a release version",
                self.version
            ));
        }
        if !SUPPORTED_PROTOCOLS.contains(&self.protocol) {
            return Some(format!(
                "it speaks protocol {}, which this version of CAD Lifeboat does not know",
                self.protocol
            ));
        }
        if !is_sha256(&self.sha256) {
            return Some("its checksum is malformed".into());
        }
        if !self.zip_url.starts_with(DOWNLOAD_PREFIX) {
            return Some("its download is not on the project's release page".into());
        }
        if self.zip_url
            != format!(
                "{DOWNLOAD_PREFIX}v{0}/FusionBulkExport-{0}.zip",
                self.version
            )
        {
            return Some("its download names another version".into());
        }
        None
    }
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The project's latest release.
    Latest,
    /// An older release: the latest could not be used (`note` says why).
    Older,
    /// The copy inside Lifeboat (offline, or no release qualified).
    BuiltIn,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Offer {
    pub version: String,
    pub sha256: String,
    pub source: Source,
    /// None for the built-in copy.
    pub zip_url: Option<String>,
    /// Plain words for the person when it is not the latest release.
    pub note: Option<String>,
}

impl Offer {
    pub fn built_in(note: Option<String>) -> Offer {
        Offer {
            version: BUILTIN_VERSION.into(),
            sha256: BUILTIN_SHA256.into(),
            source: Source::BuiltIn,
            zip_url: None,
            note,
        }
    }

    fn from_release(info: &ReleaseInfo, source: Source, note: Option<String>) -> Offer {
        Offer {
            version: info.version.clone(),
            sha256: info.sha256.clone(),
            source,
            zip_url: Some(info.zip_url.clone()),
            note,
        }
    }
}

/// Fetches a URL. `progress(done, total)` is called while it downloads.
pub trait Http {
    fn get(
        &self,
        url: &str,
        limit: usize,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Vec<u8>, String>;
}

fn get_json<T: for<'de> Deserialize<'de>>(http: &dyn Http, url: &str) -> Result<T, String> {
    let bytes = http.get(url, MAX_INFO_BYTES, &mut |_, _| {})?;
    serde_json::from_slice(&bytes).map_err(|_| "unreadable answer from GitHub".into())
}

#[derive(Deserialize)]
struct ApiRelease {
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
}

const OFFLINE_NOTE: &str =
    "GitHub could not be reached, so CAD Lifeboat offers the copy built into it.";

fn is_connection_failure(error: &str) -> bool {
    error.starts_with("no connection") || error == "the GitHub download timed out"
}

/// What to install: the latest release Lifeboat can use, else the newest older one, else the
/// built-in copy. Never newer than what the project published; never a draft or pre-release.
pub fn choose_offer(http: &dyn Http) -> Offer {
    let latest: Result<ReleaseInfo, String> = get_json(http, LATEST_RELEASE_INFO_URL);
    let mut offer = match &latest {
        Ok(info) => match info.problem() {
            None => Offer::from_release(info, Source::Latest, None),
            Some(problem) => older_offer(http, info, &problem),
        },
        Err(error) if is_connection_failure(error) => Offer::built_in(Some(OFFLINE_NOTE.into())),
        Err(error) => Offer::built_in(Some(format!(
            "Could not read the release from GitHub: {error}. Using the built-in copy."
        ))),
    };
    // A release older than the built-in copy is never better than it.
    if offer.source != Source::BuiltIn && version::compare(&offer.version, BUILTIN_VERSION).is_lt()
    {
        offer = Offer::built_in(Some(format!(
            "The published release ({}) is older than the built-in copy ({BUILTIN_VERSION}). Using the built-in copy.",
            offer.version
        )));
    }
    offer
}

fn older_offer(http: &dyn Http, latest: &ReleaseInfo, problem: &str) -> Offer {
    let note = format!(
        "The newest release ({}) can't be used by this version of CAD Lifeboat: {}. Update CAD Lifeboat to get it.",
        latest.version, problem
    );
    let releases = match get_json::<Vec<ApiRelease>>(http, RELEASES_API_URL) {
        Ok(releases) => releases,
        Err(error) if is_connection_failure(&error) => {
            return Offer::built_in(Some(format!("{note} {OFFLINE_NOTE}")))
        }
        Err(error) => {
            return Offer::built_in(Some(format!(
                "{note} Could not read the release list: {error}. Using the built-in copy."
            )))
        }
    };
    let mut candidates: Vec<ReleaseInfo> = Vec::new();
    for release in releases.iter().filter(|r| !r.draft && !r.prerelease) {
        let Some(asset) = release.assets.iter().find(|a| a.name == RELEASE_INFO_NAME) else {
            continue;
        };
        if !asset.browser_download_url.starts_with(DOWNLOAD_PREFIX) {
            continue;
        }
        if let Ok(info) = get_json::<ReleaseInfo>(http, &asset.browser_download_url) {
            if info.problem().is_none() && version::compare(&info.version, &latest.version).is_lt()
            {
                candidates.push(info);
            }
        }
        if !candidates.is_empty() {
            break; // The API lists the newest first.
        }
    }
    candidates.sort_by(|a, b| version::compare(&b.version, &a.version));
    match candidates.first() {
        Some(info) => Offer::from_release(info, Source::Older, Some(note)),
        None => Offer::built_in(Some(note)),
    }
}

// ---------------------------------------------------------------------------------------------
// What to do

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Plan {
    Install,
    Update {
        from: Option<String>,
    },
    UpToDate,
    /// The installed add-in is newer than the offer: never downgraded.
    InstalledIsNewer {
        installed: String,
    },
    /// A developer's link to a checkout: left alone.
    DeveloperLink,
}

pub fn plan(installed: Option<&Installed>, offer_version: &str) -> Plan {
    let Some(installed) = installed else {
        return Plan::Install;
    };
    if installed.is_link {
        return Plan::DeveloperLink;
    }
    match &installed.version {
        Some(current) => match version::compare(current, offer_version) {
            std::cmp::Ordering::Less => Plan::Update {
                from: Some(current.clone()),
            },
            std::cmp::Ordering::Equal => Plan::UpToDate,
            std::cmp::Ordering::Greater => Plan::InstalledIsNewer {
                installed: current.clone(),
            },
        },
        None => Plan::Update { from: None },
    }
}

// ---------------------------------------------------------------------------------------------
// Installing

#[derive(Debug, Clone, PartialEq)]
pub enum InstallError {
    /// Plain words for the person.
    Refused(String),
    Failed(String),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InstallError::Refused(text) | InstallError::Failed(text) => f.write_str(text),
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Done {
    pub installed: PathBuf,
    pub version: String,
    /// Where the previous add-in folder was moved, if there was one.
    pub previous: Option<PathBuf>,
    /// Fusion was running with the add-in on: the new version starts with Fusion's next start.
    pub restart_fusion: bool,
    /// The download failed, so the copy built into CAD Lifeboat was installed.
    pub built_in_instead: bool,
}

pub struct Target<'a> {
    pub addins: &'a Path,
    pub home: &'a Path,
    /// Lifeboat's own folder for old add-in copies.
    pub previous_dir: &'a Path,
}

/// Download (or take the built-in copy of) the offer and install it.
/// `progress(phase, done, total)`: phase is "download", "check" or "install".
pub fn install_offer(
    http: &dyn Http,
    offer: &Offer,
    target: &Target,
    progress: &mut dyn FnMut(&str, u64, Option<u64>),
) -> Result<Done, InstallError> {
    preflight(target, &offer.version)?;
    let Some(url) = &offer.zip_url else {
        return install_zip(BUILTIN_ZIP, &offer.sha256, &offer.version, target, progress);
    };
    if !url.starts_with(DOWNLOAD_PREFIX) {
        return Err(InstallError::Refused("That download is not on the project's release page. Check for the add-in again in CAD Lifeboat.".into()));
    }
    let download = http.get(url, MAX_ZIP_BYTES, &mut |done, total| {
        progress("download", done, total)
    });
    let checked = match download {
        Ok(bytes) => {
            progress("check", 0, None);
            checked_files(&bytes, &offer.sha256, &offer.version)
        }
        Err(e) => Err(InstallError::Failed(format!(
            "The download did not finish: {e}. Check the internet connection and try again."
        ))),
    };
    match checked {
        Ok(files) => install_files(
            files,
            &offer.version,
            target,
            progress,
            &|from, to| fs::rename(from, to),
            &|path, data| fs::write(path, data),
        ),
        // Nothing was written yet. The built-in copy helps only when it is newer than what Fusion has.
        Err(error) => {
            let current = installed(target.addins).and_then(|i| i.version);
            if current.is_some_and(|v| !version::compare(&v, BUILTIN_VERSION).is_lt()) {
                return Err(error);
            }
            let done = install_zip(
                BUILTIN_ZIP,
                BUILTIN_SHA256,
                BUILTIN_VERSION,
                target,
                progress,
            )?;
            Ok(Done {
                built_in_instead: true,
                ..done
            })
        }
    }
}

fn preflight(target: &Target, version: &str) -> Result<(), InstallError> {
    if agent(target.home).is_busy() {
        return Err(InstallError::Refused(
            "Fusion is exporting right now. Wait until the export has finished, then try again."
                .into(),
        ));
    }
    recover(target).map_err(|e| failed("repair an unfinished install", &e))?;
    check_plan(target, version)
}

fn check_plan(target: &Target, version: &str) -> Result<(), InstallError> {
    match plan(installed(target.addins).as_ref(), version) {
        Plan::DeveloperLink => Err(InstallError::Refused(
            "The add-in in Fusion is linked to a developer's copy, so CAD Lifeboat leaves it alone.".into(),
        )),
        Plan::InstalledIsNewer { installed } => Err(InstallError::Refused(format!(
            "Fusion already has a newer version ({installed}). Nothing to do."
        ))),
        _ => Ok(()),
    }
}

/// Check and install a release zip. Nothing is written unless the checksum matches and the zip
/// holds the add-in at the expected version.
pub fn install_zip(
    bytes: &[u8],
    expected_sha256: &str,
    expected_version: &str,
    target: &Target,
    progress: &mut dyn FnMut(&str, u64, Option<u64>),
) -> Result<Done, InstallError> {
    install_zip_with_rename(
        bytes,
        expected_sha256,
        expected_version,
        target,
        progress,
        &|from, to| fs::rename(from, to),
    )
}

fn install_zip_with_rename(
    bytes: &[u8],
    expected_sha256: &str,
    expected_version: &str,
    target: &Target,
    progress: &mut dyn FnMut(&str, u64, Option<u64>),
    rename: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<Done, InstallError> {
    preflight(target, expected_version)?;
    let files = checked_files(bytes, expected_sha256, expected_version)?;

    install_files(
        files,
        expected_version,
        target,
        progress,
        rename,
        &|path, data| fs::write(path, data),
    )
}

fn install_files(
    files: Vec<(PathBuf, Vec<u8>)>,
    expected_version: &str,
    target: &Target,
    progress: &mut dyn FnMut(&str, u64, Option<u64>),
    rename: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
    write_file: &dyn Fn(&Path, &[u8]) -> std::io::Result<()>,
) -> Result<Done, InstallError> {
    preflight(target, expected_version)?;
    let addins = target.addins;
    fs::create_dir_all(addins).map_err(|e| failed("create Fusion's add-ins folder", &e))?;
    let staging = addins.join(STAGING);
    remove_staging(&staging).map_err(|e| failed("clear an earlier unfinished install", &e))?;
    let total = files.len() as u64;
    let mut write = || -> std::io::Result<()> {
        for (index, (relative, data)) in files.iter().enumerate() {
            let destination = staging.join(relative);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)?;
            }
            write_file(&destination, data)?;
            progress("install", index as u64 + 1, Some(total));
        }
        Ok(())
    };
    if let Err(error) = write() {
        let _ = remove_staging(&staging);
        return Err(failed("write the add-in", &error));
    }

    // Downloads and staging can take long enough for an export to start or another
    // installer to put a newer copy in place. Recheck before touching the working copy.
    if agent(target.home).is_busy() {
        let _ = remove_staging(&staging);
        return Err(InstallError::Refused(
            "Fusion is exporting right now. Wait until the export has finished, then try again."
                .into(),
        ));
    }
    if let Err(error) = check_plan(target, expected_version) {
        let _ = remove_staging(&staging);
        return Err(error);
    }
    let running = matches!(agent(target.home), Agent::Running { .. });
    let installed_path = addins.join(ADDIN_NAME);
    let backup = addins.join(BACKUP);
    let had_old = installed(addins).is_some();
    if had_old {
        // Keep the rollback on the same volume. Copying to another disk must never
        // remove files from the only working copy.
        if let Err(error) = rename(&installed_path, &backup) {
            let _ = remove_staging(&staging);
            return Err(failed("move the old add-in aside", &error));
        }
    }
    if let Err(error) = rename(&staging, &installed_path) {
        if had_old {
            if let Err(restore_error) = rename(&backup, &installed_path) {
                let _ = remove_staging(&staging);
                return Err(failed("restore the previous add-in", &restore_error));
            }
        }
        let _ = remove_staging(&staging);
        return Err(failed("put the new add-in in place", &error));
    }
    let previous = if had_old {
        let label = read_version(&backup.join(STAMP))
            .or_else(|| read_version(&backup.join(MANIFEST)))
            .unwrap_or_else(|| "unknown".into());
        // A failed archive is retried on the next run; the rollback stays intact.
        move_aside(&backup, target.previous_dir, &label).ok()
    } else {
        None
    };
    prune_previous(target.previous_dir);
    Ok(Done {
        installed: installed_path,
        version: expected_version.to_owned(),
        previous,
        restart_fusion: running,
        built_in_instead: false,
    })
}

fn checked_files(
    bytes: &[u8],
    expected_sha256: &str,
    expected_version: &str,
) -> Result<Vec<(PathBuf, Vec<u8>)>, InstallError> {
    let digest = hex(&Sha256::digest(bytes));
    if digest != expected_sha256 {
        return Err(InstallError::Refused(
            "The downloaded add-in did not match its published checksum, so it was not installed. Try again later.".into(),
        ));
    }
    let files = read_addin(bytes)?;
    let zip_version = files
        .iter()
        .find(|(path, _)| path == Path::new(MANIFEST))
        .and_then(|(_, data)| serde_json::from_slice::<serde_json::Value>(data).ok())
        .and_then(|v| v.get("version").and_then(|v| v.as_str()).map(str::to_owned));
    if zip_version.as_deref() != Some(expected_version) {
        return Err(InstallError::Refused(
            "The downloaded add-in is not the version its release names, so it was not installed. Check for the add-in again and retry later.".into(),
        ));
    }

    Ok(files)
}

/// A sibling backup means a swap was interrupted. Restore it if the target
/// is absent; otherwise the swap finished and the backup can be archived.
fn recover(target: &Target) -> std::io::Result<()> {
    let backup = target.addins.join(BACKUP);
    if backup.exists() {
        let destination = target.addins.join(ADDIN_NAME);
        // A dangling developer link still owns this path. Do not try to replace it
        // with the rollback just because its checkout is temporarily unavailable.
        let absent = match fs::symlink_metadata(&destination) {
            Ok(_) => false,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
            Err(error) => return Err(error),
        };
        if absent {
            fs::rename(&backup, &destination)?;
        } else {
            let label = read_version(&backup.join(MANIFEST)).unwrap_or_else(|| "unknown".into());
            move_aside(&backup, target.previous_dir, &label)?;
        }
    }
    remove_staging(&target.addins.join(STAGING))
}

fn failed(what: &str, error: &std::io::Error) -> InstallError {
    let advice = if error.kind() == std::io::ErrorKind::PermissionDenied {
        " Close Fusion and try again. Check that the add-ins folder is writable."
    } else {
        " Check free disk space and that the add-ins folder is writable, then try again."
    };
    InstallError::Failed(format!("CAD Lifeboat could not {what}: {error}.{advice}"))
}

/// The files of `<top>/FusionBulkExport/` in the zip, as (path relative to that folder, bytes).
fn read_addin(bytes: &[u8]) -> Result<Vec<(PathBuf, Vec<u8>)>, InstallError> {
    let bad = |why: &str| {
        InstallError::Refused(format!("The add-in download is damaged, so it was not installed. Check for the add-in and try again. ({why})"))
    };
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| bad("not a zip"))?;
    let mut files = Vec::new();
    let mut unpacked: u64 = 0;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|_| bad("unreadable entry"))?;
        if entry.is_dir() {
            continue;
        }
        // zip resolves `..` (with either slash) inside the archive, so a name that climbs out of
        // the add-in folder would come back as a harmless-looking path; refuse it outright.
        let name = entry.name().map_err(|_| bad("unreadable entry"))?;
        if name.split(['/', '\\']).any(|part| part == "..") {
            return Err(bad("a path outside its folder"));
        }
        let Some(path) = entry.enclosed_name() else {
            return Err(bad("a path outside its folder"));
        };
        let parts: Vec<Component> = path.components().collect();
        // <top>/FusionBulkExport/<rest...>
        if parts.len() < 3 || parts[1].as_os_str() != ADDIN_NAME {
            continue;
        }
        if !parts.iter().all(|c| matches!(c, Component::Normal(_))) {
            return Err(bad("a path outside its folder"));
        }
        let relative: PathBuf = parts[2..].iter().collect();
        unpacked += entry.size();
        if unpacked > MAX_UNPACKED_BYTES {
            return Err(bad("too large"));
        }
        let mut data = Vec::with_capacity(entry.size() as usize);
        entry
            .read_to_end(&mut data)
            .map_err(|_| bad("unreadable entry"))?;
        files.push((relative, data));
    }
    if !files.iter().any(|(path, _)| path == Path::new(MANIFEST)) {
        return Err(bad("no add-in in it"));
    }
    // The published checksum covers the archive; only the entry point Fusion runs is required, so a
    // future release may add or rename modules.
    if !files
        .iter()
        .any(|(path, data)| path == Path::new("FusionBulkExport.py") && !data.is_empty())
    {
        return Err(bad("incomplete add-in folder"));
    }
    Ok(files)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// Crash leftovers belong to this installer. Clear their read-only flags without
// following links or changing permissions on the working add-in.
fn remove_staging(path: &Path) -> std::io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if meta.file_type().is_symlink() {
        return remove(path);
    }
    let mut permissions = meta.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let access = if meta.is_dir() { 0o700 } else { 0o200 };
        permissions.set_mode(permissions.mode() | access);
    }
    // Windows: clears the read-only attribute (no world-writable bits there).
    #[cfg(not(unix))]
    #[allow(clippy::permissions_set_readonly_false)]
    {
        permissions.set_readonly(false);
    }
    fs::set_permissions(path, permissions)?;
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            remove_staging(&entry?.path())?;
        }
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

fn remove(path: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
    }
}

/// Move the installed folder into `previous_dir/FusionBulkExport-<version>-<unix time>`.
fn move_aside(installed: &Path, previous_dir: &Path, version: &str) -> std::io::Result<PathBuf> {
    fs::create_dir_all(previous_dir)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let safe: String = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut destination = previous_dir.join(format!("{ADDIN_NAME}-{safe}-{stamp}"));
    let mut n = 1;
    while destination.exists() {
        destination = previous_dir.join(format!("{ADDIN_NAME}-{safe}-{stamp}-{n}"));
        n += 1;
    }
    move_dir(installed, &destination)?;
    Ok(destination)
}

/// Rename, or copy and remove when the two are on different disks.
fn move_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            if let Err(e) = copy_dir(from, to) {
                let _ = remove(to);
                return Err(e);
            }
            fs::remove_dir_all(from)
        }
        Err(e) => Err(e),
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let destination = to.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &destination)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), destination)?;
        }
    }
    Ok(())
}

/// Keep the newest KEEP_PREVIOUS old copies.
fn prune_previous(previous_dir: &Path) {
    let Ok(entries) = fs::read_dir(previous_dir) else {
        return;
    };
    let mut old: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(&format!("{ADDIN_NAME}-"))
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    old.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    for (_, path) in old.into_iter().skip(KEEP_PREVIOUS) {
        let _ = remove(&path);
    }
}

// ---------------------------------------------------------------------------------------------
// The network

#[cfg(feature = "net")]
pub struct NetHttp {
    agent: ureq::Agent,
}

#[cfg(feature = "net")]
impl NetHttp {
    pub fn new() -> NetHttp {
        let agent = download_agent(true);
        NetHttp { agent }
    }
}

// Keep redirects and error responses visible so the application can validate them.
#[cfg(feature = "net")]
fn download_agent(environment_proxy: bool) -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(if environment_proxy {
            ureq::Proxy::try_from_env()
        } else {
            None
        })
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(1800)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .user_agent(concat!("Lifeboat/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

#[cfg(feature = "net")]
fn checked_status(
    response: ureq::http::Response<ureq::Body>,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    let code = response.status().as_u16();
    if code >= 400 {
        Err(status_error(code, &response))
    } else {
        Ok(response)
    }
}

#[cfg(feature = "net")]
fn connection_error(error: ureq::Error) -> String {
    let kind = match error {
        ureq::Error::HostNotFound => "Dns Failed",
        ureq::Error::ConnectionFailed => "Connection Failed",
        ureq::Error::Io(ref e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
            "Connection Failed"
        }
        ureq::Error::BadUri(_) | ureq::Error::Http(_) => "Bad URL",
        ureq::Error::InvalidProxyUrl => "Malformed proxy",
        ureq::Error::ConnectProxyFailed(_) => "Proxy failed to connect",
        _ => "Network Error",
    };
    format!("no connection ({kind})")
}

#[cfg(feature = "net")]
impl Default for NetHttp {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(feature = "net")]
impl Http for NetHttp {
    fn get(
        &self,
        url: &str,
        limit: usize,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Vec<u8>, String> {
        if !github_url(url) {
            return Err("downloads require an HTTPS GitHub URL".into());
        }
        let mut current = url.to_owned();
        let mut response = None;
        let deadline = std::time::Instant::now() + Duration::from_secs(1800);
        for hop in 0..=5 {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err("the GitHub download timed out".into());
            }
            let host = current[8..].split('/').next().unwrap_or_default();
            let exclusions = std::env::var("NO_PROXY")
                .or_else(|_| std::env::var("no_proxy"))
                .unwrap_or_default();
            let direct = download_agent(false);
            let agent = if bypass_proxy(host, &exclusions) {
                &direct
            } else {
                &self.agent
            };
            let reply = agent
                .get(&current)
                .config()
                .timeout_global(Some(remaining))
                .build()
                .header("Accept-Encoding", "identity")
                .header(
                    "Accept",
                    if current.starts_with("https://api.github.com/") {
                        "application/vnd.github+json"
                    } else {
                        "*/*"
                    },
                )
                .call()
                .map_err(connection_error)?;
            let reply = checked_status(reply)?;
            if matches!(reply.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                if hop == 5 {
                    return Err("too many GitHub redirects".into());
                }
                let location = reply
                    .headers()
                    .get("Location")
                    .and_then(|v| v.to_str().ok())
                    .ok_or("GitHub redirect has no location")?;
                let next = if location.starts_with('/') && !location.starts_with("//") {
                    let authority = current[8..].split('/').next().unwrap_or_default();
                    format!("https://{authority}{location}")
                } else {
                    location.to_owned()
                };
                if !github_url(&next) {
                    return Err("redirects require an HTTPS GitHub URL".into());
                }
                current = next;
            } else {
                response = Some(reply);
                break;
            }
        }
        read_download(response.ok_or("GitHub redirect failed")?, limit, progress)
    }
}

#[cfg(feature = "net")]
fn bypass_proxy(host: &str, exclusions: &str) -> bool {
    exclusions.split(',').any(|entry| {
        let entry = entry.trim().strip_suffix(":443").unwrap_or(entry.trim());
        let entry = entry.trim_start_matches('.');
        entry == "*"
            || (!entry.is_empty()
                && (host.eq_ignore_ascii_case(entry)
                    || host
                        .to_ascii_lowercase()
                        .ends_with(&format!(".{}", entry.to_ascii_lowercase()))))
    })
}

#[cfg(feature = "net")]
fn github_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    matches!(
        host,
        "github.com"
            | "api.github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
            | "github-releases.githubusercontent.com"
    )
}

#[cfg(feature = "net")]
fn status_error(code: u16, response: &ureq::http::Response<ureq::Body>) -> String {
    if code == 429
        || (code == 403
            && response
                .headers()
                .get("X-RateLimit-Remaining")
                .and_then(|v| v.to_str().ok())
                == Some("0"))
    {
        let retry = response
            .headers()
            .get("Retry-After")
            .and_then(|v| v.to_str().ok())
            .map(|s| format!(" Retry after {s}."))
            .unwrap_or_default();
        return format!("GitHub rate limit reached.{retry} Try again later.");
    }
    format!("GitHub answered {code}")
}

#[cfg(feature = "net")]
fn read_download(
    response: ureq::http::Response<ureq::Body>,
    limit: usize,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Vec<u8>, String> {
    if response
        .headers()
        .get("Content-Encoding")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| !v.eq_ignore_ascii_case("identity"))
    {
        return Err("GitHub sent an unsupported content encoding".into());
    }
    let total = response
        .headers()
        .get("Content-Length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if total.map(|t| t > limit as u64).unwrap_or(false) {
        return Err("the file is larger than expected".into());
    }
    let mut reader = response.into_body().into_reader().take(limit as u64 + 1);
    let mut data = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut chunk)
            .map_err(|e| format!("the connection dropped ({e})"))?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..n]);
        if data.len() > limit {
            return Err("the file is larger than expected".into());
        }
        progress(data.len() as u64, total);
    }
    if total.is_some_and(|total| total != data.len() as u64) {
        return Err("the GitHub download was incomplete".into());
    }
    Ok(data)
}

#[cfg(test)]
mod regression_tests {
    use super::*;
    #[cfg(feature = "net")]
    fn local_response(wire: &str) -> ureq::http::Response<ureq::Body> {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let wire = wire.to_owned();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            stream.write_all(wire.as_bytes()).unwrap();
        });
        let response = download_agent(false)
            .get(format!("http://{address}/"))
            .call()
            .unwrap();
        server.join().unwrap();
        response
    }

    #[cfg(feature = "net")]
    #[test]
    fn download_body_preserves_bytes_and_progress() {
        let response = local_response("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello");
        let mut progress = Vec::new();
        assert_eq!(
            read_download(response, 5, &mut |n, total| progress.push((n, total))).unwrap(),
            b"hello"
        );
        assert_eq!(progress.last(), Some(&(5, Some(5))));
        assert_eq!(
            connection_error(ureq::Error::HostNotFound),
            "no connection (Dns Failed)"
        );
    }

    #[cfg(feature = "net")]
    #[test]
    fn download_status_and_redirects_remain_visible() {
        for code in [403, 404, 429, 500] {
            let response = local_response(&format!(
                "HTTP/1.1 {code} Error\r\nContent-Length: 0\r\n\r\n"
            ));
            let expected = if code == 429 {
                "GitHub rate limit reached. Try again later.".to_owned()
            } else {
                format!("GitHub answered {code}")
            };
            assert_eq!(checked_status(response).unwrap_err(), expected);
        }
        let response =
            local_response("HTTP/1.1 302 Found\r\nLocation: /next\r\nContent-Length: 0\r\n\r\n");
        assert_eq!(checked_status(response).unwrap().status().as_u16(), 302);
    }

    #[cfg(feature = "net")]
    #[test]
    fn download_response_limits_encoding_and_rate_limits() {
        let read = |headers: &str, body: &str, limit| {
            let response = local_response(&format!(
                "HTTP/1.1 200 OK\r\n{headers}Connection: close\r\n\r\n{body}"
            ));
            read_download(response, limit, &mut |_, _| {})
        };
        assert!(read("Content-Encoding: gzip\r\n", "compressed", 100)
            .unwrap_err()
            .contains("encoding"));
        assert!(read("Content-Length: 20\r\n", "short", 100).is_err());
        assert!(read("", "12345", 4).is_err());
        for (code, header) in [(403, "X-RateLimit-Remaining: 0"), (429, "Retry-After: 60")] {
            let response = local_response(&format!(
                "HTTP/1.1 {code} Error\r\n{header}\r\nContent-Length: 0\r\n\r\n"
            ));
            assert!(status_error(code, &response).contains("rate limit"));
        }
        assert!(bypass_proxy("api.github.com", ".github.com:443"));
        assert!(!bypass_proxy("api.github.com", "hub.com"));
        assert!(github_url("https://objects.githubusercontent.com/asset"));
    }

    // Keep production URL restrictions intact: only the test transport uses loopback.
    #[cfg(feature = "net")]
    struct LocalHttp {
        wire: String,
    }

    #[cfg(feature = "net")]
    impl Http for LocalHttp {
        fn get(
            &self,
            _: &str,
            limit: usize,
            progress: &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<Vec<u8>, String> {
            let response = local_response(&self.wire);
            if !response.status().is_success() {
                return Err(status_error(response.status().as_u16(), &response));
            }
            read_download(response, limit, progress)
        }
    }

    #[cfg(feature = "net")]
    #[test]
    fn local_portal_and_disconnected_feed_offer_working_builtin() {
        for wire in [
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n",
            "HTTP/1.1 200 OK\r\nContent-Length: 18\r\n\r\n<html>login</html>",
            "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nshort",
        ] {
            let http = LocalHttp { wire: wire.into() };
            let offer = choose_offer(&http);
            assert_eq!(offer.source, Source::BuiltIn);
            let note = offer.note.as_ref().unwrap();
            assert!(note.contains("built"), "{note}");
            assert!(!note.contains("line 1"), "parser detail: {note}");
            let dir = tempfile::tempdir().unwrap();
            let target = Target {
                addins: &dir.path().join("AddIns"),
                home: dir.path(),
                previous_dir: &dir.path().join("previous"),
            };
            let done = install_offer(&http, &offer, &target, &mut |_, _, _| {}).unwrap();
            assert_eq!(done.version, BUILTIN_VERSION);
            assert!(done.installed.join("FusionBulkExport.py").is_file());
        }
    }

    #[cfg(feature = "net")]
    #[test]
    fn local_old_and_future_protocol_releases_install_builtin() {
        for (version, protocol) in [("0.0.1", 1), ("99.0.0", 999)] {
            let body = serde_json::json!({
                "version": version, "protocol": protocol,
                "sha256": BUILTIN_SHA256,
                "zip_url": format!("{DOWNLOAD_PREFIX}v{version}/FusionBulkExport-{version}.zip")
            })
            .to_string();
            let http = LocalHttp {
                wire: format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                ),
            };
            let offer = choose_offer(&http);
            assert_eq!(offer.source, Source::BuiltIn);
            let dir = tempfile::tempdir().unwrap();
            let target = Target {
                addins: &dir.path().join("AddIns"),
                home: dir.path(),
                previous_dir: &dir.path().join("previous"),
            };
            assert_eq!(
                install_offer(&http, &offer, &target, &mut |_, _, _| {})
                    .unwrap()
                    .version,
                BUILTIN_VERSION
            );
        }
    }

    #[cfg(feature = "net")]
    #[test]
    fn local_bad_asset_installs_builtin() {
        for wire in [
            "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nshort",
            "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nwrong",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let addins = dir.path().join("AddIns");
            let old = addins.join(ADDIN_NAME);
            fs::create_dir_all(&old).unwrap();
            fs::write(old.join(MANIFEST), br#"{"version":"0.0.1"}"#).unwrap();
            fs::write(old.join("FusionBulkExport.py"), b"working copy").unwrap();
            let target = Target {
                addins: &addins,
                home: dir.path(),
                previous_dir: &dir.path().join("previous"),
            };
            let mut offer = Offer::built_in(None);
            offer.zip_url = Some(format!("{DOWNLOAD_PREFIX}asset.zip"));
            let http = LocalHttp { wire: wire.into() };
            let done = install_offer(&http, &offer, &target, &mut |_, _, _| {}).unwrap();
            assert_eq!(done.version, BUILTIN_VERSION);
            assert!(old.join("FusionBulkExport.py").is_file());
            assert!(!addins.join(STAGING).exists());
        }
    }

    #[test]
    fn a_failed_download_keeps_an_installed_copy_as_new_as_the_built_in_one() {
        for version in [BUILTIN_VERSION, "98.0.0"] {
            let dir = tempfile::tempdir().unwrap();
            let addins = dir.path().join("AddIns");
            let old = addins.join(ADDIN_NAME);
            fs::create_dir_all(&old).unwrap();
            fs::write(old.join(MANIFEST), format!(r#"{{"version":"{version}"}}"#)).unwrap();
            let target = Target {
                addins: &addins,
                home: dir.path(),
                previous_dir: &dir.path().join("previous"),
            };
            let mut offer = Offer::built_in(None);
            offer.version = "99.0.0".into();
            offer.zip_url = Some(format!("{DOWNLOAD_PREFIX}asset.zip"));
            let error =
                install_offer(&LocalOffline, &offer, &target, &mut |_, _, _| {}).unwrap_err();
            assert!(
                error.to_string().contains("The download did not finish"),
                "{error}"
            );
            assert_eq!(
                installed(&addins).unwrap().version.as_deref(),
                Some(version)
            );
        }
    }

    #[test]
    fn unwritable_staging_keeps_working_install() {
        let dir = tempfile::tempdir().unwrap();
        let addins = dir.path().join("AddIns");
        let old = addins.join(ADDIN_NAME);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(MANIFEST), br#"{"version":"0.0.1"}"#).unwrap();
        fs::write(old.join("FusionBulkExport.py"), b"working entry").unwrap();
        let target = Target {
            addins: &addins,
            home: dir.path(),
            previous_dir: &dir.path().join("previous"),
        };
        let files = checked_files(BUILTIN_ZIP, BUILTIN_SHA256, BUILTIN_VERSION).unwrap();
        // Inject permission denial so this also exercises the failure when run as root.
        let error = install_files(
            files,
            BUILTIN_VERSION,
            &target,
            &mut |_, _, _| {},
            &|from, to| fs::rename(from, to),
            &|_, _| Err(std::io::ErrorKind::PermissionDenied.into()),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("writable"), "{error}");
        assert_eq!(error.lines().count(), 1);
        assert_eq!(
            fs::read(old.join("FusionBulkExport.py")).unwrap(),
            b"working entry"
        );
        assert_eq!(
            installed(&addins).unwrap().version.as_deref(),
            Some("0.0.1")
        );
        assert!(!addins.join(STAGING).exists());
        assert!(!target.previous_dir.exists());
    }

    #[test]
    fn full_disk_cleans_partial_files_and_builtin_can_be_retried() {
        let dir = tempfile::tempdir().unwrap();
        let addins = dir.path().join("AddIns");
        let target = Target {
            addins: &addins,
            home: dir.path(),
            previous_dir: &dir.path().join("previous"),
        };
        let files = checked_files(BUILTIN_ZIP, BUILTIN_SHA256, BUILTIN_VERSION).unwrap();
        let error = install_files(
            files,
            BUILTIN_VERSION,
            &target,
            &mut |_, _, _| {},
            &|from, to| fs::rename(from, to),
            &|path, _| {
                fs::write(path, b"partial")?;
                Err(std::io::Error::other("disk full"))
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("free disk space"));
        assert!(!addins.join(STAGING).exists());
        assert!(!addins.join(ADDIN_NAME).exists());
        install_offer(
            &LocalOffline,
            &Offer::built_in(None),
            &target,
            &mut |_, _, _| {},
        )
        .unwrap();
    }

    #[test]
    fn missing_addins_and_crash_staging_are_repaired() {
        for partial in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let addins = dir.path().join("AddIns");
            if partial {
                fs::create_dir_all(addins.join(STAGING)).unwrap();
                fs::write(addins.join(STAGING).join("partial"), b"unfinished").unwrap();
            }
            let target = Target {
                addins: &addins,
                home: dir.path(),
                previous_dir: &dir.path().join("previous"),
            };
            install_offer(
                &LocalOffline,
                &Offer::built_in(None),
                &target,
                &mut |_, _, _| {},
            )
            .unwrap();
            assert_eq!(
                installed(&addins).unwrap().version.as_deref(),
                Some(BUILTIN_VERSION)
            );
            assert!(addins
                .join(ADDIN_NAME)
                .join("FusionBulkExport.py")
                .is_file());
            assert!(!addins.join(STAGING).exists());
        }
    }

    #[test]
    fn checksum_failure_falls_back_without_network_features() {
        struct CorruptDownload;
        impl Http for CorruptDownload {
            fn get(
                &self,
                _: &str,
                _: usize,
                _: &mut dyn FnMut(u64, Option<u64>),
            ) -> Result<Vec<u8>, String> {
                Ok(b"corrupt archive".to_vec())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let addins = dir.path().join("AddIns");
        let target = Target {
            addins: &addins,
            home: dir.path(),
            previous_dir: &dir.path().join("previous"),
        };
        let mut offer = Offer::built_in(None);
        offer.zip_url = Some(format!("{DOWNLOAD_PREFIX}asset.zip"));
        let done = install_offer(&CorruptDownload, &offer, &target, &mut |_, _, _| {}).unwrap();
        assert!(done.built_in_instead);
        assert_eq!(done.version, BUILTIN_VERSION);
        assert!(done.installed.join("FusionBulkExport.py").is_file());
    }

    #[test]
    fn failed_swap_restores_complete_old_copy() {
        let dir = tempfile::tempdir().unwrap();
        let addins = dir.path().join("AddIns");
        let old = addins.join(ADDIN_NAME);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(MANIFEST), br#"{"version":"0.0.1"}"#).unwrap();
        fs::write(old.join("FusionBulkExport.py"), b"working entry").unwrap();
        let target = Target {
            addins: &addins,
            home: dir.path(),
            previous_dir: &dir.path().join("previous"),
        };
        let error = install_zip_with_rename(
            BUILTIN_ZIP,
            BUILTIN_SHA256,
            BUILTIN_VERSION,
            &target,
            &mut |_, _, _| {},
            &|from, to| {
                if from == addins.join(STAGING) {
                    Err(std::io::ErrorKind::PermissionDenied.into())
                } else {
                    fs::rename(from, to)
                }
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("Close Fusion"));
        assert_eq!(
            fs::read(old.join("FusionBulkExport.py")).unwrap(),
            b"working entry"
        );
        assert!(!addins.join(BACKUP).exists());
        assert!(!addins.join(STAGING).exists());
    }

    #[cfg(unix)]
    #[test]
    fn developer_links_are_preserved_even_with_crash_backup() {
        for dangling in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let addins = dir.path().join("AddIns");
            let checkout = dir.path().join("checkout");
            if !dangling {
                fs::create_dir(&checkout).unwrap();
                fs::write(checkout.join("FusionBulkExport.py"), b"developer entry").unwrap();
            }
            fs::create_dir_all(addins.join(BACKUP)).unwrap();
            fs::write(
                addins.join(BACKUP).join(MANIFEST),
                br#"{"version":"0.0.1"}"#,
            )
            .unwrap();
            std::os::unix::fs::symlink(&checkout, addins.join(ADDIN_NAME)).unwrap();
            let target = Target {
                addins: &addins,
                home: dir.path(),
                previous_dir: &dir.path().join("previous"),
            };
            let error = install_offer(
                &LocalOffline,
                &Offer::built_in(None),
                &target,
                &mut |_, _, _| {},
            )
            .unwrap_err();
            assert!(error.to_string().contains("developer"), "{error}");
            assert_eq!(fs::read_link(addins.join(ADDIN_NAME)).unwrap(), checkout);
            if !dangling {
                assert_eq!(
                    fs::read(checkout.join("FusionBulkExport.py")).unwrap(),
                    b"developer entry"
                );
            }
        }
    }

    #[test]
    fn full_disk_during_update_keeps_old_entry_and_newer_copy_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let addins = dir.path().join("AddIns");
        let old = addins.join(ADDIN_NAME);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(MANIFEST), br#"{"version":"0.0.1"}"#).unwrap();
        fs::write(old.join("FusionBulkExport.py"), b"working entry").unwrap();
        let target = Target {
            addins: &addins,
            home: dir.path(),
            previous_dir: &dir.path().join("previous"),
        };
        let files = checked_files(BUILTIN_ZIP, BUILTIN_SHA256, BUILTIN_VERSION).unwrap();
        assert!(install_files(
            files,
            BUILTIN_VERSION,
            &target,
            &mut |_, _, _| {},
            &|from, to| fs::rename(from, to),
            &|path, _| {
                fs::write(path, b"partial")?;
                Err(std::io::Error::other("disk full"))
            }
        )
        .is_err());
        assert_eq!(
            fs::read(old.join("FusionBulkExport.py")).unwrap(),
            b"working entry"
        );
        assert!(!addins.join(STAGING).exists());
        fs::write(old.join(MANIFEST), br#"{"version":"999.0.0"}"#).unwrap();
        let error = install_offer(
            &LocalOffline,
            &Offer::built_in(None),
            &target,
            &mut |_, _, _| {},
        )
        .unwrap_err();
        assert!(error.to_string().contains("newer version"));
        assert_eq!(
            fs::read(old.join("FusionBulkExport.py")).unwrap(),
            b"working entry"
        );
        assert_eq!(
            installed(&addins).unwrap().version.as_deref(),
            Some("999.0.0")
        );
    }

    struct LocalOffline;
    impl Http for LocalOffline {
        fn get(
            &self,
            _: &str,
            _: usize,
            _: &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<Vec<u8>, String> {
            Err("no connection".into())
        }
    }

    #[test]
    fn locked_files_explain_how_to_retry() {
        let error = failed(
            "move the old add-in aside",
            &std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        );
        assert!(error.to_string().contains("Close Fusion and try again"));
        let dir = tempfile::tempdir().unwrap();
        let addins = dir.path().join("AddIns");
        let old = addins.join(ADDIN_NAME);
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join(MANIFEST), br#"{"version":"0.4.2"}"#).unwrap();
        fs::write(old.join("FusionBulkExport.py"), b"old entry").unwrap();
        let target = Target {
            addins: &addins,
            home: dir.path(),
            previous_dir: &dir.path().join("previous"),
        };
        let result = install_zip_with_rename(
            BUILTIN_ZIP,
            BUILTIN_SHA256,
            BUILTIN_VERSION,
            &target,
            &mut |_, _, _| {},
            &|_, _| Err(std::io::ErrorKind::PermissionDenied.into()),
        )
        .unwrap_err();
        assert!(result.to_string().contains("Close Fusion and try again"));
        assert_eq!(
            fs::read(old.join("FusionBulkExport.py")).unwrap(),
            b"old entry"
        );
        assert_eq!(
            installed(&addins).unwrap().version.as_deref(),
            Some("0.4.2")
        );
    }

    #[test]
    fn future_heartbeat_requires_live_process() {
        let dir = tempfile::tempdir().unwrap();
        let agents = dir.path().join(".cad-export/agents");
        fs::create_dir_all(&agents).unwrap();
        fs::write(
            agents.join(AGENT_FILE),
            r#"{"updated":"2099-01-01T00:00:00Z","pid":1,"busy":"job"}"#,
        )
        .unwrap();
        assert_eq!(
            agent_at(dir.path(), SystemTime::now(), &|_| false),
            Agent::NotRunning
        );
    }

    #[test]
    fn invalid_timestamp_never_panics() {
        assert!(parse_utc("2026-01-01T00:00:NaNZ").is_none());
        assert!(parse_utc("2026-02-30T00:00:00Z").is_none());
        assert!(parse_utc("2026-01-01T00:00:60Z").is_none());
    }

    #[test]
    fn interrupted_swap_restores_old_before_preflight() {
        let dir = tempfile::tempdir().unwrap();
        let addins = dir.path().join("AddIns");
        let backup = addins.join(".FusionBulkExport-previous");
        fs::create_dir_all(&backup).unwrap();
        fs::write(backup.join(MANIFEST), r#"{"version":"9.0.0"}"#).unwrap();
        let target = Target {
            addins: &addins,
            home: dir.path(),
            previous_dir: &dir.path().join("previous"),
        };
        assert!(preflight(&target, "1.0.0").is_err());
        assert_eq!(
            installed(&addins).unwrap().version.as_deref(),
            Some("9.0.0")
        );
        assert!(!backup.exists());
        // Staging alone must not replace an installed newer version.
        fs::create_dir_all(addins.join(STAGING)).unwrap();
        fs::write(addins.join(STAGING).join("partial"), b"partial").unwrap();
        assert!(preflight(&target, "1.0.0").is_err());
        assert!(!addins.join(STAGING).exists());

        // The new rename completed, but the previous copy was not archived.
        fs::create_dir_all(&backup).unwrap();
        fs::write(backup.join(MANIFEST), r#"{"version":"8.0.0"}"#).unwrap();
        assert!(preflight(&target, "1.0.0").is_err());
        assert!(!backup.exists());
        assert_eq!(
            installed(&addins).unwrap().version.as_deref(),
            Some("9.0.0")
        );
        assert_eq!(fs::read_dir(target.previous_dir).unwrap().count(), 1);
    }
}

#[cfg(all(test, windows))]
mod windows_process_tests {
    use super::process_alive;

    #[test]
    fn current_process_is_alive() {
        assert!(process_alive(std::process::id()));
    }

    #[test]
    fn invalid_process_is_not_alive() {
        assert!(!process_alive(0));
        assert!(!process_alive(u32::MAX));
    }

    #[test]
    fn exited_process_is_not_alive() {
        let mut child = std::process::Command::new("cmd")
            .args(["/D", "/C", "exit 0"])
            .spawn()
            .expect("start child process");
        let pid = child.id();
        assert!(child.wait().expect("wait for child process").success());
        assert!(!process_alive(pid));
    }
}

#[cfg(test)]
mod malformed_job_files {
    use super::*;
    use serde_json::json;

    #[test]
    fn terminal_status_without_result_keeps_state_and_reason() {
        let temp = tempfile::tempdir().unwrap();
        let jobs = temp.path().join(".cad-export/jobs");
        fs::create_dir_all(&jobs).unwrap();
        for state in ["done", "failed", "canceled", "cancelled"] {
            let status = json!({"state": state, "reason": "output_unusable"});
            fs::write(jobs.join("terminal.status.json"), status.to_string()).unwrap();
            let found = latest_job_result(temp.path()).unwrap();
            assert_eq!(found.state.as_deref(), Some(state));
            assert_eq!(found.reason.as_deref(), Some("output_unusable"));
        }
    }

    #[test]
    fn unreadable_statuses_and_results_do_not_hide_good_results() {
        let temp = tempfile::tempdir().unwrap();
        let jobs = temp.path().join(".cad-export/jobs");
        fs::create_dir_all(&jobs).unwrap();
        let result = temp.path().join("good-result.json");
        fs::write(
            &result,
            "\u{feff}{\"counts\":{\"saved\":3},\"future\":true}",
        )
        .unwrap();
        let status =
            json!({"state":"done", "finished":"2026-12-01", "result":result, "future": []});
        fs::write(jobs.join("good.status.json"), format!("\u{feff}{status}")).unwrap();
        let bad_result = temp.path().join("bad-result.json");
        let newest = json!({"state":"done", "finished":"2026-12-02", "result":bad_result});
        fs::write(jobs.join("newest.status.json"), newest.to_string()).unwrap();
        for bad in [
            "",
            "{",
            "[]",
            r#"{"state":42,"result":false}"#,
            r#"{"counts":{"saved":1e9999}}"#,
            r#"{"counts":{"saved":-1}}"#,
            r#"{"counts":[]}"#,
        ] {
            fs::write(jobs.join("bad.status.json"), bad).unwrap();
            let result_bytes = if bad.contains("state") {
                r#"{"counts":false}"#
            } else {
                bad
            };
            fs::write(&bad_result, result_bytes).unwrap();
            let found = latest_job_result(temp.path()).unwrap();
            assert_eq!(found.counts.get("saved"), Some(&3), "{bad}");
        }
        // A result disappearing after its status was written is skipped too.
        let missing = json!({"state":"done", "finished":"2026-12-03", "result":temp.path().join("missing.json")});
        fs::write(jobs.join("missing.status.json"), missing.to_string()).unwrap();
        assert_eq!(
            latest_job_result(temp.path()).unwrap().counts.get("saved"),
            Some(&3)
        );
    }
}

#[cfg(all(test, windows))]
mod process_access_regressions {
    #[test]
    fn access_denied_does_not_mean_exited() {
        assert!(super::process_query_unclear(5));
        assert!(!super::process_query_unclear(87));
    }
}
