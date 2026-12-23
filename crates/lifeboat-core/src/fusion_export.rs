//! Start and stop a Fusion export, as a requester of the add-in's job protocol (its
//! docs/job-protocol.md): a job file in ~/.cad-export/jobs, and a .cancel file to stop it.
//!
//! A job is Lifeboat's own when its `requester` says so. Lifeboat keeps no other record, so a
//! restarted app finds its job again. Jobs of other programs are never changed or removed.

use crate::fusion::{agent_at, parse_utc, process_alive, Agent};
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

struct Ours {
    id: String,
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
        matches!(self.state(), "done" | "failed" | "canceled" | "cancelled")
    }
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
            if !is_ours(&jobs::read_job(&entry.path()).ok()?) {
                return None;
            }
            let status = jobs::read_job(&dir.join(format!("{id}.status.json"))).ok();
            Some(Ours { id, status })
        })
        .collect()
}

/// Lifeboat's job that waits or runs. A claimed job counts while its status is fresh, or while
/// the add-in says it runs a job: a crashed Fusion leaves "running" behind.
pub fn current(home: &Path) -> Option<Current> {
    current_at(home, SystemTime::now(), &process_alive)
}

pub fn current_at(home: &Path, now: SystemTime, alive: &dyn Fn(u32) -> bool) -> Option<Current> {
    let in_job = matches!(
        agent_at(home, now, alive),
        Agent::Running { busy: Some(busy), .. } if busy == "job"
    );
    let job = ours(home).into_iter().find(|job| {
        if job.is_final() {
            return false;
        }
        let Some(status) = &job.status else {
            return true;
        };
        let fresh = status["updated"]
            .as_str()
            .and_then(parse_utc)
            .is_some_and(|updated| {
                let age = now.duration_since(updated).unwrap_or_default();
                age < Duration::from_secs(60)
            });
        fresh || in_job
    })?;
    Some(Current {
        waiting: job.state() == "queued",
        stopping: jobs_dir(home).join(format!("{}.cancel", job.id)).exists(),
    })
}

/// Whether the running add-in's agent file says it takes export jobs that can be canceled.
fn takes_jobs(home: &Path) -> bool {
    let file = jobs::root(home)
        .join("agents")
        .join("fusion-bulk-export.json");
    let Some(agent) = jobs::read_regular(&file)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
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

/// Write a job that exports everything into `output`. `installed` is the version of the add-in
/// in Fusion's folder. An error is one sentence that says what to do.
pub fn start(home: &Path, installed: Option<&str>, output: &Path) -> Result<(), String> {
    start_at(home, installed, output, SystemTime::now(), &process_alive)
}

pub fn start_at(
    home: &Path,
    installed: Option<&str>,
    output: &Path,
    now: SystemTime,
    alive: &dyn Fn(u32) -> bool,
) -> Result<(), String> {
    if !output.is_absolute() {
        return Err(NO_FOLDER.into());
    }
    if installed.is_some_and(|v| version::compare(v, FIRST_WITH_JOBS).is_lt()) {
        return Err(TOO_OLD.into());
    }
    match agent_at(home, now, alive) {
        Agent::NotRunning => return Err(NOT_ON.into()),
        Agent::Running { busy: Some(_), .. } => return Err(BUSY.into()),
        Agent::Running { version: None, .. } => return Err(WAKING.into()),
        Agent::Running { .. } => {}
    }
    if !takes_jobs(home) {
        return Err(TOO_OLD.into());
    }
    if current_at(home, now, alive).is_some() {
        return Err(ALREADY.into());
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
    jobs::write_atomic(&dir.join(format!("{id}.json")), &job).map_err(|_| NOT_WRITTEN.to_string())
}

/// The protocol leaves it to the requester to delete its ended jobs. The newest one is kept:
/// the page shows its result.
fn remove_old(home: &Path) {
    let mut ended: Vec<(String, String)> = ours(home)
        .into_iter()
        .filter(Ours::is_final)
        .map(|job| {
            let finished = job.status.as_ref().and_then(|s| s["finished"].as_str());
            (finished.unwrap_or_default().to_owned(), job.id)
        })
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
