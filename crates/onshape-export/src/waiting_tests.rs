//! Exports that wait by themselves: drawings, uploaded files, and the account's own list, with a
//! request allowance that runs out, a closed browser window, a lost connection, and edits.
use super::*;
use crate::test_support::tmp_dir;
use std::cell::{Cell, RefCell};

const PDF: &str = "%PDF-1.7\nsheet\n%%EOF\n";
const UPLOADED: &str = "uploaded";
const HOUR: Duration = Duration::from_secs(3600);

pub(super) struct TestClock(Cell<SystemTime>);
impl TestClock {
    pub(super) fn new() -> Self {
        Self(Cell::new(UNIX_EPOCH))
    }
}
impl Clock for TestClock {
    fn now(&self) -> SystemTime {
        self.0.get()
    }
    fn sleep(&self, d: Duration) {
        self.0.set(self.0.get() + d);
    }
}

pub(super) type Answer = Option<Result<Response, String>>;

pub(super) fn answer(status: u16, text: String, retry_after: Option<u64>) -> Answer {
    Some(Ok(Response {
        status,
        text,
        retry_after: retry_after.map(|seconds| seconds.to_string()),
        remaining: None,
    }))
}
pub(super) fn limit(seconds: u64) -> Answer {
    answer(429, String::new(), Some(seconds))
}
pub(super) fn closed_window() -> Answer {
    Some(Err(
        "The browser window was closed. Click Resume to open it again.".into(),
    ))
}
fn revision(text: &str) -> Answer {
    answer(200, json!({"microversion": text}).to_string(), None)
}
fn failed_with(reason: &str) -> Answer {
    let job = json!({"requestState": "FAILED", "failureReason": reason});
    answer(200, job.to_string(), None)
}
/// It names a time shorter than a day, so it is looked at again.
fn failed_translation() -> Answer {
    failed_with("Hourly limit reached")
}

/// A number of requests for each stretch of time, which starts with the first request in it.
struct Allowance {
    requests: u64,
    window: Duration,
    /// Tell how many requests are left, as Onshape does in a header.
    header: bool,
    used: u64,
    since: Duration,
}

/// An account whose documents all have the same tabs. `fail` sees each path and the time since
/// the start, and answers instead of Onshape when it returns Some.
struct Account<'a, F> {
    clock: &'a TestClock,
    documents: usize,
    tabs: Vec<Value>,
    fail: F,
    allowance: Option<Allowance>,
    /// Paths answered by the account itself.
    answered: Vec<String>,
    polls: usize,
    restarts: usize,
    /// The translation asked for last is an assembly's, so its answer is a STEP file.
    assembly: bool,
}
impl<'a, F: FnMut(&str, Duration) -> Answer> Account<'a, F> {
    fn new(clock: &'a TestClock, tabs: Vec<Value>, fail: F) -> Self {
        Self {
            clock,
            documents: 1,
            tabs,
            fail,
            allowance: None,
            answered: Vec::new(),
            polls: 0,
            restarts: 0,
            assembly: false,
        }
    }
    fn count(&self, part: &str) -> usize {
        self.answered.iter().filter(|p| p.contains(part)).count()
    }
}
fn file() -> Value {
    json!({"id": "file", "name": "notes.txt", "elementType": "BLOB"})
}
fn drawing(id: &str) -> Value {
    json!({"id": id, "name": id, "elementType": "APPLICATION", "dataType": "onshape-app/drawing"})
}
fn assembly() -> Value {
    json!({"id": "asm", "name": "asm", "elementType": "ASSEMBLY"})
}
pub(super) fn id(n: usize) -> String {
    format!("{n:024x}")
}
/// A download that breaks off has already written its first bytes.
pub(super) fn write_download(result: &Result<Response, String>, output: &mut dyn Sink) {
    let bytes = match result {
        Ok(response) if response.status == 200 => response.text.as_bytes(),
        Ok(_) => b"",
        Err(_) => b"first bytes of a download that broke off",
    };
    std::io::Write::write_all(output, bytes).unwrap();
}
impl<F: FnMut(&str, Duration) -> Answer> Transport for Account<'_, F> {
    fn restart(&mut self) -> Result<(), String> {
        self.restarts += 1;
        Ok(())
    }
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
        query: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let now = self.clock.monotonic();
        let mut remaining = None;
        if let Some(allowance) = &mut self.allowance {
            if allowance.used == 0 || now >= allowance.since + allowance.window {
                (allowance.used, allowance.since) = (0, now);
            }
            if allowance.used == allowance.requests {
                let left = allowance.since + allowance.window - now;
                return limit(left.as_secs()).unwrap();
            }
            allowance.used += 1;
            if allowance.header {
                remaining = Some(allowance.requests - allowance.used);
            }
        }
        if let Some(answer) = (self.fail)(path, now) {
            return answer;
        }
        self.answered.push(path.to_owned());
        let value = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"})
        } else if path == "/documents" {
            let offset = query
                .split('&')
                .find_map(|part| part.strip_prefix("offset="))
                .unwrap();
            let start: usize = offset.parse().unwrap();
            let end = self.documents.min(start + 20);
            let items: Vec<Value> = (start..end)
                .map(|n| {
                    json!({"id": id(n), "name": format!("Doc {n}"),
                        "defaultWorkspace": {"id": id(1000 + n)}})
                })
                .collect();
            let next = (end < self.documents).then(|| {
                format!("https://cad.onshape.com/api/documents?filter=0&offset={end}&limit=20")
            });
            json!({"items": items, "next": next})
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": "mid"})
        } else if path.ends_with("/elements") {
            Value::Array(self.tabs.clone())
        } else if path.starts_with("/drawings/") || path.starts_with("/assemblies/") {
            self.polls = 0;
            self.assembly = path.starts_with("/assemblies/");
            json!({"id": "job", "requestState": "ACTIVE"})
        } else if path == "/translations/job" {
            self.polls += 1;
            if self.polls == 1 {
                json!({"id": "job", "requestState": "ACTIVE"})
            } else {
                json!({"requestState": "DONE", "resultExternalDataIds": ["pdf"]})
            }
        } else if path.ends_with("/features") {
            json!({"features": [{"featureType": "newSketch", "featureId": "s"}]})
        } else if path == format!("/documents/{}", id(0)) {
            json!({"name": "Doc"})
        } else {
            json!({})
        };
        let text = if path.starts_with("/blobelements/") {
            UPLOADED.to_owned()
        } else if path.contains("/externaldata/") && self.assembly {
            "ISO-10303-21;\nEND-ISO-10303-21;\n".to_owned()
        } else if path.contains("/externaldata/") {
            PDF.to_owned()
        } else {
            value.to_string()
        };
        Ok(Response {
            status: 200,
            text,
            retry_after: None,
            remaining,
        })
    }
}

