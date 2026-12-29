//! Many random stories of one export that nobody watches: the computer sleeps, the network goes,
//! the browser crashes, the sign-in ends, Onshape refuses and breaks, the app is closed or paused,
//! and documents change. The account and the checks of the folder are those of the random
//! accounts.
//!
//! A failure prints its seed and the story. `LIFEBOAT_STORIES=7-7` repeats story 7.
use super::random_account_tests::{seed_range, Account, Fault, Folder, Random};
use super::waiting_tests::{closed_window, write_download, TestClock};
use super::*;
use crate::test_support::tmp_dir;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};

const STORIES: u64 = 200;
const WORKERS: usize = 4;
/// Story n begins with trouble n modulo this, so that each happens.
const KINDS: u64 = 17;
/// The kind of trouble that closes the app while it writes files.
const AT_A_FILE: u64 = 16;
const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;
/// Where the wall clock starts, at midnight.
const BASE: u64 = 100 * DAY;
/// The longest the export waits by its own choice: 4 hours and 20 minutes for a limit.
const OWN_WAIT: u64 = 5 * HOUR;
/// The number a kind of request with a limit allows.
const CAPACITY: u64 = 6;
const SESSION: &str = "/users/sessioninfo";

fn secs(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

/// All lengths are in seconds.
#[derive(Clone, Copy, Debug)]
enum Trouble {
    Sleep(u64),
    NoNetwork(u64),
    Crash,
    Crashing(u64),
    SignOut(u64),
    Limit { seconds: u64, stated: bool },
    Errors { status: u16, count: usize },
    Down { status: u16, seconds: u64 },
    CutAnswers(usize),
    CutDownloads(usize),
    Close(u64),
    Pause(u64),
    Edit { new_tab: bool },
    Delete { to_trash: bool },
}

/// The trouble of one kind, each part with its delay.
fn trouble(kind: u64, r: &mut Random) -> Vec<(u64, Trouble)> {
    let status = r.pick(&[500, 502, 503]);
    let one = match kind {
        0 => Trouble::Sleep(r.pick(&[10 * MINUTE, 8 * HOUR, 3 * DAY])),
        1 => Trouble::NoNetwork(r.pick(&[30, 20 * MINUTE, 3 * HOUR, 30 * HOUR])),
        2 => Trouble::Crash,
        3 => Trouble::Crashing(r.pick(&[2 * MINUTE, 30 * MINUTE])),
        4 => Trouble::SignOut(r.pick(&[30, 5 * MINUTE, 5 * HOUR])),
        // The sign-in ends, comes back, and ends again while the same request waits.
        5 => {
            return vec![
                (0, Trouble::SignOut(MINUTE)),
                (
                    MINUTE,
                    Trouble::Limit {
                        seconds: 2 * HOUR,
                        stated: true,
                    },
                ),
                (11 * MINUTE, Trouble::SignOut(3 * HOUR)),
            ]
        }
        6 => Trouble::Limit {
            seconds: r.pick(&[5, 10 * MINUTE, 2 * HOUR, 30 * HOUR]),
            stated: true,
        },
        7 => Trouble::Limit {
            seconds: r.pick(&[30, 10 * MINUTE, 5 * HOUR]),
            stated: false,
        },
        8 => Trouble::Errors {
            status,
            count: 1 + r.below(4),
        },
        9 => Trouble::Down {
            status,
            seconds: r.pick(&[MINUTE, 3 * HOUR]),
        },
        10 => Trouble::CutAnswers(1 + r.below(5)),
        11 => Trouble::CutDownloads(1 + r.below(5)),
        12 => Trouble::Close(r.pick(&[MINUTE, HOUR, 2 * DAY])),
        13 => Trouble::Pause(r.pick(&[MINUTE, 5 * HOUR])),
        14 => Trouble::Edit {
            new_tab: r.one_in(2),
        },
        _ => Trouble::Delete {
            to_trash: r.one_in(2),
        },
    };
    vec![(0, one)]
}

struct Pending {
    /// The request from which the delay counts.
    at: usize,
    delay: u64,
    due: Option<Duration>,
    trouble: Trouble,
}

/// The computer and everything that happens to it. Times are wall time since the start.
#[derive(Default)]
struct World {
    running: Cell<Duration>,
    jumped: Cell<Duration>,
    cancel: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    pending: RefCell<Vec<Pending>>,
    /// Nothing happens before this time.
    next: Cell<Duration>,
    requests: Cell<usize>,
    resume_at: Cell<Duration>,
    offline_until: Cell<Duration>,
    crashing_until: Cell<Duration>,
    crashed: Cell<bool>,
    signed_out_until: Cell<Duration>,
    /// How many sign-ins have ended.
    ended: Cell<usize>,
    limited: Cell<(Duration, bool)>,
    down: Cell<(Duration, u16)>,
    errors: Cell<(usize, u16)>,
    cut_answers: Cell<usize>,
    cut_downloads: Cell<usize>,
    closed_for: Cell<u64>,
    file_step: Cell<Option<usize>>,
    /// Time since the last request in which the export could not or must not ask.
    excuse: Cell<Duration>,
    changes: RefCell<Vec<Trouble>>,
    /// The list of documents of this run was read.
    listed: Cell<bool>,
    log: RefCell<Vec<String>>,
}
impl World {
    fn wall(&self) -> Duration {
        self.running.get() + self.jumped.get()
    }
    fn day(&self) -> u64 {
        self.wall().as_secs() / DAY
    }
    fn excuse(&self, length: Duration) {
        self.excuse.set(self.excuse.get() + length);
    }
    fn count_request(&self) {
        let requests = self.requests.get() + 1;
        self.requests.set(requests);
        assert!(requests < 30_000, "the export does not end");
        for pending in self.pending.borrow_mut().iter_mut() {
            if pending.due.is_none() && requests >= pending.at {
                pending.due = Some(self.wall() + secs(pending.delay));
            }
        }
    }
    fn tick(&self) {
        let wall = self.wall();
        if wall >= self.resume_at.get() {
            self.paused.store(false, Ordering::Relaxed);
        }
        let mut next = Duration::MAX;
        let mut due = Vec::new();
        self.pending
            .borrow_mut()
            .retain(|pending| match pending.due {
                Some(at) if at <= wall => {
                    due.push(pending.trouble);
                    false
                }
                Some(at) => {
                    next = next.min(at);
                    true
                }
                None => true,
            });
        for trouble in due {
            self.start(trouble);
        }
        if self.paused.load(Ordering::Relaxed) {
            next = next.min(self.resume_at.get());
        }
        self.next.set(next);
    }
    fn start(&self, trouble: Trouble) {
        let wall = self.wall();
        self.log.borrow_mut().push(format!(
            "  request {}, second {}: {trouble:?}",
            self.requests.get(),
            wall.as_secs()
        ));
        match trouble {
            Trouble::Sleep(length) => {
                self.jumped.set(self.jumped.get() + secs(length));
                self.excuse(secs(length));
            }
            Trouble::NoNetwork(length) => self.offline_until.set(wall + secs(length)),
            Trouble::Crash => self.crashed.set(true),
            Trouble::Crashing(length) => {
                self.crashing_until.set(wall + secs(length));
                self.crashed.set(true);
            }
            Trouble::SignOut(length) => {
                // Not right after signing in: that reads as an account without access.
                let last = self.signed_out_until.get();
                if last.is_zero() || wall >= last + secs(5 * MINUTE) {
                    self.ended.set(self.ended.get() + 1);
                    self.signed_out_until.set(wall + secs(length));
                }
            }
            Trouble::Limit { seconds, stated } => {
                self.limited.set((wall + secs(seconds), stated));
            }
            Trouble::Errors { status, count } => self.errors.set((count, status)),
            Trouble::Down { status, seconds } => self.down.set((wall + secs(seconds), status)),
            Trouble::CutAnswers(count) => self.cut_answers.set(count),
            Trouble::CutDownloads(count) => self.cut_downloads.set(count),
            Trouble::Close(length) => {
                self.closed_for.set(length);
                self.cancel.store(true, Ordering::Relaxed);
            }
            Trouble::Pause(length) => {
                self.resume_at.set(wall + secs(length));
                self.paused.store(true, Ordering::Relaxed);
                self.excuse(secs(length));
            }
            Trouble::Edit { .. } | Trouble::Delete { .. } => {
                self.changes.borrow_mut().push(trouble);
            }
        }
    }
}
impl Clock for World {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH + secs(BASE) + self.wall()
    }
    fn monotonic(&self) -> Duration {
        self.running.get()
    }
    fn sleep(&self, d: Duration) {
        self.running.set(self.running.get() + d);
        if self.wall() >= self.next.get() {
            self.tick();
        }
        assert!(self.wall() < secs(90 * DAY), "a wait that does not end");
    }
}

