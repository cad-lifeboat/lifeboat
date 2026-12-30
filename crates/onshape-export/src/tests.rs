use super::*;
use std::cell::RefCell;
const ID: &str = "0123456789abcdef01234567";
fn link() -> String {
    format!("https://cad.onshape.com/documents/{ID}/w/{ID}")
}
#[test]
fn links_need_a_part_studio_tab() {
    assert!(parse_link(&link()).is_some());
    assert!(parse_link(&format!("{}/e/{ID}?renderMode=0", link())).is_some());
    assert!(parse_link(&link().replace("/w/", "/v/")).is_some());
    assert!(parse_link("garbage").is_none());
}
#[test]
fn zip_has_a_central_directory() {
    let z = bundle::zip(&[("a.txt".into(), b"hello".to_vec())]);
    assert_eq!(&z[..4], &0x04034b50u32.to_le_bytes());
    assert_eq!(&z[z.len() - 22..z.len() - 18], &0x06054b50u32.to_le_bytes());
    assert_eq!(bundle::crc32(b"hello"), 0x3610a686);
}
#[test]
fn zip_central_directory_follows_the_format() {
    // Walks the archive the way unzip does: from the end record through every central entry
    // to its local header. Each central entry is 46 bytes plus its name.
    let names = ["manifest.json", "partstudios/p/export.step", "x.json"];
    let entries: Vec<(String, Vec<u8>)> = names
        .iter()
        .map(|n| (n.to_string(), format!("data of {n}").into_bytes()))
        .collect();
    let z = bundle::zip(&entries);
    let u16_at = |i: usize| u16::from_le_bytes([z[i], z[i + 1]]) as usize;
    let u32_at = |i: usize| u32::from_le_bytes(z[i..i + 4].try_into().unwrap()) as usize;
    let end = z.len() - 22;
    assert_eq!(u32_at(end), 0x06054b50);
    assert_eq!(u16_at(end + 10), names.len());
    let (cd_len, cd_off) = (u32_at(end + 12), u32_at(end + 16));
    assert_eq!(cd_off + cd_len, end);
    let mut at = cd_off;
    for (name, data) in &entries {
        assert_eq!(u32_at(at), 0x02014b50, "central entry for {name}");
        let (n, x, c) = (u16_at(at + 28), u16_at(at + 30), u16_at(at + 32));
        assert_eq!((x, c), (0, 0));
        assert_eq!(&z[at + 46..at + 46 + n], name.as_bytes());
        assert_eq!(u32_at(at + 20), data.len());
        let local = u32_at(at + 42);
        assert_eq!(u32_at(local), 0x04034b50);
        assert_eq!(
            &z[local + 30..local + 30 + u16_at(local + 26)],
            name.as_bytes()
        );
        assert_eq!(&z[local + 30 + n..local + 30 + n + data.len()], &data[..]);
        at += 46 + n + x + c;
    }
    assert_eq!(at, end);
}
#[test]
fn utc_now_is_iso() {
    assert_eq!(utc_now().len(), 20);
}
#[test]
fn retries() {
    assert_eq!(fetch::retry_after(Some("9"), 0, UNIX_EPOCH).as_secs(), 9);
    assert_eq!(
        fetch::retry_after(Some("Thu, 01 Jan 1970 00:01:00 GMT"), 0, UNIX_EPOCH).as_secs(),
        60
    );
    for (n, v) in [60, 120, 240, 480, 960, 1920, 3600, 3600]
        .iter()
        .enumerate()
    {
        assert_eq!(fetch::retry_after(None, n as u32, UNIX_EPOCH).as_secs(), *v);
    }
}
pub(super) fn dir() -> PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    fresh_dir(&std::env::temp_dir(), &N)
}

fn fresh_dir(base: &Path, counter: &std::sync::atomic::AtomicUsize) -> PathBuf {
    loop {
        let path = base.join(format!(
            "onshape-export-{}-{}",
            std::process::id(),
            counter.fetch_add(1, Ordering::Relaxed)
        ));
        // Reserve the directory atomically. A previous process may have reused this PID.
        match std::fs::create_dir(&path) {
            Ok(()) => return path,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create test directory: {e}"),
        }
    }
}

