use super::*;
use std::cell::RefCell;

const ID: &str = "0123456789abcdef01234567";

struct Fake {
    navigations: Vec<String>,
    requests: Vec<(String, String)>,
    probes: usize,
}
impl Transport for Fake {
    fn navigate(&mut self, origin: &str) -> Result<(), String> {
        self.navigations.push(origin.into());
        Ok(())
    }
    fn call_origin(
        &mut self,
        origin: &str,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        self.requests.push((origin.into(), path.into()));
        self.call(method, path, query, body, binary)
    }
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let text = if path == "/users/sessioninfo" {
            self.probes += 1;
            if self.probes % 2 == 1 { "" } else { "{}" }.into()
        } else if path.ends_with("currentmicroversion") {
            json!({"microversion":"mid"}).to_string()
        } else if path.ends_with("/elements") {
            json!([{"id":ID,"name":"Assembly","elementType":"ASSEMBLY"}]).to_string()
        } else if path == format!("/documents/{ID}") {
            json!({"name":"Document"}).to_string()
        } else {
            panic!("unexpected request {path}");
        };
        Ok(Response {
            status: 200,
            text,
            retry_after: None,
        })
    }
}
struct NoWait;
impl Clock for NoWait {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH
    }
    fn sleep(&self, _: Duration) {}
}

#[test]
fn enterprise_transport_and_hosted_resume() {
    let root = std::env::temp_dir().join(format!("onshape-hosts-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let output = root.join("saved.step");
    std::fs::write(&output, b"step").unwrap();
    let state_path = root.join("state.json");
    // Historical files lack a host.
    std::fs::write(
        &state_path,
        json!([{
            "document":ID, "element":ID, "microversion":"mid", "path":output
        }])
        .to_string(),
    )
    .unwrap();
    let mut state = resume::load(Some(&state_path)).unwrap();
    assert_eq!(state[0].host, "cad.onshape.com");
    assert!(resume::saved_host(&state, "cad.onshape.com", ID, ID, "mid"));
    assert!(!resume::saved_host(
        &state,
        "acme.onshape.com",
        ID,
        ID,
        "mid"
    ));
    state.push(resume::HostedRecord {
        host: "acme.onshape.com".into(),
        record: resume::Record {
            document: ID.into(),
            element: ID.into(),
            microversion: "mid".into(),
            path: output.clone(),
            step_path: None,
        },
    });
    resume::store(Some(&state_path), &state).unwrap();
    let mut opts = Options::new(root.join("profile"), root.clone());
    opts.state_file = Some(state_path.clone());
    let mut fake = Fake {
        navigations: vec![],
        requests: vec![],
        probes: 0,
    };
    let events = RefCell::new(Vec::new());
    let run = |links: &[String], fake: &mut Fake| {
        export_with_transport(
            links,
            &opts,
            &|e| events.borrow_mut().push(e),
            Arc::new(AtomicBool::new(false)),
            fake,
            &NoWait,
        )
        .unwrap()
    };
    let link = |host: &str| format!("https://{host}/documents/{ID}/w/{ID}");
    let result = run(&[link("acme.onshape.com")], &mut fake);
    assert_eq!((result.failed, result.skipped), (0, 1));
    assert_eq!(fake.navigations, ["https://acme.onshape.com/"]);
    assert!(!fake.requests.is_empty());
    assert!(fake
        .requests
        .iter()
        .all(|(origin, _)| origin == "https://acme.onshape.com"));
    assert!(events
        .borrow()
        .iter()
        .any(|e| matches!(e, Event::Step { text }
        if text == "Sign in to acme.onshape.com in the browser window.")));
    let result = run(
        &[
            link("acme.onshape.com"),
            link("cad.onshape.com"),
            link("acme.onshape.com"),
        ],
        &mut fake,
    );
    assert_eq!((result.failed, result.skipped), (0, 2));
    assert_eq!(
        &fake.navigations[1..],
        ["https://acme.onshape.com/", "https://cad.onshape.com/"]
    );
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| matches!(e, Event::SignInNeeded))
            .count(),
        3
    );
    let state = resume::load(Some(&state_path)).unwrap();
    assert_eq!(state.len(), 2);
    for host in ["acme.onshape.com", "cad.onshape.com"] {
        assert!(resume::saved_host(&state, host, ID, ID, "mid"));
    }
    std::fs::remove_dir_all(root).unwrap();
}

