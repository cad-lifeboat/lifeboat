use super::*;
use saved_sign_in::{SignInTry, Tried};
#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub text: String,
    pub retry_after: Option<String>,
    pub remaining: Option<u64>,
}
/// A download destination that can discard an interrupted attempt.
pub trait Sink: std::io::Write {
    fn restart(&mut self) -> std::io::Result<()>;
}

impl Sink for std::fs::File {
    fn restart(&mut self) -> std::io::Result<()> {
        self.set_len(0)?;
        std::io::Seek::rewind(self)
    }
}

/// Tells the window what arrives, at most once a second.
struct Watched<'a> {
    file: &'a mut std::fs::File,
    now: overview::Now,
    events: &'a dyn Fn(Event),
    clock: &'a dyn Clock,
    told: Duration,
}
impl std::io::Write for Watched<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let n = self.file.write(bytes)?;
        self.now.bytes += n as u64;
        self.now.heard = overview::millis(self.clock.now());
        self.now.gives_up = Some(self.now.heard + SILENCE_MS);
        let at = self.clock.monotonic();
        if at.saturating_sub(self.told) >= Duration::from_secs(1) {
            self.told = at;
            (self.events)(Event::Now(self.now.clone()));
        }
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}
impl Sink for Watched<'_> {
    fn restart(&mut self) -> std::io::Result<()> {
        self.now.bytes = 0;
        self.file.restart()
    }
}

/// How long the browser page waits for the next bytes: `stallMs` in its script.
pub(crate) const SILENCE_MS: u64 = 120_000;
/// Tries of one request before a longer wait.
const TRIES: u32 = 4;

/// What a request is for, in the words of [`overview::Now`]. `before`: the work it may go on with.
fn doing(path: &str, before: &'static str) -> &'static str {
    if path == SESSION {
        "sign_in"
    } else if path == "/documents" || path.starts_with("/globaltreenodes") {
        "list"
    } else if path.ends_with("/export/step") {
        "make_step"
    } else if path.starts_with("/drawings/") {
        "make_drawing"
    } else if path.starts_with("/assemblies/") && path.ends_with("/translations") {
        "make_assembly"
    } else if path.starts_with("/translations/") {
        before
    } else if path.contains("/externaldata/") {
        match before {
            "make_assembly" | "load_assembly" => "load_assembly",
            "make_drawing" | "load_drawing" => "load_drawing",
            _ => "load_step",
        }
    } else if path.starts_with("/blobelements/") {
        "file"
    } else if path.starts_with("/partstudios/") || path.starts_with("/elements/") {
        "geometry"
    } else if path.ends_with("/elements") {
        "tabs"
    } else {
        "document"
    }
}

impl Sink for Vec<u8> {
    fn restart(&mut self) -> std::io::Result<()> {
        self.clear();
        Ok(())
    }
}

pub trait Transport {
    /// Write successful binary responses as chunks arrive. Error responses have no output.
    fn download_origin(
        &mut self,
        origin: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        let mut response = self.call_origin(origin, "GET", path, "", None, true)?;
        if (200..300).contains(&response.status) {
            #[cfg(test)]
            super::fault::point();
            #[cfg(test)]
            let data = {
                let (first, rest) = response.text.as_bytes().split_at(response.text.len() / 2);
                std::io::Write::write_all(output, first)
                    .map_err(|e| format!("Could not save the download. Check free disk space and output folder permissions, then try again. ({e})"))?;
                super::fault::point();
                rest
            };
            #[cfg(not(test))]
            let data = response.text.as_bytes();
            std::io::Write::write_all(output, data)
                .map_err(|e| format!("Could not save the download. Check free disk space and output folder permissions, then try again. ({e})"))?;
            #[cfg(test)]
            super::fault::point();
            response.text.clear();
        }
        Ok(response)
    }

    fn set_cancel(&mut self, _cancel: Arc<AtomicBool>) {}
    /// One try to sign in with what the browser has saved: see [`saved_sign_in`].
    /// `press` is asked right before "Sign in" is pressed, and can say no.
    fn sign_in_again(
        &mut self,
        _origin: &str,
        _press: &mut dyn FnMut() -> bool,
    ) -> Result<SignInTry, String> {
        Ok(SignInTry::LeftAlone)
    }
    /// Whether the browser window is still open. Must not send anything to Onshape.
    fn alive(&mut self) -> bool {
        true
    }
    /// Close what is left of the browser and start it again with the same profile.
    fn restart(&mut self) -> Result<(), String> {
        Err("The browser cannot be started again.".into())
    }
    fn navigate(&mut self, _origin: &str) -> Result<(), String> {
        Ok(())
    }
    fn call_origin(
        &mut self,
        _origin: &str,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        self.call(method, path, query, body, binary)
    }

    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String>;
}
pub trait Clock {
    fn now(&self) -> SystemTime;
    fn sleep(&self, d: Duration);
    /// Elapsed time for pacing. Override with a monotonic source when available.
    fn monotonic(&self) -> Duration {
        self.now().duration_since(UNIX_EPOCH).unwrap_or_default()
    }
}
pub struct SystemClock;
impl Clock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
    fn monotonic(&self) -> Duration {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed()
    }
    fn sleep(&self, d: Duration) {
        thread::sleep(d)
    }
}
/// Says how many bytes are free where a path is.
pub(crate) type FreeSpace<'a> = &'a dyn Fn(&Path) -> std::io::Result<u64>;

