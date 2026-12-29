//! A folder on a network drive can stop answering: a call into it then takes minutes, or never
//! comes back, and nothing can end it. The small looks at an output folder therefore run on a thread
//! of their own, and the one who asks waits for the answer only for a while.
//!
//! Each folder has one such thread. While a look hangs there, nothing else is asked of the folder,
//! so there is never a second thread that hangs in it. An answer that comes too late is dropped.
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU8, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

/// A disk that slept needs about 10 seconds. A folder that is silent for longer counts as away.
pub const ANSWERS_WITHIN: Duration = Duration::from_secs(20);
/// So long after Stop, the answer to a look that had begun before is still used.
const AFTER_STOP: Duration = Duration::from_secs(1);
/// How often Stop is looked at meanwhile.
const TICK: Duration = Duration::from_millis(100);

type Job = Box<dyn FnOnce() + Send>;

/// A look that nobody has given up.
const ASKED: u8 = 0;
const DONE: u8 = 1;
const GIVEN_UP: u8 = 2;

/// The thread that looks into one folder.
pub(crate) struct Helper {
    jobs: mpsc::Sender<Job>,
    /// Work that nobody waits for any more and that is not over yet.
    late: Arc<AtomicUsize>,
}

/// The helpers of the folders in use, and of those that do not answer.
static HELPERS: Mutex<Vec<(PathBuf, Arc<Helper>)>> = Mutex::new(Vec::new());

thread_local! {
    /// When the look on this thread last got something from the disk, for whoever waits for it.
    static HEARD: std::cell::RefCell<Option<Arc<Mutex<Option<Instant>>>>> =
        const { std::cell::RefCell::new(None) };
}

/// A long look got something from the disk, so it does not hang. Says nothing outside `ask_heard`.
pub(crate) fn heard() {
    HEARD.with_borrow(|heard| {
        if let Some(heard) = heard {
            *heard.lock().unwrap() = Some(Instant::now());
        }
    });
}

/// A reader that tells of every piece it gets.
pub(crate) struct Heard<R>(pub(crate) R);
impl<R: std::io::Read> std::io::Read for Heard<R> {
    fn read(&mut self, piece: &mut [u8]) -> std::io::Result<usize> {
        let read = self.0.read(piece)?;
        heard();
        Ok(read)
    }
}

impl Helper {
    /// The helper of this folder. An export that begins in a folder in which an earlier one hangs
    /// gets the same one.
    pub(crate) fn of(folder: &Path) -> Arc<Self> {
        let mut helpers = HELPERS.lock().unwrap();
        // The thread of a helper that goes ends by itself.
        helpers
            .retain(|(of, helper)| of == folder || helper.stuck() || Arc::strong_count(helper) > 1);
        if let Some((_, helper)) = helpers.iter().find(|(of, _)| of == folder) {
            return helper.clone();
        }
        let helper = Arc::new(Self::new());
        helpers.push((folder.to_path_buf(), helper.clone()));
        helper
    }

    fn new() -> Self {
        let (jobs, work) = mpsc::channel::<Job>();
        // Without a thread, `give` finds nobody at the other end and does the work itself.
        let _ = std::thread::Builder::new()
            .name("output folder".into())
            .spawn(move || {
                for job in work {
                    job();
                }
            });
        Self {
            jobs,
            late: Arc::default(),
        }
    }

    fn give(&self, job: Job) {
        if let Err(mpsc::SendError(job)) = self.jobs.send(job) {
            job();
        }
    }

    /// Whether something hangs in the folder at this moment.
    pub(crate) fn stuck(&self) -> bool {
        self.late.load(Ordering::SeqCst) > 0
    }

