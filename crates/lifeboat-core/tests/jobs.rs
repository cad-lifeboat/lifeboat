//! The Onshape job queue with a fake exporter.

use lifeboat_core::jobs::*;
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const DOC: &str = "https://cad.onshape.com/documents/0123456789abcdef01234567/w/89abcdef0123456789abcdef/e/fedcba9876543210fedcba98";

struct Fake {
    events: Vec<Value>,
    result: Result<(), String>,
    seen: Mutex<Vec<String>>,
    step: Mutex<Option<bool>>,
}

impl Fake {
    fn ok(events: Vec<Value>) -> Fake {
        Fake { events, result: Ok(()), seen: Mutex::new(Vec::new()), step: Mutex::new(None) }
    }
}

impl Exporter for Fake {
    fn export(&self, request: &Request, events: &dyn Fn(Value), cancel: &Arc<AtomicBool>) -> Result<(), String> {
        self.seen.lock().unwrap().extend(request.documents.iter().cloned());
        *self.step.lock().unwrap() = Some(request.step);
        for event in self.events.iter() {
            if cancel.load(Ordering::SeqCst) {
                return Err("stopped".into());
            }
            events(event.clone());
        }
        self.result.clone()
    }
}

fn job(home: &Path, id: &str, requested: &str, extra: Value) -> std::path::PathBuf {
    let dir = home.join(".cad-export").join(JOBS_FOLDER);
    fs::create_dir_all(&dir).unwrap();
    let mut value = json!({"protocol": 1, "id": id, "requested": requested, "requester": "Example importer 1.0",
        "action": "export", "output_dir": home.join("out").display().to_string(), "documents": [DOC]});
    for (k, v) in extra.as_object().unwrap() {
        if v.is_null() { value.as_object_mut().unwrap().remove(k); } else { value[k] = v.clone(); }
    }
    let path = dir.join(format!("{id}.json"));
    fs::write(&path, value.to_string()).unwrap();
    path
}

fn status(home: &Path, id: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(jobs_dir(home).join(format!("{id}.status.json"))).unwrap()).unwrap()
}

#[test]
fn a_job_runs_and_reports_progress_pause_and_saved_files() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    job(home, "a1", "2026-11-29T10:00:00+00:00", json!({}));
    let agent = Agent::new(home, "0.1.0");
    let fake = Fake::ok(vec![
        json!({"type": "step", "text": "Reading the document"}),
        json!({"type": "progress", "n": 1, "total": 2}),
        json!({"type": "paused", "until": "2026-11-29T10:05:00+00:00"}),
        json!({"type": "progress", "n": 2, "total": 2}),
        json!({"type": "saved", "path": "/out/Bracket.onshape-bundle"}),
        json!({"type": "saved", "path": "/out/Bracket.step"}),
        json!({"type": "no_step", "part_studio": "Sketches"}),
    ]);
    let seen_states = Mutex::new(Vec::new());
    let result = run_next(home, &agent, &fake, &|_, s| seen_states.lock().unwrap().push(s["state"].as_str().unwrap().to_owned())).unwrap();
    assert_eq!(result["state"], "done");
    let s = status(home, "a1");
    assert_eq!(s["state"], "done");
    assert_eq!(s["agent"], AGENT_ID);
    assert_eq!(s["progress"], json!({"done": 2, "total": 2}));
    assert_eq!(s["saved"], json!(["/out/Bracket.onshape-bundle", "/out/Bracket.step"]));
    assert_eq!(s["paused_until"], Value::Null);
    assert_eq!(s["message"], "Saved 1 Part Studio.");
    assert!(seen_states.lock().unwrap().contains(&"paused".to_owned()));
    assert_eq!(fake.seen.lock().unwrap().as_slice(), &[DOC.to_owned()]);
    // The job file is never changed; the agent file says it is idle again.
    let agent_value: Value = serde_json::from_str(&fs::read_to_string(agent_file(home)).unwrap()).unwrap();
    assert_eq!(agent_value["busy"], Value::Null);
    assert_eq!(agent_value["agent"], AGENT_ID);
    assert_eq!(*fake.step.lock().unwrap(), Some(true), "STEP files are on by default");
    assert!(run_next(home, &agent, &fake, &|_, _| {}).is_none(), "nothing left to do");
}

#[test]
fn jobs_run_oldest_first() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    job(home, "late", "2026-11-29T11:00:00+00:00", json!({}));
    job(home, "early", "2026-11-29T09:00:00+00:00", json!({}));
    let ids: Vec<String> = pending(home).into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, vec!["early", "late"]);
}