/// A company host whose sign-in goes through a single sign-on page on another site: the window
/// is away from Onshape (status 0) for a while, also in the middle of the export, and the export
/// waits for the person instead of giving up.
struct SingleSignOn {
    away: usize,
    calls: Vec<String>,
}
impl Transport for SingleSignOn {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.calls.push(path.into());
        // Off to the identity provider for the first probes, and once more when the export
        // first asks for the document (a session that ran out and was sent back to sign in).
        let away = self.away > 0
            || (path == format!("/documents/{ID}")
                && self.calls.iter().filter(|c| *c == path).count() == 1);
        if away {
            self.away = self.away.saturating_sub(1);
            return Ok(Response {
                status: 0,
                text: String::new(),
                retry_after: None,
            });
        }
        let text = if path == "/users/sessioninfo" {
            "{}".into()
        } else if path.ends_with("currentmicroversion") {
            json!({"microversion":"mid"}).to_string()
        } else if path.ends_with("/elements") {
            json!([{"id":ID,"name":"Assembly","elementType":"ASSEMBLY"}]).to_string()
        } else if path == format!("/documents/{ID}") {
            json!({"name":"Document"}).to_string()
        } else {
            panic!("unexpected request {path}");
        };
        Ok(Response {
            status: 200,
            text,
            retry_after: None,
        })
    }
}

