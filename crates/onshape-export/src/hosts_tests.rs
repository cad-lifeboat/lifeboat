use super::*;
use std::cell::RefCell;

// Accepted sockets can inherit the listener's nonblocking mode on some systems.
// Body writes must wait for the browser to consume the response.
fn browser_server_socket(socket: &std::net::TcpStream) {
    socket.set_nonblocking(false).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
}

fn finish_browser_response(socket: &mut std::net::TcpStream) {
    // Send FIN after the complete body, then let the peer close its side before drop.
    // Interrupted downloads may already have closed the connection.
    let _ = socket.shutdown(std::net::Shutdown::Write);
    let _ = std::io::copy(socket, &mut std::io::sink());
}

#[test]
fn browser_server_completes_body_before_eof() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let client = thread::spawn(move || {
        let mut socket = std::net::TcpStream::connect(address).unwrap();
        // Hold the reader back so a nonblocking writer cannot send the whole body.
        thread::sleep(Duration::from_millis(100));
        let mut received = Vec::new();
        socket.read_to_end(&mut received).unwrap();
        assert_eq!(received.len(), 40 * 1024 * 1024);
        assert!(received.iter().all(|byte| *byte == 123));
    });
    let (mut socket, _) = listener.accept().unwrap();
    // Reproduce inherited nonblocking mode on every platform.
    socket.set_nonblocking(true).unwrap();
    browser_server_socket(&socket);
    let block = [123; 65536];
    for _ in 0..640 {
        socket.write_all(&block).unwrap();
    }
    finish_browser_response(&mut socket);
    client.join().unwrap();
}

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
            remaining: None,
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
    let root = super::tests::dir();
    std::fs::create_dir_all(&root).unwrap();
    let output = root.join("saved.step");
    std::fs::write(&output, b"ISO-10303-21;END-ISO-10303-21;").unwrap();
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
            uploaded: false,
            workspace: None,
            tab: None,
            end_mark: None,
            end_checked: false,
            finish_checked: false,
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
                remaining: None,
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
            remaining: None,
        })
    }
}

