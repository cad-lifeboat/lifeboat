//! What the window is told while an export runs: a long list of documents, a slow file, an answer
//! that never comes, a lost network, and a hold by another program. With `LIFEBOAT_RECORD` set to a
//! file, the events are kept there with their times, to play them in the window.
use super::*;
use std::cell::{Cell, RefCell};

const PAGES: usize = 11;
const STEP_CHUNKS: usize = 14;

struct Time {
    at: Cell<Duration>,
    stop: Arc<AtomicBool>,
}
impl Clock for Time {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH + self.at.get()
    }
    fn sleep(&self, d: Duration) {
        self.at.set(self.at.get() + d);
    }
}

struct Onshape<'a> {
    time: &'a Time,
    hold: PathBuf,
    /// Feature lists asked for, STEP jobs begun, and polls of the current one.
    features: usize,
    steps: usize,
    polls: usize,
}
impl Transport for Onshape<'_> {
    fn download_origin(
        &mut self,
        _: &str,
        _: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        let mut send = |bytes: &[u8]| {
            self.time.sleep(Duration::from_millis(1500));
            output.write_all(bytes).unwrap();
        };
        send(b"ISO-10303-21;\n");
        for _ in 0..STEP_CHUNKS {
            send(&[b'\n'; 300_000]);
        }
        send(b"END-ISO-10303-21;");
        Ok(Response {
            status: 200,
            text: String::new(),
            retry_after: None,
            remaining: None,
        })
    }
    fn call(
        &mut self,
        _: &str,
        path: &str,
        query: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.time.sleep(Duration::from_millis(700));
        let text = if path.ends_with("sessioninfo") {
            json!({"id": "me", "name": "Me"})
        } else if path == "/documents" {
            self.time.sleep(Duration::from_secs(2));
            let page = query
                .rsplit_once("page=")
                .map_or(0, |(_, n)| n.parse::<usize>().unwrap());
            let items: Vec<_> = (0..20)
                .map(|n| {
                    let n = page * 20 + n + 1;
                    json!({"id": format!("{n:024x}"), "name": format!("Gearbox {n}"),
                        "defaultWorkspace": {"id": format!("{n:024x}")}})
                })
                .collect();
            let next = (page + 1 < PAGES)
                .then(|| format!("https://cad.onshape.com/api/documents?page={}", page + 1));
            json!({"items": items, "next": next})
        } else if path.ends_with("currentmicroversion") {
            json!({"microversion": "mid"})
        } else if path.ends_with("/elements") {
            json!((1..=6)
                .map(
                    |n| json!({"id": format!("{n:024x}"), "name": format!("Part {n}"),
                    "elementType": "PARTSTUDIO"})
                )
                .collect::<Vec<_>>())
        } else if path.ends_with("/features") {
            self.features += 1;
            match self.features {
                // The second Part Studio: nothing comes for two minutes, then the page gives up.
                2 => {
                    self.time
                        .sleep(Duration::from_millis(fetch::SILENCE_MS - 700));
                    return Err("page script failed: Error: Onshape stopped sending data for 2 minutes. Check your connection and retry this item.".into());
                }
                // The third: no network, twice.
                4 | 5 => return Err("page script failed: TypeError: Failed to fetch".into()),
                // Before the fourth one, another program holds the export for 30 seconds.
                7 => {
                    let until = overview::millis(self.time.now()) + 30_000;
                    std::fs::write(
                        &self.hold,
                        json!({"reason": "Paused by a test on this computer", "until": until})
                            .to_string(),
                    )
                    .unwrap();
                }
                _ => {}
            }
            json!({"features": []})
        } else if path.ends_with("/export/step") {
            (self.steps, self.polls) = (self.steps + 1, 0);
            if self.steps == 5 {
                self.time.stop.store(true, Ordering::Relaxed);
            }
            json!({"requestState": "ACTIVE", "id": "job"})
        } else if path.starts_with("/translations/") {
            self.polls += 1;
            if self.steps == 1 && self.polls < 15 {
                json!({"requestState": "ACTIVE", "id": "job"})
            } else {
                json!({"requestState": "DONE", "resultExternalDataIds": ["step"]})
            }
        } else {
            json!({})
        };
        Ok(Response {
            status: 200,
            text: text.to_string(),
            retry_after: None,
            remaining: None,
        })
    }
}

