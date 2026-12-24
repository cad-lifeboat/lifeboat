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
    drawings: Mutex<Option<bool>>,
    slow: Mutex<Option<bool>>,
}

impl Fake {
    fn ok(events: Vec<Value>) -> Fake {
        Fake {
            events,
            result: Ok(()),
            seen: Mutex::new(Vec::new()),
            step: Mutex::new(None),
            drawings: Mutex::new(None),
            slow: Mutex::new(None),
        }
    }
}

impl Exporter for Fake {
    fn export(
        &self,
        request: &Request,
        events: &dyn Fn(Value),
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        self.seen
            .lock()
            .unwrap()
            .extend(request.documents.iter().cloned());
        *self.step.lock().unwrap() = Some(request.step);
        *self.drawings.lock().unwrap() = Some(request.drawings);
        *self.slow.lock().unwrap() = Some(request.slow);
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
        if v.is_null() {
            value.as_object_mut().unwrap().remove(k);
        } else {
            value[k] = v.clone();
        }
    }
    let path = dir.join(format!("{id}.json"));
    fs::write(&path, value.to_string()).unwrap();
    path
}

fn status(home: &Path, id: &str) -> Value {
    serde_json::from_str(
        &fs::read_to_string(jobs_dir(home).join(format!("{id}.status.json"))).unwrap(),
    )
    .unwrap()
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
    let result = run_next(home, &agent, &fake, &|_, s| {
        seen_states
            .lock()
            .unwrap()
            .push(s["state"].as_str().unwrap().to_owned())
    })
    .unwrap();
    assert_eq!(result["state"], "done");
    let s = status(home, "a1");
    assert_eq!(s["state"], "done");
    assert_eq!(s["agent"], AGENT_ID);
    assert_eq!(s["progress"], json!({"done": 2, "total": 2}));
    assert_eq!(
        s["saved"],
        json!(["/out/Bracket.onshape-bundle", "/out/Bracket.step"])
    );
    assert_eq!(s["paused_until"], Value::Null);
    assert_eq!(s["message"], "Saved 1 Part Studio.");
    assert!(seen_states.lock().unwrap().contains(&"paused".to_owned()));
    assert_eq!(fake.seen.lock().unwrap().as_slice(), &[DOC.to_owned()]);
    // The job file is never changed; the agent file says it is idle again.
    let agent_value: Value =
        serde_json::from_str(&fs::read_to_string(agent_file(home)).unwrap()).unwrap();
    assert_eq!(agent_value["busy"], Value::Null);
    assert_eq!(agent_value["agent"], AGENT_ID);
    assert_eq!(
        *fake.step.lock().unwrap(),
        Some(true),
        "STEP files are on by default"
    );
    assert!(
        run_next(home, &agent, &fake, &|_, _| {}).is_none(),
        "nothing left to do"
    );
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
        (
            json!({"documents": ["https://example.com/documents/0123456789abcdef01234567/w/89abcdef0123456789abcdef"]}),
            "invalid_job",
        ),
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
    job(
        home,
        "x",
        "2026-11-29T10:00:00+00:00",
        json!({"x-mine": {"a": 1}, "step": false}),
    );
    let fake = Fake::ok(vec![]);
    let result = run_next(home, &Agent::new(home, "0.1.0"), &fake, &|_, _| {}).unwrap();
    assert_eq!(result["state"], "done");
    assert_eq!(*fake.step.lock().unwrap(), Some(false));
}

struct CancelAfterFirst;
impl Exporter for CancelAfterFirst {
    fn export(
        &self,
        request: &Request,
        events: &dyn Fn(Value),
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        let output_dir = request.output_dir.as_path();
        events(
            json!({"type": "saved", "path": output_dir.join("One.onshape-bundle").display().to_string()}),
        );
        // The requester asks to cancel while the exporter is quiet.
        let home = output_dir.parent().unwrap();
        fs::write(jobs_dir(home).join("c.cancel"), "").unwrap();
        // Allow scheduling delays; this checks watcher delivery, not a latency guarantee.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while std::time::Instant::now() < deadline {
            if cancel.load(Ordering::SeqCst) {
                return Err("stopped".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("The cancel watcher did not deliver the flag");
    }
}

#[test]
fn a_cancel_file_stops_the_job_and_keeps_what_was_saved() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    job(home, "c", "2026-11-29T10:00:00+00:00", json!({}));
    let result = run_next(
        home,
        &Agent::new(home, "0.1.0"),
        &CancelAfterFirst,
        &|_, _| {},
    )
    .unwrap();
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
    assert_eq!(
        result["message"],
        "Sign in to Onshape in the browser window Lifeboat opened."
    );
}

#[test]
fn a_claimed_job_is_never_run_twice() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    job(home, "once", "2026-11-29T10:00:00+00:00", json!({}));
    fs::write(jobs_dir(home).join("once.status.json"), "{}").unwrap();
    assert!(run_next(
        home,
        &Agent::new(home, "0.1.0"),
        &Fake::ok(vec![]),
        &|_, _| {}
    )
    .is_none());
}

