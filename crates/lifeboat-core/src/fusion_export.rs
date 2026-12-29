//! Start and stop a Fusion export, as a requester of the add-in's job protocol (its
//! docs/job-protocol.md): a job file in ~/.cad-export/jobs, and a .cancel file to stop it.
//!
//! A job is Lifeboat's own when its `requester` says so. Lifeboat keeps no other record, so a
//! restarted app finds its job again. Jobs of other programs are never changed or removed.

use crate::fusion::{agent_at, parse_utc, process_alive, Agent};
use crate::schedule::Outcome;
use crate::{jobs, version};
use serde::Serialize;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The start of `requester` in every job Lifeboat writes.
pub const REQUESTER: &str = "CAD Lifeboat";
/// The first add-in release that takes jobs from other programs.
const FIRST_WITH_JOBS: &str = "0.4.0";

const NOT_ON: &str = "Open Fusion and switch on the FusionBulkExport add-in (the steps are on this page), then click Start export again.";
const TOO_OLD: &str = "Update the add-in with the button on this page, quit Fusion and open it again, then click Start export.";
const BUSY: &str =
    "Fusion is already exporting, so wait for that export to finish, then click Start export again.";
const WAKING: &str = "Click Start export again in a few seconds.";
const ALREADY: &str = "An export you started here is already waiting for Fusion or running.";
const NO_FOLDER: &str = "Choose a folder for the export, then click Start export.";
const NOT_WRITTEN: &str = "CAD Lifeboat could not write to the .cad-export folder in your home folder, so check that you can write there.";

/// Lifeboat's export that has not ended yet.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Current {
    /// Fusion has not started it.
    pub waiting: bool,
    /// Stop was asked for.
    pub stopping: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stopped {
    /// Fusion had not taken the job, so no export will run.
    pub withdrawn: bool,
}

pub fn is_ours(job: &Value) -> bool {
    job["requester"]
        .as_str()
        .is_some_and(|r| r.starts_with(REQUESTER))
}

fn jobs_dir(home: &Path) -> PathBuf {
    jobs::root(home).join("jobs")
}

/// Whether a new export can start right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    /// Fusion is closed, or the add-in is not switched on: its file tells no difference.
    Off,
    /// Fusion exports.
    Busy,
    /// An export of Lifeboat waits for Fusion or runs.
    Ours,
    /// The add-in's file is being rewritten: nothing is known this time.
    Unclear,
    /// The add-in takes no jobs that can be stopped.
    TooOld,
}

/// The reason code of an export that ran to its end but could not save everything.
pub const FAILURES: &str = "failures";
/// The reason code of an export that could not read every folder or tool library.
pub const UNREAD: &str = "unread";
/// The reason code of an export whose Fusion was closed or crashed.
pub const LOST: &str = "lost";

/// How an export ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Ended {
    pub outcome: Outcome,
    /// With `Failed`: one of the codes above, or the add-in's own.
    pub reason: Option<String>,
    /// Seconds since 1970, if the add-in says when.
    pub at: Option<u64>,
}

impl Ended {
    /// Not stopped by a person or a problem, though some items may have failed.
    pub fn is_whole(&self) -> bool {
        self.outcome == Outcome::Done || matches!(self.reason.as_deref(), Some(FAILURES | UNREAD))
    }
}

/// One job of Lifeboat, whatever became of it.
#[derive(Debug, Clone, PartialEq)]
pub enum JobState {
    /// Fusion has not started it.
    Waiting,
    Running,
    /// Fusion was closed or crashed while it ran.
    Lost,
    Ended(Ended),
    /// Withdrawn before Fusion took it.
    Gone,
    /// Its status cannot be read this time: it is being written, or it is damaged.
    Unclear,
}

/// The newest export of everything that has ended.
#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
    pub id: String,
    pub output_dir: PathBuf,
    pub ended: Ended,
}

struct Ours {
    id: String,
    output_dir: PathBuf,
    /// Not only some of the designs.
    everything: bool,
    /// None until the add-in takes the job. An unreadable status counts as not yet written.
    status: Option<Value>,
}

impl Ours {
    fn state(&self) -> &str {
        self.status
            .as_ref()
            .and_then(|s| s["state"].as_str())
            .unwrap_or("queued")
    }