#[test]
fn the_window_always_knows_what_is_done_right_now() {
    let out = tests::dir();
    let stop = Arc::new(AtomicBool::new(false));
    let time = Time {
        at: Cell::new(Duration::from_secs(1_798_000_000)),
        stop: stop.clone(),
    };
    let mut onshape = Onshape {
        time: &time,
        hold: out.join("hold.json"),
        features: 0,
        steps: 0,
        polls: 0,
    };
    let mut options = Options::new(out.join("profile"), out.join("saved"));
    options.state_file = Some(out.join("saved/state.json"));
    options.wait_for_allowance = true;
    options.hold_file = Some(onshape.hold.clone());
    let seen = RefCell::new(Vec::new());
    let events = |event: Event| {
        seen.borrow_mut()
            .push((overview::millis(time.now()), event));
    };
    export_all_with_transport(&options, &events, stop, &mut onshape, &time, &|_| true).unwrap();
    let seen = seen.into_inner();
    let start = seen[0].0;
    if let Some(file) = std::env::var_os("LIFEBOAT_RECORD") {
        let lines: Vec<_> = seen
            .iter()
            .map(|(at, event)| json!({"at": at - start, "event": event}))
            .collect();
        std::fs::write(file, json!({"start": start, "events": lines}).to_string()).unwrap();
    }
    let nows: Vec<_> = seen
        .iter()
        .filter_map(|(at, event)| match event {
            Event::Now(now) => Some((*at, now)),
            _ => None,
        })
        .collect();
    // The list grows on the page as it is read.
    let found: Vec<_> = nows.iter().filter_map(|(_, now)| now.found).collect();
    assert!(found.contains(&20) && found.contains(&(PAGES * 20)));
    let listing: Vec<_> = nows.iter().filter(|(_, now)| now.doing == "list").collect();
    assert!(listing
        .iter()
        .all(|(_, now)| now.since == listing[0].1.since));
    // Making one file is one piece of work over all its polls.
    let making: Vec<_> = nows
        .iter()
        .filter(|(_, now)| now.doing == "make_step")
        .take(15)
        .collect();
    assert!(making.iter().all(|(_, now)| now.since == making[0].1.since));
    assert!(making[14].0 - making[14].1.since > 15_000);
    // A slow file is told once a second or so, and it only grows.
    let loading: Vec<_> = nows
        .iter()
        .filter(|(_, now)| now.doing == "load_step" && !now.answered)
        .take(STEP_CHUNKS)
        .collect();
    assert!(loading.windows(2).all(|w| w[0].1.bytes < w[1].1.bytes));
    assert!(loading.windows(2).all(|w| w[1].0 - w[0].0 <= 3_000));
    // Without an answer, the window knows since when, and when the next try is.
    let (at, silent) = nows
        .iter()
        .zip(nows.iter().skip(1))
        .find(|((_, now), (_, next))| now.gives_up.is_some() && next.retry_at.is_some())
        .unwrap()
        .0;
    assert_eq!((silent.heard, silent.attempt), (*at, 1));
    assert_eq!(silent.gives_up, Some(at + fetch::SILENCE_MS));
    let again: Vec<_> = nows
        .iter()
        .filter(|(at, now)| now.retry_at.is_some_and(|next| next > *at))
        .map(|(_, now)| (now.doing, now.attempt, now.attempts))
        .collect();
    assert_eq!(
        again,
        [("geometry", 1, 4), ("geometry", 1, 4), ("geometry", 2, 4)]
    );
    let views: Vec<_> = seen
        .iter()
        .filter_map(|(at, event)| match event {
            Event::Overview(view) => Some((*at, view)),
            _ => None,
        })
        .collect();
    // The hold shows its reason and its end, and is over by itself.
    let held: Vec<_> = views
        .iter()
        .filter_map(|(at, view)| view.wait.as_ref().map(|wait| (*at, wait)))
        .collect();
    assert_eq!(held.len(), 1, "{held:?}");
    assert_eq!(held[0].1.kind, "held");
    assert_eq!(
        held[0].1.reason.as_deref(),
        Some("Paused by a test on this computer")
    );
    assert!(held[0].1.until.is_some() && held[0].1.since == held[0].0);
    let last = &views.last().unwrap().1;
    assert_eq!(last.last_saved.as_ref().unwrap().name, "Part 4");
    let mut what: Vec<_> = last
        .history
        .iter()
        .map(|line| (line.what.as_str(), line.name.as_deref()))
        .collect();
    what.reverse();
    assert_eq!(
        what,
        [
            ("saved", Some("Part 1")),
            ("tried_again", Some("Part 2")),
            ("saved", Some("Part 2")),
            ("tried_again", Some("Part 3")),
            ("saved", Some("Part 3")),
            ("waited", None),
            ("saved", Some("Part 4")),
        ]
    );
    std::fs::remove_dir_all(out).unwrap();
}

