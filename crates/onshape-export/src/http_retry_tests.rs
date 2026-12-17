//! Loopback HTTP exercises the retry policy without a browser or an Onshape account.
//! The adapter streams bytes into the same sink interface used by the browser.
use super::*;
use std::cell::Cell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::rc::Rc;

#[derive(Default)]
struct TestClock {
    elapsed: Cell<Duration>,
    stop: Option<Arc<AtomicBool>>,
}
impl Clock for TestClock {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH + self.elapsed.get()
    }
    fn sleep(&self, duration: Duration) {
        self.elapsed.set(self.elapsed.get() + duration);
        if let Some(stop) = &self.stop {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

struct Http {
    address: SocketAddr,
    paths: Vec<String>,
    starts: Vec<Duration>,
    clock: Rc<TestClock>,
    destination: PathBuf,
}
impl Transport for Http {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let mut bytes = Vec::new();
        let mut response = self.download_origin("", path, &mut bytes)?;
        response.text = String::from_utf8(bytes).unwrap();
        Ok(response)
    }
    fn download_origin(
        &mut self,
        _: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        // Even after an interrupted attempt the final destination is untouched.
        assert_eq!(
            std::fs::read(&self.destination).unwrap(),
            b"previous export"
        );
        self.paths.push(path.into());
        self.starts.push(self.clock.elapsed.get());
        let mut stream = TcpStream::connect(self.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|_| "NetworkError: connection lost")?;
        let status = line
            .split_whitespace()
            .nth(1)
            .ok_or("NetworkError: connection lost")?
            .parse()
            .unwrap();
        let mut length = 0;
        let mut retry_after = None;
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            if let Some(value) = line.strip_prefix("Content-Length: ") {
                length = value.trim().parse::<usize>().unwrap();
            }
            if let Some(value) = line.strip_prefix("Retry-After: ") {
                retry_after = Some(value.trim().into());
            }
        }
        let mut text = Vec::new();
        for _ in 0..length {
            let mut byte = [0];
            reader
                .read_exact(&mut byte)
                .map_err(|_| "NetworkError: download interrupted")?;
            if status == 200 {
                output.write_all(&byte).unwrap();
            } else {
                text.push(byte[0]);
            }
        }
        Ok(Response {
            status,
            text: String::from_utf8(text).unwrap(),
            retry_after,
            remaining: None,
        })
    }
}

fn response(status: u16, retry: Option<&str>, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\n{}\r\n{body}",
        body.len(),
        retry
            .map(|v| format!("Retry-After: {v}\r\n"))
            .unwrap_or_default()
    )
}

fn run(replies: Vec<String>, expected: Result<&str, &str>, seconds: &[u64], paths: &[&str]) {
    run_with_stop(replies, expected, seconds, paths, false);
}

fn run_with_stop(
    replies: Vec<String>,
    expected: Result<&str, &str>,
    seconds: &[u64],
    paths: &[&str],
    stop_during_pause: bool,
) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        for reply in replies {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = BufReader::new(socket.try_clone().unwrap());
            loop {
                let mut line = String::new();
                request.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
            }
            #[cfg(target_os = "linux")]
            if reply == "reset mid-body" {
                use std::os::fd::AsRawFd;
                #[repr(C)]
                struct Linger {
                    enabled: i32,
                    seconds: i32,
                }
                extern "C" {
                    fn setsockopt(
                        fd: i32,
                        level: i32,
                        option: i32,
                        value: *const Linger,
                        length: u32,
                    ) -> i32;
                }
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npartial")
                    .unwrap();
                let linger = Linger {
                    enabled: 1,
                    seconds: 0,
                };
                // Linux SOL_SOCKET / SO_LINGER: close with RST rather than an orderly EOF.
                // The pointer and length describe a live C-layout linger value.
                assert_eq!(
                    unsafe {
                        setsockopt(
                            socket.as_raw_fd(),
                            1,
                            13,
                            &linger,
                            std::mem::size_of::<Linger>() as u32,
                        )
                    },
                    0
                );
                continue;
            }
            socket.write_all(reply.as_bytes()).unwrap();
        }
    });
    let root = test_support::tmp_dir("http-retries");
    let destination = root.join("export.step");
    std::fs::write(&destination, b"previous export").unwrap();
    let finished = root.join("finished.step");
    std::fs::write(&finished, b"finished export").unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let clock = Rc::new(TestClock {
        elapsed: Cell::new(Duration::ZERO),
        stop: stop_during_pause.then(|| cancel.clone()),
    });
    let mut http = Http {
        address,
        paths: vec![],
        starts: vec![],
        clock: clock.clone(),
        destination: destination.clone(),
    };
    let mut pending = PendingFile::new(&destination).unwrap();
    let sign_in_prompts = Cell::new(0);
    let events = |event| {
        if matches!(event, Event::SignInNeeded) {
            sign_in_prompts.set(sign_in_prompts.get() + 1);
        }
    };
    let mut fetch = Fetcher::new(&mut http, clock.as_ref(), &events, cancel, Duration::ZERO);
    // A successful request before the download establishes the mid-run credential case.
    fetch.text("GET", "/metadata", "", None).unwrap();
    let result = fetch.download("/file", pending.file());
    match expected {
        Ok(body) => {
            result.unwrap();
            pending.commit(&destination).unwrap();
            assert_eq!(std::fs::read(&destination).unwrap(), body.as_bytes());
        }
        Err(message) => {
            assert_eq!(result.unwrap_err(), message);
            drop(pending);
            assert_eq!(std::fs::read(&destination).unwrap(), b"previous export");
        }
    }
    assert_eq!(http.paths, paths);
    assert_eq!(
        http.starts,
        seconds
            .iter()
            .map(|s| Duration::from_secs(*s))
            .collect::<Vec<_>>()
    );
    assert_eq!(std::fs::read(&finished).unwrap(), b"finished export");
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 2);
    assert_eq!(
        sign_in_prompts.get(),
        usize::from(paths.contains(&"/users/sessioninfo"))
    );
    server.join().unwrap();
}

