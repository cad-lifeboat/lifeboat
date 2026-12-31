//! The Fusion backup that is kept up to date, with a made-up add-in and a fixed clock.

use lifeboat_core::fusion::latest_job_result;
use lifeboat_core::fusion_backup::{
    self, answer, load, look, switch_off, switch_on, view, Answer, Ask, Event, FusionBackup, Phase,
    Place, View, FILE,
};
use lifeboat_core::jobs;
use lifeboat_core::schedule::{self, Every, Outcome, Stored};
use lifeboat_core::{fusion_export, require_backup_folder, schedule::next_after};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 2026-12-21 12:00:00 UTC, a Monday.
const MONDAY: u64 = 1_797_854_400;
const MINUTE: u64 = 60;
const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;
const DUE: u64 = MONDAY + 7 * DAY;

fn time(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

/// What the add-in's file says.
#[derive(Clone, Copy)]
enum Fusion {
    Ready,
    Button,
    Job,
    /// The file is gone: Fusion was closed, or the add-in was switched off.
    Off,
    /// The file is old and its process is gone.
    Crashed,
    /// An add-in that cannot be asked to stop.
    Old,
}

struct Test {
    root: tempfile::TempDir,
    now: u64,
    fusion: Fusion,
    asking: Option<Ask>,
    /// The folder is on a network that does not answer.
    silent: bool,
}

impl Test {
    /// An export into `out` that ended on Monday.
    fn new() -> Test {
        let test = Test {
            root: tempfile::tempdir().unwrap(),
            now: MONDAY,
            fusion: Fusion::Ready,
            asking: None,
            silent: false,
        };
        test.save_something();
        test.export("first", &test.out());
        test.end("first", "done", Value::Null, 0);
        test
    }

    /// Switched on for every week, and moved to when it is due.
    fn due(by_itself: bool) -> Test {
        let mut test = Test::new();
        test.with(|place, asking| switch_on(place, asking, Every::Week, by_itself))
            .unwrap();
        assert_eq!(test.look(), None);
        test.now = DUE;
        test
    }

    fn dir(&self) -> PathBuf {
        self.root.path().join("settings")
    }

    fn out(&self) -> PathBuf {
        self.root.path().join("out")
    }

    fn save_something(&self) {
        self.write(&self.out().join("manifest.json"), &json!({}));
    }

    fn jobs(&self) -> PathBuf {
        self.root.path().join(".cad-export").join("jobs")
    }

    fn write(&self, path: &Path, value: &Value) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value.to_string()).unwrap();
    }

    fn export(&self, id: &str, folder: &Path) {
        self.write(
            &self.jobs().join(format!("{id}.json")),
            &json!({"id": id, "requester": "CAD Lifeboat 0.1.13", "output_dir": folder}),
        );
    }

    fn status(&self, id: &str, value: &Value) {
        self.write(&self.jobs().join(format!("{id}.status.json")), value);
    }

    fn run(&mut self, id: &str) {
        self.fusion = Fusion::Job;
        let now = jobs::iso(time(self.now));
        self.status(
            id,
            &json!({"state": "running", "started": now, "updated": now}),
        );
    }

    fn end(&self, id: &str, state: &str, reason: Value, failed: u64) {
        let now = jobs::iso(time(self.now));
        self.status(
            id,
            &json!({"state": state, "reason": reason, "updated": now, "finished": now,
                "counts": {"exported": 3, "failed": failed}}),
        );
    }

    /// The add-in's file as it is at this time.
    fn addin(&self) {
        let file = self
            .root
            .path()
            .join(".cad-export/agents/fusion-bulk-export.json");
        let (busy, features) = match self.fusion {
            Fusion::Off => {
                let _ = fs::remove_file(file);
                return;
            }
            Fusion::Button => (json!("button"), json!(["export", "cancel"])),
            Fusion::Job => (json!("job"), json!(["export", "cancel"])),
            Fusion::Old => (Value::Null, json!(["export"])),
            _ => (Value::Null, json!(["export", "cancel"])),
        };
        let age = if matches!(self.fusion, Fusion::Crashed) {
            HOUR
        } else {
            0
        };
        let updated = jobs::iso(time(self.now - age));
        self.write(
            &file,
            &json!({"protocols": [1], "version": "0.8.0", "pid": 1, "updated": updated,
                "busy": busy, "features": features}),
        );
    }

    fn with<T>(&mut self, work: impl FnOnce(&Place, &mut Option<Ask>) -> T) -> T {
        self.addin();
        let dir = self.dir();
        let silent = self.silent;
        let place = Place {
            dir: &dir,
            home: self.root.path(),
            installed: Some("0.8.0"),
            now: time(self.now),
            alive: &|_| false,
            folder: &|folder| (!silent).then(|| require_backup_folder(folder)),
        };
        work(&place, &mut self.asking)
    }

    fn look(&mut self) -> Option<Event> {
        self.with(look)
    }

    /// The timer of the app for this long: what it tells.
    fn pass(&mut self, seconds: u64) -> Vec<Event> {
        let end = self.now + seconds;
        let mut events = Vec::new();
        while self.now < end {
            self.now += 30;
            events.extend(self.look());
        }
        events
    }

    fn answer(&mut self, what: Answer) -> Result<(), String> {
        self.with(|place, asking| answer(place, asking, what))
    }

    fn view(&mut self) -> View {
        self.with(|place, asking| view(place, asking))
    }

    fn phase(&mut self) -> Phase {
        self.view().phase.unwrap()
    }

    fn backup(&self) -> FusionBackup {
        let Stored::On(backup) = load(&self.dir()) else {
            panic!("the backup is on");
        };
        backup
    }

    /// The id of the export that was started.
    fn job(&self) -> String {
        self.backup().job.expect("an export was started").id
    }

    fn started(&self) -> bool {
        self.backup().job.is_some()
    }
}

