//! A disk that is full or goes away while an export that waits runs. The export asks nothing of
//! Onshape meanwhile, writes nothing into a folder that is not its own, and ends with the same files
//! as one without trouble.
use super::combined_tests::everything;
use super::disk::slow::{self, Folder};
use super::shapes_tests::{assert_complete, Account, DOCUMENTS};
use super::waiting_tests::TestClock;
use super::*;
use crate::test_support::tmp_dir;
use std::cell::{Cell, RefCell};
use std::time::Instant;

const PLENTY: u64 = 1 << 40;
const MINUTE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    /// Nothing more can be written.
    Full,
    /// The output folder is not there.
    Away,
    /// An empty folder is in its place, like a mount point without its disk.
    Empty,
    /// Its files are there, but a look at the folder never comes back.
    Silent,
}
/// So long the export waits for an answer in the tests with [`Fault::Silent`].
const SHORT: Duration = Duration::from_millis(200);
impl Fault {
    fn kind(self) -> &'static str {
        match self {
            Self::Full => "disk_full",
            Self::Away | Self::Empty | Self::Silent => "disk_gone",
        }
    }
}

/// The disk, the clock, and the person who puts things right after a while or presses Stop.
struct World {
    clock: TestClock,
    out: PathBuf,
    away: PathBuf,
    /// How long each fault takes.
    lasts: Duration,
    /// So long after the beginning of a fault the person presses Stop.
    stop_after: Cell<Option<Duration>>,
    stopped_at: Cell<Option<Duration>>,
    cancel: RefCell<Arc<AtomicBool>>,
    fault: Cell<Option<(Fault, Duration)>>,
    /// The wait for the disk that the window shows now.
    wait: RefCell<Option<overview::Wait>>,
    /// The kinds of all such waits.
    waits: RefCell<Vec<String>>,
    /// The lines about them in what happened, by their time.
    told: RefCell<BTreeMap<u64, String>>,
    /// When the last fault began, and when the disk was looked at during the wait for it.
    looks: RefCell<Vec<Duration>>,
    /// How long the export waits for an answer of a silent folder.
    patience: Cell<Duration>,
    /// The folder as the looks at it find it, from the first time that it is silent.
    folder: RefCell<Option<Arc<Folder>>>,
    /// So long after the folder went silent, in real time, the person presses Stop. Then when.
    press_stop: Cell<Option<Duration>>,
    pressed: Arc<Mutex<Option<Instant>>>,
    /// The export said at its end that not everything could be written.
    unwritten: Cell<bool>,
}
impl World {
    fn new(dir: &Path, lasts: Duration) -> Self {
        Self {
            clock: TestClock::new(),
            out: dir.join("out"),
            away: dir.join("away"),
            lasts,
            stop_after: Cell::new(None),
            stopped_at: Cell::new(None),
            cancel: RefCell::default(),
            fault: Cell::new(None),
            wait: RefCell::new(None),
            waits: RefCell::default(),
            told: RefCell::default(),
            looks: RefCell::default(),
            patience: Cell::new(SHORT),
            folder: RefCell::default(),
            press_stop: Cell::new(None),
            pressed: Arc::default(),
            unwritten: Cell::new(false),
        }
    }
    fn begin(&self, fault: Fault) {
        let now = self.clock.monotonic();
        self.fault.set(Some((fault, now)));
        *self.looks.borrow_mut() = vec![now];
        if fault == Fault::Full {
            fault::FULL.with(|full| full.set(true));
            return;
        }
        if fault == Fault::Silent {
            let folder = Folder::begin(self.patience.get());
            folder.hang();
            *self.folder.borrow_mut() = Some(folder);
            if let Some(after) = self.press_stop.take() {
                let (cancel, pressed) = (self.cancel.borrow().clone(), self.pressed.clone());
                thread::spawn(move || {
                    thread::sleep(after);
                    *pressed.lock().unwrap() = Some(Instant::now());
                    cancel.store(true, Ordering::Relaxed);
                });
            }
            return;
        }
        std::fs::rename(&self.out, &self.away).unwrap();
        if fault == Fault::Empty {
            std::fs::create_dir(&self.out).unwrap();
        }
    }
    /// The disk is connected again, or has room again.
    fn repair(&self) {
        let Some((fault, _)) = self.fault.take() else {
            return;
        };
        if fault == Fault::Full {
            fault::FULL.with(|full| full.set(false));
            return;
        }
        if fault == Fault::Silent {
            slow::end();
            answered(&self.out);
            return;
        }
        if fault == Fault::Empty {
            let found: Vec<_> = std::fs::read_dir(&self.out)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            assert!(found.is_empty(), "written into the empty folder: {found:?}");
            std::fs::remove_dir(&self.out).unwrap();
        }
        assert!(!self.out.exists(), "the output folder was made again");
        std::fs::rename(&self.away, &self.out).unwrap();
    }
    fn free(&self) -> u64 {
        if self.wait.borrow().is_some() {
            self.looks.borrow_mut().push(self.clock.monotonic());
        }
        // A disk is full before its last byte is used.
        if fault::FULL.with(Cell::get) {
            4096
        } else {
            PLENTY
        }
    }
    fn sees(&self, view: &overview::Overview) {
        let wait = view.wait.clone();
        let wait = wait.filter(|wait| wait.kind.starts_with("disk_"));
        if let Some(wait) = &wait {
            assert_eq!(view.state, "waiting");
            let known = self.wait.borrow();
            let known = known.as_ref();
            if known.is_none_or(|known| (&known.kind, known.since) != (&wait.kind, wait.since)) {
                self.waits.borrow_mut().push(wait.kind.clone());
            }
        }
        *self.wait.borrow_mut() = wait;
        for line in view.history.iter().filter(|line| line.what == "waited") {
            if let Some(kind) = line
                .detail
                .as_ref()
                .filter(|kind| kind.starts_with("disk_"))
            {
                self.told.borrow_mut().insert(line.at, kind.clone());
            }
        }
    }
}
/// Until what hung in this folder is over, and what was put off is done.
fn answered(out: &Path) {
    let began = Instant::now();
    while helper::Helper::of(out).stuck() {
        assert!(began.elapsed() < MINUTE, "it still hangs");
        std::thread::sleep(Duration::from_millis(1));
    }
}
impl Clock for World {
    fn now(&self) -> SystemTime {
        self.clock.now()
    }
    fn sleep(&self, d: Duration) {
        self.clock.sleep(d);
        let Some((_, since)) = self.fault.get() else {
            return;
        };
        let now = self.clock.monotonic();
        if self
            .stop_after
            .get()
            .is_some_and(|after| now >= since + after)
        {
            if self.stopped_at.get().is_none() {
                self.stopped_at.set(Some(now));
                self.cancel.borrow().store(true, Ordering::Relaxed);
            }
        } else if now >= since + self.lasts {
            self.repair();
        }
    }
}

