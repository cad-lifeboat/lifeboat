use super::*;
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
pub struct Fetcher<'a> {
    output_names: Option<bundle::OutputNames>,
    transport: &'a mut dyn Transport,
    host: String,
    clock: &'a dyn Clock,
    events: &'a dyn Fn(Event),
    cancel: Arc<AtomicBool>,
    interval: Duration,
    last: Option<Duration>,
    pub(crate) requests: u32,
    allowance_day: String,
    allowances: std::collections::HashMap<String, (u64, u64)>,
    holds: std::collections::HashMap<String, SystemTime>,
    /// " (Name)" of the signed-in account, from the sign-in check, or empty when unknown.
    account: String,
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
            output_names: None,
            transport,
            host: "cad.onshape.com".into(),
            clock,
            events,
            cancel,
            interval,
            last: None,
            requests: 0,
            allowance_day: String::new(),
            allowances: Default::default(),
            holds: Default::default(),
            account: String::new(),
        }
    }
    pub(crate) fn output_path(
        &mut self,
        dir: &Path,
        stem: &str,
        extension: &str,
    ) -> Result<PathBuf, String> {
        if self.output_names.is_none() {
            self.output_names = Some(bundle::OutputNames::new(dir)?);
        }
        Ok(self
            .output_names
            .as_mut()
            .unwrap()
            .output_path(stem, extension))
    }
    pub fn use_host(&mut self, host: &str) -> Result<(), String> {
        self.check()?;
        self.host = links::valid_host(host).ok_or("The link does not name a supported Onshape website. Copy the document address from your Onshape browser window.")?;
        self.transport
            .navigate(&format!("https://{}/", self.host))
            .map_err(|e| public_diagnostic(&e))
    }
    fn announce_sign_in(&self) {
        (self.events)(Event::SignInNeeded);
        (self.events)(Event::Step {
            text: format!("Sign in to {} in the browser window.", self.host),
        });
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
        let (mut limited, mut server, mut network) = (0u32, 0u32, 0u32);
        let mut signed_in_again = false;
        let group = format!("{}{}", self.host, endpoint_group(path));
        loop {
            self.check()?;
            if let Some(until) = self.holds.get(&group) {
                self.sleep(until.duration_since(self.clock.now()).unwrap_or_default())?;
            }
            let day = time::iso(self.clock.now())[..10].to_owned();
            if self.allowance_day != day {
                self.allowances.clear();
                self.allowance_day = day.clone();
            }
            // Keep a reserve of the account's allowance for the person's own work in Onshape:
            // below min(100, a tenth of the highest seen) nothing more is asked of this endpoint.
            if let Some((remaining, highest)) = self.allowances.get(&group) {
                if *remaining == 0 {
                    return Err(format!("{LIMIT_REACHED}Onshape's request allowance is used up. Try tomorrow to carry on where it stopped."));
                }
                if *remaining < 100.min(highest / 10) {
                    return Err(format!("{LIMIT_REACHED}Onshape's request allowance for this account is nearly used up, so the export stopped and left the rest for your own work in Onshape."));
                }
            }
            if let Some(last) = self.last {
                let elapsed = self.clock.monotonic().saturating_sub(last);
                self.sleep(self.interval.saturating_sub(elapsed))?;
            }
            self.check()?;
            if let Some(file) = output.as_deref_mut() {
                file.restart()
                    .map_err(|e| format!("Could not save the download. Check free disk space and output folder permissions, then try again. ({e})"))?;
            }
            self.last = Some(self.clock.monotonic());
            self.requests += 1;
            (self.events)(Event::Request {
                count: self.requests,
            });
            let result = if let Some(file) = output.as_deref_mut() {
                self.transport
                    .download_origin(&format!("https://{}", self.host), path, file)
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
            let r = match result {
                Ok(r) => r,
                Err(e) if e.contains("Failed to fetch") || e.contains("NetworkError") => {
                    if network >= 3 {
                        return Err("Could not reach Onshape after three retries. Check your connection and try again.".into());
                    }
                    (self.events)(Event::Step {
                        text: "Waiting for the connection to Onshape. Retrying shortly.".into(),
                    });
                    self.sleep(Duration::from_secs(2u64.pow(network + 1)))?;
                    network += 1;
                    continue;
                }
                Err(e) => return Err(public_diagnostic(&e)),
            };
            if r.status == 429 || ((400..500).contains(&r.status) && limit_message(&r.text)) {
                let raw = raw_retry_after(r.retry_after.as_deref(), self.clock.now());
                if let Some(delay) = raw.filter(|d| *d > Duration::from_secs(900)) {
                    return Err(format!("{LIMIT_REACHED}Onshape's request allowance for this account is used up until {}. (Onshape answered {})", time::iso(self.clock.now().checked_add(delay).unwrap_or(self.clock.now())), r.status));
                }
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
                (self.events)(Event::Allowance {
                    day,
                    remaining,
                    low: remaining <= 100,
                    dropping_fast,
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
            let over_limit = (400..500).contains(&r.status) && limit_message(&r.text);
            if matches!(r.status, 401 | 403) && !over_limit {
                // Session probes report signed-out state without recursively waiting.
                if path == "/users/sessioninfo" {
                    return Ok(Some(String::new()));
                }
                if signed_in_again {
                    return Err(refused_message(&self.account));
                }
                signed_in_again = true;
                self.announce_sign_in();
                self.wait_for_sign_in(true)?;
                continue;
            }
            if r.status == 429 || over_limit {
                let delay = retry_after(r.retry_after.as_deref(), limited, self.clock.now());
                self.holds.insert(group.clone(), self.clock.now() + delay);
                limited = limited.saturating_add(1);
                (self.events)(Event::Paused {
                    until: time::iso(self.clock.now() + delay),
                });
                self.sleep(delay)?;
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
                    self.sleep(asked.max(backoff))?;
                    server += 1;
                    continue;
                }
            }
            if (500..600).contains(&r.status) {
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
                return Err(not_found_message(path, &self.account));
            }
            if !(200..300).contains(&r.status) {
                return Err(format!("Onshape could not provide the requested document or tab; try again later. (Onshape answered {})", r.status));
            }
            return Ok(Some(r.text));
        }
    }
    pub(crate) fn wait_for_sign_in(&mut self, mut announced: bool) -> Result<(), String> {
        loop {
            let body = self.text("GET", "/users/sessioninfo", "", None)?;
            if !body.trim().is_empty() {
                self.account = account_label(&body);
                return Ok(());
            }
            if !announced {
                self.announce_sign_in();
                announced = true;
            }
            self.sleep(Duration::from_secs(5))?;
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

pub(crate) fn not_found_message(path: &str, account: &str) -> String {
    let (what, deleted) = if path.starts_with("/documents/") {
        ("", "the document may have been deleted")
    } else {
        (" or tab", "the document or tab may have been deleted")
    };
    format!(
        "{NOT_FOUND}{what}. The link may be wrong, {deleted}, or it isn't shared with the Onshape \
         account you're signed in as{account}. Open the link in a browser to check. (Onshape answered 404)"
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
            } else {
                part
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}
/// How the message ends when Onshape ran a translation and it failed.
pub(crate) const TRANSLATION_FAILED: &str = "(Onshape answered FAILED)";

pub(crate) fn translation_failure(job: &Value) -> String {
    let reason = job["failureReason"].as_str().unwrap_or("");
    let diagnostic = public_diagnostic(reason);
    if limit_message(reason) || reason.to_lowercase().contains("limit") {
        format!("{LIMIT_REACHED}Onshape's request allowance for this account is used up for now; Onshape resets it within a day. {diagnostic}")
    } else {
        format!(
            "{diagnostic} (Onshape answered {})",
            public_diagnostic(job["requestState"].as_str().unwrap_or("unknown"))
        )
    }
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
/// An assembly's message wraps the cause, so look inside it.
pub(crate) fn only_this_item(error: &str) -> bool {
    error.ends_with(TRANSLATION_FAILED)
        || [404, 410, 422]
            .iter()
            .any(|status| error.ends_with(&format!("(Onshape answered {status})")))
        || [
            "refused access to this document",
            "The selected tab is no longer available",
            "sent a feature list this app cannot read",
            "sent an empty STEP file",
            "The document changed while it was being exported",
        ]
        .iter()
        .any(|text| error.contains(text))
}