#[test]
fn enterprise_single_sign_on_page_waits() {
    let root = std::env::temp_dir().join(format!("onshape-sso-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let output = root.join("saved.step");
    std::fs::write(&output, b"step").unwrap();
    let state_path = root.join("state.json");
    let state = vec![resume::HostedRecord {
        host: "acme.onshape.com".into(),
        record: resume::Record {
            document: ID.into(),
            element: ID.into(),
            microversion: "mid".into(),
            path: output,
            step_path: None,
        },
    }];
    resume::store(Some(&state_path), &state).unwrap();
    let mut opts = Options::new(root.join("profile"), root.clone());
    opts.state_file = Some(state_path);
    let mut sso = SingleSignOn {
        away: 3,
        calls: vec![],
    };
    let events = RefCell::new(Vec::new());
    let result = export_with_transport(
        &[format!("https://acme.onshape.com/documents/{ID}/w/{ID}")],
        &opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        &mut sso,
        &NoWait,
    )
    .unwrap();
    assert_eq!((result.failed, result.skipped), (0, 1));
    assert!(
        sso.calls
            .iter()
            .filter(|c| *c == "/users/sessioninfo")
            .count()
            >= 4
    );
    assert!(events
        .borrow()
        .iter()
        .any(|e| matches!(e, Event::Step { text }
        if text == "Sign in to acme.onshape.com in the browser window.")));
    std::fs::remove_dir_all(root).unwrap();
}

struct NetworkDrop(usize);
impl Transport for NetworkDrop {
    fn call(
        &mut self,
        _: &str,
        _: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.0 += 1;
        if self.0 < 3 {
            return Err("page script failed: TypeError: Failed to fetch".into());
        }
        Ok(Response {
            status: 200,
            text: "ready".into(),
            retry_after: None,
        })
    }
}

#[test]
fn short_network_drop_retries_and_announces_wait() {
    let mut transport = NetworkDrop(0);
    let events = RefCell::new(Vec::new());
    let emit = |e| events.borrow_mut().push(e);
    let mut f = Fetcher::new(
        &mut transport,
        &NoWait,
        &emit,
        Arc::new(AtomicBool::new(false)),
        Duration::ZERO,
    );
    assert_eq!(f.text("GET", "/documents", "", None).unwrap(), "ready");
    assert!(events
        .borrow()
        .iter()
        .any(|e| matches!(e, Event::Step { text } if text.contains("Retrying"))));
}

#[test]
fn retry_after_is_bounded_even_for_past_and_huge_values() {
    let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    for header in [
        "0",
        "18446744073709551615",
        "Wed, 01 Jan 2020 00:00:00 GMT",
        "Wed, 99 Jan 2020 00:00:00 GMT",
        "Wed, 01 Jan 9223372036854775807 00:00:00 GMT",
    ] {
        let delay = fetch::retry_after(Some(header), 0, now);
        assert!(
            (Duration::from_secs(1)..=Duration::from_secs(3600)).contains(&delay),
            "{header}: {delay:?}"
        );
    }
}

#[test]
fn stop_during_request_discards_success() {
    struct Stop(Arc<AtomicBool>);
    impl Transport for Stop {
        fn call(
            &mut self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<Value>,
            _: bool,
        ) -> Result<Response, String> {
            self.0.store(true, Ordering::Relaxed);
            Ok(Response {
                status: 200,
                text: "partial".into(),
                retry_after: None,
            })
        }
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let mut transport = Stop(cancel.clone());
    let mut f = Fetcher::new(&mut transport, &NoWait, &|_| {}, cancel, Duration::ZERO);
    assert_eq!(
        f.text("GET", "/documents", "", None).unwrap_err(),
        "Export stopped."
    );
}

fn controlled_tab(reply: Value) -> browser::Tab {
    controlled_tab_delayed(reply, Duration::ZERO)
}

fn controlled_tab_delayed(reply: Value, delay: Duration) -> browser::Tab {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut http, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            http.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        let body = json!([{"type":"page", "url":"about:blank", "webSocketDebuggerUrl":format!("ws://127.0.0.1:{port}/tab")}]).to_string();
        write!(
            http,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
        drop(http);
        let (socket, _) = listener.accept().unwrap();
        let mut ws = tungstenite::accept(socket).unwrap();
        let request = ws.read().unwrap();
        let request: Value = serde_json::from_str(request.to_text().unwrap()).unwrap();
        let mut reply = reply;
        reply["id"] = request["id"].clone();
        std::thread::sleep(delay);
        let _ = ws.send(tungstenite::Message::text(reply.to_string()));
    });
    browser::Tab::onshape(port).unwrap()
}

#[test]
fn crashed_target_reports_crash_instead_of_sign_in() {
    let mut tab = controlled_tab(json!({"error":{"code":-32000,"message":"Target crashed"}}));
    let error = tab.call("GET", "/documents", "", None, false).unwrap_err();
    assert!(error.contains("crashed"), "{error}");
}

#[test]
fn oversized_browser_result_reports_size_limit() {
    let mut tab = controlled_tab(
        json!({"error":{"code":-32000,"message":"Object reference chain is too long"}}),
    );
    let error = tab.call("GET", "/download", "", None, true).unwrap_err();
    assert!(error.contains("too large"), "{error}");
}

#[test]
fn stopped_browser_request_returns_promptly() {
    let mut tab = controlled_tab_delayed(
        json!({"result":{"result":{"value":{"status":200,"text":"ready"}}}}),
        Duration::from_secs(2),
    );
    let cancel = Arc::new(AtomicBool::new(false));
    tab.set_cancel(cancel.clone());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        cancel.store(true, Ordering::Relaxed);
    });
    let started = std::time::Instant::now();
    assert_eq!(
        tab.call("GET", "/documents", "", None, false).unwrap_err(),
        "Export stopped."
    );
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn exhausted_server_retries_report_service_failure() {
    struct Unavailable;
    impl Transport for Unavailable {
        fn call(
            &mut self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<Value>,
            _: bool,
        ) -> Result<Response, String> {
            Ok(Response {
                status: 503,
                text: String::new(),
                retry_after: None,
            })
        }
    }
    let mut transport = Unavailable;
    let mut f = Fetcher::new(
        &mut transport,
        &NoWait,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        Duration::ZERO,
    );
    let error = f.text("GET", "/users/sessioninfo", "", None).unwrap_err();
    assert!(error.contains("Onshape is unavailable"), "{error}");
    assert_eq!(f.requests, 3);
}

#[test]
fn crash_event_reports_crash() {
    let mut tab = controlled_tab(json!({"method":"Inspector.targetCrashed"}));
    let error = tab.call("GET", "/documents", "", None, false).unwrap_err();
    assert!(error.contains("crashed"), "{error}");
}

#[test]
fn detached_tab_reports_tab_closed() {
    let mut tab =
        controlled_tab(json!({"method":"Inspector.detached", "params":{"reason":"target_closed"}}));
    let error = tab.call("GET", "/documents", "", None, false).unwrap_err();
    assert!(error.contains("tab was closed"), "{error}");
}

#[test]
fn binary_stream_many_chunks_failure_and_stop() {
    for failure in [None, Some(17), Some(31)] {
        let mut calls = 0;
        let mut released = false;
        let mut output = Vec::new();
        let result = browser::read_download(
            "test",
            &mut |_, cleanup| {
                if cleanup {
                    released = true;
                    return Ok(Value::Null);
                }
                calls += 1;
                if failure == Some(calls) {
                    return Err(if calls == 31 {
                        "Export stopped."
                    } else {
                        "stream failed"
                    }
                    .into());
                }
                Ok(json!({"done":calls == 101,"base64": if calls == 101 { "" } else { "AID/" }}))
            },
            &mut output,
        );
        if failure.is_some() {
            assert!(result.is_err());
            assert!(released);
        } else {
            assert!(result.is_ok());
            assert_eq!(calls, 101);
            assert_eq!(output, [0, 128, 255].repeat(100));
        }
    }
}

#[test]
fn browser_download_writes_chunks_and_releases_on_failure_or_stop() {
    use std::io::{Read, Write};
    for mode in 0..3 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut http, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                http.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let body = json!([{"type":"page","url":"about:blank","webSocketDebuggerUrl":format!("ws://127.0.0.1:{port}/tab")}]).to_string();
            write!(
                http,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
            drop(http);
            let (socket, _) = listener.accept().unwrap();
            let mut ws = tungstenite::accept(socket).unwrap();
            for index in 0..=101 {
                let message = ws.read().unwrap();
                let request: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
                let expression = request["params"]["expression"].as_str().unwrap();
                if expression.starts_with("(() =>") {
                    tx.send(index).unwrap();
                    return;
                }
                let value = if index == 0 {
                    json!({"status":200,"stream":"download"})
                } else {
                    json!({"done":index == 101,"base64":if index == 101 {""} else {"AID/"}})
                };
                let reply = if mode == 1 && index == 19 {
                    json!({"id":request["id"],"result":{"exceptionDetails":{"exception":{"description":"stream failed"}}}})
                } else {
                    json!({"id":request["id"],"result":{"result":{"value":value}}})
                };
                ws.send(tungstenite::Message::text(reply.to_string()))
                    .unwrap();
            }
        });
        struct Sink {
            bytes: Vec<u8>,
            cancel: Arc<AtomicBool>,
            stop: bool,
        }
        impl Write for Sink {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.bytes.extend_from_slice(bytes);
                if self.stop {
                    self.cancel.store(true, Ordering::Relaxed);
                }
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let mut tab = browser::Tab::onshape(port).unwrap();
        tab.set_cancel(cancel.clone());
        let mut sink = Sink {
            bytes: vec![],
            cancel,
            stop: mode == 2,
        };
        let result = tab.download_origin("https://cad.onshape.com", "/download", &mut sink);
        match mode {
            0 => {
                assert!(result.unwrap().text.is_empty());
                assert_eq!(sink.bytes, [0, 128, 255].repeat(100));
            }
            1 => {
                assert!(result.unwrap_err().contains("stream failed"));
                assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), 20);
                assert_eq!(sink.bytes.len(), 18 * 3);
            }
            _ => {
                assert_eq!(result.unwrap_err(), "Export stopped.");
                assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), 2);
                assert_eq!(sink.bytes.len(), 3);
            }
        }
        server.join().unwrap();
    }
}

