//! The check of the saved files at the end of an export.
use super::*;
use std::cell::{Cell, RefCell};

const ID: &str = "0123456789abcdef01234567";

struct Still;
impl Clock for Still {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH
    }
    fn sleep(&self, _: Duration) {}
}

/// One document with some tabs of one type. Counts what it is asked.
struct Server<'a> {
    tabs: usize,
    kind: &'static str,
    calls: &'a Cell<usize>,
}
impl Transport for Server<'_> {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.calls.set(self.calls.get() + 1);
        let text = if path.ends_with("/export/step") {
            json!({"requestState":"DONE", "resultExternalDataIds":["step"]}).to_string()
        } else if path.contains("/externaldata/") {
            "ISO-10303-21;\nEND-ISO-10303-21;\n".into()
        } else if path.ends_with("currentmicroversion") {
            json!({"microversion":"mid"}).to_string()
        } else if path.ends_with("/elements") {
            let tabs: Vec<_> = (0..self.tabs)
                .map(|n| {
                    json!({"id": format!("{n:024x}"), "name": format!("Part {n}"),
                        "elementType": self.kind, "dataType": "onshape-app/drawing"})
                })
                .collect();
            json!(tabs).to_string()
        } else if path.ends_with("/features") {
            json!({"features":[]}).to_string()
        } else {
            "{}".into()
        };
        Ok(Response {
            status: 200,
            text,
            retry_after: None,
            remaining: None,
        })
    }
}

struct Run {
    summary: Summary,
    errors: Vec<String>,
    /// Checked, not right, and not repaired.
    checked: Option<(usize, usize, usize)>,
    /// Requests made before the check began, and in all.
    calls: (usize, usize),
}

fn options() -> (PathBuf, Options) {
    let dir = super::tests::dir();
    let mut opts = Options::new(dir.join("profile"), dir.clone());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("state"));
    (dir, opts)
}

/// Export the document. `meddle` sees every event, and may harm the folder or stop the run.
fn run(
    opts: &Options,
    (tabs, kind): (usize, &'static str),
    meddle: &dyn Fn(&Event, &AtomicBool),
) -> Run {
    let calls = Cell::new(0);
    let before_check = Cell::new(None);
    let checked = Cell::new(None);
    let errors = RefCell::new(Vec::new());
    let cancel = Arc::new(AtomicBool::new(false));
    let events = |event: Event| {
        match &event {
            Event::Step { text } if text == "Checking the saved files…" => {
                before_check.set(Some(calls.get()));
            }
            Event::Checked {
                checked: files,
                not_right,
                not_repaired,
            } => checked.set(Some((*files, *not_right, *not_repaired))),
            Event::Error { plain } => errors.borrow_mut().push(plain.clone()),
            _ => {}
        }
        meddle(&event, &cancel);
    };
    let mut server = Server {
        tabs,
        kind,
        calls: &calls,
    };
    let summary = export_with_transport(
        &[format!("https://cad.onshape.com/documents/{ID}/w/{ID}")],
        opts,
        &events,
        cancel.clone(),
        &mut server,
        &Still,
    )
    .unwrap();
    Run {
        summary,
        errors: errors.into_inner(),
        checked: checked.get(),
        calls: (before_check.get().unwrap_or_default(), calls.get()),
    }
}

/// The saved file of the first tab with this extension, when the event tells of one.
fn first_tab<'a>(event: &'a Event, extension: &str) -> Option<&'a Path> {
    let Event::Saved { path } = event else {
        return None;
    };
    let name = path.file_name()?.to_string_lossy();
    (name.contains("Part 0") && name.ends_with(extension)).then_some(path.as_path())
}

