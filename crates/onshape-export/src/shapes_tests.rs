//! Exports that save the shape of every Part Studio before the first history.
use super::waiting_tests::{answer, id, write_download, Answer, TestClock};
use super::*;
use crate::test_support::tmp_dir;
use std::cell::RefCell;

pub(super) const DOCUMENTS: usize = 6;
const HOUR: Duration = Duration::from_secs(3600);
/// Histories that the account gives out before it needs 12 hours.
const HISTORIES: u64 = 5;

/// Documents with two Part Studios, one without parts, a text file, and a drawing.
pub(super) struct Account<'a> {
    clock: &'a TestClock,
    pub(super) asked: Vec<String>,
    since: Option<Duration>,
    used: u64,
    /// Until then, every STEP export is refused for the whole account, in its answer.
    no_steps_before: Duration,
    /// What that answer says.
    refusal: &'static str,
    /// But so many are given out before the first refusal.
    steps_first: usize,
    /// Onshape cannot make a STEP file of this document: it is too large.
    too_large: Option<usize>,
    /// This item always reports a daily limit, even while the others work.
    daily_item: Option<usize>,
    /// When each STEP file was asked for, and its path.
    asked_steps: Vec<(Duration, String)>,
    /// So many STEP files in 24 hours from the first one. Then Onshape says when it goes on.
    steps_a_day: Option<usize>,
    /// When each STEP file was asked for, and whether it was refused.
    steps: Vec<(Duration, bool)>,
    /// The first document is changed once there is a history.
    edited: bool,
    /// Histories that were given out.
    given: usize,
    /// The app is closed at this history.
    closed_at: Option<usize>,
    cancel: Arc<AtomicBool>,
    /// Also ask for Parasolid.
    parasolid: bool,
}
impl<'a> Account<'a> {
    pub(super) fn new(clock: &'a TestClock) -> Self {
        Self {
            clock,
            asked: Vec::new(),
            since: None,
            used: 0,
            no_steps_before: Duration::ZERO,
            refusal: "Daily limit reached",
            steps_first: 0,
            too_large: None,
            daily_item: None,
            asked_steps: Vec::new(),
            steps_a_day: None,
            steps: Vec::new(),
            edited: false,
            given: 0,
            closed_at: None,
            cancel: Arc::default(),
            parasolid: false,
        }
    }
    fn count(&self, part: &str) -> usize {
        self.asked.iter().filter(|path| path.contains(part)).count()
    }
    fn histories(&self) -> usize {
        let asked = self.asked.iter();
        asked.filter(|path| path.ends_with("/features")).count()
    }
    fn history(&mut self) -> Answer {
        let now = self.clock.monotonic();
        if self.since.is_none_or(|since| now >= since + 12 * HOUR) {
            (self.since, self.used) = (Some(now), 0);
        }
        if self.used == HISTORIES {
            return answer(429, String::new(), None);
        }
        self.used += 1;
        self.given += 1;
        let text = json!({"features": [{"featureType": "extrude", "featureId": "e"}]});
        Some(Ok(Response {
            status: 200,
            text: text.to_string(),
            retry_after: None,
            remaining: Some(HISTORIES - self.used),
        }))
    }
}
impl Transport for Account<'_> {
    fn download_origin(
        &mut self,
        _: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        let result = self.call("GET", path, "", None, true);
        write_download(&result, output);
        result
    }
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.asked.push(path.to_owned());
        if path.ends_with("/export/step") {
            let now = self.clock.monotonic();
            self.asked_steps.push((now, path.to_owned()));
        }
        if path.ends_with("/features") {
            if self.closed_at == Some(self.histories()) {
                self.closed_at = None;
                self.cancel.store(true, Ordering::Relaxed);
            }
            return self.history().unwrap();
        }
        if let Some(most) = self.steps_a_day.filter(|_| path.ends_with("/export/step")) {
            let now = self.clock.monotonic();
            let given = self.steps.iter().filter(|(_, refused)| !refused);
            // Each day begins with the first one after the last day.
            let (mut begin, mut used) = (None, 0);
            for &(at, _) in given {
                if begin.is_none_or(|begin| at >= begin + 24 * HOUR) {
                    (begin, used) = (Some(at), 0);
                }
                used += 1;
            }
            let end = begin
                .map(|begin| begin + 24 * HOUR)
                .filter(|end| now < *end);
            let refused = end.filter(|_| used >= most);
            self.steps.push((now, refused.is_some()));
            if let Some(end) = refused {
                let left = (end - now).as_secs();
                return answer(429, String::new(), Some(left)).unwrap();
            }
        }
        let value = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"})
        } else if path == "/documents" {
            let items: Vec<Value> = (0..DOCUMENTS)
                .map(|n| json!({"id": id(n), "name": format!("Doc {n}"), "defaultWorkspace": {"id": id(1000 + n)}}))
                .collect();
            json!({"items": items, "next": null})
        } else if path.ends_with("/currentmicroversion") {
            let changed = self.edited && self.given > 0 && path.contains(&id(0));
            json!({"microversion": if changed { "changed" } else { "mid" }})
        } else if path.ends_with("/elements") {
            json!([
                {"id": "gear", "name": "Gear", "elementType": "PARTSTUDIO"},
                {"id": "none", "name": "Layout", "elementType": "PARTSTUDIO"},
                {"id": "file", "name": "notes.txt", "elementType": "BLOB"},
                {"id": "sheet", "name": "Sheet", "elementType": "APPLICATION", "dataType": "onshape-app/drawing"},
            ])
        } else if path.starts_with("/parts/") && path.ends_with("/none") {
            json!([])
        } else if path.ends_with("/export/step")
            && self.daily_item.is_some_and(|n| path.contains(&id(n)))
        {
            let attempts = self.asked_steps.iter().filter(|(_, p)| p == path).count();
            assert!(attempts <= 2, "the same daily refusal was asked for again");
            json!({"requestState": "FAILED", "failureReason": "Daily limit reached"})
        } else if path.ends_with("/export/step")
            && self.too_large.is_some_and(|n| path.contains(&id(n)))
        {
            json!({"requestState": "FAILED", "failureReason": "Size limit reached"})
        } else if path.ends_with("/export/step")
            && self.asked_steps.len() > self.steps_first
            && self.clock.monotonic() < self.no_steps_before
        {
            json!({"requestState": "FAILED", "failureReason": self.refusal})
        } else if path.ends_with("/export/step") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["step"]})
        } else if path.ends_with("/translations") && path.starts_with("/partstudios/") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["x_t"]})
        } else if path.starts_with("/drawings/") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["pdf"]})
        } else {
            json!({})
        };
        let text = if path.starts_with("/blobelements/") {
            "notes".to_owned()
        } else if path.ends_with("/externaldata/step") {
            "ISO-10303-21;\nEND-ISO-10303-21;\n".to_owned()
        } else if path.ends_with("/externaldata/x_t") {
            "**ABCDEFG**\n".to_owned()
        } else if path.contains("/externaldata/") {
            "%PDF-1.7\nsheet\n%%EOF\n".to_owned()
        } else {
            value.to_string()
        };
        answer(200, text, None).unwrap()
    }
}

