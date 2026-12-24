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