pub struct Fetcher<'a> {
    pub(crate) wait_for_allowance: bool,
    pub(crate) saved_items: usize,
    pub(crate) total_items: Option<usize>,
    window_saved: usize,
    /// The export of the account's own list.
    pub(crate) own_list: bool,
    /// The list takes the documents of a company or school too.
    pub(crate) company_documents: bool,
    /// That list is being read: nothing of it is kept when the run ends now.
    pub(crate) listing: bool,
    last_reset: Option<SystemTime>,
    pub(crate) limits: limits::Limits,
    /// Told how long the break that begins takes, when that is known.
    pub(crate) break_length: Option<&'a std::cell::Cell<Option<Duration>>>,
    /// Looks after a translation reported a limit, and the items saved at the last one.
    limit_looks: (usize, usize),
    /// Browser starts in a row without a sign that the new window works.
    restarts: usize,
    /// When Onshape stopped answering (monotonic), until a request works again.
    outage_since: Option<Duration>,
    /// When the first request since the start, or since the last wait, was sent.
    window_start: Option<SystemTime>,
    /// Minutes waited for folders that Onshape does not open.
    pub(crate) folder_waits: u32,
    pub(crate) waits: usize,
    /// Pauses of a minute or more that Onshape asked for. They are not in `waits`.
    pub(crate) pauses: usize,
    /// The names taken in each folder that files were saved into.
    output_names: HashMap<PathBuf, bundle::OutputNames>,
    /// Slow answers of tabs that are not saved yet: see [`history_savings::once`].
    pub(crate) answers: HashMap<String, String>,
    transport: &'a mut dyn Transport,
    host: String,
    clock: &'a dyn Clock,
    events: &'a dyn Fn(Event),
    cancel: Arc<AtomicBool>,
    interval: Duration,
    pub live_interval: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// Now and then during a long wait: look whether Onshape has ended the sign-in: the person
    /// then hears of it at once, not after the wait.
    pub(crate) watch_sign_in: bool,
    /// Sign in again with what the browser has saved: where a try is noted. None: the person does.
    pub(crate) saved_sign_in: Option<Tried>,
    /// When this run tried last (monotonic).
    tried_sign_in: Option<Duration>,
    /// What the window is told while the sign-in is missing: `sign_in`, or why the try did not do.
    sign_in_cause: &'static str,
    pub pause_request: Option<Arc<AtomicBool>>,
    pub(crate) hold_file: Option<std::path::PathBuf>,
    now: overview::Now,
    told_limits: Vec<overview::Limit>,
    /// Kinds of requests that Onshape refused without saying what is left or until when.
    refused: HashSet<String>,
    /// Kinds of requests that Onshape refused to an account that is signed in.
    no_access: HashSet<String>,
    /// Where a file is written down before it gets its name. None without a progress file.
    pub(crate) arriving: Option<arriving::List>,
    /// What the next published file is to be noted as.
    pub(crate) expected: Option<arriving::Note>,
    /// Looks how much is free in a folder, while the export waits for its disk. None: it does not.
    pub(crate) free_space: Option<FreeSpace<'a>>,
    /// How often this run has waited for its disk.
    disk_waits: usize,
    last: Option<Duration>,
    pub(crate) requests: u32,
    allowance_day: String,
    allowances: std::collections::HashMap<String, (u64, u64)>,
    holds: std::collections::HashMap<String, SystemTime>,
    /// Set while something is done that can be put aside: from then on something else can go on. A
    /// wait that ends later than this, and in more than [`SHORT`], is handed back as [`ASIDE`].
    pub(crate) others_from: Option<SystemTime>,
    /// What the window was told last that the export waits for.
    waits_for: std::cell::Cell<&'static str>,
    /// Until when what was being done was put aside.
    aside_until: Option<SystemTime>,
    /// It was put aside for a limit that a translation answered with.
    aside_after_limit: bool,
    /// While a history is made: from then on something else can go on when only its STEP file has
    /// to wait. See [`Fetcher::for_step`].
    pub(crate) others_from_step: Option<SystemTime>,
    /// What was put aside waits for its STEP file only.
    aside_for_step: bool,
    /// The last request for a file that Onshape has to make: its kind and its path.
    made: Option<(String, String)>,
    /// The last item of each kind whose limit was taken for its own, until a file of that kind is
    /// made.
    own_limit: HashMap<String, String>,
    /// Repeated daily refusals of one item. A later pass reports the reason without another request.
    item_limits: HashMap<(String, String), String>,
    /// What is done now was put aside for such a limit, so it has been waited for once.
    pub(crate) waited_before: bool,
    /// Kinds of request whose wait was not sat out: their numbers are unknown after it.
    put_off: std::collections::HashSet<String>,
    /// How many short pauses in a row did not bring this kind of request above the reserve.
    short_waits: std::collections::HashMap<String, usize>,
    /// " (Name)" of the signed-in account, from the sign-in check, or empty when unknown.
    account: String,
    /// The signed-in account's id, from the same check, or None when unknown.
    pub(crate) user_id: Option<String>,
    /// The account this run began with.
    first_user: Option<String>,
}
impl<'a> Fetcher<'a> {
    pub fn new(
        transport: &'a mut dyn Transport,
        clock: &'a dyn Clock,
        events: &'a dyn Fn(Event),
        cancel: Arc<AtomicBool>,
        interval: Duration,
    ) -> Self {
        transport.set_cancel(cancel.clone());
        Self {
            wait_for_allowance: false,
            saved_items: 0,
            total_items: None,
            window_saved: 0,
            own_list: false,
            company_documents: false,
            listing: false,
            last_reset: None,
            limits: Default::default(),
            break_length: None,
            limit_looks: (0, 0),
            restarts: 0,
            outage_since: None,
            window_start: None,
            waits: 0,
            folder_waits: 0,
            pauses: 0,
            output_names: HashMap::new(),
            answers: HashMap::new(),
            transport,
            host: "cad.onshape.com".into(),
            clock,
            events,
            cancel,
            interval,
            live_interval: None,
            watch_sign_in: false,
            saved_sign_in: None,
            tried_sign_in: None,
            sign_in_cause: "sign_in",
            pause_request: None,
            hold_file: None,
            now: Default::default(),
            told_limits: Vec::new(),
            refused: Default::default(),
            no_access: Default::default(),
            arriving: None,
            expected: None,
            free_space: None,
            disk_waits: 0,
            last: None,
            requests: 0,
            allowance_day: String::new(),
            allowances: Default::default(),
            holds: Default::default(),
            others_from: None,
            waits_for: Default::default(),
            aside_until: None,
            aside_after_limit: false,
            others_from_step: None,
            aside_for_step: false,
            made: None,
            own_limit: HashMap::new(),
            item_limits: HashMap::new(),
            waited_before: false,
            put_off: Default::default(),
            short_waits: Default::default(),
            account: String::new(),
            user_id: None,
            first_user: None,
        }
    }
    /// Whether the limit that a translation failed with is one of this item only. If not, it is
    /// noted as a refusal of its kind.
    ///
    /// The text decides where it can. A size is the item's. A day or a number of requests is the
    /// account's, unless the same item failed on different days with others made in between.
    /// Otherwise the others decide. It is the account's when Onshape also refuses to say
    /// who is signed in, or when another item of the same kind failed like this and none was made
    /// since. After a wait it is the item's.
    pub(crate) fn only_this_limit(&mut self, error: &str, waited: bool) -> Result<bool, String> {
        let text = LimitText::of(error);
        let (group, path) = self.made.clone().unwrap_or_default();
        let only_this = match text {
            LimitText::Item => true,
            LimitText::Day => self
                .limits
                .repeated_daily_item(&group, &path, self.clock.now()),
            LimitText::Shorter | LimitText::Unclear => {
                let another = self.own_limit.get(&group).is_some_and(|last| *last != path);
                self.session_works()? && (waited || !another)
            }
        };
        if !only_this {
            let for_a_day = text != LimitText::Shorter;
            self.limits
                .refused_later(&group, self.clock.now(), for_a_day);
            self.tell_limits();
        } else if text == LimitText::Day {
            // The accepted job was no file, but this evidence gives no new wait for its kind.
            self.limits.refused_later(&group, self.clock.now(), false);
            self.tell_limits();
            self.item_limits
                .insert((group, path), item_limit(error, true));
        } else if text != LimitText::Item {
            self.own_limit.insert(group, path);
        }
        Ok(only_this)
    }
    /// Waits after a translation that failed because of a limit of the account: a day when that was
    /// noted. Otherwise Onshape does not say until when, so this looks again like at the reserve, and
    /// never stops waiting.
    pub(crate) fn wait_for_limit(&mut self) -> Result<(), String> {
        let (group, _) = self.made.clone().unwrap_or_default();
        if let Some(until) = self.limits.rest(&group, self.clock.now()) {
            let waited = self.wait_allowance(until);
            self.aside_after_limit = self.aside_until.is_some();
            return waited.inspect_err(|_| self.keep_off(&group));
        }
        let (looks, saved) = self.limit_looks;
        // A saved item since the last look: the limit was over in between.
        let looks = if self.saved_items > saved { 0 } else { looks };
        self.limit_looks = (looks + 1, self.saved_items);
        self.note_break(None);
        let tried = SHORT_WAITS.len() + looks;
        let waited = self.look_after(next_look(tried), tried);
        self.aside_after_limit = self.aside_until.is_some();
        waited
    }
    /// Does `work` for the STEP file of a history. When that has to wait, only this history is put
    /// aside: Onshape counts the others by themselves.
    pub(crate) fn for_step<T>(
        &mut self,
        work: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let Some(from) = self.others_from_step else {
            return work(self);
        };
        let others = self.others_from.replace(from);
        let result = work(self);
        self.others_from = others;
        self.aside_for_step = self.is_aside();
        result
    }
    /// Whether what was put aside waits for its STEP file only, and then whether that was refused.
    pub(crate) fn aside_for_step(&self) -> Option<bool> {
        self.aside_for_step.then_some(self.aside_after_limit)
    }
    /// With waiting off: the usual message while a wait for this kind of request goes on that is
    /// known already. Nothing is sent then.
    pub(crate) fn may_ask(&mut self, path: &str) -> Result<(), String> {
        if self.wait_for_allowance {
            return Ok(());
        }
        let group = format!("{}{}", self.host, endpoint_group(path));
        let Some(until) = self.limits.held(&group, self.clock.now()) else {
            return Ok(());
        };
        self.tell_limits();
        Err(format!(
            "{LIMIT_REACHED}Onshape's request allowance for this account is used up until {}.",
            time::iso(until)
        ))
    }
    pub(crate) fn time(&self) -> SystemTime {
        self.clock.now()
    }
    /// Whether a wait until then is handed back instead of sat out here. Never when Onshape also
    /// refuses to say who is signed in: then the whole account waits. No answer, or nobody signed in,
    /// is no such refusal: what comes next deals with that.
    fn put_aside(&mut self, until: SystemTime) -> Result<bool, String> {
        let Some(others) = self.others_from else {
            return Ok(false);
        };
        if until <= others.max(self.clock.now() + SHORT) {
            return Ok(false);
        }
        let limited = |r: &Response| {
            r.status == 429 || r.remaining == Some(0) || r.status >= 400 && limit_message(&r.text)
        };
        if self.ask_session()?.is_ok_and(|r| limited(&r)) {
            return Ok(false);
        }
        self.aside_until = Some(until);
        Ok(true)
    }
    pub(crate) fn is_aside(&self) -> bool {
        self.aside_until.is_some()
    }
    /// Until when the last thing was put aside, and whether for a translation's limit. Given once.
    pub(crate) fn take_aside(&mut self) -> Option<(SystemTime, bool)> {
        let after_limit = std::mem::take(&mut self.aside_after_limit);
        self.aside_for_step = false;
        self.aside_until.take().map(|until| (until, after_limit))
    }
    /// After a wait was handed back: this kind of request is not sent before it is over.
    fn keep_off(&mut self, group: &str) {
        if let Some(until) = self.aside_until {
            self.holds.insert(group.to_owned(), until);
            self.put_off.insert(group.to_owned());
        }
    }
    /// Sit out what everything left is waiting for.
    pub(crate) fn wait_aside(&mut self, until: SystemTime, what: &str) -> Result<(), String> {
        let text = format!(
            "Onshape needs a break before {what}. Carries on at {}. The computer must be on and the app open.",
            time::iso(until)
        );
        self.note_break(None);
        (self.events)(Event::LongBreak);
        self.wait_until(until, &text)
    }
    fn note_break(&self, length: Option<Duration>) {
        if let Some(cell) = self.break_length {
            cell.set(length);
        }
    }
    /// What an earlier run knew about this kind of request.
    fn restore(&mut self, group: &str) {
        if !self.wait_for_allowance || self.allowances.contains_key(group) {
            return;
        }
        if let Some((remaining, highest, tried)) = self.limits.restore(group, self.clock.now()) {
            self.allowances
                .insert(group.to_owned(), (remaining, highest));
            if tried > 0 {
                self.short_waits.insert(group.to_owned(), tried);
            }
        }
    }
    /// Allow one request of this kind, to see what is left now.
    fn refill(&mut self, group: &str) {
        if let Some((remaining, highest)) = self.allowances.get_mut(group) {
            *remaining = (*highest).max(1);
        }
    }
    fn short_pause(&mut self, pause: Duration) -> Result<(), String> {
        let until = self.clock.now() + pause;
        (self.events)(Event::Paused {
            until: time::iso(until),
        });
        self.waiting("onshape", Some(until));
        self.pause(pause)?;
        self.pauses += 1;
        self.waiting("", None);
        Ok(())
    }
    /// Sits out what an earlier run had planned before it ended.
    fn sit_out_plan(&mut self, group: &str, until: SystemTime) -> Result<(), String> {
        let left = until.duration_since(self.clock.now()).unwrap_or_default();
        if self.short_waits.get(group).copied().unwrap_or(0) > SHORT_WAITS.len() {
            self.note_break(self.limits.learned(group));
            // This run has not told about the break yet.
            self.look_after(left, SHORT_WAITS.len())
        } else if left.is_zero() {
            Ok(())
        } else {
            self.short_pause(left)
        }
    }
    /// One wait of a limit whose end is not known.
    fn look_after(&mut self, wait: Duration, tried: usize) -> Result<(), String> {
        let until = self.clock.now() + wait;
        if self.put_aside(until)? {
            return Err(ASIDE.into());
        }
        if tried == SHORT_WAITS.len() {
            (self.events)(Event::LongBreak);
        }
        self.wait_until(
            until,
            &format!(
                "Onshape needs a break. CAD Lifeboat looks again at {} and carries on by itself.",
                time::iso(until)
            ),
        )?;
        self.waits += 1;
        Ok(())
    }
    /// Waits until the time Onshape gave for its limit. However often that brings nothing, the
    /// export never gives up.
    fn wait_allowance(&mut self, reset: SystemTime) -> Result<(), String> {
        let gained = self.saved_items.saturating_sub(self.window_saved);
        let until = reset
            .checked_add(Duration::from_secs(5))
            .ok_or("Invalid allowance reset time.")?;
        if self.put_aside(until)? {
            return Err(ASIDE.into());
        }
        let estimate = match (self.last_reset.or(self.window_start), self.total_items) {
            (Some(previous), Some(total)) if gained > 0 => {
                let window = reset.duration_since(previous).unwrap_or_default();
                // The next window starts at `until`; the work is done early in the last one.
                let windows = total
                    .saturating_sub(self.saved_items)
                    .div_ceil(gained)
                    .saturating_sub(1);
                u32::try_from(windows)
                    .ok()
                    .and_then(|n| window.checked_mul(n))
                    .and_then(|d| until.checked_add(d))
                    .filter(|_| !window.is_zero())
                    .map(|date| format!(" Done around {}.", time::iso(date)))
                    .unwrap_or_default()
            }
            _ => String::new(),
        };
        let again = if self.own_list {
            "for all your documents with the same folder"
        } else {
            "with the same links and folder"
        };
        let saved = match self.total_items {
            Some(total) => format!("{} of {total} saved.", self.saved_items),
            None => format!("{} saved so far.", self.saved_items),
        };
        let closing = if self.listing {
            "Closing the app is safe, but the list of your documents is then read from the start."
        } else {
            "Closing the app is safe."
        };
        let text = format!(
            "{saved} Carries on at {}.{estimate} The computer must be on and the app open. {closing} Start again {again} to carry on.",
            time::iso(until)
        );
        self.note_break(None);
        (self.events)(Event::LongBreak);
        self.wait_until(until, &text)?;
        self.last_reset = Some(reset);
        self.window_saved = self.saved_items;
        self.window_start = None;
        self.waits += 1;
        // Allow one request to see what is left, and keep the highest allowance seen: the reserve
        // is a share of it.
        for (remaining, highest) in self.allowances.values_mut() {
            *remaining = (*highest).max(1);
        }
        self.allowance_day = time::iso(self.clock.now())[..10].to_owned();
        Ok(())
    }
    /// Tells the window what the export waits for. An empty cause: the wait is over.
    fn waiting(&self, cause: &'static str, until: Option<SystemTime>) {
        self.waits_for.set(cause);
        (self.events)(Event::Waiting {
            cause,
            until: until.map(time::iso),
        });
    }
    /// Sit out a long wait: the browser is looked after, and computer sleep counts as waiting.
    fn wait_until(&mut self, until: SystemTime, text: &str) -> Result<(), String> {
        (self.events)(Event::Step { text: text.into() });
        self.waiting("onshape", Some(until));
        let mut looked = self.clock.monotonic();
        let mut asked = looked;
        let (began, planned) = (
            looked,
            until.duration_since(self.clock.now()).unwrap_or_default(),
        );
        // Re-read wall time after every short wait, including after computer sleep or clock changes.
        while let Ok(left) = until.duration_since(self.clock.now()) {
            // A clock that the person set back must not make the wait longer than it was.
            if left.is_zero() || self.clock.monotonic().saturating_sub(began) >= planned {
                break;
            }
            self.check()?;
            self.clock.sleep(left.min(Duration::from_millis(100)));
            if self.clock.monotonic().saturating_sub(looked) >= MINUTE {
                if self.look_after_browser()? {
                    (self.events)(Event::Step { text: text.into() });
                    self.waiting("onshape", Some(until));
                }
                if self.watch_sign_in && self.clock.monotonic().saturating_sub(asked) >= 30 * MINUTE
                {
                    let disk_waits = self.disk_waits;
                    let signed_out = self.signed_out()?;
                    if signed_out {
                        self.wait_for_sign_in(false)?;
                    }
                    if signed_out || self.disk_waits > disk_waits {
                        (self.events)(Event::Step { text: text.into() });
                        self.waiting("onshape", Some(until));
                    }
                    asked = self.clock.monotonic();
                }
                looked = self.clock.monotonic();
                // The wait of another kind can end before this one.
                self.tell_limits();
            }
        }
        self.waiting("", None);
        self.check()
    }
    /// True when the browser window was closed and is open again.
    fn look_after_browser(&mut self) -> Result<bool, String> {
        if self.transport.alive() {
            self.restarts = 0;
            return Ok(false);
        }
        self.reopen_browser()?;
        Ok(true)
    }
    fn reopen_browser(&mut self) -> Result<(), String> {
        (self.events)(Event::Step {
            text: "The browser window was closed. Opening it again.".into(),
        });
        loop {
            self.check()?;
            // Left alone, keep trying: an update or a busy computer can take a while.
            let patience = if self.wait_for_allowance { 60 } else { 3 };
            if self.restarts >= patience {
                return Err(format!(
                    "{WINDOW_CLOSED}, and opening it again did not work. Click Resume to try again."
                ));
            }
            if self.restarts >= 3 {
                self.sleep(MINUTE)?;
            }
            self.restarts += 1;
            if self.transport.restart().is_ok() && self.load_page().is_ok() {
                (self.events)(Event::Step {
                    text: "The browser window is open again.".into(),
                });
                (self.events)(Event::BrowserOpened);
                return Ok(());
            }
            self.sleep(Duration::from_secs(5))?;
        }
    }
    /// Tells the window what is left, when that changed.
    fn tell_limits(&mut self) {
        let limits = self.limits.view(&self.host, self.clock.now());
        if limits != self.told_limits {
            self.told_limits.clone_from(&limits);
            (self.events)(Event::Limits(limits));
        }
    }
    /// Tells the window about a request that is sent now.
    fn asking(&mut self, doing: &'static str, attempt: u32) {
        let at = overview::millis(self.clock.now());
        // Asking whether a file is made yet belongs to making it, and each page to the list.
        let goes_on = doing == self.now.doing
            && (attempt > 1 || doing == "list" || doing.starts_with("make_"));
        self.now = overview::Now {
            doing,
            since: if goes_on { self.now.since } else { at },
            heard: at,
            attempt,
            attempts: TRIES,
            gives_up: Some(at + SILENCE_MS),
            found: self.now.found.filter(|_| doing == "list"),
            ..Default::default()
        };
        (self.events)(Event::Now(self.now.clone()));
    }
    fn answered(&mut self) {
        self.now.heard = overview::millis(self.clock.now());
        self.now.answered = true;
        self.now.gives_up = None;
        (self.events)(Event::Now(self.now.clone()));
    }
    fn trying_again(&mut self, d: Duration) {
        self.now.retry_at = Some(overview::millis(self.clock.now() + d));
        self.now.gives_up = None;
        (self.events)(Event::Now(self.now.clone()));
    }
    /// So many documents of the account's list are known.
    pub(crate) fn found(&mut self, documents: usize) {
        self.now.found = Some(documents);
        (self.events)(Event::Now(self.now.clone()));
    }
    /// Why another program on this computer holds the export, and until when.
    fn held(&self) -> Option<(String, Option<SystemTime>)> {
        let bytes = std::fs::read(self.hold_file.as_ref()?).ok()?;
        let hold: Value = serde_json::from_slice(&bytes).ok()?;
        let reason: String = hold["reason"].as_str()?.chars().take(200).collect();
        let until = hold["until"]
            .as_u64()
            .and_then(|ms| UNIX_EPOCH.checked_add(Duration::from_millis(ms)));
        (until.is_none_or(|until| until > self.clock.now())).then_some((reason, until))
    }
    /// Wait here for as long as the person has paused the export, or another program holds it.
    pub(crate) fn while_paused(&mut self) -> Result<(), String> {
        let since = self.clock.monotonic();
        let (mut shown, mut idle) = (None, Duration::ZERO);
        // While another program holds the export, one thing goes on: hours without any request could
        // end the sign-in, and nobody would hear of it before the hold is over.
        let (mut asked, mut signed_out) = (since, false);
        loop {
            let held = self.held();
            if held != shown {
                match &held {
                    // The missing sign-in matters more than a new reason or time of the hold.
                    Some(_) if signed_out => {}
                    Some((reason, until)) => (self.events)(Event::Held {
                        reason: reason.clone(),
                        until: until.map(time::iso),
                    }),
                    // Asked for already. Not asked for again.
                    None if signed_out => {
                        signed_out = false;
                        self.wait_for_sign_in(true)?;
                    }
                    None => self.waiting("", None),
                }
                shown = held;
            }
            let paused = self
                .pause_request
                .as_ref()
                .is_some_and(|pause| pause.load(Ordering::Relaxed));
            if shown.is_none() && !paused {
                break;
            }
            let every = MINUTE * if signed_out { 1 } else { 30 };
            if shown.is_some()
                && !paused
                && self.watch_sign_in
                && self.clock.monotonic().saturating_sub(asked) >= every
            {
                asked = self.clock.monotonic();
                match sign_in(&self.ask_session_now()?) {
                    SignIn::Out if !signed_out => {
                        if self.sign_in_again()?
                            && matches!(sign_in(&self.ask_session_now()?), SignIn::In(_))
                        {
                            self.signed_in_again();
                        } else {
                            self.announce_sign_in();
                            signed_out = true;
                        }
                    }
                    SignIn::In(id) if signed_out && !self.other_account(&id) => {
                        // The window notes the sign-in, and shows the hold again.
                        self.waiting("", None);
                        (signed_out, shown) = (false, None);
                    }
                    // No clear answer changes nothing.
                    _ => {}
                }
            }
            let slept = self.clock.monotonic();
            self.sleep(Duration::from_millis(200))?;
            if shown.is_none() {
                idle += self.clock.monotonic().saturating_sub(slept);
            }
            self.tell_limits();
        }
        if idle >= Duration::from_secs(1) {
            (self.events)(Event::Idle(idle));
        }
        // The list of documents may have changed meanwhile.
        self.pauses += usize::from(self.clock.monotonic().saturating_sub(since) >= MINUTE);
        Ok(())
    }
    /// Before a request, and before a look at saved files: waits while the output folder is away,
    /// does not answer, is full, or cannot be written. True: it waited, so what was seen before may
    /// be wrong.
    pub(crate) fn disk_ready(&mut self) -> Result<bool, String> {
        match self.free_space.and_then(disk::blocked) {
            Some(reason) => self.wait_for_disk(reason).map(|()| true),
            None => Ok(false),
        }
    }
    /// After an error: true when the disk was at fault. It is back now, so what failed is done once
    /// more. Always false with waiting off.
    pub(crate) fn disk_again(&mut self, error: &str) -> Result<bool, String> {
        self.check()?;
        if ends_run(error) {
            return Ok(false);
        }
        let blocked = || self.free_space.and_then(disk::blocked);
        match disk::trouble(error).or_else(blocked) {
            Some(reason) => self.wait_for_disk(reason).map(|()| true),
            None => Ok(false),
        }
    }
    /// What `look` finds in the saved files. A disk that goes away meanwhile makes every file look
    /// missing, so it is then looked at once more.
    pub(crate) fn with_disk<T>(&mut self, mut look: impl FnMut() -> T) -> Result<T, String> {
        loop {
            self.disk_ready()?;
            let found = look();
            if !self.disk_ready()? {
                return Ok(found);
            }
        }
    }
    /// Waits until the same output folder is there again, with room, and takes files. Looks after
    /// 10 seconds, then less often, and at last once a minute, for as long as it takes. Nothing is
    /// asked of Onshape meanwhile.
    fn wait_for_disk(&mut self, mut reason: &'static str) -> Result<(), String> {
        let Some(free) = self.free_space else {
            return Err(reason.into());
        };
        // Stop also ends a look at a folder that does not answer. That is no wait of its own.
        self.check()?;
        // A file that was open before the last wait fails once more: nothing new has happened.
        if disk::just_back() && disk::look(free).is_ok() {
            self.waiting(DISK_BACK, None);
            return Ok(());
        }
        let least = disk::begin(reason);
        let began = self.clock.monotonic();
        let mut told = None;
        let mut pause = Duration::from_secs(10);
        loop {
            if told != Some(reason) {
                let (cause, text) = disk_words(reason);
                (self.events)(Event::Step { text });
                self.waiting(cause, None);
                told = Some(reason);
            }
            self.sleep(pause)?;
            pause = (pause * 2).min(MINUTE);
            match disk::look(free) {
                Ok(()) if self.clock.monotonic().saturating_sub(began) >= least => break,
                Ok(()) => {}
                Err(now) => {
                    // Stop ends a look too, and then it says nothing about the folder.
                    self.check()?;
                    reason = now;
                }
            }
        }
        disk::back();
        self.waits += 1;
        self.disk_waits += 1;
        // The list of documents may have changed meanwhile.
        let waited = self.clock.monotonic().saturating_sub(began);
        self.pauses += usize::from(waited >= MINUTE);
        self.waiting(DISK_BACK, None);
        self.waiting("", None);
        (self.events)(Event::Step {
            text: "The output folder can be used again. The export goes on.".into(),
        });
        Ok(())
    }
    /// Time between two requests, as it is set now.
    fn interval(&self) -> Duration {
        self.live_interval.as_ref().map_or(self.interval, |live| {
            Duration::from_millis(live.load(Ordering::Relaxed))
        })
    }
    fn load_page(&mut self) -> Result<(), String> {
        self.transport.navigate(&format!("https://{}/", self.host))
    }
    /// One cheap request that works whenever Onshape can be reached: who is signed in.
    fn ask_session(&mut self) -> Result<Result<Response, String>, String> {
        if let Some(last) = self.last {
            let elapsed = self.clock.monotonic().saturating_sub(last);
            self.sleep(self.interval().saturating_sub(elapsed))?;
        }
        loop {
            self.while_paused()?;
            if !self.disk_ready()? {
                break;
            }
        }
        let result = self.ask_session_now()?;
        if result.as_ref().is_ok_and(not_loaded) {
            // A failure shows as another page that did not load.
            let _ = self.load_page();
        }
        Ok(result)
    }
    /// Only the request, also while the export is held.
    fn ask_session_now(&mut self) -> Result<Result<Response, String>, String> {
        self.check()?;
        self.last = Some(self.clock.monotonic());
        self.requests += 1;
        (self.events)(Event::Request {
            count: self.requests,
        });
        let origin = format!("https://{}", self.host);
        self.asking("connect", 1);
        let result = self
            .transport
            .call_origin(&origin, "GET", SESSION, "", None, false);
        self.check()?;
        self.answered();
        Ok(result)
    }
    fn reachable(&mut self) -> Result<bool, String> {
        Ok(match self.ask_session()? {
            Ok(r) => !not_loaded(&r) && r.status < 500,
            Err(e) => !network_error(&e, true),
        })
    }
    /// Whether Onshape gives this account an answer right now. Then a fault or a limit reported
    /// for one item is not the whole account's.
    pub(crate) fn session_works(&mut self) -> Result<bool, String> {
        Ok(self
            .ask_session()?
            .is_ok_and(|r| (200..300).contains(&r.status) && r.remaining != Some(0)))
    }
    /// Whether Onshape says that nobody is signed in. No answer at all does not mean that.
    fn signed_out(&mut self) -> Result<bool, String> {
        Ok(matches!(sign_in(&self.ask_session()?), SignIn::Out))
    }
    /// Whether an export of an account's own documents now meets another account.
    fn other_account(&self, id: &Option<String>) -> bool {
        self.own_list && self.first_user.is_some() && id.is_some() && *id != self.first_user
    }
    /// Who is signed in, asked until Onshape says it. With waiting off, only a few times.
    fn sign_in_for_sure(&mut self) -> Result<SignIn, String> {
        let mut tries = 0;
        loop {
            let now = sign_in(&self.ask_session()?);
            if !matches!(now, SignIn::Unknown) || tries == 3 && !self.wait_for_allowance {
                return Ok(now);
            }
            if self.wait_for_allowance {
                self.try_later(&mut tries, "Onshape did not say whether you are signed in.")?;
            } else {
                tries += 1;
                self.sleep(Duration::from_secs(5))?;
            }
        }
    }
    /// Waits before the same page of the account's list is asked for again.
    pub(crate) fn wait_for_page(&mut self, d: Duration) -> Result<(), String> {
        let text = format!(
            "Onshape did not send a page of your document list. Trying again in {} min.",
            d.as_secs().div_ceil(60)
        );
        self.wait_in_steps("list", d, text)
    }
    /// Onshape refuses one thing after another the same way: the next try is in an hour.
    pub(crate) fn wait_after_refusals(&mut self, error: &str) -> Result<(), String> {
        let text = format!(
            "Onshape refuses one tab after another the same way. CAD Lifeboat tries again in an hour and carries on by itself. {error}"
        );
        self.wait_in_steps("refused", HOUR, text)
    }
    fn wait_in_steps(
        &mut self,
        cause: &'static str,
        d: Duration,
        text: String,
    ) -> Result<(), String> {
        (self.events)(Event::Step { text });
        self.waiting(cause, Some(self.clock.now() + d));
        self.pause(d)?;
        self.waiting("", None);
        self.waits += 1;
        Ok(())
    }
    /// After the quick tries failed. False: Onshape answers another request, so the fault lies in
    /// this one. True: Onshape could not be reached, and now it can.
    fn wait_out_outage(&mut self, path: &str, cause: &str) -> Result<bool, String> {
        if path != SESSION && self.reachable()? {
            return Ok(false);
        }
        let since = *self.outage_since.get_or_insert(self.clock.monotonic());
        let (mut announce, mut slower) = (true, false);
        // Without an end: every minute for the first hour, then every 20 minutes.
        loop {
            let long = self.clock.monotonic().saturating_sub(since) >= HOUR;
            if announce {
                (self.events)(Event::Step {
                    text: format!("{cause} Trying again every minute."),
                });
            }
            if long && !slower {
                slower = true;
                (self.events)(Event::Step {
                    text: "Still no answer from Onshape. Trying again every 20 minutes.".into(),
                });
            }
            let every = if long { 20 } else { 1 };
            self.waiting("network", Some(self.clock.now() + MINUTE * every));
            announce = false;
            for _ in 0..every {
                self.sleep(MINUTE)?;
                announce |= self.look_after_browser()?;
            }
            if self.reachable()? {
                self.waits += 1;
                (self.events)(Event::Step {
                    text: "Onshape can be reached again. Carrying on.".into(),
                });
                self.waiting("", None);
                return Ok(true);
            }
        }
    }
    pub(crate) fn output_path(
        &mut self,
        dir: &Path,
        stem: &str,
        extension: &str,
    ) -> Result<PathBuf, String> {
        Ok(self.names(dir)?.output_path(stem, extension))
    }
    pub(crate) fn output_file(
        &mut self,
        dir: &Path,
        stem: &str,
        extension: Option<&str>,
    ) -> Result<PathBuf, String> {
        Ok(self.names(dir)?.output_file(stem, extension))
    }
    /// Names (as keys) that no saved file in this folder ever gets.
    pub(crate) fn keep_names(
        &mut self,
        dir: &Path,
        keys: impl IntoIterator<Item = String>,
    ) -> Result<(), String> {
        self.names(dir)?.keep(keys);
        Ok(())
    }
    fn names(&mut self, dir: &Path) -> Result<&mut bundle::OutputNames, String> {
        // In an empty folder that took its place, every name would look free.
        disk::guard(&dir.join(disk::MARKER)).map_err(bundle::save_error)?;
        if !self.output_names.contains_key(dir) {
            let names = bundle::OutputNames::new(dir)?;
            self.output_names.insert(dir.to_path_buf(), names);
        }
        let names = self.output_names.get_mut(dir).unwrap();
        // One file is written after the other, so an earlier name without a file is not in use.
        names.give_back();
        Ok(names)
    }
    /// The Onshape address requests go to.
    pub(crate) fn host(&self) -> &str {
        &self.host
    }
    pub fn use_host(&mut self, host: &str) -> Result<(), String> {
        self.check()?;
        self.host = links::valid_host(host).ok_or("The link does not name a supported Onshape website. Copy the document address from your Onshape browser window.")?;
        let mut tries = 0;
        loop {
            match self.load_page() {
                Ok(()) => return Ok(()),
                Err(e) if !self.wait_for_allowance => return Err(public_diagnostic(&e)),
                Err(e) if browser_gone(&e) => return self.reopen_browser(),
                Err(e) => self.try_later(&mut tries, &public_diagnostic(&e))?,
            }
        }
    }
    /// After something that is not about one item: every minute for the first hour, then every 20
    /// minutes, and never sooner than in an hour after a 402 or 403.
    fn try_later(&mut self, tries: &mut u32, error: &str) -> Result<(), String> {
        self.check()?;
        let d = if payment_or_permission(error) {
            HOUR
        } else if *tries < 60 {
            MINUTE
        } else {
            MINUTE * 20
        };
        *tries += 1;
        let text = format!("{error} Trying again in {} min.", d.as_secs().div_ceil(60));
        self.wait_in_steps("network", d, text)
    }
    fn announce_sign_in(&self) {
        (self.events)(Event::SignInNeeded);
        self.waiting(self.sign_in_cause, None);
        let why = match self.sign_in_cause {
            "sign_in_not_saved" => " The browser has no saved password for Onshape yet. Choose Save when it asks, then the next time works by itself.",
            "sign_in_not_taken" => " The saved password did not get through, so it is not tried again.",
            "sign_in_elsewhere" => " This account signs in on another page, so it cannot be done by itself.",
            _ => "",
        };
        (self.events)(Event::Step {
            text: format!("Sign in to {} in the browser window.{why}", self.host),
        });
    }
    /// Onshape has ended the sign-in: one try with what the browser has saved, before the person is
    /// asked. True: look again whether somebody is signed in. The browser is asked for nothing
    /// twice: a password that Onshape refused stays noted until a sign-in works.
    fn sign_in_again(&mut self) -> Result<bool, String> {
        let Some(tried) = &self.saved_sign_in else {
            return Ok(false);
        };
        let now = self.clock.monotonic();
        if self
            .tried_sign_in
            .is_some_and(|last| now.saturating_sub(last) < HOUR)
        {
            return Ok(false);
        }
        if tried.noted() {
            self.sign_in_cause = "sign_in_not_taken";
            return Ok(false);
        }
        self.tried_sign_in = Some(now);
        (self.events)(Event::Step {
            text: "Signing in to Onshape again with the password saved in this browser…".into(),
        });
        let origin = format!("https://{}", self.host);
        let result = self.transport.sign_in_again(&origin, &mut || tried.note());
        self.check()?;
        // A browser that went away is looked after by the next request.
        let result = result.unwrap_or(SignInTry::LeftAlone);
        self.sign_in_cause = match result {
            SignInTry::NotSaved => "sign_in_not_saved",
            SignInTry::Elsewhere => "sign_in_elsewhere",
            SignInTry::Done | SignInTry::NeedsPerson => "sign_in_not_taken",
            SignInTry::LeftAlone => "sign_in",
        };
        Ok(result == SignInTry::Done)
    }
    /// Somebody is signed in, so the next sign-out may be answered with a try again.
    fn signed_in_again(&mut self) {
        self.sign_in_cause = "sign_in";
        if let Some(tried) = &self.saved_sign_in {
            tried.clear();
        }
    }
    /// Whether every file in a saved archive has the checksum written beside it.
    pub(crate) fn members_match(&self, path: &Path) -> Result<bool, String> {
        let whole = bundle::members_match(path, &self.cancel);
        self.check()?;
        Ok(whole.unwrap_or(false))
    }
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) {
            Err("Export stopped.".into())
        } else {
            Ok(())
        }
    }
    pub(crate) fn sleep(&self, d: Duration) -> Result<(), String> {
        let mut left = d;
        while !left.is_zero() {
            self.check()?;
            let slice = left.min(Duration::from_millis(100));
            self.clock.sleep(slice);
            left -= slice;
        }
        self.check()
    }
    /// Wait until Onshape has finished this translation job, for up to 10 minutes of its own time.
    /// Every poll is a request of the daily allowance: after 40 seconds, ask only every 10.
    pub(crate) fn translated(&mut self, mut job: Value) -> Result<Value, String> {
        let mut worked = Duration::ZERO;
        let mut polls = 0;
        while job["requestState"] == "ACTIVE" {
            if worked >= Duration::from_secs(600) {
                return Err(TRANSLATION_TIMED_OUT.into());
            }
            let id = job["id"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or(" Onshape did not provide a translation job id.")?
                .to_owned();
            let asked = self.clock.now();
            self.sleep(Duration::from_secs(if polls < 20 { 2 } else { 10 }))?;
            polls += 1;
            job = self.json("GET", &format!("/translations/{id}"), "", None)?;
            // A long wait before the answer (a limit, a sign-in, no connection) is not Onshape's time.
            let answered = self.clock.now().duration_since(asked).unwrap_or_default();
            worked += answered.min(MINUTE);
        }
        if job["requestState"] == "DONE" {
            if let Some((group, path)) = &self.made {
                self.own_limit.remove(group);
                self.limits.made_file(group, path);
            }
        }
        Ok(job)
    }
    /// A pause of up to an hour. When nobody may be there, look at the browser every minute.
    fn pause(&mut self, d: Duration) -> Result<(), String> {
        let mut left = d;
        while self.wait_for_allowance && left > MINUTE {
            self.sleep(MINUTE)?;
            self.look_after_browser()?;
            self.tell_limits();
            left -= MINUTE;
        }
        self.sleep(left)
    }
    pub fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        optional: bool,
        binary: bool,
    ) -> Result<Option<String>, String> {
        self.call_inner(method, path, query, body, optional, binary, None)
    }
    pub(crate) fn download(&mut self, path: &str, file: &mut std::fs::File) -> Result<(), String> {
        self.call_inner("GET", path, "", None, false, true, Some(file))?;
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn call_inner(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        optional: bool,
        binary: bool,
        mut output: Option<&mut std::fs::File>,
    ) -> Result<Option<String>, String> {
        // Onshape answers 404 to these for a revision, whatever a test's own account would say.
        #[cfg(test)]
        assert!(
            !crate::test_support::unknown_to_onshape(path),
            "Onshape has no {path}: see Link::workspace_or_version"
        );
        let (mut limited, mut server, mut network) = (0u32, 0u32, 0u32);
        let (mut sign_ins, mut signed_in) = (0, UNIX_EPOCH);
        let mut asked_again = false;
        let group = format!("{}{}", self.host, endpoint_group(path));
        self.check()?;
        if method == "POST" {
            if let Some(reason) = self.item_limits.get(&(group.clone(), path.to_owned())) {
                return Err(reason.clone());
            }
        }
        loop {
            self.check()?;
            self.may_ask(path)?;
            if let Some(until) = self.holds.get(&group).copied() {
                if self.put_aside(until)? {
                    return Err(ASIDE.into());
                }
                let left = until.duration_since(self.clock.now()).unwrap_or_default();
                if left > SHORT && self.put_off.contains(&group) {
                    self.wait_aside(until, "the next request of this kind")?;
                } else {
                    self.pause(left)?;
                }
                if self.put_off.remove(&group) {
                    self.refill(&group);
                    self.waits += 1;
                }
            }
            let day = time::iso(self.clock.now())[..10].to_owned();
            if self.allowance_day != day {
                // A new day can bring a new allowance: one request shows what is left. The highest
                // number stays, or the little that is left would look like all there is.
                for (remaining, highest) in self.allowances.values_mut() {
                    *remaining = (*highest).max(1);
                }
                self.allowance_day = day.clone();
            }
            self.restore(&group);
            if self.wait_for_allowance {
                if let Some(until) = self.limits.rest(&group, self.clock.now()) {
                    self.tell_limits();
                    let waited = self.wait_allowance(until);
                    waited.inspect_err(|_| self.keep_off(&group))?;
                    self.refill(&group);
                    continue;
                }
            }
            // Onshape counts each kind of request by itself. In a real export some numbers were
            // full again within a minute (10 STEP exports) and others only fell for 17 minutes
            // (100 feature lists). The answer does not say which, so below the reserve first pause
            // and look again. Only when that does not help is it a long-term allowance.
            let low = self
                .allowances
                .get(&group)
                .and_then(|(remaining, highest)| {
                    let reason = if *remaining == 0 {
                        Some("Onshape's request allowance is used up. Try tomorrow to carry on where it stopped.")
                    } else if *remaining < reserve(*highest) {
                        Some("Onshape's request allowance for this account is nearly used up, so the export stopped and left the rest for your own work in Onshape.")
                    } else {
                        None
                    };
                    reason.map(|reason| (reason, *remaining))
                });
            if let Some((reason, left)) = low {
                if let Some(until) = self.limits.due(&group) {
                    let waited = self.sit_out_plan(&group, until);
                    waited.inspect_err(|_| self.keep_off(&group))?;
                    self.refill(&group);
                    continue;
                }
                let count = self.short_waits.entry(group.clone()).or_insert(0);
                let tried = *count;
                if let Some(seconds) = SHORT_WAITS.get(tried) {
                    *count += 1;
                    let pause = Duration::from_secs(*seconds);
                    let now = self.clock.now();
                    self.limits.planned(&group, now, now + pause, tried + 1);
                    self.short_pause(pause)?;
                    self.refill(&group);
                    continue;
                }
                if !self.wait_for_allowance {
                    return Err(format!("{LIMIT_REACHED}{reason}"));
                }
                *count += 1;
                let now = self.clock.now();
                // Refused before any number came: how long the break is can only be found out step by
                // step.
                let never_counted = self
                    .allowances
                    .get(&group)
                    .is_some_and(|(_, highest)| *highest <= 1);
                let left = if never_counted && self.refused.contains(&group) {
                    limits::SCARCE
                } else {
                    left
                };
                let wait = self.limits.step(&group, now, left, next_look(tried));
                self.limits.planned(&group, now, now + wait, tried + 1);
                self.tell_limits();
                self.note_break(self.limits.learned(&group));
                let waited = self.look_after(wait, tried);
                waited.inspect_err(|_| self.keep_off(&group))?;
                self.refill(&group);
                continue;
            }
            if let Some(last) = self.last {
                let elapsed = self.clock.monotonic().saturating_sub(last);
                self.sleep(self.interval().saturating_sub(elapsed))?;
            }
            loop {
                self.while_paused()?;
                if !self.disk_ready()? {
                    break;
                }
            }
            self.check()?;
            // A wait of another kind can be over by now.
            self.tell_limits();
            if let Some(file) = output.as_deref_mut() {
                file.restart()
                    .map_err(|e| format!("Could not save the download. Check free disk space and output folder permissions, then try again. ({e})"))?;
            }
            self.last = Some(self.clock.monotonic());
            self.requests += 1;
            let sent = self.clock.now();
            self.window_start.get_or_insert(sent);
            (self.events)(Event::Request {
                count: self.requests,
            });
            self.asking(doing(path, self.now.doing), network.max(server) + 1);
            let sent = self.clock.now();
            let result = if let Some(file) = output.as_deref_mut() {
                let mut file = Watched {
                    file,
                    now: self.now.clone(),
                    events: self.events,
                    clock: self.clock,
                    told: self.clock.monotonic(),
                };
                let result = self.transport.download_origin(
                    &format!("https://{}", self.host),
                    path,
                    &mut file,
                );
                self.now = file.now;
                result
            } else {
                self.transport.call_origin(
                    &format!("https://{}", self.host),
                    method,
                    path,
                    query,
                    body.clone(),
                    binary,
                )
            };
            self.check()?;
            let result = match result {
                // The browser shows its own error page: load Onshape's again before the next try.
                Ok(r) if self.wait_for_allowance && not_loaded(&r) => {
                    let _ = self.load_page();
                    Err("Failed to fetch".to_owned())
                }
                result => result,
            };
            let r = match result {
                Ok(r) => r,
                Err(e) if self.wait_for_allowance && browser_gone(&e) => {
                    self.reopen_browser()?;
                    continue;
                }
                Err(e) if network_error(&e, self.wait_for_allowance) => {
                    if network >= 3 {
                        if self.wait_for_allowance
                            && self.wait_out_outage(path, "No connection.")?
                        {
                            (server, network) = (0, 0);
                            continue;
                        }
                        return Err("Could not reach Onshape after three retries. Check your connection and try again.".into());
                    }
                    (self.events)(Event::Step {
                        text: format!(
                            "The connection to Onshape failed. Trying again in {} s.",
                            2u64.pow(network + 1)
                        ),
                    });
                    let wait = Duration::from_secs(2u64.pow(network + 1));
                    self.trying_again(wait);
                    self.sleep(wait)?;
                    network += 1;
                    continue;
                }
                Err(e) => return Err(public_diagnostic(&e)),
            };
            self.answered();
            if r.status == 429 || ((400..500).contains(&r.status) && limit_message(&r.text)) {
                let raw = raw_retry_after(r.retry_after.as_deref(), self.clock.now());
                if let Some(delay) = raw.filter(|d| *d > Duration::from_secs(900)) {
                    let reset = self
                        .clock
                        .now()
                        .checked_add(delay)
                        .unwrap_or(self.clock.now());
                    self.limits.told(&group, self.clock.now(), delay);
                    self.tell_limits();
                    if self.wait_for_allowance {
                        let waited =
                            self.wait_allowance(reset + Duration::from_secs(limits::MARGIN));
                        waited.inspect_err(|_| self.keep_off(&group))?;
                        continue;
                    }
                    return Err(format!("{LIMIT_REACHED}Onshape's request allowance for this account is used up until {}. (Onshape answered {})", time::iso(self.clock.now().checked_add(delay).unwrap_or(self.clock.now())), r.status));
                }
            }
            if (1..500).contains(&r.status) {
                self.outage_since = None;
            }
            let refused =
                r.status == 429 || (400..500).contains(&r.status) && limit_message(&r.text);
            if (1..500).contains(&r.status) && !refused {
                self.limits.given(&group, sent);
            }
            // Recorded here, checked before the next request to this endpoint group: the answer
            // just received is still used.
            if let Some(remaining) = r.remaining {
                let allowance = self
                    .allowances
                    .entry(group.clone())
                    .or_insert((remaining, remaining));
                let dropping_fast =
                    allowance.0.saturating_sub(remaining) >= 100.min(allowance.1 / 10).max(1);
                allowance.0 = remaining;
                allowance.1 = allowance.1.max(remaining);
                let back = remaining > 0 && remaining >= reserve(allowance.1);
                let tried = self.short_waits.get(&group).copied().unwrap_or(0);
                let numbers = *allowance;
                self.limits
                    .answered(&group, self.clock.now(), numbers, !back, tried);
                self.tell_limits();
                if back {
                    self.short_waits.remove(&group);
                }
                // A number that is low for a minute is no news for the person.
                let low = self
                    .short_waits
                    .get(&group)
                    .is_some_and(|tried| *tried >= SHORT_WAITS.len());
                (self.events)(Event::Allowance {
                    day,
                    remaining,
                    low,
                    dropping_fast: dropping_fast && low,
                });
            }
            if r.status == 0 {
                // The window is on another site (a company's single sign-on page) or between
                // pages: the person is signing in. Wait for it; this is not a refusal.
                if path == "/users/sessioninfo" {
                    return Ok(Some(String::new()));
                }
                self.wait_for_sign_in(false)?;
                continue;
            }
            if r.status == 404 && optional {
                return Ok(None);
            }
            // Said about one deleted or no longer shared tab, and about every tab when nobody is
            // signed in. Asking to sign in, or asking for the tab again, does not help in the first.
            if r.status == 403 && item_path(path) && says_missing(&r.text) {
                let answered = self.clock.monotonic();
                match self.sign_in_for_sure()? {
                    SignIn::In(id) if self.other_account(&id) => {
                        self.wait_for_sign_in(false)?;
                        continue;
                    }
                    SignIn::In(_) => {
                        // After a wait, the answer may be from before a new sign-in.
                        let waited = self.clock.monotonic().saturating_sub(answered);
                        if waited >= Duration::from_secs(20) && !asked_again {
                            asked_again = true;
                            continue;
                        }
                        return Err(missing_message(path, &self.account, r.status));
                    }
                    SignIn::Out => {}
                    SignIn::Unknown => {
                        return Err("Onshape could not provide the requested document or tab; try again later. (Onshape answered 403)".into());
                    }
                }
            }
            let over_limit = (400..500).contains(&r.status) && limit_message(&r.text);
            if matches!(r.status, 401 | 403) && !over_limit {
                // Session probes report signed-out state without recursively waiting.
                if path == "/users/sessioninfo" {
                    return Ok(Some(String::new()));
                }
                // Refused again right after signing in: no access. Later, after a wait, the
                // sign-in may have ended again.
                let since = self
                    .clock
                    .now()
                    .duration_since(signed_in)
                    .unwrap_or_default();
                if sign_ins == 5 || sign_ins > 0 && since < MINUTE {
                    self.no_access.insert(group);
                    return Err(refused_message(&self.account));
                }
                // The person is asked only when nobody is signed in, and when the browser cannot
                // sign in again with what it has saved.
                self.wait_for_sign_in(false)?;
                (sign_ins, signed_in) = (sign_ins + 1, self.clock.now());
                continue;
            }
            let untold = r.remaining.is_none()
                && raw_retry_after(r.retry_after.as_deref(), self.clock.now()).is_none();
            if (r.status == 429 || over_limit) && untold && self.wait_for_allowance {
                // Every look at a used-up limit is one more refusal, so they follow the same plan as
                // a number that ran out, with steps that grow.
                let allowance = self.allowances.entry(group.clone()).or_insert((0, 1));
                allowance.0 = 0;
                let numbers = *allowance;
                let tried = self.short_waits.get(&group).copied().unwrap_or(0);
                self.limits
                    .answered(&group, self.clock.now(), numbers, true, tried);
                self.refused.insert(group.clone());
                continue;
            }
            if self.refused.remove(&group) && r.remaining.is_none() {
                if let Some((remaining, highest)) = self.allowances.remove(&group) {
                    let tried = self.short_waits.remove(&group).unwrap_or(0);
                    self.limits.answered(
                        &group,
                        self.clock.now(),
                        (remaining, highest),
                        false,
                        tried,
                    );
                    self.limits.without_number(&group);
                }
            }
            if r.status == 429 || over_limit {
                let delay = retry_after(r.retry_after.as_deref(), limited, self.clock.now());
                self.holds.insert(group.clone(), self.clock.now() + delay);
                limited = limited.saturating_add(1);
                if self.put_aside(self.clock.now() + delay)? {
                    if raw_retry_after(r.retry_after.as_deref(), self.clock.now()).is_some() {
                        self.put_off.insert(group.clone());
                    }
                    return Err(ASIDE.into());
                }
                (self.events)(Event::Paused {
                    until: time::iso(self.clock.now() + delay),
                });
                self.waiting("onshape", Some(self.clock.now() + delay));
                self.pause(delay)?;
                self.waiting("", None);
                self.pauses += usize::from(delay >= MINUTE);
                // The time Onshape gave wins over what is planned from the numbers.
                if raw_retry_after(r.retry_after.as_deref(), self.clock.now()).is_some() {
                    self.refill(&group);
                }
                continue;
            }
            limited = 0;
            if (500..600).contains(&r.status) && server < 2 {
                // Wait at least as long as the server asks. A very long wait is not worth holding
                // the export for: the item fails below and a later run gets it.
                let backoff = Duration::from_secs(2u64.pow(server + 1));
                let asked =
                    raw_retry_after(r.retry_after.as_deref(), self.clock.now()).unwrap_or_default();
                if asked <= Duration::from_secs(900) {
                    if asked > backoff {
                        (self.events)(Event::Step {
                            text: format!(
                                "Onshape is not available right now. Trying again in {} s.",
                                asked.as_secs()
                            ),
                        });
                    }
                    self.trying_again(asked.max(backoff));
                    self.pause(asked.max(backoff))?;
                    server += 1;
                    continue;
                }
            }
            if (500..600).contains(&r.status) {
                if self.wait_for_allowance
                    && self.wait_out_outage(path, "Onshape is not available.")?
                {
                    (server, network) = (0, 0);
                    continue;
                }
                return Err(format!(
                    "Onshape is unavailable{}. Try again later. (Onshape answered {})",
                    if server == 2 {
                        " after two retries"
                    } else {
                        ""
                    },
                    r.status
                ));
            }
            if r.status == 404 {
                // Onshape answers 404 for a wrong link, a deleted document, and one not shared
                // with this account alike, so the message cannot claim one cause.
                return Err(missing_message(path, &self.account, r.status));
            }
            if !(200..300).contains(&r.status) {
                return Err(format!("Onshape could not provide the requested document or tab; try again later. (Onshape answered {})", r.status));
            }
            // An empty answer about the session means signed out: the window may be closed again.
            if path != SESSION || !r.text.trim().is_empty() {
                self.restarts = 0;
            }
            if method == "POST" && limits::makes_files(&group) {
                self.made = Some((group, path.to_owned()));
            }
            return Ok(Some(r.text));
        }
    }
    pub(crate) fn wait_for_sign_in(&mut self, mut announced: bool) -> Result<(), String> {
        let (mut looks, mut tries) = (0, 0);
        let began = self.clock.now();
        loop {
            looks += 1;
            let body = match self.text("GET", "/users/sessioninfo", "", None) {
                Ok(body) => body,
                Err(e) if self.wait_for_allowance && !ends_run(&e) => {
                    self.try_later(&mut tries, &e)?;
                    continue;
                }
                Err(e) => return Err(e),
            };
            // Every document would look missing to another account.
            let other = self.other_account(&account_id(&body));
            if !other && !body.trim().is_empty() {
                self.account = account_label(&body);
                self.user_id = account_id(&body);
                if self.first_user.is_none() {
                    self.first_user.clone_from(&self.user_id);
                }
                // A wait like any other: the list of documents may have changed meanwhile.
                let waited = self.clock.now().duration_since(began).unwrap_or_default();
                self.pauses += usize::from(waited >= MINUTE);
                self.signed_in_again();
                if announced {
                    self.waiting("", None);
                }
                return Ok(());
            }
            if !announced {
                if !other && self.sign_in_again()? {
                    continue;
                }
                self.announce_sign_in();
                announced = true;
            }
            // Another account came or went, or an outage or a wait for the disk in between is over and
            // the sign-in is still missing.
            let cause = if other {
                "other_account"
            } else {
                self.sign_in_cause
            };
            if self.waits_for.get() != cause {
                self.waiting(cause, None);
            }
            // Often for the first 10 minutes. Then the person is away.
            self.sleep(Duration::from_secs(if looks < 120 { 5 } else { 30 }))?;
        }
    }
    pub fn text(&mut self, m: &str, p: &str, q: &str, b: Option<Value>) -> Result<String, String> {
        Ok(self.call(m, p, q, b, false, false)?.unwrap_or_default())
    }
    pub fn json(&mut self, m: &str, p: &str, q: &str, b: Option<Value>) -> Result<Value, String> {
        serde_json::from_str(&self.text(m, p, q, b)?)
            .map_err(|_| "Onshape sent an answer that could not be read. Try again later.".into())
    }
}
const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3600);
/// Pauses in seconds, one after the other, while the number Onshape sends stays below the reserve.
pub(crate) const SHORT_WAITS: [u64; 3] = [65, 65, 300];
/// Not a wait: files that were open before the disk went away have to be opened again.
pub(crate) const DISK_BACK: &str = "disk_back";
/// The kind of a wait for the disk, and what the person can do.
fn disk_words(reason: &str) -> (&'static str, String) {
    let on = "Nothing is asked of Onshape meanwhile, and the export goes on by itself.";
    if reason == disk::FULL {
        let text = format!(
            "The output disk is full. Free some space, about {} or more, to go on. {on}",
            disk::room()
        );
        ("disk_full", text)
    } else if reason == disk::UNWRITABLE {
        let text = format!(
            "Nothing can be written into the output folder. Check that the disk is not locked and that you may write into the folder. {on}"
        );
        ("disk_unwritable", text)
    } else if disk::silent() {
        let text = format!(
            "The output folder does not answer. Check the disk, or the connection to the network folder, to go on. {on}"
        );
        ("disk_gone", text)
    } else {
        let text = format!(
            "The output folder is not there. Connect the disk or network folder again to go on. {on}"
        );
        ("disk_gone", text)
    }
}
/// After those, with much left, look again every 20 minutes, and after 6 hours every hour: Onshape
/// does not say when a number is full again. A look costs one request, so see [`limits`] for the
/// steps when little is left or the length has been learned.
fn next_look(tried: usize) -> Duration {
    MINUTE
        * if tried < SHORT_WAITS.len() + 18 {
            20
        } else {
            60
        }
}
/// What is left for the person's own work in Onshape: a tenth of the highest number seen, at most
/// 100. Of a small number at least 2, so that the export slows down before Onshape refuses.
pub(crate) fn reserve(highest: u64) -> u64 {
    (highest / 10).min(100).max((highest / 2).min(2))
}
/// A longer wait for a limit of one kind lets the rest of the export go on.
const SHORT: Duration = Duration::from_secs(300);
/// Start of the error that hands a long wait back: see [`Fetcher::others_from`]. It never leaves
/// the export.
const ASIDE: &str = "ASIDE: ";
pub(crate) const SESSION: &str = "/users/sessioninfo";
/// The text of a status 0 answer when the browser could not load Onshape's page at all.
pub(crate) const NOT_LOADED: &str = "page not loaded";
/// Starts of the messages that end a run: the item in progress is not at fault.
pub(crate) const WINDOW_CLOSED: &str = "The browser window was closed";