/// After so many other requests whose path ends like this, the disk fails.
type Planned = (&'static str, usize, Fault);

/// An account whose answers are followed by the planned faults. Nobody may ask it for anything
/// while the export waits for its disk.
struct Faulty<'a, T> {
    inner: T,
    world: &'a World,
    planned: Vec<Planned>,
}
impl<T> Faulty<'_, T> {
    fn due(&mut self, path: &str) -> Option<Fault> {
        assert!(
            self.world.wait.borrow().is_none(),
            "asked for {path} during the wait"
        );
        if self.world.fault.get().is_some() {
            return None;
        }
        let mut due = None;
        self.planned.retain_mut(|(end, others, fault)| {
            if due.is_some() || !path.ends_with(*end) {
                return true;
            }
            if *others > 0 {
                *others -= 1;
                return true;
            }
            due = Some(*fault);
            false
        });
        due
    }
}
impl<T: Transport> Transport for Faulty<'_, T> {
    /// The disk fails in the middle of the file.
    fn download_origin(
        &mut self,
        _: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        let due = self.due(path);
        let mut response = self.inner.call("GET", path, "", None, true)?;
        let unsaved = |e: std::io::Error| format!("Could not save the download. ({e})");
        let text = std::mem::take(&mut response.text);
        let (first, rest) = text.as_bytes().split_at(text.len() / 2);
        output.write_all(first).map_err(unsaved)?;
        if let Some(fault) = due {
            self.world.begin(fault);
        }
        if fault::FULL.with(Cell::get) {
            return Err(unsaved(std::io::Error::from_raw_os_error(28)));
        }
        output.write_all(rest).map_err(unsaved)?;
        Ok(response)
    }
    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        let due = self.due(path);
        let response = self.inner.call(method, path, query, body, binary);
        if let Some(fault) = due {
            self.world.begin(fault);
        }
        response
    }
}

struct Run {
    summary: Summary,
    saved: Vec<PathBuf>,
}