#[test]
fn document_links() {
    assert!(valid_document_link(DOC));
    assert!(valid_document_link(
        "https://cad.onshape.com/documents/0123456789abcdef01234567/v/89abcdef0123456789abcdef"
    ));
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
    assert!(!valid_document_link(
        "https://cad.onshape.com/documents/xyz/w/89abcdef0123456789abcdef"
    ));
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
    run_next(
        temp.path(),
        &Agent::new(temp.path(), "1"),
        &fake,
        &|_, _| {},
    );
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
    let s = run_next(
        temp.path(),
        &Agent::new(temp.path(), "1"),
        &fake,
        &|_, _| {},
    )
    .unwrap();
    assert_eq!(s["state"], "canceled");
    assert!(fake.seen.lock().unwrap().is_empty());
}

struct Quiet(AtomicBool);
impl Exporter for Quiet {
    fn export(
        &self,
        request: &Request,
        _: &dyn Fn(Value),
        _: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        let home = request.output_dir.parent().unwrap();
        let before = status(home, "quiet")["updated"].clone();
        let announcement =
            || -> Value { serde_json::from_slice(&fs::read(agent_file(home)).unwrap()).unwrap() };
        let agent_before = announcement()["updated"].clone();
        // Wait for the actual heartbeat, not a fixed sleep that can outrun its worker.
        // The deadline only bounds a broken watcher; it is not a latency requirement.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            if status(home, "quiet")["updated"] != before
                && announcement()["updated"] != agent_before
            {
                self.0.store(true, Ordering::SeqCst);
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "heartbeat did not refresh"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Ok(())
    }
}

#[test]
fn quiet_export_refreshes_status() {
    let temp = tempfile::tempdir().unwrap();
    job(temp.path(), "quiet", "2026-11-29T10:00:00+00:00", json!({}));
    let quiet = Quiet(AtomicBool::new(false));
    run_next(
        temp.path(),
        &Agent::new(temp.path(), "1"),
        &quiet,
        &|_, _| {},
    );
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
    let Some(home) = std::env::var_os("JOB_TEST_HOME") else {
        return;
    };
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
    let mut old: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(old["pid"].is_u64());
    // Simulate PID reuse. Ownership must depend on the lock, not PID liveness.
    old["pid"] = json!(std::process::id());
    fs::write(&path, old.to_string()).unwrap();
    let next = Agent::new(temp.path(), "next");
    next.write().unwrap();
    let new: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(new["version"], "next");
    next.remove();
    assert!(!agent_file(temp.path()).exists());
}

#[test]
fn required_fields_and_types_are_invalid_jobs() {
    let cases = [
        json!({"protocol": null}),
        json!({"protocol": "1"}),
        json!({"protocol": 1.0}),
        json!({"protocol": true}),
        json!({"id": 1}),
        json!({"id": null}),
        json!({"requested": null}),
        json!({"requested": 1}),
        json!({"output_dir": null}),
        json!({"output_dir": 1}),
        json!({"documents": null}),
        json!({"documents": "link"}),
        json!({"documents": [1]}),
        json!({"requester": 1}),
        json!({"action": true}),
    ];
    for extra in cases {
        let temp = tempfile::tempdir().unwrap();
        job(temp.path(), "types", "2026-11-29T10:00:00Z", extra.clone());
        let fake = Fake::ok(vec![]);
        let result = run_next(
            temp.path(),
            &Agent::new(temp.path(), "1"),
            &fake,
            &|_, _| {},
        )
        .unwrap();
        assert_eq!(result["reason"], "invalid_job", "{extra}");
        assert!(fake.seen.lock().unwrap().is_empty());
    }
}

#[test]
fn field_defaults_and_inclusive_limits() {
    let temp = tempfile::tempdir().unwrap();
    let path = job(
        temp.path(),
        "limits",
        "2026-11-29T10:00:00Z",
        json!({"requester": null, "action": null}),
    );
    let mut value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let parsed = parse_job("limits", &value).unwrap();
    assert_eq!(parsed.requester, "");
    assert!(parsed.step);
    value["requester"] = json!("é".repeat(200));
    value["documents"] = json!(vec![DOC; 500]);
    assert_eq!(parse_job("limits", &value).unwrap().documents.len(), 500);
    value["requester"] = json!("é".repeat(201));
    assert!(parse_job("limits", &value).is_err());
    value["requester"] = json!("");
    value["documents"] = json!(vec![DOC; 501]);
    assert!(parse_job("limits", &value).is_err());
}

#[test]
fn id_boundaries_and_reserved_suffixes() {
    for id in [
        "", ".a", "_a", "-a", "a.cancel", "a.status", "a/b", "é", "a b",
    ] {
        assert!(!valid_id(id), "{id}");
    }
    assert!(valid_id(&"a".repeat(64)));
    assert!(!valid_id(&"a".repeat(65)));
    assert!(valid_id("A0.z_-"));
}

#[test]
fn scanner_ignores_temporary_files() {
    let temp = tempfile::tempdir().unwrap();
    let dir = jobs_dir(temp.path());
    fs::create_dir_all(&dir).unwrap();
    for name in [
        ".hidden.json",
        ".job.json.tmp",
        "job.json.tmp",
        "job.status.json",
        "job.cancel",
    ] {
        fs::write(dir.join(name), "{}").unwrap();
    }
    assert!(pending(temp.path()).is_empty());
}

#[test]
fn agent_schema_features_busy_and_permissions() {
    let temp = tempfile::tempdir().unwrap();
    let agent = Agent::new(temp.path(), "1.2.3");
    for busy in [
        None,
        Some((Busy::Window, None)),
        Some((Busy::Job, Some("one".into()))),
    ] {
        *agent.busy.lock().unwrap() = busy.clone();
        agent.write().unwrap();
        let value: Value =
            serde_json::from_slice(&fs::read(agent_file(temp.path())).unwrap()).unwrap();
        assert_eq!(value["protocol"], 1);
        assert_eq!(value["protocols"], json!([1]));
        assert_eq!(value["exporter"], AGENT_ID);
        assert_eq!(value["version"], "1.2.3");
        assert_eq!(value["pid"], std::process::id());
        assert_eq!(
            value["jobs_dir"],
            jobs_dir(temp.path()).to_string_lossy().as_ref()
        );
        assert_eq!(
            value["features"],
            json!([
                "export",
                "documents",
                "step",
                "cancel",
                "canceled",
                "paused_until",
                "saved",
                "pace",
                "limit",
                "drawings"
            ])
        );
        for key in ["started", "updated"] {
            assert!(lifeboat_core::fusion::parse_utc(value[key].as_str().unwrap()).is_some());
        }
        let expected = match busy {
            None => Value::Null,
            Some((Busy::Window, _)) => json!("window"),
            _ => json!("job"),
        };
        assert_eq!(value["busy"], expected);
        assert_eq!(
            value["job"],
            if expected == "job" {
                json!("one")
            } else {
                Value::Null
            }
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [
            root(temp.path()),
            jobs_dir(temp.path()),
            agent_file(temp.path()).parent().unwrap().to_path_buf(),
        ] {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
    }
    agent.remove();
    assert!(!agent_file(temp.path()).exists());
}

#[test]
fn recovery_interrupts_all_nonfinal_states_and_preserves_final_states() {
    let temp = tempfile::tempdir().unwrap();
    let dir = jobs_dir(temp.path());
    fs::create_dir_all(&dir).unwrap();
    for state in ["queued", "running", "paused", "done", "failed", "canceled"] {
        fs::write(
            dir.join(format!("{state}.status.json")),
            json!({
                "state": state, "saved": ["one.step"], "paused_until": "later", "x-extra": 1
            })
            .to_string(),
        )
        .unwrap();
    }
    Agent::new(temp.path(), "1").write().unwrap();
    for state in ["queued", "running", "paused", "done", "failed", "canceled"] {
        let value = status(temp.path(), state);
        assert_eq!(value["saved"], json!(["one.step"]));
        assert_eq!(value["x-extra"], 1);
        if ["queued", "running", "paused"].contains(&state) {
            assert_eq!(value["state"], "failed");
            assert_eq!(value["reason"], "interrupted");
            assert!(value["paused_until"].is_null());
            assert!(value["finished"].is_string());
        } else {
            assert_eq!(value["state"], state);
        }
    }
}

#[test]
fn non_object_jobs_are_invalid() {
    for value in [json!([]), Value::Null, json!(true)] {
        let temp = tempfile::tempdir().unwrap();
        let path = job(temp.path(), "object", "", json!({}));
        fs::write(path, value.to_string()).unwrap();
        let result = run_next(
            temp.path(),
            &Agent::new(temp.path(), "1"),
            &Fake::ok(vec![]),
            &|_, _| {},
        )
        .unwrap();
        assert_eq!(result["reason"], "invalid_job");
    }
}

#[test]
fn extension_fields_accept_every_json_type() {
    let temp = tempfile::tempdir().unwrap();
    let path = job(temp.path(), "extensions", "", json!({}));
    let mut value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    for extension in [
        Value::Null,
        json!(true),
        json!(1),
        json!("text"),
        json!([]),
        json!({}),
    ] {
        value["x-extra"] = extension;
        assert!(parse_job("extensions", &value).is_ok());
    }
    value["extra"] = json!(true);
    assert!(parse_job("extensions", &value)
        .unwrap_err()
        .contains("extra"));
}

#[test]
fn unwritable_output_fails_without_exporting_or_changing_request() {
    let temp = tempfile::tempdir().unwrap();
    let output = temp.path().join("file");
    fs::write(&output, "not a directory").unwrap();
    let path = job(temp.path(), "output", "", json!({"output_dir": output}));
    let before = fs::read(&path).unwrap();
    let fake = Fake::ok(vec![]);
    let result = run_next(
        temp.path(),
        &Agent::new(temp.path(), "1"),
        &fake,
        &|_, _| {},
    )
    .unwrap();
    assert_eq!(result["reason"], "output_unwritable");
    assert!(fake.seen.lock().unwrap().is_empty());
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn exporter_failure_keeps_saved_paths_and_publishes_running_fields() {
    let temp = tempfile::tempdir().unwrap();
    let path = job(temp.path(), "failure", "", json!({}));
    let before = fs::read(&path).unwrap();
    let agent = Agent::new(temp.path(), "1");
    let mut fake = Fake::ok(vec![json!({"type":"saved", "path":"one.step"})]);
    fake.result = Err("Download failed.".into());
    let result = run_next(temp.path(), &agent, &fake, &|_, value| {
        if value["state"] == "running" {
            assert!(value["started"].is_string());
            assert!(value["finished"].is_null());
            let announcement: Value =
                serde_json::from_slice(&fs::read(agent_file(temp.path())).unwrap()).unwrap();
            assert_eq!(announcement["busy"], "job");
            assert_eq!(announcement["job"], "failure");
        }
    })
    .unwrap();
    assert_eq!(result["reason"], "error");
    assert_eq!(result["saved"], json!(["one.step"]));
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn integer_protocol_versions_are_unsupported() {
    for protocol in [json!(0), json!(-1), json!(2), json!(u64::MAX)] {
        let temp = tempfile::tempdir().unwrap();
        job(temp.path(), "version", "", json!({"protocol": protocol}));
        let result = run_next(
            temp.path(),
            &Agent::new(temp.path(), "1"),
            &Fake::ok(vec![]),
            &|_, _| {},
        )
        .unwrap();
        assert_eq!(result["reason"], "unsupported_protocol");
    }
}

#[test]
fn ordering_uses_requested_text_then_file_time_then_id() {
    let temp = tempfile::tempdir().unwrap();
    for id in ["z", "a", "middle"] {
        let path = job(temp.path(), id, "same", json!({}));
        let time = std::time::UNIX_EPOCH
            + std::time::Duration::from_secs(if id == "middle" { 1 } else { 2 });
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }
    assert_eq!(
        pending(temp.path())
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        ["middle", "a", "z"]
    );
}

#[test]
fn explicit_null_fields_are_not_defaults() {
    for field in [
        "protocol",
        "id",
        "requested",
        "requester",
        "action",
        "output_dir",
        "documents",
        "step",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let path = job(temp.path(), "nulls", "", json!({}));
        let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        value[field] = Value::Null;
        fs::write(path, value.to_string()).unwrap();
        let result = run_next(
            temp.path(),
            &Agent::new(temp.path(), "1"),
            &Fake::ok(vec![]),
            &|_, _| {},
        )
        .unwrap();
        assert_eq!(result["reason"], "invalid_job", "{field}");
    }
}

#[test]
fn hostile_bytes_fail_and_later_jobs_still_run() {
    let cases = vec![
        Vec::new(),
        b"{\"id\":".to_vec(),
        b"[]".to_vec(),
        b"42".to_vec(),
        vec![0xff],
        b"{\"protocol\":1,\"protocol\":2}".to_vec(),
        vec![b' '; 1024 * 1024 + 1],
    ];
    for bytes in cases {
        let temp = tempfile::tempdir().unwrap();
        let path = job(temp.path(), "bad", "", json!({}));
        fs::write(path, bytes).unwrap();
        let agent = Agent::new(temp.path(), "1");
        let fake = Fake::ok(vec![]);
        let result = run_next(temp.path(), &agent, &fake, &|_, _| {}).unwrap();
        assert_eq!(result["state"], "failed");
        assert_eq!(result["reason"], "invalid_job");
        assert!(!result["message"].as_str().unwrap().is_empty());
        assert!(fake.seen.lock().unwrap().is_empty());
        assert!(!temp.path().join("out").exists());
        job(temp.path(), "later", "", json!({}));
        assert_eq!(
            run_next(temp.path(), &agent, &fake, &|_, _| {}).unwrap()["state"],
            "done"
        );
    }
}

#[test]
fn unsafe_output_paths_and_large_strings_are_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let base = json!({"id":"safe", "requested":"", "documents":[DOC], "output_dir":temp.path().join("out")});
    for path in [
        "relative/out".to_owned(),
        temp.path()
            .join("out/../escape")
            .to_string_lossy()
            .into_owned(),
        "/".into(),
    ] {
        let mut value = base.clone();
        value["output_dir"] = json!(path);
        assert!(parse_job("safe", &value).is_err(), "{path}");
    }
    let mut value = base;
    value["requested"] = json!("x".repeat(1024 * 1024));
    assert!(parse_job("safe", &value).is_err());
}

#[cfg(unix)]
#[test]
fn linked_job_files_are_rejected_and_linked_folders_are_not() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let path = job(temp.path(), "linked", "", json!({}));
    let target = temp.path().join("target");
    fs::rename(&path, &target).unwrap();
    symlink(&target, &path).unwrap();
    let fake = Fake::ok(vec![]);
    let result = run_next(
        temp.path(),
        &Agent::new(temp.path(), "1"),
        &fake,
        &|_, _| {},
    )
    .unwrap();
    assert_eq!(result["reason"], "invalid_job");
    assert!(fake.seen.lock().unwrap().is_empty());
    // A folder reached through a link is a real folder (/home is one on some systems).
    let output = temp.path().join("redirect");
    symlink(temp.path(), &output).unwrap();
    let value =
        json!({"id":"safe", "requested":"", "documents":[DOC], "output_dir":output.join("out")});
    assert!(parse_job("safe", &value).is_ok());
}

#[test]
fn network_folders_and_a_byte_order_mark_are_accepted() {
    let temp = tempfile::tempdir().unwrap();
    let base = json!({"id":"safe", "requested":"", "documents":[DOC], "output_dir":temp.path().join("out")});
    let share = if cfg!(windows) {
        r"\\server\share\out"
    } else {
        "//server/share/out"
    };
    let mut value = base;
    value["output_dir"] = json!(share);
    assert!(parse_job("safe", &value).is_ok(), "{share}");

    let path = job(temp.path(), "bom", "", json!({}));
    let mut bytes = b"\xef\xbb\xbf".to_vec();
    bytes.extend(fs::read(&path).unwrap());
    fs::write(&path, bytes).unwrap();
    let fake = Fake::ok(vec![]);
    let result = run_next(
        temp.path(),
        &Agent::new(temp.path(), "1"),
        &fake,
        &|_, _| {},
    )
    .unwrap();
    assert_eq!(result["state"], "done");
}

#[test]
fn directory_jobs_fail_without_exporting() {
    let temp = tempfile::tempdir().unwrap();
    let path = job(temp.path(), "directory", "", json!({}));
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let fake = Fake::ok(vec![]);
    let result = run_next(
        temp.path(),
        &Agent::new(temp.path(), "1"),
        &fake,
        &|_, _| {},
    )
    .unwrap();
    assert_eq!(result["reason"], "invalid_job");
    assert!(fake.seen.lock().unwrap().is_empty());
}

#[test]
fn two_instances_export_one_job_once() {
    let temp = tempfile::tempdir().unwrap();
    job(temp.path(), "race", "", json!({}));
    let first = Agent::new(temp.path(), "1");
    let second = Agent::new(temp.path(), "1");
    let fake = Fake::ok(vec![]);
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for agent in [&first, &second] {
            let fake = &fake;
            let barrier = &barrier;
            let home = temp.path();
            scope.spawn(move || {
                barrier.wait();
                run_next(home, agent, fake, &|_, _| {});
            });
        }
    });
    assert_eq!(fake.seen.lock().unwrap().len(), 1);
    assert_eq!(status(temp.path(), "race")["state"], "done");
}

#[test]
fn missing_and_wrong_typed_fields_fail_without_creating_output() {
    for field in [
        "protocol",
        "id",
        "requested",
        "output_dir",
        "documents",
        "requester",
        "action",
        "step",
    ] {
        for replacement in [None, Some(json!({})), Some(json!(42))] {
            if replacement.is_none() && ["requester", "action", "step"].contains(&field) {
                continue;
            }
            let temp = tempfile::tempdir().unwrap();
            let path = job(temp.path(), "schema", "", json!({}));
            let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            if let Some(value_for_field) = replacement {
                value[field] = value_for_field;
            } else {
                value.as_object_mut().unwrap().remove(field);
            }
            fs::write(path, value.to_string()).unwrap();
            let fake = Fake::ok(vec![]);
            let result = run_next(
                temp.path(),
                &Agent::new(temp.path(), "1"),
                &fake,
                &|_, _| {},
            )
            .unwrap();
            assert_eq!(result["state"], "failed", "{field}");
            let expected = if field == "protocol" && value[field] == 42 {
                "unsupported_protocol"
            } else {
                "invalid_job"
            };
            assert_eq!(result["reason"], expected, "{field}");
            assert!(fake.seen.lock().unwrap().is_empty());
            assert!(!temp.path().join("out").exists());
        }
    }
}

#[test]
fn pace_is_normal_by_default_and_slow_on_request() {
    for (pace, slow) in [
        (json!(null), false),
        (json!("normal"), false),
        (json!("slow"), true),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        job(
            home,
            "p",
            "2026-11-29T10:00:00+00:00",
            json!({"pace": pace}),
        );
        let fake = Fake::ok(vec![]);
        let result = run_next(home, &Agent::new(home, "0.1.0"), &fake, &|_, _| {}).unwrap();
        assert_eq!(result["state"], "done", "{pace}");
        assert_eq!(*fake.slow.lock().unwrap(), Some(slow), "{pace}");
    }
}

#[test]
fn drawings_are_saved_only_when_a_job_asks() {
    for (extra, wanted) in [
        (json!({}), false),
        (json!({"drawings": false}), false),
        (json!({"drawings": true}), true),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        job(home, "d", "2026-11-29T10:00:00+00:00", extra);
        let fake = Fake::ok(vec![]);
        let result = run_next(home, &Agent::new(home, "0.1.0"), &fake, &|_, _| {}).unwrap();
        assert_eq!(result["state"], "done");
        assert_eq!(*fake.drawings.lock().unwrap(), Some(wanted));
    }
}

#[test]
fn a_bad_pace_is_refused_with_a_clear_message() {
    for pace in [
        json!("fast"),
        json!("Slow"),
        json!(true),
        json!(6),
        json!(null_value()),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        job(home, "p", "2026-11-29T10:00:00+00:00", json!({}));
        let path = jobs_dir(home).join("p.json");
        let mut value: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        value["pace"] = pace.clone();
        fs::write(&path, value.to_string()).unwrap();
        let fake = Fake::ok(vec![]);
        let result = run_next(home, &Agent::new(home, "0.1.0"), &fake, &|_, _| {}).unwrap();
        assert_eq!(result["state"], "failed", "{pace}");
        assert_eq!(result["reason"], "invalid_job", "{pace}");
        assert_eq!(
            result["message"], "\"pace\" must be \"normal\" or \"slow\".",
            "{pace}"
        );
        assert!(fake.seen.lock().unwrap().is_empty());
    }
}

fn null_value() -> Value {
    Value::Null
}

#[test]
fn an_allowance_halt_is_reason_limit_with_the_time_and_saved_items() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    job(home, "l", "2026-11-29T10:00:00+00:00", json!({}));
    let mut fake = Fake::ok(vec![
        json!({"type": "saved", "path": "/o/A.onshape-bundle"}),
        json!({"type": "saved", "path": "/o/A.step"}),
    ]);
    let plain = "Onshape's request allowance for this account is used up until 2026-11-30T08:15:00Z. (Onshape answered 429) Saved 1 Part Studio; run it again after that and it carries on where it stopped.";
    fake.result = Err(format!("{}{plain}", onshape_export::LIMIT_REACHED));
    let result = run_next(home, &Agent::new(home, "0.1.0"), &fake, &|_, _| {}).unwrap();
    assert_eq!(result["state"], "failed");
    assert_eq!(result["reason"], "limit");
    assert_eq!(result["message"], plain);
    assert_eq!(result["resume_at"], "2026-11-30T08:15:00Z");
    assert_eq!(result["saved"], json!(["/o/A.onshape-bundle", "/o/A.step"]));
    assert_eq!(status(home, "l")["reason"], "limit");
}