#[test]
fn enterprise_single_sign_on_page_waits() {
    let root = super::tests::dir();
    std::fs::create_dir_all(&root).unwrap();
    let output = root.join("saved.step");
    std::fs::write(&output, b"ISO-10303-21;END-ISO-10303-21;").unwrap();
    let state_path = root.join("state.json");
    let state = vec![resume::HostedRecord {
        host: "acme.onshape.com".into(),
        record: resume::Record {
            document: ID.into(),
            element: ID.into(),
            microversion: "mid".into(),
            path: output,
            step_path: None,
            uploaded: false,
            workspace: None,
            tab: None,
            end_mark: None,
            end_checked: false,
            finish_checked: false,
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
            remaining: None,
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
        .any(|e| matches!(e, Event::Step { text } if text.contains("Trying again in 2 s"))));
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
                remaining: None,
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
    controlled_tab_on_request(reply, || {})
}

fn controlled_tab_on_request(
    reply: Value,
    on_request: impl FnOnce() + Send + 'static,
) -> browser::Tab {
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
        on_request();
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
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    let (release, held) = std::sync::mpsc::channel();
    let mut tab = controlled_tab_on_request(
        json!({"result":{"result":{"value":{"status":200,"text":"ready"}}}}),
        move || {
            // Stop only after the request arrives, and withhold its response until it returns.
            stop.store(true, Ordering::Relaxed);
            // This is a deadlock watchdog, not an assertion about runner speed.
            let _ = held.recv_timeout(Duration::from_secs(30));
        },
    );
    tab.set_cancel(cancel);
    let result = tab.call("GET", "/documents", "", None, false);
    release.send(()).unwrap();
    assert_eq!(result.unwrap_err(), "Export stopped.");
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
                remaining: None,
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
fn detached_tab_without_window_reports_window_closed() {
    let mut tab =
        controlled_tab(json!({"method":"Inspector.detached", "params":{"reason":"target_closed"}}));
    let error = tab.call("GET", "/documents", "", None, false).unwrap_err();
    assert!(error.contains("window was closed"), "{error}");
}

#[test]
fn profile_process_match_requires_complete_path() {
    assert_eq!(
        browser::main_pid_in(
            "123 /browser --user-data-dir=/tmp/profile-other",
            Path::new("/tmp/profile")
        ),
        None
    );
}

#[test]
fn detached_tab_with_live_window_is_reopened() {
    use std::io::{Read, Write};
    for binary in [false, true] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for index in 0..5 {
                let (mut socket, _) = listener.accept().unwrap();
                if index == 1 || index == 4 {
                    let mut ws = tungstenite::accept(socket).unwrap();
                    let request = ws.read().unwrap();
                    let request: Value = serde_json::from_str(request.to_text().unwrap()).unwrap();
                    let reply = if index == 1 {
                        json!({"method":"Inspector.detached"})
                    } else {
                        assert_eq!(request["method"], "Page.navigate");
                        json!({"id":request["id"], "result":{}})
                    };
                    ws.send(tungstenite::Message::text(reply.to_string()))
                        .unwrap();
                    if index == 4 {
                        // Navigation returns without waiting for every page resource.
                        // The next command must retry the interrupted fetch, not poll readyState.
                        {
                            let request = ws.read().unwrap();
                            let request: Value =
                                serde_json::from_str(request.to_text().unwrap()).unwrap();
                            assert_eq!(request["method"], "Runtime.evaluate");
                            let expression = request["params"]["expression"].as_str().unwrap();
                            assert!(expression.contains("fetch(path"));
                            assert!(!expression.contains("document.readyState"));
                            let value = if binary {
                                json!({"status":200,"stream":"download"})
                            } else {
                                json!({"status":200,"text":"ready"})
                            };
                            ws.send(tungstenite::Message::text(
                                json!({"id":request["id"],"result":{"result":{"value":value}}})
                                    .to_string(),
                            ))
                            .unwrap();
                            if binary {
                                for done in [false, true] {
                                    let request = ws.read().unwrap();
                                    let request: Value =
                                        serde_json::from_str(request.to_text().unwrap()).unwrap();
                                    ws.send(tungstenite::Message::text(json!({"id":request["id"],"result":{"result":{"value":{"done":done,"base64":if done {""} else {"cmVhZHk="}}}}}).to_string())).unwrap();
                                }
                            }
                        }
                    }
                    continue;
                }
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    socket.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                let target = json!({"type":"page","url":"about:blank","webSocketDebuggerUrl":format!("ws://127.0.0.1:{port}/tab")});
                let body = if index == 0 {
                    json!([target])
                } else if index == 2 {
                    json!([{"type":"page","url":"https://example.org"}])
                } else {
                    target
                }
                .to_string();
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
            }
        });
        let mut tab = browser::Tab::onshape(port).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        tab.set_cancel(cancel.clone());
        if binary {
            let mut bytes = Vec::new();
            assert_eq!(
                tab.download_origin("https://cad.onshape.com", "/documents", &mut bytes)
                    .unwrap()
                    .status,
                200
            );
            assert_eq!(bytes, b"ready");
        } else {
            assert_eq!(
                tab.call("GET", "/documents", "", None, false).unwrap().text,
                "ready"
            );
        }
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            tab.call("GET", "/documents", "", None, false).unwrap_err(),
            "Export stopped."
        );
    }
}

