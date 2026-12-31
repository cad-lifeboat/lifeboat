use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A new empty directory under the system temp folder, for one test.
pub(crate) fn tmp_dir(tag: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    loop {
        let path = std::env::temp_dir().join(format!(
            "onshape-export-unit-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::create_dir(&path) {
            Ok(()) => return path,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create test directory: {e}"),
        }
    }
}

/// Whether Onshape has no such address: it makes files and lists variables of a workspace (`w`) or
/// a version (`v`), not of a revision (`m`). So says its API description, and so it answered on a
/// real account: 404 to `/variables/d/…/m/…/e/…/variables`.
pub(crate) fn unknown_to_onshape(path: &str) -> bool {
    path.contains("/m/")
        && ["/export/step", "/translations", "/variables"]
            .iter()
            .any(|end| path.ends_with(end))
}