#[test]
fn an_allowance_halt_without_a_time_has_a_null_resume_at() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    job(home, "n", "2026-11-29T10:00:00+00:00", json!({}));
    let mut fake = Fake::ok(vec![]);
    fake.result = Err(format!("{}Onshape's request allowance for this account is nearly used up. Saved 0 Part Studios; run it again tomorrow.", onshape_export::LIMIT_REACHED));
    let result = run_next(home, &Agent::new(home, "0.1.0"), &fake, &|_, _| {}).unwrap();
    assert_eq!(result["reason"], "limit");
    assert!(result["resume_at"].is_null());
    assert!(!result["message"]
        .as_str()
        .unwrap()
        .starts_with("LIMIT_REACHED"));
}

#[test]
fn a_plain_failure_is_still_reason_error_with_no_resume_at() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    job(home, "f", "2026-11-29T10:00:00+00:00", json!({}));
    let mut fake = Fake::ok(vec![]);
    fake.result = Err("boom".into());
    let result = run_next(home, &Agent::new(home, "0.1.0"), &fake, &|_, _| {}).unwrap();
    assert_eq!(result["reason"], "error");
    assert!(result["resume_at"].is_null());
}

#[test]
fn cancel_during_start_notification_never_calls_exporter() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    job(home, "start", "", json!({}));
    let fake = Fake::ok(vec![]);
    let result = run_next(home, &Agent::new(home, "1"), &fake, &|_, value| {
        if value["state"] == "running" {
            fs::write(jobs_dir(home).join("start.cancel"), "").unwrap();
        }
    })
    .unwrap();
    assert_eq!(result["state"], "canceled");
    assert!(result["finished"].is_string());
    assert!(fake.seen.lock().unwrap().is_empty());
}