#[test]
fn a_closed_browser_is_noticed_without_a_request() {
    let mut tab =
        controlled_tab(json!({"result":{"result":{"value":{"status":200,"text":"ready"}}}}));
    tab.call("GET", "/documents", "", None, false).unwrap();
    // The test server closes its port after this answer.
    let started = std::time::Instant::now();
    while tab.window_open() {
        assert!(started.elapsed() < Duration::from_secs(30));
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn closed_window_reports_window_closed() {
    let mut tab = controlled_tab(json!({"method":"Inspector.detached"}));
    let error = tab.call("GET", "/documents", "", None, false).unwrap_err();
    assert!(error.contains("window was closed"), "{error}");
}

/// Build with buildq cargo test -p onshape-export --no-run, copy the test binary
/// back, then run it locally with TMPDIR=/tmp and LIFEBOAT_TEST_BROWSER set:
/// <test-binary> browser_profile_reuse_and_origin_guard --ignored --nocapture
#[test]
#[ignore = "requires LIFEBOAT_TEST_BROWSER"]
fn browser_profile_reuse_and_origin_guard() {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::time::Instant;
    struct BrowserProcess(std::process::Child, PathBuf);
    impl Drop for BrowserProcess {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }
    let root = super::tests::dir();
    std::fs::create_dir_all(&root).unwrap();
    let profile = root.join("profile");
    let child =
        Command::new(std::env::var_os("LIFEBOAT_TEST_BROWSER").expect("set LIFEBOAT_TEST_BROWSER"))
            .args([
                "--headless=new",
                "--no-sandbox",
                "--remote-debugging-port=0",
                "--remote-allow-origins=http://127.0.0.1",
                "--no-first-run",
            ])
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("about:blank")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
    let mut process = BrowserProcess(child, root.clone());
    let started = Instant::now();
    let port: u16 = loop {
        if let Ok(text) = std::fs::read_to_string(profile.join("DevToolsActivePort")) {
            if let Some(port) = text.lines().next().and_then(|s| s.parse().ok()) {
                break port;
            }
        }
        assert!(
            process.0.try_wait().unwrap().is_none(),
            "browser exited before publishing DevToolsActivePort"
        );
        // Cold browser startup on Windows CI can exceed 20 seconds. This bound
        // only prevents a hung startup; profile reuse is checked below by the
        // unchanged port file, not by startup speed.
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "browser did not publish DevToolsActivePort within 120 seconds"
        );
        thread::sleep(Duration::from_millis(50));
    };
    let port_file = std::fs::read_to_string(profile.join("DevToolsActivePort")).unwrap();
    let first = browser::launch(&profile, true).unwrap();
    let second = browser::launch(&profile, true).unwrap();
    assert_eq!(
        port_file,
        std::fs::read_to_string(profile.join("DevToolsActivePort")).unwrap()
    );
    let mut tab = second.tab().unwrap();
    assert_eq!(
        tab.call("GET", "/users/sessioninfo", "", None, false)
            .unwrap()
            .status,
        0
    );
    let mut control = browser::Tab::onshape(port).unwrap();
    let target = tab.test_command("Target.getTargetInfo", json!({})).unwrap()["targetInfo"]
        ["targetId"]
        .clone();
    control
        .test_command("Target.createTarget", json!({"url":"data:text/html,keep"}))
        .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let interrupted = Arc::new(AtomicBool::new(false));
    let signal = interrupted.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let server_stop = stop.clone();
    let (closed, wait_for_close) = std::sync::mpsc::channel();
    const SIZE: usize = 2 * 1024 * 1024;
    let server = thread::spawn(move || {
        let mut downloads = 0;
        while !server_stop.load(Ordering::Relaxed) {
            let (mut socket, _) = match listener.accept() {
                Ok(s) => s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(e) => panic!("{e}"),
            };
            browser_server_socket(&socket);
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                if socket.read_exact(&mut byte).is_err() {
                    break;
                }
                request.push(byte[0]);
            }
            if request.starts_with(b"GET /api/v10/file ") {
                downloads += 1;
                let _ = write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {SIZE}\r\nConnection: close\r\n\r\n"
                );
                let bytes: Vec<u8> = (0..SIZE).map(|i| (i % 251) as u8).collect();
                if downloads == 1 {
                    socket.write_all(&bytes[..65536]).unwrap();
                    signal.store(true, Ordering::Relaxed);
                    // Keep the first response incomplete until the target is closed.
                    // This timeout only prevents a broken test from hanging.
                    wait_for_close
                        .recv_timeout(Duration::from_secs(30))
                        .unwrap();
                } else {
                    let _ = socket.write_all(&bytes);
                }
            } else {
                let _ = write!(socket, "HTTP/1.1 200 OK\r\nContent-Length: 15\r\nConnection: close\r\n\r\n<title></title>");
            }
            finish_browser_response(&mut socket);
        }
        downloads
    });
    tab.goto(&origin).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    tab.set_cancel(cancel.clone());
    let closer = thread::spawn(move || {
        let started = Instant::now();
        while !interrupted.load(Ordering::Relaxed) {
            assert!(started.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(10));
        }
        control
            .test_command("Target.closeTarget", json!({"targetId":target}))
            .unwrap();
        closed.send(()).unwrap();
    });
    let destination = root.join("download.bin");
    let mut pending = PendingFile::new(&destination).unwrap();
    let started = Instant::now();
    let result = tab.download_origin(&origin, "/file", pending.file());
    closer.join().unwrap();
    stop.store(true, Ordering::Relaxed);
    let downloads = server.join().unwrap();
    let response = result.unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(downloads, 2);
    pending.commit(&destination).unwrap();
    let bytes = std::fs::read(&destination).unwrap();
    assert_eq!(bytes.len(), SIZE);
    assert!(bytes.iter().enumerate().all(|(i, b)| *b == (i % 251) as u8));
    eprintln!(
        "Tab closed during download, restarted from byte zero: {:.3?}",
        started.elapsed()
    );
    cancel.store(true, Ordering::Relaxed);
    assert_eq!(
        tab.call("GET", "/file", "", None, false).unwrap_err(),
        "Export stopped."
    );
    cancel.store(false, Ordering::Relaxed);
    let _ = tab.test_command("Browser.close", json!({}));
    process.0.wait().unwrap();
    let error = tab.call("GET", "/file", "", None, false).unwrap_err();
    assert!(error.contains("window was closed"), "{error}");
    eprintln!("Profile reused; cancel preserved; closed window: {error}");
    drop(second);
    drop(first);
}