const TOLD: Event = Event::Ask { by_itself: true };
const ASKED: Event = Event::Ask { by_itself: false };

#[test]
fn a_finished_export_is_offered_and_counts_as_the_first_backup() {
    let mut test = Test::new();
    test.now += HOUR;
    assert_eq!(test.view().offer.as_deref(), Some("first"));
    test.with(|place, asking| switch_on(place, asking, Every::Week, false))
        .unwrap();
    let backup = test.backup();
    assert_eq!(backup.output_dir, test.out());
    assert_eq!((backup.next, backup.start_by_itself), (DUE, false));
    let last = backup.last.unwrap();
    assert_eq!((last.at, last.outcome), (MONDAY, Outcome::Done));
    let view = test.view();
    assert_eq!((view.state, view.offer), ("on", None));

    // An export into another folder can replace it. One that was stopped cannot.
    test.now += HOUR;
    let other = test.root.path().join("other");
    test.write(&other.join("manifest.json"), &json!({}));
    test.export("second", &other);
    test.end("second", "done", Value::Null, 2);
    assert_eq!(test.view().offer.as_deref(), Some("second"));
    test.end("second", "canceled", json!("canceled"), 0);
    assert_eq!(test.view().offer, None);
    let refused = test.with(|place, asking| switch_on(place, asking, Every::Day, true));
    assert!(refused.unwrap_err().starts_with("Finish a Fusion export"));
}

#[test]
fn with_start_by_itself_a_due_backup_is_told_and_starts_after_ten_minutes() {
    let mut test = Test::due(true);
    assert_eq!(test.look(), Some(TOLD));
    assert_eq!(test.phase(), Phase::Asking);
    assert_eq!(test.view().starts, Some(DUE + 10 * MINUTE));
    assert_eq!(test.pass(10 * MINUTE - 30), []);
    assert!(!test.started());
    assert_eq!(test.pass(30), [Event::Started]);
    let id = test.job();
    let job: Value =
        serde_json::from_slice(&fs::read(test.jobs().join(format!("{id}.json"))).unwrap()).unwrap();
    assert_eq!(job["output_dir"], json!(test.out()));
    assert_eq!(test.phase(), Phase::Running);
}

#[test]
fn without_it_a_due_backup_waits_for_start_now() {
    let mut test = Test::due(false);
    assert_eq!(test.look(), Some(ASKED));
    assert_eq!(test.view().starts, None);
    assert_eq!(test.pass(5 * HOUR), []);
    assert!(!test.started());
    assert_eq!(test.phase(), Phase::Asking);
    test.answer(Answer::Start).unwrap();
    assert!(test.started());
    assert!(test.answer(Answer::Skip).is_err(), "it has started already");
}

#[test]
fn in_an_hour_asks_again_and_skip_waits_for_the_next_date() {
    for by_itself in [true, false] {
        let asked = Some(Event::Ask { by_itself });
        let mut test = Test::due(by_itself);
        assert_eq!(test.look(), asked);
        test.answer(Answer::Hour).unwrap();
        assert_eq!(test.phase(), Phase::Later);
        assert_eq!(test.pass(HOUR - 30), []);
        assert_eq!(test.pass(30), Vec::from_iter(asked));
        test.answer(Answer::Skip).unwrap();
        assert_eq!(test.phase(), Phase::NotDue);
        assert_eq!(test.backup().next, test.now + 7 * DAY);
        assert_eq!(test.pass(2 * HOUR), []);
        assert!(!test.started());
    }
}