#[test]
fn changed_or_deleted_running_request_keeps_original_export_and_final_claim() {
    for delete in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let path = job(home, "mutable", "", json!({}));
        let agent = Agent::new(home, "1");
        let fake = Fake::ok(vec![]);
        let result = run_next(home, &agent, &fake, &|_, value| {
            if value["state"] == "running" {
                if delete {
                    fs::remove_file(&path).unwrap();
                } else {
                    write_atomic(&path, &json!({"documents": []})).unwrap();
                }
            }
        })
        .unwrap();
        assert_eq!(result["state"], "done");
        assert_eq!(status(home, "mutable")["state"], "done");
        // Reusing the name after deletion or replacement must not export again.
        job(home, "mutable", "", json!({}));
        assert!(run_next(home, &agent, &fake, &|_, _| {}).is_none());
        assert_eq!(fake.seen.lock().unwrap().as_slice(), &[DOC.to_owned()]);
    }
}

#[test]
fn half_written_request_gets_final_failure_even_if_completed_later() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let path = job(home, "partial", "", json!({}));
    let complete = fs::read(&path).unwrap();
    fs::write(&path, &complete[..complete.len() / 2]).unwrap();
    let agent = Agent::new(home, "1");
    let fake = Fake::ok(vec![]);
    let result = run_next(home, &agent, &fake, &|_, _| {}).unwrap();
    assert_eq!(result["reason"], "invalid_job");
    assert!(result["finished"].is_string());
    fs::write(path, complete).unwrap();
    assert!(run_next(home, &agent, &fake, &|_, _| {}).is_none());
    assert!(fake.seen.lock().unwrap().is_empty());
}

