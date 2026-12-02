use super::*;
#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub text: String,
    pub retry_after: Option<String>,
}
pub trait Transport {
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
}
pub struct SystemClock;
impl Clock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
    fn sleep(&self, d: Duration) {
        thread::sleep(d)
    }
}
pub struct Fetcher<'a> {
    transport: &'a mut dyn Transport,
    host: String,
    clock: &'a dyn Clock,
    events: &'a dyn Fn(Event),
    cancel: Arc<AtomicBool>,
    interval: Duration,
    last: Option<SystemTime>,
    pub(crate) requests: u32,
}
impl<'a> Fetcher<'a> {
    pub fn new(
        transport: &'a mut dyn Transport,
        clock: &'a dyn Clock,
        events: &'a dyn Fn(Event),
        cancel: Arc<AtomicBool>,
        interval: Duration,
    ) -> Self {
        Self {
            transport,
            host: "cad.onshape.com".into(),
            clock,
            events,
            cancel,
            interval,
            last: None,
            requests: 0,
        }
    }
    pub fn use_host(&mut self, host: &str) -> Result<(), String> {
        self.host = links::valid_host(host).ok_or("Invalid Onshape host.")?;
        self.transport.navigate(&format!("https://{}/", self.host))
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
        let (mut limited, mut server) = (0, 0);
        let mut signed_in_again = false;
        loop {
            self.check()?;
            if let Some(last) = self.last {
                let elapsed = self.clock.now().duration_since(last).unwrap_or_default();
                self.sleep(self.interval.saturating_sub(elapsed))?;
            }
            self.check()?;
            self.last = Some(self.clock.now());
            self.requests += 1;
            (self.events)(Event::Request {
                count: self.requests,
            });
            let r = self
                .transport
                .call_origin(
                    &format!("https://{}", self.host),
                    method,
                    path,
                    query,
                    body.clone(),
                    binary,
                )
                .map_err(|_| "Could not reach Onshape through the browser window.".to_owned())?;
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
            if matches!(r.status, 401 | 403) {
                // Session probes report signed-out state without recursively waiting.
                if path == "/users/sessioninfo" {
                    return Ok(Some(String::new()));
                }
                if signed_in_again {
                    return Err("Onshape refused access to this document. Check that this account can open it.".into());
                }
                signed_in_again = true;
                self.announce_sign_in();
                self.wait_for_sign_in(true)?;
                continue;
            }
            if r.status == 429 {
                let delay = retry_after(r.retry_after.as_deref(), limited, self.clock.now());
                limited += 1;
                (self.events)(Event::Paused {
                    until: time::iso(self.clock.now() + delay),
                });
                self.sleep(delay)?;
                continue;
            }
            limited = 0;
            if (500..600).contains(&r.status) && server < 2 {
                self.sleep(Duration::from_secs(2u64.pow(server + 1)))?;
                server += 1;
                continue;
            }
            if !(200..300).contains(&r.status) {
                return Err(format!("Onshape could not provide this Part Studio; try again later. (Onshape answered {})", r.status));
            }
            return Ok(Some(r.text));
        }
    }
    pub(crate) fn wait_for_sign_in(&mut self, mut announced: bool) -> Result<(), String> {
        loop {
            let body = self.text("GET", "/users/sessioninfo", "", None)?;
            if !body.trim().is_empty() {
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
            .map_err(|_| "Onshape sent an answer that could not be read.".into())
    }
}
pub fn retry_after(value: Option<&str>, consecutive: u32, now: SystemTime) -> Duration {
    if let Some(s) = value {
        if let Ok(n) = s.trim().parse::<u64>() {
            return Duration::from_secs(n);
        }
        if let Some(t) = http_date(s) {
            return t.duration_since(now).unwrap_or_default();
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
    if h.len() != 3 {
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