    fn is_final(&self) -> bool {
        self.status.as_ref().is_some_and(is_final)
    }

    fn finished(&self) -> &str {
        self.status
            .as_ref()
            .and_then(|s| s["finished"].as_str())
            .unwrap_or_default()
    }
}

fn is_final(status: &Value) -> bool {
    matches!(
        status["state"].as_str(),
        Some("done" | "failed" | "canceled" | "cancelled")
    )
}

/// What a final status says.
fn ended(status: &Value) -> Ended {
    let (outcome, reason) = match status["state"].as_str() {
        Some("done") if status["counts"]["failed"].as_u64().unwrap_or(0) > 0 => {
            (Outcome::Failed, Some(FAILURES.to_owned()))
        }
        Some("done") if left_unread(status) => (Outcome::Failed, Some(UNREAD.to_owned())),
        Some("done") => (Outcome::Done, None),
        Some("failed") => {
            // Only a code is kept, never a text that could hold a name.
            let code = status["reason"].as_str().filter(|code| {
                (1..=40).contains(&code.len())
                    && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
            });
            (Outcome::Failed, Some(code.unwrap_or("error").to_owned()))
        }
        _ => (Outcome::Stopped, None),
    };
    let at = status["finished"]
        .as_str()
        .and_then(parse_utc)
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|since| since.as_secs());
    Ended {
        outcome,
        reason,
        at,
    }
}

/// Whether Fusion could not read every folder or tool library, so that designs may be missing. The
/// status does not count them. The result file does: `discovery_errors` and `tool_libraries` in
/// autorun.py of the built-in add-in.
pub(crate) fn left_unread(status: &Value) -> bool {
    let Some(result) = status["result"]
        .as_str()
        .map(Path::new)
        .filter(|path| path.is_absolute())
        .and_then(|path| jobs::read_job(path).ok())
    else {
        return false;
    };
    // The next export into the same folder writes its result over this one.
    let time = |value: &Value| value.as_str().and_then(parse_utc);
    let written = time(&result["finished"]);
    if written < time(&status["started"]) || written > time(&status["finished"]) {
        return false;
    }
    let libraries = &result["tool_libraries"];
    [
        &result["discovery_errors"],
        &libraries["failed"],
        &libraries["unreadable"],
    ]
    .iter()
    .any(|count| count.as_u64().is_some_and(|count| count > 0))
}

fn ours(home: &Path) -> Vec<Ours> {
    let dir = jobs_dir(home);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.ends_with(".status.json") {
                return None;
            }
            let id = name.strip_suffix(".json")?.to_owned();
            let job = jobs::read_job(&entry.path()).ok()?;
            if !is_ours(&job) {
                return None;
            }
            let status = jobs::read_job(&dir.join(format!("{id}.status.json"))).ok();
            Some(Ours {
                id,
                output_dir: PathBuf::from(job["output_dir"].as_str().unwrap_or_default()),
                everything: ["designs", "hubs", "projects", "folders"]
                    .iter()
                    .all(|part| job[*part].is_null()),
                status,
            })
        })
        .collect()
}

/// Lifeboat's job that waits or runs. A claimed job counts while its status is fresh, or while
/// the add-in says it runs a job: a crashed Fusion leaves "running" behind.
pub fn current(home: &Path) -> Option<Current> {
    current_at(home, SystemTime::now(), &process_alive)
}

/// The add-in says that it runs a job.
fn in_job(home: &Path, now: SystemTime, alive: &dyn Fn(u32) -> bool) -> bool {
    matches!(
        agent_at(home, now, alive),
        Agent::Running { busy: Some(busy), .. } if busy == "job"
    )
}

fn is_fresh(status: &Value, now: SystemTime) -> bool {
    status["updated"]
        .as_str()
        .and_then(parse_utc)
        .is_some_and(|updated| {
            let age = now.duration_since(updated).unwrap_or_default();
            age < Duration::from_secs(60)
        })
}

pub fn current_at(home: &Path, now: SystemTime, alive: &dyn Fn(u32) -> bool) -> Option<Current> {
    let in_job = in_job(home, now, alive);
    let job = ours(home).into_iter().find(|job| {
        if job.is_final() {
            return false;
        }
        let Some(status) = &job.status else {
            return true;
        };
        is_fresh(status, now) || in_job
    })?;
    Some(Current {
        waiting: job.state() == "queued",
        stopping: jobs_dir(home).join(format!("{}.cancel", job.id)).exists(),
    })
}

