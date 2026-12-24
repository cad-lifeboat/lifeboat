//! Sequences that stop an export nobody watches, found in a review.
use super::*;
use std::cell::Cell;
use std::io::{Read, Write};

/// A kept browser whose window was closed: on a Mac it goes on running without one. The next
/// export, and the one that starts again after the app went down, must open a window.
#[test]
fn a_running_browser_without_a_window_gets_one() {
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in server.incoming() {
            let Ok(mut stream) = stream else { break };
            // A request can arrive in pieces.
            let (mut bytes, mut piece) = (Vec::new(), [0; 4096]);
            while !bytes.ends_with(b"\r\n\r\n") {
                match stream.read(&mut piece) {
                    Ok(n) if n > 0 => bytes.extend_from_slice(&piece[..n]),
                    _ => break,
                }
            }
            let text = String::from_utf8_lossy(&bytes);
            let line = text.lines().next().unwrap_or_default().to_owned();
            let body = if line.contains("/json/version") {
                format!(r#"{{"webSocketDebuggerUrl":"ws://127.0.0.1:{port}/devtools/browser/x"}}"#)
            } else if line.contains("/json/list") {
                "[]".into()
            } else {
                "{}".into()
            };
            log.lock().unwrap().push(line);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let root = test_support::tmp_dir("no-window");
    std::fs::write(
        root.join("DevToolsActivePort"),
        format!("{port}\n/devtools/browser/x\n"),
    )
    .unwrap();
    let mut opts = Options::new(root.clone(), root.join("out"));
    opts.keep_browser_open = true;
    // The fake browser has no page to connect to, so only what was asked of it counts.
    let _ = browser::Session::open(&opts);
    let seen = seen.lock().unwrap();
    assert!(
        seen.iter().any(|line| line.starts_with("PUT /json/new")),
        "no window was asked for: {seen:?}"
    );
}

/// An export paused before the app went down is paused again at once when it starts. The window
/// shows the Resume button only on the page of a running export, which needs an overview.
#[test]
fn a_paused_export_shows_its_page() {
    struct Time(Cell<Duration>, Arc<AtomicBool>);
    impl Clock for Time {
        fn now(&self) -> SystemTime {
            UNIX_EPOCH + self.0.get()
        }
        fn sleep(&self, d: Duration) {
            self.0.set(self.0.get() + d);
            if self.0.get() >= Duration::from_secs(60) {
                self.1.store(true, Ordering::Relaxed);
            }
        }
    }
    struct Nothing;
    impl Transport for Nothing {
        fn call(
            &mut self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<Value>,
            _: bool,
        ) -> Result<Response, String> {
            panic!("a paused export asks nothing")
        }
    }
    let root = test_support::tmp_dir("paused-page");
    let mut opts = Options::new(root.join("profile"), root.join("out"));
    opts.pause = Some(Arc::new(AtomicBool::new(true)));
    let cancel = Arc::new(AtomicBool::new(false));
    let clock = Time(Cell::default(), cancel.clone());
    let shown = Cell::new(false);
    let events = |event: Event| {
        if matches!(event, Event::Overview(_)) && !cancel.load(Ordering::Relaxed) {
            shown.set(true);
        }
    };
    let link =
        "https://cad.onshape.com/documents/0123456789abcdef01234567/w/0123456789abcdef01234567";
    let _ = export_with_transport(
        &[link.to_owned()],
        &opts,
        &events,
        cancel.clone(),
        &mut Nothing,
        &clock,
    );
    assert!(shown.get(), "no overview while the export was paused");
}

/// Onshape refuses one kind of request to an account that stays signed in. The person is asked to
/// sign in once, not for every item.
#[test]
fn a_kind_that_is_refused_for_good_asks_to_sign_in_only_once() {
    struct Refusing;
    impl Transport for Refusing {
        fn call(
            &mut self,
            _: &str,
            path: &str,
            _: &str,
            _: Option<Value>,
            _: bool,
        ) -> Result<Response, String> {
            let session = path == "/users/sessioninfo";
            Ok(Response {
                status: if session { 200 } else { 403 },
                text: if session {
                    r#"{"name":"Test"}"#.into()
                } else {
                    String::new()
                },
                retry_after: None,
                remaining: None,
            })
        }
    }
    let mut transport = Refusing;
    let clock = super::waiting_tests::TestClock::new();
    let asked = Cell::new(0);
    let events = |event: Event| {
        if matches!(event, Event::SignInNeeded) {
            asked.set(asked.get() + 1);
        }
    };
    let mut f = Fetcher::new(
        &mut transport,
        &clock,
        &events,
        Arc::new(AtomicBool::new(false)),
        Duration::ZERO,
    );
    for n in 0..5 {
        let path = format!("/metadata/d/{n}/m/m/e/e/p");
        let e = f.text("GET", &path, "", None).unwrap_err();
        assert!(e.contains("refused access"), "{e}");
    }
    assert_eq!(asked.get(), 1);
}
