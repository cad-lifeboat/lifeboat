//! How far an export is that was started with the button in Fusion, or from the command line.
//!
//! Such an export has no job file. The add-in reports it in the `progress` object of its agent
//! file (its docs/job-protocol.md, "Progress of a button export"). Each part is read on its own:
//! one that is missing or makes no sense counts as not reported, and the others still show.

use crate::fusion::{is_design_step, parse_utc, JobStep};
use serde::Serialize;
use serde_json::Value;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The add-in lists this in `features` when it reports the progress.
const FEATURE: &str = "button_progress";
/// More items or minutes than this is a mistake in the file.
const MAX_ITEMS: u64 = 100_000_000;
const MAX_MINUTES: f64 = 1_000_000.0;
const DAY: f64 = 86400.0;
/// The file may be written just after the clock was read here.
const AHEAD: Duration = Duration::from_secs(60);

/// Named like the parts of `JobProgress`, so that the page shows both the same way.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ButtonProgress {
    pub done: Option<u64>,
    /// Known only when the add-in lists everything first.
    pub total: Option<u64>,
    pub failed: Option<u64>,
    pub started: Option<String>,
    /// When the export last reported. The heartbeat of the file goes on without it.
    pub updated: Option<String>,
    pub step: Option<JobStep>,
    /// A rough estimate. It can be there between two steps, too.
    pub minutes_left: Option<u64>,
}

/// None when no such export runs or the add-in does not report it. An add-in that does, but
/// whose `progress` cannot be read, gives an empty one.
pub(crate) fn read(agent: &Value, now: SystemTime) -> Option<ButtonProgress> {
    let applies = match agent["busy"].as_str()? {
        "button" => true,
        // A job with an id has its progress in its status file.
        "job" => agent["job"].is_null(),
        _ => false,
    };
    let reports = agent["features"]
        .as_array()
        .is_some_and(|features| features.iter().any(|feature| feature == FEATURE));
    if !applies || !reports {
        return None;
    }
    let progress = &agent["progress"];
    let count = |key: &str| progress[key].as_u64().filter(|n| *n <= MAX_ITEMS);
    let time = |key: &str| {
        progress[key]
            .as_str()
            .filter(|text| parse_utc(text).is_some_and(|time| time <= now + AHEAD))
    };
    let done = count("done");
    Some(ButtonProgress {
        done,
        total: count("total").filter(|total| done.is_none_or(|done| *total >= done)),
        failed: count("failed"),
        started: time("started").map(str::to_owned),
        updated: time("updated").map(str::to_owned),
        step: time("step_started").and_then(|started| step(progress, started, now)),
        minutes_left: minutes(&progress["minutes_left"]),
    })
}

fn step(progress: &Value, started: &str, now: SystemTime) -> Option<JobStep> {
    let code = progress["step"].as_str()?;
    // The last three are for the whole export, not for one design.
    if !is_design_step(code) && !matches!(code, "listing" | "tool_libraries" | "f3z") {
        return None;
    }
    let seconds = |time: SystemTime| {
        time.duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| d.as_secs_f64())
    };
    let started = seconds(parse_utc(started)?)?;
    (started >= seconds(now)? - DAY).then(|| JobStep {
        step: code.to_owned(),
        started,
        minutes_left: None, // Kept in ButtonProgress, for the times without a step.
    })
}

fn minutes(value: &Value) -> Option<u64> {
    value
        .as_f64()
        .filter(|minutes| *minutes > 0.0 && *minutes < MAX_MINUTES)
        .map(|minutes| minutes.ceil() as u64)
}