pub(super) struct Run {
    pub(super) summary: Summary,
    texts: Vec<String>,
    /// The number done and the total of each progress event.
    progress: Vec<(usize, usize)>,
    halted: Value,
}
impl Run {
    fn outcome(&self) -> (usize, usize, usize) {
        let s = &self.summary;
        (s.saved, s.skipped, s.failed)
    }
    fn count(&self, text: &str) -> usize {
        self.texts.iter().filter(|t| t.contains(text)).count()
    }
    /// Waits until a time Onshape gave.
    fn waits(&self) -> usize {
        self.count("Carries on at")
    }
    /// Looks after a limit that came without a time.
    fn looks(&self) -> usize {
        self.count("looks again at")
    }
}
/// own_list: export all documents of the account instead of a link to the first one.
pub(super) fn run(
    dir: &Path,
    transport: &mut dyn Transport,
    clock: &TestClock,
    wait: bool,
    own_list: bool,
) -> Run {
    let links = [link("cad", 'w', 1000)];
    let links = if own_list { None } else { Some(&links[..]) };
    run_links(dir, transport, clock, wait, links)
}
/// All documents of the account, with or without their other workspaces.
pub(super) fn run_all(
    dir: &Path,
    transport: &mut dyn Transport,
    clock: &TestClock,
    wait: bool,
    all_workspaces: bool,
) -> Run {
    let mut opts = options(dir, wait);
    opts.all_workspaces = all_workspaces;
    run_options(transport, clock, &opts, None)
}
/// A link to document 0.
fn link(host: &str, kind: char, workspace_or_version: usize) -> String {
    format!(
        "https://{host}.onshape.com/documents/{}/{kind}/{}",
        id(0),
        id(workspace_or_version)
    )
}
/// links: None exports all documents of the account.
fn run_links(
    dir: &Path,
    transport: &mut dyn Transport,
    clock: &TestClock,
    wait: bool,
    links: Option<&[String]>,
) -> Run {
    run_options(transport, clock, &options(dir, wait), links)
}
fn options(dir: &Path, wait: bool) -> Options {
    let mut opts = Options::new(dir.join("profile"), dir.to_path_buf());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("state.json"));
    opts.wait_for_allowance = wait;
    opts
}
fn run_options(
    transport: &mut dyn Transport,
    clock: &TestClock,
    opts: &Options,
    links: Option<&[String]>,
) -> Run {
    let texts = RefCell::new(Vec::new());
    let progress = RefCell::new(Vec::new());
    let halted = RefCell::new(Value::Null);
    let events = |event: Event| match event {
        Event::Step { text } | Event::Error { plain: text } => texts.borrow_mut().push(text),
        Event::Progress { n, total } => progress.borrow_mut().push((n, total)),
        Event::Finished { halted: code, .. } => *halted.borrow_mut() = json!(code),
        _ => {}
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let summary = match links {
        None => export_all_with_transport(opts, &events, cancel, transport, clock, &|_| true),
        Some(links) => export_with_transport(links, opts, &events, cancel, transport, clock),
    }
    .unwrap();
    Run {
        summary,
        texts: texts.into_inner(),
        progress: progress.into_inner(),
        halted: halted.into_inner(),
    }
}
fn assert_saved_whole(dir: &Path) {
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    assert_eq!(read("notes.txt"), UPLOADED);
    assert_eq!(read("Doc - sheet.pdf"), PDF);
}
/// The requests for an uploaded file and for a drawing, in order.
const ITEM_REQUESTS: [&str; 4] = [
    "/blobelements/",
    "/drawings/",
    "/translations/",
    "/externaldata/",
];

#[test]
fn a_wait_during_a_drawing_or_a_file_repeats_nothing() {
    for part in ITEM_REQUESTS {
        let dir = tmp_dir("waiting-limit");
        let clock = TestClock::new();
        let mut limited = false;
        let mut account = Account::new(&clock, vec![file(), drawing("sheet")], |path, _| {
            if limited || !path.contains(part) {
                return None;
            }
            limited = true;
            limit(7200)
        });
        let run = run(&dir, &mut account, &clock, true, false);
        assert_eq!(run.outcome(), (2, 0, 0), "{part}");
        assert_eq!((run.waits(), &run.halted), (1, &Value::Null), "{part}");
        // The two hours are not Onshape's time for the translation: it is started once.
        assert_eq!(account.count("/drawings/"), 1, "{part}");
        assert_eq!(account.count("/blobelements/"), 1, "{part}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_window_closed_during_a_drawing_or_a_file_is_opened_again_or_ends_the_run() {
    for (n, part) in ITEM_REQUESTS.into_iter().enumerate() {
        for wait in [true, false] {
            let dir = tmp_dir("waiting-window");
            let clock = TestClock::new();
            let mut closed = false;
            let mut account = Account::new(&clock, vec![file(), drawing("sheet")], |path, _| {
                if closed || !path.contains(part) {
                    return None;
                }
                closed = true;
                closed_window()
            });
            let run = run(&dir, &mut account, &clock, wait, false);
            assert_eq!(account.restarts, usize::from(wait), "{part}");
            if wait {
                assert_eq!(run.outcome(), (2, 0, 0), "{part}");
                assert_eq!(run.halted, Value::Null);
                assert_saved_whole(&dir);
            } else {
                // The item is not at fault, so it is not counted as failed.
                assert_eq!(run.outcome(), (usize::from(n > 0), 0, 0), "{part}");
                assert_eq!(run.halted, "browser_closed");
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn an_outage_during_a_drawing_or_a_file_is_waited_out() {
    for part in ITEM_REQUESTS {
        let dir = tmp_dir("waiting-outage");
        let clock = TestClock::new();
        let mut started = false;
        let mut account = Account::new(
            &clock,
            vec![file(), drawing("sheet")],
            |path: &str, now: Duration| {
                started |= path.contains(part);
                (started && now < 5 * HOUR)
                    .then(|| Err("page script failed: TypeError: Failed to fetch".into()))
            },
        );
        let run = run(&dir, &mut account, &clock, true, false);
        assert_eq!(run.outcome(), (2, 0, 0), "{part}");
        assert_eq!(run.halted, Value::Null);
        assert_eq!(run.count("can be reached again"), 1, "{part}");
        assert_eq!(account.count("/drawings/"), 1, "{part}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_limit_reported_for_a_drawing_waits_once_and_then_fails_only_that_drawing() {
    for (refusals, outcome) in [(1, (3, 0, 0)), (2, (2, 0, 1))] {
        let dir = tmp_dir("waiting-translation");
        let clock = TestClock::new();
        let (mut starts, mut limited) = (0, false);
        let tabs = vec![file(), drawing("one"), drawing("two")];
        let mut account = Account::new(&clock, tabs, |path, _| {
            // Only at the first refusal does Onshape refuse other requests too.
            if limited && starts == 1 && path == "/users/sessioninfo" {
                return answer(429, String::new(), None);
            }
            if path == "/users/sessioninfo" {
                return None;
            }
            starts += usize::from(path.starts_with("/drawings/"));
            limited = path.starts_with("/drawings/") && starts <= refusals;
            if limited {
                failed_translation()
            } else {
                None
            }
        });
        let run = run(&dir, &mut account, &clock, true, false);
        assert_eq!(run.outcome(), outcome);
        assert_eq!((run.looks(), &run.halted), (1, &Value::Null));
        assert_eq!(
            run.count("still reported a limit for this item after a wait. Hourly limit reached"),
            outcome.2
        );
        assert!(clock.monotonic() < HOUR);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn after_a_wait_a_drawing_uses_the_new_revision() {
    let dir = tmp_dir("waiting-revision");
    let clock = TestClock::new();
    let mut edited = false;
    let mut account = Account::new(&clock, vec![file(), drawing("sheet")], |path, _| {
        if path.contains("/blobelements/") && !edited {
            edited = true;
            return limit(7200);
        }
        if edited && path.ends_with("/currentmicroversion") {
            return revision("edited");
        }
        None
    });
    let first = run(&dir, &mut account, &clock, true, false);
    assert_eq!(first.outcome(), (2, 0, 0));
    // The file was asked for again after the edit, so both are up to date.
    let second = run(&dir, &mut account, &clock, true, false);
    assert_eq!(second.outcome(), (0, 2, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_edit_noticed_by_a_part_studio_counts_for_the_drawing_and_the_file() {
    let dir = tmp_dir("waiting-edit");
    let clock = TestClock::new();
    let studio = json!({"id": "studio", "name": "Part", "elementType": "PARTSTUDIO"});
    let mut reads = 0;
    let tabs = vec![studio, file(), drawing("sheet")];
    let mut account = Account::new(&clock, tabs, |path, _| {
        if !path.ends_with("/currentmicroversion") {
            return None;
        }
        // 1: the list of tabs. Then the person edits, before the end of the Part Studio.
        reads += 1;
        revision(if reads > 1 { "edited" } else { "mid" })
    });
    let first = run(&dir, &mut account, &clock, false, false);
    assert_eq!(first.outcome(), (3, 0, 0));
    let second = run(&dir, &mut account, &clock, false, false);
    assert_eq!(second.outcome(), (0, 3, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_window_closed_while_the_list_is_read_is_opened_again_or_ends_the_run() {
    for wait in [true, false] {
        let dir = tmp_dir("waiting-list-window");
        let clock = TestClock::new();
        let mut closed = false;
        let mut account = Account::new(&clock, vec![file()], |path, _| {
            if closed || path != "/documents" {
                return None;
            }
            closed = true;
            closed_window()
        });
        account.documents = 3;
        let run = run(&dir, &mut account, &clock, wait, true);
        assert_eq!(account.restarts, usize::from(wait));
        assert_eq!(run.outcome(), (if wait { 3 } else { 0 }, 0, 0));
        if wait {
            assert_eq!(run.halted, Value::Null);
        } else {
            // Not "list_incomplete": the reason is the window.
            assert_eq!(run.halted, "browser_closed");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_list_longer_than_three_allowances_is_read_and_exported() {
    let dir = tmp_dir("waiting-long-list");
    let clock = TestClock::new();
    // The first run saves all files. The second only finds them saved: more than three allowances
    // without a saved item.
    for outcome in [(35, 0, 0), (0, 35, 0)] {
        let mut account = Account::new(&clock, vec![file()], |_, _| None);
        account.documents = 35;
        account.allowance = Some(Allowance {
            requests: 8,
            window: HOUR,
            header: false,
            used: 0,
            since: Duration::ZERO,
        });
        let run = run(&dir, &mut account, &clock, true, true);
        assert_eq!(run.outcome(), outcome, "{:?}", run.summary.halted);
        assert_eq!(run.halted, Value::Null);
        assert!(run.waits() > 7, "{}", run.waits());
        assert_eq!(
            run.count("Start again for all your documents with the same folder"),
            run.waits()
        );
        // The number of items is not known while documents are still looked at.
        assert!(run.count("saved so far. Carries on at") > 0);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_long_list_that_stops_at_the_reserve_waits_a_day_each_time() {
    let dir = tmp_dir("waiting-reserve");
    let clock = TestClock::new();
    let mut account = Account::new(&clock, vec![file()], |_, _| None);
    account.documents = 45;
    account.allowance = Some(Allowance {
        requests: 30,
        window: 24 * HOUR,
        header: true,
        used: 0,
        since: Duration::ZERO,
    });
    let run = run(&dir, &mut account, &clock, true, true);
    assert_eq!(run.outcome(), (45, 0, 0), "{:?}", run.summary.halted);
    assert_eq!(run.halted, Value::Null);
    // No wait is one of the hourly tries.
    let waits = run.waits();
    assert!((4..9).contains(&waits), "{waits}");
    assert!(clock.monotonic() >= 24 * HOUR * waits as u32);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_list_that_does_not_move_is_waited_for_without_an_end() {
    // How many documents are looked at before Onshape refuses everything for two days.
    for looked_at in [None, Some(10)] {
        let dir = tmp_dir("waiting-stalled");
        let clock = TestClock::new();
        let mut lists = 0;
        let mut account = Account::new(&clock, vec![file()], |path, now| {
            lists += usize::from(path.ends_with("/elements"));
            let refused = now < 50 * HOUR
                && match looked_at {
                    None => path == "/documents",
                    Some(documents) => lists > documents,
                };
            if refused {
                limit(3600)
            } else {
                None
            }
        });
        account.documents = 15;
        let run = run(&dir, &mut account, &clock, true, true);
        assert_eq!(run.outcome(), (15, 0, 0), "{:?}", run.summary.halted);
        assert_eq!(run.halted, Value::Null);
        assert!(run.waits() > 40, "{}", run.waits());
        assert!(clock.monotonic() >= 50 * HOUR);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_translation_limit_of_the_account_is_looked_at_until_it_is_over() {
    let dir = tmp_dir("waiting-list-translations");
    let clock = TestClock::new();
    let mut limited = false;
    let mut account = Account::new(&clock, vec![drawing("sheet")], |path, now| {
        let stuck = now < 30 * HOUR;
        if stuck && limited && path == "/users/sessioninfo" {
            answer(429, String::new(), None)
        } else if stuck && path.starts_with("/drawings/") {
            limited = true;
            failed_translation()
        } else {
            None
        }
    });
    account.documents = 5;
    let run = run(&dir, &mut account, &clock, true, true);
    assert_eq!(run.outcome(), (5, 0, 0), "{:?}", run.summary.halted);
    assert_eq!(run.halted, Value::Null);
    // Every 20 minutes for 6 hours, then every hour: never a day at a time.
    assert!((30..60).contains(&run.looks()), "{}", run.looks());
    assert!(clock.monotonic() >= 30 * HOUR && clock.monotonic() < 32 * HOUR);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_translation_limit_beside_other_requests_that_work_is_waited_for_from_the_second_item_on() {
    let dir = tmp_dir("waiting-translation-kind");
    let clock = TestClock::new();
    // Translations are refused for two hours; everything else is answered.
    let tabs = vec![drawing("one"), drawing("two"), drawing("three")];
    let mut account = Account::new(&clock, tabs, |path, now| {
        (now < 2 * HOUR && path.starts_with("/drawings/"))
            .then(failed_translation)
            .flatten()
    });
    let run = run(&dir, &mut account, &clock, true, false);
    assert_eq!((run.outcome(), &run.halted), ((0, 0, 3), &Value::Null));
    // The first fails at once, each further one only after a wait.
    assert_eq!(run.count("but answers other requests."), 1);
    assert_eq!(
        run.count("still reported a limit for this item after a wait."),
        2
    );
    assert_eq!(run.looks(), 2);
    assert!(clock.monotonic() >= Duration::from_secs(40 * 60) && clock.monotonic() < HOUR);
    std::fs::remove_dir_all(dir).unwrap();
}

/// 24 hours, and 10 minutes more.
const DAY: Duration = Duration::from_secs(24 * 3600 + 600);

#[test]
fn a_daily_limit_in_an_answer_is_a_refusal_and_nothing_of_its_kind_is_asked_for_that_day() {
    let dir = tmp_dir("waiting-daily");
    let clock = TestClock::new();
    let mut asked = Vec::new();
    let tabs = vec![file(), drawing("one"), drawing("two")];
    let mut account = Account::new(&clock, tabs, |path, now| {
        if !path.starts_with("/drawings/") {
            return None;
        }
        asked.push(now);
        // Everything else is answered, also who is signed in.
        (now < HOUR)
            .then(|| failed_with("Daily limit reached"))
            .flatten()
    });
    let run = run(&dir, &mut account, &clock, true, false);
    assert_eq!((run.outcome(), &run.halted), ((3, 0, 0), &Value::Null));
    assert_eq!((run.looks(), run.waits()), (0, 1));
    drop(account);
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert!(asked[1] >= asked[0] + DAY, "{asked:?}");
    assert!(asked[1] < asked[0] + DAY + HOUR, "{asked:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_daily_limit_in_an_answer_still_counts_for_the_next_runs() {
    let dir = tmp_dir("waiting-daily-restart");
    let clock = TestClock::new();
    let studio = json!({"id": "studio", "name": "Part", "elementType": "PARTSTUDIO"});
    let solid = |path: &str| {
        let list = json!({"features": [{"featureType": "extrude", "featureId": "e"}]});
        path.ends_with("/features")
            .then(|| answer(200, list.to_string(), None))
            .flatten()
    };
    let mut refused = Duration::ZERO;
    let mut account = Account::new(&clock, vec![studio.clone()], |path, now| {
        if path.ends_with("/export/step") {
            refused = now;
            return failed_with("Daily limit reached");
        }
        solid(path)
    });
    let first = run(&dir, &mut account, &clock, false, false);
    assert_eq!(
        (first.outcome(), &first.halted),
        ((0, 0, 0), &json!("limit"))
    );
    drop(account);
    // Not waiting, soon after: the usual message, and no request for what cannot come.
    let mut account = Account::new(&clock, vec![studio.clone()], |path, _| solid(path));
    let second = run(&dir, &mut account, &clock, false, false);
    assert_eq!(second.halted, "limit");
    assert!(second.summary.halted.unwrap().contains("used up until"));
    assert_eq!(account.count("/partstudios/"), 0);
    // Waiting: it is asked for once, when the day is over.
    let mut asked = Vec::new();
    let mut account = Account::new(&clock, vec![studio], |path, now| {
        if path.ends_with("/export/step") {
            asked.push(now);
            let job = json!({"requestState": "DONE", "resultExternalDataIds": ["step"]});
            return answer(200, job.to_string(), None);
        }
        if path.contains("/externaldata/") {
            return answer(200, "ISO-10303-21;\nEND-ISO-10303-21;\n".into(), None);
        }
        solid(path)
    });
    let third = run(&dir, &mut account, &clock, true, false);
    assert_eq!((third.outcome(), &third.halted), ((1, 0, 0), &Value::Null));
    drop(account);
    assert_eq!(asked.len(), 1);
    assert!(asked[0] >= refused + DAY, "{asked:?} {refused:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_daily_limit_on_an_assembly_also_counts_for_part_studios_but_not_for_drawings() {
    let dir = tmp_dir("waiting-daily-shared");
    let clock = TestClock::new();
    let mut account = Account::new(&clock, vec![assembly()], |path, _| {
        path.starts_with("/assemblies/")
            .then(|| failed_with("Daily limit reached"))
            .flatten()
    });
    let first = run(&dir, &mut account, &clock, false, false);
    assert_eq!(
        (first.outcome(), &first.halted),
        ((0, 0, 0), &json!("limit"))
    );
    // Drawings have a day of their own.
    let mut account = Account::new(&clock, vec![drawing("sheet")], |_, _| None);
    let second = run(&dir, &mut account, &clock, false, false);
    assert_eq!(
        (second.outcome(), &second.halted),
        ((1, 0, 0), &Value::Null)
    );
    let studio = json!({"id": "studio", "name": "Part", "elementType": "PARTSTUDIO"});
    let mut account = Account::new(&clock, vec![studio], |_, _| None);
    let third = run(&dir, &mut account, &clock, false, false);
    assert_eq!(
        (third.outcome(), &third.halted),
        ((0, 0, 0), &json!("limit"))
    );
    assert_eq!(account.count("/partstudios/"), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_item_with_an_unclear_limit_between_others_that_work_never_stops_them() {
    let dir = tmp_dir("waiting-unclear-apart");
    let clock = TestClock::new();
    let tabs = ["one", "two", "three", "four"].map(drawing).to_vec();
    // The first and the third are refused, and the second is made in between.
    let mut account = Account::new(&clock, tabs, |path, _| {
        (path.contains("/e/one/") || path.contains("/e/three/"))
            .then(|| failed_with("Limit reached"))
            .flatten()
    });
    let run = run(&dir, &mut account, &clock, true, false);
    assert_eq!((run.outcome(), &run.halted), ((2, 0, 2), &Value::Null));
    assert_eq!((run.looks(), run.waits()), (0, 0));
    assert!(clock.monotonic() < HOUR);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_limit_that_does_not_say_whose_it_is_is_the_accounts_from_the_second_item_on() {
    // How many drawings are refused, what is saved and failed, and whether a day is waited.
    for (refused, outcome, waits) in [(1, (2, 0, 1), 0), (2, (2, 0, 1), 1)] {
        let dir = tmp_dir("waiting-unclear");
        let clock = TestClock::new();
        let mut asked = Vec::new();
        let tabs = vec![drawing("one"), drawing("two"), drawing("three")];
        let mut account = Account::new(&clock, tabs, |path, now| {
            if !path.starts_with("/drawings/") {
                return None;
            }
            asked.push(now);
            (asked.len() <= refused)
                .then(|| failed_with("Limit reached"))
                .flatten()
        });
        let run = run(&dir, &mut account, &clock, true, false);
        assert_eq!((run.outcome(), &run.halted), (outcome, &Value::Null));
        assert_eq!((run.looks(), run.waits()), (0, waits), "{refused}");
        assert_eq!(run.count("but answers other requests. Limit reached"), 1);
        assert_eq!(clock.monotonic() >= DAY, waits > 0, "{refused}");
        drop(account);
        assert_eq!(asked.len(), 3 + waits, "{refused}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn items_that_are_too_large_never_stop_their_kind() {
    for wait in [true, false] {
        let dir = tmp_dir("waiting-too-large");
        let clock = TestClock::new();
        let tabs = ["one", "two", "three", "four"].map(drawing).to_vec();
        let mut account = Account::new(&clock, tabs, |path, _| {
            (path.contains("/e/one/") || path.contains("/e/two/"))
                .then(|| failed_with("Size limit reached"))
                .flatten()
        });
        let run = run(&dir, &mut account, &clock, wait, false);
        assert_eq!((run.outcome(), &run.halted), ((2, 0, 2), &Value::Null));
        assert_eq!((run.looks(), run.waits()), (0, 0));
        assert!(clock.monotonic() < HOUR);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

fn files(count: usize) -> Vec<Value> {
    (0..count)
        .map(|n| json!({"id": format!("f{n}"), "name": format!("{n}.txt"), "elementType": "BLOB"}))
        .collect()
}

#[test]
fn five_lasting_server_errors_stop_the_run_only_when_nothing_else_works() {
    // Whether Onshape answers other requests, whether waiting is on, and what comes of it.
    for (works, wait, outcome) in [
        (true, false, (2, 0, 6)),
        (true, true, (2, 0, 6)),
        (false, false, (0, 0, 5)),
    ] {
        let dir = tmp_dir("waiting-lasting-500");
        let clock = TestClock::new();
        let mut started = false;
        let mut account = Account::new(&clock, files(8), |path, _| {
            let broken = (0..6).any(|n| path.ends_with(&format!("/e/f{n}")));
            started |= broken;
            let refused = broken || started && !works && path == "/users/sessioninfo";
            if refused {
                answer(500, String::new(), None)
            } else {
                None
            }
        });
        let run = run(&dir, &mut account, &clock, wait, false);
        assert_eq!(run.outcome(), outcome, "{works} {wait}");
        let halted = if works { Value::Null } else { json!("network") };
        assert_eq!(run.halted, halted, "{works} {wait}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn five_refused_items_stop_the_run_although_each_document_can_be_listed() {
    let dir = tmp_dir("waiting-refused-items");
    let clock = TestClock::new();
    let mut account = Account::new(&clock, vec![file()], |path, _| {
        if path.starts_with("/blobelements/") {
            answer(400, String::new(), None)
        } else {
            None
        }
    });
    account.documents = 8;
    let run = run(&dir, &mut account, &clock, false, true);
    assert_eq!(run.outcome(), (0, 0, 5));
    assert_eq!(run.halted, "other");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_fault_of_the_list_of_three_hours_is_waited_out() {
    for status in [503, 403] {
        let dir = tmp_dir("waiting-list-fault");
        let clock = TestClock::new();
        let mut account = Account::new(&clock, vec![file()], |path, now| {
            if path == "/documents" && now < 3 * HOUR {
                answer(status, String::new(), None)
            } else {
                None
            }
        });
        let run = run(&dir, &mut account, &clock, true, true);
        assert_eq!(run.outcome(), (1, 0, 0), "{status}");
        assert_eq!(run.halted, Value::Null, "{status}");
        assert!(clock.monotonic() >= 3 * HOUR && clock.monotonic() < 4 * HOUR + HOUR / 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_page_of_the_list_that_cannot_be_used_is_asked_for_again() {
    let dir = tmp_dir("waiting-list-unreadable");
    let clock = TestClock::new();
    let mut pages = 0;
    let mut account = Account::new(&clock, vec![file()], |path, _| {
        if path != "/documents" {
            return None;
        }
        pages += 1;
        match pages {
            1 => answer(200, "not json".into(), None),
            2 => answer(200, "{}".into(), None),
            3 => {
                let next = "https://example.com/api/documents?offset=20";
                answer(200, json!({"items": [], "next": next}).to_string(), None)
            }
            _ => None,
        }
    });
    let run = run(&dir, &mut account, &clock, true, true);
    assert_eq!(run.outcome(), (1, 0, 0));
    assert_eq!(run.halted, Value::Null);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn one_document_refused_five_times_among_good_ones_is_left_and_the_rest_is_saved() {
    let dir = tmp_dir("waiting-one-refused");
    let clock = TestClock::new();
    let bad = format!("/blobelements/d/{}/", id(3));
    let mut account = Account::new(&clock, files(5), |path, _| {
        if path.starts_with(&bad) {
            answer(400, String::new(), None)
        } else {
            None
        }
    });
    account.documents = 8;
    let run = run(&dir, &mut account, &clock, true, true);
    assert_eq!(run.outcome(), (35, 0, 5));
    assert_eq!(run.halted, Value::Null);
    assert_eq!(run.count("tries again in an hour"), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn everything_refused_for_some_hours_is_tried_once_an_hour_and_then_saved() {
    // What is refused, for how many hours, what comes of it, and the hourly waits.
    for (part, hours, outcome, waits) in [
        ("/blobelements/", 5, (3, 0, 5), 5),
        ("/elements", 5, (3, 0, 5), 5),
        // For good: 24 hours for one item, then one hour for each following one.
        ("/blobelements/", 1000, (0, 0, 8), 26),
    ] {
        let dir = tmp_dir("waiting-all-refused");
        let clock = TestClock::new();
        let mut account = Account::new(&clock, vec![file()], |path, now| {
            let refused = path.starts_with(part) || path.ends_with(part);
            if refused && now < hours * HOUR {
                answer(400, String::new(), None)
            } else {
                None
            }
        });
        account.documents = 8;
        let run = run(&dir, &mut account, &clock, true, true);
        assert_eq!(run.outcome(), outcome, "{part} {hours}");
        assert_eq!(run.halted, Value::Null, "{part} {hours}");
        assert_eq!(run.count("tries again in an hour"), waits, "{part} {hours}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_document_that_moves_in_the_list_during_a_wait_is_found() {
    for (seconds, waits) in [(7200, 1), (600, 0)] {
        let dir = tmp_dir("waiting-list-moved");
        let clock = TestClock::new();
        let mut reads = 0;
        let mut account = Account::new(&clock, vec![file()], |path, _| {
            if path != "/documents" {
                return None;
            }
            let page = |documents: &[usize], more: bool| {
                let items: Vec<Value> = documents
                    .iter()
                    .map(|n| {
                        json!({"id": id(*n), "name": format!("Doc {n}"),
                        "defaultWorkspace": {"id": id(1000 + n)}})
                    })
                    .collect();
                let next =
                    more.then_some("https://cad.onshape.com/api/documents?filter=0&offset=20");
                answer(200, json!({"items": items, "next": next}).to_string(), None)
            };
            reads += 1;
            match reads {
                1 => page(&[0, 1], true),
                // Document 0 is deleted during this wait, so document 2 moves to the first page.
                2 => limit(seconds),
                3 => page(&[3], false),
                4 => page(&[1, 2], true),
                5 => page(&[3], false),
                _ => panic!("the list is read at most twice"),
            }
        });
        let run = run(&dir, &mut account, &clock, true, true);
        assert_eq!(run.outcome(), (4, 0, 0));
        assert_eq!(run.halted, Value::Null);
        // A long wait says that the list is not kept.
        assert_eq!(run.count("is then read from the start"), waits);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_tab_added_during_a_wait_is_saved() {
    let dir = tmp_dir("waiting-new-tab");
    let clock = TestClock::new();
    let mut edited = false;
    let mut account = Account::new(&clock, files(2), |path, _| {
        if path.starts_with("/blobelements/") && !edited {
            edited = true;
            return limit(7200);
        }
        if edited && path.ends_with("/currentmicroversion") {
            return revision("edited");
        }
        if path.ends_with("/m/edited/elements") {
            let mut tabs = files(3);
            tabs.push(drawing("sheet"));
            return answer(200, Value::Array(tabs).to_string(), None);
        }
        None
    });
    let run = run(&dir, &mut account, &clock, true, false);
    // The first file again, because the document changed around it, and each of the others once.
    assert_eq!(run.outcome(), (4, 0, 0));
    assert_eq!(account.count("/blobelements/"), 4);
    assert!(dir.join("2.txt").is_file());
    assert!(dir.join("Doc - sheet.pdf").is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_run_that_ends_while_documents_are_looked_at_keeps_what_it_saved() {
    let dir = tmp_dir("waiting-early-end");
    let clock = TestClock::new();
    let last = id(2);
    let mut account = Account::new(&clock, vec![file()], |path, _| {
        if path.contains(&last) {
            limit(7200)
        } else {
            None
        }
    });
    account.documents = 3;
    let first = run(&dir, &mut account, &clock, false, true);
    assert_eq!(first.outcome(), (2, 0, 0));
    assert_eq!(first.halted, "limit");
    assert_eq!(first.count("carries on where it stopped"), 1);
    clock.sleep(3 * HOUR);
    let mut account = Account::new(&clock, vec![file()], |_, _| None);
    account.documents = 3;
    let second = run(&dir, &mut account, &clock, false, true);
    assert_eq!(second.outcome(), (1, 2, 0));
    assert_eq!(account.count("/blobelements/"), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Element and revision of each saved item, after checking that its file is of that revision.
fn saved_revisions(dir: &Path) -> Vec<(String, String)> {
    let state = resume::load(Some(&dir.join("state.json"))).unwrap();
    let mut saved: Vec<_> = state
        .iter()
        .map(|record| {
            let text = std::fs::read_to_string(&record.path).unwrap();
            assert!(text.contains(&record.microversion), "{text}");
            (record.element.clone(), record.microversion.clone())
        })
        .collect();
    saved.sort();
    saved
}

#[test]
fn a_workspace_edited_while_its_drawing_waits_does_not_stand_in_for_the_version() {
    let dir = tmp_dir("waiting-drawing-edit");
    let clock = TestClock::new();
    // The person edits after the tabs of the workspace were listed. Nothing is waited for.
    let (mut reads, mut started) = (0, Vec::new());
    let mut account = Account::new(&clock, vec![drawing("sheet")], |path, _| {
        if path.ends_with("/currentmicroversion") && path.contains("/w/") {
            reads += 1;
            return revision(if reads > 1 { "edited" } else { "before" });
        }
        if path.ends_with("/currentmicroversion") {
            return revision("before");
        }
        if path.ends_with("/m/edited/elements") {
            let tabs = Value::Array(vec![drawing("sheet"), drawing("new")]);
            return answer(200, tabs.to_string(), None);
        }
        if path.starts_with("/drawings/") {
            started.push(path.contains("/w/"));
            return None;
        }
        if path.contains("/externaldata/") {
            let at = if started.last() == Some(&true) {
                "edited"
            } else {
                "before"
            };
            return answer(200, format!("%PDF-1.7\n{at}\n%%EOF\n"), None);
        }
        None
    });
    let links = [link("cad", 'w', 1000), link("cad", 'v', 2000)];
    let first = run_links(&dir, &mut account, &clock, false, Some(&links));
    assert_eq!((first.outcome(), first.waits()), ((3, 0, 0), 0));
    let expected = [("new", "edited"), ("sheet", "before"), ("sheet", "edited")]
        .map(|(tab, at)| (tab.to_owned(), at.to_owned()));
    assert_eq!(saved_revisions(&dir), expected);
    // The version alone is up to date, and it really was saved.
    let second = run_links(&dir, &mut account, &clock, false, Some(&links[1..]));
    assert_eq!(second.outcome(), (0, 1, 0));
    drop(account);
    assert_eq!(started, [true, false, true]);
    // The list, once before the first drawing, and once after each of the two drawings.
    assert_eq!(reads, 4);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_of_a_workspace_stands_in_for_a_version_only_at_the_same_revision() {
    for (edit, outcome) in [(false, (1, 0, 0)), (true, (2, 0, 0))] {
        let dir = tmp_dir("waiting-stand-in");
        let clock = TestClock::new();
        let mut started = false;
        let mut account = Account::new(&clock, vec![file()], |path, _| {
            started |= path.starts_with("/blobelements/");
            let read = path.contains("/w/") && path.ends_with("/currentmicroversion");
            if edit && started && read {
                revision("edited")
            } else {
                None
            }
        });
        let links = [link("cad", 'w', 1000), link("cad", 'v', 2000)];
        let run = run_links(&dir, &mut account, &clock, false, Some(&links));
        assert_eq!(run.outcome(), outcome, "{edit}");
        // Two tries for the edited workspace, and one for the version.
        let tries = if edit { 3 } else { 1 };
        assert_eq!(account.count("/blobelements/"), tries, "{edit}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn an_item_edited_while_it_is_saved_gets_one_more_try() {
    for (tab, start) in [
        (file(), "/blobelements/"),
        (drawing("sheet"), "/drawings/"),
        (assembly(), "/assemblies/"),
    ] {
        for (edits, outcome) in [(1, (1, 0, 0)), (usize::MAX, (0, 0, 1))] {
            let dir = tmp_dir("waiting-item-edit");
            let clock = TestClock::new();
            let mut starts = 0;
            let mut account = Account::new(&clock, vec![tab.clone()], |path, _| {
                starts += usize::from(path.starts_with(start));
                if path.ends_with("/currentmicroversion") {
                    revision(&format!("edit-{}", edits.min(starts)))
                } else {
                    None
                }
            });
            let run = run(&dir, &mut account, &clock, false, false);
            assert_eq!(run.outcome(), outcome, "{start} {edits}");
            assert_eq!(account.count(start), 2, "{start} {edits}");
            assert_eq!(run.count(bundle::CHANGED), outcome.2, "{start} {edits}");
            let state = resume::load(Some(&dir.join("state.json"))).unwrap();
            assert_eq!(state.len(), outcome.0, "{start} {edits}");
            assert!(state.iter().all(|r| r.microversion == "edit-1"));
            // Nothing is left of a try whose revision is not known.
            let files = std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .filter(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    name.starts_with("Doc - ") || name.starts_with("notes")
                })
                .count();
            assert_eq!(files, outcome.0, "{start} {edits}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[test]
fn counts_and_totals_of_several_hosts_cover_the_same_items() {
    // Whether the item of the first host was saved by an earlier run, and what the wait says.
    for (saved_before, text) in [(false, "1 of 2 saved."), (true, "0 of 1 saved.")] {
        let dir = tmp_dir("waiting-hosts");
        let clock = TestClock::new();
        let links = [link("cad", 'w', 1000), link("acme", 'w', 1000)];
        if saved_before {
            let mut account = Account::new(&clock, vec![file()], |_, _| None);
            run_links(&dir, &mut account, &clock, true, Some(&links[..1]));
        }
        let mut files = usize::from(saved_before);
        let mut account = Account::new(&clock, vec![file()], |path, _| {
            files += usize::from(path.starts_with("/blobelements/"));
            // The first request for the file of the second host.
            if files == 2 && path.starts_with("/blobelements/") {
                limit(7200)
            } else {
                None
            }
        });
        let run = run_links(&dir, &mut account, &clock, true, Some(&links));
        let saved = 2 - usize::from(saved_before);
        assert_eq!(run.outcome(), (saved, 2 - saved, 0));
        assert_eq!(run.waits(), 1);
        assert_eq!(
            run.count(&format!("{text} Carries on at")),
            1,
            "{:?}",
            run.texts
        );
        // No total is claimed before the documents of the last host were looked at.
        assert_eq!(run.progress, [(1, 0), (2, 2)]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_refusal_without_a_time_is_looked_at_on_the_plan() {
    for hours in [5, 24] {
        let dir = tmp_dir("waiting-untold");
        let clock = TestClock::new();
        let mut refusals = 0;
        let mut account = Account::new(&clock, vec![drawing("sheet")], |path, now| {
            (now < hours * HOUR && path.starts_with("/drawings/")).then(|| {
                refusals += 1;
                answer(429, String::new(), None).unwrap()
            })
        });
        let run = run(&dir, &mut account, &clock, true, false);
        assert_eq!(run.outcome(), (1, 0, 0), "{:?}", run.summary.halted);
        assert_eq!(run.halted, Value::Null);
        assert!(clock.monotonic() >= hours * HOUR);
        assert!(clock.monotonic() <= (hours + 4) * HOUR + HOUR / 2);
        drop(account);
        assert!(refusals <= 16, "{refusals}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// Onshape asks for a break of five hours. After two of them it ends the sign-in, and the person
/// signs in again an hour later.
#[test]
fn a_sign_in_that_ends_in_the_middle_of_a_break_is_asked_for_then_and_the_export_goes_on() {
    let dir = tmp_dir("waiting-signed-out");
    let clock = TestClock::new();
    let mut files_asked = Vec::new();
    let mut account = Account::new(&clock, vec![file()], |path, now| {
        if path.starts_with("/blobelements/") {
            files_asked.push(now);
        }
        if (2 * HOUR..3 * HOUR).contains(&now) {
            let session = path == "/users/sessioninfo";
            answer(if session { 204 } else { 401 }, String::new(), None)
        } else if now < 5 * HOUR && path.starts_with("/blobelements/") {
            limit((5 * HOUR - now).as_secs())
        } else {
            None
        }
    });
    let mut opts = options(&dir, true);
    opts.keep_browser_open = true;
    let asked = RefCell::new(Vec::new());
    let events = |event: Event| {
        if matches!(event, Event::SignInNeeded) {
            asked.borrow_mut().push(clock.monotonic());
        }
    };
    let summary = export_all_with_transport(
        &opts,
        &events,
        Arc::default(),
        &mut account,
        &clock,
        &|_| true,
    )
    .unwrap();
    assert_eq!((summary.saved, summary.failed), (1, 0));
    assert!(summary.halted.is_none(), "{:?}", summary.halted);
    // Said while the break lasts, once, and not only at its end.
    let asked = asked.into_inner();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0] >= 2 * HOUR && asked[0] < 3 * HOUR, "{asked:?}");
    // The new sign-in does not cut the break short.
    assert!(clock.monotonic() >= 5 * HOUR && clock.monotonic() < 5 * HOUR + HOUR / 2);
    drop(account);
    assert!(files_asked.len() <= 7, "{files_asked:?}");
    std::fs::remove_dir_all(dir).unwrap();
}