/// Whether the error is about the whole run (a limit or the browser).
pub(crate) fn ends_run(error: &str) -> bool {
    [LIMIT_REACHED, WINDOW_CLOSED, ASIDE]
        .iter()
        .any(|start| error.starts_with(start))
}

/// Whether Onshape failed to answer this request at all, also inside an assembly's or drawing's
/// message.
pub(crate) fn server_fault(error: &str) -> bool {
    error.contains("Onshape is unavailable") || error.contains("Could not reach Onshape")
}

/// Answers that must not be asked about again soon.
pub(crate) fn payment_or_permission(error: &str) -> bool {
    error.contains("(Onshape answered 402)")
        || error.contains("(Onshape answered 403)")
        || error.contains("refused access")
}

pub(crate) fn browser_gone(error: &str) -> bool {
    error.starts_with(WINDOW_CLOSED) || error.starts_with("The Onshape tab was closed")
}

fn not_loaded(r: &Response) -> bool {
    r.status == 0 && r.text == NOT_LOADED
}

/// waiting: also count a connection that went quiet or broke halfway through an answer.
fn network_error(error: &str, waiting: bool) -> bool {
    error.contains("Failed to fetch")
        || error.contains("NetworkError")
        || waiting
            && (error.contains("TypeError: network error")
                || error.contains("Onshape stopped sending data"))
}

