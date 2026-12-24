use super::*;

/// Warn below 1 GiB; this is a cushion, not an estimate of the export size.
pub const LOW_SPACE: u64 = 1024 * 1024 * 1024;
pub(crate) const FULL: &str = "The output disk is full. The export stopped; finished files are kept. Free some space or choose another folder, then run the export again.";

pub(crate) const UNAVAILABLE: &str = "The output folder is no longer available. The export stopped; finished files are kept. Reconnect the disk or network folder, then run the export again.";

pub(crate) const UNWRITABLE: &str = "Nothing can be written into the output folder. The export stopped; finished files are kept. Check the folder's permissions or choose another folder, then run the export again.";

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
        Err(e) if warn => {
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

struct Watch {
    out_dir: PathBuf,
    state_file: Option<PathBuf>,
    /// What the marker of this run says.
    token: String,
    /// The lock on the progress file, which has to be taken again on a disk that was away.
    lock: Option<std::fs::File>,
    locks: bool,
    lock_again: bool,
    /// Checksums of every version of the progress file that this run read or wrote.
    written: HashSet<[u8; 32]>,
    /// There was a progress file, or this run has written one.
    landed: bool,
    /// Our own lists that could not be written: the latest content of each, in their order.
    kept: Vec<(PathBuf, Vec<u8>)>,
    /// Files without a note, to be removed when the disk is back.
    leftovers: Vec<PathBuf>,
    trouble: Option<&'static str>,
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

impl Watch {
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

    fn progress(&self) -> Progress {
        let Some(path) = self.progress_inside() else {
            return Progress::Outside;
        };
        match std::fs::read(path) {
            Ok(bytes) if !self.written.contains(&checksum(&bytes)) => Progress::Other,
            Ok(bytes) if bytes.trim_ascii().len() <= 2 => Progress::Empty,
            Ok(_) => Progress::Own,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !self.landed => Progress::NotYet,
            Err(_) => Progress::Other,
        }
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
        let Some(watch) = WATCH.with(|slot| slot.borrow_mut().take()) else {
            return;
        };
        // A killed app cleans up nothing.
        #[cfg(test)]
        if fault::dead() {
            return;
        }
        let path = watch.marker();
        if std::fs::read(&path).is_ok_and(|found| found == watch.token.as_bytes()) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Begins to watch the output folder, unless waiting is off. A new export into a folder that takes
/// no file runs without a watch, so it ends at its first file: the person is still there.
pub(crate) fn watch(opts: &Options, lock: Option<std::fs::File>) -> Watching {
    if !opts.wait_for_allowance {
        return Watching { _lock: lock };
    }
    let mut watch = Watch {
        out_dir: opts.out_dir.clone(),
        state_file: opts.state_file.clone(),
        token: token(),
        lock: None,
        locks: lock.is_some(),
        lock_again: false,
        written: HashSet::new(),
        landed: false,
        kept: Vec::new(),
        leftovers: Vec::new(),
        trouble: None,
        faults: 0,
        full: 0,
        needed: 0,
        just_back: false,
        starting: true,
    };
    if let Some(bytes) = watch.progress_inside().and_then(|p| std::fs::read(p).ok()) {
        watch.written.insert(checksum(&bytes));
        watch.landed = true;
    }
    if watch.mark().is_err() && watch.progress() != Progress::Own {
        return Watching { _lock: lock };
    }
    watch.lock = lock;
    WATCH.with(|slot| *slot.borrow_mut() = Some(watch));
    Watching { _lock: None }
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
    if with(|watch| !watch.covers(path) || watch.in_place()).unwrap_or(true) {
        Ok(())
    } else {
        Err(std::io::Error::other(UNAVAILABLE))
    }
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

/// What is wrong with the disk, when this error is about it and not about one file. None with
/// waiting off.
pub(crate) fn trouble(error: &str) -> Option<&'static str> {
    let out_dir = with(|watch| watch.out_dir.clone())?;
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
        if !out_dir.is_dir() || !with(|watch| watch.in_place()).unwrap_or(true) {
            Some(UNAVAILABLE)
        } else {
            (!writable(&out_dir)).then_some(UNWRITABLE)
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
        if watch.state_file.as_deref() == Some(path) {
            watch.written.insert(checksum(data));
        }
    });
}

/// It has that content now, so an older one that was kept is out of date.
pub(crate) fn wrote(path: &Path) {
    with(|watch| {
        watch.landed |= watch.state_file.as_deref() == Some(path);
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
    std::fs::metadata(path).map(|meta| meta.len()).map_err(|_| {
        undo(path, message);
        message.to_owned()
    })
}

/// Why the export has to wait now, or None. Cheap: called before each request.
pub(crate) fn blocked(free: &dyn Fn(&Path) -> std::io::Result<u64>) -> Option<&'static str> {
    let (out_dir, trouble, in_place) =
        with(|watch| (watch.out_dir.clone(), watch.trouble, watch.in_place()))?;
    if !in_place {
        return Some(UNAVAILABLE);
    }
    trouble.or_else(|| matches!(free(&out_dir), Ok(0)).then_some(FULL))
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
/// what is wrong now.
pub(crate) fn look(free: &dyn Fn(&Path) -> std::io::Result<u64>) -> Result<(), &'static str> {
    let same = with(|watch| {
        let same = watch.out_dir.is_dir()
            && watch.in_place()
            && !matches!(watch.progress(), Progress::Other);
        watch.lock_again |= !same;
        (watch.out_dir.clone(), same)
    });
    let Some((out_dir, same)) = same else {
        return Ok(());
    };
    if !same {
        return Err(UNAVAILABLE);
    }
    if let Ok(bytes) = free(&out_dir) {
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
    if !writable(&out_dir) {
        with(|watch| watch.lock_again = true);
        return Err(UNWRITABLE);
    }
    // The lock was on the disk as it was before. Another export may have begun meanwhile.
    let locked = with(|watch| {
        if !watch.lock_again || !watch.locks || watch.progress_inside().is_none() {
            return true;
        }
        watch.lock = None;
        watch.lock = watch.state_file.as_deref().and_then(resume::lock_now);
        watch.lock_again = watch.lock.is_none();
        !watch.lock_again
    });
    if locked == Some(false) {
        return Err(UNAVAILABLE);
    }
    while let Some(path) = with(|watch| watch.leftovers.last().cloned()).flatten() {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(trouble(&bundle::save_error(e)).unwrap_or(UNWRITABLE));
            }
            _ => with(|watch| watch.leftovers.pop()),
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

/// Whether something of ours is still not written. Asked at the very end.
pub(crate) fn unwritten() -> bool {
    with(|watch| !watch.kept.is_empty()).unwrap_or(false)
}

/// What a person hears then.
pub(crate) const UNWRITTEN: &str = "The output folder could not be written at the end. Your saved files are kept, but the lists of them may be older. Connect the disk again or free some space, then run the export again: it puts the lists right.";

#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // statvfs field widths vary between Unix platforms.
pub(crate) fn available(path: &Path) -> std::io::Result<u64> {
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
pub(crate) fn available(path: &Path) -> std::io::Result<u64> {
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
pub(crate) fn available(_: &Path) -> std::io::Result<u64> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "Free-space checks are unavailable on this system",
    ))
}