#[test]
fn while_fusion_exports_nothing_is_asked() {
    let mut test = Test::due(true);
    test.fusion = Fusion::Button;
    assert_eq!(test.pass(HOUR), []);
    assert_eq!(test.phase(), Phase::Busy);
    test.fusion = Fusion::Ready;
    assert_eq!(test.pass(30), [TOLD]);
    // An export that begins during the message takes it away, and the ten minutes begin again.
    test.pass(5 * MINUTE);
    test.fusion = Fusion::Button;
    assert_eq!(test.pass(HOUR), []);
    test.fusion = Fusion::Ready;
    assert_eq!(test.pass(9 * MINUTE), [TOLD]);
    assert!(!test.started());
}

#[test]
fn while_fusion_is_closed_there_is_one_notification_a_day() {
    for off in [Fusion::Off, Fusion::Crashed] {
        let mut test = Test::due(true);
        test.fusion = off;
        let mut events = Vec::new();
        for hour in 0..3 * 24 {
            test.now = DUE + hour * HOUR;
            events.extend(test.look());
            // Also when the app was closed in between.
            test.asking = None;
        }
        assert_eq!(events, vec![Event::Remind(Phase::Closed); 3]);
        assert_eq!(test.phase(), Phase::Closed);
        assert!(test
            .answer(Answer::Start)
            .unwrap_err()
            .starts_with("Open Fusion"));
        test.fusion = Fusion::Ready;
        assert_eq!(test.look(), Some(TOLD));
    }
}

#[test]
fn an_add_in_that_is_too_old_is_said() {
    let mut test = Test::due(true);
    test.fusion = Fusion::Old;
    assert_eq!(test.pass(HOUR), [Event::Remind(Phase::TooOld)]);
    assert!(test
        .answer(Answer::Start)
        .unwrap_err()
        .starts_with("Update"));
}

#[test]
fn a_missing_folder_is_waited_for_and_never_created() {
    let mut test = Test::due(true);
    fs::remove_dir_all(test.out()).unwrap();
    // Told once a day: without its drive, the backup would never run again.
    assert_eq!(test.pass(HOUR), [Event::Remind(Phase::NoFolder)]);
    let (_, text) = Event::Remind(Phase::NoFolder).words().unwrap();
    assert!(text.contains("connect the drive"));
    assert_eq!(test.phase(), Phase::NoFolder);
    assert!(test.answer(Answer::Start).is_err());
    assert!(!test.out().exists());

    // An empty folder is only the place where the disk belongs: Fusion would export everything
    // again, onto the wrong disk.
    fs::create_dir_all(test.out()).unwrap();
    assert_eq!(test.pass(HOUR), []);
    assert_eq!(test.phase(), Phase::NoFolder);
    let error = test.answer(Answer::Start).unwrap_err();
    assert!(
        error.contains("is empty. Connect your backup disk"),
        "{error}"
    );
    assert!(!test.started());
    test.save_something();
    assert_eq!(test.pass(30), [TOLD]);
}

#[test]
fn a_folder_that_does_not_answer_is_waited_for() {
    let mut test = Test::due(true);
    test.silent = true;
    assert_eq!(test.pass(HOUR), [Event::Remind(Phase::NoFolder)]);
    assert_eq!(test.phase(), Phase::NoFolder);
    let error = test.answer(Answer::Start).unwrap_err();
    assert!(error.starts_with("The folder does not answer."), "{error}");
    assert!(!test.started());
    test.silent = false;
    assert_eq!(test.pass(30), [TOLD]);

    // It stops answering while Fusion exports: the end is noted once the folder can be read, with
    // what the file in it says.
    test.answer(Answer::Start).unwrap();
    let id = test.job();
    test.run(&id);
    let started = jobs::iso(time(test.now));
    test.now += HOUR;
    let finished = jobs::iso(time(test.now));
    let file = test.out().join("autorun-result.json");
    test.write(&file, &json!({"finished": finished, "discovery_errors": 1}));
    test.status(
        &id,
        &json!({"state": "done", "started": started, "finished": finished, "updated": finished,
            "counts": {"exported": 3, "failed": 0}, "result": file}),
    );
    test.fusion = Fusion::Ready;
    test.silent = true;
    assert_eq!(test.look(), None);
    assert_eq!(test.view().offer, None);
    assert!(test.started());
    // Fusion can be used again, so it is not shown as running.
    assert_eq!(test.phase(), Phase::NoFolder);
    let error = test.answer(Answer::Start).unwrap_err();
    assert!(error.starts_with("The folder does not answer."), "{error}");
    test.silent = false;
    assert!(matches!(test.look(), Some(Event::Ended { .. })));
    let last = test.backup().last.unwrap();
    assert_eq!(last.reason.as_deref(), Some("unread"));

    // Switching off never needs the folder.
    test.silent = true;
    test.with(switch_off).unwrap();
    assert_eq!(test.view().state, "off");
}