#[test]
fn live_profile_control_port_is_reused() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let profile = super::tests::dir();
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(
        profile.join("DevToolsActivePort"),
        format!("{port}\n/devtools/browser/test\n"),
    )
    .unwrap();
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        let body =
            json!({"webSocketDebuggerUrl": format!("ws://127.0.0.1:{port}/devtools/browser/test")})
                .to_string();
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
    });
    let result = browser::launch(&profile, true);
    let _ = std::fs::remove_dir_all(profile);
    assert!(result.is_ok(), "{}", result.err().unwrap());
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
        let cancel = Arc::new(AtomicBool::new(false));
        let server_cancel = cancel.clone();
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
                if mode == 2 && index == 1 {
                    server_cancel.store(true, Ordering::Relaxed);
                }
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
        impl crate::Sink for Sink {
            fn restart(&mut self) -> std::io::Result<()> {
                self.bytes.clear();
                Ok(())
            }
        }
        let mut tab = browser::Tab::onshape(port).unwrap();
        tab.set_cancel(cancel.clone());
        let mut sink = Sink {
            bytes: vec![],
            cancel,
            stop: false,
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
                assert_eq!(sink.bytes, [0, 128, 255].repeat(18));
            }
            _ => {
                assert_eq!(result.unwrap_err(), "Export stopped.");
                assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), 2);
                assert!(sink.bytes.len() <= 3);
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
                remaining: None,
            })
        }
        fn download_origin(
            &mut self,
            _: &str,
            _: &str,
            output: &mut dyn crate::Sink,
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
                remaining: None,
            })
        }
    }
    for assembly in [true, false] {
        for mode in 0..3 {
            let root = super::tests::dir();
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
                assembly::save(&mut f, &link, "mid", "Document", None, &tab, &opts)
                    .map(Option::unwrap)
            } else {
                bundle::save(&mut f, &link, "mid", "Document", None, &tab, &opts).map(|r| {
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
    let root = super::tests::dir();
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
                        browser_server_socket(&socket);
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
                        finish_browser_response(&mut socket);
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
    tab.test_eval("globalThis.__reads = 0; const read = ReadableStreamDefaultReader.prototype.read; ReadableStreamDefaultReader.prototype.read = async function(...args) { const result = await read.apply(this,args); if (!result.done) __reads++; await new Promise(resolve => setTimeout(resolve,50)); return result; }").unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    tab.set_cancel(cancel.clone());
    let stop_flag = cancel.clone();
    let stop_thread = thread::spawn(move || {
        let started = Instant::now();
        while crash_control
            .test_eval("__reads")
            .unwrap()
            .as_u64()
            .unwrap_or(0)
            < 2
        {
            assert!(started.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(10));
        }
        stop_flag.store(true, Ordering::Relaxed);
        crash_control
    });
    let started = Instant::now();
    let mut sink = Vec::new();
    assert_eq!(
        tab.download_origin(&origin, "/big", &mut sink).unwrap_err(),
        "Export stopped."
    );
    let mut crash_control = stop_thread.join().unwrap();
    assert!(!sink.is_empty() && sink.len() < SIZE);
    assert!(started.elapsed() < Duration::from_secs(5));
    eprintln!("Stop during chunk reads: {:.3?}", started.elapsed());
    cancel.store(false, Ordering::Relaxed);
    assert_eq!(tab.test_eval("__lifeboatDownloads.size").unwrap(), json!(0));
    assert_eq!(tab.test_eval("__testStream.locked").unwrap(), json!(false));
    tab.test_eval("__reads = 0").unwrap();
    let crash_thread = thread::spawn(move || {
        let started = Instant::now();
        while crash_control
            .test_eval("__reads")
            .unwrap()
            .as_u64()
            .unwrap_or(0)
            < 2
        {
            assert!(started.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(10));
        }
        crash_control.test_crash().unwrap();
    });
    let started = Instant::now();
    let error = tab.download_origin(&origin, "/big", &mut sink).unwrap_err();
    crash_thread.join().unwrap();
    assert!(!sink.is_empty() && sink.len() < SIZE);
    assert!(error.contains("crashed"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(30));
    eprintln!(
        "Crash during chunk reads: {:.3?}: {error}",
        started.elapsed()
    );
}

#[test]
fn download_sinks_restart_without_a_partial_prefix_or_tail() {
    use std::io::{Read, Write};
    let mut bytes = b"long partial attempt".to_vec();
    bytes.restart().unwrap();
    bytes.write_all(b"new").unwrap();
    assert_eq!(bytes, b"new");

    let root = super::tests::dir();
    std::fs::create_dir_all(&root).unwrap();
    let destination = root.join("download.bin");
    let mut pending = PendingFile::new(&destination).unwrap();
    pending.file().write_all(b"long partial attempt").unwrap();
    pending.file().restart().unwrap();
    assert_eq!(pending.file().metadata().unwrap().len(), 0);
    pending.file().write_all(b"new").unwrap();
    pending.commit(&destination).unwrap();
    let mut actual = Vec::new();
    std::fs::File::open(&destination)
        .unwrap()
        .read_to_end(&mut actual)
        .unwrap();
    assert_eq!(actual, b"new");
    std::fs::remove_dir_all(root).unwrap();
}

// Wall time can change independently of elapsed time during an export.
struct PacingClock {
    elapsed: std::cell::Cell<Duration>,
    wall: std::cell::Cell<Duration>,
    stop: Arc<AtomicBool>,
    stop_on_sleep: bool,
}
impl Clock for PacingClock {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH + self.wall.get()
    }
    fn monotonic(&self) -> Duration {
        self.elapsed.get()
    }
    fn sleep(&self, d: Duration) {
        self.elapsed.set(self.elapsed.get() + d);
        if self.stop_on_sleep {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}
struct PacedTransport<'a> {
    clock: &'a PacingClock,
    starts: Vec<Duration>,
    statuses: std::collections::VecDeque<u16>,
}
impl Transport for PacedTransport<'_> {
    fn download_origin(
        &mut self,
        _: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        let response = self.call("GET", path, "", None, true)?;
        for _ in 0..100 {
            output.write_all(b"chunk").unwrap();
            self.clock.sleep(Duration::from_millis(1));
        }
        Ok(response)
    }
    fn call(
        &mut self,
        _: &str,
        _: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.starts.push(self.clock.elapsed.get());
        let status = self.statuses.pop_front().unwrap_or(200);
        if status == 599 {
            return Err("NetworkError".into());
        }
        Ok(Response {
            status,
            text: "{}".into(),
            retry_after: Some("1".into()),
            remaining: None,
        })
    }
}
#[test]
fn pacing_survives_wall_jumps_and_thousands_of_requests() {
    let stop = Arc::new(AtomicBool::new(false));
    let clock = PacingClock {
        elapsed: Default::default(),
        wall: Default::default(),
        stop: stop.clone(),
        stop_on_sleep: false,
    };
    let mut transport = PacedTransport {
        clock: &clock,
        starts: vec![],
        statuses: Default::default(),
    };
    let counts = RefCell::new(Vec::new());
    let events = |event| {
        if let Event::Request { count } = event {
            counts.borrow_mut().push(count);
        }
    };
    {
        let mut f = Fetcher::new(
            &mut transport,
            &clock,
            &events,
            stop,
            Duration::from_secs(2),
        );
        for i in 0..3000 {
            clock.wall.set(if i % 2 == 0 {
                Duration::ZERO
            } else {
                Duration::from_secs(1_000_000)
            });
            f.text("GET", "/documents", "", None).unwrap();
        }
    }
    assert!(transport
        .starts
        .windows(2)
        .all(|w| w[1] - w[0] >= Duration::from_secs(2)));
    assert_eq!(counts.borrow().len(), 3000);
}
#[test]
fn pacing_counts_retries_probes_and_resumes_after_rate_limits() {
    let stop = Arc::new(AtomicBool::new(false));
    let clock = PacingClock {
        elapsed: Default::default(),
        wall: Default::default(),
        stop: stop.clone(),
        stop_on_sleep: false,
    };
    let mut transport = PacedTransport {
        clock: &clock,
        starts: vec![],
        statuses: [599, 0, 200, 429, 200, 503, 200]
            .into_iter()
            .chain((0..2998).flat_map(|_| [429, 200]))
            .collect(),
    };
    {
        let mut f = Fetcher::new(
            &mut transport,
            &clock,
            &|_| {},
            stop,
            Duration::from_secs(2),
        );
        for _ in 0..3000 {
            f.text("GET", "/documents", "", None).unwrap();
        }
        assert_eq!(f.requests, 6003);
    }
    assert!(transport
        .starts
        .windows(2)
        .all(|w| w[1] - w[0] >= Duration::from_secs(2)));
}
#[test]
fn stop_interrupts_pacing_before_another_attempt() {
    let stop = Arc::new(AtomicBool::new(false));
    let clock = PacingClock {
        elapsed: Default::default(),
        wall: Default::default(),
        stop: stop.clone(),
        stop_on_sleep: true,
    };
    let mut transport = PacedTransport {
        clock: &clock,
        starts: vec![],
        statuses: Default::default(),
    };
    {
        let mut f = Fetcher::new(
            &mut transport,
            &clock,
            &|_| {},
            stop,
            Duration::from_secs(2),
        );
        f.text("GET", "/documents", "", None).unwrap();
        assert!(f
            .text("GET", "/documents", "", None)
            .unwrap_err()
            .contains("stopped"));
        assert_eq!(f.requests, 1);
    }
    assert!(clock.elapsed.get() <= Duration::from_millis(100));
}

#[test]
fn pacing_download_setup_failure_does_not_count_a_request() {
    let root = super::tests::dir();
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("download");
    std::fs::write(&path, b"partial").unwrap();
    let mut file = std::fs::File::open(&path).unwrap();
    let clock = NoWait;
    let mut transport = Fake {
        navigations: vec![],
        requests: vec![],
        probes: 0,
    };
    let counts = RefCell::new(Vec::new());
    let events = |event| {
        if let Event::Request { count } = event {
            counts.borrow_mut().push(count);
        }
    };
    {
        let mut f = Fetcher::new(
            &mut transport,
            &clock,
            &events,
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        assert!(f.download("/download", &mut file).is_err());
        assert_eq!(f.requests, 0);
    }
    assert!(counts.borrow().is_empty());
    assert!(transport.requests.is_empty());
    drop(file);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn pacing_chunk_reads_count_once_and_preserve_next_interval() {
    let root = super::tests::dir();
    std::fs::create_dir_all(&root).unwrap();
    let mut file = std::fs::File::create(root.join("download")).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let clock = PacingClock {
        elapsed: Default::default(),
        wall: Default::default(),
        stop: stop.clone(),
        stop_on_sleep: false,
    };
    let mut transport = PacedTransport {
        clock: &clock,
        starts: vec![],
        statuses: Default::default(),
    };
    {
        let mut f = Fetcher::new(
            &mut transport,
            &clock,
            &|_| {},
            stop,
            Duration::from_secs(2),
        );
        f.download("/download", &mut file).unwrap();
        assert_eq!(f.requests, 1);
        f.text("GET", "/documents", "", None).unwrap();
        assert_eq!(f.requests, 2);
    }
    assert_eq!(file.metadata().unwrap().len(), 500);
    assert_eq!(transport.starts, [Duration::ZERO, Duration::from_secs(2)]);
    drop(file);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn browser_discovery_covers_platform_locations() {
    let root = std::env::temp_dir().join("user space é");
    let env = |key: &str| match key {
        "HOME" | "LOCALAPPDATA" | "ProgramFiles" | "ProgramFiles(x86)" => {
            Some(root.clone().into_os_string())
        }
        "PATH" => Some(std::env::join_paths([root.join("bin")]).unwrap()),
        _ => None,
    };
    let linux = browser::browser_candidates("linux", &env);
    for path in [
        root.join("bin/chromium"),
        PathBuf::from("/snap/bin/chromium"),
        root.join(".local/share/flatpak/exports/bin/com.google.Chrome"),
        PathBuf::from("/var/lib/flatpak/exports/bin/com.microsoft.Edge"),
    ] {
        assert!(linux.contains(&path), "{path:?}");
    }
    let mac = browser::browser_candidates("macos", &env);
    assert!(mac.contains(&root.join("Applications/Google Chrome.app/Contents/MacOS/Google Chrome")));
    assert!(mac.contains(&PathBuf::from(
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"
    )));
    let windows = browser::browser_candidates("windows", &env);
    assert!(windows.contains(&root.join("Microsoft/Edge/Application/msedge.exe")));
    assert!(windows.contains(&root.join("Google/Chrome/Application/chrome.exe")));
}

#[cfg(unix)]
#[test]
fn browser_discovery_skips_unrunnable_files() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let root = std::env::temp_dir().join(format!("browser-discovery-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("browser");
    std::fs::write(&file, b"").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(!browser::runnable(&file));
    let broken = root.join("broken");
    symlink(root.join("missing"), &broken).unwrap();
    assert!(!browser::runnable(&broken));
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(browser::runnable(&file));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn browser_profile_arguments_preserve_spaces_and_unicode() {
    let profile = Path::new("profile space é");
    assert!(browser::browser_args(profile, false, None)
        .contains(&"--user-data-dir=profile space é".into()));
}

#[test]
fn browser_profile_rejects_unremovable_port_file() {
    let profile = std::env::temp_dir().join(format!("browser-port-file-{}", std::process::id()));
    std::fs::create_dir_all(profile.join("DevToolsActivePort")).unwrap();
    let error = browser::prepare_profile(&profile).unwrap_err();
    assert!(
        error.contains("Could not prepare the browser for sign-in"),
        "{error}"
    );
    std::fs::remove_dir_all(profile).unwrap();
}

#[cfg(unix)]
#[test]
fn browser_immediate_exit_and_control_port_deadline() {
    let profile = std::env::temp_dir().join(format!("browser-start-{}", std::process::id()));
    let error = browser::launch_executable(
        &profile,
        Path::new("/usr/bin/false"),
        true,
        Duration::from_secs(2),
    )
    .err()
    .expect("browser should exit");
    assert!(error.contains("closed before it was ready"), "{error}");
    use std::os::unix::fs::PermissionsExt;
    let script = profile.join("browser");
    std::fs::write(&script, "#!/bin/sh\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let error = browser::launch_executable(&profile, &script, true, Duration::from_millis(20))
        .err()
        .expect("deadline should expire");
    assert!(error.contains("within 2 minutes"), "{error}");
    std::fs::remove_dir_all(profile).unwrap();
}
