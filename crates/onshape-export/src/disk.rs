use super::*;
use helper::Helper;

/// Warn below 1 GiB; this is a cushion, not an estimate of the export size.
pub const LOW_SPACE: u64 = 1024 * 1024 * 1024;
pub(crate) const FULL: &str = "The output disk is full. The export stopped; finished files are kept. Free some space or choose another folder, then run the export again.";

pub(crate) const UNAVAILABLE: &str = "The output folder is no longer available. The export stopped; finished files are kept. Reconnect the disk or network folder, then run the export again.";

pub(crate) const UNWRITABLE: &str = "Nothing can be written into the output folder. The export stopped; finished files are kept. Check the folder's permissions or choose another folder, then run the export again.";

/// What an export says that cannot begin yet.
pub const NOT_ANSWERING: &str = "The output folder does not answer. Check the disk, or the connection to the network folder. The export begins when the folder answers.";

/// The error of a folder that does not answer in time.
fn no_answer() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::TimedOut, UNAVAILABLE)
}

/// Whether the folder was silent. A network drive can also say so by itself.
fn silence(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::TimedOut
}

/// How long the folder has for an answer.
fn limit() -> Duration {
    #[cfg(test)]
    if let Some(folder) = slow::folder() {
        return folder.limit;
    }
    helper::ANSWERS_WITHIN
}

/// Whether a new file can still be made in the folder.
pub(crate) fn writable(folder: &Path) -> bool {
    let probe = folder.join(".lifeboat-write-test");
    let made = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(probe);
    made
}

/// The folder is not there. An export that waits for its disk has asked [`trouble`] before.
pub(crate) fn gone(folder: &Path) -> Option<&'static str> {
    (!watched() && !folder.is_dir()).then_some(UNAVAILABLE)
}

/// The same for a folder that takes no file.
pub(crate) fn unwritable(folder: &Path) -> Option<&'static str> {
    (!watched() && !writable(folder)).then_some(UNWRITABLE)
}

pub(crate) fn halt_reason(error: &str) -> Option<&'static str> {
    if is_full(error) {
        Some(FULL)
    } else if error == UNAVAILABLE {
        Some(UNAVAILABLE)
    } else if error == UNWRITABLE {
        Some(UNWRITABLE)
    } else {
        None
    }
}

pub(crate) fn is_full(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    error.contains("disk is full")
        || error.contains("disk full")
        || error.contains("no space left")
        || error.contains("os error 28)")
        || (cfg!(windows)
            && ["os error 112)", "os error 39)"]
                .iter()
                .any(|code| error.contains(code)))
}

pub(crate) fn check(
    path: &Path,
    probe: &dyn Fn(&Path) -> std::io::Result<u64>,
    events: &dyn Fn(Event),
    warn: bool,
) -> Result<(), String> {
    // An export that waits for its disk looks before each request: see `Fetcher::disk_ready`.
    if !warn && watched() {
        return Ok(());
    }
    match probe(path) {
        Ok(0) => Err(FULL.into()),
        Ok(bytes) if warn && bytes < LOW_SPACE => {
            events(Event::Step { text: "Warning: the output folder has less than 1 GiB of free space. The export may fill the disk. Free some space or choose another folder if you expect a large export.".into() });
            Ok(())
        }
        // The export waits for the folder before its first request, and says so then.
        Err(e) if warn && !(watched() && silence(&e)) => {
            events(Event::Step { text: format!("Warning: could not check free space in the output folder ({e}). Check that the disk has room for the export.") });
            Ok(())
        }
        _ => Ok(()),
    }
}

/// So much must be free before an export that met a full disk goes on. Less would stop it again
/// after a few files.
pub(crate) const RESUME_SPACE: u64 = 512 * 1024 * 1024;

/// A small file in the output folder while an export that waits runs, with a word of that run. An
/// empty mount point, or another disk at the same place, does not have it.
pub(crate) const MARKER: &str = ".lifeboat-running";

/// How long a wait takes at least, when nothing was saved since the one before it: a disk that
/// fails again and again must not use up what Onshape allows.
const AT_LEAST: [u64; 4] = [0, 60, 600, 1800];