#[test]
fn test_directories_use_system_temp() {
    let path = dir();
    assert_eq!(path.parent(), Some(std::env::temp_dir().as_path()));
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn test_directories_do_not_reuse_stale_contents() {
    let base = dir();
    let counter = std::sync::atomic::AtomicUsize::new(0);
    let stale = fresh_dir(&base, &counter);
    std::fs::write(stale.join("keep"), b"old").unwrap();
    counter.store(0, Ordering::Relaxed);
    let fresh = fresh_dir(&base, &counter);
    assert_ne!(fresh, stale);
    assert_eq!(std::fs::read_dir(fresh).unwrap().count(), 0);
    assert_eq!(std::fs::read(stale.join("keep")).unwrap(), b"old");
    std::fs::remove_dir_all(base).unwrap();
}
#[test]
fn resume_and_atomic() {
    let p = dir();
    let output = p.join("a");
    atomic_write(&output, b"ok").unwrap();
    assert_eq!(std::fs::read_dir(&p).unwrap().count(), 1);
    let state = p.join("state");
    resume::store(
        Some(&state),
        &[resume::Record {
            document: ID.into(),
            element: ID.into(),
            microversion: "old".into(),
            path: output.clone(),
            step_path: None,
            uploaded: false,
            workspace: None,
            tab: None,
            end_mark: None,
            end_checked: false,
            finish_checked: false,
        }],
    )
    .unwrap();
    let s = resume::load(Some(&state)).unwrap();
    assert!(resume::saved(&s, ID, ID, "old"));
    assert!(!resume::saved(&s, ID, ID, "new"));
    std::fs::remove_file(output).unwrap();
    assert!(!resume::saved(&s, ID, ID, "old"));
    std::fs::remove_dir_all(p).unwrap();
}
struct FakeClock(RefCell<SystemTime>);
impl Clock for FakeClock {
    fn now(&self) -> SystemTime {
        *self.0.borrow()
    }
    fn sleep(&self, d: Duration) {
        *self.0.borrow_mut() += d;
    }
}
struct Fake {
    limited: bool,
    missing_configuration: bool,
    step: bool,
    downloaded: bool,
}
impl Transport for Fake {
    fn call(
        &mut self,
        _: &str,
        p: &str,
        _: &str,
        _: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        if self.limited {
            self.limited = false;
            return Ok(Response {
                status: 429,
                text: String::new(),
                retry_after: None,
                remaining: None,
            });
        }
        if self.missing_configuration && p.ends_with("configuration") {
            return Ok(Response {
                status: 404,
                text: String::new(),
                retry_after: None,
                remaining: None,
            });
        }
        if p.contains("/externaldata/") {
            assert!(binary);
            self.downloaded = true;
        } else {
            assert!(!binary);
        }
        let text = if p.ends_with("/export/step") {
            json!({"requestState":"DONE", "resultExternalDataIds":["step"]}).to_string()
        } else if p.contains("/externaldata/") {
            "ISO-10303-21;END-ISO-10303-21;".into()
        } else if p.ends_with("sessioninfo") {
            "{}".into()
        } else if p.ends_with("currentmicroversion") {
            json!({"microversion":"mid"}).to_string()
        } else if p.ends_with("elements") {
            json!([{"id":ID,"name":"Part Studio","elementType":"PARTSTUDIO"}]).to_string()
        } else if p.ends_with("features") && self.step {
            json!({"features":[]}).to_string()
        } else if p.ends_with("features") {
            json!({"features":[{"featureType":"newSketch","featureId":"s"}]}).to_string()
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
#[test]
fn moved_document_is_already_on_disk_without_another_download() {
    struct MovedDocument {
        fake: Fake,
        parent: &'static str,
        listing_only: bool,
        document_reads: usize,
    }
    impl Transport for MovedDocument {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            let document = path == format!("/documents/{ID}");
            if self.listing_only {
                assert_eq!(method, "GET");
                assert!(!binary);
                assert!(
                    document
                        || path.ends_with("sessioninfo")
                        || path.ends_with("currentmicroversion")
                        || path.ends_with("elements"),
                    "unexpected export request after a folder move: {path}"
                );
            }
            let mut response = self.fake.call(method, path, query, body, binary)?;
            if document {
                self.document_reads += 1;
                response.text = json!({"name":"Document", "parentId":self.parent}).to_string();
            }
            Ok(response)
        }
    }

    // Both sketch bundles and bundles with a companion STEP use a flat output layout.
    for step in [false, true] {
        let path = dir();
        let mut opts = Options::new(path.join("profile"), path.clone());
        opts.state_file = Some(path.join("state"));
        opts.min_interval = Duration::ZERO;
        opts.save_step = true;
        let mut transport = MovedDocument {
            fake: Fake {
                limited: false,
                missing_configuration: false,
                step,
                downloaded: false,
            },
            parent: "0123456789abcdef01234568",
            listing_only: false,
            document_reads: 0,
        };
        let run = |transport: &mut MovedDocument| {
            export_with_transport(
                &[link()],
                &opts,
                &|_| {},
                Arc::new(AtomicBool::new(false)),
                transport,
                &FakeClock(RefCell::new(UNIX_EPOCH)),
            )
            .unwrap()
        };
        assert_eq!(run(&mut transport).saved, 1);
        assert_eq!(transport.fake.downloaded, step);
        let before = crash_fixture::snapshot(&path);
        assert_eq!(before.len(), if step { 2 } else { 1 });
        assert!(path.join("Document - Part Studio.onshape-bundle").is_file());
        let log_path = path.join("lifeboat-onshape.log");
        let log_before = std::fs::read_to_string(&log_path).unwrap();

        transport.parent = "0123456789abcdef01234569";
        transport.listing_only = true;
        transport.fake.downloaded = false;
        let result = run(&mut transport);
        assert_eq!((result.saved, result.skipped, result.failed), (0, 1, 0));
        assert_eq!(transport.document_reads, 2);
        assert!(!transport.fake.downloaded);
        assert_eq!(crash_fixture::snapshot(&path), before);
        let log_after = std::fs::read_to_string(log_path).unwrap();
        assert!(log_after[log_before.len()..].contains("saved"));
    }
}

#[test]
fn full_export_and_retry() {
    let p = dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(p.join("state"));
    let events = RefCell::new(vec![]);
    let sink = |e| events.borrow_mut().push(e);
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let mut fake = Fake {
        limited: true,
        missing_configuration: false,
        step: false,
        downloaded: false,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let s =
        export_with_transport(&[link()], &opts, &sink, cancel.clone(), &mut fake, &clock).unwrap();
    assert_eq!(s.saved, 1);
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| matches!(e, Event::Paused { .. }))
            .count(),
        1
    );
    let path = events
        .borrow()
        .iter()
        .find_map(|e| {
            if let Event::Saved { path } = e {
                Some(path.clone())
            } else {
                None
            }
        })
        .unwrap();
    assert!(!path.with_extension("step").exists());
    assert!(events
        .borrow()
        .iter()
        .any(|e| matches!(e, Event::NoStep { part_studio } if part_studio == "Part Studio")));
    assert!(events.borrow().iter().any(|e| matches!(e, Event::Step { text } if text == "Part Studio has only sketches, so there is no STEP file for it.")));
    let b = std::fs::read(path).unwrap();
    let mut i = 0;
    let mut names = vec![];
    while b[i..i + 4] == 0x04034b50u32.to_le_bytes() {
        let size = u32::from_le_bytes(b[i + 18..i + 22].try_into().unwrap()) as usize;
        let n = u16::from_le_bytes(b[i + 26..i + 28].try_into().unwrap()) as usize;
        let start = i + 30 + n;
        let name = String::from_utf8(b[i + 30..start].to_vec()).unwrap();
        if name == "manifest.json" {
            let m: Value = serde_json::from_slice(&b[start..start + size]).unwrap();
            assert_eq!(m["schema"], BUNDLE_SCHEMA);
        }
        names.push(name);
        i = start + size;
    }
    let mut expected = vec!["manifest.json".to_owned()];
    for suffix in [
        "features.json",
        "bodydetails/index.json",
        "configuration.json",
        "variables.json",
        "parts.json",
        "sketches.json",
        "featurescript-final.json",
    ] {
        expected.push(format!("partstudios/{ID}/{suffix}"));
    }
    assert_eq!(names, expected);
    assert_eq!(
        export_with_transport(&[link()], &opts, &sink, cancel, &mut fake, &clock)
            .unwrap()
            .skipped,
        1
    );
    std::fs::remove_dir_all(p).unwrap();
}
#[test]
fn event_json_contract() {
    let events = [
        (
            Event::Step {
                text: "Saving".into(),
            },
            "step",
        ),
        (Event::Progress { n: 1, total: 2 }, "progress"),
        (Event::Request { count: 1 }, "request"),
        (Event::SignInNeeded, "sign_in_needed"),
        (
            Event::Listed {
                documents: 1,
                company: None,
                host: None,
                not_owned: 0,
                trashed: 0,
                folders: 0,
                folders_not_opened: 0,
            },
            "listed",
        ),
        (
            Event::NoStep {
                part_studio: "Sketches".into(),
            },
            "no_step",
        ),
        (
            Event::Paused {
                until: time::iso(UNIX_EPOCH + Duration::from_secs(60)),
            },
            "paused",
        ),
        (
            Event::Saved {
                path: PathBuf::from("bundle"),
            },
            "saved",
        ),
        (
            Event::Error {
                plain: "Error".into(),
            },
            "error",
        ),
        (
            Event::Finished {
                renamed: 2,
                skipped: 0,
                saved: 1,
                failed: 0,
                stopped: false,
                halted: None,
                folders_not_opened: 0,
                not_saved: Default::default(),
                empty_tabs: 0,
                same_shape_tabs: 0,
                linked_documents: None,
                configurations: None,
            },
            "finished",
        ),
    ];
    for (event, tag) in events {
        let value = serde_json::to_value(event).unwrap();
        assert_eq!(value["type"], tag);
        if tag == "finished" {
            assert_eq!(value["renamed"], 2);
        }
        assert!(value.get("event").is_none());
        if tag == "no_step" {
            assert_eq!(value, json!({"type":"no_step","part_studio":"Sketches"}));
        }
        if tag == "paused" {
            assert_eq!(value["until"], "1970-01-01T00:01:00Z");
        }
    }
}

#[test]
fn missing_configuration_and_binary_download() {
    let p = dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    let events = RefCell::new(Vec::new());
    let sink = |e| events.borrow_mut().push(e);
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let mut fake = Fake {
        limited: false,
        missing_configuration: true,
        step: true,
        downloaded: false,
    };
    let summary = export_with_transport(
        &[link()],
        &opts,
        &sink,
        Arc::new(AtomicBool::new(false)),
        &mut fake,
        &clock,
    )
    .unwrap();
    assert_eq!(summary.saved, 1);
    assert_eq!(summary.failed, 0);
    assert!(fake.downloaded);
    let path = events
        .borrow()
        .iter()
        .find_map(|e| match e {
            Event::Saved { path } => Some(path.clone()),
            _ => None,
        })
        .unwrap();
    let bytes = std::fs::read(path).unwrap();
    let mut i = 0;
    let mut manifest = None;
    let mut step = None;
    while bytes[i..i + 4] == 0x04034b50u32.to_le_bytes() {
        let size = u32::from_le_bytes(bytes[i + 18..i + 22].try_into().unwrap()) as usize;
        let n = u16::from_le_bytes(bytes[i + 26..i + 28].try_into().unwrap()) as usize;
        let start = i + 30 + n;
        let name = std::str::from_utf8(&bytes[i + 30..start]).unwrap();
        assert!(!name.ends_with("configuration.json"));
        if name == "manifest.json" {
            manifest = Some(serde_json::from_slice::<Value>(&bytes[start..start + size]).unwrap());
        }
        if name.ends_with("export.step") {
            step = Some(bytes[start..start + size].to_vec());
        }
        i = start + size;
    }
    let manifest = manifest.unwrap();
    assert!(manifest["elements"][0]["files"]
        .get("configuration")
        .is_none());
    assert!(manifest["file_sources"]
        .get(format!("partstudios/{ID}/configuration.json"))
        .is_none());
    assert_eq!(step.unwrap(), b"ISO-10303-21;END-ISO-10303-21;");
    std::fs::remove_dir_all(p).unwrap();
}

struct Scripted(std::collections::VecDeque<(&'static str, u16, &'static str)>);
impl Transport for Scripted {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        assert_eq!(method, "GET");
        assert_eq!(query, "");
        assert!(body.is_none());
        assert!(!binary);
        let (expected, status, text) = self.0.pop_front().expect("unexpected request");
        assert_eq!(path, expected);
        Ok(Response {
            status,
            text: text.into(),
            retry_after: None,
            remaining: None,
        })
    }
}

#[test]
fn sign_in_lost_retries_once_after_polling() {
    for status in [401, 403] {
        for retry_status in [200, status] {
            let mut transport = Scripted(std::collections::VecDeque::from([
                ("/document", status, ""),
                ("/users/sessioninfo", status, ""),
                ("/users/sessioninfo", 200, ""),
                ("/users/sessioninfo", 200, r#"{"name":"Test Person"}"#),
                ("/document", retry_status, "ok"),
            ]));
            let clock = FakeClock(RefCell::new(UNIX_EPOCH));
            let events = RefCell::new(Vec::new());
            let sink = |e| events.borrow_mut().push(e);
            let mut f = Fetcher::new(
                &mut transport,
                &clock,
                &sink,
                Arc::new(AtomicBool::new(false)),
                Duration::ZERO,
            );
            let result = f.text("GET", "/document", "", None);
            if retry_status == 200 {
                assert_eq!(result.unwrap(), "ok");
            } else {
                assert_eq!(
                    result.unwrap_err(),
                    "Onshape refused access to this document: the Onshape account you're signed in as \
                     (Test Person) has no access to it. Ask the owner to share it with that account, \
                     or sign in with one that has access."
                );
            }
            assert_eq!(clock.now(), UNIX_EPOCH + Duration::from_secs(10));
            assert_eq!(
                events
                    .borrow()
                    .iter()
                    .filter(|e| matches!(e, Event::SignInNeeded))
                    .count(),
                1
            );
            assert!(transport.0.is_empty());
        }
    }
}

#[test]
fn not_found_names_no_cause_and_names_the_account() {
    const DOC: &str = "/documents/0123456789abcdef01234567";
    const TAB: &str = "/partstudios/d/0123456789abcdef01234567/m/m/e/e/features";
    let account_text =
        "Onshape couldn't find this document. The link may be wrong, the document may \
        have been deleted, or it isn't shared with the Onshape account you're signed in as \
        (Test Person). Open the link in a browser to check. (Onshape answered 404)";
    let tab_text =
        "Onshape couldn't find this document or tab. The link may be wrong, the document \
        or tab may have been deleted, or it isn't shared with the Onshape account you're signed in \
        as (Test Person). Open the link in a browser to check. (Onshape answered 404)";
    let unknown_text =
        "Onshape couldn't find this document. The link may be wrong, the document may \
        have been deleted, or it isn't shared with the Onshape account you're signed in as. Open \
        the link in a browser to check. (Onshape answered 404)";
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let sink = |_: Event| {};
    let mut transport = Scripted(std::collections::VecDeque::from([
        ("/users/sessioninfo", 200, r#"{"name":" Test Person "}"#),
        (DOC, 404, ""),
        (TAB, 404, ""),
    ]));
    let mut f = Fetcher::new(
        &mut transport,
        &clock,
        &sink,
        Arc::new(AtomicBool::new(false)),
        Duration::ZERO,
    );
    f.wait_for_sign_in(false).unwrap();
    let error = f.text("GET", DOC, "", None).unwrap_err();
    assert_eq!(error, account_text);
    assert!(fetch::only_this_item(&error));
    assert_eq!(f.text("GET", TAB, "", None).unwrap_err(), tab_text);
    // No usable name (none, or one with a line break): the sentence still reads right.
    for body in ["{}", r#"{"name":"Two\nlines"}"#] {
        let mut transport = Scripted(std::collections::VecDeque::from([
            ("/users/sessioninfo", 200, body),
            (DOC, 404, ""),
        ]));
        let mut f = Fetcher::new(
            &mut transport,
            &clock,
            &sink,
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        f.wait_for_sign_in(false).unwrap();
        assert_eq!(f.text("GET", DOC, "", None).unwrap_err(), unknown_text);
    }
    // The window's counted summary carries no name, and says the same three causes.
    let mut summary = Summary {
        failed: 1,
        ..Default::default()
    };
    summary.record_failure(&error);
    assert_eq!(
        summary.failure_guidance(),
        "1 failed: Onshape couldn't find the document. The link may be wrong, the document may \
         have been deleted, or it isn't shared with the Onshape account you're signed in as. Open \
         the link in a browser to check."
    );
    let mut summary = Summary {
        failed: 1,
        ..Default::default()
    };
    summary.record_failure(&fetch::refused_message(" (Test Person)"));
    assert_eq!(
        summary.failure_guidance(),
        "1 failed: Onshape refused access: the Onshape account you're signed in as has no access \
         to the document."
    );
}

#[test]
fn required_404_keeps_status_and_sign_in_is_cancellable() {
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let mut transport = Scripted(std::collections::VecDeque::from([("/document", 404, "")]));
    let sink = |_: Event| {};
    let cancel = Arc::new(AtomicBool::new(false));
    let mut f = Fetcher::new(
        &mut transport,
        &clock,
        &sink,
        cancel.clone(),
        Duration::ZERO,
    );
    assert!(f
        .text("GET", "/document", "", None)
        .unwrap_err()
        .ends_with(" (Onshape answered 404)"));
    let mut transport = Scripted(std::collections::VecDeque::from([
        ("/document", 401, ""),
        ("/users/sessioninfo", 401, ""),
    ]));
    let sink = |e| {
        if matches!(e, Event::SignInNeeded) {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let mut f = Fetcher::new(
        &mut transport,
        &clock,
        &sink,
        cancel.clone(),
        Duration::ZERO,
    );
    assert_eq!(
        f.text("GET", "/document", "", None).unwrap_err(),
        "Export stopped."
    );
    assert!(transport.0.is_empty());
}

#[test]
fn step_pair_collision_disabled_and_local_resume() {
    for save_step in [true, false] {
        let p = dir();
        let mut opts = Options::new(p.join("profile"), p.clone());
        assert!(opts.save_step);
        opts.save_step = save_step;
        opts.min_interval = Duration::ZERO;
        opts.state_file = Some(p.join("state"));
        let occupied = p.join("onshape - Part Studio.step");
        std::fs::write(&occupied, b"existing").unwrap();
        let events = RefCell::new(Vec::new());
        let sink = |e| events.borrow_mut().push(e);
        let clock = FakeClock(RefCell::new(UNIX_EPOCH));
        let mut fake = Fake {
            limited: false,
            missing_configuration: false,
            step: true,
            downloaded: false,
        };
        let result = export_with_transport(
            &[link()],
            &opts,
            &sink,
            Arc::new(AtomicBool::new(false)),
            &mut fake,
            &clock,
        )
        .unwrap();
        assert_eq!(result.saved, 1);
        assert_eq!(result.failed, 0);
        // Fake's document response has no name, so the fallback name is "onshape".
        let mut records = resume::load(opts.state_file.as_deref()).unwrap();
        let record = &mut records.records_mut()[0];
        let zip = std::fs::read(&record.path).unwrap();
        let member = bundle::stored_member(&zip, &format!("partstudios/{ID}/export.step"))
            .unwrap()
            .unwrap();
        assert_eq!(member, b"ISO-10303-21;END-ISO-10303-21;");
        if save_step {
            assert_eq!(
                record.path.file_name().unwrap(),
                "onshape - Part Studio (2).onshape-bundle"
            );
            let path = record.step_path.clone().unwrap();
            assert_eq!(path, record.path.with_extension("step"));
            assert_eq!(std::fs::read(&path).unwrap(), member);
            assert_eq!(
                events
                    .borrow()
                    .iter()
                    .filter(|e| matches!(e, Event::Saved { .. }))
                    .count(),
                2
            );
            std::fs::remove_file(&path).unwrap();
            // This repair has no transport at all, so it cannot make requests.
            assert_eq!(
                resume::restore_step(record).unwrap(),
                resume::RestoredStep::Written(path.clone())
            );
            assert_eq!(std::fs::read(&path).unwrap(), member);
            std::fs::remove_file(&path).unwrap();
            let before = events
                .borrow()
                .iter()
                .filter(|e| matches!(e, Event::Request { .. }))
                .count();
            let result = export_with_transport(
                &[link()],
                &opts,
                &sink,
                Arc::new(AtomicBool::new(false)),
                &mut fake,
                &clock,
            )
            .unwrap();
            assert_eq!(result.skipped, 1);
            assert_eq!(result.failed, 0);
            // Startup session and three discovery requests; repair adds zero requests.
            let after = events
                .borrow()
                .iter()
                .filter(|e| matches!(e, Event::Request { .. }))
                .count();
            assert_eq!(after - before, 4);
            assert_eq!(std::fs::read(&path).unwrap(), member);
            assert_eq!(
                resume::load(opts.state_file.as_deref()).unwrap()[0].step_path,
                Some(path)
            );
        } else {
            assert!(record.step_path.is_none());
            assert_eq!(std::fs::read(&occupied).unwrap(), b"existing");
            assert_eq!(
                std::fs::read_dir(&p)
                    .unwrap()
                    .filter(|e| e
                        .as_ref()
                        .unwrap()
                        .path()
                        .extension()
                        .is_some_and(|e| e == "step"))
                    .count(),
                1
            );
        }
        std::fs::remove_dir_all(p).unwrap();
    }
}

#[test]
fn stored_reader_rejects_truncation_and_corruption() {
    let p = dir();
    let path = p.join("saved.onshape-bundle");
    let zip = bundle::zip(&[("export.step".into(), b"shape".to_vec())]);
    std::fs::write(&path, &zip[..32]).unwrap();
    assert!(bundle::read_member(&path, "export.step").is_err());
    let mut corrupt = zip.clone();
    corrupt[41] ^= 1;
    std::fs::write(&path, &corrupt).unwrap();
    assert!(bundle::read_member(&path, "export.step").is_err());
    std::fs::write(&path, &zip).unwrap();
    assert!(bundle::read_member(&path, "missing").unwrap().is_none());
    assert_eq!(
        bundle::read_member(&path, "export.step").unwrap().unwrap(),
        b"shape"
    );
    std::fs::remove_dir_all(p).unwrap();
}

const ASM: &str = "abcdef0123456789abcdef01";
struct AssemblyFake {
    inner: Fake,
    status: &'static str,
    requests: usize,
    translations: usize,
}
impl Transport for AssemblyFake {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        self.requests += 1;
        let text = if path.ends_with("/elements") {
            json!([
                {"id":ASM,"name":"Assembly","elementType":"ASSEMBLY"},
                {"id":ID,"name":"Part Studio","elementType":"PARTSTUDIO"}
            ])
            .to_string()
        } else if path.starts_with("/assemblies/") {
            self.translations += 1;
            assert_eq!(
                path,
                format!("/assemblies/d/{ID}/w/{ID}/e/{ASM}/translations")
            );
            assert_eq!(method, "POST");
            assert!(!binary);
            assert_eq!(
                body,
                Some(json!({"formatName":"STEP","storeInDocument":false,
                "notifyUser":false,"triggerAutoDownload":false,"includeExportIds":false,
                "stepVersionString":"AP242","stepUnit":"METER"}))
            );
            json!({"id":"job","requestState":"ACTIVE"}).to_string()
        } else if path == "/translations/job" {
            json!({"requestState":self.status,"resultExternalDataIds":["assembly"]}).to_string()
        } else if path.ends_with("/externaldata/assembly") {
            assert!(binary);
            "ISO-10303-21;assembly placed partsEND-ISO-10303-21;".into()
        } else {
            return self.inner.call(method, path, query, body, binary);
        };
        Ok(Response {
            status: 200,
            text,
            retry_after: None,
            remaining: None,
        })
    }
}
#[test]
fn assemblies_export_fail_disable_and_resume() {
    for (save_step, status) in [(true, "DONE"), (true, "FAILED"), (false, "DONE")] {
        let p = dir();
        let mut opts = Options::new(p.join("profile"), p.clone());
        opts.save_step = save_step;
        opts.min_interval = Duration::ZERO;
        opts.state_file = Some(p.join("state"));
        let events = RefCell::new(Vec::new());
        let sink = |e| events.borrow_mut().push(e);
        let clock = FakeClock(RefCell::new(UNIX_EPOCH));
        let mut fake = AssemblyFake {
            inner: Fake {
                limited: false,
                missing_configuration: false,
                step: true,
                downloaded: false,
            },
            status,
            requests: 0,
            translations: 0,
        };
        let result = export_with_transport(
            &[link()],
            &opts,
            &sink,
            Arc::new(AtomicBool::new(false)),
            &mut fake,
            &clock,
        )
        .unwrap();
        assert!(p.join("onshape - Part Studio.onshape-bundle").is_file());
        assert_eq!(fake.translations, usize::from(save_step));
        assert_eq!(result.failed, usize::from(save_step && status == "FAILED"));
        assert!(events.borrow().iter().any(
            |e| matches!(e, Event::Progress { total, .. } if *total == if save_step {2} else {1})
        ));
        if save_step && status == "DONE" {
            let path = p.join("onshape - Assembly.step");
            assert_eq!(
                std::fs::read(&path).unwrap(),
                b"ISO-10303-21;assembly placed partsEND-ISO-10303-21;"
            );
            assert!(p.join("onshape - Part Studio.step").is_file());
            assert!(!p.join("onshape - Assembly.onshape-bundle").exists());
            let mut records = resume::load(opts.state_file.as_deref()).unwrap();
            let record = records
                .records_mut()
                .iter_mut()
                .find(|r| r.element == ASM)
                .unwrap();
            let before = fake.requests;
            assert!(resume::saved(std::slice::from_ref(record), ID, ASM, "mid"));
            assert_eq!(
                resume::restore_step(record).unwrap(),
                resume::RestoredStep::Unchanged
            );
            assert_eq!(fake.requests, before); // local resume uses zero requests
            let before = fake.translations;
            let result = export_with_transport(
                &[format!("{}/e/{ASM}", link())],
                &opts,
                &sink,
                Arc::new(AtomicBool::new(false)),
                &mut fake,
                &clock,
            )
            .unwrap();
            assert_eq!(result.skipped, 1);
            assert_eq!(fake.translations, before);
        } else if save_step {
            assert!(events.borrow().iter().any(|e| matches!(e, Event::Error { plain } if plain.starts_with("Onshape could not export the assembly Assembly to STEP.") && plain.ends_with("(Onshape answered FAILED)"))));
        } else {
            assert_eq!(events.borrow().iter().filter(|e| matches!(e, Event::Step { text } if text == "Skipping assemblies: STEP files are turned off.")).count(), 1);
        }
        std::fs::remove_dir_all(p).unwrap();
    }
}

#[test]
fn macos_browser_runs_as_its_own_app() {
    // Started through `open`, Chrome is its own app to macOS, so what its updater does to an
    // app bundle is never charged to Lifeboat ("Lifeboat was prevented from modifying apps").
    let exe = Path::new("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
    assert_eq!(
        browser::app_bundle(exe),
        Some(PathBuf::from("/Applications/Google Chrome.app"))
    );
    assert_eq!(
        browser::app_bundle(Path::new("/usr/bin/google-chrome")),
        None
    );

    let profile = Path::new("/Users/x/Library/Application Support/Lifeboat/browser profile");
    let ps = "  101 /usr/bin/other --user-data-dir=/elsewhere\n\
  202 /Applications/Google Chrome.app/Contents/Frameworks/Helper --type=renderer --user-data-dir=/Users/x/Library/Application Support/Lifeboat/browser profile\n\
  303 /Applications/Google Chrome.app/Contents/MacOS/Google Chrome --user-data-dir=/Users/x/Library/Application Support/Lifeboat/browser profile --remote-debugging-port=0\n";
    assert_eq!(browser::main_pid_in(ps, profile), Some(303));
    assert_eq!(browser::main_pid_in("", profile), None);
}

#[test]
fn damaged_progress_preserves_readable_rows() {
    let p = dir();
    let state = p.join("state.json");
    let file = p.join("saved");
    std::fs::write(&file, b"saved").unwrap();
    let row = json!({"document": ID, "element": ID, "microversion": "mid", "path": file});
    std::fs::write(&state, format!(" \n[{row},{{")).unwrap();
    let records = resume::load(Some(&state)).unwrap();
    assert_eq!(records.len(), 1);
    std::fs::write(&state, b"").unwrap();
    assert!(resume::load(Some(&state)).unwrap().is_empty());
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn saved_sizes_are_preserved_without_reading_contents() {
    let p = dir();
    let state = p.join("state.json");
    let file = p.join("saved");
    std::fs::write(&file, b"original").unwrap();
    let rows = vec![
        json!({"document": ID, "element": ID, "microversion": "mid", "path": file, "file_size": 8}),
    ];
    resume::store(Some(&state), &rows).unwrap();
    let stored: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    assert!(stored[0].get("file_crc32").is_none());
    std::fs::write(&file, b"replaced").unwrap();
    let records = resume::load(Some(&state)).unwrap();
    assert_eq!(records.len(), 1); // Equal-size changes need no full checksum scan.
    std::fs::write(&file, b"short").unwrap();
    assert!(!resume::saved_host(
        &records,
        "cad.onshape.com",
        ID,
        ID,
        "mid"
    ));
    resume::store(Some(&state), &records).unwrap();
    assert!(resume::load(Some(&state)).unwrap().is_empty());
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn portable_bundle_names() {
    for name in [
        "CON",
        "aux.txt",
        "LPT1",
        "name. .",
        &"界".repeat(200),
        &"x".repeat(200),
        &format!("CON.{}", "x".repeat(100)),
    ] {
        let safe = bundle::safe_name(name);
        assert!(!safe.ends_with(['.', ' ']));
        assert!(safe.chars().count() <= 80);
        assert!(!["CON", "AUX", "LPT1"]
            .contains(&safe.split('.').next().unwrap().to_uppercase().as_str()));
    }
}

#[test]
fn resume_recovers_bundle_without_progress_and_restores_missing_step() {
    let p = dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(p.join("state"));
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let mut fake = Fake {
        limited: false,
        missing_configuration: false,
        step: true,
        downloaded: false,
    };
    let run = |fake: &mut Fake| {
        export_with_transport(
            &[link()],
            &opts,
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            fake,
            &clock,
        )
        .unwrap()
    };
    assert_eq!(run(&mut fake).saved, 1);
    let records = resume::load(opts.state_file.as_deref()).unwrap();
    let step = records[0].step_path.as_ref().unwrap();
    std::fs::remove_file(step).unwrap();
    std::fs::write(opts.state_file.as_ref().unwrap(), b"broken").unwrap();
    let result = run(&mut fake);
    assert_eq!((result.saved, result.skipped, result.failed), (0, 1, 0));
    assert_eq!(
        std::fs::read(step).unwrap(),
        b"ISO-10303-21;END-ISO-10303-21;"
    );
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn truncated_archive_is_not_saved() {
    let p = dir();
    let path = p.join("saved.onshape-bundle");
    let bytes = bundle::zip(&[("manifest.json".into(), b"{}".to_vec())]);
    std::fs::write(&path, &bytes[..bytes.len() - 22]).unwrap();
    let record = serde_json::from_value(
        json!({"document": ID, "element": ID, "microversion": "mid", "path": path}),
    )
    .unwrap();
    assert!(!resume::saved(&[record], ID, ID, "mid"));
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn assembly_without_progress_is_reexported_without_sidecars() {
    let p = dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(p.join("progress/state"));
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let mut fake = AssemblyFake {
        inner: Fake {
            limited: false,
            missing_configuration: false,
            step: true,
            downloaded: false,
        },
        status: "DONE",
        requests: 0,
        translations: 0,
    };
    let run = |fake: &mut AssemblyFake| {
        export_with_transport(
            &[format!("{}/e/{ASM}", link())],
            &opts,
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            fake,
            &clock,
        )
        .unwrap()
    };
    assert_eq!(run(&mut fake).failed, 1);
    let path = p.join("onshape - Assembly.step");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"ISO-10303-21;assembly placed partsEND-ISO-10303-21;"
    );
    assert_eq!(saved_entries(&p), 1);
    std::fs::create_dir(p.join("progress")).unwrap();
    assert_eq!(run(&mut fake).saved, 1);
    assert_eq!(fake.translations, 2);
    assert_eq!(run(&mut fake).skipped, 1);
    let records = resume::load(opts.state_file.as_deref()).unwrap();
    let saved = records[0].path.clone();
    std::fs::write(&saved, b"short").unwrap();
    assert_eq!(run(&mut fake).saved, 1);
    assert_eq!(fake.translations, 3);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"ISO-10303-21;assembly placed partsEND-ISO-10303-21;"
    );
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn export_cleans_dead_process_temps_but_keeps_live_writes() {
    let p = dir();
    let progress_dir = p.join("progress");
    std::fs::create_dir(&progress_dir).unwrap();
    let stale = p.join("assembly.tmp-4294967295-4");
    let bundle = p.join("bundle.tmp-4294967295-5");
    let progress = progress_dir.join("state.tmp-4294967295-6");
    let unrelated = p.join("notes.tmp-other");
    let own = p.join(format!("own.tmp-{}-8", std::process::id()));
    let aged = p.join(format!("aged.tmp-{}-9", std::process::id()));
    std::fs::write(&own, b"current").unwrap();
    std::fs::write(&aged, b"old").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&aged)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(86401))
        .unwrap();
    for path in [&stale, &bundle, &progress, &unrelated] {
        std::fs::write(path, b"partial").unwrap();
    }
    use std::io::BufRead;
    let mut writer = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::hold_export_temp",
            "--ignored",
            "--nocapture",
        ])
        .env("ONSHAPE_TEMP_TEST", &p)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let active = p.join(format!("active.tmp-{}-7", writer.id()));
    let mut output = std::io::BufReader::new(writer.stdout.take().unwrap());
    loop {
        let mut line = String::new();
        assert_ne!(output.read_line(&mut line).unwrap(), 0);
        if line.trim() == "locked" {
            break;
        }
    }
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.state_file = Some(progress_dir.join("state"));
    let mut fake = Fake {
        limited: false,
        missing_configuration: false,
        step: false,
        downloaded: false,
    };
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let run = |fake: &mut Fake| {
        export_with_transport(
            &[],
            &opts,
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            fake,
            &clock,
        )
        .unwrap()
    };
    assert_eq!(run(&mut fake).failed, 0);
    assert!(!stale.exists());
    assert!(!bundle.exists());
    assert!(!progress.exists());
    assert!(active.exists());
    assert!(unrelated.exists());
    assert!(own.exists());
    assert!(!aged.exists());
    assert_eq!(std::fs::read(&active).unwrap(), b"partial");
    writer.kill().unwrap();
    assert!(!writer.wait().unwrap().success());
    assert_eq!(run(&mut fake).failed, 0);
    assert!(!active.exists());
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
#[ignore = "started by the temporary file cleanup test"]
fn hold_export_temp() {
    use std::io::{Read, Write};
    let path = PathBuf::from(std::env::var_os("ONSHAPE_TEMP_TEST").unwrap())
        .join(format!("active.tmp-{}-7", std::process::id()));
    std::fs::write(&path, b"partial").unwrap();
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    let _file = file;
    println!("locked");
    std::io::stdout().flush().unwrap();
    std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
}

#[test]
fn bundle_resume_checks_tail_without_scanning_payload() {
    let p = dir();
    let path = p.join("saved.onshape-bundle");
    let mut bytes = bundle::zip(&[("payload".into(), b"data".to_vec())]);
    bytes[37] ^= 1;
    std::fs::write(&path, &bytes).unwrap();
    let record = serde_json::from_value(
        json!({"document": ID, "element": ID, "microversion": "mid", "path": path}),
    )
    .unwrap();
    assert!(resume::saved(&[record], ID, ID, "mid"));
    std::fs::remove_dir_all(p).unwrap();
}

struct AssemblyScenario {
    inner: AssemblyFake,
    polls: usize,
    active: usize,
    result: Value,
    empty: bool,
    pinned: bool,
    version: bool,
    denied: bool,
}
impl Transport for AssemblyScenario {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        let value = if path.starts_with("/assemblies/") {
            if self.denied {
                return Ok(Response {
                    status: 403,
                    text: String::new(),
                    retry_after: None,
                    remaining: None,
                });
            }
            if self.pinned {
                assert!(path.contains("/w/"));
            }
            if self.version {
                assert!(path.contains("/v/"));
            }
            if self.result["requestState"] == "ACTIVE" {
                self.result.clone()
            } else {
                json!({"id":"job", "requestState":"ACTIVE"})
            }
        } else if self.pinned && self.polls > 0 && path.ends_with("/currentmicroversion") {
            json!({"microversion":"moved"})
        } else if path == "/translations/job" {
            self.polls += 1;
            if self.polls <= self.active {
                json!({"id":"job", "requestState":"ACTIVE"})
            } else {
                self.result.clone()
            }
        } else if self.empty && path.contains("/externaldata/") {
            return Ok(Response {
                status: 200,
                text: String::new(),
                retry_after: None,
                remaining: None,
            });
        } else {
            return self.inner.call(method, path, query, body, binary);
        };
        Ok(Response {
            status: 200,
            text: value.to_string(),
            retry_after: None,
            remaining: None,
        })
    }
}
fn assembly_scenario(case: &str) {
    let p = dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let mut fake = AssemblyScenario {
        inner: AssemblyFake {
            inner: Fake {
                limited: false,
                missing_configuration: false,
                step: true,
                downloaded: false,
            },
            status: "DONE",
            requests: 0,
            translations: 0,
        },
        polls: 0,
        active: match case {
            "long" => 25,
            "timeout" => usize::MAX,
            _ => 0,
        },
        result: match case {
            "job" => json!({"requestState":"ACTIVE"}),
            "absent" => json!({"requestState":"DONE"}),
            "missing" => json!({"requestState":"DONE","resultExternalDataIds":[""]}),
            "multiple" => json!({"requestState":"DONE","resultExternalDataIds":["a","b"]}),
            "failed" => json!({"requestState":"FAILED"}),
            _ => json!({"requestState":"DONE","resultExternalDataIds":["assembly"]}),
        },
        empty: case == "empty",
        pinned: case == "revision",
        version: case == "version",
        denied: case == "denied",
    };
    let input = if case == "version" {
        link().replace("/w/", "/v/")
    } else {
        link()
    };
    let events = RefCell::new(Vec::new());
    let result = export_with_transport(
        &[format!("{input}/e/{ASM}")],
        &opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        &mut fake,
        &clock,
    )
    .unwrap();
    if case == "job" {
        assert!(events
            .borrow()
            .iter()
            .any(|e| matches!(e, Event::Error {plain} if plain.contains("translation job id"))));
    }
    if matches!(case, "missing" | "multiple" | "absent") {
        assert!(events
            .borrow()
            .iter()
            .any(|e| matches!(e, Event::Error {plain} if plain.contains("one STEP result"))));
    }
    if matches!(case, "failed" | "denied") {
        assert!(events
            .borrow()
            .iter()
            .any(|e| matches!(e, Event::Error {plain} if plain.contains("referenced documents"))));
    }
    assert_eq!(
        result.saved,
        usize::from(matches!(case, "long" | "version" | "revision")),
        "{case}"
    );
    assert_eq!(
        result.failed,
        usize::from(!matches!(case, "long" | "version" | "revision")),
        "{case}"
    );
    if result.failed > 0 {
        assert_eq!(saved_entries(&p), 0, "{case}");
    }
    if case == "long" {
        assert!(clock.now().duration_since(UNIX_EPOCH).unwrap() >= Duration::from_secs(50));
    }
    if case == "timeout" {
        assert_eq!(
            clock.now().duration_since(UNIX_EPOCH).unwrap(),
            Duration::from_secs(600)
        );
    }
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn assembly_regression_long() {
    assembly_scenario("long");
}
#[test]
fn assembly_regression_empty() {
    assembly_scenario("empty");
}
#[test]
fn assembly_regression_revision() {
    assembly_scenario("revision");
}
#[test]
fn assembly_regression_timeout() {
    assembly_scenario("timeout");
}
#[test]
fn assembly_regression_missing() {
    assembly_scenario("missing");
}
#[test]
fn assembly_regression_multiple() {
    assembly_scenario("multiple");
}
#[test]
fn assembly_regression_failed() {
    assembly_scenario("failed");
}

/// Part Studios whose STEP Onshape translates slowly: the first `slow` of them never finish, the
/// others after `polls` polls.
struct SlowParts {
    fake: Fake,
    slow: usize,
    polls: usize,
    started: usize,
    asked: usize,
}
impl Transport for SlowParts {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        let done = json!({"requestState":"DONE", "resultExternalDataIds":["step"]});
        let value = if path.ends_with("/export/step") {
            self.started += 1;
            self.asked = 0;
            json!({"id":"job", "requestState":"ACTIVE"})
        } else if path == "/translations/job" {
            self.asked += 1;
            if self.started <= self.slow || self.asked < self.polls {
                json!({"id":"job", "requestState":"ACTIVE"})
            } else {
                done
            }
        } else {
            return self.fake.call(method, path, query, body, binary);
        };
        Ok(Response {
            status: 200,
            text: value.to_string(),
            retry_after: None,
            remaining: None,
        })
    }
}
fn slow_parts(documents: usize, slow: usize, polls: usize) -> (Summary, SlowParts, Duration) {
    let p = dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    let links: Vec<_> = (0..documents)
        .map(|n| link().replacen(ID, &format!("{n:024x}"), 1))
        .collect();
    let mut server = SlowParts {
        fake: Fake {
            limited: false,
            missing_configuration: false,
            step: true,
            downloaded: false,
        },
        slow,
        polls,
        started: 0,
        asked: 0,
    };
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let summary = export_with_transport(
        &links,
        &opts,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        &mut server,
        &clock,
    )
    .unwrap();
    std::fs::remove_dir_all(p).unwrap();
    let took = clock.now().duration_since(UNIX_EPOCH).unwrap();
    (summary, server, took)
}
#[test]
fn a_part_studio_that_translates_for_minutes_is_saved() {
    let (summary, server, took) = slow_parts(1, 0, 45);
    assert_eq!((summary.saved, summary.failed), (1, 0));
    assert_eq!(server.asked, 45);
    assert_eq!(took, Duration::from_secs(20 * 2 + 25 * 10));
}
#[test]
fn part_studios_that_never_finish_do_not_block_the_next_one() {
    let (summary, server, took) = slow_parts(7, 6, 1);
    assert!(summary.halted.is_none());
    assert_eq!((summary.saved, summary.failed, server.started), (1, 6, 7));
    assert_eq!(took, Duration::from_secs(6 * 600 + 2));
}

#[test]
fn assembly_poll_wait_stops_promptly() {
    struct StopClock {
        cancel: Arc<AtomicBool>,
        elapsed: RefCell<Duration>,
    }
    impl Clock for StopClock {
        fn now(&self) -> SystemTime {
            UNIX_EPOCH + *self.elapsed.borrow()
        }
        fn sleep(&self, d: Duration) {
            *self.elapsed.borrow_mut() += d;
            self.cancel.store(true, Ordering::Relaxed);
        }
    }
    let p = dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    let cancel = Arc::new(AtomicBool::new(false));
    let clock = StopClock {
        cancel: cancel.clone(),
        elapsed: RefCell::new(Duration::ZERO),
    };
    let mut fake = AssemblyFake {
        inner: Fake {
            limited: false,
            missing_configuration: false,
            step: true,
            downloaded: false,
        },
        status: "ACTIVE",
        requests: 0,
        translations: 0,
    };
    let result = export_with_transport(
        &[format!("{}/e/{ASM}", link())],
        &opts,
        &|_| {},
        cancel,
        &mut fake,
        &clock,
    )
    .unwrap();
    assert!(result.stopped);
    assert!(*clock.elapsed.borrow() <= Duration::from_millis(100));
    assert_eq!(saved_entries(&p), 0);
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn assembly_same_names_keep_distinct_files_and_resume() {
    struct SameNames(AssemblyScenario);
    impl Transport for SameNames {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            if path.ends_with("/elements") {
                return Ok(Response {
                    status: 200,
                    retry_after: None,
                    remaining: None,
                    text: json!([
                        {"id":ASM,"name":"Shared","elementType":"ASSEMBLY"},
                        {"id":"second","name":"Shared","elementType":"ASSEMBLY"},
                        {"id":ID,"name":"Shared","elementType":"PARTSTUDIO"}
                    ])
                    .to_string(),
                });
            }
            self.0.call(method, path, query, body, binary)
        }
    }
    let p = dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(p.join("state"));
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let mut fake = SameNames(AssemblyScenario {
        inner: AssemblyFake {
            inner: Fake {
                limited: false,
                missing_configuration: false,
                step: true,
                downloaded: false,
            },
            status: "DONE",
            requests: 0,
            translations: 0,
        },
        polls: 0,
        active: 0,
        result: json!({"requestState":"DONE","resultExternalDataIds":["assembly"]}),
        empty: false,
        pinned: false,
        version: false,
        denied: false,
    });
    let run = |fake: &mut SameNames| {
        export_with_transport(
            &[link()],
            &opts,
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            fake,
            &clock,
        )
        .unwrap()
    };
    assert_eq!(run(&mut fake).saved, 3);
    let state = resume::load(opts.state_file.as_deref()).unwrap();
    assert_eq!(state.len(), 3);
    let paths: std::collections::HashSet<_> = state.iter().map(|r| r.path.clone()).collect();
    assert_eq!(paths.len(), 3);
    for r in state.iter().filter(|r| r.element != ID) {
        assert_eq!(
            std::fs::read(&r.path).unwrap(),
            b"ISO-10303-21;assembly placed partsEND-ISO-10303-21;"
        );
    }
    assert!(p.join("onshape - Shared (3).step").is_file());
    let before = fake.0.polls;
    assert_eq!(run(&mut fake).skipped, 3);
    assert_eq!(fake.0.polls, before);
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn assembly_regression_version() {
    assembly_scenario("version");
}

#[test]
fn assembly_regression_job() {
    assembly_scenario("job");
}

#[test]
fn assembly_regression_absent() {
    assembly_scenario("absent");
}

#[test]
fn assembly_regression_denied() {
    assembly_scenario("denied");
}

#[test]
fn bundle_records_missing_optional_members_and_payload_integrity() {
    let p = bundle_case_dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let mut fake = Fake {
        limited: false,
        missing_configuration: true,
        step: true,
        downloaded: false,
    };
    let mut f = Fetcher::new(
        &mut fake,
        &clock,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        Duration::ZERO,
    );
    let (path, step, _, _) = bundle::save(
        &mut f,
        &parse_link(&link()).unwrap(),
        "mid",
        "Document",
        None,
        &json!({"id":ID,"name":"Part Studio"}),
        &opts,
    )
    .unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let manifest: Value = serde_json::from_slice(
        bundle::stored_member(&bytes, "manifest.json")
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        manifest["omitted"][0]["member"],
        format!("partstudios/{ID}/configuration.json")
    );
    assert_eq!(manifest["omitted"][0]["status"], 404);
    assert_eq!(manifest["consistent"], true);
    for (name, source) in manifest["file_sources"].as_object().unwrap() {
        let data = bundle::stored_member(&bytes, name).unwrap().unwrap();
        assert_eq!(bundle::read_member(&path, name).unwrap().unwrap(), data);
        assert_eq!(source["microversion"], "mid");
        if name != "manifest.json" {
            assert_eq!(source["size"], data.len() as u64);
            assert_eq!(source["crc32"], bundle::crc32(data));
        }
    }
    let member = bundle::read_member(&path, &format!("partstudios/{ID}/export.step"))
        .unwrap()
        .unwrap();
    assert_eq!(std::fs::read(step.unwrap()).unwrap(), member);
    std::fs::remove_dir_all(p).unwrap();
}

struct BundleCases {
    inner: Fake,
    features: Value,
    parts: Value,
    moved: bool,
    required_missing: bool,
}
impl Transport for BundleCases {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        let text = if path.ends_with("/features") {
            Some(self.features.to_string())
        } else if path.starts_with("/parts/") {
            Some(self.parts.to_string())
        } else if path.ends_with("/currentmicroversion") && self.moved {
            Some(json!({"microversion":"moved"}).to_string())
        } else if path.ends_with("/configuration") {
            Some(json!({"configurationParameters":[{"parameterId":"size","defaultValue":"small"}],"currentConfiguration":[{"parameterId":"size","parameterValue":"large"}]}).to_string())
        } else {
            None
        };
        if self.required_missing && path.ends_with("/sketches") {
            return Ok(Response {
                status: 404,
                text: String::new(),
                retry_after: None,
                remaining: None,
            });
        }
        if let Some(text) = text {
            return Ok(Response {
                status: 200,
                text,
                retry_after: None,
                remaining: None,
            });
        }
        self.inner.call(method, path, query, body, binary)
    }
}

#[test]
fn bundle_empty_configured_studio_and_required_failures() {
    for (moved, required_missing) in [(false, false), (true, false), (false, true)] {
        let p = bundle_case_dir();
        let opts = Options::new(p.join("profile"), p.clone());
        let clock = FakeClock(RefCell::new(UNIX_EPOCH));
        let mut fake = BundleCases {
            inner: Fake {
                limited: false,
                missing_configuration: false,
                step: true,
                downloaded: false,
            },
            features: json!({"features":[]}),
            parts: json!([]),
            moved,
            required_missing,
        };
        let mut f = Fetcher::new(
            &mut fake,
            &clock,
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        let result = bundle::save(
            &mut f,
            &parse_link(&link()).unwrap(),
            "mid",
            "Document",
            None,
            &json!({"id":ID}),
            &opts,
        );
        if moved || required_missing {
            assert!(result.is_err());
            assert!(!p.join("Document - Part Studio.onshape-bundle").exists());
        } else {
            let (path, step, no_step, _) = result.unwrap();
            assert!(no_step);
            assert!(step.is_none());
            assert!(!fake.inner.downloaded);
            let configuration: Value = serde_json::from_slice(
                &bundle::read_member(&path, &format!("partstudios/{ID}/configuration.json"))
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(
                configuration["currentConfiguration"][0]["parameterValue"],
                "large"
            );
        }
        std::fs::remove_dir_all(p).unwrap();
    }
}

fn bundle_case_dir() -> PathBuf {
    dir()
}

#[test]
fn bundle_preserves_sketch_variable_surface_and_derived_features() {
    for (feature, parts, has_step) in [
        (
            json!({"featureType":"newSketch","featureId":"sketch"}),
            json!([]),
            false,
        ),
        (
            json!({"featureType":"assignVariable","featureId":"variable","parameters":[{"parameterId":"value","expression":"12 mm"}]}),
            json!([]),
            false,
        ),
        (
            json!({"featureType":"extrude","featureId":"surface","parameters":[{"parameterId":"bodyType","value":"SURFACE"}]}),
            json!([{"bodyType":"sheet"}]),
            true,
        ),
        (
            json!({"featureType":"derived","featureId":"derived","parameters":[{"parameterId":"buildFunction","namespace":"unavailable"}]}),
            json!([{"bodyType":"solid"}]),
            true,
        ),
    ] {
        let p = bundle_case_dir();
        let opts = Options::new(p.join("profile"), p.clone());
        let clock = FakeClock(RefCell::new(UNIX_EPOCH));
        let features = json!({"features":[feature]});
        let mut fake = BundleCases {
            inner: Fake {
                limited: false,
                missing_configuration: false,
                step: true,
                downloaded: false,
            },
            features: features.clone(),
            parts,
            moved: false,
            required_missing: false,
        };
        let mut f = Fetcher::new(
            &mut fake,
            &clock,
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        let (path, step, _, _) = bundle::save(
            &mut f,
            &parse_link(&link()).unwrap(),
            "mid",
            "Document",
            None,
            &json!({"id":ID}),
            &opts,
        )
        .unwrap();
        assert_eq!(step.is_some(), has_step);
        let saved: Value = serde_json::from_slice(
            &bundle::read_member(&path, &format!("partstudios/{ID}/features.json"))
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(saved, features);
        std::fs::remove_dir_all(p).unwrap();
    }
}

#[test]
fn a_design_with_its_end_mark_up_never_looks_whole() {
    let p = bundle_case_dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(p.join("state"));
    let events = RefCell::new(Vec::new());
    let views = RefCell::new(Vec::new());
    let sink = |e| match e {
        Event::Overview(view) => views.borrow_mut().push(view),
        e => events.borrow_mut().push(e),
    };
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let mut fake = BundleCases {
        inner: Fake {
            limited: false,
            missing_configuration: false,
            step: true,
            downloaded: false,
        },
        features: json!({"rollbackIndex": 2, "features": [
            {"featureType": "newSketch", "featureId": "a", "parameters": []},
            {"featureType": "newSketch", "featureId": "b", "parameters": []},
            {"featureType": "fillet", "featureId": "c", "parameters": []},
        ]}),
        parts: json!([{"bodyType": "solid"}]),
        moved: false,
        required_missing: false,
    };
    // Also when nothing changed since: the saved file is still not the whole part.
    for round in 1..=2 {
        let result = export_with_transport(
            &[link()],
            &opts,
            &sink,
            Arc::new(AtomicBool::new(false)),
            &mut fake,
            &clock,
        )
        .unwrap();
        assert_eq!((result.saved, result.skipped), (2 - round, round - 1));
        let marks = events.borrow();
        let marks = marks.iter().filter(|e| {
            matches!(
                e,
                Event::EndMark {
                    step: 2,
                    steps: 3,
                    ..
                }
            )
        });
        assert_eq!(marks.count(), round);
        let last = views.borrow().last().unwrap().clone();
        let words = last.documents[0].end_mark.clone().unwrap();
        assert!(words.contains("step 2 of 3"), "{words}");
        let page = std::fs::read_to_string(p.join("index.html")).unwrap();
        assert!(page.contains("step 2 of 3"));
    }
    // A file that was named just before a crash is taken over with its end mark.
    let marks: Vec<_> = std::fs::read_dir(&p)
        .unwrap()
        .filter_map(|entry| resume::end_mark_of(&entry.unwrap().path()))
        .collect();
    assert_eq!(marks, [[2, 3]]);
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn windows_output_paths_preserve_selected_folders() {
    for (input, expected) in [
        ("Z:/deep/folder. /export", r"\\?\Z:\deep\folder. \export"),
        (r"\\server\share\folder. ", r"\\?\UNC\server\share\folder. "),
        (r"\\?\Z:\folder", r"\\?\Z:\folder"),
    ] {
        assert_eq!(bundle::windows_output_path(input).unwrap(), expected);
    }
    assert!(bundle::windows_output_path("Z:relative").is_err());
    let deep = format!("Z:/{}", "folder/".repeat(50));
    let path = bundle::windows_output_path(&deep).unwrap();
    for suffix in [
        "design.onshape-bundle",
        "design.step",
        "design.onshape-bundle.tmp-12345-999",
    ] {
        assert!(format!("{path}{suffix}").starts_with(r"\\?\Z:\"));
    }
}

#[test]
fn unicode_output_names_leave_room_for_temporary_suffix() {
    let name = bundle::safe_name(&"界".repeat(80));
    assert!(name.len() + ".onshape-bundle.tmp-4294967295-18446744073709551615".len() <= 255);
}

#[test]
fn output_collision_matches_case_for_both_extensions() {
    let names = ["Design - Base.onshape-bundle", "other.step"];
    assert!(bundle::output_collision(
        "design - base",
        names.iter().copied()
    ));
    assert!(bundle::output_collision("OTHER", names.iter().copied()));
    assert!(!bundle::output_collision("new", names.iter().copied()));
}

#[test]
fn save_error_explains_volume_file_size_limit() {
    let message = bundle::save_error("File too large");
    assert!(message.contains("FAT32"));
    assert!(message.contains("4 GB"));
    assert!(message.contains("exFAT"));
    assert!(message.contains("File too large"));
    assert!(!bundle::save_error("Permission denied (os error 13)").contains("FAT32"));
    assert_eq!(
        bundle::display_path(Path::new(r"\\?\C:\Exports\a.step")),
        PathBuf::from(r"C:\Exports\a.step")
    );
    assert_eq!(
        bundle::display_path(Path::new(r"\\?\UNC\server\share\a.step")),
        PathBuf::from(r"\\server\share\a.step")
    );
}

#[test]
fn bundle_manifest_matches_documented_contract() {
    let doc = include_str!("../../../docs/onshape-bundle.md");
    let fields: std::collections::BTreeMap<_, _> = doc
        .lines()
        .filter(|line| line.starts_with("| "))
        .map(|line| line.split('|').map(str::trim).collect::<Vec<_>>())
        .filter(|cells| cells[1] != "Field" && cells[1] != "---")
        .map(|cells| (cells[1], (cells[2], cells[3])))
        .collect();
    assert!(!fields.is_empty());
    fn check(
        value: &Value,
        path: &str,
        fields: &std::collections::BTreeMap<&str, (&str, &str)>,
        seen: &mut std::collections::BTreeSet<String>,
    ) {
        if !path.is_empty() {
            let (kind, _) = fields
                .get(path)
                .unwrap_or_else(|| panic!("undocumented field: {path}"));
            assert!(
                match *kind {
                    "string" => value.is_string(),
                    "integer" => value.as_u64().is_some(),
                    "boolean" => value.is_boolean(),
                    "object" => value.is_object(),
                    "array" => value.is_array(),
                    "any" => true,
                    _ => panic!("unknown documented type: {kind}"),
                },
                "wrong type for {path}"
            );
            seen.insert(path.to_owned());
        }
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    let child_path = if path.is_empty() {
                        key.clone()
                    } else if path == "file_sources" {
                        format!("{path}.*")
                    } else {
                        format!("{path}.{key}")
                    };
                    check(child, &child_path, fields, seen);
                }
                let prefix = if path.is_empty() {
                    String::new()
                } else {
                    format!("{path}.")
                };
                for (field, (_, presence)) in fields {
                    if let Some(key) = field.strip_prefix(&prefix) {
                        if !key.contains('.')
                            && !key.contains('[')
                            && key != "*"
                            && *presence == "required"
                        {
                            assert!(map.contains_key(key), "missing required field {field}");
                        }
                    }
                }
            }
            Value::Array(items) => {
                for item in items {
                    check(item, &format!("{path}[]"), fields, seen);
                }
            }
            _ => {}
        }
    }
    struct ContractTransport {
        fake: Fake,
        no_parts: bool,
    }
    impl Transport for ContractTransport {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            if path.starts_with("/parts/") || path.starts_with("/variables/") {
                let (status, text) = if self.fake.missing_configuration {
                    (404, String::new())
                } else if path.starts_with("/parts/") {
                    (
                        200,
                        if self.no_parts {
                            "[]"
                        } else {
                            "[{\"partId\":\"p\"}]"
                        }
                        .into(),
                    )
                } else {
                    (200, "[]".into())
                };
                return Ok(Response {
                    status,
                    text,
                    retry_after: None,
                    remaining: None,
                });
            }
            self.fake.call(method, path, query, body, binary)
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for step in [false, true] {
        for (missing_configuration, no_parts) in [(false, false), (true, false), (false, true)] {
            let p = dir();
            let opts = Options::new(p.join("profile"), p.clone());
            let clock = FakeClock(RefCell::new(UNIX_EPOCH));
            let sink = |_: Event| {};
            let mut fake = ContractTransport {
                no_parts,
                fake: Fake {
                    limited: false,
                    missing_configuration,
                    step,
                    downloaded: false,
                },
            };
            let mut fetcher = Fetcher::new(
                &mut fake,
                &clock,
                &sink,
                Arc::new(AtomicBool::new(false)),
                Duration::ZERO,
            );
            let link = parse_link(&link()).unwrap();
            let (path, sidecar, _, _) = bundle::save(
                &mut fetcher,
                &link,
                "mid",
                "Document",
                step.then_some("Branch"),
                &json!({"id": ID, "name": "Part Studio"}),
                &opts,
            )
            .unwrap();
            let bytes = std::fs::read(&path).unwrap();
            let manifest: Value = serde_json::from_slice(
                bundle::stored_member(&bytes, "manifest.json")
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
            check(&manifest, "", &fields, &mut seen);
            let mut offset = 0;
            let mut names = Vec::new();
            while bytes[offset..offset + 4] == 0x04034b50u32.to_le_bytes() {
                let u16_at = |i| u16::from_le_bytes(bytes[i..i + 2].try_into().unwrap()) as usize;
                let u32_at = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
                assert_eq!(u16_at(offset + 8), 0);
                let start = offset + 30 + u16_at(offset + 26);
                assert_eq!(u16_at(offset + 28), 0);
                let name = std::str::from_utf8(&bytes[offset + 30..start]).unwrap();
                assert!(bundle::stored_member(&bytes, name).unwrap().is_some());
                let provenance = &manifest["file_sources"][name];
                assert!(provenance.is_object());
                let payload = bundle::stored_member(&bytes, name).unwrap().unwrap();
                if name == "manifest.json" {
                    assert_eq!(provenance["source"], "generated");
                    assert!(provenance.get("size").is_none());
                    assert!(provenance.get("crc32").is_none());
                } else {
                    assert_eq!(provenance["size"].as_u64(), Some(payload.len() as u64));
                    assert_eq!(
                        provenance["crc32"].as_u64(),
                        Some(u64::from(bundle::crc32(payload)))
                    );
                    assert!(provenance["source"].as_str().unwrap().starts_with('/'));
                }
                names.push(name.to_owned());
                offset = start + u32_at(offset + 18);
            }
            let mut expected = vec!["manifest.json".to_owned()];
            for suffix in [
                "features.json",
                "bodydetails/index.json",
                "configuration.json",
                "variables.json",
                "parts.json",
                "sketches.json",
                "featurescript-final.json",
                "export.step",
            ] {
                if (matches!(
                    suffix,
                    "configuration.json" | "variables.json" | "parts.json"
                ) && missing_configuration)
                    || (suffix == "export.step" && (!step || no_parts))
                {
                    continue;
                }
                expected.push(format!("partstudios/{ID}/{suffix}"));
            }
            assert_eq!(names, expected);
            assert_eq!(
                manifest["file_sources"].as_object().unwrap().len(),
                names.len()
            );
            for pointer in manifest["elements"][0]["files"]
                .as_object()
                .unwrap()
                .values()
            {
                assert!(names
                    .iter()
                    .any(|name| Some(name.as_str()) == pointer.as_str()));
            }
            if let Some(ref sidecar) = sidecar {
                assert_eq!(
                    std::fs::read(sidecar).unwrap(),
                    bundle::stored_member(&bytes, &format!("partstudios/{ID}/export.step"))
                        .unwrap()
                        .unwrap()
                );
            }

            assert_eq!(manifest["schema"], BUNDLE_SCHEMA);
            assert!(doc.contains(&format!("`{BUNDLE_SCHEMA}`")));
            assert_eq!(
                manifest["elements"][0]["files"]
                    .get("configuration")
                    .is_none(),
                missing_configuration
            );
            assert_eq!(sidecar.is_some(), step && !no_parts);
            assert_eq!(manifest["document"]["host"], link.host);
            assert_eq!(
                manifest["document"]["workspace_name"].as_str(),
                step.then_some("Branch")
            );
            assert_eq!(
                manifest["omitted"].as_array().unwrap().len(),
                if missing_configuration { 3 } else { 0 }
            );
            for omission in manifest["omitted"].as_array().unwrap() {
                assert_eq!(omission["status"], 404);
                assert!(!names
                    .iter()
                    .any(|name| Some(name.as_str()) == omission["member"].as_str()));
            }
            std::fs::remove_dir_all(p).unwrap();
        }
    }
    for field in fields.keys() {
        assert!(
            seen.contains(*field),
            "documented field never exercised: {field}"
        );
    }
}

#[test]
fn empty_part_studio_download_is_not_published() {
    struct EmptyStep(Fake);
    impl Transport for EmptyStep {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            let mut response = self.0.call(method, path, query, body, binary)?;
            if path.contains("/externaldata/") {
                response.text.clear();
            }
            Ok(response)
        }
    }
    let p = dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    let mut fake = EmptyStep(Fake {
        limited: false,
        missing_configuration: false,
        step: true,
        downloaded: false,
    });
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let result = export_with_transport(
        &[link()],
        &opts,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        &mut fake,
        &clock,
    )
    .unwrap();
    assert_eq!(result.saved, 0);
    assert_eq!(result.failed, 1);
    assert!(!std::fs::read_dir(&p).unwrap().flatten().any(|e| matches!(
        e.path().extension().and_then(|e| e.to_str()),
        Some("step" | "onshape-bundle")
    )));
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn limit_body_phrases() {
    for body in ["Too many requests", "RATE LIMIT", "Limit exceeded"] {
        assert!(fetch::limit_message(body));
    }
    assert!(!fetch::limit_message("Access denied"));
}

#[test]
fn non_429_limits_pause_then_succeed() {
    for status in [400, 403] {
        struct Limited(u16);
        impl Transport for Limited {
            fn call(
                &mut self,
                _: &str,
                _: &str,
                _: &str,
                _: Option<Value>,
                _: bool,
            ) -> Result<Response, String> {
                let status = std::mem::replace(&mut self.0, 200);
                Ok(Response {
                    status,
                    text: if status == 200 {
                        "{}"
                    } else {
                        "Too many requests"
                    }
                    .into(),
                    retry_after: Some("3".into()),
                    remaining: None,
                })
            }
        }
        let mut transport = Limited(status);
        let clock = FakeClock(RefCell::new(UNIX_EPOCH));
        let events = RefCell::new(Vec::new());
        let sink = |e| events.borrow_mut().push(e);
        let mut f = Fetcher::new(
            &mut transport,
            &clock,
            &sink,
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        f.json("GET", "/test", "", None).unwrap();
        assert!(events
            .borrow()
            .iter()
            .any(|e| matches!(e, Event::Paused { .. })));
        assert!(!events
            .borrow()
            .iter()
            .any(|e| matches!(e, Event::SignInNeeded)));
        assert_eq!(clock.now(), UNIX_EPOCH + Duration::from_secs(3));
    }
}

fn refusal_run(statuses: Vec<u16>) -> (Summary, usize, Vec<Event>) {
    struct Refusals {
        fake: Fake,
        statuses: Vec<u16>,
        tried: usize,
    }
    impl Transport for Refusals {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            if path.ends_with("/elements") {
                return Ok(Response { status: 200, text: Value::Array((0..self.statuses.len()).map(|n| json!({"id":format!("{n:024x}"),"name":format!("Studio {n}"),"elementType":"PARTSTUDIO"})).collect()).to_string(), retry_after: None, remaining: None });
            }
            if path.ends_with("/export/step") && self.statuses[self.tried - 1] == 1 {
                return Ok(Response {
                    status: 200,
                    text: json!({"requestState":"FAILED", "failureReason":"Invalid geometry"})
                        .to_string(),
                    retry_after: None,
                    remaining: None,
                });
            }
            if path.ends_with("/features") {
                let status = self.statuses[self.tried];
                self.tried += 1;
                if status == 0 {
                    return Ok(Response {
                        status: 200,
                        text: "{}".into(),
                        retry_after: None,
                        remaining: None,
                    });
                }
                if status != 200 && status != 1 {
                    return Ok(Response {
                        status,
                        text: "Refused".into(),
                        retry_after: None,
                        remaining: None,
                    });
                }
            }
            self.fake.call(method, path, query, body, binary)
        }
    }
    let p = dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    opts.save_step = false;
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let events = RefCell::new(Vec::new());
    let mut transport = Refusals {
        fake: Fake {
            limited: false,
            missing_configuration: false,
            step: statuses.contains(&1),
            downloaded: false,
        },
        statuses,
        tried: 0,
    };
    let summary = export_with_transport(
        &[link()],
        &opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        &mut transport,
        &clock,
    )
    .unwrap();
    std::fs::remove_dir_all(p).unwrap();
    (summary, transport.tried, events.into_inner())
}

#[test]
fn five_identical_refusals_leave_remaining_untried() {
    let (summary, tried, events) = refusal_run(vec![400; 9]);
    assert_eq!(tried, 5);
    assert_eq!(summary.failed, 5);
    assert!(summary.halted.is_some());
    assert_eq!(
        events
            .iter()
            .filter(
                |e| matches!(e, Event::Error { plain } if plain.contains("export stopped here"))
            )
            .count(),
        1
    );
}

#[test]
fn alternating_refusals_do_not_halt() {
    let (summary, tried, _) = refusal_run(vec![400, 404, 400, 404, 400, 404]);
    assert_eq!(tried, 6);
    assert_eq!(summary.failed, 6);
    assert!(summary.halted.is_none());
}

#[test]
fn successful_item_resets_refusals() {
    let (summary, tried, _) = refusal_run(vec![400, 400, 400, 400, 200, 400, 400, 400, 400]);
    assert_eq!(tried, 9);
    assert_eq!(summary.saved, 1);
    assert!(summary.halted.is_none());
}

#[test]
fn allowance_stops_and_short_retry_holds() {
    struct Replies(std::collections::VecDeque<Response>);
    impl Transport for Replies {
        fn call(
            &mut self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<Value>,
            _: bool,
        ) -> Result<Response, String> {
            Ok(self.0.pop_front().expect("unexpected request"))
        }
    }
    let response = |status, retry: Option<&str>, remaining| Response {
        status,
        text: "{}".into(),
        retry_after: retry.map(str::to_owned),
        remaining,
    };
    for (responses, expected, elapsed) in [
        (
            vec![response(429, Some("83959"), None)],
            "1970-01-01T23:19:19Z",
            0,
        ),
        (
            vec![response(429, Some("30"), None), response(200, None, None)],
            "",
            30,
        ),
        // Three short pauses first: some of Onshape's numbers are full again within a minute.
        (
            (0..4).map(|_| response(200, None, Some(0))).collect(),
            "Try tomorrow",
            65 + 65 + 300,
        ),
        (
            vec![
                response(200, None, Some(500)),
                response(200, None, None),
                response(200, None, Some(49)),
                response(200, None, Some(49)),
                response(200, None, Some(49)),
                response(200, None, Some(49)),
            ],
            "nearly used up",
            65 + 65 + 300,
        ),
    ] {
        let clock = FakeClock(RefCell::new(UNIX_EPOCH));
        let mut transport = Replies(responses.into());
        let count = transport.0.len();
        if expected == "Try tomorrow" || expected == "nearly used up" {
            transport.0.push_back(response(200, None, Some(500)));
        }
        let observed = RefCell::new(Vec::new());
        let events = |event| observed.borrow_mut().push(event);
        let mut f = Fetcher::new(
            &mut transport,
            &clock,
            &events,
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        // The answer that reports a low allowance is still used; the next request is not sent.
        let calls = if expected == "nearly used up" || expected == "Try tomorrow" {
            count + 1
        } else {
            1
        };
        for n in 0..calls {
            let result = f.text("GET", "/partstudios/d/one/w/two/e/three/features", "", None);
            if n + 1 == calls && !expected.is_empty() {
                let error = result.unwrap_err();
                assert!(error.starts_with(LIMIT_REACHED));
                assert!(error.contains(expected));
            } else {
                result.unwrap();
            }
        }
        assert_eq!(
            clock.now().duration_since(UNIX_EPOCH).unwrap().as_secs(),
            elapsed
        );
        if expected == "Try tomorrow" || expected == "nearly used up" {
            clock.sleep(Duration::from_secs(86400));
            f.text("GET", "/partstudios/d/one/w/two/e/three/features", "", None)
                .unwrap();
            assert!(observed.borrow().iter().any(|event| matches!(
                event,
                Event::Allowance { day, remaining: 500, .. } if day == "1970-01-02"
            )));
        } else {
            assert!(!observed
                .borrow()
                .iter()
                .any(|event| matches!(event, Event::Allowance { .. })));
        }
    }
}

#[test]
fn translation_failures_preserve_reason_and_stop_on_limits() {
    let error = fetch::translation_failure(
        &json!({"requestState":"FAILED", "failureReason":"Daily limit exceeded"}),
    );
    assert!(error.starts_with(LIMIT_REACHED));
    assert!(error.contains("within a day"));
    let error = fetch::translation_failure(
        &json!({"requestState":"FAILED", "failureReason":"Invalid geometry"}),
    );
    assert!(error.contains("Invalid geometry"));
    assert!(!error.starts_with(LIMIT_REACHED));
}

#[test]
fn log_keeps_item_names_status_and_one_line_per_item() {
    let out = dir();
    let path = out.join("lifeboat-onshape.log");
    let mut log = run_log::RunLog::open(&out, &|_| {});
    item_log(
        &mut log,
        &FakeClock(RefCell::new(UNIX_EPOCH)),
        ("private-host", "private-document-id", "private-element-id"),
        "failed: refusal\n(Onshape answered 400)",
        None,
        UNIX_EPOCH,
    )
    .unwrap();
    let text = std::fs::read_to_string(path).unwrap();
    assert_eq!(text.lines().count(), 1);
    assert!(text.starts_with("1970-01-01T00:00:00Z\t"));
    assert!(text.ends_with("\tfailed\t-\t0.000\n"));
    assert!(!text.contains("Onshape answered 400"));
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn long_limit_halts_export_without_counting_untried_items() {
    struct Limited;
    impl Transport for Limited {
        fn call(
            &mut self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<Value>,
            _: bool,
        ) -> Result<Response, String> {
            Ok(Response {
                status: 429,
                text: "Too many requests".into(),
                retry_after: Some("83959".into()),
                remaining: Some(0),
            })
        }
    }
    let out = dir();
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let events = RefCell::new(Vec::new());
    let result = export_with_transport(
        &[link()],
        &Options::new(out.join("profile"), out.clone()),
        &|event| events.borrow_mut().push(event),
        Arc::new(AtomicBool::new(false)),
        &mut Limited,
        &clock,
    )
    .unwrap();
    assert_eq!(result.failed, 0);
    assert!(matches!(
        events.borrow().last(),
        Some(Event::Finished {
            failed: 0,
            stopped: false,
            halted: Some("limit"),
            ..
        })
    ));
    assert!(events.borrow().iter().any(
        |event| matches!(event, Event::Error { plain } if plain.contains("run it again after that"))
    ));
    assert!(result.halted.unwrap().contains("1970-01-01T23:19:19Z"));
    assert_eq!(clock.now(), UNIX_EPOCH);
    assert!(std::fs::read_to_string(out.join("lifeboat-onshape.log"))
        .unwrap()
        .contains("summary"));
    std::fs::remove_dir_all(out).unwrap();
}

/// Entries in an output folder other than the run log, the list of failed items, and the overview
/// page: what an export saved.
fn saved_entries(folder: &std::path::Path) -> usize {
    std::fs::read_dir(folder)
        .unwrap()
        .flatten()
        .filter(|entry| {
            entry.file_name() != "lifeboat-onshape.log"
                && entry.file_name() != FAILED_LIST
                && entry.file_name() != "index.html"
                && !history_page::readable(&entry.path())
        })
        .count()
}

#[test]
fn injected_disk_space_warns_and_stops_after_finished_files() {
    for initial in [disk::LOW_SPACE - 1, disk::LOW_SPACE, 0] {
        let p = dir();
        let mut opts = Options::new(p.join("profile"), p.clone());
        opts.min_interval = Duration::ZERO;
        let events = RefCell::new(Vec::new());
        let calls = std::cell::Cell::new(0);
        let probe = |path: &Path| {
            assert_eq!(bundle::display_path(path), p);
            let n = calls.get();
            calls.set(n + 1);
            // Initial check and first item succeed; stop before the second item.
            Ok(if n < 2 { initial } else { 0 })
        };
        let mut fake = AssemblyFake {
            inner: Fake {
                limited: false,
                missing_configuration: false,
                step: true,
                downloaded: false,
            },
            status: "DONE",
            requests: 0,
            translations: 0,
        };
        let result = export_with_free_space(
            &[link()],
            &opts,
            &|e| events.borrow_mut().push(e),
            Arc::new(AtomicBool::new(false)),
            &mut fake,
            &FakeClock(RefCell::new(UNIX_EPOCH)),
            &probe,
        );
        if initial == 0 {
            assert_eq!(result.unwrap_err(), disk::FULL);
            assert_eq!(fake.requests, 0);
        } else {
            let summary = result.unwrap();
            assert_eq!(summary.saved, 1);
            assert_eq!(summary.halted.as_deref(), Some(disk::FULL));
            // The assembly comes first in the document; the Part Studio was not started.
            assert!(p.join("onshape - Assembly.step").is_file());
            assert!(!p.join("onshape - Part Studio.onshape-bundle").exists());
            assert_eq!(fake.translations, 1);
            assert!(events.borrow().iter().any(|e| matches!(
                e,
                Event::Finished {
                    saved: 1,
                    halted: Some("disk_full"),
                    ..
                }
            )));
        }
        assert_eq!(
            events
                .borrow()
                .iter()
                .any(|e| matches!(e, Event::Step { text } if text.contains("less than 1 GiB"))),
            initial > 0 && initial < disk::LOW_SPACE
        );
    }
}

#[test]
fn disk_full_save_errors_are_actionable() {
    let codes: &[i32] = if cfg!(windows) { &[28, 112, 39] } else { &[28] };
    for &code in codes {
        let error = std::io::Error::from_raw_os_error(code);
        assert_eq!(bundle::save_error(error), disk::FULL);
    }
    assert!(!disk::is_full(&bundle::save_error("permission denied")));
    #[cfg(unix)]
    assert!(!disk::is_full(&bundle::save_error(
        std::io::Error::from_raw_os_error(39)
    )));
}

#[test]
fn unavailable_space_probe_warns_and_allows_export() {
    let events = RefCell::new(Vec::new());
    disk::check(
        Path::new("."),
        &|_| Err(std::io::Error::other("probe failed")),
        &|e| events.borrow_mut().push(e),
        true,
    )
    .unwrap();
    assert!(
        matches!(&events.borrow()[0], Event::Step { text } if text.contains("could not check free space"))
    );
}

mod crash_fixture {
    use super::*;
    pub(super) const STUDIOS: [&str; 3] = [
        "0123456789abcdef01234567",
        "0123456789abcdef01234568",
        "0123456789abcdef01234569",
    ];
    pub(super) struct Three {
        fake: Fake,
        pub(super) requests: Vec<String>,
    }
    impl Transport for Three {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            fault::point();
            self.requests.push(path.to_owned());
            let mut response = self.fake.call(method, path, query, body, binary)?;
            if path.ends_with("/elements") {
                response.text = Value::Array(
                    STUDIOS
                        .iter()
                        .enumerate()
                        .map(|(i, id)| {
                            json!({"id": id, "name": format!("Studio {i}"),
                            "elementType": "PARTSTUDIO"})
                        })
                        .collect(),
                )
                .to_string();
            }
            fault::point();
            Ok(response)
        }
    }
    pub(super) fn transport() -> Three {
        Three {
            fake: Fake {
                limited: false,
                missing_configuration: false,
                step: true,
                downloaded: false,
            },
            requests: Vec::new(),
        }
    }
    pub(super) fn snapshot(path: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        let mut files = std::collections::BTreeMap::new();
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            if !name.ends_with(".onshape-bundle") && !name.ends_with(".step") {
                continue;
            }
            let mut bytes = std::fs::read(&path).unwrap();
            if name.ends_with(".onshape-bundle") {
                assert!(bundle::valid_tail(&path), "{name}");
                let mut offset = 0;
                let mut members = Vec::new();
                while bytes[offset..offset + 4] == 0x04034b50u32.to_le_bytes() {
                    let size =
                        u32::from_le_bytes(bytes[offset + 18..offset + 22].try_into().unwrap())
                            as usize;
                    let len =
                        u16::from_le_bytes(bytes[offset + 26..offset + 28].try_into().unwrap())
                            as usize;
                    let extra =
                        u16::from_le_bytes(bytes[offset + 28..offset + 30].try_into().unwrap())
                            as usize;
                    let member =
                        std::str::from_utf8(&bytes[offset + 30..offset + 30 + len]).unwrap();
                    let data = bundle::stored_member(&bytes, member).unwrap().unwrap();
                    let data = if member == "manifest.json" {
                        let mut manifest: Value = serde_json::from_slice(data).unwrap();
                        // These describe the run (its requests, the time of day), not the design.
                        for field in ["calls", "fetched_at"] {
                            manifest.as_object_mut().unwrap().remove(field);
                        }
                        serde_json::to_vec(&manifest).unwrap()
                    } else {
                        data.to_vec()
                    };
                    members.push((member.to_owned(), data));
                    offset += 30 + len + extra + size;
                }
                bytes = bundle::zip(&members);
            }
            files.insert(name, bytes);
        }
        files
    }
    pub(super) fn run(path: &Path, fake: &mut dyn Transport) -> Summary {
        let mut opts = Options::new(path.join("profile"), path.to_owned());
        opts.state_file = Some(path.join("state"));
        opts.min_interval = Duration::ZERO;
        opts.save_step = true;
        export_with_transport(
            &[link()],
            &opts,
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            fake,
            &FakeClock(RefCell::new(UNIX_EPOCH)),
        )
        .unwrap()
    }
}

#[test]
fn resume_after_every_write_and_request_in_three_studios() {
    use crash_fixture::*;
    let baseline = dir();
    fault::COUNTER.with(|c| c.set(Some((0, usize::MAX))));
    let result = run(&baseline, &mut transport());
    let points = fault::COUNTER.with(|c| c.replace(None).unwrap().0);
    assert_eq!((result.saved, result.failed), (3, 0));
    let expected = snapshot(&baseline);
    assert_eq!(expected.len(), 6);
    for stop in 0..points {
        let path = dir();
        fault::COUNTER.with(|c| c.set(Some((0, stop))));
        let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(&path, &mut transport())
        }));
        fault::COUNTER.with(|c| c.set(None));
        assert!(interrupted.is_err(), "unreached interruption {stop}");
        // Check final names before repair, including the bundle/progress commit gap.
        for (name, bytes) in snapshot(&path) {
            assert_eq!(
                expected.get(&name),
                Some(&bytes),
                "partial final file at {stop}"
            );
        }
        let mut state = resume::load(Some(&path.join("state"))).unwrap();
        resume::recover(&path, &mut state);
        let finished: Vec<_> = state.iter().map(|r| r.element.clone()).collect();
        let mut fake = transport();
        let result = run(&path, &mut fake);
        assert_eq!(result.failed, 0, "resume at {stop}");
        assert_eq!(result.saved + result.skipped, 3);
        for id in finished {
            assert!(
                !fake
                    .requests
                    .iter()
                    .any(|p| p.contains(&format!("/e/{id}/"))),
                "requested finished studio at {stop}"
            );
        }
        assert_eq!(snapshot(&path), expected, "output at {stop}");
        let state = resume::load(Some(&path.join("state"))).unwrap();
        assert_eq!(state.len(), 3, "progress at {stop}");
        std::fs::remove_dir_all(path).unwrap();
    }
    std::fs::remove_dir_all(baseline).unwrap();
}

#[test]
fn fake_server_resume_with_damaged_progress_and_missing_outputs() {
    use crash_fixture::*;
    for damage in [
        "empty",
        "partial",
        "newer",
        "deleted",
        "truncated",
        "missing-step",
    ] {
        let path = dir();
        assert_eq!(run(&path, &mut transport()).saved, 3);
        let expected = snapshot(&path);
        let state_path = path.join("state");
        let state = resume::load(Some(&state_path)).unwrap();
        let first = &state[0];
        let target = first.element.clone();
        match damage {
            "empty" => std::fs::write(&state_path, b"").unwrap(),
            "partial" => {
                let rows: Value =
                    serde_json::from_slice(&std::fs::read(&state_path).unwrap()).unwrap();
                std::fs::write(&state_path, format!(" \n[{},{{", rows[0])).unwrap();
            }
            "newer" => std::fs::write(&state_path, br#"{"version":999,"records":[]}"#).unwrap(),
            "deleted" => std::fs::remove_file(&first.path).unwrap(),
            "truncated" => std::fs::write(&first.path, b"incomplete").unwrap(),
            "missing-step" => std::fs::remove_file(first.step_path.as_ref().unwrap()).unwrap(),
            _ => unreachable!(),
        }
        if matches!(damage, "empty" | "partial" | "newer") {
            let loaded = resume::load(Some(&state_path)).unwrap();
            assert!(loaded.notice.unwrap().contains("Saved files are kept"));
        }
        let mut fake = transport();
        let result = run(&path, &mut fake);
        assert_eq!(result.failed, 0, "{damage}");
        let needs_export = matches!(damage, "deleted" | "truncated");
        assert_eq!(result.saved, usize::from(needs_export), "{damage}");
        assert_eq!(result.skipped, 3 - result.saved, "{damage}");
        for row in state.iter() {
            if needs_export && row.element == target {
                continue;
            }
            assert!(
                !fake
                    .requests
                    .iter()
                    .any(|p| p.contains(&format!("/e/{}/", row.element))),
                "downloaded finished studio after {damage}"
            );
        }
        if needs_export {
            let repaired = resume::load(Some(&state_path)).unwrap();
            assert_eq!(repaired.len(), 3, "{damage}");
            let row = repaired.iter().find(|row| row.element == target).unwrap();
            assert!(bundle::valid_tail(&row.path));
            assert_eq!(
                std::fs::read(row.step_path.as_ref().unwrap()).unwrap(),
                std::fs::read(first.step_path.as_ref().unwrap()).unwrap()
            );
        } else {
            assert_eq!(snapshot(&path), expected, "{damage}");
            fake.requests.clear();
            let again = run(&path, &mut fake);
            assert_eq!((again.saved, again.skipped, again.failed), (0, 3, 0));
            assert_eq!(snapshot(&path), expected, "{damage}");
            assert!(!fake.requests.iter().any(|p| p.contains("/e/")));
        }
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn fake_server_resume_fetches_a_new_document_revision() {
    use crash_fixture::*;
    struct Edited(Three);
    impl Transport for Edited {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            let mut response = self.0.call(method, path, query, body, binary)?;
            if path.ends_with("currentmicroversion") {
                response.text = json!({"microversion":"edited"}).to_string();
            }
            Ok(response)
        }
    }
    let path = dir();
    assert_eq!(run(&path, &mut transport()).saved, 3);
    let mut edited = Edited(transport());
    let result = run(&path, &mut edited);
    assert_eq!((result.saved, result.skipped, result.failed), (3, 0, 0));
    let state = resume::load(Some(&path.join("state"))).unwrap();
    assert_eq!(
        state
            .iter()
            .filter(|row| row.microversion == "edited")
            .count(),
        3
    );
    let result = run(&path, &mut Edited(transport()));
    assert_eq!((result.saved, result.skipped, result.failed), (0, 3, 0));
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn export_diagnostics_do_not_publish_credentials() {
    struct PrivateTransport {
        fake: Fake,
        diagnostic: String,
        mode: u8,
        exercised: bool,
    }
    impl Transport for PrivateTransport {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            if path.ends_with("/export/step") && self.mode == 0 {
                self.exercised = true;
                return Ok(Response {
                    status: 200,
                    text: json!({"requestState":"FAILED", "failureReason":self.diagnostic})
                        .to_string(),
                    retry_after: None,
                    remaining: None,
                });
            }
            if path.ends_with("/export/step") {
                return Ok(Response {
                    status: 200,
                    text: json!({"requestState":"DONE", "resultExternalDataIds":[self.diagnostic]})
                        .to_string(),
                    retry_after: None,
                    remaining: None,
                });
            }
            if path.contains("/externaldata/") {
                // The response supplied the private download reference; it is now
                // in the outgoing request too. A transport can echo that request.
                assert!(path.contains(&self.diagnostic));
                self.exercised = true;
                if self.mode == 1 {
                    return Err(format!("Download failed: {path}"));
                }
                return Ok(Response {
                    status: 400,
                    text: self.diagnostic.clone(),
                    retry_after: None,
                    remaining: None,
                });
            }
            self.fake.call(method, path, query, body, binary)
        }
    }
    fn scan(path: &Path, secrets: &[&str]) {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            for secret in secrets {
                assert!(!path.to_string_lossy().contains(secret));
            }
            if path.is_dir() {
                scan(&path, secrets);
            } else {
                let bytes = std::fs::read(path).unwrap();
                for secret in secrets {
                    assert!(!bytes
                        .windows(secret.len())
                        .any(|window| window == secret.as_bytes()));
                }
            }
        }
    }
    let secrets = [
        "plantedCookieValue",
        "plantedApiKey",
        "plantedAuthValue",
        "plantedUrlToken",
    ];
    for diagnostic in [
        "Cookie: session=plantedCookieValue; other=plantedCookieValue",
        "X-API-Key: plantedApiKey",
        "Authorization: Bearer plantedAuthValue",
        "https://download.invalid/file?token=plantedUrlToken",
    ] {
        for mode in 0..3 {
            let out = dir();
            let mut opts = Options::new(out.join("profile"), out.clone());
            opts.min_interval = Duration::ZERO;
            let mut transport = PrivateTransport {
                fake: Fake {
                    limited: false,
                    missing_configuration: false,
                    step: true,
                    downloaded: false,
                },
                diagnostic: diagnostic.into(),
                mode,
                exercised: false,
            };
            let events = RefCell::new(Vec::new());
            let summary = export_with_transport(
                &[link()],
                &opts,
                &|event| events.borrow_mut().push(event),
                Arc::new(AtomicBool::new(false)),
                &mut transport,
                &FakeClock(RefCell::new(UNIX_EPOCH)),
            )
            .unwrap();
            assert!(transport.exercised);
            assert_eq!(summary.failed, 1);
            assert_eq!(summary.saved, 0);
            let visible = serde_json::to_string(&*events.borrow()).unwrap();
            assert!(events
                .borrow()
                .iter()
                .any(|event| matches!(event, Event::Error { .. })));
            for secret in secrets {
                assert!(!visible.contains(secret));
                assert!(!format!("{summary:?}").contains(secret));
            }
            assert!(out.join("lifeboat-onshape.log").is_file());
            scan(&out, &secrets);
        }
    }
}

// A line-framed loopback server keeps the fake API in the parent while the real
// export, streaming writes and atomic commits run in the disposable child.
struct CrashServerTransport(std::net::SocketAddr);
impl Transport for CrashServerTransport {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        use std::io::{BufRead, Write};
        fault::point();
        let mut socket = std::net::TcpStream::connect(self.0).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        writeln!(socket, "{}", json!([method, path, query, body, binary])).unwrap();
        let mut line = String::new();
        std::io::BufReader::new(socket)
            .read_line(&mut line)
            .unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        fault::point();
        Ok(Response {
            status: reply[0].as_u64().unwrap() as u16,
            text: reply[1].as_str().unwrap().into(),
            retry_after: None,
            remaining: None,
        })
    }
}

#[test]
#[ignore = "entry point for the hard-kill resume test"]
fn hard_kill_export_child() {
    let path = PathBuf::from(std::env::var_os("ONSHAPE_KILL_ROOT").unwrap());
    let stop = std::env::var("ONSHAPE_KILL_STOP").unwrap().parse().unwrap();
    fault::COUNTER.with(|c| c.set(Some((0, stop))));
    let mut http = CrashServerTransport(
        std::env::var("ONSHAPE_KILL_SERVER")
            .unwrap()
            .parse()
            .unwrap(),
    );
    crash_fixture::run(&path, &mut http);
}

#[test]
fn resume_after_hard_kill() {
    use crash_fixture::*;
    use std::io::{BufRead, Write};
    // Always reap the child, including when an assertion or timeout fails.
    struct Child(std::process::Child);
    impl Drop for Child {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let baseline = dir();
    fault::COUNTER.with(|c| c.set(Some((0, usize::MAX))));
    assert_eq!(run(&baseline, &mut transport()).saved, 3);
    let points = fault::COUNTER.with(|c| c.replace(None).unwrap().0);
    let expected = snapshot(&baseline);
    assert_eq!(expected.len(), 6);
    let mut stops: Vec<_> = (0..points.min(64)).collect();
    stops.extend([points / 2, points - 2, points - 1]);
    stops.sort_unstable();
    stops.dedup();
    let mut saw_partial = false;
    for stop in stops {
        let path = dir();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let mut fake = transport();
            for socket in listener.incoming() {
                let mut socket = socket.unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let mut line = String::new();
                std::io::BufReader::new(socket.try_clone().unwrap())
                    .read_line(&mut line)
                    .unwrap();
                if line.is_empty() {
                    break;
                }
                let request: Value = serde_json::from_str(&line).unwrap();
                let reply = fake
                    .call(
                        request[0].as_str().unwrap(),
                        request[1].as_str().unwrap(),
                        request[2].as_str().unwrap(),
                        if request[3].is_null() {
                            None
                        } else {
                            Some(request[3].clone())
                        },
                        request[4].as_bool().unwrap(),
                    )
                    .unwrap();
                writeln!(socket, "{}", json!([reply.status, reply.text])).unwrap();
            }
        });
        let mut child = Child(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::hard_kill_export_child",
                    "--ignored",
                    "--nocapture",
                ])
                .env("ONSHAPE_KILL_CHILD", "1")
                .env("ONSHAPE_KILL_ROOT", &path)
                .env("ONSHAPE_KILL_STOP", stop.to_string())
                .env("ONSHAPE_KILL_SERVER", address.to_string())
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let output = child.0.stdout.take().unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let reader = thread::spawn(move || {
            for line in std::io::BufReader::new(output).lines() {
                if line.unwrap().trim_end().ends_with("kill-ready") {
                    let _ = send.send(());
                    break;
                }
            }
        });
        let ready = receive.recv_timeout(Duration::from_secs(30));
        child.0.kill().unwrap();
        assert!(!child.0.wait().unwrap().success());
        reader.join().unwrap();
        // Wake the server without a request so it can exit and release its port.
        drop(std::net::TcpStream::connect(address).unwrap());
        server.join().unwrap();
        ready.expect("child did not reach the interruption point");
        for (name, bytes) in snapshot(&path) {
            assert_eq!(
                expected.get(&name),
                Some(&bytes),
                "partial final file at {stop}"
            );
        }
        // Progress must also remain parseable across an interrupted atomic save.
        resume::load(Some(&path.join("state"))).unwrap();
        let temps = || {
            std::fs::read_dir(&path)
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.file_name().unwrap().to_string_lossy().contains(".tmp-"))
                .collect::<Vec<_>>()
        };
        saw_partial |= temps().iter().any(|p| p.metadata().unwrap().len() > 0);
        let result = run(&path, &mut transport());
        assert_eq!(result.failed, 0, "resume at {stop}");
        assert_eq!(result.saved + result.skipped, 3);
        assert_eq!(snapshot(&path), expected, "output at {stop}");
        assert!(temps().is_empty(), "orphan temporary files at {stop}");
        assert_eq!(resume::load(Some(&path.join("state"))).unwrap().len(), 3);
        std::fs::remove_dir_all(&path).unwrap();
    }
    assert!(
        saw_partial,
        "must kill with a partially written temporary file"
    );
    std::fs::remove_dir_all(baseline).unwrap();
}

// Fixed xorshift seed makes failures reproducible without a property-test dependency.
#[test]
fn seeded_export_names_are_portable_unique_and_resume_stable() {
    struct Named {
        fake: Fake,
        id: String,
        document: String,
        tab: String,
    }
    impl Transport for Named {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            let mut response = self.fake.call(method, path, query, body, binary)?;
            if path == format!("/documents/{}", self.id) {
                response.text = json!({"name": self.document}).to_string();
            } else if path.ends_with("elements") {
                response.text = json!([
                    {"id":self.id,"name":self.tab,"elementType":"PARTSTUDIO"},
                    {"id":"ffffffffffffffffffffffff","name":self.tab,"elementType":"PARTSTUDIO"}
                ])
                .to_string();
            }
            Ok(response)
        }
    }
    let out = dir();
    let corpus = [
        "CON",
        "con.txt",
        "AUX .txt",
        "COM¹",
        "LPT²",
        "NUL",
        "COM1",
        "a/b\\c:d*e?f\"g<h>i|j",
        "עברית العربية",
        "a. ",
        " . ",
        "😀🚀",
        "Name",
        "NAME",
        "é",
        "e\u{301}",
        "가",
        "가",
        "Å",
        "Å",
        "Straße",
        "STRASSE",
        "Σ",
        "ς",
        "日本語",
        "a/b:c",
    ];
    let mut seed = 0x4f6e_7368_6170_6501_u64;
    let mut names = Vec::new();
    for i in 0..96 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let a = corpus[(seed as usize) % corpus.len()];
        let b = corpus[((seed >> 16) as usize) % corpus.len()];
        let pair = match i % 4 {
            0 => (a.repeat(200), b.to_owned()),
            1 => (a.to_owned(), b.repeat(200)),
            2 => (a.to_owned(), b.to_owned()),
            _ => ("Document".into(), a.into()),
        };
        names.push(pair);
    }
    // Exercise every edge explicitly in both positions; random selection alone can miss one.
    for name in corpus {
        names.push(("Document".into(), name.into()));
        names.push((name.into(), "Tab".into()));
    }
    for name in ["界".repeat(200), "😀".repeat(200)] {
        assert!(name.len() > 255);
        names.push(("Document".into(), name.clone()));
        names.push((name, "Tab".into()));
    }
    // Guaranteed equivalent forms and case pairs, independent of the seed.
    for tab in ["가", "가", "Name", "NAME", "Å", "Å", "Straße", "STRASSE"] {
        names.push(("Document".into(), tab.into()));
    }
    let mut allocated = std::collections::HashSet::new();
    for (i, (document, tab)) in names.into_iter().enumerate() {
        let mut opts = Options::new(out.join("profile"), out.clone());
        opts.min_interval = Duration::ZERO;
        opts.state_file = Some(out.join("state"));
        // Its own document each time: a run finds earlier exports of the same one in the folder.
        let id = format!("{:024x}", i + 1);
        let link = format!("https://cad.onshape.com/documents/{id}/w/{ID}");
        let mut transport = Named {
            fake: Fake {
                limited: false,
                missing_configuration: false,
                step: true,
                downloaded: false,
            },
            id: id.clone(),
            document,
            tab,
        };
        let clock = FakeClock(RefCell::new(UNIX_EPOCH));
        let run = |transport: &mut Named| {
            export_with_transport(
                std::slice::from_ref(&link),
                &opts,
                &|_| {},
                Arc::new(AtomicBool::new(false)),
                transport,
                &clock,
            )
            .unwrap()
        };
        assert_eq!(run(&mut transport).saved, 2, "case {i}");
        let before = resume::load(opts.state_file.as_deref()).unwrap();
        let records: Vec<_> = before.iter().filter(|r| r.document == id).collect();
        assert_eq!(records.len(), 2, "both same-name tabs must survive");
        for record in &records {
            for path in [&record.path, record.step_path.as_ref().unwrap()] {
                let name = path.file_name().unwrap().to_str().unwrap();
                assert!(name.len() <= 255);
                assert!(name.encode_utf16().count() <= 255);
                assert!(!name.ends_with(['.', ' ']));
                assert!(!name
                    .chars()
                    .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c)));
                let base = name.split('.').next().unwrap().trim_end().to_uppercase();
                assert!(![
                    "CON", "PRN", "AUX", "NUL", "COM1", "COM¹", "COM²", "COM³", "LPT¹", "LPT²",
                    "LPT³"
                ]
                .contains(&base.as_str()));
                assert!(
                    allocated.insert(name_key::key(name)),
                    "collision in case {i}"
                );
                assert!(path.is_file());
            }
        }
        let state_bytes = std::fs::read(opts.state_file.as_ref().unwrap()).unwrap();
        assert_eq!(run(&mut transport).skipped, 2, "resume case {i}");
        assert_eq!(
            std::fs::read(opts.state_file.as_ref().unwrap()).unwrap(),
            state_bytes
        );
        let after = resume::load(opts.state_file.as_deref()).unwrap();
        for record in records {
            let after = after
                .iter()
                .find(|r| r.document == id && r.element == record.element)
                .unwrap();
            assert_eq!(record.path, after.path);
            assert_eq!(record.step_path, after.step_path);
        }
    }
}

// Windows does not rename a folder that holds an open file (the log).
#[cfg(unix)]
#[test]
fn disconnected_output_stops_once_and_resumes_finished_files() {
    struct Disconnect {
        inner: crash_fixture::Three,
        output: PathBuf,
        away: PathBuf,
        downloads: usize,
    }
    impl Transport for Disconnect {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            let response = self.inner.call(method, path, query, body, binary)?;
            if binary {
                self.downloads += 1;
                if self.downloads == 2 {
                    std::fs::rename(&self.output, &self.away).unwrap();
                }
            }
            Ok(response)
        }
    }
    let root = dir();
    let output = root.join("output");
    let away = root.join("disconnected");
    let mut opts = Options::new(root.join("profile"), output.clone());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(output.join("state"));
    let mut fake = Disconnect {
        inner: crash_fixture::transport(),
        output: output.clone(),
        away: away.clone(),
        downloads: 0,
    };
    let events = RefCell::new(Vec::new());
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let summary = export_with_transport(
        &[link()],
        &opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        &mut fake,
        &clock,
    )
    .unwrap();
    assert_eq!(summary.saved, 1);
    assert_eq!(summary.failed, 1);
    assert_eq!(summary.halted.as_deref(), Some(disk::UNAVAILABLE));
    let errors: Vec<_> = events
        .borrow()
        .iter()
        .filter_map(|e| {
            if let Event::Error { plain } = e {
                Some(plain.clone())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(errors, vec![disk::UNAVAILABLE]);
    let progress = std::fs::read(away.join("state")).unwrap();
    let rows: Value = serde_json::from_slice(&progress).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(fake.downloads, 2);
    std::fs::rename(&away, &output).unwrap();
    let before = crash_fixture::snapshot(&output);
    let mut next = crash_fixture::transport();
    let summary = crash_fixture::run(&output, &mut next);
    assert_eq!(summary.saved, 2);
    assert_eq!(summary.skipped, 1);
    assert_eq!(summary.failed, 0);
    assert_eq!(resume::load(Some(&output.join("state"))).unwrap().len(), 3);
    let finished = format!("/e/{}/", crash_fixture::STUDIOS[0]);
    assert!(!next.requests.iter().any(|p| p.contains(&finished)));
    let after = crash_fixture::snapshot(&output);
    for (name, bytes) in before {
        assert_eq!(after.get(&name), Some(&bytes));
    }
}

#[test]
fn disconnected_save_errors_are_actionable() {
    let codes: &[i32] = if cfg!(windows) {
        &[21, 53, 55, 64, 67, 1167]
    } else {
        &[5, 6, 19, 116, 107]
    };
    for code in codes {
        let error = bundle::save_error(std::io::Error::from_raw_os_error(*code));
        assert_eq!(error, disk::UNAVAILABLE);
        assert_eq!(disk::halt_reason(&error), Some(disk::UNAVAILABLE));
    }
    // One missing file does not mean that the disk is gone.
    let error = bundle::save_error(std::io::Error::from_raw_os_error(2));
    assert_eq!(disk::halt_reason(&error), None);
    assert_eq!(disk::halt_reason("Onshape request failed"), None);
}

// The service translates the entire assembly. The client must not fetch each
// instance or try to open referenced documents itself.
#[test]
fn assembly_edge_tabs_finish_independently() {
    struct EdgeServer {
        inner: Fake,
        translations: Vec<String>,
        large_step: String,
        refuse: bool,
    }
    impl Transport for EdgeServer {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            let text = if path.ends_with("/elements") {
                let mut tabs = vec![json!({"id":"empty","name":"Empty","elementType":"ASSEMBLY"})];
                // Identical failures must not trip the Part Studio refusal cutoff.
                for n in 0..5 {
                    tabs.push(json!({"id":format!("denied{n}"),"name":"Denied",
                        "elementType":"ASSEMBLY"}));
                }
                for (id, name) in [
                    ("deleted", "Deleted"),
                    ("large", "Large"),
                    ("suppressed", "Suppressed"),
                    ("shared", "Shared"),
                ] {
                    tabs.push(json!({"id":id,"name":name,"elementType":"ASSEMBLY"}));
                }
                tabs.push(json!({"id":ID,"name":"Shared","elementType":"PARTSTUDIO"}));
                Value::Array(tabs).to_string()
            } else if path.starts_with("/assemblies/") {
                assert_eq!(method, "POST");
                assert!(path.ends_with("/translations"));
                assert_eq!(body.as_ref().unwrap()["formatName"], "STEP");
                let id = path
                    .split("/e/")
                    .nth(1)
                    .unwrap()
                    .strip_suffix("/translations")
                    .unwrap();
                self.translations.push(id.into());
                if self.refuse {
                    return Ok(Response {
                        status: 400,
                        text: String::new(),
                        retry_after: None,
                        remaining: None,
                    });
                }
                // Empty assemblies have no geometry. Inaccessible cross-document
                // parts and deleted versions are reported by the translation job.
                let reason = if id == "empty" {
                    Some("The assembly has no unsuppressed parts.")
                } else if id.starts_with("denied") {
                    Some("A referenced document cannot be opened by this account.")
                } else if id == "deleted" {
                    Some("A referenced version was deleted.")
                } else {
                    None
                };
                match reason {
                    Some(reason) => json!({"requestState":"FAILED","failureReason":reason}),
                    None => json!({"requestState":"DONE","resultExternalDataIds":[id]}),
                }
                .to_string()
            } else if path.ends_with("/externaldata/large") {
                assert!(binary);
                self.large_step.clone()
            } else if path.ends_with("/externaldata/suppressed") {
                // Suppressed occurrences are omitted by Onshape's translator.
                "ISO-10303-21;STEP active occurrence onlyEND-ISO-10303-21;".into()
            } else if path.ends_with("/externaldata/shared") {
                "ISO-10303-21;STEP shared assemblyEND-ISO-10303-21;".into()
            } else {
                assert!(!path.starts_with("/assemblies/"));
                return self.inner.call(method, path, query, body, binary);
            };
            Ok(Response {
                status: 200,
                text,
                retry_after: None,
                remaining: None,
            })
        }
    }
    let p = dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(p.join("state"));
    let mut server = EdgeServer {
        inner: Fake {
            limited: false,
            missing_configuration: false,
            step: true,
            downloaded: false,
        },
        translations: Vec::new(),
        large_step: format!(
            "ISO-10303-21;\n{}END-ISO-10303-21;\n",
            (0..2000)
                .map(|n| format!("instance {n}\n"))
                .collect::<String>()
        ),
        refuse: false,
    };
    let events = RefCell::new(Vec::new());
    let result = export_with_transport(
        &[link()],
        &opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        &mut server,
        &FakeClock(RefCell::new(UNIX_EPOCH)),
    )
    .unwrap();
    assert_eq!((result.saved, result.failed, result.skipped), (4, 7, 0));
    assert!(result.halted.is_none());
    assert_eq!(server.translations.len(), 10);
    let events = events.borrow();
    let reasons: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Error { plain } => Some(plain.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(reasons.len(), 7);
    assert!(reasons[0].contains("no unsuppressed parts"));
    assert!(reasons[1..6].iter().all(|r| r.contains("cannot be opened")));
    assert!(reasons[6].contains("version was deleted"));
    assert_eq!(
        std::fs::read_to_string(p.join("onshape - Large.step")).unwrap(),
        server.large_step
    );
    assert_eq!(
        std::fs::read_to_string(p.join("onshape - Suppressed.step")).unwrap(),
        "ISO-10303-21;STEP active occurrence onlyEND-ISO-10303-21;"
    );
    assert_eq!(
        std::fs::read_to_string(p.join("onshape - Shared.step")).unwrap(),
        "ISO-10303-21;STEP shared assemblyEND-ISO-10303-21;"
    );
    assert!(p.join("onshape - Shared (2).onshape-bundle").is_file());
    let state = resume::load(opts.state_file.as_deref()).unwrap();
    assert_eq!(state.len(), 4);
    let paths: std::collections::HashSet<_> = state.iter().map(|r| &r.path).collect();
    assert_eq!(paths.len(), 4);
    std::fs::remove_dir_all(&p).unwrap();

    // Requests that Onshape refuses outright still end the export after five.
    std::fs::create_dir_all(&p).unwrap();
    server.refuse = true;
    server.translations.clear();
    let result = export_with_transport(
        &[link()],
        &opts,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        &mut server,
        &FakeClock(RefCell::new(UNIX_EPOCH)),
    )
    .unwrap();
    assert_eq!((result.saved, result.failed), (0, 5));
    assert!(result.halted.is_some());
    assert_eq!(server.translations.len(), 5);
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn cancellation_keeps_completed_bundle_and_next_run_resumes() {
    let p = dir();
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(p.join("state"));
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let mut fake = Fake {
        limited: false,
        missing_configuration: false,
        step: false,
        downloaded: false,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let saved = RefCell::new(None);
    export_with_transport(
        &[link()],
        &opts,
        &|event| {
            if let Event::Saved { path } = event {
                *saved.borrow_mut() = Some(path);
                cancel.store(true, Ordering::Relaxed);
            }
        },
        cancel.clone(),
        &mut fake,
        &clock,
    )
    .unwrap();
    let path = saved.into_inner().expect("completed bundle");
    let before = std::fs::read(&path).unwrap();
    assert!(before.len() >= 22);
    assert_eq!(
        &before[before.len() - 22..before.len() - 18],
        &0x06054b50u32.to_le_bytes()
    );
    let next = export_with_transport(
        &[link()],
        &opts,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        &mut fake,
        &clock,
    )
    .unwrap();
    assert_eq!((next.saved, next.skipped, next.failed), (0, 1, 0));
    assert_eq!(std::fs::read(path).unwrap(), before);
    std::fs::remove_dir_all(p).unwrap();
}

// The rows as 0.1.5 to 0.1.9 wrote them (resume.rs and bundle.rs at those tags), typed by hand so a
// change to the current code cannot change them too.
#[test]
fn released_folders_resume_twice_without_replacing_saved_files() {
    for fixture in [
        include_str!("../tests/fixtures/resume-0.1.7.json"),
        include_str!("../tests/fixtures/resume-0.1.8.json"),
        include_str!("../tests/fixtures/resume-0.1.9.json"),
    ] {
        released_folder_resumes(fixture);
    }
}

fn released_folder_resumes(fixture: &str) {
    const OTHER: &str = "abcdef0123456789abcdef01";
    struct ReleasedBrowser {
        inner: Fake,
        fetched: Vec<String>,
    }
    impl Transport for ReleasedBrowser {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            if path.contains("/e/") || path.contains("/externaldata/") {
                self.fetched.push(path.into());
            }
            let mut response = self.inner.call(method, path, query, body, binary)?;
            if path.ends_with("elements") {
                response.text = json!([
                    {"id": ID, "name": "Part Studio", "elementType": "PARTSTUDIO"},
                    {"id": OTHER, "name": "Part Studio", "elementType": "PARTSTUDIO"}
                ])
                .to_string();
            }
            if path.ends_with(&format!("/documents/{ID}")) {
                response.text = json!({"name": "Example"}).to_string();
            }
            Ok(response)
        }
    }
    let p = dir();
    let mut rows: Value = serde_json::from_str(fixture).unwrap();
    let mut originals = Vec::new();
    for row in rows.as_array_mut().unwrap() {
        let element = row["element"].as_str().unwrap();
        let manifest = json!({
            "schema": "onshape-bundle/1", "document": {
                "host": "cad.onshape.com", "id": ID, "name": "Example",
                "microversion": row["microversion"], "workspace_or_version": "w", "wvid": ID
            }, "root_element": element,
            "elements": [{"id": element, "name": "Part Studio", "type": "PARTSTUDIO",
                "files": {"step": format!("partstudios/{element}/export.step")}}],
            "external": [], "omitted": [], "consistent": true
        });
        let bytes = bundle::zip(&[
            (
                "manifest.json".into(),
                serde_json::to_vec(&manifest).unwrap(),
            ),
            (
                format!("partstudios/{element}/export.step"),
                b"ISO-10303-21;oldEND-ISO-10303-21;".to_vec(),
            ),
        ]);
        for (field, data) in [
            ("path", bytes.clone()),
            ("step_path", b"ISO-10303-21;oldEND-ISO-10303-21;".to_vec()),
        ] {
            let path = p.join(row[field].as_str().unwrap());
            std::fs::write(&path, &data).unwrap();
            row[field] = json!(path);
            originals.push((path, data));
        }
        row["file_size"] = json!(bytes.len());
    }
    let mut opts = Options::new(p.join("profile"), p.clone());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(p.join(".onshape-export-state.json"));
    std::fs::write(
        opts.state_file.as_ref().unwrap(),
        serde_json::to_vec(&rows).unwrap(),
    )
    .unwrap();
    let log = p.join("lifeboat-onshape.log");
    let old_log = b"2026-01-01T00:00:00Z\tExample / Part Studio\tsaved\n";
    std::fs::write(&log, old_log).unwrap();
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let mut browser = ReleasedBrowser {
        inner: Fake {
            limited: false,
            missing_configuration: false,
            step: true,
            downloaded: false,
        },
        fetched: Vec::new(),
    };
    for pass in 0..2 {
        browser.fetched.clear();
        let result = export_with_transport(
            &[link()],
            &opts,
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            &mut browser,
            &clock,
        )
        .unwrap();
        assert_eq!(result.failed, 0);
        assert_eq!(result.saved, if pass == 0 { 1 } else { 0 });
        assert!(!browser
            .fetched
            .iter()
            .any(|path| path.contains(&format!("/e/{ID}"))));
        if pass == 0 {
            assert!(browser
                .fetched
                .iter()
                .any(|path| path.contains(&format!("/e/{OTHER}"))));
        } else {
            assert!(browser.fetched.is_empty());
        }
        for (path, bytes) in &originals {
            assert_eq!(&std::fs::read(path).unwrap(), bytes);
        }
        assert!(std::fs::read(&log).unwrap().starts_with(old_log));
    }
    let state = resume::load(opts.state_file.as_deref()).unwrap();
    assert_eq!(state.len(), 3);
    let paths: std::collections::HashSet<_> = state.iter().map(|row| &row.path).collect();
    assert_eq!(paths.len(), 3);
    std::fs::remove_dir_all(p).unwrap();
}

#[test]
fn item_specific_studio_failures_keep_later_good_items() {
    for status in [0, 1, 404, 410, 422] {
        let (summary, tried, events) =
            refusal_run(vec![status, status, status, status, status, 200, 200, 200]);
        assert_eq!(tried, 8);
        assert_eq!(summary.failed, 5);
        assert_eq!(summary.saved, 3);
        assert!(summary.halted.is_none());
        assert!(
            events
                .iter()
                .filter(|e| matches!(e, Event::Request { .. }))
                .count()
                < 150
        );
    }
}

#[test]
fn missing_or_inaccessible_documents_keep_later_good_links() {
    struct Documents {
        fake: Fake,
        status: u16,
    }
    impl Transport for Documents {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            if path.contains("/documents/") && (0..5).any(|n| path.contains(&format!("{n:024x}"))) {
                return Ok(Response {
                    status: self.status,
                    text: "Refused".into(),
                    retry_after: None,
                    remaining: None,
                });
            }
            self.fake.call(method, path, query, body, binary)
        }
    }
    for status in [403, 404, 503, 400] {
        let p = dir();
        let mut opts = Options::new(p.join("profile"), p.clone());
        opts.min_interval = Duration::ZERO;
        opts.save_step = false;
        let links: Vec<_> = (0..8)
            .map(|n| link().replacen(ID, &format!("{n:024x}"), 1))
            .collect();
        let mut server = Documents {
            fake: Fake {
                limited: false,
                missing_configuration: false,
                step: false,
                downloaded: false,
            },
            status,
        };
        let requests = std::cell::Cell::new(0);
        let summary = export_with_transport(
            &links,
            &opts,
            &|e| {
                if let Event::Request { count } = e {
                    requests.set(count);
                }
            },
            Arc::new(AtomicBool::new(false)),
            &mut server,
            &FakeClock(RefCell::new(UNIX_EPOCH)),
        )
        .unwrap();
        assert_eq!(summary.failed, 5);
        assert!(requests.get() < 150);
        // For 503, Onshape still answers who is signed in, so the other documents get their turn.
        if status != 400 {
            assert_eq!(summary.saved, 3);
            assert!(summary.halted.is_none());
        } else {
            assert_eq!(summary.saved, 0);
            let halt = summary.halted.unwrap();
            assert!(halt.contains("last 5 requests"));
            assert!(!halt.contains("last 5 Part Studios"));
        }
        std::fs::remove_dir_all(p).unwrap();
    }
}

#[test]
fn unknown_failures_count_toward_the_stop() {
    for error in [
        "Onshape sent an answer that could not be read. Try again later.",
        "Onshape is unavailable after two retries. Try again later. (Onshape answered 503)",
        "Something new.",
    ] {
        assert!(!fetch::only_this_item(error), "{error}");
    }
}

#[test]
fn stalled_download_counts_toward_the_stop() {
    // A stall usually means the connection is gone: five in a row must stop the export.
    let error = concat!(
        "Onshape stopped sending data for 2 minutes. ",
        "Check your connection and retry this item."
    );
    assert!(!fetch::only_this_item(error));
}

#[test]
fn resume_moved_output_duplicate_links_and_renamed_tab() {
    struct Renamed(Fake);
    impl Transport for Renamed {
        fn call(
            &mut self,
            method: &str,
            path: &str,
            body: &str,
            value: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            let mut response = self.0.call(method, path, body, value, binary)?;
            if path.ends_with("elements") {
                response.text =
                    json!([{"id":ID,"name":"Renamed tab","elementType":"PARTSTUDIO"}]).to_string();
            }
            Ok(response)
        }
    }
    let root = dir();
    let old = root.join("old");
    let moved = root.join("moved");
    let mut opts = Options::new(root.join("profile"), old.clone());
    opts.min_interval = Duration::ZERO;
    opts.save_step = true;
    opts.state_file = Some(root.join("state"));
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let mut fake = Renamed(Fake {
        limited: false,
        missing_configuration: false,
        step: true,
        downloaded: false,
    });
    let run = |opts: &Options, fake: &mut dyn Transport| {
        export_with_transport(
            &[link(), link()],
            opts,
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            fake,
            &clock,
        )
        .unwrap()
    };
    // Use the original tab name for the first export.
    let first = run(&opts, &mut fake.0);
    // The same link twice exports once.
    assert_eq!((first.saved, first.failed), (1, 0));
    let before = resume::load(opts.state_file.as_deref()).unwrap();
    let bytes = std::fs::read(&before[0].path).unwrap();
    let renamed = run(&opts, &mut fake);
    assert_eq!((renamed.saved, renamed.failed), (0, 0));
    assert_eq!(renamed.renamed, 1);
    assert!(!before[0].path.exists());
    let after = resume::load(opts.state_file.as_deref()).unwrap();
    let bundle_name = after[0].path.file_name().unwrap().to_owned();
    let step_name = after[0]
        .step_path
        .as_ref()
        .unwrap()
        .file_name()
        .unwrap()
        .to_owned();
    assert_eq!(std::fs::read(&after[0].path).unwrap(), bytes);
    std::fs::rename(&old, &moved).unwrap();
    opts.out_dir = moved.clone();
    // The stale state paths are recovered from manifests in the moved folder.
    let again = run(&opts, &mut fake);
    assert_eq!((again.saved, again.failed), (0, 0));
    assert_eq!(std::fs::read(moved.join(bundle_name)).unwrap(), bytes);
    assert_eq!(
        std::fs::read(moved.join(step_name)).unwrap(),
        b"ISO-10303-21;END-ISO-10303-21;"
    );
    assert_eq!(
        std::fs::read_dir(&moved)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "step"))
            .count(),
        1
    );
}

#[test]
fn simultaneous_resume_refuses_before_transport_and_releases_lock() {
    let root = dir();
    let mut opts = Options::new(root.join("profile"), root.clone());
    opts.state_file = Some(root.join("state"));
    let state = root.join("state");
    assert!(!resume::in_use(&state));
    let held = resume::lock(opts.state_file.as_deref()).unwrap();
    assert!(resume::in_use(&state));
    let mut fake = Fake {
        limited: false,
        missing_configuration: false,
        step: true,
        downloaded: false,
    };
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    let err = export_with_transport(
        &[link()],
        &opts,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        &mut fake,
        &clock,
    )
    .unwrap_err();
    assert!(err.contains("another export"));
    assert!(!fake.downloaded);
    drop(held);
    assert!(resume::lock(opts.state_file.as_deref()).is_ok());
}

#[test]
fn run_log_is_bounded_across_resumes_and_keeps_newest_lines() {
    let out = dir();
    for run in 0..40 {
        let mut log = run_log::RunLog::open(&out, &|_| {});
        for _ in 0..40 {
            log.append(&format!("{run}: {}\n", "x".repeat(1024)));
        }
        log.append(&format!("newest {run}\n"));
        let bytes = std::fs::read(out.join("lifeboat-onshape.log")).unwrap();
        assert!(bytes.len() <= run_log::LIMIT);
        assert!(bytes.ends_with(format!("newest {run}\n").as_bytes()));
        assert!(bytes.starts_with(b"0:") || bytes[0].is_ascii_digit());
    }
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn competing_run_does_not_interleave_and_notices_once() {
    let out = dir();
    let mut first = run_log::RunLog::open(&out, &|_| {});
    let notices = RefCell::new(Vec::new());
    let emit = |event| notices.borrow_mut().push(event);
    let mut second = run_log::RunLog::open(&out, &emit);
    first.append("first start\n");
    second.append("second\n");
    second.append("second again\n");
    first.append("first end\n");
    assert_eq!(notices.borrow().len(), 1);
    assert_eq!(
        std::fs::read_to_string(out.join("lifeboat-onshape.log")).unwrap(),
        "first start\nfirst end\n"
    );
    drop(first);
    drop(second);
    let mut next = run_log::RunLog::open(&out, &emit);
    next.append("next\n");
    assert!(std::fs::read_to_string(out.join("lifeboat-onshape.log"))
        .unwrap()
        .ends_with("next\n"));
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn log_does_not_persist_transport_credentials() {
    let out = dir();
    let mut log = run_log::RunLog::open(&out, &|_| {});
    item_log(
        &mut log,
        &FakeClock(RefCell::new(UNIX_EPOCH)),
        ("host", "document", "element"),
        "failed: Cookie: onshape-session=COOKIE_MARKER Authorization: Bearer TOKEN_MARKER",
        None,
        UNIX_EPOCH,
    )
    .unwrap();
    let text = std::fs::read_to_string(out.join("lifeboat-onshape.log")).unwrap();
    assert!(!text.contains("COOKIE_MARKER"));
    assert!(!text.contains("TOKEN_MARKER"));
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn unavailable_log_does_not_stop_export_and_notices_once() {
    let out = dir();
    // A directory fails to open for writing even when the test runs as root.
    std::fs::create_dir(out.join("lifeboat-onshape.log")).unwrap();
    let events = RefCell::new(Vec::new());
    let result = export_with_transport(
        &[],
        &Options::new(out.join("profile"), out.clone()),
        &|event| events.borrow_mut().push(event),
        Arc::new(AtomicBool::new(false)),
        &mut Fake {
            limited: false,
            missing_configuration: false,
            step: true,
            downloaded: false,
        },
        &FakeClock(RefCell::new(UNIX_EPOCH)),
    )
    .unwrap();
    assert_eq!(result.failed, 0);
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| matches!(e, Event::Step { text } if text.contains("without logging")))
            .count(),
        1
    );
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn readonly_log_notices_once_and_preserves_contents() {
    let out = dir();
    let path = out.join("lifeboat-onshape.log");
    std::fs::write(&path, "old\n").unwrap();
    let original = std::fs::metadata(&path).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    std::fs::set_permissions(&path, readonly).unwrap();
    let notices = RefCell::new(Vec::new());
    let emit = |event| notices.borrow_mut().push(event);
    let mut log = run_log::RunLog::open(&out, &emit);
    log.append("new\n");
    log.append("another\n");
    assert_eq!(notices.borrow().len(), 1);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "old\n");
    std::fs::set_permissions(&path, original).unwrap();
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn cancel_at_every_request_download_and_progress_write() {
    use crash_fixture::*;
    let baseline = dir();
    fault::COUNTER.with(|c| c.set(Some((0, usize::MAX))));
    run(&baseline, &mut transport());
    let points = fault::COUNTER.with(|c| c.replace(None).unwrap().0);
    let expected = snapshot(&baseline);
    for stop in 0..=points {
        let path = dir();
        let flag = Arc::new(AtomicBool::new(stop == 0));
        let mut opts = Options::new(path.join("profile"), path.clone());
        opts.state_file = Some(path.join("state"));
        opts.min_interval = Duration::ZERO;
        opts.save_step = true;
        fault::CANCEL.with(|c| *c.borrow_mut() = Some((stop, flag.clone())));
        let mut fake = transport();
        let result = export_with_transport(
            &[link()],
            &opts,
            &|_| {},
            flag.clone(),
            &mut fake,
            &FakeClock(RefCell::new(UNIX_EPOCH)),
        )
        .unwrap();
        fault::CANCEL.with(|c| *c.borrow_mut() = None);
        if stop == 0 {
            assert!(fake.requests.is_empty());
        }
        // A cancel after return cannot change the completed summary.
        let stopped = flag.load(Ordering::Relaxed);
        flag.store(true, Ordering::Relaxed);
        // A cancel at the last write can land after the work is done: then it finished.
        assert!(
            !result.stopped || stopped,
            "stopped without a cancel at {stop}"
        );
        if !result.stopped {
            assert_eq!(
                snapshot(&path).len(),
                expected.len(),
                "unfinished without a stop at {stop}"
            );
        }
        assert_eq!(result.failed, 0);
        for (name, bytes) in snapshot(&path) {
            assert_eq!(
                expected.get(&name),
                Some(&bytes),
                "partial final file at {stop}"
            );
        }
        let state_path = path.join("state");
        if state_path.exists() {
            let _: Value = serde_json::from_slice(&std::fs::read(&state_path).unwrap()).unwrap();
        }
        let mut state = resume::load(Some(&state_path)).unwrap();
        resume::recover(&path, &mut state);
        let finished: Vec<_> = state.iter().map(|r| r.element.clone()).collect();
        let mut fake = transport();
        let result = run(&path, &mut fake);
        assert_eq!(result.failed, 0);
        assert_eq!(result.saved + result.skipped, 3);
        for id in finished {
            assert!(!fake
                .requests
                .iter()
                .any(|p| p.contains(&format!("/e/{id}/"))));
        }
        assert_eq!(snapshot(&path), expected, "resume at {stop}");
        assert_eq!(resume::load(Some(&state_path)).unwrap().len(), 3);
    }
}

#[test]
fn cancel_while_waiting_for_translation_then_resume() {
    struct CancelClock(Arc<AtomicBool>);
    impl Clock for CancelClock {
        fn now(&self) -> SystemTime {
            UNIX_EPOCH
        }
        fn sleep(&self, _: Duration) {
            self.0.store(true, Ordering::Relaxed);
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let path = dir();
    let mut opts = Options::new(path.join("profile"), path.clone());
    opts.state_file = Some(path.join("state"));
    opts.min_interval = Duration::ZERO;
    opts.save_step = true;
    let fake = || AssemblyFake {
        inner: Fake {
            limited: false,
            missing_configuration: false,
            step: true,
            downloaded: false,
        },
        status: "DONE",
        requests: 0,
        translations: 0,
    };
    let flag = Arc::new(AtomicBool::new(false));
    let result = export_with_transport(
        &[link()],
        &opts,
        &|_| {},
        flag.clone(),
        &mut fake(),
        &CancelClock(flag),
    )
    .unwrap();
    assert!(result.stopped);
    assert_eq!((result.saved, result.failed), (0, 0));
    assert!(crash_fixture::snapshot(&path).is_empty());
    assert!(resume::load(opts.state_file.as_deref()).unwrap().is_empty());
    let clock = FakeClock(RefCell::new(UNIX_EPOCH));
    for expected in [(2, 0), (0, 2)] {
        let result = export_with_transport(
            &[link()],
            &opts,
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            &mut fake(),
            &clock,
        )
        .unwrap();
        assert_eq!((result.saved, result.skipped), expected);
        assert_eq!(result.failed, 0);
        assert_eq!(resume::load(opts.state_file.as_deref()).unwrap().len(), 2);
    }
}

// Keep the transport fake responsible for payloads; only names and the version change.
struct RenameFake {
    fake: Fake,
    renamed: bool,
    edited: bool,
}
impl RenameFake {
    fn new() -> Self {
        Self {
            fake: Fake {
                limited: false,
                missing_configuration: false,
                step: true,
                downloaded: false,
            },
            renamed: false,
            edited: false,
        }
    }
}
impl Transport for RenameFake {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        let mut response = self.fake.call(method, path, query, body, binary)?;
        if self.renamed && path.ends_with("elements") {
            response.text =
                json!([{"id":ID,"name":"Private tab","elementType":"PARTSTUDIO"}]).to_string();
        } else if self.renamed && path == format!("/documents/{ID}") {
            response.text = json!({"name":"Private document"}).to_string();
        } else if self.edited && path.ends_with("currentmicroversion") {
            response.text = json!({"microversion":"edited"}).to_string();
        }
        Ok(response)
    }
}
fn rename_options() -> Options {
    let root = dir();
    let mut opts = Options::new(root.join("profile"), root.clone());
    opts.min_interval = Duration::ZERO;
    opts.save_step = true;
    opts.state_file = Some(root.join("state"));
    opts
}
fn rename_run(opts: &Options, fake: &mut RenameFake) -> Summary {
    let events = RefCell::new(Vec::new());
    let summary = export_with_transport(
        &[link()],
        opts,
        &|event| events.borrow_mut().push(event),
        Arc::new(AtomicBool::new(false)),
        fake,
        &FakeClock(RefCell::new(UNIX_EPOCH)),
    )
    .unwrap();
    let events = events.borrow();
    let finished = serde_json::to_value(events.last().unwrap()).unwrap();
    assert_eq!(finished["type"], "finished");
    assert_eq!(finished["renamed"], summary.renamed);
    summary
}

#[test]
fn rename_onto_a_taken_name_uses_a_numbered_name() {
    // A taken bundle or STEP name: the pair moves to a numbered name; nothing is overwritten.
    for extension in ["onshape-bundle", "step"] {
        let opts = rename_options();
        let mut fake = RenameFake::new();
        assert_eq!(rename_run(&opts, &mut fake).saved, 1);
        let clash = opts
            .out_dir
            .join(format!("Private document - Private tab.{extension}"));
        std::fs::write(&clash, b"unrelated").unwrap();
        fake.renamed = true;
        fake.fake.downloaded = false;
        let run = rename_run(&opts, &mut fake);
        assert_eq!((run.failed, run.saved, run.renamed), (0, 0, 1));
        assert!(!fake.fake.downloaded);
        assert_eq!(std::fs::read(&clash).unwrap(), b"unrelated");
        let after = resume::load(opts.state_file.as_deref()).unwrap();
        assert_ne!(after[0].path, clash);
        assert_ne!(after[0].step_path.as_ref(), Some(&clash));
        assert!(after[0].path.exists());
    }
}

#[test]
fn rename_with_new_version_downloads_and_keeps_previous_files() {
    let opts = rename_options();
    let mut fake = RenameFake::new();
    assert_eq!(rename_run(&opts, &mut fake).saved, 1);
    let before = resume::load(opts.state_file.as_deref()).unwrap();
    let bytes = std::fs::read(&before[0].path).unwrap();
    fake.renamed = true;
    fake.edited = true;
    fake.fake.downloaded = false;
    let result = rename_run(&opts, &mut fake);
    assert_eq!((result.saved, result.failed, result.renamed), (1, 0, 0));
    assert!(fake.fake.downloaded);
    assert_eq!(std::fs::read(&before[0].path).unwrap(), bytes);
    assert_eq!(
        std::fs::read(before[0].step_path.as_ref().unwrap()).unwrap(),
        b"ISO-10303-21;END-ISO-10303-21;"
    );
    let after = resume::load(opts.state_file.as_deref()).unwrap();
    let new = after.iter().find(|r| r.microversion == "edited").unwrap();
    assert_eq!(
        new.path.file_stem().unwrap(),
        "Private document - Private tab"
    );
    assert!(new.step_path.as_ref().unwrap().is_file());
}

#[test]
fn rename_without_progress_keeps_old_names_without_failure() {
    let mut opts = rename_options();
    opts.state_file = None;
    let mut fake = RenameFake::new();
    assert_eq!(rename_run(&opts, &mut fake).saved, 1);
    let mut before = resume::State::default();
    resume::recover(&opts.out_dir, &mut before);
    let bytes = std::fs::read(&before[0].path).unwrap();
    fake.renamed = true;
    fake.fake.downloaded = false;
    let result = rename_run(&opts, &mut fake);
    assert_eq!(
        (result.failed, result.saved, result.renamed, result.skipped),
        (0, 0, 0, 1)
    );
    assert!(!fake.fake.downloaded);
    assert_eq!(std::fs::read(&before[0].path).unwrap(), bytes);
    assert!(before[0].path.with_extension("step").is_file());
    assert!(!opts
        .out_dir
        .join("Private document - Private tab.onshape-bundle")
        .exists());
}

#[test]
fn rename_log_omits_document_and_tab_names() {
    let opts = rename_options();
    let mut fake = RenameFake::new();
    assert_eq!(rename_run(&opts, &mut fake).saved, 1);
    fake.renamed = true;
    assert_eq!(rename_run(&opts, &mut fake).renamed, 1);
    let log = std::fs::read_to_string(opts.out_dir.join("lifeboat-onshape.log")).unwrap();
    let lines: Vec<_> = log
        .lines()
        .filter(|line| line.split('\t').nth(2) == Some("renamed"))
        .collect();
    assert_eq!(lines.len(), 1);
    for name in ["Private document", "Private tab", "Part Studio", ID] {
        assert!(!log.contains(name));
    }
}

#[test]
fn item_log_format_has_stable_private_id_bytes_and_seconds() {
    let out = dir();
    let mut log = run_log::RunLog::open(&out, &|_| {});
    let clock = FakeClock(RefCell::new(UNIX_EPOCH + Duration::from_millis(1250)));
    for outcome in ["saved", "skipped", "renamed", "failed"] {
        item_log(
            &mut log,
            &clock,
            ("private-host", "private-document-id", "private-element-id"),
            outcome,
            (outcome == "saved").then_some(12345),
            UNIX_EPOCH,
        )
        .unwrap();
    }
    let text = std::fs::read_to_string(out.join("lifeboat-onshape.log")).unwrap();
    assert_eq!(text.lines().count(), 4);
    for (line, outcome) in text.lines().zip(["saved", "skipped", "renamed", "failed"]) {
        let columns: Vec<_> = line.split('\t').collect();
        assert_eq!(
            columns,
            vec![
                "1970-01-01T00:00:01Z",
                "7ed7f660",
                outcome,
                if outcome == "saved" { "12345" } else { "-" },
                "1.250"
            ]
        );
    }
    for secret in [
        "private-host",
        "private-document-id",
        "private-element-id",
        "Private document",
        "Private tab",
    ] {
        assert!(!text.contains(secret));
    }
}

#[test]
fn summary_halt_codes_never_include_messages() {
    let cases = [
        (HaltCode::Limit, "limit"),
        (HaltCode::DiskFull, "disk_full"),
        (HaltCode::BrowserClosed, "browser_closed"),
        (HaltCode::Network, "network"),
        (HaltCode::Other, "other"),
    ];
    for (code, expected) in cases {
        let summary = Summary {
            halted: Some("PRIVATE reply\twith a path /private/output\nand a document name".into()),
            ..Summary::default()
        };
        let outcome = summary_outcome(&summary, code);
        assert_eq!(
            outcome,
            format!("summary saved=0;failed=0;skipped=0;renamed=0;halted={expected}")
        );
        assert!(!outcome.contains("PRIVATE"));
        assert!(!outcome.contains("/private/output"));
        assert!(!outcome.contains('\t'));
        assert!(!outcome.contains('\n'));
    }
}

#[test]
fn repeated_refusal_codes_are_fixed() {
    for (error, expected) in [
        (
            "Onshape refused access to this document. private reply",
            "other",
        ),
        (
            "Could not reach Onshape after three retries. private reply",
            "network",
        ),
        (
            "Onshape is unavailable after two retries. private reply",
            "network",
        ),
        ("Unexpected private reply", "other"),
    ] {
        assert_eq!(HaltCode::refusal(error).as_str(), expected);
    }
}

#[test]
fn summary_finished_and_stopped_keep_their_states() {
    let mut summary = Summary::default();
    assert!(summary_outcome(&summary, HaltCode::Other).ends_with(";finished"));
    summary.stopped = true;
    summary.halted = Some("private reply".into());
    assert!(summary_outcome(&summary, HaltCode::Limit).ends_with(";stopped"));
}

/// For the two cases below: a document edited during the run, or a translation that reports a
/// limit once.
struct Later(crash_fixture::Three, bool, usize);
impl Transport for Later {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        let mut response = self.0.call(method, path, query, body, binary)?;
        if self.1 && path.ends_with("currentmicroversion") {
            // 1: listing, 2: end of the first studio, then the person edits.
            self.2 += 1;
            if self.2 > 2 {
                response.text = json!({"microversion": "edited"}).to_string();
            }
        } else if !self.1 && path.ends_with("/export/step") && self.2 == 0 {
            self.2 = 1;
            response.text =
                json!({"requestState": "FAILED", "failureReason": "Daily limit reached"})
                    .to_string();
        } else if !self.1 && path == "/users/sessioninfo" && self.2 == 1 {
            // The limit is the account's: other requests are refused too.
            self.2 = 2;
            response.status = 429;
        }
        Ok(response)
    }
}

#[test]
fn an_edited_document_is_saved_at_its_new_revision() {
    let path = dir();
    let summary = crash_fixture::run(&path, &mut Later(crash_fixture::transport(), true, 0));
    assert_eq!((summary.saved, summary.failed), (3, 0));
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn a_limit_reported_by_a_translation_waits() {
    let path = dir();
    let mut options = Options::new(path.join("profile"), path.clone());
    (options.wait_for_allowance, options.min_interval) = (true, Duration::ZERO);
    let mut transport = Later(crash_fixture::transport(), false, 0);
    let summary = export_with_transport(
        &[link()],
        &options,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        &mut transport,
        &FakeClock(RefCell::new(UNIX_EPOCH)),
    )
    .unwrap();
    assert_eq!((summary.saved, summary.halted), (3, None));
    std::fs::remove_dir_all(path).unwrap();
}

mod unattended {
    use super::*;
    use crash_fixture::{Three, STUDIOS};

    type Answer = Option<Result<Response, String>>;
    const HOUR: Duration = Duration::from_secs(3600);

    /// Three studios behind a browser window and a connection that can fail. `fail` sees each
    /// path and the time since the start, and answers instead of Onshape when it returns Some.
    struct Shaky<'a, F> {
        inner: Three,
        clock: &'a FakeClock,
        fail: F,
        closes: Option<Duration>,
        can_restart: bool,
        restarts: Vec<Duration>,
        navigations: usize,
    }
    impl<F> Shaky<'_, F> {
        fn now(&self) -> Duration {
            self.clock.monotonic()
        }
        fn closed(&self) -> bool {
            self.closes.is_some_and(|at| self.now() >= at)
        }
    }
    impl<F: FnMut(&str, Duration) -> Answer> Transport for Shaky<'_, F> {
        fn alive(&mut self) -> bool {
            !self.closed()
        }
        fn restart(&mut self) -> Result<(), String> {
            self.restarts.push(self.now());
            if !self.can_restart {
                return Err("no browser".into());
            }
            self.closes = None;
            Ok(())
        }
        fn navigate(&mut self, _: &str) -> Result<(), String> {
            self.navigations += 1;
            Ok(())
        }
        fn call(
            &mut self,
            method: &str,
            path: &str,
            query: &str,
            body: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            if self.closed() {
                return closed_window();
            }
            let now = self.now();
            match (self.fail)(path, now) {
                Some(answer) => answer,
                None => self.inner.call(method, path, query, body, binary),
            }
        }
    }
    fn shaky<F: FnMut(&str, Duration) -> Answer>(clock: &FakeClock, fail: F) -> Shaky<'_, F> {
        Shaky {
            inner: crash_fixture::transport(),
            clock,
            fail,
            closes: None,
            can_restart: true,
            restarts: Vec::new(),
            navigations: 0,
        }
    }
    fn clock() -> FakeClock {
        FakeClock(RefCell::new(UNIX_EPOCH))
    }
    fn closed_window() -> Result<Response, String> {
        Err("The browser window was closed. Click Resume to open it again.".into())
    }
    fn answer(status: u16, text: String, retry_after: Option<&str>) -> Answer {
        Some(Ok(Response {
            status,
            text,
            retry_after: retry_after.map(str::to_owned),
            remaining: None,
        }))
    }
    fn revision(text: String) -> Answer {
        answer(200, json!({"microversion": text}).to_string(), None)
    }

    struct Run {
        summary: Summary,
        texts: Vec<String>,
        finished: Value,
        log: String,
    }
    /// stop_at: press Stop when this text appears.
    fn run(
        transport: &mut dyn Transport,
        clock: &FakeClock,
        wait: bool,
        stop_at: Option<&str>,
    ) -> Run {
        let path = dir();
        let mut options = Options::new(path.join("profile"), path.clone());
        (options.wait_for_allowance, options.min_interval) = (wait, Duration::ZERO);
        let cancel = Arc::new(AtomicBool::new(false));
        let texts = RefCell::new(Vec::new());
        let finished = RefCell::new(Value::Null);
        let events = |event: Event| match event {
            Event::Step { text } | Event::Error { plain: text } => {
                if stop_at.is_some_and(|stop| text.contains(stop)) {
                    cancel.store(true, Ordering::Relaxed);
                }
                texts.borrow_mut().push(text);
            }
            Event::Finished { .. } => *finished.borrow_mut() = json!(event),
            _ => {}
        };
        let summary = export_with_transport(
            &[link()],
            &options,
            &events,
            cancel.clone(),
            transport,
            clock,
        )
        .unwrap();
        let log = std::fs::read_to_string(path.join("lifeboat-onshape.log")).unwrap();
        std::fs::remove_dir_all(path).unwrap();
        Run {
            summary,
            texts: texts.into_inner(),
            finished: finished.into_inner(),
            log,
        }
    }
    fn count(run: &Run, text: &str) -> usize {
        run.texts.iter().filter(|t| t.contains(text)).count()
    }
    fn features(transport: &Three) -> Vec<&str> {
        transport
            .requests
            .iter()
            .filter(|path| path.ends_with("/features"))
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn a_document_edited_all_the_time_gets_one_more_try_per_item() {
        let clock = clock();
        let mut edits = 0;
        let mut transport = shaky(&clock, |path, _| {
            path.ends_with("currentmicroversion").then(|| {
                edits += 1;
                revision(format!("edit-{edits}"))
            })?
        });
        let run = run(&mut transport, &clock, false, None);
        assert_eq!((run.summary.saved, run.summary.failed), (0, 3));
        assert_eq!(features(&transport.inner).len(), 6);
    }

    #[test]
    fn after_a_wait_the_revision_is_read_before_the_next_item() {
        let clock = clock();
        let (mut limited, mut reads) = (false, 0);
        let mut transport = shaky(&clock, |path, _| {
            if path.ends_with("/sketches") && !limited {
                limited = true;
                return answer(429, String::new(), Some("7200"));
            }
            if !path.ends_with("currentmicroversion") {
                return None;
            }
            // 1: listing, 2: end of the first studio, then the person edits.
            reads += 1;
            revision(if reads > 2 { "edited" } else { "mid" }.into())
        });
        let run = run(&mut transport, &clock, true, None);
        assert_eq!((run.summary.saved, run.summary.failed), (3, 0));
        let paths = features(&transport.inner);
        assert_eq!(paths.len(), 3, "no item was fetched twice: {paths:?}");
        assert!(paths[0].contains("/m/mid/"));
        assert!(paths[1..].iter().all(|path| path.contains("/m/edited/")));
        assert_eq!(count(&run, "Start again with the same links and folder"), 1);
        assert_eq!(count(&run, "Resume carries on"), 0);
    }

    #[test]
    fn a_window_closed_during_a_wait_is_opened_again_within_about_a_minute() {
        let clock = clock();
        let mut limited = false;
        let mut transport = shaky(&clock, |path, _| {
            if path.ends_with("/sketches") && !limited {
                limited = true;
                return answer(429, String::new(), Some("72000"));
            }
            None
        });
        transport.closes = Some(2 * HOUR);
        let run = run(&mut transport, &clock, true, None);
        assert_eq!(run.summary.saved, 3);
        assert_eq!(run.summary.halted, None);
        assert_eq!(transport.restarts.len(), 1);
        assert!(transport.restarts[0] < 2 * HOUR + Duration::from_secs(70));
        // The line about the wait is back on screen after the window opened.
        assert_eq!(count(&run, "Carries on at"), 2);
    }

    #[test]
    fn a_window_that_stays_closed_ends_the_run_with_the_real_counts() {
        for (wait, can_restart, restarts) in [(true, true, 60), (true, false, 60), (false, true, 0)]
        {
            let clock = clock();
            let mut studios = 0;
            let mut transport = shaky(&clock, |path, _| {
                studios += usize::from(studios < 2 && path.ends_with("/features"));
                (studios == 2).then(closed_window)
            });
            transport.can_restart = can_restart;
            let run = run(&mut transport, &clock, wait, None);
            assert_eq!(transport.restarts.len(), restarts);
            // Three quick tries, then one a minute.
            for pair in transport.restarts.windows(2).skip(2) {
                assert!(pair[1] - pair[0] >= Duration::from_secs(60));
            }
            assert_eq!((run.summary.saved, run.summary.failed), (1, 0));
            assert!(run.summary.halted.unwrap().contains("window was closed"));
            assert_eq!(run.finished["saved"], 1);
            assert_eq!(run.finished["halted"], "browser_closed");
            assert!(run
                .log
                .contains("summary saved=1;failed=0;skipped=0;renamed=0;halted=browser_closed"));
        }
    }

    fn outage(status: Option<u16>) -> Answer {
        match status {
            Some(status) => answer(status, String::new(), None),
            None => Some(Err("page script failed: TypeError: Failed to fetch".into())),
        }
    }

    #[test]
    fn an_outage_of_five_hours_is_waited_out() {
        for (status, line) in [
            (None, "No connection. Trying again every minute."),
            (
                Some(503),
                "Onshape is not available. Trying again every minute.",
            ),
        ] {
            let clock = clock();
            let (mut started, mut tries) = (false, 0);
            let mut transport = shaky(&clock, |path, now| {
                started |= path.ends_with("/sketches");
                if !started || now >= 5 * HOUR {
                    return None;
                }
                tries += 1;
                outage(status)
            });
            let run = run(&mut transport, &clock, true, None);
            assert_eq!((run.summary.saved, run.summary.failed), (3, 0));
            assert_eq!(run.summary.halted, None);
            assert_eq!(count(&run, line), 1);
            assert_eq!(count(&run, "can be reached again"), 1);
            drop(transport);
            assert!(tries <= 5 * 60 + 5, "{tries}");
        }
    }

    #[test]
    fn an_outage_of_thirty_hours_is_waited_out_and_stop_is_noticed_at_once() {
        for stop in [None, Some("No connection.")] {
            let clock = clock();
            let (mut studios, mut down) = (0, None);
            let mut transport = shaky(&clock, |path, now| {
                studios += usize::from(studios < 2 && path.ends_with("/features"));
                if studios == 2 && now < *down.get_or_insert(now) + 30 * HOUR {
                    outage(None)
                } else {
                    None
                }
            });
            let run = run(&mut transport, &clock, true, stop);
            if stop.is_some() {
                assert!(run.summary.stopped);
                assert_eq!((run.summary.saved, run.summary.failed), (1, 0));
                assert!(clock.monotonic() < Duration::from_secs(30));
            } else {
                assert_eq!((run.summary.saved, run.summary.failed), (3, 0));
                assert_eq!(run.summary.halted, None);
                assert_eq!(count(&run, "Trying again every 20 minutes."), 1);
                assert!(clock.monotonic() >= 30 * HOUR && clock.monotonic() < 31 * HOUR);
            }
        }
    }

    #[test]
    fn an_error_of_one_item_does_not_hold_up_the_rest() {
        let clock = clock();
        let mut sessions = 0;
        let mut transport = shaky(&clock, |path, _| {
            sessions += usize::from(path == "/users/sessioninfo");
            if path.contains(STUDIOS[1]) {
                outage(Some(503))
            } else {
                None
            }
        });
        let run = run(&mut transport, &clock, true, None);
        assert_eq!((run.summary.saved, run.summary.failed), (2, 1));
        assert_eq!(run.summary.halted, None);
        assert_eq!(count(&run, "every minute"), 0);
        drop(transport);
        assert_eq!(sessions, 2, "sign-in check and one request to compare");
        assert!(clock.monotonic() < Duration::from_secs(60));
    }

    #[test]
    fn a_page_that_did_not_load_is_loaded_again_and_is_not_a_sign_in() {
        let clock = clock();
        let mut transport = shaky(&clock, |_, now| {
            (now < HOUR).then(|| answer(0, fetch::NOT_LOADED.into(), None))?
        });
        let run = run(&mut transport, &clock, true, None);
        assert_eq!(run.summary.saved, 3);
        assert_eq!(run.summary.halted, None);
        assert!(transport.navigations > 30);
        assert_eq!(count(&run, "Sign in to"), 0);
    }

    #[test]
    fn a_translation_limit_of_one_item_does_not_stop_the_others() {
        let clock = clock();
        let mut asked = 0;
        let mut transport = shaky(&clock, |path, _| {
            asked += usize::from(path.ends_with("/export/step"));
            if asked > 1 || !path.ends_with("/export/step") {
                return None;
            }
            let job = json!({"requestState": "FAILED", "failureReason": "Size limit reached"});
            answer(200, job.to_string(), None)
        });
        let run = run(&mut transport, &clock, true, None);
        assert_eq!((run.summary.saved, run.summary.failed), (2, 1));
        assert_eq!(run.summary.halted, None);
        // Onshape answers another request, so nothing is waited for.
        assert_eq!(count(&run, "Carries on at"), 0);
        assert_eq!(
            count(&run, "but answers other requests. Size limit reached"),
            1
        );
        assert!(clock.monotonic() < Duration::from_secs(60));
        assert!(!run.log.contains("Size limit reached"));
    }

    #[test]
    fn a_translation_limit_that_stays_is_looked_at_until_it_is_over() {
        let clock = clock();
        let mut limited = false;
        let mut transport = shaky(&clock, |path, now| {
            if now >= 30 * HOUR {
                return None;
            }
            if limited && path == "/users/sessioninfo" {
                return answer(429, String::new(), None);
            }
            if !path.ends_with("/export/step") {
                return None;
            }
            limited = true;
            let job = json!({"requestState": "FAILED", "failureReason": "Hourly limit reached"});
            answer(200, job.to_string(), None)
        });
        let run = run(&mut transport, &clock, true, None);
        assert_eq!((run.summary.saved, run.summary.failed), (3, 0));
        assert_eq!(run.summary.halted, None);
        let looks = count(&run, "looks again at");
        assert!((30..60).contains(&looks), "{looks}");
        assert!(clock.monotonic() >= 30 * HOUR && clock.monotonic() < 32 * HOUR);
    }

    #[test]
    fn a_large_run_says_what_happens_at_the_limit() {
        for (wait, text) in [(true, "carry on by itself"), (false, "may stop partway")] {
            let clock = clock();
            let mut transport = shaky(&clock, |path, _| {
                if !path.ends_with("/elements") {
                    return None;
                }
                let tabs: Vec<_> = (0..201)
                    .map(|n| json!({"id": format!("{n:024x}"), "elementType": "PARTSTUDIO"}))
                    .collect();
                answer(200, Value::Array(tabs).to_string(), None)
            });
            let run = run(&mut transport, &clock, wait, Some("Found 201"));
            assert!(run.summary.stopped);
            assert_eq!(count(&run, text), 1);
            assert_eq!(count(&run, "may stop partway"), usize::from(!wait));
        }
    }

    #[test]
    fn a_wait_does_not_use_up_the_time_of_an_assembly_translation() {
        struct Slow {
            inner: AssemblyFake,
            limited_at: &'static str,
            limited: bool,
            polls: usize,
        }
        impl Transport for Slow {
            fn call(
                &mut self,
                method: &str,
                path: &str,
                query: &str,
                body: Option<Value>,
                binary: bool,
            ) -> Result<Response, String> {
                if path.contains("/translations") {
                    if !self.limited && path.starts_with(self.limited_at) {
                        self.limited = true;
                        return answer(429, String::new(), Some("7200")).unwrap();
                    }
                    if path == "/translations/job" {
                        self.polls += 1;
                        if self.polls == 1 {
                            let job = json!({"id": "job", "requestState": "ACTIVE"});
                            return answer(200, job.to_string(), None).unwrap();
                        }
                    }
                }
                self.inner.call(method, path, query, body, binary)
            }
        }
        for limited_at in ["/assemblies/", "/translations/job"] {
            let mut transport = Slow {
                inner: AssemblyFake {
                    inner: Fake {
                        limited: false,
                        missing_configuration: false,
                        step: true,
                        downloaded: false,
                    },
                    status: "DONE",
                    requests: 0,
                    translations: 0,
                },
                limited_at,
                limited: false,
                polls: 0,
            };
            let run = run(&mut transport, &clock(), true, None);
            assert_eq!((run.summary.saved, run.summary.failed), (2, 0));
            assert!(transport.limited);
            assert_eq!(transport.inner.translations, 1, "{limited_at}");
        }
    }
}
