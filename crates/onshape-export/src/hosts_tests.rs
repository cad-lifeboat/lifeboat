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