    /// What `look` finds, or None when the folder does not answer in time. A look that nobody waits
    /// for any more does not begin.
    pub(crate) fn ask<T: Send + 'static>(
        &self,
        limit: Duration,
        stopped: &dyn Fn() -> bool,
        look: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        self.ask_active(limit, stopped, &|| None, look)
    }

    /// Like `ask`, but data from a long read renews its time to answer.
    pub(crate) fn ask_active<T: Send + 'static>(
        &self,
        limit: Duration,
        stopped: &dyn Fn() -> bool,
        active: &dyn Fn() -> Option<Instant>,
        look: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        if self.stuck() {
            return None;
        }
        let state = Arc::new(AtomicU8::new(ASKED));
        let (answer, answers) = mpsc::channel();
        let (seen, late) = (state.clone(), self.late.clone());
        self.give(Box::new(move || {
            if seen.load(Ordering::SeqCst) == ASKED {
                // A look that breaks off gives no answer, but it hangs no longer.
                if let Ok(found) = catch_unwind(AssertUnwindSafe(look)) {
                    // Nobody may listen any more: then the answer is dropped here.
                    let _ = answer.send(found);
                }
            }
            if seen.swap(DONE, Ordering::SeqCst) == GIVEN_UP {
                late.fetch_sub(1, Ordering::SeqCst);
            }
        }));
        if let Some(found) = in_time_active(&answers, limit, stopped, active) {
            return Some(found);
        }
        // Counted before it is given up, so that the other side never takes away what is not there.
        self.late.fetch_add(1, Ordering::SeqCst);
        if state.swap(GIVEN_UP, Ordering::SeqCst) == DONE {
            // It came in this moment.
            self.late.fetch_sub(1, Ordering::SeqCst);
            return answers.try_recv().ok();
        }
        None
    }

    /// Like `ask`, for a look that can take long and calls `heard` while the disk delivers: only
    /// `limit` without anything from the disk counts as no answer.
    pub(crate) fn ask_heard<T: Send + 'static>(
        &self,
        limit: Duration,
        stopped: &dyn Fn() -> bool,
        look: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let last = Arc::new(Mutex::new(None));
        let told = last.clone();
        self.ask_active(limit, stopped, &|| *last.lock().unwrap(), move || {
            HEARD.set(Some(told));
            // Also after a look that breaks off: the next one has its own.
            let found = catch_unwind(AssertUnwindSafe(look));
            HEARD.set(None);
            found.unwrap_or_else(|broken| std::panic::resume_unwind(broken))
        })
    }

    /// The same for a folder in which an earlier look hangs: it gets the time to come back first.
    pub(crate) fn ask_again<T: Send + 'static>(
        &self,
        limit: Duration,
        stopped: &dyn Fn() -> bool,
        look: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        self.ask_again_active(limit, stopped, &|| None, look)
    }

    /// The same for a read that reports arriving data.
    pub(crate) fn ask_again_active<T: Send + 'static>(
        &self,
        limit: Duration,
        stopped: &dyn Fn() -> bool,
        active: &dyn Fn() -> Option<Instant>,
        look: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let until = Instant::now() + limit;
        while self.stuck() {
            if stopped() || Instant::now() >= until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.ask_active(limit, stopped, active, look)
    }

    /// Work that has to be done at some time, such as the removal of a file of our own. It is done
    /// when the folder answers again, and nobody waits for it.
    pub(crate) fn later(&self, work: impl FnOnce() + Send + 'static) {
        let late = self.late.clone();
        late.fetch_add(1, Ordering::SeqCst);
        self.give(Box::new(move || {
            let _ = catch_unwind(AssertUnwindSafe(work));
            late.fetch_sub(1, Ordering::SeqCst);
        }));
    }

    /// The same, but it is waited for while the folder answers. It counts as something that hangs
    /// only when it takes too long: the window may ask for this folder at the same time.
    pub(crate) fn last(
        &self,
        limit: Duration,
        stopped: &dyn Fn() -> bool,
        work: impl FnOnce() + Send + 'static,
    ) {
        let hangs = self.stuck();
        let state = Arc::new(AtomicU8::new(ASKED));
        let (done, over) = mpsc::channel();
        let (seen, late) = (state.clone(), self.late.clone());
        self.give(Box::new(move || {
            let _ = catch_unwind(AssertUnwindSafe(work));
            if seen.swap(DONE, Ordering::SeqCst) == GIVEN_UP {
                late.fetch_sub(1, Ordering::SeqCst);
            }
            let _ = done.send(());
        }));
        if !hangs && in_time(&over, limit, stopped).is_some() {
            return;
        }
        // Counted first, as in `ask`.
        self.late.fetch_add(1, Ordering::SeqCst);
        if state.swap(GIVEN_UP, Ordering::SeqCst) == DONE {
            self.late.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// The answer, if it comes within `limit`, and soon enough after a Stop. With a Stop that came before
/// the question, the folder still has the whole time: a disk that sleeps is not lost.
fn in_time<T>(
    answers: &mpsc::Receiver<T>,
    limit: Duration,
    stopped: &dyn Fn() -> bool,
) -> Option<T> {
    in_time_active(answers, limit, stopped, &|| None)
}

fn in_time_active<T>(
    answers: &mpsc::Receiver<T>,
    limit: Duration,
    stopped: &dyn Fn() -> bool,
    active: &dyn Fn() -> Option<Instant>,
) -> Option<T> {
    let mut until = Instant::now() + limit;
    let mut heard = stopped();
    let mut stop_by: Option<Instant> = None;
    loop {
        if let Some(at) = active() {
            until = until.max(at + limit);
        }
        let deadline = stop_by.map_or(until, |by| until.min(by));
        let left = deadline.saturating_duration_since(Instant::now());
        match answers.recv_timeout(left.min(TICK)) {
            Ok(found) => return Some(found),
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(mpsc::RecvTimeoutError::Timeout) if left.is_zero() => return None,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if !heard && stopped() {
            heard = true;
            stop_by = Some(Instant::now() + AFTER_STOP);
        }
    }
}

/// What `look` finds in this folder, or None when the folder does not answer within 20 seconds, or
/// soon after `stopped` says so. For a window that must not hang with a network folder. At most one
/// look hangs in a folder, also beside an export into it.
pub fn look_into<T: Send + 'static>(
    folder: &Path,
    stopped: &dyn Fn() -> bool,
    look: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    // An export knows its folder in this form.
    let folder = crate::output_folder(folder).unwrap_or_else(|_| folder.to_path_buf());
    Helper::of(&folder).ask(ANSWERS_WITHIN, stopped, look)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_that_hears_from_the_disk_may_take_longer_than_one_limit() {
        let helper = Helper::new();
        let limit = Duration::from_millis(400);
        let began = Instant::now();
        let found = helper.ask_heard(limit, &|| false, || {
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(50));
                heard();
            }
            7
        });
        assert_eq!(found, Some(7));
        assert!(began.elapsed() > limit * 2);
        // The next look has to be heard from itself.
        let (release, held) = mpsc::channel::<()>();
        let silent = helper.ask_heard(limit, &|| false, move || held.recv().is_ok());
        assert_eq!(silent, None);
        drop(release);
    }
    use std::sync::atomic::AtomicBool;

    const SHORT: Duration = Duration::from_millis(50);
    const LONG: Duration = Duration::from_secs(30);

    fn never() -> bool {
        false
    }
    /// A look that hangs until the sender goes.
    fn hangs(work: mpsc::Receiver<()>) -> impl FnOnce() -> usize + Send {
        move || {
            let _ = work.recv();
            1
        }
    }
    fn wait_for(what: impl Fn() -> bool) {
        let began = Instant::now();
        while !what() {
            assert!(began.elapsed() < LONG, "it did not happen");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn an_answer_comes_back_and_a_slow_one_too() {
        let helper = Helper::new();
        assert_eq!(helper.ask(LONG, &never, || 7), Some(7));
        let slow = || {
            std::thread::sleep(Duration::from_millis(300));
            8
        };
        assert_eq!(helper.ask(LONG, &never, slow), Some(8));
        assert!(!helper.stuck());
    }

    #[test]
    fn while_one_look_hangs_no_other_begins_and_its_answer_is_dropped() {
        let helper = Helper::new();
        // The thread runs before a look has only a short time.
        assert_eq!(helper.ask(LONG, &never, || 0), Some(0));
        let (go, work) = mpsc::channel();
        assert_eq!(helper.ask(SHORT, &never, hangs(work)), None);
        assert!(helper.stuck());
        let began = Arc::new(AtomicBool::new(false));
        let theirs = began.clone();
        let asked = Instant::now();
        let other = helper.ask(LONG, &never, move || theirs.store(true, Ordering::SeqCst));
        assert_eq!(other, None);
        assert!(
            asked.elapsed() < LONG / 2,
            "it waited for the one that hangs"
        );
        drop(go);
        wait_for(|| !helper.stuck());
        assert!(!began.load(Ordering::SeqCst));
        // Not the late answer of the first one.
        assert_eq!(helper.ask(LONG, &never, || 2), Some(2));
    }

    #[test]
    fn stop_ends_the_wait_for_an_answer_within_about_a_second() {
        let helper = Helper::new();
        let (go, work) = mpsc::channel();
        let began = Instant::now();
        let stopped = || began.elapsed() > SHORT;
        assert_eq!(helper.ask(LONG, &stopped, hangs(work)), None);
        assert!(began.elapsed() < Duration::from_secs(5));
        drop(go);
        wait_for(|| !helper.stuck());
        // A look that begins after Stop has its time.
        let slow = || std::thread::sleep(Duration::from_millis(1300));
        assert_eq!(helper.ask(LONG, &|| true, slow), Some(()));
    }

    #[test]
    fn work_that_has_to_be_done_is_done_when_the_folder_answers_again() {
        let helper = Helper::new();
        // The thread runs before a look has only a short time.
        assert_eq!(helper.ask(LONG, &never, || 0), Some(0));
        let (go, work) = mpsc::channel();
        assert_eq!(helper.ask(SHORT, &never, hangs(work)), None);
        let done = Arc::new(AtomicUsize::new(0));
        for last in [false, true] {
            let theirs = done.clone();
            let work = move || {
                theirs.fetch_add(1, Ordering::SeqCst);
            };
            if last {
                helper.last(LONG, &never, work);
            } else {
                helper.later(work);
            }
        }
        assert_eq!(done.load(Ordering::SeqCst), 0);
        drop(go);
        assert_eq!(helper.ask_again(LONG, &never, || 3), Some(3));
        assert_eq!(done.load(Ordering::SeqCst), 2);
        let theirs = done.clone();
        helper.last(LONG, &never, move || {
            theirs.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(done.load(Ordering::SeqCst), 3);
        assert!(!helper.stuck());
    }

    #[test]
    fn the_last_work_of_an_export_does_not_make_a_good_folder_look_silent() {
        let helper = Helper::new();
        let (go, hold) = mpsc::channel::<()>();
        let (begun, begins) = mpsc::channel();
        std::thread::scope(|threads| {
            let last = threads.spawn(|| {
                helper.last(LONG, &never, move || {
                    let _ = begun.send(());
                    let _ = hold.recv();
                });
            });
            begins.recv().unwrap();
            // The window asks in this moment, and is not told that the folder is away.
            assert!(!helper.stuck());
            drop(go);
            assert_eq!(helper.ask(LONG, &never, || 4), Some(4));
            last.join().unwrap();
        });
        assert!(!helper.stuck());
    }

    #[test]
    fn last_work_that_takes_too_long_counts_until_it_is_done() {
        let helper = Helper::new();
        let (go, hold) = mpsc::channel::<()>();
        helper.last(SHORT, &never, move || {
            let _ = hold.recv();
        });
        assert!(helper.stuck());
        assert_eq!(helper.ask(LONG, &never, || 5), None);
        drop(go);
        wait_for(|| !helper.stuck());
        assert_eq!(helper.ask(LONG, &never, || 5), Some(5));
    }

    #[test]
    fn a_look_that_breaks_off_does_not_make_the_folder_silent_for_good() {
        fn breaks() -> usize {
            // Without the usual lines about it in the output of the tests.
            std::panic::resume_unwind(Box::new(()))
        }
        let helper = Helper::new();
        assert_eq!(helper.ask(LONG, &never, breaks), None);
        helper.last(LONG, &never, || {
            breaks();
        });
        helper.later(|| {
            breaks();
        });
        assert_eq!(helper.ask_again(LONG, &never, || 6), Some(6));
        assert!(!helper.stuck());
    }

    #[test]
    fn a_folder_that_hangs_keeps_its_helper_for_the_next_export() {
        let folder = Path::new("a folder of this test only");
        let (go, work) = mpsc::channel();
        let first = Helper::of(folder);
        // The thread runs before a look has only a short time.
        assert_eq!(first.ask(LONG, &never, || 0), Some(0));
        assert_eq!(first.ask(SHORT, &never, hangs(work)), None);
        drop(first);
        Helper::of(Path::new("another folder of this test"));
        assert!(Helper::of(folder).stuck());
        drop(go);
        wait_for(|| !Helper::of(folder).stuck());
    }
}