#[test]
fn a_backup_whose_drive_is_gone_at_its_end_is_not_called_complete() {
    let mut test = Test::due(false);
    test.answer(Answer::Start).unwrap();
    let id = test.job();
    test.run(&id);
    let started = jobs::iso(time(test.now));
    test.now += HOUR;
    // It ends while the app is closed, and the drive is unplugged before the app opens again.
    let ended = test.now;
    let finished = jobs::iso(time(ended));
    let file = test.out().join("autorun-result.json");
    test.write(&file, &json!({"finished": finished, "discovery_errors": 1}));
    test.status(
        &id,
        &json!({"state": "done", "started": started, "finished": finished, "updated": finished,
            "counts": {"exported": 3, "failed": 0}, "result": file}),
    );
    test.fusion = Fusion::Ready;
    let away = test.root.path().join("away");
    fs::rename(test.out(), &away).unwrap();
    test.now += HOUR;
    assert_eq!(test.look(), None);
    let view = test.view();
    assert_eq!((view.phase, view.offer), (Some(Phase::NoFolder), None));
    assert_eq!(view.last.unwrap().at, MONDAY, "not noted yet");
    let error = test.answer(Answer::Start).unwrap_err();
    assert!(error.contains("is not there."), "{error}");
    // Nobody would hear about it otherwise, but once a day is enough.
    test.now += DAY;
    assert_eq!(test.pass(HOUR), [Event::Remind(Phase::NoFolder)]);
    fs::rename(&away, test.out()).unwrap();
    assert!(matches!(test.look(), Some(Event::Ended { last, .. }) if last.at == ended));
    let last = test.backup().last.unwrap();
    assert_eq!(last.outcome, Outcome::Failed);
    assert_eq!(last.reason.as_deref(), Some(fusion_export::UNREAD));
}

#[test]
fn a_backup_that_failed_is_told_without_its_folder() {
    for silent in [true, false] {
        let mut test = Test::due(false);
        test.answer(Answer::Start).unwrap();
        let id = test.job();
        test.run(&id);
        test.now += HOUR;
        test.end(&id, "failed", json!("output_missing"), 0);
        test.fusion = Fusion::Ready;
        test.silent = silent;
        fs::remove_dir_all(test.out()).unwrap();
        assert!(matches!(test.look(), Some(Event::Ended { .. })));
        let last = test.backup().last.unwrap();
        assert_eq!(last.reason.as_deref(), Some("output_missing"));
    }
}

#[test]
fn a_missed_date_is_made_up_once() {
    let mut test = Test::due(false);
    test.now = MONDAY + 60 * DAY;
    assert_eq!(test.look(), Some(ASKED));
    test.answer(Answer::Start).unwrap();
    let id = test.job();
    test.run(&id);
    assert_eq!(test.pass(HOUR), []);
    test.end(&id, "done", Value::Null, 0);
    test.fusion = Fusion::Ready;
    let ended = test.now;
    assert!(matches!(test.look(), Some(Event::Ended { ran, .. }) if ran >= HOUR));
    assert_eq!(test.backup().next, ended + 7 * DAY);
    assert_eq!(test.pass(3 * HOUR), []);
}

#[test]
fn a_clock_set_back_counts_from_now() {
    let mut test = Test::due(true);
    test.answer(Answer::Hour).unwrap();
    test.now = MONDAY - 400 * DAY;
    assert_eq!(test.look(), None);
    let backup = test.backup();
    assert_eq!(backup.next, test.now + 7 * DAY);
    assert_eq!(backup.later, Some(test.now + HOUR));
    // During the message: the ten minutes begin again.
    let mut test = Test::due(true);
    test.now += DAY;
    assert_eq!(test.look(), Some(TOLD));
    test.now -= HOUR;
    assert_eq!(test.look(), Some(TOLD));
    assert_eq!(test.view().starts, Some(test.now + 10 * MINUTE));
}