thread_local! {
    /// The output folder of the export on this thread, while it waits for a disk to come back. None
    /// with waiting off: then a disk that fails ends the export, as before.
    static WATCH: std::cell::RefCell<Option<Watch>> = const { std::cell::RefCell::new(None) };
}

/// The folder that this run saves into, and what tells it from another one at the same place. The
/// thread that looks has it too.
struct Place {
    out_dir: PathBuf,
    state_file: Option<PathBuf>,
    /// What the marker of this run says.
    token: String,
    /// Last bytes read from the progress file during the current look.
    reading: Mutex<Option<std::time::Instant>>,
    /// Checksums of every version of the progress file that this run read or wrote.
    written: Mutex<HashSet<[u8; 32]>>,
    /// There was a progress file, or this run has written one.
    landed: AtomicBool,
}

struct Watch {
    place: Arc<Place>,
    /// Does the small looks at the folder, because each of them can hang.
    helper: Arc<Helper>,
    /// Stop was pressed.
    cancel: Arc<AtomicBool>,
    /// The lock on the progress file, which has to be taken again on a disk that was away.
    lock: Option<std::fs::File>,
    locks: bool,
    lock_again: bool,
    /// Our own lists that could not be written: the latest content of each, in their order.
    kept: Vec<(PathBuf, Vec<u8>)>,
    /// Files without a note, to be removed when the disk is back.
    leftovers: Vec<PathBuf>,
    trouble: Option<&'static str>,
    /// At the end, the last lists or the page were left out, because the folder did not answer.
    left_out: bool,
    /// Waits in a row without a saved file, and how many of them were for a full disk.
    faults: usize,
    full: u32,
    needed: u64,
    /// A wait is just over, so a file that was open before it may still fail once.
    just_back: bool,
    /// The lists are still to be read. Nothing is kept for later meanwhile: what is read next would
    /// be the old content, and that would then replace the new one.
    starting: bool,
}

#[derive(PartialEq)]
enum Progress {
    /// Kept somewhere else, or nowhere: it says nothing about the output folder.
    Outside,
    NotYet,
    /// Ours, but any run could have written it: nothing is in it.
    Empty,
    Own,
    Other,
}

fn checksum(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// A word that no other run has.
fn token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let part = || {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "{:016x}{:016x}-{}-{now}",
        part(),
        part(),
        std::process::id()
    )
}

impl Place {
    fn marker(&self) -> PathBuf {
        self.out_dir.join(MARKER)
    }

    fn mark(&self) -> std::io::Result<()> {
        use std::io::Write;
        let path = self.marker();
        let written = std::fs::File::create(&path).and_then(|mut file| {
            file.write_all(self.token.as_bytes())?;
            file.sync_all()
        });
        if written.is_err() {
            let _ = std::fs::remove_file(path);
        }
        written
    }

    /// Where the progress file is in the output folder.
    fn progress_inside(&self) -> Option<&Path> {
        let path = self.state_file.as_deref()?;
        path.starts_with(&self.out_dir).then_some(path)
    }

    /// Read in pieces, so a disk that keeps delivering is not taken for a silent one.
    fn read_progress(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(path)?;
        read_progress(&mut file, &|| {
            *self.reading.lock().unwrap() = Some(std::time::Instant::now());
        })
    }

    fn progress(&self) -> Progress {
        let Some(path) = self.progress_inside() else {
            return Progress::Outside;
        };
        match self.read_progress(path) {
            Ok(bytes) if !self.knows(&bytes) => Progress::Other,
            Ok(bytes) if bytes.trim_ascii().len() <= 2 => Progress::Empty,
            Ok(_) => Progress::Own,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !self.landed() => {
                Progress::NotYet
            }
            Err(_) => Progress::Other,
        }
    }

    /// Whether the progress file had this content in this run.
    fn knows(&self, content: &[u8]) -> bool {
        let sum = checksum(content);
        self.written.lock().unwrap().contains(&sum)
    }

    fn know(&self, content: &[u8]) {
        let sum = checksum(content);
        self.written.lock().unwrap().insert(sum);
    }