/// How the number of a kind of request comes back.
#[derive(Clone, Copy, Debug)]
enum Filling {
    Plenty,
    /// All at once, this long after the first request.
    Jumps(u64),
    /// One more after each stretch of this length.
    Gradually(u64),
}

/// Onshape: the random account, behind everything that can go wrong on the way to it.
struct Server<'w, 'a> {
    seed: u64,
    world: &'w World,
    account: Account<'a>,
    filling: Filling,
    /// Whether a used up number comes with the time it is back.
    states_time: bool,
    /// What is left of each kind with a limit, and since when that counts.
    left: HashMap<String, (u64, Duration)>,
    /// The highest number told of each kind in this run.
    highest: HashMap<String, u64>,
    /// Kinds whose last answer told a number below the reserve: when, and on which day.
    low: HashMap<String, (Duration, u64)>,
    last: Option<Duration>,
    failed_a_start: bool,
    run: usize,
    /// Runs and ended sign-ins: any answer showed it, and a refusal showed it.
    seen_signed_out: BTreeSet<(usize, usize)>,
    refused: BTreeSet<(usize, usize)>,
}
impl Server<'_, '_> {
    fn change(&mut self, change: Trouble) {
        match change {
            Trouble::Edit { new_tab } => self.account.start(Fault::Edit { new_tab }),
            Trouble::Delete { to_trash } => {
                // A document that leaves the list while it is read moves the others. The export
                // only knows to read again after a wait, so that case is not made here.
                let to_trash = to_trash || !self.world.listed.get();
                self.account.start(Fault::Delete { to_trash });
            }
            _ => {}
        }
    }
    /// What is left after one more request of this kind, or how long until there is one.
    fn take(&mut self, kind: &str) -> Option<Result<u64, Duration>> {
        let limited = kind.ends_with("/features") || kind.ends_with("/bodydetails");
        if !limited || matches!(self.filling, Filling::Plenty) {
            return None;
        }
        let now = self.world.wall();
        let (left, since) = self.left.entry(kind.to_owned()).or_insert((CAPACITY, now));
        let back = match self.filling {
            Filling::Plenty => return None,
            Filling::Jumps(period) => {
                if now >= *since + secs(period) {
                    (*left, *since) = (CAPACITY, now);
                }
                *since + secs(period)
            }
            Filling::Gradually(step) => {
                let more = (now - *since).as_secs() / step;
                *left = CAPACITY.min(*left + more);
                *since += secs(more * step);
                *since + secs(step)
            }
        };
        Some(if *left == 0 {
            Err(back.saturating_sub(now).max(secs(1)))
        } else {
            *left -= 1;
            Ok(*left)
        })
    }
    fn reply(&mut self, path: &str, query: &str) -> Result<Response, String> {
        let world = self.world;
        assert!(
            !world.paused.load(Ordering::Relaxed),
            "asked while paused: {path}"
        );
        let wall = world.wall();
        if let Some(last) = self.last {
            let most = secs(OWN_WAIT) + world.excuse.get();
            assert!(wall - last <= most, "waited {:?} for {path}", wall - last);
        }
        self.last = Some(wall);
        world.excuse.set(Duration::ZERO);
        // Below the reserve, one request of a kind looks again after a while, or on a new day.
        let kind = fetch::endpoint_group(path);
        let day = world.day();
        if let Some((told, on)) = self.low.remove(&kind) {
            assert!(
                wall - told >= secs(MINUTE) || day != on,
                "below the reserve: {path} after {:?}",
                wall - told
            );
        }
        world.count_request();
        world.tick();
        let changes: Vec<Trouble> = world.changes.borrow_mut().drain(..).collect();
        for change in changes {
            self.change(change);
        }

        let wall = world.wall();
        let answer = |status: u16, retry_after: Option<Duration>, remaining| {
            Ok(Response {
                status,
                text: String::new(),
                retry_after: retry_after.map(|d| d.as_secs().to_string()),
                remaining,
            })
        };
        if world.crashed.get() || wall < world.crashing_until.get() {
            world.crashed.set(true);
            return closed_window().unwrap();
        }
        if wall < world.offline_until.get() {
            return Err("TypeError: Failed to fetch".into());
        }
        let download = path.contains("/externaldata/") || path.starts_with("/blobelements/");
        let cut = if download {
            &world.cut_downloads
        } else {
            &world.cut_answers
        };
        if cut.get() > 0 {
            cut.set(cut.get() - 1);
            return Err("TypeError: network error".into());
        }
        let (errors, status) = world.errors.get();
        if errors > 0 {
            world.errors.set((errors - 1, status));
            return answer(status, None, None);
        }
        let (until, status) = world.down.get();
        if wall < until {
            return answer(status, None, None);
        }
        let (until, stated) = world.limited.get();
        if wall < until {
            let left = (until - wall).max(secs(1));
            if stated {
                world.excuse(left);
            }
            return answer(429, stated.then_some(left), None);
        }
        if wall < world.signed_out_until.get() {
            let episode = (self.run, world.ended.get());
            self.seen_signed_out.insert(episode);
            if path == SESSION {
                return answer(204, None, None);
            }
            if !world.cancel.load(Ordering::Relaxed) {
                self.refused.insert(episode);
            }
            return answer(401, None, None);
        }
        let number = self.take(&kind);
        let remaining = match number {
            None => None,
            Some(Ok(left)) => Some(left),
            Some(Err(back)) => {
                if self.states_time {
                    world.excuse(back);
                } else {
                    self.low.insert(kind, (wall, day));
                }
                return answer(429, self.states_time.then_some(back), Some(0));
            }
        };
        if let Some(left) = remaining {
            let highest = self.highest.entry(kind.clone()).or_insert(left);
            *highest = left.max(*highest);
            let reserve = (*highest / 10).min(100).max((*highest / 2).min(2));
            if left == 0 || left < reserve {
                self.low.insert(kind, (wall, day));
            }
        }
        let mut response = self.account.answer(path, query).unwrap()?;
        response.remaining = remaining;
        Ok(response)
    }
}
impl Transport for Server<'_, '_> {
    fn set_cancel(&mut self, cancel: Arc<AtomicBool>) {
        let stop = self.world.file_step.take().map(|step| (step, cancel));
        fault::CANCEL.with(|slot| *slot.borrow_mut() = stop);
    }
    fn alive(&mut self) -> bool {
        !self.world.crashed.get()
    }
    fn restart(&mut self) -> Result<(), String> {
        // While it keeps crashing, every other start fails.
        self.failed_a_start = !self.failed_a_start;
        if self.world.wall() < self.world.crashing_until.get() && !self.failed_a_start {
            return Err("The browser did not start.".into());
        }
        self.world.crashed.set(false);
        Ok(())
    }
    fn download_origin(
        &mut self,
        _: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        let result = self.reply(path, "");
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
        self.reply(path, query)
    }
}
impl Drop for Server<'_, '_> {
    fn drop(&mut self) {
        if thread::panicking() {
            eprintln!(
                "LIFEBOAT_STORIES={0}-{0} repeats this: {1:?}, time stated: {2}\n{3}",
                self.seed,
                self.filling,
                self.states_time,
                self.world.log.borrow().join("\n")
            );
            // The account has nothing to add.
            self.account.run = 0;
        }
    }
}