/// Whether the add-in wrote how this job ended. Unlike [`job_at`], it reads nothing in the output
/// folder, which may be a network folder that does not answer.
pub fn has_ended(home: &Path, id: &str) -> bool {
    jobs::read_job(&jobs_dir(home).join(format!("{id}.status.json")))
        .is_ok_and(|status| is_final(&status))
}

/// Whether only the result file in the output folder tells if this job saved everything
/// (`left_unread`). Like [`has_ended`], it reads nothing there. A job that failed, was stopped, or
/// has no result file needs no folder.
pub fn end_is_in_folder(home: &Path, id: &str) -> bool {
    jobs::read_job(&jobs_dir(home).join(format!("{id}.status.json"))).is_ok_and(|status| {
        status["state"] == "done"
            && status["counts"]["failed"].as_u64().unwrap_or(0) == 0
            && status["result"].is_string()
    })
}

/// What became of one job. `id` is one that [`start`] gave.
pub fn job_at(home: &Path, id: &str, now: SystemTime, alive: &dyn Fn(u32) -> bool) -> JobState {
    let dir = jobs_dir(home);
    let file = dir.join(format!("{id}.status.json"));
    if !file.exists() {
        return if dir.join(format!("{id}.json")).exists() {
            JobState::Waiting
        } else {
            JobState::Gone
        };
    }
    // The add-in names the job it runs: it may be another program's.
    let runs = || {
        in_job(home, now, alive)
            && agent_file(home)
                .is_none_or(|agent| agent["job"].as_str().is_none_or(|running| running == id))
    };
    let Ok(status) = jobs::read_job(&file) else {
        return if runs() {
            JobState::Running
        } else {
            JobState::Unclear
        };
    };
    if is_final(&status) {
        return JobState::Ended(ended(&status));
    }
    if status["state"] == "queued" {
        return JobState::Waiting;
    }
    if is_fresh(&status, now) || runs() {
        JobState::Running
    } else {
        JobState::Lost
    }
}

/// The export of everything into this folder that Fusion runs for Lifeboat now.
pub fn running_into(
    home: &Path,
    folder: &Path,
    now: SystemTime,
    alive: &dyn Fn(u32) -> bool,
) -> Option<String> {
    ours(home)
        .into_iter()
        .find(|job| {
            job.everything
                && job.output_dir == folder
                && job.state() == "running"
                && job_at(home, &job.id, now, alive) == JobState::Running
        })
        .map(|job| job.id)
}

/// The newest export of everything that ended, if its folder `is_there`: a file in it tells a part of
/// how it ended.
pub fn last_finished(home: &Path, is_there: &dyn Fn(&Path) -> bool) -> Option<Finished> {
    let job = ours(home)
        .into_iter()
        .filter(|job| job.everything && job.is_final())
        .max_by(|a, b| (a.finished(), &a.id).cmp(&(b.finished(), &b.id)))
        .filter(|job| is_there(&job.output_dir))?;
    let ended = ended(job.status.as_ref()?);
    Some(Finished {
        id: job.id,
        output_dir: job.output_dir,
        ended,
    })
}