#[test]
fn all_good_asks_nothing_more() {
    let (dir, opts) = options();
    for saved in [3, 0] {
        let run = run(&opts, (3, "PARTSTUDIO"), &|_, _| {});
        assert_eq!((run.summary.saved, run.summary.failed), (saved, 0));
        assert_eq!(run.checked, Some((6, 0, 0)));
        assert_eq!((run.summary.checked, run.summary.not_right), (6, 0));
        assert_eq!(run.calls.0, run.calls.1);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_deleted_during_the_run_is_saved_again() {
    let (dir, opts) = options();
    let deleted = RefCell::new(None);
    let run = run(&opts, (3, "PARTSTUDIO"), &|event, _| {
        if let Some(path) = first_tab(event, ".onshape-bundle") {
            if deleted.borrow().is_none() {
                std::fs::remove_file(path).unwrap();
                *deleted.borrow_mut() = Some(path.to_owned());
            }
        }
    });
    assert_eq!((run.summary.saved, run.summary.failed), (3, 0));
    assert_eq!(run.checked, Some((6, 1, 0)));
    assert!(run.calls.1 > run.calls.0);
    let state = resume::load(opts.state_file.as_deref()).unwrap();
    assert_eq!(state.len(), 3);
    assert!(state.iter().all(|record| record.path.is_file()));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_missing_step_file_is_written_again_from_its_bundle() {
    let (dir, opts) = options();
    let deleted = RefCell::new(None);
    let run = run(&opts, (2, "PARTSTUDIO"), &|event, _| {
        if let Some(path) = first_tab(event, ".step") {
            if deleted.borrow().is_none() {
                std::fs::remove_file(path).unwrap();
                *deleted.borrow_mut() = Some(path.to_owned());
            }
        }
    });
    assert_eq!((run.summary.saved, run.summary.failed), (2, 0));
    assert_eq!(run.checked, Some((4, 1, 0)));
    assert_eq!(run.calls.0, run.calls.1);
    assert!(deleted.into_inner().unwrap().is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_damaged_file_is_saved_again_and_never_removed() {
    let (dir, opts) = options();
    let damaged = RefCell::new(None);
    let run = run(&opts, (3, "PARTSTUDIO"), &|event, _| {
        if let Some(path) = first_tab(event, ".step") {
            if damaged.borrow().is_none() {
                std::fs::write(path, b"damaged").unwrap();
                *damaged.borrow_mut() = Some(path.to_owned());
            }
        }
    });
    assert_eq!((run.summary.saved, run.summary.failed), (3, 0));
    assert_eq!(run.checked, Some((6, 1, 0)));
    assert_eq!(
        std::fs::read(damaged.into_inner().unwrap()).unwrap(),
        b"damaged"
    );
    let state = resume::load(opts.state_file.as_deref()).unwrap();
    assert_eq!(state.len(), 3);
    assert!(verify(opts.state_file.as_deref().unwrap()).unwrap().ok());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_damaged_twice_is_a_failure() {
    let (dir, opts) = options();
    let run = run(&opts, (3, "PARTSTUDIO"), &|event, _| {
        if let Some(path) = first_tab(event, ".step") {
            std::fs::write(path, b"damaged").unwrap();
        }
    });
    assert_eq!((run.summary.saved, run.summary.failed), (2, 1));
    assert_eq!(run.checked, Some((6, 1, 1)));
    assert_eq!(
        run.errors,
        ["A saved file was damaged, also after saving it again."]
    );
    assert!(run.summary.failure_guidance().contains("Check the disk"));
    assert_eq!(resume::load(opts.state_file.as_deref()).unwrap().len(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stop_during_the_check_ends_it_and_changes_nothing() {
    let (dir, opts) = options();
    let run = run(&opts, (3, "PARTSTUDIO"), &|event, cancel| {
        if let Some(path) = first_tab(event, ".step") {
            std::fs::write(path, b"damaged").unwrap();
        }
        if matches!(event, Event::Step { text } if text == "Checking the saved files…") {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert!(run.summary.stopped);
    assert_eq!((run.summary.saved, run.summary.failed), (3, 0));
    assert_eq!(run.checked, None);
    assert_eq!(run.calls.0, run.calls.1);
    let rows: Vec<Value> =
        serde_json::from_slice(&std::fs::read(dir.join("state")).unwrap()).unwrap();
    assert_eq!(rows.len(), 3);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn five_thousand_files_are_checked_in_little_time() {
    const FILES: usize = 5000;
    const PDF: &[u8] = b"%PDF-1.7\n%%EOF\n";
    let (dir, mut opts) = options();
    opts.save_step = false;
    std::fs::create_dir_all(&dir).unwrap();
    let rows: Vec<Value> = (0..FILES)
        .map(|n| {
            let path = dir.join(format!("{n}.pdf"));
            std::fs::write(&path, PDF).unwrap();
            json!({"document": ID, "element": format!("{n:024x}"), "microversion": "mid",
                "path": path, "file_size": PDF.len()})
        })
        .collect();
    std::fs::write(dir.join("state"), Value::Array(rows).to_string()).unwrap();
    let began = Cell::new(None);
    let took = Cell::new(Duration::MAX);
    let run = run(&opts, (FILES, "APPLICATION"), &|event, _| match event {
        Event::Step { text } if text == "Checking the saved files…" => {
            began.set(Some(std::time::Instant::now()));
        }
        Event::Checked { .. } => took.set(began.get().unwrap().elapsed()),
        _ => {}
    });
    assert_eq!((run.summary.skipped, run.summary.failed), (FILES, 0));
    assert_eq!(run.checked, Some((FILES, 0, 0)));
    assert_eq!(run.calls.0, run.calls.1);
    assert!(took.get() < Duration::from_secs(60), "{:?}", took.get());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_damaged_bundle_without_its_step_is_exported_once_without_touching_other_saves() {
    for truncated in [true, false] {
        let (dir, opts) = options();
        let first = run(&opts, (3, "PARTSTUDIO"), &|_, _| {});
        assert_eq!((first.summary.saved, first.summary.failed), (3, 0));
        let before = resume::load(opts.state_file.as_deref()).unwrap();
        let damaged = before
            .iter()
            .find(|r| r.element == format!("{:024x}", 1))
            .unwrap();
        let mut bytes = std::fs::read(&damaged.path).unwrap();
        if truncated {
            bytes.truncate(bytes.len() / 2);
        } else {
            // Keep the recorded size and tail, but break the embedded STEP checksum.
            let start = bytes
                .windows(13)
                .position(|w| w == b"ISO-10303-21;")
                .unwrap();
            bytes[start] = b'X';
        }
        std::fs::write(&damaged.path, &bytes).unwrap();
        std::fs::remove_file(damaged.step_path.as_ref().unwrap()).unwrap();
        let untouched: Vec<_> = before
            .iter()
            .filter(|r| r.path != damaged.path)
            .map(|r| {
                (
                    r.path.clone(),
                    std::fs::read(&r.path).unwrap(),
                    r.step_path.clone().unwrap(),
                )
            })
            .collect();
        let second = run(&opts, (3, "PARTSTUDIO"), &|_, _| {
            // The old backup stays in place throughout the new export.
            assert_eq!(std::fs::read(&damaged.path).unwrap(), bytes);
        });
        assert_eq!(
            (
                second.summary.saved,
                second.summary.skipped,
                second.summary.failed
            ),
            (1, 2, 0)
        );
        assert!(second.errors.is_empty());
        let after = resume::load(opts.state_file.as_deref()).unwrap();
        assert_eq!(after.len(), 3);
        assert!(verify(opts.state_file.as_deref().unwrap()).unwrap().ok());
        let replacement = after.iter().find(|r| r.element == damaged.element).unwrap();
        assert_ne!(replacement.path, damaged.path);
        for (path, content, step) in untouched {
            assert_eq!(std::fs::read(&path).unwrap(), content);
            assert!(after
                .iter()
                .any(|r| r.path == path && r.step_path.as_ref() == Some(&step)));
        }
        let third = run(&opts, (3, "PARTSTUDIO"), &|_, _| {});
        assert_eq!(
            (
                third.summary.saved,
                third.summary.skipped,
                third.summary.failed
            ),
            (0, 3, 0)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_changed_bundle_member_is_found_at_export_end_and_the_old_copy_stays() {
    let (dir, opts) = options();
    let damaged = RefCell::new(None);
    let run = run(&opts, (1, "PARTSTUDIO"), &|event, _| {
        if matches!(event, Event::Step { text } if text == "Checking the saved files…")
            && damaged.borrow().is_none()
        {
            let rows: Vec<Value> =
                serde_json::from_slice(&std::fs::read(opts.state_file.as_ref().unwrap()).unwrap())
                    .unwrap();
            let path = PathBuf::from(rows[0]["path"].as_str().unwrap());
            let mut bytes = std::fs::read(&path).unwrap();
            let marker = b"ISO-10303-21;";
            let at = bytes
                .windows(marker.len())
                .position(|w| w == marker)
                .unwrap();
            bytes[at] ^= 1;
            std::fs::write(&path, &bytes).unwrap();
            *damaged.borrow_mut() = Some((path, bytes));
        }
    });
    assert_eq!(run.checked, Some((2, 1, 0)));
    assert_eq!((run.summary.saved, run.summary.failed), (1, 0));
    assert!(run.calls.1 > run.calls.0);
    let (path, bytes) = damaged.into_inner().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(verify(opts.state_file.as_deref().unwrap()).unwrap().ok());
    std::fs::remove_dir_all(dir).unwrap();
}