#[test]
fn two_windows_drain_500_jobs_despite_backward_request_times() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    for n in 0..500 {
        let id = format!("queue-{n:03}");
        // Simulate the requesting clock moving backward between writes.
        job(home, &id, &format!("{:04}", 500 - n), json!({}));
        if n != 0 && n != 499 {
            fs::write(jobs_dir(home).join(format!("{id}.cancel")), "").unwrap();
        }
    }
    let first = Agent::new(home, "first");
    let second = Agent::new(home, "second");
    let fake = Fake::ok(vec![]);
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for agent in [&first, &second] {
            let fake = &fake;
            let barrier = &barrier;
            scope.spawn(move || {
                barrier.wait();
                while run_next(home, agent, fake, &|_, _| {}).is_some() {}
            });
        }
    });
    // Hand ownership to the waiting window; old timestamps never expire claims.
    first.remove();
    second.remove();
    while run_next(home, &second, &fake, &|_, _| {}).is_some() {}
    assert!(pending(home).is_empty());
    for n in 0..500 {
        let value = status(home, &format!("queue-{n:03}"));
        assert_eq!(
            value["state"],
            if n == 0 || n == 499 {
                "done"
            } else {
                "canceled"
            }
        );
        assert!(value["finished"].is_string());
    }
    assert_eq!(fake.seen.lock().unwrap().len(), 2);
}