/// The add-in's agent file as it stands.
fn agent_file(home: &Path) -> Option<Value> {
    let file = jobs::root(home)
        .join("agents")
        .join("fusion-bulk-export.json");
    let bytes = jobs::read_regular(&file).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Whether the running add-in's agent file says it takes export jobs that can be canceled.
fn takes_jobs(home: &Path) -> bool {
    let Some(agent) = agent_file(home) else {
        return false;
    };
    let has = |key: &str, wanted: Value| {
        agent[key]
            .as_array()
            .is_some_and(|list| list.contains(&wanted))
    };
    has("protocols", json!(1))
        && has("features", json!("export"))
        && has("features", json!("cancel"))
}

/// Whether [`start_at`] would write a job now. `installed` is the version of the add-in in
/// Fusion's folder.
pub fn readiness_at(
    home: &Path,
    installed: Option<&str>,
    now: SystemTime,
    alive: &dyn Fn(u32) -> bool,
) -> Readiness {
    if installed.is_some_and(|v| version::compare(v, FIRST_WITH_JOBS).is_lt()) {
        return Readiness::TooOld;
    }
    match agent_at(home, now, alive) {
        Agent::NotRunning => return Readiness::Off,
        Agent::Running { busy: Some(_), .. } => return Readiness::Busy,
        Agent::Running { version: None, .. } => return Readiness::Unclear,
        Agent::Running { .. } => {}
    }
    if !takes_jobs(home) {
        Readiness::TooOld
    } else if current_at(home, now, alive).is_some() {
        Readiness::Ours
    } else {
        Readiness::Ready
    }
}

/// Write a job that exports everything into `output`, and give its id. `installed` is the version
/// of the add-in in Fusion's folder. An error is one sentence that says what to do.
pub fn start(home: &Path, installed: Option<&str>, output: &Path) -> Result<String, String> {
    start_at(home, installed, output, SystemTime::now(), &process_alive)
}

pub fn start_at(
    home: &Path,
    installed: Option<&str>,
    output: &Path,
    now: SystemTime,
    alive: &dyn Fn(u32) -> bool,
) -> Result<String, String> {
    if !output.is_absolute() {
        return Err(NO_FOLDER.into());
    }
    match readiness_at(home, installed, now, alive) {
        Readiness::Ready => {}
        Readiness::Off => return Err(NOT_ON.into()),
        Readiness::Busy => return Err(BUSY.into()),
        Readiness::Ours => return Err(ALREADY.into()),
        Readiness::Unclear => return Err(WAKING.into()),
        Readiness::TooOld => return Err(TOO_OLD.into()),
    }
    let dir = jobs_dir(home);
    fs::create_dir_all(&dir).map_err(|_| NOT_WRITTEN.to_string())?;
    remove_old(home);
    let millis = now
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let id = format!("lifeboat-{millis}-{}", std::process::id());
    let job = json!({
        "protocol": 1,
        "id": id,
        "requested": jobs::iso(now),
        "requester": format!("{REQUESTER} {}", env!("CARGO_PKG_VERSION")),
        "action": "export",
        "output_dir": output,
    });
    jobs::write_atomic(&dir.join(format!("{id}.json")), &job)
        .map_err(|_| NOT_WRITTEN.to_string())?;
    Ok(id)
}

/// The protocol leaves it to the requester to delete its ended jobs. The newest one is kept:
/// the page shows its result.
fn remove_old(home: &Path) {
    let mut ended: Vec<(String, String)> = ours(home)
        .into_iter()
        .filter(Ours::is_final)
        .map(|job| (job.finished().to_owned(), job.id))
        .collect();
    ended.sort();
    ended.pop();
    let dir = jobs_dir(home);
    for (_, id) in ended {
        for end in ["json", "status.json", "cancel"] {
            let _ = fs::remove_file(dir.join(format!("{id}.{end}")));
        }
    }
}

/// Take back one job that Fusion has not started, so that it never runs later by surprise.
pub fn withdraw(home: &Path, id: &str) {
    let dir = jobs_dir(home);
    // The cancel file first: it also stops a job Fusion takes this very moment.
    let _ = fs::write(dir.join(format!("{id}.cancel")), b"");
    if !dir.join(format!("{id}.status.json")).exists() {
        let _ = fs::remove_file(dir.join(format!("{id}.json")));
    }
}

/// Ask Fusion to stop Lifeboat's export between two designs. A job Fusion has not taken is
/// withdrawn. Jobs of other programs are left alone.
pub fn stop(home: &Path) -> Result<Stopped, String> {
    let dir = jobs_dir(home);
    let mut withdrawn = false;
    for job in ours(home).into_iter().filter(|job| !job.is_final()) {
        let status = dir.join(format!("{}.status.json", job.id));
        // The cancel file first: it also stops a job Fusion takes this very moment.
        fs::write(dir.join(format!("{}.cancel", job.id)), b"")
            .map_err(|_| NOT_WRITTEN.to_string())?;
        if !status.exists() {
            fs::remove_file(dir.join(format!("{}.json", job.id)))
                .map_err(|_| NOT_WRITTEN.to_string())?;
            withdrawn = !status.exists();
        }
    }
    Ok(Stopped { withdrawn })
}
