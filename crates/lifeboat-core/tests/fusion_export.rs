//! Start and Stop of a Fusion export, against a fake add-in folder.

use lifeboat_core::fusion::running_job_progress;
use lifeboat_core::fusion_export::{current_at, start_at, stop, Current};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const NOW: &str = "2026-12-01T10:00:00+00:00";

fn now() -> SystemTime {
    lifeboat_core::fusion::parse_utc(NOW).unwrap()
}

fn alive(_: u32) -> bool {
    false
}

struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new() -> Home {
        Home {
            dir: tempfile::tempdir().unwrap(),
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn out(&self) -> PathBuf {
        self.path().join("out")
    }

    fn jobs(&self) -> PathBuf {
        self.path().join(".cad-export").join("jobs")
    }

    fn write(&self, path: PathBuf, value: &Value) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value.to_string()).unwrap();
    }

    fn addin(&self, busy: Option<&str>, features: &[&str]) {
        self.write(
            self.path()
                .join(".cad-export/agents/fusion-bulk-export.json"),
            &json!({"protocols": [1], "version": "0.8.0", "updated": NOW, "busy": busy,
                    "features": features}),
        );
    }

    fn idle(&self) {
        self.addin(None, &["export", "cancel"]);
    }

    fn start(&self) -> Result<String, String> {
        start_at(self.path(), Some("0.8.0"), &self.out(), now(), &alive)
    }

    fn current(&self) -> Option<Current> {
        current_at(self.path(), now(), &alive)
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.jobs())
            .map(|entries| {
                entries
                    .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// The job Lifeboat wrote: its id and content.
    fn job(&self) -> (String, Value) {
        let name = self
            .names()
            .into_iter()
            .find(|n| n.starts_with("lifeboat-") && !n.contains(".status.") && n.ends_with(".json"))
            .unwrap();
        let value = serde_json::from_slice(&fs::read(self.jobs().join(&name)).unwrap()).unwrap();
        (name.trim_end_matches(".json").to_owned(), value)
    }

    fn status(&self, id: &str, state: &str, updated: &str) {
        self.write(
            self.jobs().join(format!("{id}.status.json")),
            &json!({"state": state, "updated": updated, "started": updated, "finished": updated,
                    "progress": {"done": 1, "total": 2}}),
        );
    }

    /// A job another program wrote, running.
    fn other(&self) {
        self.write(
            self.jobs().join("other.json"),
            &json!({"requester": "Another program", "output_dir": "/x"}),
        );
        self.status("other", "running", NOW);
    }
}

#[test]
fn a_start_writes_a_job_the_add_in_takes() {
    let home = Home::new();
    home.idle();
    home.start().unwrap();
    let (id, job) = home.job();
    assert_eq!(job["id"], id.as_str());
    assert_eq!(job["protocol"], 1);
    assert_eq!(job["action"], "export");
    assert_eq!(job["requested"], "2026-12-01T10:00:00.000+00:00");
    assert_eq!(job["output_dir"], json!(home.out()));
    assert!(job["requester"]
        .as_str()
        .unwrap()
        .starts_with("CAD Lifeboat "));
    // Only fields every add-in with jobs knows: it refuses a job with any other.
    assert_eq!(job.as_object().unwrap().len(), 6);
    assert_eq!(
        home.current(),
        Some(Current {
            waiting: true,
            stopping: false
        })
    );
    assert!(home.start().unwrap_err().contains("already"));
}

#[test]
fn a_start_that_cannot_run_says_what_to_do_and_writes_nothing() {
    let home = Home::new();
    assert!(home.start().unwrap_err().contains("switch on"));
    let error = start_at(home.path(), Some("0.3.5"), &home.out(), now(), &alive).unwrap_err();
    assert!(error.starts_with("Update the add-in"));
    home.addin(None, &["export"]);
    assert!(home.start().unwrap_err().starts_with("Update the add-in"));
    for busy in ["button", "job"] {
        home.addin(Some(busy), &["export", "cancel"]);
        assert!(home.start().unwrap_err().contains("already exporting"));
    }
    home.idle();
    assert!(start_at(home.path(), None, Path::new("relative"), now(), &alive).is_err());
    assert!(home.names().is_empty());
}

#[test]
fn a_restarted_app_finds_its_job_and_no_other() {
    let home = Home::new();
    home.idle();
    home.other();
    assert_eq!(home.current(), None);
    assert!(!running_job_progress(home.path()).unwrap().mine);
    home.start().unwrap();
    let (id, _) = home.job();
    fs::remove_file(home.jobs().join("other.status.json")).unwrap();
    home.addin(Some("job"), &["export", "cancel"]);
    home.status(&id, "running", NOW);
    assert_eq!(
        home.current(),
        Some(Current {
            waiting: false,
            stopping: false
        })
    );
    assert!(running_job_progress(home.path()).unwrap().mine);
    // Fusion can hold a status back while it works on one large design.
    home.status(&id, "running", "2026-12-01T09:00:00+00:00");
    assert!(home.current().is_some());
    // A status a crashed Fusion left behind is not a running export.
    home.idle();
    assert_eq!(home.current(), None);
}

#[test]
fn stop_cancels_a_running_job_of_ours_only() {
    let home = Home::new();
    home.idle();
    home.start().unwrap();
    let (id, _) = home.job();
    home.status(&id, "running", NOW);
    home.other();
    assert!(!stop(home.path()).unwrap().withdrawn);
    assert!(home.jobs().join(format!("{id}.cancel")).exists());
    assert!(home.jobs().join(format!("{id}.json")).exists());
    assert!(!home.jobs().join("other.cancel").exists());
    assert_eq!(
        home.current(),
        Some(Current {
            waiting: false,
            stopping: true
        })
    );
}

#[test]
fn stop_withdraws_a_job_fusion_has_not_taken() {
    let home = Home::new();
    home.idle();
    home.start().unwrap();
    let (id, _) = home.job();
    assert!(stop(home.path()).unwrap().withdrawn);
    assert!(!home.jobs().join(format!("{id}.json")).exists());
    assert_eq!(home.current(), None);
}

#[test]
fn a_new_start_removes_only_our_older_ended_jobs() {
    let home = Home::new();
    home.idle();
    for (id, finished) in [("a", "2026-11-01"), ("b", "2026-11-02")] {
        home.write(
            home.jobs().join(format!("{id}.json")),
            &json!({"requester": "CAD Lifeboat 0.1.0"}),
        );
        home.status(id, "done", &format!("{finished}T10:00:00+00:00"));
    }
    home.other();
    home.status("other", "done", NOW);
    let later = now() + Duration::from_secs(1);
    start_at(home.path(), Some("0.8.0"), &home.out(), later, &alive).unwrap();
    let names = home.names();
    assert!(!names.iter().any(|n| n.starts_with("a.")));
    for kept in ["b.json", "b.status.json", "other.json", "other.status.json"] {
        assert!(names.iter().any(|n| n == kept), "{kept}");
    }
}