/// Start of the message for a 404; also how [`Summary`] recognizes it.
pub(crate) const NOT_FOUND: &str = "Onshape couldn't find this document";

/// " (Name)" from a sessioninfo answer, or empty when it has no usable name.
fn account_label(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["name"].as_str().map(|name| name.trim().to_owned()))
        .filter(|name| {
            !name.is_empty() && name.chars().count() <= 100 && !name.chars().any(char::is_control)
        })
        .map(|name| format!(" ({name})"))
        .unwrap_or_default()
}

/// The account's id from a sessioninfo answer, when it has one.
fn account_id(body: &str) -> Option<String> {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["id"].as_str().map(|id| id.trim().to_owned()))
        .filter(|id| !id.is_empty())
}

/// What an answer to [`SESSION`] says.
enum SignIn {
    /// Somebody is signed in: the id of the account, when Onshape sent one.
    In(Option<String>),
    Out,
    /// No answer, a fault, or a limit.
    Unknown,
}
fn sign_in(answer: &Result<Response, String>) -> SignIn {
    match answer {
        Ok(r) if (400..500).contains(&r.status) && limit_message(&r.text) => SignIn::Unknown,
        Ok(r) if matches!(r.status, 401 | 403) => SignIn::Out,
        Ok(r) if matches!(r.status, 200 | 204) && r.text.trim().is_empty() => SignIn::Out,
        Ok(r) if r.status == 200 => match serde_json::from_str::<Value>(&r.text) {
            Ok(Value::Object(_)) => SignIn::In(account_id(&r.text)),
            _ => SignIn::Unknown,
        },
        _ => SignIn::Unknown,
    }
}