#[test]
fn http_retry_statuses_and_bounds() {
    for (status, header, delay) in [
        (429, Some("3"), 3),
        (429, None, 60),
        (500, None, 2),
        (503, None, 2),
    ] {
        run(
            vec![
                response(200, None, "metadata"),
                response(status, header, "busy"),
                response(200, None, "complete"),
            ],
            Ok("complete"),
            &[0, 0, delay],
            &["/metadata", "/file", "/file"],
        );
    }
    for (status, attempts, times, error) in [(
        503,
        3,
        vec![0, 0, 2, 6],
        "Onshape is unavailable after two retries. Try again later. (Onshape answered 503)",
    )] {
        let mut replies = vec![response(200, None, "metadata")];
        replies.extend((0..attempts).map(|_| response(status, None, "busy")));
        let mut paths = vec!["/metadata"];
        paths.extend(vec!["/file"; attempts]);
        run(replies, Err(error), &times, &paths);
    }
}

#[test]
fn http_interrupted_download_restarts_and_exhausts() {
    // A closed connection before the status and an EOF mid-body both enter network recovery.
    let mut failures = vec![
        String::new(),
        "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\npartial prefix and tail".into(),
    ];
    if cfg!(target_os = "linux") {
        failures.push("reset mid-body".into());
    }
    for broken in failures {
        run(
            vec![
                response(200, None, "metadata"),
                broken.clone(),
                response(200, None, "ok"),
            ],
            Ok("ok"),
            &[0, 0, 2],
            &["/metadata", "/file", "/file"],
        );
        run(
            vec![
                response(200, None, "metadata"),
                broken.clone(),
                broken.clone(),
                broken.clone(),
                broken,
            ],
            Err(
                "Could not reach Onshape after three retries. Check your connection and try again.",
            ),
            &[0, 0, 2, 6, 14],
            &["/metadata", "/file", "/file", "/file", "/file"],
        );
    }
}

#[test]
fn http_expired_credentials_mid_run() {
    for (status, expected) in [
        (200, Ok("renewed")),
        (
            401,
            Err("Onshape refused access to this document: the Onshape account you're signed in as has no access to it. Ask the owner to share it with that account, or sign in with one that has access."),
        ),
    ] {
        run(
            vec![
                response(200, None, "metadata"),
                response(401, None, "expired"),
                response(401, None, "expired"),
                response(200, None, "signed in"),
                response(status, None, "renewed"),
            ],
            expected,
            &[0, 0, 0, 5, 5],
            &[
                "/metadata",
                "/file",
                "/users/sessioninfo",
                "/users/sessioninfo",
                "/file",
            ],
        );
    }
}

#[test]
fn http_slowdown_dates_long_waits_and_bursts() {
    // Advance beyond the header date, then require a one-second minimum pause.
    run(
        vec![
            response(200, None, "metadata"),
            response(429, Some("3"), "busy"),
            response(429, Some("Thu, 01 Jan 1970 00:00:00 GMT"), "busy"),
            response(200, None, "complete"),
        ],
        Ok("complete"),
        &[0, 0, 3, 4],
        &["/metadata", "/file", "/file", "/file"],
    );
    run(
        vec![
            response(200, None, "metadata"),
            response(429, None, "busy"),
            response(429, None, "busy"),
            response(200, None, "complete"),
        ],
        Ok("complete"),
        &[0, 0, 60, 180],
        &["/metadata", "/file", "/file", "/file"],
    );
    run(
        vec![
            response(200, None, "metadata"),
            response(503, Some("30"), "busy"),
            response(502, None, "busy"),
            response(200, None, "complete"),
        ],
        Ok("complete"),
        &[0, 0, 30, 34],
        &["/metadata", "/file", "/file", "/file"],
    );
    // An hour is too long to hold the export: no wait and no further request.
    run(
        vec![
            response(200, None, "metadata"),
            response(503, Some("3600"), "busy"),
        ],
        Err("Onshape is unavailable. Try again later. (Onshape answered 503)"),
        &[0, 0],
        &["/metadata", "/file"],
    );
    run(vec![response(200, None, "metadata"),
        response(429, Some("83959"), "busy")],
        Err("LIMIT_REACHED: Onshape's request allowance for this account is used up until 1970-01-01T23:19:19Z. (Onshape answered 429)"),
        &[0, 0], &["/metadata", "/file"]);
}

#[test]
fn http_stop_during_retry_and_sign_in_pauses() {
    for reply in [
        response(429, Some("30"), "busy"),
        response(429, None, "busy"),
        response(503, Some("600"), "busy"),
        response(401, None, "expired"),
    ] {
        let signing_in = reply.starts_with("HTTP/1.1 401");
        let mut replies = vec![response(200, None, "metadata"), reply];
        let mut paths = vec!["/metadata", "/file"];
        let mut times = vec![0, 0];
        if signing_in {
            replies.push(response(401, None, "expired"));
            paths.push("/users/sessioninfo");
            times.push(0);
        }
        run_with_stop(replies, Err("Export stopped."), &times, &paths, true);
    }
}