#[test]
fn backward_wall_clock_does_not_steal_live_owner_or_replay_final_jobs() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let first = Agent::new(home, "first");
    let second = Agent::new(home, "second");
    first.write().unwrap();
    // A backward jump makes timestamps already on disk appear to be in the future.
    let mut announcement: Value =
        serde_json::from_slice(&fs::read(agent_file(home)).unwrap()).unwrap();
    announcement["updated"] = json!("2099-01-01T00:00:00Z");
    write_atomic(&agent_file(home), &announcement).unwrap();
    job(home, "future", "2099-01-01T00:00:00Z", json!({}));
    let fake = Fake::ok(vec![]);
    assert!(run_next(home, &second, &fake, &|_, _| {}).is_none());
    assert_eq!(
        run_next(home, &first, &fake, &|_, _| {}).unwrap()["state"],
        "done"
    );
    let path = jobs_dir(home).join("future.status.json");
    let mut final_status = status(home, "future");
    final_status["updated"] = json!("2099-01-01T00:00:00Z");
    final_status["finished"] = final_status["updated"].clone();
    write_atomic(&path, &final_status).unwrap();
    first.remove();
    assert!(run_next(home, &second, &fake, &|_, _| {}).is_none());
    assert_eq!(status(home, "future"), final_status);
    assert_eq!(fake.seen.lock().unwrap().len(), 1);
}