/// Whether the request is about one document or something in it, not about the account.
fn item_path(path: &str) -> bool {
    path.starts_with("/documents/") || path.contains("/d/")
}

/// Onshape's answer for something that was deleted or is no longer shared, sent as a 403. Compared
/// whole, so that a notice about the account or a limit is never taken for it.
fn says_missing(body: &str) -> bool {
    serde_json::from_str::<Value>(body).is_ok_and(|v| {
        v["message"] == "Resource does not exist, or you do not have permission to access it."
    })
}

fn missing_message(path: &str, account: &str, status: u16) -> String {
    let (what, deleted) = if path.starts_with("/documents/") {
        ("", "the document may have been deleted")
    } else {
        (" or tab", "the document or tab may have been deleted")
    };
    format!(
        "{NOT_FOUND}{what}. The link may be wrong, {deleted}, or it isn't shared with the Onshape \
         account you're signed in as{account}. Open the link in a browser to check. (Onshape answered {status})"
    )
}

pub(crate) fn refused_message(account: &str) -> String {
    format!(
        "Onshape refused access to this document: the Onshape account you're signed in as{account} \
         has no access to it. Ask the owner to share it with that account, or sign in with one that has access."
    )
}

pub fn retry_after(value: Option<&str>, consecutive: u32, now: SystemTime) -> Duration {
    if let Some(s) = value {
        if let Ok(n) = s.trim().parse::<u64>() {
            return Duration::from_secs(n.clamp(1, 3600));
        }
        if let Some(t) = http_date(s) {
            return t
                .duration_since(now)
                .unwrap_or_default()
                .clamp(Duration::from_secs(1), Duration::from_secs(3600));
        }
    }
    Duration::from_secs(
        60u64
            .saturating_mul(2u64.saturating_pow(consecutive))
            .min(3600),
    )
}
fn http_date(s: &str) -> Option<SystemTime> {
    let p: Vec<_> = s.split_whitespace().collect();
    if p.len() != 6 || p[5] != "GMT" {
        return None;
    }
    let d = p[1].parse::<i64>().ok()?;
    let m = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|x| *x == p[2])? as i64
        + 1;
    let mut y = p[3].parse::<i64>().ok()?;
    let h: Vec<_> = p[4]
        .split(':')
        .map(str::parse::<i64>)
        .collect::<Result<_, _>>()
        .ok()?;
    if h.len() != 3
        || !(1..=31).contains(&d)
        || !(1970..=9999).contains(&y)
        || !(0..=23).contains(&h[0])
        || !(0..=59).contains(&h[1])
        || !(0..=59).contains(&h[2])
    {
        return None;
    }
    y -= i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yy = y - era * 400;
    let mp = m + if m > 2 { -3 } else { 9 };
    let days = era * 146097 + yy * 365 + yy / 4 - yy / 100 + (153 * mp + 2) / 5 + d - 1 - 719468;
    let seconds = days * 86400 + h[0] * 3600 + h[1] * 60 + h[2];
    if seconds < 0 {
        return None;
    }
    Some(UNIX_EPOCH + Duration::from_secs(seconds as u64))
}