#[test]
fn a_restart_or_sleep_during_the_message_begins_it_again() {
    for restart in [true, false] {
        let mut test = Test::due(true);
        assert_eq!(test.pass(5 * MINUTE), [TOLD]);
        if restart {
            test.asking = None;
        }
        test.now += 8 * HOUR;
        assert_eq!(test.look(), Some(TOLD));
        assert_eq!(test.pass(10 * MINUTE - 30), []);
        assert_eq!(test.pass(30), [Event::Started]);
    }
}

#[test]
fn a_restart_during_the_export_finds_how_it_ended() {
    let mut test = Test::due(false);
    test.answer(Answer::Start).unwrap();
    let id = test.job();
    test.run(&id);
    test.pass(HOUR);
    test.asking = None;
    assert_eq!(test.look(), None);
    assert_eq!(test.phase(), Phase::Running);
    // It ends while the app is closed, for longer than a week.
    test.now += HOUR;
    let ended = test.now;
    test.end(&id, "done", Value::Null, 0);
    test.fusion = Fusion::Ready;
    test.now += 10 * DAY;
    assert!(matches!(test.look(), Some(Event::Ended { last, .. }) if last.at == ended));
    assert_eq!(test.backup().next, next_after(Every::Week, ended));
    assert_eq!(test.pass(30), [ASKED]);
}

#[test]
fn every_end_is_noted_with_its_reason_and_the_next_date() {
    let null = Value::Null;
    for (state, reason, failed, outcome, noted) in [
        ("done", null.clone(), 0, Outcome::Done, None),
        ("done", null, 2, Outcome::Failed, Some("failures")),
        (
            "failed",
            json!("memory"),
            0,
            Outcome::Failed,
            Some("memory"),
        ),
        (
            "failed",
            json!("interrupted"),
            0,
            Outcome::Failed,
            Some("interrupted"),
        ),
        // Never a text: it could hold a name.
        (
            "failed",
            json!("My lamp"),
            0,
            Outcome::Failed,
            Some("error"),
        ),
        ("canceled", json!("canceled"), 0, Outcome::Stopped, None),
    ] {
        let mut test = Test::due(false);
        test.answer(Answer::Start).unwrap();
        let id = test.job();
        test.run(&id);
        assert_eq!(test.pass(MINUTE), []);
        test.end(&id, state, reason, failed);
        test.fusion = Fusion::Ready;
        assert!(matches!(test.look(), Some(Event::Ended { .. })));
        let backup = test.backup();
        let last = backup.last.unwrap();
        assert_eq!((last.outcome, last.reason.as_deref()), (outcome, noted));
        assert_eq!((backup.next, backup.job), (test.now + 7 * DAY, None));
    }
}

#[test]
fn an_export_that_could_not_read_every_folder_is_not_done() {
    for (found, noted) in [
        (json!({"discovery_errors": 2}), Some("unread")),
        (json!({"tool_libraries": {"failed": 1}}), Some("unread")),
        (json!({"tool_libraries": {"unreadable": 1}}), Some("unread")),
        (json!({"discovery_errors": 0, "tool_libraries": {}}), None),
        // Damaged: nothing is known, and nothing is made up.
        (json!([]), None),
    ] {
        let mut test = Test::due(false);
        test.answer(Answer::Start).unwrap();
        let id = test.job();
        test.run(&id);
        let started = jobs::iso(time(test.now));
        test.pass(HOUR);
        let finished = jobs::iso(time(test.now));
        let file = test.out().join("autorun-result.json");
        let mut result = found;
        if result.is_object() {
            result["finished"] = json!(finished);
        }
        test.write(&file, &result);
        let status = json!({"state": "done", "started": started, "finished": finished,
            "updated": finished, "counts": {"exported": 3, "failed": 0}, "result": file});
        test.status(&id, &status);
        test.fusion = Fusion::Ready;
        assert!(matches!(test.look(), Some(Event::Ended { .. })));
        let last = test.backup().last.unwrap();
        assert_eq!(last.reason.as_deref(), noted, "{result}");
        assert_eq!(last.outcome == Outcome::Done, noted.is_none());
        // The page of the export says the same, and it can still be kept up to date.
        let page = latest_job_result(test.root.path()).unwrap();
        assert_eq!(page.unread, noted.is_some());
        assert!(fusion_export::last_finished(test.root.path(), &|_| true)
            .unwrap()
            .ended
            .is_whole());

        // A later export into the folder wrote its own result over this one: it says nothing here.
        if result.is_object() {
            result["finished"] = json!(jobs::iso(time(test.now + HOUR)));
            result["discovery_errors"] = json!(9);
            test.write(&file, &result);
            let page = latest_job_result(test.root.path()).unwrap();
            assert!(!page.unread);
        }
    }
}