/// Git may check the file out with Windows line ends.
fn protocol_doc() -> String {
    include_str!("../../../docs/job-protocol.md").replace("\r\n", "\n")
}

/// Read the actual fenced examples so documentation edits cannot silently drift.
#[test]
fn documented_json_examples_match_the_wire_protocol() {
    let examples: Vec<Value> = protocol_doc()
        .split("```json\n")
        .skip(1)
        .map(|block| serde_json::from_str(block.split("```").next().unwrap()).unwrap())
        .collect();
    assert_eq!(examples.len(), 3);
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let mut request = examples[1].clone();
    let id = request["id"].as_str().unwrap().to_owned();
    // The literal example uses a macOS path; use the host's absolute path for execution.
    request["output_dir"] = json!(home.join("export with spaces"));
    fs::create_dir_all(jobs_dir(home)).unwrap();
    write_atomic(&jobs_dir(home).join(format!("{id}.json")), &request).unwrap();
    let fake = Fake::ok(vec![]);
    let agent = Agent::new(home, "0.1.0");
    let result = run_next(home, &agent, &fake, &|_, _| {}).unwrap();
    assert_eq!(result["state"], "done");
    assert_eq!(fake.seen.lock().unwrap().as_slice(), &[DOC.to_owned()]);
    let announcement: Value = serde_json::from_slice(&fs::read(agent_file(home)).unwrap()).unwrap();
    for key in examples[0].as_object().unwrap().keys() {
        assert!(announcement.get(key).is_some(), "{key}");
    }
    for key in examples[2].as_object().unwrap().keys() {
        assert!(result.get(key).is_some(), "{key}");
    }
    assert_eq!(announcement["features"], examples[0]["features"]);
    assert_eq!(announcement["protocols"], examples[0]["protocols"]);
}