struct Run {
    summary: Summary,
    saved: Vec<PathBuf>,
    views: Vec<overview::Overview>,
}

fn run(dir: &Path, account: &mut Account<'_>, shapes_first: bool) -> Run {
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts.wait_for_allowance = true;
    opts.shapes_first = shapes_first;
    opts.shape_formats.parasolid = account.parasolid;
    let (saved, views) = (RefCell::new(Vec::new()), RefCell::new(Vec::new()));
    let events = |event: Event| match event {
        Event::Saved { path } => saved.borrow_mut().push(path),
        Event::Overview(view) => views.borrow_mut().push(*view),
        _ => {}
    };
    account.cancel = Arc::default();
    let cancel = account.cancel.clone();
    let clock = account.clock;
    let summary =
        export_all_with_transport(&opts, &events, cancel, account, clock, &|_| true).unwrap();
    Run {
        summary,
        saved: saved.into_inner(),
        views: views.into_inner(),
    }
}

/// Every file is there once: the overview page, and a bundle for each Part Studio, with the STEP
/// file that lies beside it.
pub(super) fn assert_complete(dir: &Path) {
    let mut names: Vec<_> = std::fs::read_dir(dir.join("out"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| !name.starts_with("state.json") && !name.starts_with("lifeboat-"))
        .collect();
    names.sort();
    let mut wanted = vec!["index.html".to_owned()];
    for n in 0..DOCUMENTS {
        for name in [
            "Gear.history.html",
            "Gear.onshape-bundle",
            "Gear.step",
            "Layout.history.html",
            "Layout.onshape-bundle",
            "Sheet.pdf",
        ] {
            wanted.push(format!("Doc {n} - {name}"));
        }
        wanted.push(match n {
            0 => "notes.txt".into(),
            n => format!("notes ({}).txt", n + 1),
        });
        let bundle = dir.join(format!("out/Doc {n} - Gear.onshape-bundle"));
        let inside = bundle::read_member(&bundle, "partstudios/gear/export.step").unwrap();
        let beside = std::fs::read(bundle.with_extension("step")).unwrap();
        assert_eq!(inside, Some(beside));
    }
    wanted.sort();
    assert_eq!(names, wanted);
}

#[test]
fn parasolid_uses_the_time_the_histories_have_to_wait() {
    let dir = tmp_dir("shapes-parasolid");
    let clock = TestClock::new();
    let mut account = Account::new(&clock);
    account.parasolid = true;
    let run = run(&dir, &mut account, true);
    assert_eq!(run.summary.failed, 0);
    let at = |end: &str| {
        let asked = account.asked.iter().enumerate();
        asked
            .filter(|(_, path)| path.ends_with(end))
            .map(|(at, _)| at)
            .collect::<Vec<_>>()
    };
    let steps = at("/export/step");
    // The drawings are translated too, to PDF.
    let mut parasolid = at("/translations");
    parasolid.retain(|&at| account.asked[at].starts_with("/partstudios/"));
    assert_eq!(parasolid.len(), DOCUMENTS);
    assert!(steps.iter().max() < parasolid.iter().min());
    let histories = at("/features");
    assert!(histories.iter().min() < parasolid.iter().min());
    assert!(parasolid.iter().max() < histories.iter().max());
    for n in 0..DOCUMENTS {
        assert!(dir.join(format!("out/Doc {n} - Gear.x_t")).is_file());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn every_shape_and_drawing_is_saved_before_the_first_history() {
    let dir = tmp_dir("shapes-first");
    let clock = TestClock::new();
    let mut account = Account::new(&clock);
    let run = run(&dir, &mut account, true);
    let s = &run.summary;
    assert_eq!((s.saved, s.skipped, s.failed), (4 * DOCUMENTS, 0, 0));
    assert!(s.halted.is_none(), "{:?}", s.halted);
    let first = |part: &str| account.asked.iter().position(|p| p.contains(part)).unwrap();
    let last = |part: &str| {
        account
            .asked
            .iter()
            .rposition(|p| p.contains(part))
            .unwrap()
    };
    for part in [
        "/export/step",
        "/drawings/",
        "/blobelements/",
        "/externaldata/",
    ] {
        assert!(last(part) < first("/features"), "{part}");
    }
    // Nothing is asked for twice, and nothing is told twice.
    assert_eq!(account.count("/export/step"), DOCUMENTS);
    assert_eq!(account.given, 2 * DOCUMENTS);
    let told: HashSet<_> = run.saved.iter().collect();
    assert_eq!(
        (told.len(), run.saved.len()),
        (5 * DOCUMENTS, 5 * DOCUMENTS)
    );
    assert_complete(&dir);
    // The window: first the shapes, then the histories.
    let half = run
        .views
        .iter()
        .find(|v| v.shapes.as_ref().unwrap().done)
        .unwrap();
    let shapes = half.shapes.as_ref().unwrap();
    assert_eq!(
        (shapes.saved, shapes.total, half.saved),
        (DOCUMENTS, DOCUMENTS, 0)
    );
    assert!(half
        .documents
        .iter()
        .all(|d| d.state == "shape" || d.state == "now"));
    let end = run.views.last().unwrap();
    assert_eq!((end.state, end.saved), ("finished", DOCUMENTS));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_limit_of_the_account_is_waited_for_in_the_first_round() {
    let dir = tmp_dir("shapes-limit");
    let clock = TestClock::new();
    let mut account = Account::new(&clock);
    account.no_steps_before = clock.monotonic() + HOUR;
    account.refusal = "Hourly limit reached";
    let run = run(&dir, &mut account, true);
    let s = &run.summary;
    assert_eq!((s.saved, s.failed), (4 * DOCUMENTS, 0));
    // Those refused while the limit lasted are tried again, and the histories do not wait for them.
    let history = account.asked.iter().position(|p| p.ends_with("/features"));
    let step = |p: &String| p.ends_with("/externaldata/step");
    assert!(history < account.asked.iter().rposition(step));
    assert_eq!(account.count("/externaldata/step"), DOCUMENTS);
    assert!(account.count("/export/step") <= 2 * DOCUMENTS);
    assert_complete(&dir);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 24 hours, and 10 minutes more.
const DAY: Duration = Duration::from_secs(24 * 3600 + 600);

#[test]
fn after_a_daily_limit_in_an_answer_no_step_file_is_asked_for_that_day() {
    // Also when the app is closed at the first history, and started again.
    for closed_at in [None, Some(1)] {
        let dir = tmp_dir("shapes-answer-day");
        let clock = TestClock::new();
        let mut account = Account::new(&clock);
        // The third one is refused, and everything else is answered.
        account.no_steps_before = clock.monotonic() + HOUR;
        account.steps_first = 2;
        account.closed_at = closed_at;
        let mut last = run(&dir, &mut account, true);
        assert_eq!(last.summary.stopped, closed_at.is_some());
        if closed_at.is_some() {
            assert_eq!(account.asked_steps.len(), 3);
            last = run(&dir, &mut account, true);
        }
        assert_eq!(last.summary.failed, 0);
        assert!(last.summary.halted.is_none(), "{:?}", last.summary.halted);
        let steps = &account.asked_steps;
        assert_eq!(steps.len(), DOCUMENTS + 1, "{steps:?}");
        assert!(steps[3].0 >= steps[2].0 + DAY, "{steps:?}");
        assert!(steps[3].0 < steps[2].0 + DAY + HOUR, "{steps:?}");
        // The histories of the shapes that are there are asked for meanwhile.
        let asked = account.asked.iter();
        let after = asked.skip_while(|path| **path != steps[2].1).skip(1);
        let meanwhile = after.take_while(|path| !path.ends_with("/export/step"));
        let histories = meanwhile.filter(|path| path.ends_with("/features"));
        assert!(histories.count() >= 2, "{closed_at:?}");
        assert_complete(&dir);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_daily_limit_at_the_first_shape_is_waited_for_once() {
    let dir = tmp_dir("shapes-answer-first");
    let clock = TestClock::new();
    let mut account = Account::new(&clock);
    account.no_steps_before = clock.monotonic() + HOUR;
    let run = run(&dir, &mut account, true);
    let s = &run.summary;
    assert_eq!((s.saved, s.failed), (4 * DOCUMENTS, 0));
    assert!(s.halted.is_none(), "{:?}", s.halted);
    let steps = &account.asked_steps;
    assert_eq!(steps.len(), DOCUMENTS + 1, "{steps:?}");
    assert!(steps[1].0 >= steps[0].0 + DAY, "{steps:?}");
    // What needs no STEP file is saved before that wait.
    let mut asked = account.asked.iter();
    asked.find(|path| path.ends_with("/export/step"));
    let meanwhile = asked.take_while(|path| !path.ends_with("/export/step"));
    let drawings = meanwhile.filter(|path| path.starts_with("/drawings/"));
    assert_eq!(drawings.count(), DOCUMENTS);
    assert_complete(&dir);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_repeated_daily_item_goes_behind_the_others_without_a_third_request() {
    let dir = tmp_dir("shapes-repeated-daily-item");
    let state = dir.join("out/state.json");
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    let clock = TestClock::new();
    let mut account = Account::new(&clock);
    account.daily_item = Some(0);
    let path = |n| {
        format!(
            "/partstudios/d/{}/w/{}/e/gear/export/step",
            id(n),
            id(1000 + n)
        )
    };
    // An earlier run saw one refusal, waited its full day and margin, and then made another item.
    {
        let mut f = Fetcher::new(
            &mut account,
            &clock,
            &|_| {},
            Arc::default(),
            Duration::ZERO,
        );
        f.wait_for_allowance = true;
        f.limits = limits::Limits::load(Some(&state));
        let job = f
            .json("POST", &path(0), "", Some(bundle::step_request()))
            .unwrap();
        let job = f.translated(job).unwrap();
        assert!(!f
            .only_this_limit(&fetch::translation_failure(&job), false)
            .unwrap());
        clock.sleep(DAY);
        let job = f
            .json("POST", &path(1), "", Some(bundle::step_request()))
            .unwrap();
        assert_eq!(f.translated(job).unwrap()["requestState"], "DONE");
    }
    // The second refusal is now evidence about this item. The export's existing failed-shape
    // queue puts it after the others; its history reports the reason without making the job again.
    let run = run(&dir, &mut account, true);
    assert_eq!(
        (run.summary.saved, run.summary.failed),
        (4 * DOCUMENTS - 1, 1)
    );
    assert!(!run.summary.stopped);
    assert!(run.summary.halted.is_none(), "{:?}", run.summary.halted);
    let bad: Vec<_> = account
        .asked_steps
        .iter()
        .filter(|(_, p)| *p == path(0))
        .collect();
    assert_eq!(bad.len(), 2);
    assert!(bad[1].0 >= bad[0].0 + DAY);
    // No third job, including the final history's attempt. Every other shape was downloaded.
    assert_eq!(account.count("/externaldata/step"), DOCUMENTS - 1);
    let failed = std::fs::read_to_string(dir.join("out").join(FAILED_LIST)).unwrap();
    assert!(failed.contains("Daily limit reached"), "{failed}");
    let events = run.views.last().unwrap();
    assert_eq!(events.failed, 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_second_history_that_needs_a_step_file_that_day_asks_for_none() {
    let dir = tmp_dir("shapes-two-histories");
    let clock = TestClock::new();
    let mut account = Account::new(&clock);
    account.closed_at = Some(1);
    assert!(run(&dir, &mut account, true).summary.stopped);
    for n in 0..2 {
        let changed = dir.join(format!("out/Doc {n} - Gear.step"));
        std::fs::write(&changed, "ISO-10303-21;\nEND-iso-10303-21;\n").unwrap();
    }
    account.no_steps_before = clock.monotonic() + HOUR;
    account.asked.clear();
    account.asked_steps.clear();
    let second = run(&dir, &mut account, true);
    let s = &second.summary;
    assert_eq!((s.saved, s.failed), (2 * DOCUMENTS, 0));
    assert!(s.halted.is_none(), "{:?}", s.halted);
    // One refusal. The other history knows of it and waits too, without a request.
    let steps = &account.asked_steps;
    assert_eq!(steps.len(), 3, "{steps:?}");
    assert!(steps[1..].iter().all(|(at, _)| *at >= steps[0].0 + DAY));
    for n in 0..2 {
        let step = steps[1..].iter().filter(|(_, path)| path.contains(&id(n)));
        assert_eq!(step.count(), 1, "{n}: {steps:?}");
        let own = format!("/partstudios/d/{}/m/mid/e/gear/features", id(n));
        // Not `count`: the request for the faces begins with the same words.
        let lists = account.asked.iter().filter(|path| **path == own);
        assert_eq!(lists.count(), 1, "{n}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_history_that_needs_a_step_file_waits_alone() {
    let dir = tmp_dir("shapes-history-step");
    let clock = TestClock::new();
    let mut account = Account::new(&clock);
    account.closed_at = Some(1);
    let first = run(&dir, &mut account, true);
    assert!(first.summary.stopped);
    assert_eq!(account.asked_steps.len(), DOCUMENTS);
    // This shape is not what was saved, so its history asks for it once more. On that day Onshape
    // gives out no other.
    let changed = dir.join("out/Doc 0 - Gear.step");
    std::fs::write(&changed, "ISO-10303-21;\nEND-iso-10303-21;\n").unwrap();
    account.no_steps_before = clock.monotonic() + HOUR;
    account.asked.clear();
    account.asked_steps.clear();
    let second = run(&dir, &mut account, true);
    let s = &second.summary;
    assert_eq!((s.saved, s.failed), (2 * DOCUMENTS, 0));
    assert!(s.halted.is_none(), "{:?}", s.halted);
    let steps = &account.asked_steps;
    assert_eq!(steps.len(), 2, "{steps:?}");
    assert!(steps.iter().all(|(_, path)| path.contains(&id(0))));
    assert!(steps[1].0 >= steps[0].0 + DAY, "{steps:?}");
    // The other histories go on.
    let mut asked = account.asked.iter();
    asked.find(|path| path.ends_with("/export/step"));
    let meanwhile = asked.take_while(|path| !path.ends_with("/export/step"));
    let sketches = meanwhile.filter(|path| path.ends_with("/sketches"));
    assert!(sketches.count() >= 3);
    // Its feature list was there already.
    let own = format!("/partstudios/d/{}/m/mid/e/gear/features", id(0));
    assert_eq!(account.asked.iter().filter(|path| **path == own).count(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_shape_that_is_too_large_does_not_stop_the_others() {
    let dir = tmp_dir("shapes-too-large");
    let clock = TestClock::new();
    let mut account = Account::new(&clock);
    account.too_large = Some(2);
    let run = run(&dir, &mut account, true);
    let s = &run.summary;
    assert_eq!((s.saved, s.failed), (4 * DOCUMENTS - 1, 1));
    assert!(s.halted.is_none(), "{:?}", s.halted);
    let mut others = account.asked_steps.clone();
    others.retain(|(_, path)| !path.contains(&id(2)));
    assert_eq!(others.len(), DOCUMENTS - 1);
    assert!(others.iter().all(|(at, _)| *at < HOUR), "{others:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn step_files_that_take_days_do_not_hold_up_the_histories() {
    let dir = tmp_dir("shapes-daily");
    let clock = TestClock::new();
    let mut account = Account::new(&clock);
    account.steps_a_day = Some(2);
    let run = run(&dir, &mut account, true);
    let s = &run.summary;
    assert_eq!((s.saved, s.failed), (4 * DOCUMENTS, 0));
    // Refused once. From then on the number is known, and the export stops by itself before it.
    let refused = account.steps.iter().filter(|(_, refused)| *refused);
    assert_eq!(refused.count(), 1, "{:?}", account.steps);
    assert_eq!(account.steps.len(), DOCUMENTS + 1);
    // The histories of the shapes that are there are saved while the others wait.
    let history = account.asked.iter().position(|p| p.ends_with("/features"));
    let step = |p: &String| p.ends_with("/export/step");
    assert!(history < account.asked.iter().rposition(step));
    assert_complete(&dir);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_changed_document_waits_for_its_new_shape_without_the_other_histories() {
    let dir = tmp_dir("shapes-changed");
    let clock = TestClock::new();
    let mut account = Account::new(&clock);
    (account.steps_a_day, account.edited) = (Some(2), true);
    let run = run(&dir, &mut account, true);
    assert_eq!(run.summary.failed, 0);
    let refused = account.steps.iter().filter(|(_, refused)| *refused);
    assert_eq!(refused.count(), 1, "{:?}", account.steps);
    // The files of the changed document can have a number: the name is taken by its first shape.
    let text = std::fs::read_to_string(dir.join("out/state.json")).unwrap();
    let records: Vec<Value> = serde_json::from_str(&text).unwrap();
    for n in 0..DOCUMENTS {
        let mid = if n == 0 { "changed" } else { "mid" };
        for tab in ["gear", "none"] {
            let saved = records.iter().any(|record| {
                record["document"] == id(n)
                    && record["element"] == tab
                    && record["microversion"] == mid
                    && Path::new(record["path"].as_str().unwrap()).is_file()
            });
            assert!(saved, "{n} {tab} {mid}: {text}");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_later_run_asks_for_no_saved_shape_again() {
    let dir = tmp_dir("shapes-again");
    let clock = TestClock::new();
    let mut account = Account::new(&clock);
    account.closed_at = Some(3);
    let first = run(&dir, &mut account, true);
    assert!(first.summary.stopped);
    assert_eq!(account.count("/export/step"), DOCUMENTS);
    assert_eq!(account.histories(), 3);
    // One shape is changed by the person: it is not taken into a bundle.
    let changed = dir.join(format!("out/Doc {} - Gear.step", DOCUMENTS - 1));
    std::fs::write(&changed, "ISO-10303-21;\nEND-iso-10303-21;\n").unwrap();
    let second = run(&dir, &mut account, true);
    assert!(
        second.summary.halted.is_none(),
        "{:?}",
        second.summary.halted
    );
    assert_eq!(second.summary.failed, 0);
    assert_eq!(account.count("/export/step"), DOCUMENTS + 1);
    assert_eq!(account.count("/drawings/"), DOCUMENTS);
    assert_eq!(account.count("/blobelements/"), DOCUMENTS);
    let text = std::fs::read_to_string(&changed).unwrap();
    assert!(text.contains("iso"), "the person's file was replaced");
    let last = second.views.last().unwrap();
    assert_eq!(last.saved + last.skipped, DOCUMENTS);
    // What happened before the restart is still told.
    assert!(second.views[0]
        .history
        .iter()
        .any(|line| line.what == "shape"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_export_begun_without_it_goes_on_with_shapes_first() {
    let dir = tmp_dir("shapes-old-state");
    let clock = TestClock::new();
    let mut account = Account::new(&clock);
    account.closed_at = Some(3);
    let old = run(&dir, &mut account, false);
    assert!(old.summary.stopped);
    let bundles = old
        .saved
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "onshape-bundle"));
    let bundles = bundles.count();
    assert!(bundles > 0);
    account.given = 0;
    let new = run(&dir, &mut account, true);
    assert!(new.summary.halted.is_none(), "{:?}", new.summary.halted);
    assert_eq!(new.summary.failed, 0);
    assert_eq!(account.given, 2 * DOCUMENTS - bundles);
    assert_complete(&dir);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The account that a progress file describes, with one more Part Studio in its first document.
struct Saved {
    /// Document, its revision, and its tabs.
    documents: Vec<(String, String, Vec<Value>)>,
    asked: Vec<String>,
}
impl Transport for Saved {
    fn download_origin(
        &mut self,
        _: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        let result = self.call("GET", path, "", None, true);
        write_download(&result, output);
        result
    }
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.asked.push(path.to_owned());
        let document = self.documents.iter().find(|(id, ..)| path.contains(id));
        let value = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"})
        } else if path == "/documents" {
            let items: Vec<Value> = self
                .documents
                .iter()
                .enumerate()
                .map(|(n, (id, ..))| json!({"id": id, "name": format!("Doc {n}"), "defaultWorkspace": {"id": id}}))
                .collect();
            json!({"items": items, "next": null})
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": document.unwrap().1})
        } else if path.ends_with("/elements") {
            Value::Array(document.unwrap().2.clone())
        } else if path.ends_with("/features") {
            json!({"features": [{"featureType": "extrude", "featureId": "e"}]})
        } else if path.ends_with("/export/step") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["step"]})
        } else {
            json!({})
        };
        let text = if path.ends_with("/externaldata/step") {
            "ISO-10303-21;\nEND-ISO-10303-21;\n".to_owned()
        } else {
            value.to_string()
        };
        answer(200, text, None).unwrap()
    }
}

/// Goes on with a copy of a real export. The records must point into the copy: files are renamed.
#[test]
#[ignore = "needs LIFEBOAT_TEST_COPY, a copy of an output folder"]
fn a_copy_of_a_real_export_goes_on_and_fetches_nothing_again() {
    let dir = PathBuf::from(std::env::var_os("LIFEBOAT_TEST_COPY").unwrap());
    let state = dir.join(".onshape-export-state.json");
    let read =
        || -> Vec<Value> { serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap() };
    let rows = read();
    let mut documents: Vec<(String, String, Vec<Value>)> = Vec::new();
    let mut tabs = 0;
    // The last revision of a document comes last.
    for row in rows.iter().rev() {
        let part = |name: &str| row[name].as_str().unwrap().to_owned();
        assert!(Path::new(&part("path")).starts_with(&dir), "not a copy");
        let (id, mid, element) = (part("document"), part("microversion"), part("element"));
        let place = documents.iter().position(|(d, ..)| *d == id);
        let place = place.unwrap_or_else(|| {
            documents.push((id, mid.clone(), Vec::new()));
            documents.len() - 1
        });
        let path = part("path");
        let mut tab = json!({"id": element, "name": element, "elementType": "PARTSTUDIO"});
        if row["uploaded"] == true {
            tab["elementType"] = json!("BLOB");
        } else if path.ends_with(".step") {
            tab["elementType"] = json!("ASSEMBLY");
        } else if path.ends_with(".pdf") {
            tab["elementType"] = json!("APPLICATION");
            tab["dataType"] = json!("onshape-app/drawing");
        }
        if documents[place].1 == mid {
            documents[place].2.push(tab);
            tabs += 1;
        }
    }
    documents[0]
        .2
        .push(json!({"id": "added", "name": "Added", "elementType": "PARTSTUDIO"}));
    let count = documents.len();
    let mut server = Saved {
        documents,
        asked: Vec::new(),
    };
    let mut opts = Options::new(dir.join("profile"), dir.clone());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(state.clone());
    opts.wait_for_allowance = true;
    opts.shapes_first = true;
    let clock = TestClock::new();
    let view = RefCell::new(None);
    let events = |event: Event| {
        if let Event::Overview(overview) = event {
            *view.borrow_mut() = Some(*overview);
        }
    };
    let cancel = Arc::default();
    let s =
        export_all_with_transport(&opts, &events, cancel, &mut server, &clock, &|_| true).unwrap();
    let asked = |part: &str| server.asked.iter().filter(|p| p.contains(part)).count();
    println!(
        "{} records, {count} documents, {tabs} tabs: {} saved, {} skipped, {} renamed, {} failed",
        rows.len(),
        s.saved,
        s.skipped,
        s.renamed,
        s.failed
    );
    assert_eq!((s.saved, s.failed), (1, 0));
    assert!(s.halted.is_none(), "{:?}", s.halted);
    assert_eq!(read().len(), rows.len() + 1);
    // Only the added tab was asked for.
    let kinds = [
        "/export/step",
        "/featurescript",
        "/sketches",
        "/externaldata/",
    ];
    assert_eq!(kinds.map(asked), [1; 4]);
    let features = server.asked.iter().filter(|p| p.ends_with("/features"));
    assert_eq!(features.count(), 1);
    let kinds = ["/drawings/", "/assemblies/", "/blobelements/"];
    assert_eq!(kinds.map(asked), [0; 3]);
    let view = view.into_inner().unwrap();
    assert_eq!(view.saved + view.skipped, count);
}