#[test]
fn a_status_that_cannot_be_read_is_not_a_crash_at_once() {
    let mut test = Test::due(false);
    test.answer(Answer::Start).unwrap();
    let id = test.job();
    let file = test.jobs().join(format!("{id}.status.json"));
    fs::write(&file, "{\"state\":").unwrap();
    assert_eq!(test.pass(MINUTE), []);
    assert_eq!(test.job(), id);
    // Fusion says that it exports, so it does, however long the file stays like this.
    test.fusion = Fusion::Job;
    assert_eq!(test.pass(HOUR), []);
    assert_eq!(test.job(), id);
    // Fusion no longer exports, and nobody knows how it ended.
    test.fusion = Fusion::Ready;
    assert!(matches!(test.look(), Some(Event::Ended { .. })));
    let last = test.backup().last.unwrap();
    assert_eq!(last.reason.as_deref(), Some(fusion_export::LOST));
}

#[test]
fn a_crash_of_fusion_is_not_done() {
    let mut test = Test::due(false);
    test.answer(Answer::Start).unwrap();
    let id = test.job();
    test.run(&id);
    test.pass(HOUR);
    test.fusion = Fusion::Crashed;
    let Some(event) = test.look() else {
        panic!("the end is told");
    };
    assert!(event.words().unwrap().0.contains("not complete"));
    let last = test.backup().last.unwrap();
    assert_eq!(last.outcome, Outcome::Failed);
    assert_eq!(last.reason.as_deref(), Some(fusion_export::LOST));
}

#[test]
fn an_export_fusion_did_not_take_never_runs_later_by_surprise() {
    // Fusion is closed right after the start.
    let mut test = Test::due(false);
    test.answer(Answer::Start).unwrap();
    let id = test.job();
    test.fusion = Fusion::Off;
    assert_eq!(test.look(), Some(Event::Remind(Phase::Closed)));
    assert!(!test.jobs().join(format!("{id}.json")).exists());
    assert_eq!(test.phase(), Phase::Closed);
    test.fusion = Fusion::Ready;
    assert_eq!(test.pass(30), [ASKED]);

    // Fusion took it, but it still waits behind another export.
    let mut test = Test::due(false);
    test.answer(Answer::Start).unwrap();
    let id = test.job();
    test.status(&id, &json!({"state": "queued"}));
    test.fusion = Fusion::Button;
    assert_eq!(test.pass(11 * MINUTE), []);
    assert!(test.jobs().join(format!("{id}.cancel")).exists());
    assert_eq!(test.phase(), Phase::Later);

    // The person cancels it on the Fusion page.
    let mut test = Test::due(false);
    test.answer(Answer::Start).unwrap();
    assert!(fusion_export::stop(test.root.path()).unwrap().withdrawn);
    assert!(matches!(test.look(), Some(Event::Ended { .. })));
    assert_eq!(test.backup().last.unwrap().outcome, Outcome::Stopped);
}

#[test]
fn an_export_started_on_the_page_into_the_same_folder_is_the_backup() {
    let mut test = Test::due(false);
    test.now = MONDAY + DAY;
    let other = test.root.path().join("other");
    test.export("elsewhere", &other);
    test.run("elsewhere");
    assert_eq!(test.pass(MINUTE), []);
    assert!(!test.started());
    test.end("elsewhere", "done", Value::Null, 0);
    test.export("here", &test.out());
    test.run("here");
    assert_eq!(test.pass(MINUTE), []);
    assert_eq!(test.job(), "here");
    test.end("here", "done", Value::Null, 0);
    test.fusion = Fusion::Ready;
    assert!(matches!(test.look(), Some(Event::Ended { .. })));
    assert_eq!(test.backup().next, test.now + 7 * DAY);
}

#[test]
fn an_export_from_the_page_that_ends_at_once_is_still_noted() {
    let mut test = Test::due(false);
    let (out, other) = (test.out(), test.root.path().join("other"));
    test.with(|place, asking| fusion_backup::started(place, asking, "elsewhere", &other));
    assert!(!test.started());
    test.export("short", &out);
    test.with(|place, asking| fusion_backup::started(place, asking, "short", &out));
    test.end("short", "failed", json!("folder_busy"), 0);
    assert!(matches!(test.look(), Some(Event::Ended { .. })));
    let last = test.backup().last.unwrap();
    assert_eq!(last.reason.as_deref(), Some("folder_busy"));
}

