use super::*;
use crate::test_support::tmp_dir;

const ORIGIN: &str = "https://cad.onshape.com";

/// A sign-in page like Onshape's: the name first, then the password beside it.
struct Fake {
    url: String,
    /// The browser has a sign-in saved for this page.
    saved: bool,
    /// The browser fills the password in by itself.
    fills: bool,
    /// What pressing "Sign in" leads to.
    after: &'static str,
    /// `[filled, by the browser, focused]`
    name: [bool; 3],
    pass: Option<[bool; 3]>,
    /// Extra marks of the page.
    marks: Vec<&'static str>,
    did: Vec<String>,
    looks: usize,
}
impl Fake {
    fn new() -> Self {
        Self {
            url: String::new(),
            saved: true,
            fills: true,
            after: "https://cad.onshape.com/documents",
            name: [false; 3],
            pass: None,
            marks: Vec::new(),
            did: Vec::new(),
            looks: 0,
        }
    }
    fn field(&mut self) -> &mut [bool; 3] {
        if self.name[2] {
            &mut self.name
        } else {
            self.pass.as_mut().unwrap()
        }
    }
    fn count(&self, what: &str) -> usize {
        self.did.iter().filter(|did| *did == what).count()
    }
    fn try_it(&mut self) -> SignInTry {
        sign_in(self, ORIGIN, &mut || true).unwrap()
    }
}
impl Page for Fake {
    fn command(&mut self, method: &str, params: Value) -> Result<Value, String> {
        match method {
            "Page.navigate" if self.url.is_empty() => {
                self.url = params["url"].as_str().unwrap().into();
            }
            "Input.dispatchMouseEvent" if params["type"] == "mousePressed" => {
                let y = params["y"].as_f64().unwrap();
                if y == 10.0 {
                    self.name[2] = true;
                } else if y == 20.0 {
                    self.name[2] = false;
                    self.pass.as_mut().unwrap()[2] = true;
                } else if self.pass.is_none() {
                    self.did.push("continue".into());
                    self.pass = Some([self.fills, self.fills, false]);
                } else {
                    self.did.push("sign in".into());
                    match self.after {
                        "error" => self.marks.push("error"),
                        url => self.url = url.into(),
                    }
                }
            }
            "Input.dispatchKeyEvent" if params["type"] == "rawKeyDown" => {
                let key = params["key"].as_str().unwrap().to_owned();
                let saved = self.saved;
                let field = self.field();
                if key == "ArrowDown" {
                    field[1] = saved;
                } else {
                    assert!(field[1], "Enter without a suggestion sends an empty form");
                    field[0] = true;
                }
                self.did.push(key);
            }
            _ => {}
        }
        Ok(Value::Null)
    }
    fn eval(&mut self, expression: &str) -> Result<Value, String> {
        // Only whether a field is filled leaves the page.
        assert_eq!(expression.matches(".value").count(), 2);
        assert!(expression.contains("!!(e.value || '').length"));
        self.looks += 1;
        if self.looks == 2 {
            return Err("page script: the page is being replaced".into());
        }
        let own = self.url.starts_with("https://cad.onshape.com/");
        let page = self.url == format!("{ORIGIN}/signin");
        let mut state = json!({"own": own, "page": page, "ready": true,
            "blank": !self.url.starts_with("https:")});
        if page {
            // It shifts while it loads.
            let y = if self.looks < 5 { 5.0 } else { 10.0 };
            let field = |y: f64, f: [bool; 3]| json!([100.0, y, f[0], f[1], f[2]]);
            state["user"] = field(y, self.name);
            if let Some(pass) = self.pass {
                state["pass"] = field(20.0, pass);
            }
            // Off until the field is filled.
            if self.pass.map_or(self.name[0], |pass| pass[0]) {
                state["button"] = field(30.0, [false; 3]);
            }
            for mark in &self.marks {
                state[*mark] = json!(true);
            }
        }
        Ok(state)
    }
    fn pause(&mut self, _: Duration) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn a_saved_password_signs_in_with_one_press() {
    let mut page = Fake::new();
    assert_eq!(page.try_it(), SignInTry::Done);
    assert_eq!(page.did, ["ArrowDown", "Enter", "continue", "sign in"]);
    // A browser that leaves the password to the person's choice.
    let mut page = Fake::new();
    page.fills = false;
    assert_eq!(page.try_it(), SignInTry::Done);
    assert_eq!(page.count("ArrowDown"), 2);
    assert_eq!(page.count("sign in"), 1);
}

#[test]
fn nothing_saved_sends_nothing() {
    let mut page = Fake::new();
    page.saved = false;
    assert_eq!(page.try_it(), SignInTry::NotSaved);
    assert_eq!(page.did, ["ArrowDown"]);
}

#[test]
fn only_onshapes_own_sign_in_page_is_touched() {
    for (url, end) in [
        ("https://login.example.com/signin", SignInTry::Elsewhere),
        (
            "https://cad.onshape.com.example.com/signin",
            SignInTry::Elsewhere,
        ),
        ("http://cad.onshape.com/signin", SignInTry::LeftAlone),
        ("https://cad.onshape.com/documents", SignInTry::Done),
    ] {
        let mut page = Fake::new();
        page.url = url.into();
        assert_eq!(page.try_it(), end, "{url}");
        assert!(page.did.is_empty(), "{url}");
    }
    assert!(look(ORIGIN).contains(r#"const origin = "https://cad.onshape.com";"#));
}

#[test]
fn a_code_a_captcha_or_an_error_ends_the_try() {
    for mark in ["code", "captcha", "error"] {
        let mut page = Fake::new();
        page.marks.push(mark);
        assert_eq!(page.try_it(), SignInTry::NeedsPerson);
        assert!(page.did.is_empty());
    }
    let mut page = Fake::new();
    page.after = "error";
    assert_eq!(page.try_it(), SignInTry::NeedsPerson);
    assert_eq!(page.count("sign in"), 1);
}

#[test]
fn a_person_who_types_is_left_alone() {
    let mut page = Fake::new();
    page.name = [true, false, true];
    assert_eq!(page.try_it(), SignInTry::LeftAlone);
    assert!(page.did.is_empty());
}

#[test]
fn a_try_that_cannot_be_noted_presses_nothing() {
    let mut page = Fake::new();
    let end = sign_in(&mut page, ORIGIN, &mut || false).unwrap();
    assert_eq!(end, SignInTry::LeftAlone);
    assert_eq!(page.count("sign in"), 0);
}

#[test]
fn the_note_stays_in_the_profile_until_it_is_cleared() {
    let dir = tmp_dir("tried-sign-in");
    let tried = Tried::of(&dir);
    assert!(!tried.noted());
    assert!(tried.note() && Tried::of(&dir).noted());
    tried.clear();
    assert!(!tried.noted());
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(!tried.note());
}