pub(crate) fn limit_message(body: &str) -> bool {
    let body = body.to_lowercase();
    ["too many", "rate limit", "limit exceeded"]
        .iter()
        .any(|phrase| body.contains(phrase))
}

pub const LIMIT_REACHED: &str = "LIMIT_REACHED: ";
pub(crate) fn raw_retry_after(value: Option<&str>, now: SystemTime) -> Option<Duration> {
    let s = value?.trim();
    s.parse::<u64>()
        .ok()
        .map(Duration::from_secs)
        .or_else(|| http_date(s).map(|t| t.duration_since(now).unwrap_or_default()))
}
/// The kind of request: its path without ids. That of a version is the same kind as that of a
/// workspace, so a limit on one is taken to be one on both.
pub(crate) fn endpoint_group(path: &str) -> String {
    let mut previous = "";
    path.split('/')
        .map(|part| {
            let id = matches!(
                previous,
                "d" | "w" | "v" | "m" | "e" | "documents" | "translations" | "externaldata"
            );
            previous = part;
            if id {
                "*"
            } else if part == "v" {
                "w"
            } else {
                part
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}
/// Why a translation was given up. The leading space lets it follow the sentence that names the item.
pub(crate) const TRANSLATION_TIMED_OUT: &str =
    " Translation timed out after 10 minutes. Try again.";
/// Only the message of [`translation_failure`] says this. A refused request says it differently.
const WITHIN_A_DAY: &str = "Onshape resets it within a day. ";

/// How the message ends when Onshape ran a translation and it failed.
pub(crate) const TRANSLATION_FAILED: &str = "(Onshape answered FAILED)";

pub(crate) fn translation_failure(job: &Value) -> String {
    let reason = job["failureReason"].as_str().unwrap_or("");
    let diagnostic = public_diagnostic(reason);
    if limit_message(reason) || reason.to_lowercase().contains("limit") {
        format!("{LIMIT_REACHED}Onshape's request allowance for this account is used up for now; {WITHIN_A_DAY}{diagnostic}")
    } else {
        format!(
            "{diagnostic} (Onshape answered {})",
            public_diagnostic(job["requestState"].as_str().unwrap_or("unknown"))
        )
    }
}

/// Whether a translation failed with a text about a limit: the account's, or this item's size.
pub(crate) fn translation_limit(error: &str) -> bool {
    error.starts_with(LIMIT_REACHED) && error.contains(WITHIN_A_DAY)
}

/// What the text of a limit that a translation failed with says about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LimitText {
    /// This item is too large or takes too long.
    Item,
    /// The account's, for a day. Also when it names only a number of requests: Onshape's limits on
    /// files are those of a day. One of a month or a year is looked at again once a day.
    Day,
    /// It names a shorter time.
    Shorter,
    Unclear,
}
impl LimitText {
    /// `error`: the message of [`translation_failure`]. Which words Onshape uses is not known from
    /// a real export, so whatever is not plain is [`LimitText::Unclear`].
    fn of(error: &str) -> Self {
        let reason = error.split_once(WITHIN_A_DAY).map_or(error, |(_, r)| r);
        let reason = reason.to_lowercase();
        let words: Vec<&str> = reason
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        let has = |any: &[&str]| words.iter().any(|word| any.contains(word));
        let pair = |first: &str, second: &str| {
            words
                .windows(2)
                .any(|two| two[0] == first && two[1].starts_with(second))
        };
        let day = ["daily", "day", "days", "today", "tomorrow", "24h"];
        let longer = [
            "weekly", "week", "monthly", "month", "yearly", "year", "annual",
        ];
        if has(&day) || has(&longer) || pair("24", "hour") {
            Self::Day
        } else if pair("time", "limit")
            || has(&[
                "size",
                "large",
                "big",
                "complex",
                "complexity",
                "memory",
                "faces",
                "edges",
                "bodies",
                "triangles",
                "parts",
                "instances",
            ])
        {
            Self::Item
        } else if ["second", "minute", "hour"]
            .iter()
            .any(|unit| words.iter().any(|word| word.starts_with(unit)))
        {
            Self::Shorter
        } else if has(&["request", "requests", "rate", "quota", "allowance"]) {
            Self::Day
        } else {
            Self::Unclear
        }
    }
}

/// The message of [`translation_failure`] for a limit of this item only.
pub(crate) fn item_limit(error: &str, waited: bool) -> String {
    let reason = error.split_once(WITHIN_A_DAY).map_or("", |(_, r)| r);
    let what = if waited {
        "Onshape still reported a limit for this item after a wait."
    } else {
        "Onshape reported a limit for this item but answers other requests."
    };
    format!("{what} {reason}").trim_end().to_owned()
}

/// Remote diagnostics can contain echoed headers and signed URLs. Suppress the entire
/// diagnostic when it contains credential material: partial masking risks leaving a
/// second cookie or a URL signature behind. Keep ordinary geometry errors useful.
fn public_diagnostic(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    if [
        "cookie",
        "authorization",
        "api_key",
        "api-key",
        "apikey",
        "token",
        "signature",
        "https://",
        "http://",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        "Onshape's error text was left out because it may contain sign-in details.".into()
    } else {
        text.to_owned()
    }
}

/// Whether the cause lies in this document or tab, so the next one may well work. Anything else,
/// unknown messages too, counts toward the stop after five: going on could use up the allowance.
/// An assembly's or drawing's message wraps the cause, so look inside it.
pub(crate) fn only_this_item(error: &str) -> bool {
    error.ends_with(TRANSLATION_FAILED)
        || error.contains(NOT_FOUND)
        || [404, 410, 422]
            .iter()
            .any(|status| error.ends_with(&format!("(Onshape answered {status})")))
        || [
            "refused access to this document",
            "The selected tab is no longer available",
            "sent a feature list this app cannot read",
            "sent an empty STEP file",
            "saving drawings is turned off",
            "sent a damaged PDF file",
            "returned an empty PDF file",
            "The document changed while it was being exported",
            TRANSLATION_TIMED_OUT.trim_start(),
            "reported a limit for this item",
        ]
        .iter()
        .any(|text| error.contains(text))
}

#[cfg(test)]
mod carry_on_tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct TestClock {
        now: Cell<SystemTime>,
        jump: Cell<Option<Duration>>,
        cancel: Option<Arc<AtomicBool>>,
    }
    impl Clock for TestClock {
        fn now(&self) -> SystemTime {
            self.now.get()
        }
        fn sleep(&self, d: Duration) {
            self.now.set(match self.jump.take() {
                Some(jump) if jump.is_zero() => self.now.get() - Duration::from_secs(50),
                Some(jump) => self.now.get() + jump,
                None => self.now.get() + d,
            });
            if let Some(cancel) = &self.cancel {
                cancel.store(true, Ordering::Relaxed);
            }
        }
    }
    struct Replies {
        clock: std::rc::Rc<TestClock>,
        times: Vec<SystemTime>,
        replies: std::collections::VecDeque<Response>,
    }
    impl Transport for Replies {
        fn call(
            &mut self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<Value>,
            _: bool,
        ) -> Result<Response, String> {
            self.times.push(self.clock.now());
            Ok(self.replies.pop_front().expect("unexpected request"))
        }
    }
    fn reply(status: u16, delay: Option<&str>) -> Response {
        Response {
            status,
            text: "{}".into(),
            retry_after: delay.map(str::to_owned),
            remaining: None,
        }
    }
    fn clock(jump: Option<Duration>, cancel: Option<Arc<AtomicBool>>) -> std::rc::Rc<TestClock> {
        std::rc::Rc::new(TestClock {
            now: Cell::new(UNIX_EPOCH),
            jump: Cell::new(jump),
            cancel,
        })
    }

    #[test]
    fn waits_continue_only_after_reset_including_clock_jump() {
        for jump in [None, Some(Duration::ZERO), Some(Duration::from_secs(5000))] {
            let clock = clock(jump, None);
            let mut transport = Replies {
                clock: clock.clone(),
                times: vec![],
                replies: vec![
                    reply(429, Some("1000")),
                    reply(200, None),
                    reply(429, Some("1000")),
                    reply(200, None),
                ]
                .into(),
            };
            let observed = RefCell::new(Vec::new());
            let events = |e| observed.borrow_mut().push(e);
            let mut f = Fetcher::new(
                &mut transport,
                clock.as_ref(),
                &events,
                Arc::new(AtomicBool::new(false)),
                Duration::ZERO,
            );
            f.wait_for_allowance = true;
            f.total_items = Some(10);
            f.call("GET", "/documents", "", None, false, false).unwrap();
            f.saved_items = 2;
            f.call("GET", "/documents", "", None, false, false).unwrap();
            drop(f);
            assert!(transport.times[1] >= UNIX_EPOCH + Duration::from_secs(1005));
            assert!(transport.times[3] >= transport.times[2] + Duration::from_secs(1005));
            let texts: Vec<_> = observed
                .into_inner()
                .into_iter()
                .filter_map(|e| match e {
                    Event::Step { text } => Some(text),
                    _ => None,
                })
                .collect();
            assert!(!texts[0].contains("Done around"));
            assert!(texts[1].contains("Done around"));
        }
    }

    #[test]
    fn stop_during_wait_sends_no_more_requests() {
        let cancel = Arc::new(AtomicBool::new(false));
        let clock = clock(None, Some(cancel.clone()));
        let mut transport = Replies {
            clock: clock.clone(),
            times: vec![],
            replies: vec![reply(429, Some("1000"))].into(),
        };
        let mut f = Fetcher::new(
            &mut transport,
            clock.as_ref(),
            &|_| {},
            cancel,
            Duration::ZERO,
        );
        f.wait_for_allowance = true;
        assert_eq!(
            f.call("GET", "/documents", "", None, false, false)
                .unwrap_err(),
            "Export stopped."
        );
        drop(f);
        assert_eq!(transport.times.len(), 1);
    }

    #[test]
    fn the_text_of_a_limit_says_whose_it_is() {
        for (reason, says) in [
            ("Daily limit reached", LimitText::Day),
            (
                "Export limit reached, try again in 24 hours",
                LimitText::Day,
            ),
            ("Limit of 100 a day exceeded", LimitText::Day),
            ("Too many requests for this part", LimitText::Day),
            ("Annual limit reached", LimitText::Day),
            ("The limit of this month is reached", LimitText::Day),
            ("Rate limit exceeded", LimitText::Day),
            ("Size limit reached", LimitText::Item),
            ("Request size limit exceeded", LimitText::Item),
            ("Too many faces", LimitText::Item),
            ("The time limit of 10 minutes was exceeded", LimitText::Item),
            ("Hourly limit reached", LimitText::Shorter),
            ("Rate limit exceeded, wait 30 seconds", LimitText::Shorter),
            ("Limit reached", LimitText::Unclear),
            // What is said instead of a text with an address in it.
            (
                "Limit reached, see https://example.com/daily",
                LimitText::Unclear,
            ),
        ] {
            let job = json!({"requestState": "FAILED", "failureReason": reason});
            let error = translation_failure(&job);
            assert!(translation_limit(&error), "{reason}");
            assert_eq!(LimitText::of(&error), says, "{reason}");
        }
    }

    #[test]
    fn a_refusal_without_a_time_is_retried_after_a_minute_as_before() {
        let clock = clock(None, None);
        let mut transport = Replies {
            clock: clock.clone(),
            times: vec![],
            replies: vec![reply(429, None), reply(200, None)].into(),
        };
        let mut f = Fetcher::new(
            &mut transport,
            clock.as_ref(),
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        f.wait_for_allowance = true;
        f.call("GET", "/documents", "", None, false, false).unwrap();
        assert_eq!(f.waits, 0);
        drop(f);
        assert!(transport.times[1] >= UNIX_EPOCH + Duration::from_secs(60));
        assert!(transport.times[1] < UNIX_EPOCH + Duration::from_secs(120));
    }

    #[test]
    fn a_limit_that_is_back_during_a_longer_wait_is_told() {
        const STEP: &str = "cad.onshape.com/partstudios/d/*/w/*/e/*/export/step";
        let clock = clock(None, None);
        let mut transport = Replies {
            clock: clock.clone(),
            times: vec![],
            replies: Default::default(),
        };
        let told = RefCell::new(Vec::new());
        let events = |event| {
            if let Event::Limits(limits) = event {
                told.borrow_mut().push((clock.now(), limits[0].used_up));
            }
        };
        let mut f = Fetcher::new(
            &mut transport,
            clock.as_ref(),
            &events,
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        f.limits.answered(STEP, UNIX_EPOCH, (0, 10), true, 0);
        f.limits.told(STEP, UNIX_EPOCH, HOUR);
        f.tell_limits();
        // Something else has to wait for 3 hours. The STEP files are back after 1 hour and the 10
        // minutes that are added to each wait, and the page is told within the next minute.
        f.wait_until(UNIX_EPOCH + 3 * HOUR, "").unwrap();
        let told = told.borrow();
        assert_eq!(told.len(), 2, "{told:?}");
        assert_eq!(told[0], (UNIX_EPOCH, true));
        assert!(!told[1].1);
        let back = UNIX_EPOCH + HOUR + 10 * MINUTE;
        assert!(told[1].0 >= back && told[1].0 <= back + 2 * MINUTE);
    }

    /// Numbers from a real export that were full again within about a minute.
    struct PerMinute {
        clock: std::rc::Rc<TestClock>,
        used: std::collections::HashMap<&'static str, (Duration, u64)>,
        fewest: u64,
        /// Requests the person sends beside each one of the export.
        others: u64,
    }
    impl Transport for PerMinute {
        fn call(
            &mut self,
            _: &str,
            path: &str,
            _: &str,
            _: Option<Value>,
            _: bool,
        ) -> Result<Response, String> {
            let (kind, limit) = [
                ("/export/step", 10),
                ("/assemblies/", 10),
                ("/currentmicroversion", 400),
                ("/translations/", 240),
            ]
            .into_iter()
            .find(|(kind, _)| path.contains(kind))
            .unwrap_or(("other", 3000));
            let now = self.clock.monotonic();
            let (start, used) = self.used.entry(kind).or_insert((now, 0));
            if now - *start >= MINUTE {
                (*start, *used) = (now, 0);
            }
            *used += 1 + self.others;
            assert!(*used <= limit, "{used} of {limit} requests for {path}");
            self.fewest = self.fewest.min(limit - *used);
            Ok(Response {
                remaining: Some(limit - *used),
                ..reply(200, None)
            })
        }
    }

    #[test]
    fn numbers_that_are_full_again_after_a_minute_never_cost_a_day() {
        for (wait, others, interval) in [
            (true, 0, 0),
            (false, 0, 0),
            (true, 0, 2),
            (true, 1, 2),
            (false, 1, 2),
        ] {
            let clock = clock(None, None);
            let mut transport = PerMinute {
                clock: clock.clone(),
                used: Default::default(),
                fewest: u64::MAX,
                others,
            };
            let observed = RefCell::new(Vec::new());
            let events = |e| observed.borrow_mut().push(e);
            let mut f = Fetcher::new(
                &mut transport,
                clock.as_ref(),
                &events,
                Arc::new(AtomicBool::new(false)),
                Duration::from_secs(interval),
            );
            f.wait_for_allowance = wait;
            // 60 assemblies and 60 small Part Studios.
            for path in [
                "/assemblies/d/a/w/b/e/c/translations",
                "/partstudios/d/a/w/b/e/c/export/step",
            ] {
                for _ in 0..60 {
                    f.call("POST", path, "", None, false, false).unwrap();
                    for _ in 0..3 {
                        f.call("GET", "/translations/t", "", None, false, false)
                            .unwrap();
                    }
                    f.call(
                        "GET",
                        "/documents/d/a/w/b/currentmicroversion",
                        "",
                        None,
                        false,
                        false,
                    )
                    .unwrap();
                }
            }
            assert_eq!(f.waits, 0);
            drop(f);
            // At most 9 of 10 in a minute, and 5 when the person uses as many.
            let most = Duration::from_secs(if others == 0 { 20 * 66 } else { 50 * 66 });
            assert!(clock.monotonic() <= most, "{:?}", clock.monotonic());
            // Only a run at full speed, or one beside the person, comes near a limit.
            assert_eq!(transport.fewest <= 2, interval == 0 || others > 0);
            assert!(!observed.borrow().iter().any(|event| matches!(
                event,
                Event::Allowance { low: true, .. }
                    | Event::Allowance {
                        dropping_fast: true,
                        ..
                    }
            )));
        }
    }

    #[test]
    fn a_paused_export_asks_nothing_until_it_is_resumed_or_stopped() {
        for stop in [false, true] {
            let pause = Arc::new(AtomicBool::new(false));
            let cancel = Arc::new(AtomicBool::new(false));
            /// Resumes, or stops, after an hour of pause.
            struct Person(Cell<Duration>, Arc<AtomicBool>, Arc<AtomicBool>, bool);
            impl Clock for Person {
                fn now(&self) -> SystemTime {
                    UNIX_EPOCH + self.0.get()
                }
                fn monotonic(&self) -> Duration {
                    self.0.get()
                }
                fn sleep(&self, d: Duration) {
                    self.0.set(self.0.get() + d);
                    if self.0.get() >= Duration::from_secs(3600) {
                        if self.3 {
                            self.2.store(true, Ordering::Relaxed);
                        } else {
                            self.1.store(false, Ordering::Relaxed);
                        }
                    }
                }
            }
            let clock = Person(Cell::default(), pause.clone(), cancel.clone(), stop);
            struct Count(usize);
            impl Transport for Count {
                fn call(
                    &mut self,
                    _: &str,
                    _: &str,
                    _: &str,
                    _: Option<Value>,
                    _: bool,
                ) -> Result<Response, String> {
                    self.0 += 1;
                    Ok(reply(200, None))
                }
            }
            let mut transport = Count(0);
            let mut f = Fetcher::new(
                &mut transport,
                &clock,
                &|_| {},
                cancel.clone(),
                Duration::ZERO,
            );
            f.pause_request = Some(pause.clone());
            f.call("GET", "/documents", "", None, false, false).unwrap();
            pause.store(true, Ordering::Relaxed);
            let result = f.call("GET", "/documents", "", None, false, false);
            drop(f);
            assert!(clock.monotonic() >= Duration::from_secs(3600));
            assert_eq!(result.is_err(), stop);
            assert_eq!(transport.0, if stop { 1 } else { 2 });
        }
    }

    #[test]
    fn a_new_pace_applies_from_the_next_request() {
        let clock = clock(None, None);
        let mut transport = Replies {
            clock: clock.clone(),
            times: vec![],
            replies: (0..5).map(|_| reply(200, None)).collect(),
        };
        let live = Arc::new(std::sync::atomic::AtomicU64::new(2000));
        let mut f = Fetcher::new(
            &mut transport,
            clock.as_ref(),
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            Duration::from_secs(1),
        );
        f.live_interval = Some(live.clone());
        for pace in [2000, 2000, 6000, 6000, 2000] {
            live.store(pace, Ordering::Relaxed);
            f.call("GET", "/documents", "", None, false, false).unwrap();
        }
        drop(f);
        let seconds: Vec<_> = transport
            .times
            .iter()
            .map(|t| t.duration_since(UNIX_EPOCH).unwrap().as_secs())
            .collect();
        assert_eq!(seconds, [0, 2, 8, 14, 16]);
    }

    #[test]
    fn waits_that_bring_nothing_never_end_the_export() {
        let clock = clock(None, None);
        let mut transport = Replies {
            clock: clock.clone(),
            times: vec![],
            replies: (0..5)
                .map(|_| reply(429, Some("1000")))
                .chain([reply(200, None)])
                .collect(),
        };
        let mut f = Fetcher::new(
            &mut transport,
            clock.as_ref(),
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        f.wait_for_allowance = true;
        f.call("GET", "/documents", "", None, false, false).unwrap();
        assert_eq!(f.waits, 5);
        assert!(clock.now() >= UNIX_EPOCH + Duration::from_secs(5 * 1005));
    }

    #[test]
    fn a_limit_with_much_left_is_looked_at_every_20_minutes_until_it_is_back() {
        let clock = clock(None, None);
        let left = |n| Response {
            remaining: Some(n),
            ..reply(200, None)
        };
        let mut transport = Replies {
            clock: clock.clone(),
            times: vec![],
            // The short pauses come first, and again after each time there was enough.
            replies: [1000, 50, 50, 50, 50, 50, 1000, 50, 1000].map(left).into(),
        };
        let mut f = Fetcher::new(
            &mut transport,
            clock.as_ref(),
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        f.wait_for_allowance = true;
        for saved in 0..9 {
            f.saved_items = saved;
            f.call("GET", "/documents", "", None, false, false).unwrap();
        }
        assert_eq!(f.waits, 2);
        drop(f);
        let times = &transport.times;
        let short = Duration::from_secs(65 + 65 + 300);
        assert_eq!(times[4], UNIX_EPOCH + short);
        assert_eq!(times[5], UNIX_EPOCH + short + MINUTE * 20);
        assert_eq!(times[6], UNIX_EPOCH + short + MINUTE * 40);
        assert_eq!(times[8], times[7] + Duration::from_secs(65));
    }

    #[test]
    fn a_limit_that_stays_low_for_days_never_ends_the_export() {
        let clock = clock(None, None);
        // Full again after three days.
        struct Days(std::rc::Rc<TestClock>, usize, usize);
        impl Transport for Days {
            fn call(
                &mut self,
                _: &str,
                _: &str,
                _: &str,
                _: Option<Value>,
                _: bool,
            ) -> Result<Response, String> {
                self.1 += 1;
                let full = self.1 == 1 || self.0.monotonic() >= Duration::from_secs(3 * 24 * 3600);
                self.2 += usize::from(full);
                Ok(Response {
                    remaining: Some(if full { 100 } else { 3 }),
                    ..reply(200, None)
                })
            }
        }
        let mut transport = Days(clock.clone(), 0, 0);
        let observed = RefCell::new((0, 0));
        let events = |e| match e {
            Event::LongBreak => observed.borrow_mut().0 += 1,
            Event::Error { .. } => observed.borrow_mut().1 += 1,
            _ => {}
        };
        let mut f = Fetcher::new(
            &mut transport,
            clock.as_ref(),
            &events,
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        f.wait_for_allowance = true;
        while clock.monotonic() < Duration::from_secs(3 * 24 * 3600) {
            f.call("GET", "/documents", "", None, false, false).unwrap();
        }
        f.call("GET", "/documents", "", None, false, false).unwrap();
        drop(f);
        assert_eq!(*observed.borrow(), (1, 0));
        // 3 left: after the quick ones, one look every 4 hours.
        assert!((20..30).contains(&transport.1), "{}", transport.1);
    }

    #[test]
    fn stopping_at_the_reserve_keeps_the_reserve() {
        let left = |n| Response {
            remaining: Some(n),
            ..reply(200, None)
        };
        for wait in [true, false] {
            let clock = clock(None, None);
            let mut transport = Replies {
                clock: clock.clone(),
                times: vec![],
                replies: [1000, 50, 50, 50, 50, 50, 1000, 999].map(left).into(),
            };
            let observed = RefCell::new(Vec::new());
            let events = |e| observed.borrow_mut().push(e);
            let mut f = Fetcher::new(
                &mut transport,
                clock.as_ref(),
                &events,
                Arc::new(AtomicBool::new(false)),
                Duration::ZERO,
            );
            f.wait_for_allowance = wait;
            f.total_items = Some(6);
            for saved in 0..2 {
                f.saved_items = saved;
                f.call("GET", "/documents", "", None, false, false).unwrap();
            }
            f.saved_items = 2;
            // The short pauses.
            for _ in 0..3 {
                f.call("GET", "/documents", "", None, false, false).unwrap();
            }
            let short = Duration::from_secs(65 + 65 + 300);
            assert_eq!(clock.now(), UNIX_EPOCH + short);
            if !wait {
                let error = f
                    .call("GET", "/documents", "", None, false, false)
                    .unwrap_err();
                assert!(error.contains("nearly used up"));
                assert_eq!(clock.now(), UNIX_EPOCH + short);
                continue;
            }
            for _ in 0..3 {
                f.call("GET", "/documents", "", None, false, false).unwrap();
            }
            assert_eq!(f.waits, 2);
            drop(f);
            assert_eq!(transport.times.len(), 8);
            assert_eq!(transport.times[5], UNIX_EPOCH + short + MINUTE * 20);
            assert_eq!(transport.times[6], transport.times[5] + MINUTE * 20);
            assert_eq!(transport.times[7], transport.times[6]);
            let texts: Vec<_> = observed
                .into_inner()
                .into_iter()
                .filter_map(|e| match e {
                    Event::Step { text } => Some(text),
                    _ => None,
                })
                .collect();
            assert_eq!(
                texts[0],
                "Onshape needs a break. CAD Lifeboat looks again at 1970-01-01T00:27:10Z and carries on by itself."
            );
        }
    }

    #[test]
    fn progress_allows_unlimited_windows_and_expired_sign_in_uses_existing_flow() {
        let clock = clock(None, None);
        let mut responses = Vec::new();
        for _ in 0..5 {
            responses.extend([
                reply(429, Some("1000")),
                reply(401, None),
                reply(401, None),
                reply(200, None),
                reply(200, None),
            ]);
        }
        let mut transport = Replies {
            clock: clock.clone(),
            times: vec![],
            replies: responses.into(),
        };
        let observed = RefCell::new(Vec::new());
        let events = |e| observed.borrow_mut().push(e);
        let mut f = Fetcher::new(
            &mut transport,
            clock.as_ref(),
            &events,
            Arc::new(AtomicBool::new(false)),
            Duration::ZERO,
        );
        f.wait_for_allowance = true;
        for saved in 0..5 {
            f.saved_items = saved;
            f.call("GET", "/documents", "", None, false, false).unwrap();
        }
        assert_eq!(
            observed
                .borrow()
                .iter()
                .filter(|e| matches!(e, Event::SignInNeeded))
                .count(),
            5
        );
    }
}
