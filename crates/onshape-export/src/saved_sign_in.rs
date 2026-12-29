//! Signing in again with what the browser itself has saved. CAD Lifeboat clicks the fields and
//! takes the browser's own suggestion, through the connection to its own tab: nothing goes to
//! another window. It only ever asks whether a field is filled, never what is in it.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How a try ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInTry {
    /// "Sign in" was pressed, and Onshape left its sign-in page. Or nobody had to sign in.
    Done,
    /// The browser has nothing saved for this page.
    NotSaved,
    /// The page is not Onshape's own: a company page, for example.
    Elsewhere,
    /// Onshape shows an error, asks for a code, or wants to know that a person is there.
    NeedsPerson,
    /// The person is typing, or the page is not one this knows. They are left alone.
    LeftAlone,
}

/// What the try needs of the browser tab.
pub(crate) trait Page {
    fn command(&mut self, method: &str, params: Value) -> Result<Value, String>;
    fn eval(&mut self, expression: &str) -> Result<Value, String>;
    fn pause(&mut self, time: Duration) -> Result<(), String>;
}

const TICK: Duration = Duration::from_millis(250);

/// Where the sign-in page stands. The values of the fields never leave the page.
/// Fields: `null` when not there, else `[x, y, filled, by the browser, focused]`.
fn look(origin: &str) -> String {
    const LOOK: &str = r#"(() => {
  const seen = e => {
    const r = e.getBoundingClientRect(), c = getComputedStyle(e);
    return r.width > 40 && r.height > 10 && c.visibility === 'visible' && +c.opacity > 0;
  };
  const all = (from, what) => [...from.querySelectorAll(what)].filter(seen);
  const spot = e => {
    if (!e || e.disabled) return null;
    const r = e.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2;
    const top = document.elementFromPoint(x, y);
    if (e !== top && !e.contains(top)) return null;
    return [x, y, !!(e.value || '').length, e.matches(':autofill'), document.activeElement === e];
  };
  const origin = ORIGIN;
  const own = location.origin === origin && window.top === window;
  const state = { own, page: own && location.pathname.replace(/\/$/, '') === '/signin',
    blank: location.protocol !== 'https:', ready: document.readyState !== 'loading' };
  if (!state.page) return state;
  const one = list => list.length === 1 ? list[0] : null;
  const user = one(all(document, 'input[name=username][autocomplete~=username]'));
  const pass = one(all(document, 'input[type=password]'));
  const form = (pass || user)?.form;
  const named = all(document, 'button, input[type=submit]')
    .filter(b => /^(continue|next|sign in|log in)$/i.test((b.innerText || b.value || '').trim()));
  const submit = form ? all(form, 'button, input[type=submit]') : [];
  state.user = spot(user);
  state.pass = spot(pass);
  state.button = spot(one(named) || one(submit));
  state.captcha = all(document, 'iframe').some(f => /captcha|challenge/i.test(f.src));
  state.code = all(document, 'input[autocomplete="one-time-code"]').length > 0;
  state.error = all(document, '[role=alert], .alert-danger, .error-message')
    .some(e => (e.innerText || '').trim());
  return state;
})()"#;
    LOOK.replace("ORIGIN", &json!(origin).to_string())
}

struct Try<'a> {
    page: &'a mut dyn Page,
    look: String,
}

/// One try: at most one press of "Sign in".
pub(crate) fn sign_in(
    page: &mut dyn Page,
    origin: &str,
    press: &mut dyn FnMut() -> bool,
) -> Result<SignInTry, String> {
    page.command("Page.navigate", json!({"url": format!("{origin}/signin")}))?;
    // In front of its own window's other tabs. The suggestion also needs a page that has the focus,
    // which it has not while the person works in another window.
    let _ = page.command("Page.bringToFront", json!({}));
    let _ = page.command(
        "Emulation.setFocusEmulationEnabled",
        json!({"enabled": true}),
    );
    let result = Try {
        look: look(origin),
        page: &mut *page,
    }
    .run(press);
    if result.is_ok() {
        let _ = page.command(
            "Emulation.setFocusEmulationEnabled",
            json!({"enabled": false}),
        );
    }
    result
}