fn run(opts: &Options, world: &World, transport: &mut dyn Transport) -> Run {
    let saved = RefCell::new(Vec::new());
    let events = |event: Event| match event {
        Event::Saved { path } => saved.borrow_mut().push(path),
        Event::Overview(view) => world.sees(&view),
        Event::Step { text } if text == disk::UNWRITTEN => world.unwritten.set(true),
        _ => {}
    };
    let cancel = world.cancel.borrow().clone();
    let free = |_: &Path| Ok(world.free());
    let confirm = |_: usize| true;
    let owned = Source::Owned(&confirm);
    let summary = export_source(owned, opts, &events, cancel, transport, world, &free).unwrap();
    Run {
        summary,
        saved: saved.into_inner(),
    }
}

fn shapes_first(dir: &Path) -> Options {
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts.wait_for_allowance = true;
    opts.shapes_first = true;
    opts
}

/// What the progress file says, whatever the order and the folder.
fn progress(dir: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join("out/state.json")).unwrap();
    let root = std::fs::canonicalize(dir).unwrap();
    // On a Mac the temporary folder is a link, and the progress keeps the name it was given.
    let text = text
        .replace(root.to_str().unwrap(), "")
        .replace(dir.to_str().unwrap(), "");
    let mut rows: Vec<Value> = serde_json::from_str(&text).unwrap();
    // The time inside a history changes its compressed size by a byte. The size of each file is
    // checked where the export reads its progress.
    for row in &mut rows {
        if row["path"].as_str().unwrap().ends_with(".onshape-bundle") {
            row.as_object_mut().unwrap().remove("file_size");
        }
    }
    let mut rows: Vec<String> = rows.iter().map(Value::to_string).collect();
    rows.sort();
    rows
}

/// The progress of the same export without any trouble.
fn untroubled() -> Vec<String> {
    let dir = tmp_dir("disk-untroubled");
    let world = World::new(&dir, MINUTE);
    let mut account = Account::new(&world.clock);
    let run = run(&shapes_first(&dir), &world, &mut account);
    assert_eq!(run.summary.failed, 0);
    assert!(world.waits.borrow().is_empty());
    assert_complete(&dir);
    let rows = progress(&dir);
    std::fs::remove_dir_all(dir).unwrap();
    rows
}

