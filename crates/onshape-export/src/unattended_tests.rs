//! Five days of one export, with a simulated Onshape that counts requests like the real one did in
//! a test on 2026-12-22, and with what happens to a computer that is left alone.
use super::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

const DOCUMENTS: usize = 40;
const TABS: usize = 20;
const HOUR: u64 = 3600;

/// Wall time goes on while the computer sleeps, the running time does not.
struct World {
    seconds: Cell<Duration>,
    asleep: Cell<Duration>,
    stop: Arc<AtomicBool>,
}
impl World {
    fn hours(&self) -> f64 {
        self.now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64() / HOUR as f64
    }
}
impl Clock for World {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH + self.seconds.get() + self.asleep.get()
    }
    fn monotonic(&self) -> Duration {
        self.seconds.get()
    }
    fn sleep(&self, d: Duration) {
        self.seconds.set(self.seconds.get() + d);
        // The lid is closed at hour 20, for 8 hours.
        if self.asleep.get().is_zero() && self.hours() >= 20.0 {
            self.asleep.set(Duration::from_secs(8 * HOUR));
        }
    }
}

struct Onshape<'a> {
    world: &'a World,
    /// Per kind of request: start of its period, and requests in it.
    used: HashMap<&'static str, (f64, u64)>,
    refused: usize,
    refused_before_restart: usize,
    requests: usize,
    signed_out: Option<f64>,
    asked_while_signed_out: usize,
    crashed: bool,
    crashes: usize,
    restarted_app: bool,
}
impl Onshape<'_> {
    /// The limit and its period in hours. The long period is not known; 12 hours is an assumption.
    fn limit(path: &str) -> (&'static str, u64, f64) {
        let minute = 1.0 / 60.0;
        for (kind, limit, period) in [
            ("/export/step", 10, minute),
            ("/translations/", 240, minute),
            ("/currentmicroversion", 400, minute),
            ("/featurescript", 100, 12.0),
            ("/features", 100, 12.0),
            ("/bodydetails", 500, 12.0),
            ("/sketches", 500, 12.0),
        ] {
            if path.contains(kind) {
                return (kind, limit, period);
            }
        }
        ("other", 3000, minute)
    }
}
impl Transport for Onshape<'_> {
    fn alive(&mut self) -> bool {
        !self.crashed
    }
    fn restart(&mut self) -> Result<(), String> {
        self.crashed = false;
        Ok(())
    }
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let hour = self.world.hours();
        let answer = |status, text: String, remaining| {
            Ok(Response {
                status,
                text,
                retry_after: None,
                remaining,
            })
        };
        if (34.0..37.0).contains(&hour) {
            return Err("Failed to fetch".into());
        }
        if hour >= 50.0 && self.crashes == 0 {
            (self.crashed, self.crashes) = (true, 1);
        }
        if self.crashed {
            return Err(fetch::WINDOW_CLOSED.into());
        }
        // The app is closed at hour 90, in the middle of its work.
        if hour >= 90.0 && !self.restarted_app {
            self.restarted_app = true;
            self.world.stop.store(true, Ordering::Relaxed);
        }
        self.requests += 1;
        // Onshape ends the sign-in at hour 70; the person signs in again 5 hours later.
        if hour >= 70.0 && *self.signed_out.get_or_insert(hour) + 5.0 > hour {
            self.asked_while_signed_out += 1;
            return if path.ends_with("sessioninfo") {
                answer(204, String::new(), None)
            } else {
                answer(401, String::new(), None)
            };
        }
        let (kind, limit, period) = Self::limit(path);
        let (start, used) = self.used.entry(kind).or_insert((hour, 0));
        if hour - *start >= period {
            (*start, *used) = (hour, 0);
        }
        *used += 1;
        if *used > limit {
            self.refused += 1;
            self.refused_before_restart += usize::from(!self.restarted_app);
            return answer(429, "Too many requests".into(), Some(0));
        }
        let left = Some(limit - *used);
        let text = if path.ends_with("/export/step") {
            json!({"requestState":"DONE", "resultExternalDataIds":["step"]}).to_string()
        } else if path.contains("/externaldata/") {
            "ISO-10303-21;\nEND-ISO-10303-21;".into()
        } else if path.ends_with("currentmicroversion") {
            json!({"microversion":"mid"}).to_string()
        } else if path.ends_with("elements") {
            let tabs: Vec<_> = (0..TABS)
                .map(|n| json!({"id": format!("{n:024x}"), "name": format!("Part {n}"), "elementType": "PARTSTUDIO"}))
                .collect();
            json!(tabs).to_string()
        } else if path.ends_with("features") {
            json!({"features":[]}).to_string()
        } else {
            "{}".into()
        };
        answer(200, text, left)
    }
}