#[test]
fn an_export_from_the_page_right_after_the_backup_notes_both() {
    let mut test = Test::due(false);
    test.answer(Answer::Start).unwrap();
    let first = test.job();
    test.run(&first);
    test.pass(MINUTE);
    // It ends, and the person starts the next one before the app looks again.
    test.end(&first, "failed", json!("disk_full"), 0);
    test.fusion = Fusion::Ready;
    let out = test.out();
    test.export("second", &out);
    let ended = test.with(|place, asking| fusion_backup::started(place, asking, "second", &out));
    let Some(Event::Ended { last, .. }) = ended else {
        panic!("the end of the first one is told");
    };
    assert_eq!(last.reason.as_deref(), Some("disk_full"));
    assert_eq!(test.job(), "second");
    test.end("second", "done", Value::Null, 0);
    assert!(matches!(test.look(), Some(Event::Ended { .. })));
    assert_eq!(test.backup().last.unwrap().outcome, Outcome::Done);
}

#[test]
fn start_by_itself_can_be_changed_during_the_message() {
    let mut test = Test::due(false);
    assert_eq!(test.pass(HOUR), [ASKED]);
    test.with(|place, asking| fusion_backup::set_start_by_itself(place, asking, true))
        .unwrap();
    // Never at once: the ten minutes begin now, and the window says so at once.
    assert_eq!(test.view().starts, Some(test.now + 10 * MINUTE));
    assert_eq!(test.pass(9 * MINUTE), []);
    test.with(|place, asking| fusion_backup::set_start_by_itself(place, asking, false))
        .unwrap();
    assert_eq!(test.view().starts, None);
    assert_eq!(test.pass(HOUR), []);
    assert!(!test.started());
    test.with(|place, asking| fusion_backup::set_start_by_itself(place, asking, true))
        .unwrap();
    assert_eq!(test.pass(10 * MINUTE - 30), []);
    assert_eq!(test.pass(30), [Event::Started]);
}

#[test]
fn an_export_that_has_just_ended_is_not_shown_as_running() {
    let mut test = Test::due(false);
    test.answer(Answer::Start).unwrap();
    let id = test.job();
    test.run(&id);
    test.pass(MINUTE);
    test.end(&id, "failed", json!("memory"), 0);
    test.fusion = Fusion::Ready;
    let view = test.view();
    assert_eq!(view.phase, Some(Phase::NotDue));
    assert_eq!(view.next, Some(test.now + 7 * DAY));
    assert_eq!(view.last.unwrap().reason.as_deref(), Some("memory"));
    // Only shown: the next look saves it and tells it.
    assert_eq!(test.job(), id);
    assert!(matches!(test.look(), Some(Event::Ended { .. })));
    assert!(!test.started());
    // One that Fusion has not taken stays as it is: looking at the window changes nothing.
    test.answer(Answer::Start).unwrap();
    let id = test.job();
    test.fusion = Fusion::Off;
    assert_eq!(test.phase(), Phase::Running);
    assert!(test.jobs().join(format!("{id}.json")).exists());
}

#[cfg(unix)]
#[test]
fn nothing_starts_by_itself_while_the_settings_cannot_be_saved() {
    use std::os::unix::fs::PermissionsExt;
    let mut test = Test::due(true);
    let allow = |mode| {
        let dir = test.root.path().join("settings");
        move || fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap()
    };
    let (lock, unlock) = (allow(0o500), allow(0o700));
    lock();
    if fs::write(test.dir().join("probe"), b"").is_ok() {
        // An administrator may write anywhere.
        return;
    }
    assert_eq!(test.look(), Some(ASKED));
    assert_eq!(test.view().starts, None);
    assert_eq!(test.pass(HOUR), []);
    test.fusion = Fusion::Off;
    // Not every half minute. The window has the line.
    assert_eq!(test.pass(HOUR), []);
    assert_eq!(test.phase(), Phase::Closed);
    test.fusion = Fusion::Ready;
    unlock();
    assert!(!test.started());
    assert_eq!(test.pass(30), [TOLD]);
}

#[cfg(unix)]
#[test]
fn the_ten_minutes_begin_once_the_settings_can_be_saved_again() {
    use std::os::unix::fs::PermissionsExt;
    let mut test = Test::due(true);
    let dir = test.dir();
    let allow = |mode| fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
    allow(0o500);
    if fs::write(dir.join("probe"), b"").is_ok() {
        // An administrator may write anywhere.
        return;
    }
    assert_eq!(test.pass(5 * MINUTE), [ASKED]);
    allow(0o700);
    // The message is still on the screen, and now it names the time.
    assert_eq!(test.pass(30), [TOLD]);
    assert_eq!(test.view().starts, Some(test.now + 10 * MINUTE));
    assert_eq!(test.pass(10 * MINUTE - 30), []);
    assert_eq!(test.pass(30), [Event::Started]);
}