impl Try<'_> {
    fn run(&mut self, press: &mut dyn FnMut() -> bool) -> Result<SignInTry, String> {
        // A page that forwards to another one is given time to do so.
        let state = self.until(120, |s| {
            stopped(s).is_some() || at(s, "user") || at(s, "pass")
        })?;
        if let Some(end) = self.end(&state)? {
            return Ok(end);
        }
        if at(&state, "user") {
            if let Some(end) = self.fill("user")? {
                return Ok(end);
            }
        }
        if !at(&self.now()?, "pass") {
            if !self.click("button")? {
                return Ok(SignInTry::LeftAlone);
            }
            let state = self.until(80, |s| stopped(s).is_some() || at(s, "pass"))?;
            if let Some(end) = self.end(&state)? {
                return Ok(end);
            }
            if !at(&state, "pass") {
                return Ok(SignInTry::LeftAlone);
            }
        }
        // The browser often fills this one by itself, a moment after it appears.
        self.until(8, |s| filled(s, "pass"))?;
        if let Some(end) = self.fill("pass")? {
            return Ok(end);
        }
        let state = self.now()?;
        if let Some(end) = self.end(&state)? {
            return Ok(end);
        }
        if !press() || !self.click("button")? {
            return Ok(SignInTry::LeftAlone);
        }
        let state = self.until(120, |s| {
            s["own"] == true && s["page"] == false && s["ready"] == true
                || s["captcha"] == true
                || s["code"] == true
                || s["error"] == true
        })?;
        Ok(if state["own"] == true && state["page"] == false {
            SignInTry::Done
        } else {
            SignInTry::NeedsPerson
        })
    }

    /// Why the try ends before anything more is clicked.
    fn end(&mut self, state: &Value) -> Result<Option<SignInTry>, String> {
        Ok(match stopped(state) {
            Some(end) => Some(end),
            None if !at(state, "user") && !at(state, "pass") => Some(SignInTry::LeftAlone),
            None => None,
        })
    }

    /// Has the browser fill a field in. `None`: it is filled now.
    fn fill(&mut self, field: &str) -> Result<Option<SignInTry>, String> {
        let state = self.now()?;
        if filled(&state, field) {
            return Ok(by_person(&state, field).then_some(SignInTry::LeftAlone));
        }
        if !self.click(field)? {
            return Ok(Some(SignInTry::LeftAlone));
        }
        let state = self.until(6, |s| filled(s, field))?;
        if filled(&state, field) {
            return Ok(by_person(&state, field).then_some(SignInTry::LeftAlone));
        }
        if state[field][4] != true {
            return Ok(Some(SignInTry::LeftAlone));
        }
        // The first suggestion. The browser marks the field while one is chosen. Without that mark
        // there is none, and Enter would send an empty form.
        self.key("ArrowDown", 40, 125, None)?;
        let state = self.until(8, |s| s[field][3] == true || filled(s, field))?;
        if filled(&state, field) && by_person(&state, field) {
            return Ok(Some(SignInTry::LeftAlone));
        }
        if state[field][3] != true {
            return Ok(Some(SignInTry::NotSaved));
        }
        if !filled(&state, field) {
            self.key("Enter", 13, 36, Some("\r"))?;
        }
        let state = self.until(12, |s| filled(s, field))?;
        Ok(if !filled(&state, field) {
            Some(SignInTry::NotSaved)
        } else {
            by_person(&state, field).then_some(SignInTry::LeftAlone)
        })
    }

    fn now(&mut self) -> Result<Value, String> {
        // While a page is being replaced, the browser answers with an error.
        Ok(match self.page.eval(&self.look) {
            Ok(state) => state,
            Err(e)
                if e.starts_with("page script") || e.starts_with(super::browser::BROWSER_ERROR) =>
            {
                Value::Null
            }
            Err(e) => return Err(e),
        })
    }

    fn until(&mut self, ticks: usize, done: impl Fn(&Value) -> bool) -> Result<Value, String> {
        for _ in 0..ticks {
            let state = self.now()?;
            if done(&state) {
                return Ok(state);
            }
            self.page.pause(TICK)?;
        }
        self.now()
    }

    /// Clicks once the thing has stood still for a second: the page shifts up to a second after its
    /// fields appear, and its button is off until the field is filled.
    fn click(&mut self, what: &str) -> Result<bool, String> {
        let mut last = Value::Null;
        let mut place = None;
        let mut still = 0;
        for _ in 0..40 {
            let state = self.now()?;
            if stopped(&state).is_some() {
                return Ok(false);
            }
            let now = json!([state[what][0], state[what][1]]);
            still = if at(&state, what) && now == last {
                still + 1
            } else {
                0
            };
            if still == 4 {
                place = now[0].as_f64().zip(now[1].as_f64());
                break;
            }
            last = now;
            self.page.pause(TICK)?;
        }
        let Some((x, y)) = place else {
            return Ok(false);
        };
        for kind in ["mousePressed", "mouseReleased"] {
            self.page.command(
                "Input.dispatchMouseEvent",
                json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1}),
            )?;
        }
        Ok(true)
    }

    fn key(&mut self, key: &str, code: u32, mac: u32, text: Option<&str>) -> Result<(), String> {
        let native = if cfg!(target_os = "macos") { mac } else { code };
        for kind in ["rawKeyDown", "char", "keyUp"] {
            let mut event = json!({"type": kind, "key": key, "code": key,
                "windowsVirtualKeyCode": code, "nativeVirtualKeyCode": native});
            if kind == "char" {
                let Some(text) = text else { continue };
                event["text"] = json!(text);
            }
            self.page.command("Input.dispatchKeyEvent", event)?;
        }
        Ok(())
    }
}

/// Why nothing may be clicked on this page. `None`: it is Onshape's own sign-in page, or not there
/// yet.
fn stopped(state: &Value) -> Option<SignInTry> {
    if state["page"] == true {
        let person = ["captcha", "code", "error"]
            .iter()
            .any(|w| state[w] == true);
        return person.then_some(SignInTry::NeedsPerson);
    }
    if state["ready"] != true || state["blank"] == true {
        return None;
    }
    Some(if state["own"] == true {
        SignInTry::Done
    } else {
        SignInTry::Elsewhere
    })
}
fn at(state: &Value, field: &str) -> bool {
    state[field].is_array()
}
fn filled(state: &Value, field: &str) -> bool {
    state[field][2] == true
}
fn by_person(state: &Value, field: &str) -> bool {
    state[field][3] != true
}

/// The note that "Sign in" was pressed, kept in the browser profile until somebody is signed in.
/// So a password that Onshape refuses is sent once, also when the app is opened again.
pub(crate) struct Tried(PathBuf);
impl Tried {
    pub(crate) fn of(profile: &Path) -> Self {
        Self(profile.join("lifeboat-sign-in-tried"))
    }
    pub(crate) fn noted(&self) -> bool {
        self.0.exists()
    }
    pub(crate) fn note(&self) -> bool {
        std::fs::write(&self.0, "").is_ok()
    }
    pub(crate) fn clear(&self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(test)]
#[path = "saved_sign_in_tests.rs"]
mod tests;