#[test]
fn five_days_without_anybody() {
    five_days(false);
}

#[test]
fn five_days_without_anybody_with_shapes_first() {
    five_days(true);
}

fn five_days(shapes_first: bool) {
    let out = tests::dir();
    let world = World {
        seconds: Cell::default(),
        asleep: Cell::default(),
        stop: Arc::new(AtomicBool::new(false)),
    };
    let mut onshape = Onshape {
        world: &world,
        used: HashMap::new(),
        refused: 0,
        refused_before_restart: 0,
        requests: 0,
        signed_out: None,
        asked_while_signed_out: 0,
        crashed: false,
        crashes: 0,
        restarted_app: false,
    };
    let links: Vec<_> = (0..DOCUMENTS)
        .map(|n| format!("https://cad.onshape.com/documents/{n:024x}/w/{n:024x}"))
        .collect();
    let mut options = Options::new(out.join("profile"), out.join("saved"));
    options.state_file = Some(out.join("saved/state.json"));
    options.wait_for_allowance = true;
    options.shapes_first = shapes_first;
    options.keep_browser_open = true; // As the window does.
    let sign_ins = Cell::new(0);
    let errors = RefCell::new(Vec::new());
    let saved = RefCell::new(Vec::new());
    let views = RefCell::new(Vec::new());
    let events = |event: Event| match event {
        Event::SignInNeeded => sign_ins.set(sign_ins.get() + 1),
        Event::Error { plain } => errors.borrow_mut().push(plain),
        Event::Saved { path } => saved.borrow_mut().push(path),
        Event::Overview(view) => views.borrow_mut().push((world.hours(), *view)),
        _ => {}
    };
    let mut runs = Vec::new();
    // The app is opened again as often as it was closed, nothing else is done by hand.
    loop {
        let summary = export_with_transport(
            &links,
            &options,
            &events,
            world.stop.clone(),
            &mut onshape,
            &world,
        )
        .unwrap();
        let stopped = summary.stopped;
        assert!(summary.halted.is_none(), "{:?}", summary.halted);
        assert_eq!(summary.failed, 0);
        runs.push(summary);
        if !stopped {
            break;
        }
        world.stop.store(false, Ordering::Relaxed);
    }
    let hours = world.hours();
    println!(
        "{hours:.0} hours, {} requests, {} refused, {} sign-ins, {} runs",
        onshape.requests,
        onshape.refused,
        sign_ins.get(),
        runs.len()
    );
    // Everything is saved, and nothing twice.
    let total = DOCUMENTS * TABS;
    assert_eq!(runs.iter().map(|r| r.saved).sum::<usize>(), total);
    let saved = saved.into_inner();
    let bundles: Vec<_> = saved
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "onshape-bundle"))
        .collect();
    assert_eq!(bundles.len(), total);
    assert_eq!(bundles.iter().collect::<HashSet<_>>().len(), total);
    assert!(saved.iter().all(|path| path.is_file()));
    assert_eq!(*errors.borrow(), Vec::<String>::new());
    // It happened: all of it, and one sign-in was asked for.
    assert_eq!((runs.len(), onshape.crashes, sign_ins.get()), (2, 1, 1));
    assert!(!world.asleep.get().is_zero());
    assert!((96.0..144.0).contains(&hours), "{hours}");
    // Onshape never had to refuse, also after the restart, and a sign-in that takes hours is not
    // asked for all the time.
    assert_eq!((onshape.refused_before_restart, onshape.refused), (0, 0));
    assert!(onshape.asked_while_signed_out < 800);
    // The window told what was going on, and what it told about the time was right.
    let views = views.into_inner();
    let state_at = |hour: f64| {
        views
            .iter()
            .rev()
            .find(|(h, _)| *h <= hour)
            .unwrap()
            .1
            .state
    };
    assert_eq!((state_at(35.0), state_at(72.0)), ("waiting", "sign_in"));
    let last = &views.last().unwrap().1;
    assert_eq!(
        (last.state, last.saved + last.skipped),
        ("finished", DOCUMENTS)
    );
    let known: Vec<_> = views
        .iter()
        .filter(|(h, v)| *h < 70.0 && v.eta.is_some_and(|eta| shapes_first || !eta.rough))
        .collect();
    let (hour, view) = known[known.len() / 2];
    let eta = view.eta.unwrap();
    println!("at hour {hour:.0}: {eta:?}, really {:.0}", hours - hour);
    assert!(eta.mostly_waiting);
    assert!(eta.low_hours * 0.7 <= hours - hour && hours - hour <= eta.high_hours * 1.3);
    std::fs::remove_dir_all(out).unwrap();
}