#[test]
fn host_absolute_paths_and_windows_path_rules() {
    let paths: &[&str] = if cfg!(windows) {
        &[
            r"C:\Users\Example User\exports",
            r"\\server\shared folder\exports",
        ]
    } else {
        &[
            "/home/Example User/exports",
            "//server/shared folder/exports",
        ]
    };
    for path in paths {
        let value = json!({"id":"paths", "requested":"", "output_dir":path, "documents":[DOC]});
        assert!(parse_job("paths", &value).is_ok(), "{path}");
    }
    let bad: &[&str] = if cfg!(windows) {
        &[
            r"C:relative",
            r"\root-relative",
            r"C:\out\..\escape",
            "C:\\out\0bad",
            r"C:\",
        ]
    } else {
        &["relative", "/out/../escape", "/out\0bad", "/"]
    };
    for path in bad {
        let value = json!({"id":"paths", "requested":"", "output_dir":path, "documents":[DOC]});
        assert_eq!(
            parse_job("paths", &value).err().unwrap(),
            "\"output_dir\" must be an absolute folder path without \"..\" steps."
        );
    }
}

#[test]
fn documented_job_rejections_have_the_documented_reason() {
    let text = protocol_doc();
    let example: Value = serde_json::from_str(
        text.split("```json\n")
            .nth(2)
            .unwrap()
            .split("```")
            .next()
            .unwrap(),
    )
    .unwrap();
    let cases = [
        (
            "protocol",
            json!(2),
            "unsupported_protocol",
            "This version of CAD Lifeboat speaks job protocol 1.",
        ),
        (
            "protocol",
            json!("1"),
            "invalid_job",
            "\"protocol\" must be an integer.",
        ),
        (
            "id",
            json!("different"),
            "invalid_job",
            "\"id\" must equal the file name without .json.",
        ),
        (
            "pace",
            json!("fast"),
            "invalid_job",
            "\"pace\" must be \"normal\" or \"slow\".",
        ),
        (
            "step",
            json!(1),
            "invalid_job",
            "\"step\" must be true or false.",
        ),
        (
            "drawings",
            json!(1),
            "invalid_job",
            "\"drawings\" must be true or false.",
        ),
        (
            "action",
            json!("other"),
            "invalid_job",
            "\"action\" must be \"export\".",
        ),
        (
            "extra",
            json!(true),
            "invalid_job",
            "Unknown field \"extra\".",
        ),
        // A job names its documents, and each link names its workspace.
        (
            "all_workspaces",
            json!(true),
            "invalid_job",
            "Unknown field \"all_workspaces\".",
        ),
        (
            "linked_documents",
            json!(true),
            "invalid_job",
            "Unknown field \"linked_documents\".",
        ),
        (
            "documents",
            json!(["https://example.org"]),
            "invalid_job",
            "Document 1 is not an Onshape document link.",
        ),
    ];
    for (field, value, reason, message) in cases {
        let temp = tempfile::tempdir().unwrap();
        let mut request = example.clone();
        request["output_dir"] = json!(temp.path().join("export with spaces"));
        request[field] = value;
        let id = example["id"].as_str().unwrap();
        fs::create_dir_all(jobs_dir(temp.path())).unwrap();
        write_atomic(&jobs_dir(temp.path()).join(format!("{id}.json")), &request).unwrap();
        let fake = Fake::ok(vec![]);
        let result = run_next(
            temp.path(),
            &Agent::new(temp.path(), "1"),
            &fake,
            &|_, _| {},
        )
        .unwrap();
        assert_eq!(result["state"], "failed", "{field}");
        assert_eq!(result["reason"], reason, "{field}");
        assert_eq!(result["message"], message, "{field}");
        assert!(fake.seen.lock().unwrap().is_empty());
    }
}