/// A tab that was not saved: tab name, reason, and link.
type Failed = (String, String, String);

fn tell_story(seed: u64) {
    let dir = tmp_dir("random-unattended");
    let unused = TestClock::new();
    let mut account = Account::new(seed, &unused);
    let mut r = Random(seed ^ 0x5701_u64);
    let filling = match seed % 50 {
        3 => Filling::Jumps(2 * DAY),
        n if n % 5 == 1 => Filling::Jumps(2 * HOUR),
        n if n % 5 == 2 => Filling::Gradually(10 * MINUTE),
        _ => Filling::Plenty,
    };
    // Small accounts: the days of a story must pass quickly.
    account
        .documents
        .truncate(if seed % 50 == 3 { 3 } else { 8 });
    account.documents[0].own = true;
    for _ in 0..2 {
        let tab = account.new_tab(1);
        account.documents[0].tabs.push(tab);
    }
    account.all_workspaces = r.one_in(2);

    let world = World {
        next: Cell::new(Duration::MAX),
        ..World::default()
    };
    let most = account.work() / 2 + 1;
    let mut kinds = vec![seed % KINDS];
    for _ in 0..r.below(4) {
        kinds.push(r.below(KINDS as usize) as u64);
    }
    for (n, kind) in kinds.into_iter().enumerate() {
        if kind == AT_A_FILE {
            let step = r.below(10 * account.items() + 1);
            world.file_step.set(Some(step));
            world
                .log
                .borrow_mut()
                .push(format!("  closed at step {step} of writing files"));
            continue;
        }
        // The first one early, so that it surely happens.
        let at = 1 + r.below(if n == 0 { 4 } else { most });
        let delay = if n == 0 {
            0
        } else {
            r.pick(&[0, 0, 30, 10 * MINUTE, 3 * HOUR])
        };
        for (after, trouble) in trouble(kind, &mut r) {
            world.pending.borrow_mut().push(Pending {
                at,
                delay: delay + after,
                due: None,
                trouble,
            });
        }
    }

    let mut opts = Options::new(dir.join("profile"), dir.clone());
    opts.state_file = Some(dir.join("state.json"));
    opts.wait_for_allowance = true;
    opts.all_workspaces = account.all_workspaces;
    opts.shapes_first = seed % 3 != 0;
    opts.pause = Some(world.paused.clone());

    let mut server = Server {
        seed,
        world: &world,
        account,
        filling,
        states_time: r.one_in(2),
        left: HashMap::new(),
        highest: HashMap::new(),
        low: HashMap::new(),
        last: None,
        failed_a_start: false,
        run: 0,
        seen_signed_out: BTreeSet::new(),
        refused: BTreeSet::new(),
    };
    let asked = Cell::new(0);
    let documents = Cell::new(0);
    let failed: RefCell<Vec<Failed>> = RefCell::default();
    let view = RefCell::new(None);
    let saved = RefCell::new(HashSet::new());
    let events = |event: Event| match event {
        Event::SignInNeeded => asked.set(asked.get() + 1),
        Event::Listed {
            documents: listed, ..
        } => {
            documents.set(listed);
            world.listed.set(true);
        }
        Event::FailedItem {
            tab, reason, link, ..
        } => failed.borrow_mut().push((tab, reason, link)),
        Event::Overview(overview) => *view.borrow_mut() = Some(*overview),
        Event::Saved { path } => {
            assert!(path.is_file(), "{path:?} is not there");
            assert!(saved.borrow_mut().insert(path.clone()), "{path:?} twice");
        }
        _ => {}
    };

    let mut folder = Folder::read(&dir);
    let summary = loop {
        server.run += 1;
        assert!(server.run < 20, "closed again and again");
        server.highest.clear();
        server.account.begin(false);
        world.listed.set(false);
        failed.borrow_mut().clear();
        let summary = export_all_with_transport(
            &opts,
            &events,
            world.cancel.clone(),
            &mut server,
            &world,
            &|_| true,
        )
        .unwrap();
        assert_eq!(summary.halted, None);
        folder = server.account.check_run(&dir, &summary, &folder);
        if !summary.stopped {
            break summary;
        }
        // The app is opened again, after a minute at least.
        let closed = secs(world.closed_for.replace(0).max(MINUTE));
        world.jumped.set(world.jumped.get() + closed);
        world.excuse(closed);
        world.cancel.store(false, Ordering::Relaxed);
        world.log.borrow_mut().push("  opened again".into());
    };

    // Everything there was when the last run began is saved, or listed with a reason.
    let failed = failed.into_inner();
    assert_eq!(summary.failed, failed.len(), "{failed:?}");
    assert!(failed.iter().all(|(_, reason, _)| !reason.is_empty()));
    let account = &server.account;
    for (document, began) in account.documents.iter().zip(&account.versions) {
        // Documents in a folder that did not open are missing, and the summary says so.
        if !document.is_exported() || summary.folders_not_opened > 0 {
            continue;
        }
        let workspaces = document.looked_at(account.all_workspaces);
        for (workspace, began) in workspaces.iter().zip(began) {
            let versions = &workspace.versions[*began..];
            for tab in &document.tabs {
                if !tab.is_saved() || !document.has(tab, versions[0]) {
                    continue;
                }
                let is_saved = folder.state.iter().any(|record| {
                    record.element == tab.id
                        && versions
                            .iter()
                            .any(|v| record.microversion == format!("r{v}"))
                });
                let is_listed = failed.iter().any(|(name, _, link)| {
                    link.ends_with(&format!("/e/{}", tab.id))
                        || (name.is_empty() && link.contains(&document.id))
                });
                assert!(
                    is_saved || is_listed,
                    "tab {} of document {} is missing: {failed:?}",
                    tab.id,
                    document.id
                );
            }
        }
    }
    let mut records = HashSet::new();
    for record in folder.state.iter() {
        let key = (&record.document, &record.element, &record.microversion);
        assert!(records.insert(key), "{} is saved twice", record.element);
    }
    let state_file = dir.join("state.json");
    if state_file.is_file() {
        let report = verify(&state_file).unwrap();
        assert!(report.ok(), "{report:?}");
    }
    // One question for each ended sign-in that a run came across.
    assert!(
        (server.refused.len()..=server.seen_signed_out.len()).contains(&asked.get()),
        "asked {} times: refused {:?}, seen {:?}",
        asked.get(),
        server.refused,
        server.seen_signed_out
    );
    let view = view.into_inner().unwrap();
    assert_eq!(view.state, "finished");
    assert_eq!(view.documents.len(), documents.get());
    assert_eq!(view.saved + view.skipped + view.failed, documents.get());
    assert_eq!(view.failed == 0, summary.failed == 0, "{failed:?}");
    drop(server);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn random_stories_of_an_export_nobody_watches() {
    let (from, to) = match std::env::var("LIFEBOAT_STORIES") {
        Ok(text) => seed_range(&text).expect("LIFEBOAT_STORIES must be FROM-TO, such as 1-500"),
        Err(_) => (1, STORIES),
    };
    thread::scope(|scope| {
        for worker in 0..WORKERS {
            scope.spawn(move || {
                for seed in (from..=to).skip(worker).step_by(WORKERS) {
                    tell_story(seed);
                }
            });
        }
    });
}

/// The sign-in ends, and ends again while the same request waits for Onshape.
#[test]
fn a_sign_in_that_ends_twice_in_one_request_is_asked_for_twice() {
    struct Replies(std::collections::VecDeque<(u16, &'static str, Option<u64>)>);
    impl Transport for Replies {
        fn call(
            &mut self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<Value>,
            _: bool,
        ) -> Result<Response, String> {
            let (status, text, wait) = self.0.pop_front().expect("unexpected request");
            Ok(Response {
                status,
                text: text.into(),
                retry_after: wait.map(|seconds| seconds.to_string()),
                remaining: None,
            })
        }
    }
    let signed_out = (204, "", None);
    let signed_in = (200, "{}", None);
    let mut replies = vec![(401, "", None)];
    // Over a minute, at one look every 5 seconds.
    replies.extend([signed_out; 13]);
    replies.extend([
        signed_in,
        (429, "", Some(2 * HOUR)),
        (401, "", None),
        signed_out,
        signed_in,
        (200, "done", None),
    ]);
    let mut transport = Replies(replies.into());
    let clock = TestClock::new();
    let asked = Cell::new(0);
    let events = |event: Event| {
        if matches!(event, Event::SignInNeeded) {
            asked.set(asked.get() + 1);
        }
    };
    let mut f = Fetcher::new(
        &mut transport,
        &clock,
        &events,
        Arc::new(AtomicBool::new(false)),
        Duration::ZERO,
    );
    f.wait_for_allowance = true;
    assert_eq!(f.text("GET", "/documents", "", None).unwrap(), "done");
    assert_eq!(asked.get(), 2);
    // The long sign-in counts as a pause, so a list read meanwhile is read again.
    assert_eq!(f.pauses, 1);
}