#[test]
fn switching_off_takes_back_only_what_fusion_has_not_started() {
    let mut test = Test::due(false);
    test.answer(Answer::Start).unwrap();
    let id = test.job();
    test.with(switch_off).unwrap();
    assert!(!test.jobs().join(format!("{id}.json")).exists());
    assert_eq!(load(&test.dir()), Stored::Off);
    assert_eq!(test.look(), None);
    assert!(test.answer(Answer::Start).is_err());

    let mut test = Test::due(false);
    test.answer(Answer::Start).unwrap();
    let id = test.job();
    test.run(&id);
    test.with(switch_off).unwrap();
    assert!(!test.jobs().join(format!("{id}.cancel")).exists());
}

/// A file as version 0.1.13 writes it, without the choices that came later.
fn onshape(folder: &Path, next: u64) -> Value {
    json!({"version": 1, "every": "week", "output_dir": folder, "step": true, "drawings": true,
        "slow": false, "wait_for_allowance": true, "all_workspaces": false, "next": next,
        "last": {"at": MONDAY, "outcome": "done"}})
}

#[test]
fn both_backups_can_be_due_at_once_and_keep_their_own_dates() {
    let mut test = Test::due(true);
    let file = test.dir().join(schedule::FILE);
    test.write(&file, &onshape(&test.out(), DUE));
    let before = fs::read(&file).unwrap();
    assert_eq!(test.look(), Some(TOLD));
    let Stored::On(mut backup) = schedule::load(&test.dir()) else {
        panic!("an old file is read");
    };
    assert!(backup.due(DUE));
    test.answer(Answer::Start).unwrap();
    assert_eq!(fs::read(&file).unwrap(), before, "not touched by the other");

    // The Onshape one runs and ends. The Fusion one still runs.
    backup.begin(DUE);
    backup.note(Outcome::Failed, DUE + HOUR);
    schedule::save(&test.dir(), &backup).unwrap();
    assert!(test.started());
    let id = test.job();
    test.run(&id);
    test.now += 2 * HOUR;
    test.end(&id, "done", Value::Null, 0);
    test.fusion = Fusion::Ready;
    test.look();
    assert_eq!(test.backup().next, DUE + 2 * HOUR + 7 * DAY);
    assert_eq!(test.backup().last.unwrap().outcome, Outcome::Done);
    assert_eq!(schedule::load(&test.dir()), Stored::On(backup));
}

#[test]
fn a_damaged_file_of_one_backup_leaves_the_other_alone() {
    let mut test = Test::due(true);
    let onshape_file = test.dir().join(schedule::FILE);
    let fusion_file = test.dir().join(FILE);
    let good = fs::read(&fusion_file).unwrap();
    test.write(&onshape_file, &onshape(&test.out(), DUE));

    let mut wrong_id: Value = serde_json::from_slice(&good).unwrap();
    wrong_id["job"] = json!({"id": "../elsewhere", "since": 1});
    let mut newer: Value = serde_json::from_slice(&good).unwrap();
    newer["version"] = json!(2);
    for text in [
        String::new(),
        "{\"version\":".into(),
        wrong_id.to_string(),
        newer.to_string(),
    ] {
        fs::write(&fusion_file, &text).unwrap();
        assert_eq!(fusion_backup::load(&test.dir()), Stored::Damaged);
        assert_eq!(test.look(), None);
        assert_eq!(test.view().state, "damaged");
        assert_eq!(fs::read_to_string(&fusion_file).unwrap(), text);
        assert!(matches!(schedule::load(&test.dir()), Stored::On(_)));
    }

    fs::write(&fusion_file, good).unwrap();
    fs::write(&onshape_file, "{").unwrap();
    assert_eq!(schedule::load(&test.dir()), Stored::Damaged);
    assert_eq!(test.look(), Some(TOLD));
}

#[test]
fn the_notification_names_the_ten_minutes_only_when_it_starts_by_itself() {
    let (title, text) = TOLD.words().unwrap();
    assert_eq!(title, "The Fusion backup starts in 10 minutes");
    assert!(text.starts_with("Fusion can't be used while it runs."));
    // No time is promised when nothing starts by itself.
    assert!(!ASKED.words().unwrap().0.contains("minutes"));
    assert!(Event::Started.words().is_none());
}