/// Runs into these faults, and ends as if nothing had happened.
fn goes_on_after(planned: &[Planned], lasts: Duration) {
    let dir = tmp_dir("disk-wait");
    let world = World::new(&dir, lasts);
    let mut account = Faulty {
        inner: Account::new(&world.clock),
        world: &world,
        planned: planned.to_vec(),
    };
    let run = run(&shapes_first(&dir), &world, &mut account);
    assert!(account.planned.is_empty(), "{planned:?}: did not happen");
    let s = &run.summary;
    assert_eq!(
        (s.saved, s.skipped, s.failed),
        (4 * DOCUMENTS, 0, 0),
        "{planned:?}"
    );
    assert!(s.halted.is_none() && !s.stopped, "{planned:?}");
    // One wait for each, and the window still tells of it afterwards.
    let kinds: Vec<&str> = planned.iter().map(|(.., fault)| fault.kind()).collect();
    assert_eq!(*world.waits.borrow(), kinds, "{planned:?}");
    let told: Vec<String> = world.told.borrow().values().cloned().collect();
    assert_eq!(told, kinds, "{planned:?}");
    // Every file is there once, and was told once.
    let told: HashSet<_> = run.saved.iter().collect();
    assert_eq!(
        (told.len(), run.saved.len()),
        (5 * DOCUMENTS, 5 * DOCUMENTS),
        "{planned:?}"
    );
    assert_complete(&dir);
    assert_eq!(progress(&dir), untroubled(), "{planned:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_full_disk_in_the_middle_of_the_shapes_is_waited_for() {
    goes_on_after(&[("/externaldata/step", 2, Fault::Full)], 5 * MINUTE);
}

#[test]
fn a_full_disk_in_the_middle_of_the_histories_is_waited_for() {
    goes_on_after(&[("/features", 3, Fault::Full)], 5 * MINUTE);
}

#[test]
fn a_folder_that_goes_away_in_the_middle_of_a_file_is_waited_for() {
    // A shape, a drawing, an uploaded file, and a history.
    for end in [
        "/externaldata/step",
        "/externaldata/pdf",
        "/file",
        "/features",
    ] {
        goes_on_after(&[(end, 2, Fault::Away)], 20 * MINUTE);
    }
}

#[test]
fn nothing_is_written_into_an_empty_folder_in_its_place() {
    // The world looks into that folder before the disk comes back.
    for end in ["/externaldata/step", "/file", "/features"] {
        goes_on_after(&[(end, 1, Fault::Empty)], 180 * MINUTE);
    }
}

#[test]
fn a_disk_that_goes_away_before_the_first_file_is_waited_for() {
    goes_on_after(&[("/documents", 0, Fault::Empty)], 5 * MINUTE);
}

#[test]
fn two_faults_in_one_export_are_two_waits() {
    goes_on_after(
        &[
            ("/externaldata/step", 1, Fault::Away),
            ("/features", 4, Fault::Full),
        ],
        5 * MINUTE,
    );
}

#[test]
fn the_disk_is_looked_at_less_and_less_often_but_every_minute() {
    let dir = tmp_dir("disk-looks");
    let world = World::new(&dir, 6 * MINUTE);
    let mut account = Faulty {
        inner: Account::new(&world.clock),
        world: &world,
        planned: vec![("/externaldata/step", 0, Fault::Full)],
    };
    run(&shapes_first(&dir), &world, &mut account);
    let looks = world.looks.borrow();
    let gaps: Vec<u64> = looks
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).as_secs())
        .collect();
    assert_eq!(gaps, [10, 20, 40, 60, 60, 60, 60, 60]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stop_works_at_once_during_the_wait_and_a_later_export_goes_on() {
    for fault in [Fault::Full, Fault::Away, Fault::Empty, Fault::Silent] {
        for end in ["/externaldata/step", "/features"] {
            let dir = tmp_dir("disk-stop");
            let world = World::new(&dir, 100_000 * MINUTE);
            world.stop_after.set(Some(Duration::from_secs(95)));
            let mut account = Faulty {
                inner: Account::new(&world.clock),
                world: &world,
                planned: vec![(end, 2, fault)],
            };
            let opts = shapes_first(&dir);
            let first = run(&opts, &world, &mut account);
            assert!(first.summary.stopped, "{fault:?}");
            assert_eq!(first.summary.failed, 0, "{fault:?}");
            let since = world.clock.monotonic() - world.stopped_at.get().unwrap();
            assert!(since < Duration::from_secs(1), "{fault:?}: {since:?}");
            assert_eq!(*world.waits.borrow(), [fault.kind()]);

            // Looks first that nothing was written where the disk was.
            world.repair();
            *world.wait.borrow_mut() = None;
            world.stop_after.set(None);
            *world.cancel.borrow_mut() = Arc::default();
            // The next start of the app removes these. Here it is the same process.
            for entry in std::fs::read_dir(&world.out).unwrap() {
                let path = entry.unwrap().path();
                if path.to_str().unwrap().contains(".tmp-") {
                    std::fs::remove_file(path).unwrap();
                }
            }
            let second = run(&opts, &world, &mut account);
            assert!(second.summary.halted.is_none(), "{fault:?}");
            assert_eq!(second.summary.failed, 0, "{fault:?}");
            assert_complete(&dir);
            assert_eq!(progress(&dir), untroubled(), "{fault:?}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

/// With everything switched on, the disk fails after one request, whichever it is.
#[test]
fn a_fault_at_any_request_costs_no_file_and_saves_none_twice() {
    let faults = [Fault::Full, Fault::Away, Fault::Empty, Fault::Silent];
    let mut step = 0;
    loop {
        let dir = tmp_dir("disk-any");
        let world = World::new(&dir, 3 * MINUTE);
        let opts = everything(&dir);
        let mut account = Faulty {
            inner: arriving_tests::account(dir.join("out"), true),
            world: &world,
            planned: vec![("", step, faults[step % 4])],
        };
        account.inner.start_run();
        let at = format!("{:?} after request {step}", faults[step % 4]);
        let first = run(&opts, &world, &mut account).summary;
        assert!(first.halted.is_none(), "{at}: {:?}", first.halted);
        assert_eq!(first.failed, 0, "{at}");
        let happened = account.planned.is_empty();
        if world.fault.get().is_some() {
            // Nothing had to be written after it. The next export finds nothing wrong.
            world.repair();
            account.inner.start_run();
            let second = run(&opts, &world, &mut account).summary;
            assert_eq!(second.failed, 0, "{at}");
        }
        let names = all_on_tests::files_below(&dir.join("out"));
        let odd: Vec<&String> = names
            .iter()
            .filter(|name| name.contains("(2)") || name.contains(disk::MARKER))
            .collect();
        assert!(odd.is_empty(), "{at}: {odd:?}");
        all_on_tests::check(&account.inner, &opts, &at);
        std::fs::remove_dir_all(dir).unwrap();
        if !happened {
            break;
        }
        // Not a multiple of 4, so each kind of fault has its turn.
        step += 3;
    }
    assert!(step > 30, "only {step} requests");
}

/// A complete backup in `dir/out` that was made in another folder, so an export into it has to
/// rewrite its lists before it reads them.
fn moved_backup(dir: &Path) {
    let first = dir.join("first");
    std::fs::create_dir(&first).unwrap();
    let world = World::new(&first, MINUTE);
    let made = run(
        &shapes_first(&first),
        &world,
        &mut Account::new(&world.clock),
    );
    assert_eq!(
        (made.summary.saved, made.summary.failed),
        (4 * DOCUMENTS, 0)
    );
    std::fs::rename(first.join("out"), dir.join("out")).unwrap();
}

#[test]
fn a_disk_that_is_full_when_an_export_begins_costs_no_list() {
    let dir = tmp_dir("disk-begin");
    moved_backup(&dir);
    let world = World::new(&dir, 5 * MINUTE);
    world.begin(Fault::Full);
    let mut account = Faulty {
        inner: Account::new(&world.clock),
        world: &world,
        planned: Vec::new(),
    };
    let s = run(&shapes_first(&dir), &world, &mut account).summary;
    assert!(s.halted.is_none(), "{:?}", s.halted);
    assert_eq!((s.saved, s.skipped, s.failed), (0, 4 * DOCUMENTS, 0));
    assert_eq!(*world.waits.borrow(), ["disk_full"]);
    assert_complete(&dir);
    assert_eq!(progress(&dir), untroubled());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stop_works_also_while_an_export_waits_to_begin() {
    let dir = tmp_dir("disk-begin-stop");
    moved_backup(&dir);
    let before = std::fs::read(dir.join("out/state.json")).unwrap();
    let world = World::new(&dir, 100_000 * MINUTE);
    world.stop_after.set(Some(Duration::from_secs(95)));
    world.begin(Fault::Full);
    let mut account = Account::new(&world.clock);
    let s = run(&shapes_first(&dir), &world, &mut account).summary;
    world.repair();
    assert!(s.stopped && s.halted.is_none());
    assert_eq!((s.saved, s.failed), (0, 0));
    assert!(account.asked.is_empty(), "{:?}", account.asked);
    assert_eq!(std::fs::read(dir.join("out/state.json")).unwrap(), before);
    assert!(!dir.join("out").join(disk::MARKER).exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_list_is_kept_only_after_the_beginning_and_said_when_it_stays_unwritten() {
    let dir = tmp_dir("disk-kept");
    let opts = shapes_first(&dir);
    let state_file = opts.state_file.clone().unwrap();
    let (out, away) = (&opts.out_dir, dir.join("away"));
    std::fs::create_dir(out).unwrap();
    std::fs::write(&state_file, "[1]").unwrap();
    let free = |_: &Path| Ok(PLENTY);
    let _watching = disk::watch(&opts, None, &|_| {}, &Arc::default()).unwrap();

    std::fs::rename(out, &away).unwrap();
    assert!(atomic_write(&state_file, b"[1,2]").is_err());
    assert!(!disk::unwritten());
    disk::started();
    atomic_write(&state_file, b"[1,2]").unwrap();
    atomic_write(&state_file, b"[1,2,3]").unwrap();
    assert!(disk::unwritten() && !disk::finish(&free));
    assert!(!out.exists());

    std::fs::rename(&away, out).unwrap();
    assert!(disk::finish(&free) && !disk::unwritten());
    assert_eq!(std::fs::read(&state_file).unwrap(), b"[1,2,3]");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_used_up_quota_is_a_full_disk_only_for_an_export_that_waits() {
    let dir = tmp_dir("disk-quota");
    let opts = shapes_first(&dir);
    std::fs::create_dir(&opts.out_dir).unwrap();
    let code = if cfg!(target_os = "linux") { 122 } else { 69 };
    let error = bundle::save_error(std::io::Error::from_raw_os_error(code));
    assert_eq!(disk::trouble(&error), None);
    assert_eq!(disk::halt_reason(&error), None);
    let _watching = disk::watch(&opts, None, &|_| {}, &Arc::default()).unwrap();
    assert_eq!(disk::trouble(&error), Some(disk::FULL));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_the_folder_of_this_export_is_the_right_one() {
    let dir = tmp_dir("disk-same");
    let opts = shapes_first(&dir);
    std::fs::create_dir(&opts.out_dir).unwrap();
    let progress = opts.out_dir.join("state.json");
    let marker = opts.out_dir.join(disk::MARKER);
    let free = |_: &Path| Ok(PLENTY);
    std::fs::write(&progress, r#"[{"of": "this export"}]"#).unwrap();

    let watching = disk::watch(&opts, None, &|_| {}, &Arc::default()).unwrap();
    assert!(marker.is_file());
    assert_eq!(disk::look(&free), Ok(()));
    // A copy that is older, or the backup of another export.
    std::fs::write(&progress, r#"[{"of": "another export"}]"#).unwrap();
    assert_eq!(disk::look(&free), Err(disk::UNAVAILABLE));
    std::fs::remove_file(&marker).unwrap();
    assert_eq!(disk::look(&free), Err(disk::UNAVAILABLE));
    assert!(!marker.exists());
    // Only the marker was tidied away: the progress says that it is the same folder.
    std::fs::write(&progress, r#"[{"of": "this export"}]"#).unwrap();
    assert_eq!(disk::look(&free), Ok(()));
    assert!(marker.is_file());
    // The marker of another export.
    std::fs::write(&marker, "another").unwrap();
    assert_eq!(disk::look(&free), Err(disk::UNAVAILABLE));
    drop(watching);
    assert!(marker.is_file(), "the marker of another export was removed");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn without_waiting_there_is_no_marker_and_nothing_is_kept() {
    let dir = tmp_dir("disk-off");
    let mut opts = shapes_first(&dir);
    opts.wait_for_allowance = false;
    std::fs::create_dir(&opts.out_dir).unwrap();
    let _watching = disk::watch(&opts, None, &|_| {}, &Arc::default()).unwrap();
    assert!(!disk::watched());
    assert!(!opts.out_dir.join(disk::MARKER).exists());
    let missing = dir.join("not there/list.json");
    assert!(atomic_write(&missing, b"[]").is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_folder_that_never_answers_in_the_middle_of_the_export_is_waited_for() {
    // A shape, a drawing, an uploaded file, and a history.
    for end in [
        "/externaldata/step",
        "/externaldata/pdf",
        "/file",
        "/features",
    ] {
        goes_on_after(&[(end, 2, Fault::Silent)], 20 * MINUTE);
    }
}

#[test]
fn a_silent_folder_and_then_a_full_disk_are_two_waits() {
    goes_on_after(
        &[
            ("/externaldata/step", 1, Fault::Silent),
            ("/features", 4, Fault::Full),
        ],
        5 * MINUTE,
    );
}

#[test]
fn only_one_look_hangs_however_long_the_folder_is_silent() {
    let dir = tmp_dir("disk-one-look");
    let world = World::new(&dir, 600 * MINUTE);
    let mut account = Faulty {
        inner: Account::new(&world.clock),
        world: &world,
        planned: vec![("/externaldata/step", 2, Fault::Silent)],
    };
    let s = run(&shapes_first(&dir), &world, &mut account).summary;
    assert_eq!((s.saved, s.failed), (4 * DOCUMENTS, 0));
    let folder = world.folder.borrow_mut().take().unwrap();
    let (looks, hung) = folder.seen();
    // No other look even began in all that time.
    assert_eq!((looks, hung), (1, 1));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Stop comes while the export waits for the answer to a look, and not between two looks.
#[test]
fn stop_works_within_about_a_second_during_a_look_that_hangs() {
    let dir = tmp_dir("disk-stop-look");
    let world = World::new(&dir, 100_000 * MINUTE);
    // Longer than this test may take.
    world.patience.set(10 * MINUTE);
    let mut account = Faulty {
        inner: Account::new(&world.clock),
        world: &world,
        planned: vec![("/externaldata/step", 2, Fault::Silent)],
    };
    let opts = shapes_first(&dir);
    world.press_stop.set(Some(Duration::from_millis(500)));
    let first = run(&opts, &world, &mut account).summary;
    let pressed = world.pressed.lock().unwrap().take();
    let took = pressed.map(|at| at.elapsed());
    assert!(first.stopped && first.halted.is_none());
    assert_eq!(first.failed, 0);
    let took = took.expect("the export ended before Stop");
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert!(world.unwritten.get(), "it was not said");
    // Stop is no wait, so the window does not ask for the disk.
    assert!(world.waits.borrow().is_empty());

    world.repair();
    assert!(!dir.join("out").join(disk::MARKER).exists());
    *world.cancel.borrow_mut() = Arc::default();
    world.unwritten.set(false);
    let second = run(&opts, &world, &mut account).summary;
    assert!(second.halted.is_none() && !world.unwritten.get());
    assert_eq!(second.failed, 0);
    assert_complete(&dir);
    assert_eq!(progress(&dir), untroubled());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_answer_that_comes_too_late_is_dropped() {
    let dir = tmp_dir("disk-late");
    let opts = shapes_first(&dir);
    let (out, away) = (&opts.out_dir, dir.join("away"));
    std::fs::create_dir(out).unwrap();
    std::fs::write(out.join("state.json"), "[1]").unwrap();
    let free = |_: &Path| Ok(PLENTY);
    let watching = disk::watch(&opts, None, &|_| {}, &Arc::default()).unwrap();
    disk::started();

    let folder = Folder::begin(SHORT);
    folder.hang();
    assert_eq!(disk::blocked(&free), Some(disk::UNAVAILABLE));
    assert!(disk::silent());
    // Kept, and not written by the thread that hangs.
    atomic_write(&out.join("state.json"), b"[1,2]").unwrap();
    assert!(disk::unwritten());
    // Another folder takes its place, and only then the look comes back.
    std::fs::rename(out, &away).unwrap();
    std::fs::create_dir(out).unwrap();
    slow::end();
    answered(out);
    assert_eq!(disk::blocked(&free), Some(disk::UNAVAILABLE));
    assert_eq!(disk::look(&free), Err(disk::UNAVAILABLE));
    assert_eq!(std::fs::read_dir(out).unwrap().count(), 0);

    std::fs::remove_dir(out).unwrap();
    std::fs::rename(&away, out).unwrap();
    assert_eq!(disk::look(&free), Ok(()));
    assert_eq!(disk::blocked(&free), None);
    assert!(!disk::unwritten());
    assert_eq!(std::fs::read(out.join("state.json")).unwrap(), b"[1,2]");
    drop(watching);
    assert!(!out.join(disk::MARKER).exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn lists_left_out_at_the_end_are_said_also_when_the_folder_answers_again() {
    let dir = tmp_dir("disk-left-out");
    let opts = shapes_first(&dir);
    std::fs::create_dir(&opts.out_dir).unwrap();
    let watching = disk::watch(&opts, None, &|_| {}, &Arc::default()).unwrap();
    disk::started();
    assert!(disk::answers() && !disk::unwritten());

    Folder::begin(SHORT).hang();
    assert!(!disk::answers());
    slow::end();
    answered(&opts.out_dir);
    // The page can be written now, but the lists before it were not.
    assert!(disk::answers() && !disk::silent());
    assert!(disk::unwritten());
    drop(watching);
    std::fs::remove_dir_all(dir).unwrap();
}

/// The disk is full, and then a look at it hangs while the person presses Stop. That look was
/// ended, so nobody is asked to connect a disk.
#[test]
fn a_look_that_stop_ends_does_not_change_what_the_export_waits_for() {
    /// The free space of a full disk. At the second look during the wait, the folder goes silent.
    struct Person {
        looks: Cell<usize>,
        cancel: Arc<AtomicBool>,
    }
    impl Person {
        fn free(&self) -> std::io::Result<u64> {
            let full = fault::FULL.with(Cell::get);
            if full {
                self.looks.set(self.looks.get() + 1);
                if self.looks.get() == 2 {
                    // Longer than this test may take, so only Stop ends the next look.
                    Folder::begin(10 * MINUTE).hang();
                    let cancel = self.cancel.clone();
                    thread::spawn(move || {
                        thread::sleep(Duration::from_millis(300));
                        cancel.store(true, Ordering::Relaxed);
                    });
                }
            }
            Ok(if full { 4096 } else { PLENTY })
        }
    }
    let dir = tmp_dir("disk-full-stop");
    let world = World::new(&dir, 100_000 * MINUTE);
    let person = Person {
        looks: Cell::new(0),
        cancel: world.cancel.borrow().clone(),
    };
    let mut account = Faulty {
        inner: Account::new(&world.clock),
        world: &world,
        planned: vec![("/externaldata/step", 2, Fault::Full)],
    };
    let opts = shapes_first(&dir);
    let events = |event: Event| {
        if let Event::Overview(view) = event {
            world.sees(&view);
        }
    };
    let confirm = |_: usize| true;
    let source = Source::Owned(&confirm);
    let free = |_: &Path| person.free();
    let cancel = person.cancel.clone();
    let began = Instant::now();
    let s = export_source(source, &opts, &events, cancel, &mut account, &world, &free).unwrap();
    assert!(began.elapsed() < MINUTE);
    assert!(s.stopped && s.failed == 0);
    assert!(person.looks.get() >= 2);
    assert_eq!(*world.waits.borrow(), ["disk_full"]);
    slow::end();
    answered(&opts.out_dir);
    world.repair();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_slow_folder_is_not_taken_for_a_lost_one() {
    /// Before one request, the disk has gone to sleep, and takes a while to wake up.
    struct Sleepy<'a, T>(T, &'a Folder, usize);
    impl<T: Transport> Transport for Sleepy<'_, T> {
        fn download_origin(
            &mut self,
            origin: &str,
            path: &str,
            output: &mut dyn Sink,
        ) -> Result<Response, String> {
            if path.ends_with("/externaldata/step") {
                self.2 += 1;
                if self.2 == 3 {
                    self.1.delay(Duration::from_millis(1500));
                }
            }
            self.0.download_origin(origin, path, output)
        }
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            self.0.call(method, path, query, body, binary)
        }
    }
    let dir = tmp_dir("disk-slow");
    let world = World::new(&dir, MINUTE);
    let folder = Folder::begin(MINUTE);
    let faulty = Faulty {
        inner: Account::new(&world.clock),
        world: &world,
        planned: Vec::new(),
    };
    let mut account = Sleepy(faulty, &folder, 0);
    let began = Instant::now();
    let s = run(&shapes_first(&dir), &world, &mut account).summary;
    assert!(began.elapsed() >= Duration::from_millis(1500));
    assert!(account.2 >= 3);
    slow::end();
    assert_eq!((s.saved, s.failed), (4 * DOCUMENTS, 0));
    assert!(world.waits.borrow().is_empty() && !world.unwritten.get());
    assert_complete(&dir);
    assert_eq!(progress(&dir), untroubled());
    std::fs::remove_dir_all(dir).unwrap();
}

/// Hangs in the output folder until the sender goes, as an earlier export can.
fn hang(opts: &Options) -> std::sync::mpsc::Sender<()> {
    let helper = helper::Helper::of(&opts.out_dir);
    let never = || false;
    // Its thread runs before a look has only a short time.
    assert_eq!(helper.ask(MINUTE, &never, || ()), Some(()));
    let (go, hangs) = std::sync::mpsc::channel::<()>();
    let look = move || {
        let _ = hangs.recv();
    };
    assert_eq!(helper.ask(SHORT, &never, look), None);
    go
}

#[test]
fn stop_ends_the_wait_for_a_folder_that_never_answers() {
    let dir = tmp_dir("disk-silent-begin");
    let opts = shapes_first(&dir);
    let world = World::new(&dir, MINUTE);
    // Only for the short time that it has for an answer.
    Folder::begin(SHORT);
    let go = hang(&opts);
    let mut account = Account::new(&world.clock);
    let free = |_: &Path| Ok(PLENTY);
    let source = Source::Links(&[]);
    let cancel = Arc::new(AtomicBool::new(false));
    let told = Cell::new(0);
    let events = |event: Event| {
        if matches!(event, Event::Step { text } if text.contains("does not answer")) {
            told.set(told.get() + 1);
            cancel.store(true, Ordering::SeqCst);
        }
    };
    let stop = cancel.clone();
    let begun = export_source(source, &opts, &events, stop, &mut account, &world, &free);
    assert_eq!(begun.unwrap_err(), "Export stopped.");
    assert_eq!(told.get(), 1);
    assert!(account.asked.is_empty() && !opts.out_dir.exists());
    drop(go);
    slow::end();
    answered(&opts.out_dir);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_export_begins_when_a_slow_folder_answers() {
    let dir = tmp_dir("disk-slow-begin");
    let opts = shapes_first(&dir);
    let world = World::new(&dir, MINUTE);
    // An earlier run was there.
    std::fs::create_dir_all(&opts.out_dir).unwrap();
    let go = hang(&opts);
    let began = Instant::now();
    // It has two seconds for an answer, and takes three.
    Folder::begin(Duration::from_secs(2));
    let late = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        drop(go);
    });
    let mut account = Account::new(&world.clock);
    let s = run(&opts, &world, &mut account).summary;
    assert!(began.elapsed() >= Duration::from_secs(3));
    late.join().unwrap();
    slow::end();
    assert_eq!((s.saved, s.failed), (4 * DOCUMENTS, 0));
    assert_complete(&dir);
    std::fs::remove_dir_all(dir).unwrap();
}