    fn landed(&self) -> bool {
        self.landed.load(Ordering::SeqCst)
    }

    /// Whether the folder at this place is the one this run saves into.
    fn in_place(&self) -> bool {
        match std::fs::read(self.marker()) {
            Ok(found) if !found.is_empty() => return found == self.token.as_bytes(),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return false,
        }
        // Somebody tidied up, or the disk was pulled out before the marker was on it. The progress
        // of this run says as much.
        let own = self.progress() == Progress::Own;
        if own {
            let _ = self.mark();
        }
        own
    }

    /// Removes the marker, unless it is the one of another run.
    fn unmark(&self) {
        let path = self.marker();
        if std::fs::read(&path).is_ok_and(|found| found == self.token.as_bytes()) {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Whether this path belongs to the output folder. The progress file, and the lists beside it,
    /// can be in another folder.
    fn covers(&self, path: &Path) -> bool {
        let beside_progress = self
            .state_file
            .as_deref()
            .is_some_and(|state| state.parent() == path.parent());
        path.starts_with(&self.out_dir) || !beside_progress
    }
}

/// Each successful read renews the silence deadline; EOF and errors keep their usual meanings.
pub(crate) fn read_progress(
    reader: &mut dyn std::io::Read,
    active: &dyn Fn(),
) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut piece = [0; 64 * 1024];
    loop {
        match reader.read(&mut piece) {
            Ok(0) => return Ok(bytes),
            Ok(n) => {
                active();
                bytes.extend_from_slice(&piece[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

impl Watch {
    /// What `look` finds in the folder, or None when the folder does not answer.
    fn ask<T: Send + 'static>(&self, look: impl FnOnce(&Place) -> T + Send + 'static) -> Option<T> {
        *self.place.reading.lock().unwrap() = None;
        self.helper.ask_active(
            limit(),
            &|| self.stopped(),
            &|| *self.place.reading.lock().unwrap(),
            self.at(look),
        )
    }

    /// `look` at this folder, ready for the other thread.
    fn at<T: 'static>(
        &self,
        look: impl FnOnce(&Place) -> T + Send + 'static,
    ) -> impl FnOnce() -> T + Send + 'static {
        let place = self.place.clone();
        #[cfg(test)]
        let folder = slow::folder();
        move || {
            #[cfg(test)]
            if let Some(folder) = folder {
                folder.wait();
            }
            look(&place)
        }
    }

    fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Whether the folder at this place is the one this run saves into. One that does not answer
    /// counts as another.
    fn in_place(&self) -> bool {
        self.ask(Place::in_place).unwrap_or(false)
    }
}

/// Nothing that `work` calls may ask for the watch again.
fn with<T>(work: impl FnOnce(&mut Watch) -> T) -> Option<T> {
    WATCH.with(|slot| slot.borrow_mut().as_mut().map(work))
}

/// Holds the lock on the progress file, and with waiting on the watch over the output folder, for as
/// long as the export runs.
pub(crate) struct Watching {
    _lock: Option<std::fs::File>,
}

impl Drop for Watching {
    fn drop(&mut self) {
        let Some(mut watch) = WATCH.with(|slot| slot.borrow_mut().take()) else {
            return;
        };
        // A killed app cleans up nothing.
        #[cfg(test)]
        if fault::dead() {
            return;
        }
        let lock = watch.lock.take();
        // Closing a file can hang too. In a folder that does not answer, all of this is done when
        // it does, if the app still runs then.
        let end = watch.at(move |place| {
            place.unmark();
            drop(lock);
        });
        watch.helper.last(limit(), &|| watch.stopped(), end);
    }
}

/// Before anything else is done in the output folder of an export that waits: it begins when the
/// folder answers. One that was silent and is then not there is still away: it must not be made anew
/// on another disk. An error only after Stop.
pub(crate) fn reach(
    opts: &Options,
    events: &dyn Fn(Event),
    cancel: &AtomicBool,
) -> Result<(), String> {
    if !opts.wait_for_allowance {
        return Ok(());
    }
    let helper = Helper::of(&opts.out_dir);
    until_answered(events, cancel, |was_silent| {
        let folder = opts.out_dir.clone();
        // The export before this one may still hang there.
        helper
            .ask_again(limit(), &|| cancel.load(Ordering::Relaxed), move || {
                folder.is_dir()
            })
            .filter(|there| *there || !was_silent)
    })
    .map(|_| ())
    .ok_or_else(|| "Export stopped.".into())
}

/// Asks until the folder answers, and says once that it waits. None after Stop. A disk that needs
/// long to wake up must not end an export that goes on by itself after a restart. `ask` hears whether
/// the folder was silent before.
fn until_answered<T>(
    events: &dyn Fn(Event),
    cancel: &AtomicBool,
    ask: impl Fn(bool) -> Option<T>,
) -> Option<T> {
    let mut told = false;
    loop {
        if let Some(answer) = ask(told) {
            return Some(answer);
        }
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if !told {
            events(Event::Step {
                text: NOT_ANSWERING.into(),
            });
            told = true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Begins to watch the output folder, unless waiting is off. A new export into a folder that takes
/// no file runs without a watch, so it ends at its first file: the person is still there. A folder
/// that does not answer is waited for, with an error only after Stop.
pub(crate) fn watch(
    opts: &Options,
    lock: Option<std::fs::File>,
    events: &dyn Fn(Event),
    cancel: &Arc<AtomicBool>,
) -> Result<Watching, String> {
    if !opts.wait_for_allowance {
        return Ok(Watching { _lock: lock });
    }
    let mut watch = Watch {
        place: Arc::new(Place {
            out_dir: opts.out_dir.clone(),
            state_file: opts.state_file.clone(),
            token: token(),
            reading: Mutex::default(),
            written: Mutex::default(),
            landed: AtomicBool::new(false),
        }),
        helper: Helper::of(&opts.out_dir),
        cancel: cancel.clone(),
        lock: None,
        locks: lock.is_some(),
        lock_again: false,
        kept: Vec::new(),
        leftovers: Vec::new(),
        trouble: None,
        left_out: false,
        faults: 0,
        full: 0,
        needed: 0,
        just_back: false,
        starting: true,
    };
    let begun = until_answered(events, cancel, |_| {
        let look = watch.at(|place| {
            if let Some(bytes) = place
                .progress_inside()
                .and_then(|p| place.read_progress(p).ok())
            {
                place.know(&bytes);
                place.landed.store(true, Ordering::SeqCst);
            }
            place.mark().is_ok() || place.progress() == Progress::Own
        });
        // The marker says the same each time, so a look that came too late does no harm.
        watch.helper.ask_again_active(
            limit(),
            &|| watch.stopped(),
            &|| *watch.place.reading.lock().unwrap(),
            look,
        )
    });
    match begun {
        Some(true) => {}
        Some(false) => return Ok(Watching { _lock: lock }),
        None => {
            // The marker may still be written, after the folder has come back.
            let end = watch.at(move |place| {
                place.unmark();
                drop(lock);
            });
            watch.helper.later(end);
            return Err("Export stopped.".into());
        }
    }
    watch.lock = lock;
    WATCH.with(|slot| *slot.borrow_mut() = Some(watch));
    Ok(Watching { _lock: None })
}

pub(crate) fn watched() -> bool {
    WATCH.with(|slot| slot.borrow().is_some())
}

/// The lists are read. From now on, one that cannot be written is kept until the disk is back.
pub(crate) fn started() {
    with(|watch| watch.starting = false);
}

/// Before anything is written at `path`: an error when the output folder is not there, or when
/// something else is in its place. With waiting off, always fine.
pub(crate) fn guard(path: &Path) -> std::io::Result<()> {
    if with(|watch| !watch.place.covers(path) || watch.in_place()).unwrap_or(true) {
        Ok(())
    } else {
        Err(std::io::Error::other(UNAVAILABLE))
    }
}

/// Whether a look at the folder hangs at this moment. Nothing is asked for this.
pub(crate) fn silent() -> bool {
    with(|watch| watch.helper.stuck()).unwrap_or(false)
}

/// Before a file that is open already is written: an error while the folder is known to be silent.
pub(crate) fn heard() -> std::io::Result<()> {
    if silent() {
        Err(std::io::Error::other(UNAVAILABLE))
    } else {
        Ok(())
    }
}

/// Whether the folder answers at all, also when it is not there. With waiting off, always true.
/// This is asked at the end. After a false, the last lists and the page are left out, and
/// [`unwritten`] knows it, also when the folder answers again right after.
pub(crate) fn answers() -> bool {
    let look = |place: &Place| {
        let _ = place.out_dir.metadata();
    };
    with(|watch| {
        let answered = watch.ask(look).is_some();
        watch.left_out |= !answered;
        answered
    })
    .unwrap_or(true)
}

/// Whether there is no folder at this place. One that does not answer is not there.
pub(crate) fn missing(folder: &Path) -> bool {
    let there = with(|watch| watch.ask(|place| place.out_dir.is_dir()).unwrap_or(false));
    !there.unwrap_or_else(|| folder.is_dir())
}

/// Closes and removes files at the end of the export. In a folder that does not answer, that is
/// done when it does, and the export ends without it.
pub(crate) fn close(work: impl FnOnce() + Send + 'static) {
    if !watched() {
        return work();
    }
    with(|watch| {
        let end = watch.at(move |_| work());
        watch.helper.last(limit(), &|| watch.stopped(), end);
    });
}

/// A temporary file that is not needed any more, in a folder that hangs: it is closed and removed
/// when the folder answers again.
pub(crate) fn put_off(file: Option<std::fs::File>, path: &Path) {
    with(|watch| {
        watch.leftovers.push(path.to_path_buf());
        let path = path.to_path_buf();
        watch.helper.later(move || {
            drop(file);
            let _ = std::fs::remove_file(path);
        });
    });
}

/// Before a finished file gets its name: an error while one of our lists still has to be written,
/// because nothing would note that file.
pub(crate) fn settled() -> std::io::Result<()> {
    match with(|watch| watch.trouble).flatten() {
        Some(reason) => Err(std::io::Error::other(reason)),
        None => Ok(()),
    }
}

/// Whether this person may not use more of a disk that has room for others.
fn over_quota(error: &str) -> bool {
    let code = if cfg!(windows) {
        "os error 1295)"
    } else if cfg!(target_os = "linux") {
        "os error 122)"
    } else {
        "os error 69)"
    };
    error.contains(code)
}

/// What is wrong with the disk, unless this error is only about one file. None with
/// waiting off.
pub(crate) fn trouble(error: &str) -> Option<&'static str> {
    if !watched() {
        return None;
    }
    // Also inside a longer message, such as one about a drawing.
    let said = [FULL, UNAVAILABLE, UNWRITABLE]
        .into_iter()
        .find(|reason| error.contains(reason));
    let named = said
        .or_else(|| halt_reason(error))
        .or_else(|| {
            error
                .contains("Could not save")
                .then(|| halt_reason(&bundle::save_error(error)))
                .flatten()
        })
        .or_else(|| over_quota(error).then_some(FULL));
    named.or_else(|| {
        // First whether it is the right folder: the next look writes into it.
        let takes_files = with(|watch| {
            watch.ask(|place| {
                (place.out_dir.is_dir() && place.in_place()).then(|| writable(&place.out_dir))
            })
        });
        match takes_files.flatten().flatten() {
            Some(true) => None,
            Some(false) => Some(UNWRITABLE),
            None => Some(UNAVAILABLE),
        }
    })
}

/// Notes trouble with the disk, so that the export waits before it goes on. False: the error is
/// about something else, or the export only begins, and then what failed is done once more.
pub(crate) fn report(error: &std::io::Error) -> bool {
    if with(|watch| watch.starting).unwrap_or(false) {
        return false;
    }
    let Some(reason) = trouble(&bundle::save_error(error)) else {
        return false;
    };
    with(|watch| {
        watch.trouble.get_or_insert(reason);
    });
    true
}

/// Keeps one of our own lists until the disk is back. False: the error is about something else.
pub(crate) fn keep(path: &Path, data: &[u8], error: &std::io::Error) -> bool {
    if !report(error) {
        return false;
    }
    with(|watch| {
        watch.kept.retain(|(kept, _)| kept != path);
        watch.kept.push((path.to_path_buf(), data.to_vec()));
    });
    true
}

/// Called before a file of our own gets its new content.
pub(crate) fn writing(path: &Path, data: &[u8]) {
    with(|watch| {
        if watch.place.state_file.as_deref() == Some(path) {
            watch.place.know(data);
        }
    });
}

/// It has that content now, so an older one that was kept is out of date.
pub(crate) fn wrote(path: &Path) {
    with(|watch| {
        if watch.place.state_file.as_deref() == Some(path) {
            watch.place.landed.store(true, Ordering::SeqCst);
        }
        watch.kept.retain(|(kept, _)| kept != path);
    });
}

/// A temporary file that could not be removed.
pub(crate) fn left(path: &Path, error: &std::io::Error) {
    with(|watch| {
        if error.kind() != std::io::ErrorKind::NotFound || !watch.in_place() {
            watch.leftovers.push(path.to_path_buf());
        }
    });
}

/// A file that has its name, while what belongs to it failed: it is saved once more, so this one is
/// removed when the disk is back. Nothing happens when the disk is not at fault.
pub(crate) fn undo(path: &Path, error: &str) {
    if let Some(reason) = trouble(error) {
        with(|watch| {
            watch.leftovers.push(path.to_path_buf());
            watch.trouble.get_or_insert(reason);
        });
    }
}

/// A new file is saved: the disk works.
pub(crate) fn saved(path: &Path) {
    with(|watch| {
        watch.leftovers.retain(|left| left != path);
        (watch.faults, watch.full) = (0, 0);
        watch.just_back = false;
    });
}

/// The size of a file that was just saved.
pub(crate) fn size_of(path: &Path, message: &str) -> Result<u64, String> {
    let file = path.to_path_buf();
    let size = |path: &Path| std::fs::metadata(path).map(|meta| meta.len());
    let found = match with(|watch| watch.ask(move |_| size(&file))) {
        Some(answer) => answer.unwrap_or_else(|| Err(no_answer())),
        None => size(path),
    };
    found.map_err(|error| {
        // An unanswered size check says nothing about a completed file's contents.
        // Wait or fail without scheduling that file for removal.
        report(&error);
        message.to_owned()
    })
}

/// Why the export has to wait now, or None. Cheap: called before each request. A folder that does
/// not answer is not there.
pub(crate) fn blocked(free: &dyn Fn(&Path) -> std::io::Result<u64>) -> Option<&'static str> {
    let (out_dir, trouble, in_place) =
        with(|watch| (watch.place.out_dir.clone(), watch.trouble, watch.in_place()))?;
    if !in_place {
        return Some(UNAVAILABLE);
    }
    trouble.or_else(|| match free(&out_dir) {
        Ok(0) => Some(FULL),
        Err(e) if silence(&e) => Some(UNAVAILABLE),
        _ => None,
    })
}

/// A wait begins. Gives how long it takes at least.
pub(crate) fn begin(reason: &'static str) -> Duration {
    let seconds = with(|watch| {
        let least = AT_LEAST[watch.faults.min(AT_LEAST.len() - 1)];
        watch.faults += 1;
        // A disk that was away does not hold the lock any more.
        watch.lock_again |= reason != FULL;
        if reason == FULL {
            // A file that is larger than the room there was needs more of it.
            watch.needed = RESUME_SPACE << watch.full.min(6);
            watch.full += 1;
        }
        least
    });
    Duration::from_secs(seconds.unwrap_or(0))
}

/// How much must be free, for a person: "512 MB".
pub(crate) fn room() -> String {
    let needed = with(|watch| watch.needed).unwrap_or(0).max(RESUME_SPACE);
    let megabytes = needed / (1024 * 1024);
    if megabytes < 1024 {
        format!("{megabytes} MB")
    } else {
        format!("{} GB", megabytes / 1024)
    }
}

/// The wait is over.
pub(crate) fn back() {
    with(|watch| watch.just_back = true);
}

/// Whether a wait has just ended and nothing was saved since. Given once.
pub(crate) fn just_back() -> bool {
    with(|watch| std::mem::take(&mut watch.just_back)).unwrap_or(false)
}

/// Looks whether the export can go on: the same folder is there, with the progress of this run and
/// with room, and it takes files. Then what could not be written before is written. An error says
/// what is wrong now. Each step has its own time, so a slow folder is not taken for a lost one.
pub(crate) fn look(free: &dyn Fn(&Path) -> std::io::Result<u64>) -> Result<(), &'static str> {
    let same = with(|watch| {
        let there = watch.ask(|place| place.out_dir.is_dir() && place.in_place());
        let same = there == Some(true)
            && !matches!(watch.ask(Place::progress), None | Some(Progress::Other));
        watch.lock_again |= !same;
        (watch.place.out_dir.clone(), same)
    });
    let Some((out_dir, same)) = same else {
        return Ok(());
    };
    if !same {
        return Err(UNAVAILABLE);
    }
    let bytes = free(&out_dir);
    if bytes.as_ref().is_err_and(silence) {
        with(|watch| watch.lock_again = true);
        return Err(UNAVAILABLE);
    }
    if let Ok(bytes) = bytes {
        let full = with(|watch| {
            let full = bytes < watch.needed.max(1);
            if full {
                watch.needed = watch.needed.max(RESUME_SPACE);
            }
            full
        });
        if full == Some(true) {
            return Err(FULL);
        }
    }
    // It may come late: then never into a folder that has taken the place of this one.
    let takes_files = with(|watch| {
        let look = |place: &Place| place.in_place().then(|| writable(&place.out_dir));
        let takes_files = watch.ask(look).flatten();
        watch.lock_again |= takes_files != Some(true);
        takes_files
    });
    match takes_files.flatten() {
        Some(true) => {}
        Some(false) => return Err(UNWRITABLE),
        None => return Err(UNAVAILABLE),
    }
    // The lock was on the disk as it was before. Another export may have begun meanwhile.
    let locked = with(|watch| {
        if !watch.lock_again || !watch.locks || watch.place.progress_inside().is_none() {
            return true;
        }
        let before = watch.lock.take();
        // One that comes late is let go again at once.
        let lock = watch.ask(move |place| {
            drop(before);
            place.state_file.as_deref().and_then(resume::lock_now)
        });
        watch.lock = lock.flatten();
        watch.lock_again = watch.lock.is_none();
        !watch.lock_again
    });
    if locked == Some(false) {
        return Err(UNAVAILABLE);
    }
    while let Some(path) = with(|watch| watch.leftovers.last().cloned()).flatten() {
        let removed = with(|watch| {
            watch.ask(move |place| {
                if place.covers(&path) && !place.in_place() {
                    return Err(no_answer());
                }
                std::fs::remove_file(&path)
            })
        });
        match removed.flatten() {
            None => return Err(UNAVAILABLE),
            Some(Err(e)) if silence(&e) => return Err(UNAVAILABLE),
            Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(trouble(&bundle::save_error(e)).unwrap_or(UNWRITABLE));
            }
            Some(_) => with(|watch| watch.leftovers.pop()),
        };
    }
    while let Some((path, data)) = with(|watch| watch.kept.first().cloned()).flatten() {
        // Takes it off the list.
        if let Err(e) = write_now(&path, &data) {
            return Err(trouble(&bundle::save_error(e)).unwrap_or(UNWRITABLE));
        }
    }
    with(|watch| {
        watch.trouble = None;
        watch.needed = 0;
    });
    Ok(())
}

/// At the end of the export, also of one that was stopped while it waited: what is still kept is
/// written if the folder is there. True when that was done.
pub(crate) fn finish(free: &dyn Fn(&Path) -> std::io::Result<u64>) -> bool {
    let open = with(|watch| {
        watch.needed = 0;
        watch.trouble.is_some() || !watch.kept.is_empty() || !watch.leftovers.is_empty()
    });
    open == Some(true) && look(free).is_ok()
}

/// Whether something of ours is still not written. Asked at the very end. In a folder that does not
/// answer, the last lists, the log, and the overview are not even tried.
pub(crate) fn unwritten() -> bool {
    with(|watch| !watch.kept.is_empty() || watch.left_out || watch.helper.stuck()).unwrap_or(false)
}

/// What a person hears then.
pub(crate) const UNWRITTEN: &str = "The output folder could not be written at the end. Your saved files are kept, but the lists of them may be older. Connect the disk again or free some space, then run the export again: it puts the lists right.";

/// Says how many bytes are free. While an export watches its folder, it does not wait for longer
/// than the folder has for an answer.
pub(crate) fn available(path: &Path) -> std::io::Result<u64> {
    let folder = path.to_path_buf();
    match with(|watch| watch.ask(move |_| free_bytes(&folder))) {
        Some(answer) => answer.unwrap_or_else(|| Err(no_answer())),
        None => free_bytes(path),
    }
}

#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // statvfs field widths vary between Unix platforms.
fn free_bytes(path: &Path) -> std::io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: path is NUL terminated and stat points to writable storage.
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: statvfs initialized stat on success.
    let stat = unsafe { stat.assume_init() };
    Ok((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
}

#[cfg(windows)]
fn free_bytes(path: &Path) -> std::io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            path: *const u16,
            available: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut bytes = 0;
    // SAFETY: path is NUL terminated; bytes is writable; unused outputs may be null.
    if unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut bytes,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(bytes)
}

#[cfg(not(any(unix, windows)))]
fn free_bytes(_: &Path) -> std::io::Result<u64> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "Free-space checks are unavailable on this system",
    ))
}