#[test]
fn invalid_jobs_fail_at_once_with_a_reason() {
    let cases = [
        (json!({"documents": ["https://example.com/documents/0123456789abcdef01234567/w/89abcdef0123456789abcdef"]}), "invalid_job"),
        (json!({"documents": []}), "invalid_job"),
        (json!({"output_dir": "relative/path"}), "invalid_job"),
        (json!({"colour": "red"}), "invalid_job"),
        (json!({"action": "inventory"}), "invalid_job"),
        (json!({"step": "yes"}), "invalid_job"),
        (json!({"protocol": 2}), "unsupported_protocol"),
    ];
    for (extra, reason) in cases {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        job(home, "j", "2026-11-29T10:00:00+00:00", extra.clone());
        let fake = Fake::ok(vec![]);
        let result = run_next(home, &Agent::new(home, "0.1.0"), &fake, &|_, _| {}).unwrap();
        assert_eq!(result["state"], "failed", "{extra}");
        assert_eq!(result["reason"], reason, "{extra}");
        assert!(fake.seen.lock().unwrap().is_empty());
    }
}

#[test]
fn x_fields_are_allowed_and_ignored_and_step_can_be_off() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    job(home, "x", "2026-11-29T10:00:00+00:00", json!({"x-mine": {"a": 1}, "step": false}));
    let fake = Fake::ok(vec![]);
    let result = run_next(home, &Agent::new(home, "0.1.0"), &fake, &|_, _| {}).unwrap();
    assert_eq!(result["state"], "done");
    assert_eq!(*fake.step.lock().unwrap(), Some(false));
}

struct CancelAfterFirst;
impl Exporter for CancelAfterFirst {
    fn export(&self, request: &Request, events: &dyn Fn(Value), cancel: &Arc<AtomicBool>) -> Result<(), String> {
        let output_dir = request.output_dir.as_path();
        events(json!({"type": "saved", "path": output_dir.join("One.onshape-bundle").display().to_string()}));
        // The requester asks to cancel; the exporter sees the flag within a second.
        let home = output_dir.parent().unwrap();
        fs::write(jobs_dir(home).join("c.cancel"), "").unwrap();
        for _ in 0..40 {
            if cancel.load(Ordering::SeqCst) {
                return Err("stopped".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Ok(())
    }
}

#[test]
fn a_cancel_file_stops_the_job_and_keeps_what_was_saved() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    job(home, "c", "2026-11-29T10:00:00+00:00", json!({}));
    let result = run_next(home, &Agent::new(home, "0.1.0"), &CancelAfterFirst, &|_, _| {}).unwrap();
    assert_eq!(result["state"], "canceled");
    assert_eq!(result["reason"], "canceled");
    assert_eq!(result["saved"].as_array().unwrap().len(), 1);
}

#[test]
fn an_exporter_error_fails_the_job_in_plain_words() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    job(home, "e", "2026-11-29T10:00:00+00:00", json!({}));
    let mut fake = Fake::ok(vec![]);
    fake.result = Err("Sign in to Onshape in the browser window Lifeboat opened.".into());
    let result = run_next(home, &Agent::new(home, "0.1.0"), &fake, &|_, _| {}).unwrap();
    assert_eq!(result["state"], "failed");
    assert_eq!(result["message"], "Sign in to Onshape in the browser window Lifeboat opened.");
}

#[test]
fn a_claimed_job_is_never_run_twice() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    job(home, "once", "2026-11-29T10:00:00+00:00", json!({}));
    fs::write(jobs_dir(home).join("once.status.json"), "{}").unwrap();
    assert!(run_next(home, &Agent::new(home, "0.1.0"), &Fake::ok(vec![]), &|_, _| {}).is_none());
}

#[test]
fn document_links() {
    assert!(valid_document_link(DOC));
    assert!(valid_document_link("https://cad.onshape.com/documents/0123456789abcdef01234567/v/89abcdef0123456789abcdef"));
    assert!(valid_document_link(&format!("{DOC}?renderMode=0#x")));
    assert!(!valid_document_link(
        "https://cad.onshape.com/documents/0123456789abcdef01234567"
    ));
    assert!(valid_document_link(
        "https://acme.onshape.com/documents/0123456789abcdef01234567/w/89abcdef0123456789abcdef"
    ));
    assert!(valid_document_link(
        "http://cad.onshape.com/documents/0123456789abcdef01234567/w/89abcdef0123456789abcdef"
    ));
    assert!(!valid_document_link("https://cad.onshape.com.evil.com/documents/0123456789abcdef01234567/w/89abcdef0123456789abcdef"));
    assert!(!valid_document_link("https://cad.onshape.com/documents/xyz/w/89abcdef0123456789abcdef"));
    assert!(valid_id("6f1c2a9e-3b4d"));
    assert!(!valid_id(".hidden"));
    assert!(!valid_id("a.status"));
}

#[test]
fn iso_times_round_trip_with_the_fusion_parser() {
    let now = std::time::SystemTime::now();
    let text = iso(now);
    let back = lifeboat_core::fusion::parse_utc(&text).unwrap();
    let diff = now.duration_since(back).unwrap_or_else(|e| e.duration());
    assert!(diff.as_millis() < 2, "{text}");
}