/// A progress file that arrives in small pieces, rather than fitting into one disk deadline.
struct ProgressPieces {
    left: usize,
    delay: Duration,
    /// Hold the final read until the test releases it, to model a disk that went silent.
    silence: Option<std::sync::mpsc::Receiver<()>>,
}
impl std::io::Read for ProgressPieces {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            if let Some(release) = self.silence.take() {
                let _ = release.recv();
            }
            return Ok(0);
        }
        std::thread::sleep(self.delay);
        self.left -= 1;
        bytes[0] = b'x';
        Ok(1)
    }
}

#[test]
fn progress_that_keeps_arriving_outlives_one_disk_deadline() {
    use std::time::Instant;
    let dir = crate::test_support::tmp_dir("progress-pieces");
    let helper = helper::Helper::of(&dir);
    // Start the worker before measuring a short deadline.
    assert_eq!(
        helper.ask(Duration::from_secs(5), &|| false, || ()),
        Some(())
    );
    let active = Arc::new(Mutex::new(None));
    let reading = active.clone();
    let began = Instant::now();
    let limit = Duration::from_millis(500);
    let found = helper.ask_active(limit, &|| false, &|| *active.lock().unwrap(), move || {
        let mut reader = ProgressPieces {
            left: 24,
            delay: Duration::from_millis(50),
            silence: None,
        };
        disk::read_progress(&mut reader, &|| {
            *reading.lock().unwrap() = Some(Instant::now());
        })
        .unwrap()
    });
    assert_eq!(found, Some(vec![b'x'; 24]));
    assert!(began.elapsed() > limit * 2);
    assert!(!helper.stuck());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_progress_read_that_is_silent_or_stops_delivering_times_out() {
    use std::time::Instant;
    for pieces in [0, 3] {
        let dir = crate::test_support::tmp_dir("progress-silent");
        let helper = helper::Helper::of(&dir);
        assert_eq!(
            helper.ask(Duration::from_secs(5), &|| false, || ()),
            Some(())
        );
        let active = Arc::new(Mutex::new(None));
        let reading = active.clone();
        let (release, silence) = std::sync::mpsc::channel();
        let began = Instant::now();
        let limit = Duration::from_millis(500);
        let found = helper.ask_active(limit, &|| false, &|| *active.lock().unwrap(), move || {
            let mut reader = ProgressPieces {
                left: pieces,
                delay: Duration::from_millis(50),
                silence: Some(silence),
            };
            disk::read_progress(&mut reader, &|| {
                *reading.lock().unwrap() = Some(Instant::now());
            })
            .unwrap()
        });
        assert_eq!(found, None);
        assert!(began.elapsed() >= limit);
        if let Some(last) = *active.lock().unwrap() {
            assert!(last.elapsed() >= limit);
        }
        assert!(helper.stuck());
        drop(release);
        // Let the abandoned read finish before cleaning up, including on Windows.
        assert_eq!(
            helper.ask_again(Duration::from_secs(60), &|| false, || 7),
            Some(7)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn arriving_progress_does_not_extend_the_deadline_after_stop() {
    use std::time::Instant;
    let dir = crate::test_support::tmp_dir("progress-stop");
    let helper = helper::Helper::of(&dir);
    assert_eq!(
        helper.ask(Duration::from_secs(5), &|| false, || ()),
        Some(())
    );
    let active = Arc::new(Mutex::new(None));
    let reading = active.clone();
    let began = Instant::now();
    let found = helper.ask_active(
        Duration::from_secs(1),
        &|| began.elapsed() >= Duration::from_millis(200),
        &|| *active.lock().unwrap(),
        move || {
            let mut reader = ProgressPieces {
                left: 60,
                delay: Duration::from_millis(50),
                silence: None,
            };
            disk::read_progress(&mut reader, &|| {
                *reading.lock().unwrap() = Some(Instant::now());
            })
            .unwrap()
        },
    );
    assert_eq!(found, None);
    assert!(began.elapsed() < Duration::from_secs(3));
    assert_eq!(
        helper.ask_again(Duration::from_secs(60), &|| false, || 7),
        Some(7)
    );
    std::fs::remove_dir_all(dir).unwrap();
}