/// A folder that is slow, or silent, for the tests: every look of this thread at its output folder
/// waits here first, on the thread that looks.
#[cfg(test)]
pub(crate) mod slow {
    use std::{
        cell::RefCell,
        sync::{Arc, Condvar, Mutex},
        time::Duration,
    };

    thread_local! {
        static FOLDER: RefCell<Option<Arc<Folder>>> = const { RefCell::new(None) };
    }

    #[derive(Default)]
    struct State {
        silent: bool,
        /// How long the next look takes. Given once.
        delay: Option<Duration>,
        looks: usize,
        hanging: usize,
        most: usize,
    }

    pub struct Folder {
        /// How long the export waits for an answer.
        pub limit: Duration,
        state: Mutex<State>,
        changed: Condvar,
    }

    impl Folder {
        /// The output folder of the exports that this test runs from now on.
        pub fn begin(limit: Duration) -> Arc<Self> {
            let folder = Arc::new(Self {
                limit,
                state: Mutex::default(),
                changed: Condvar::new(),
            });
            FOLDER.with(|slot| *slot.borrow_mut() = Some(folder.clone()));
            folder
        }
        /// From now on no look comes back.
        pub fn hang(&self) {
            self.state.lock().unwrap().silent = true;
        }
        /// It answers again, also those who asked before.
        pub fn answer(&self) {
            self.state.lock().unwrap().silent = false;
            self.changed.notify_all();
        }
        /// The next look takes so long.
        pub fn delay(&self, delay: Duration) {
            self.state.lock().unwrap().delay = Some(delay);
        }
        /// Looks so far, and how many of them hung at the same time.
        pub fn seen(&self) -> (usize, usize) {
            let state = self.state.lock().unwrap();
            (state.looks, state.most)
        }
        pub(super) fn wait(&self) {
            let mut state = self.state.lock().unwrap();
            state.looks += 1;
            if let Some(delay) = state.delay.take() {
                drop(state);
                std::thread::sleep(delay);
                state = self.state.lock().unwrap();
            }
            if !state.silent {
                return;
            }
            state.hanging += 1;
            state.most = state.most.max(state.hanging);
            while state.silent {
                state = self.changed.wait(state).unwrap();
            }
            state.hanging -= 1;
        }
    }

    pub fn folder() -> Option<Arc<Folder>> {
        FOLDER.with(|slot| slot.borrow().clone())
    }

    /// The folder answers as usual again, and has the usual time.
    pub fn end() {
        let folder = FOLDER.with(|slot| slot.borrow_mut().take());
        if let Some(folder) = folder {
            folder.answer();
        }
    }
}