#[test]
fn only_one_agent_owns_the_announcement() {
    let temp = tempfile::tempdir().unwrap();
    let first = Agent::new(temp.path(), "first");
    let second = Agent::new(temp.path(), "second");
    first.write().unwrap();
    assert!(second.write().is_err());
    second.remove();
    assert!(agent_file(temp.path()).exists());
    first.remove();
    second.write().unwrap();
}

#[test]
fn abandoned_claim_is_interrupted_without_exporting() {
    let temp = tempfile::tempdir().unwrap();
    job(temp.path(), "lost", "2026-11-29T10:00:00+00:00", json!({}));
    fs::write(
        jobs_dir(temp.path()).join("lost.status.json"),
        json!({"state":"running", "saved":["/out/One.step"]}).to_string(),
    )
    .unwrap();
    let fake = Fake::ok(vec![]);
    run_next(temp.path(), &Agent::new(temp.path(), "1"), &fake, &|_, _| {});
    let s = status(temp.path(), "lost");
    assert_eq!(s["state"], "failed");
    assert_eq!(s["reason"], "interrupted");
    assert_eq!(s["saved"], json!(["/out/One.step"]));
    assert!(fake.seen.lock().unwrap().is_empty());
}

#[test]
fn cancel_before_claim_never_calls_exporter() {
    let temp = tempfile::tempdir().unwrap();
    job(temp.path(), "stop", "2026-11-29T10:00:00+00:00", json!({}));
    fs::write(jobs_dir(temp.path()).join("stop.cancel"), "").unwrap();
    let fake = Fake::ok(vec![]);
    let s = run_next(temp.path(), &Agent::new(temp.path(), "1"), &fake, &|_, _| {}).unwrap();
    assert_eq!(s["state"], "canceled");
    assert!(fake.seen.lock().unwrap().is_empty());
}

struct Quiet(AtomicBool);
impl Exporter for Quiet {
    fn export(&self, request: &Request, _: &dyn Fn(Value), _: &Arc<AtomicBool>) -> Result<(), String> {
        let home = request.output_dir.parent().unwrap();
        let before = status(home, "quiet")["updated"].clone();
        std::thread::sleep(std::time::Duration::from_millis(1200));
        self.0.store(status(home, "quiet")["updated"] != before, Ordering::SeqCst);
        Ok(())
    }
}

#[test]
fn quiet_export_refreshes_status() {
    let temp = tempfile::tempdir().unwrap();
    job(temp.path(), "quiet", "2026-11-29T10:00:00+00:00", json!({}));
    let quiet = Quiet(AtomicBool::new(false));
    run_next(temp.path(), &Agent::new(temp.path(), "1"), &quiet, &|_, _| {});
    assert!(quiet.0.load(Ordering::SeqCst));
}

#[test]
fn racing_claims_export_once() {
    let temp = tempfile::tempdir().unwrap();
    job(temp.path(), "race", "2026-11-29T10:00:00+00:00", json!({}));
    let fake = Fake::ok(vec![]);
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            let barrier = &barrier;
            let fake = &fake;
            let home = temp.path();
            scope.spawn(move || {
                let agent = Agent::new(home, "1");
                barrier.wait();
                run_next(home, &agent, fake, &|_, _| {});
            });
        }
    });
    assert_eq!(fake.seen.lock().unwrap().len(), 1);
}

#[test]
fn late_and_unrelated_cancel_leave_jobs_alone() {
    let temp = tempfile::tempdir().unwrap();
    let agent = Agent::new(temp.path(), "1");
    job(temp.path(), "done", "2026-11-29T10:00:00+00:00", json!({}));
    let fake = Fake::ok(vec![]);
    run_next(temp.path(), &agent, &fake, &|_, _| {});
    fs::write(jobs_dir(temp.path()).join("done.cancel"), "").unwrap();
    job(temp.path(), "next", "2026-11-29T10:00:00+00:00", json!({}));
    let s = run_next(temp.path(), &agent, &fake, &|_, _| {}).unwrap();
    assert_eq!(s["state"], "done");
    assert_eq!(status(temp.path(), "done")["state"], "done");
}

#[test]
fn crashed_owner_child() {
    let Some(home) = std::env::var_os("JOB_TEST_HOME") else { return };
    let agent = Agent::new(Path::new(&home), "1");
    agent.write().unwrap();
    std::process::exit(0); // Leave the announcement, as an abrupt process exit does.
}

#[test]
fn crashed_owner_leaves_stale_file_but_releases_ownership() {
    let temp = tempfile::tempdir().unwrap();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crashed_owner_child"])
        .env("JOB_TEST_HOME", temp.path())
        .status()
        .unwrap();
    assert!(result.success());
    let path = agent_file(temp.path());
    let old: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let pid = old["pid"].as_u64().unwrap() as u32;
    assert!(!lifeboat_core::fusion::process_alive(pid));
    let next = Agent::new(temp.path(), "next");
    next.write().unwrap();
    let new: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(new["version"], "next");
    next.remove();
    assert!(!agent_file(temp.path()).exists());
}