#[test]
fn saves_use_chunk_only_transport_and_clean_up_failures() {
    struct Chunks {
        cancel: Arc<AtomicBool>,
        mode: u8,
        downloads: usize,
    }
    impl Transport for Chunks {
        fn call(
            &mut self,
            _: &str,
            path: &str,
            _: &str,
            _: Option<Value>,
            binary: bool,
        ) -> Result<Response, String> {
            assert!(!binary, "binary bodies must use the writer API");
            let value = if path.ends_with("/translations") || path.ends_with("/export/step") {
                json!({"requestState":"DONE","resultExternalDataIds":["data"]})
            } else if path.ends_with("/features") {
                json!({"features":[{"featureType":"extrude","featureId":"feature"}]})
            } else if path.ends_with("currentmicroversion") {
                json!({"microversion":"mid"})
            } else {
                json!({})
            };
            Ok(Response {
                status: 200,
                text: value.to_string(),
                retry_after: None,
            })
        }
        fn download_origin(
            &mut self,
            _: &str,
            _: &str,
            output: &mut dyn std::io::Write,
        ) -> Result<Response, String> {
            self.downloads += 1;
            for i in 0..100 {
                output.write_all(b"STEP chunk\n").unwrap();
                if i == 17 {
                    if self.mode == 1 {
                        return Err("stream failed".into());
                    }
                    if self.mode == 2 {
                        self.cancel.store(true, Ordering::Relaxed);
                        return Err("Export stopped.".into());
                    }
                }
            }
            Ok(Response {
                status: 200,
                text: String::new(),
                retry_after: None,
            })
        }
    }
    for assembly in [true, false] {
        for mode in 0..3 {
            let root = std::env::temp_dir().join(format!(
                "onshape-chunks-{}-{assembly}-{mode}",
                std::process::id()
            ));
            std::fs::create_dir_all(&root).unwrap();
            let opts = Options::new(root.join("profile"), root.clone());
            let cancel = Arc::new(AtomicBool::new(false));
            let mut transport = Chunks {
                cancel: cancel.clone(),
                mode,
                downloads: 0,
            };
            let mut f = Fetcher::new(&mut transport, &NoWait, &|_| {}, cancel, Duration::ZERO);
            let link =
                parse_link(&format!("https://cad.onshape.com/documents/{ID}/w/{ID}")).unwrap();
            let tab = json!({"id":ID,"name":"Shape"});
            let result = if assembly {
                assembly::save(&mut f, &link, "Document", &tab, &opts)
            } else {
                bundle::save(&mut f, &link, "mid", "Document", &tab, &opts).map(|r| {
                    assert_eq!(r.3, std::fs::metadata(&r.0).unwrap().len());
                    r.0
                })
            };
            if mode == 0 {
                let path = result.unwrap();
                let step = if assembly {
                    path.clone()
                } else {
                    path.with_extension("step")
                };
                assert_eq!(std::fs::read(step).unwrap(), b"STEP chunk\n".repeat(100));
                if !assembly {
                    let bytes = std::fs::read(path).unwrap();
                    assert_eq!(
                        bundle::stored_member(&bytes, &format!("partstudios/{ID}/export.step"))
                            .unwrap()
                            .unwrap(),
                        b"STEP chunk\n".repeat(100)
                    );
                }
            } else {
                assert!(result.is_err());
                assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
            }
            assert_eq!(transport.downloads, 1);
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}

#[test]
fn base64_chunks_validate_padding_and_bounds() {
    for (encoded, expected) in [
        ("", vec![]),
        ("Zg==", b"f".to_vec()),
        ("Zm8=", b"fo".to_vec()),
        ("Zm9v", b"foo".to_vec()),
        ("AP+A", vec![0, 255, 128]),
    ] {
        let mut bytes = Vec::new();
        browser::read_download(
            "test",
            &mut |_, _| Ok(json!({"done":true,"base64":encoded})),
            &mut bytes,
        )
        .unwrap();
        assert_eq!(bytes, expected);
    }
    for encoded in [
        "Zg", "Zg===", "Zg==AAAA", "Z===", "Zg=", "Zm9=", "Zh==", "Zm 8=", "Zm8_", "é==",
    ] {
        let mut released = false;
        let mut bytes = Vec::new();
        let result = browser::read_download(
            "test",
            &mut |_, cleanup| {
                if cleanup {
                    released = true;
                }
                Ok(json!({"done":true,"base64":encoded}))
            },
            &mut bytes,
        );
        assert!(result.is_err(), "{encoded}");
        assert!(bytes.is_empty());
        assert!(released);
    }
    let encoded = "AAAA".repeat(349526);
    assert!(browser::read_download(
        "test",
        &mut |_, _| Ok(json!({"done":true,"base64":encoded})),
        &mut Vec::new()
    )
    .is_err());
}

#[test]
#[ignore = "requires LIFEBOAT_TEST_BROWSER"]
fn real_browser_stream() {
    use std::io::{Read, Write};
    use std::process::{Child, Command, Stdio};
    use std::time::Instant;
    const SIZE: usize = 40 * 1024 * 1024;
    fn fill(bytes: &mut [u8], offset: usize) {
        for (i, byte) in bytes.iter_mut().enumerate() {
            let mut x = (offset + i) as u32;
            x = x.wrapping_add(0x9e3779b9);
            x = (x ^ (x >> 16)).wrapping_mul(0x85ebca6b);
            x = (x ^ (x >> 13)).wrapping_mul(0xc2b2ae35);
            *byte = (x ^ (x >> 16)) as u8;
        }
    }
    struct Resources {
        child: Option<Child>,
        root: PathBuf,
        stop: Arc<AtomicBool>,
        server: Option<thread::JoinHandle<()>>,
    }
    impl Drop for Resources {
        fn drop(&mut self) {
            if let Some(child) = &mut self.child {
                let _ = child.kill();
                let _ = child.wait();
            }
            self.stop.store(true, Ordering::Relaxed);
            if let Some(server) = self.server.take() {
                let _ = server.join();
            }
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let stop = Arc::new(AtomicBool::new(false));
    let root = std::env::temp_dir().join(format!("onshape-real-stream-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let mut resources = Resources {
        child: None,
        root: root.clone(),
        stop: stop.clone(),
        server: None,
    };
    resources.server = Some(thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut socket, _)) => {
                    thread::spawn(move || {
                        socket
                            .set_read_timeout(Some(Duration::from_secs(5)))
                            .unwrap();
                        let mut request = Vec::new();
                        while !request.ends_with(b"\r\n\r\n") {
                            let mut byte = [0];
                            if socket.read_exact(&mut byte).is_err() {
                                return;
                            }
                            request.push(byte[0]);
                            if request.len() > 16384 {
                                return;
                            }
                        }
                        let request = String::from_utf8_lossy(&request);
                        if request.starts_with("GET /api/v10/big ") {
                            if write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {SIZE}\r\nConnection: close\r\n\r\n").is_err() { return; }
                            let mut buffer = [0; 65536];
                            for offset in (0..SIZE).step_by(buffer.len()) {
                                fill(&mut buffer, offset);
                                if socket.write_all(&buffer).is_err() {
                                    return;
                                }
                            }
                        } else {
                            let (kind, body) = if request.starts_with("GET /api/v10/json ") {
                                ("application/json", "{\"ready\":true}")
                            } else {
                                ("text/html", "<!doctype html><title>Stream test</title>")
                            };
                            let _ = write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
                        }
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10))
                }
                Err(e) => panic!("{e}"),
            }
        }
    }));
    resources.child = Some(
        Command::new(std::env::var_os("LIFEBOAT_TEST_BROWSER").expect("set LIFEBOAT_TEST_BROWSER"))
            .arg("--headless=new")
            .arg("--no-sandbox")
            .arg("--remote-debugging-port=0")
            .arg("--remote-allow-origins=http://127.0.0.1")
            .arg(format!(
                "--user-data-dir={}",
                root.join("profile").display()
            ))
            .arg("--no-first-run")
            .arg("about:blank")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let started = Instant::now();
    let port = loop {
        if let Ok(text) = std::fs::read_to_string(root.join("profile/DevToolsActivePort")) {
            if let Some(port) = text.lines().next().and_then(|s| s.parse::<u16>().ok()) {
                break port;
            }
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "browser did not start"
        );
        thread::sleep(Duration::from_millis(50));
    };
    let mut tab = browser::Tab::onshape(port).unwrap();
    let mut crash_control = browser::Tab::onshape(port).unwrap();
    tab.goto(&format!("{origin}/")).unwrap();
    let json = tab
        .call_origin(&origin, "GET", "/json", "", None, false)
        .unwrap();
    assert_eq!(json.status, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&json.text).unwrap(),
        json!({"ready":true})
    );
    tab.test_eval("globalThis.__getReader = ReadableStream.prototype.getReader; ReadableStream.prototype.getReader = function(...args) { globalThis.__testStream = this; return __getReader.apply(this, args); }").unwrap();
    let path = root.join("download.bin");
    let mut file = std::fs::File::create(&path).unwrap();
    let started = Instant::now();
    let response = tab.download_origin(&origin, "/big", &mut file).unwrap();
    let elapsed = started.elapsed();
    assert_eq!(response.status, 200);
    assert!(response.text.is_empty());
    drop(file);
    let mut file = std::fs::File::open(&path).unwrap();
    let mut actual = [0; 65536];
    let mut expected = [0; 65536];
    for offset in (0..SIZE).step_by(actual.len()) {
        file.read_exact(&mut actual).unwrap();
        fill(&mut expected, offset);
        assert_eq!(actual, expected, "offset {offset}");
    }
    assert_eq!(file.read(&mut actual).unwrap(), 0);
    assert_eq!(tab.test_eval("__lifeboatDownloads.size").unwrap(), json!(0));
    assert_eq!(tab.test_eval("__testStream.locked").unwrap(), json!(false));
    eprintln!(
        "40 MiB download: {elapsed:.3?} ({:.1} MiB/s)",
        40.0 / elapsed.as_secs_f64()
    );
    struct Trigger<'a> {
        action: &'a mut dyn FnMut(),
        bytes: usize,
    }
    impl Write for Trigger<'_> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.bytes == 0 {
                (self.action)();
            }
            self.bytes += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let cancel = Arc::new(AtomicBool::new(false));
    tab.set_cancel(cancel.clone());
    let mut stop_action = || cancel.store(true, Ordering::Relaxed);
    let mut sink = Trigger {
        action: &mut stop_action,
        bytes: 0,
    };
    let started = Instant::now();
    assert_eq!(
        tab.download_origin(&origin, "/big", &mut sink).unwrap_err(),
        "Export stopped."
    );
    assert!(sink.bytes > 0 && sink.bytes < SIZE);
    assert!(started.elapsed() < Duration::from_secs(5));
    eprintln!("Stop after first chunk: {:.3?}", started.elapsed());
    cancel.store(false, Ordering::Relaxed);
    assert_eq!(tab.test_eval("__lifeboatDownloads.size").unwrap(), json!(0));
    assert_eq!(tab.test_eval("__testStream.locked").unwrap(), json!(false));
    let mut crash_action = || crash_control.test_crash().unwrap();
    let mut sink = Trigger {
        action: &mut crash_action,
        bytes: 0,
    };
    let started = Instant::now();
    let error = tab.download_origin(&origin, "/big", &mut sink).unwrap_err();
    assert!(sink.bytes > 0 && sink.bytes < SIZE);
    assert!(error.contains("crashed"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(30));
    eprintln!(
        "Crash after first chunk: {:.3?}: {error}",
        started.elapsed()
    );
}
