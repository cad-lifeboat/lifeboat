//! A document or tab that was deleted, or is no longer shared, after the export listed it.
use super::waiting_tests::{answer, id, write_download, TestClock};
use super::*;
use crate::test_support::tmp_dir;
use std::cell::{Cell, RefCell};

/// Onshape's answer of 2026-12-23, word for word.
const GONE: &str = "{\n  \"message\" : \"Resource does not exist, or you do not have permission to access it.\",\n  \"moreInfoUrl\" : \"\",\n  \"status\" : 403,\n  \"code\" : 0\n}";
const TAB: &str = "/partstudios/d/0123456789abcdef01234567/m/m/e/e/features";
const ME: &str = r#"{"id":"me","name":"Test"}"#;

/// Answers in order, and what was asked.
struct Answers(Vec<(u16, &'static str)>, Vec<String>);
impl Transport for Answers {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.1.push(path.to_owned());
        let (status, text) = self.0.remove(0);
        answer(status, text.to_owned(), None).unwrap()
    }
}

/// The result of asking for the tab, what was asked, and how often the person was asked to sign in.
fn ask(answers: &[(u16, &'static str)]) -> (Result<String, String>, Vec<String>, usize) {
    let mut transport = Answers(answers.to_vec(), Vec::new());
    let clock = TestClock::new();
    let sign_ins = Cell::new(0);
    let events = |event: Event| {
        sign_ins.set(sign_ins.get() + usize::from(matches!(event, Event::SignInNeeded)))
    };
    let mut f = Fetcher::new(
        &mut transport,
        &clock,
        &events,
        Arc::default(),
        Duration::ZERO,
    );
    let result = f.text("GET", TAB, "", None);
    assert!(transport.0.is_empty(), "not asked: {:?}", transport.0);
    (result, transport.1, sign_ins.get())
}

#[test]
fn a_deleted_tab_is_asked_for_once_and_nobody_is_asked_to_sign_in() {
    let (result, asked, sign_ins) = ask(&[(403, GONE), (200, ME)]);
    let error = result.unwrap_err();
    assert!(error.starts_with("Onshape couldn't find this document or tab."));
    assert!(error.ends_with("(Onshape answered 403)"), "{error}");
    assert!(fetch::only_this_item(&error));
    assert_eq!(asked, [TAB, "/users/sessioninfo"]);
    assert_eq!(sign_ins, 0);
}

#[test]
fn the_same_answer_to_somebody_signed_out_asks_to_sign_in() {
    for signed_out in [(401, ""), (204, ""), (200, "")] {
        // Looked at once for the tab, and once more before the person is asked.
        let answers = [(403, GONE), signed_out, signed_out, (200, ME), (200, "{}")];
        let (result, asked, sign_ins) = ask(&answers);
        assert_eq!(result.unwrap(), "{}");
        assert_eq!(asked.iter().filter(|path| *path == TAB).count(), 2);
        assert_eq!(sign_ins, 1);
    }
}

#[test]
fn another_text_is_never_taken_for_a_deleted_tab() {
    for text in [
        "",
        "Resource does not exist, or you do not have permission to access it.",
        r#"{"message":"Your account is suspended."}"#,
        r#"{"message":"Resource does not exist, or you do not have permission to access it. Your account is suspended."}"#,
    ] {
        let (result, asked, sign_ins) = ask(&[(403, text), (200, ME), (403, text)]);
        assert!(result.unwrap_err().contains("refused access"), "{text}");
        assert_eq!(asked, [TAB, "/users/sessioninfo", TAB]);
        // Still signed in, so there is nothing to ask the person for.
        assert_eq!(sign_ins, 0);
    }
}

/// One document with three Part Studios. The history of the second is gone.
#[derive(Default)]
struct Account(Vec<String>);
impl Transport for Account {
    fn download_origin(
        &mut self,
        _: &str,
        path: &str,
        output: &mut dyn Sink,
    ) -> Result<Response, String> {
        let result = self.call("GET", path, "", None, true);
        write_download(&result, output);
        result
    }
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.0.push(path.to_owned());
        if path.ends_with("/e/two/features") {
            return answer(403, GONE.to_owned(), None).unwrap();
        }
        let studio =
            |id: &str, name: &str| json!({"id": id, "name": name, "elementType": "PARTSTUDIO"});
        let value = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"})
        } else if path == "/documents" {
            let item = json!({"id": id(1), "name": "Doc", "defaultWorkspace": {"id": id(2)}});
            json!({"items": [item], "next": null})
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": "mid"})
        } else if path.ends_with("/elements") {
            json!([
                studio("one", "Gear"),
                studio("two", "Shaft"),
                studio("three", "Cover")
            ])
        } else if path.ends_with("/features") {
            json!({"features": [{"featureType": "extrude", "featureId": "e"}]})
        } else if path.ends_with("/export/step") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["step"]})
        } else {
            json!({})
        };
        let text = if path.ends_with("/externaldata/step") {
            "ISO-10303-21;\nEND-ISO-10303-21;\n".to_owned()
        } else {
            value.to_string()
        };
        answer(200, text, None).unwrap()
    }
}

#[test]
fn one_deleted_part_studio_is_named_and_the_export_goes_on() {
    let dir = tmp_dir("missing-studio");
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts.wait_for_allowance = true;
    opts.shapes_first = true;
    let clock = TestClock::new();
    let mut account = Account::default();
    let (named, sign_ins) = (RefCell::new(Vec::new()), Cell::new(0));
    let page = RefCell::new(None);
    let events = |event: Event| match event {
        Event::Overview(shown) => *page.borrow_mut() = Some(shown),
        Event::FailedItem { tab, reason, .. } => named.borrow_mut().push((tab, reason)),
        Event::SignInNeeded => sign_ins.set(sign_ins.get() + 1),
        _ => {}
    };
    let summary = export_all_with_transport(
        &opts,
        &events,
        Arc::default(),
        &mut account,
        &clock,
        &|_| true,
    )
    .unwrap();
    assert_eq!((summary.saved, summary.failed), (2, 1));
    assert!(summary.halted.is_none(), "{:?}", summary.halted);
    assert_eq!(sign_ins.get(), 0);
    assert!(clock.monotonic() < Duration::from_secs(60));
    // A second refusal of the same kind would only use up the account's patience.
    let gone = account.0.iter().filter(|p| p.ends_with("/e/two/features"));
    assert_eq!(gone.count(), 1);
    // The next one still gets its history, and the missing one keeps its shape.
    assert!(account.0.iter().any(|p| p.ends_with("/e/three/features")));
    assert!(dir.join("out/Doc - Shaft.step").is_file());
    let named = named.into_inner();
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].0, "Shaft");
    assert!(named[0].1.contains("couldn't find this document or tab"));
    // The page says so too, with its name and the reason.
    let page = page.into_inner().unwrap();
    assert_eq!(page.failed, 1);
    let line = page.history.iter().find(|h| h.what == "failed").unwrap();
    assert!(line.name.as_ref().unwrap().contains("Shaft"));
    assert!(line.detail.as_ref().unwrap().contains("couldn't find"));
    let list = std::fs::read_to_string(dir.join("out/lifeboat-onshape-failed.txt")).unwrap();
    assert!(
        list.contains("Shaft") && list.contains("couldn't find"),
        "{list}"
    );
    assert!(summary
        .failure_guidance()
        .starts_with("1 failed: Onshape couldn't find"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Answers by the time since the start and the path, and keeps what was asked when.
struct Timed<'a, F>(&'a TestClock, F, Vec<(Duration, String)>);
impl<F: FnMut(f64, &str) -> (u16, &'static str)> Transport for Timed<'_, F> {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let now = self.0.monotonic();
        self.2.push((now, path.to_owned()));
        let (status, text) = (self.1)(now.as_secs_f64() / 3600.0, path);
        answer(status, text.to_owned(), None).unwrap()
    }
}
const HOUR: Duration = Duration::from_secs(3600);
const SESSION: &str = "/users/sessioninfo";

/// Holds an export for six hours. Returns when what was asked, and when what was said.
fn held(
    tag: &str,
    answers: impl FnMut(f64, &str, &Path) -> (u16, &'static str),
) -> (Vec<(Duration, String)>, Vec<(&'static str, Duration)>) {
    let dir = tmp_dir(tag);
    let hold = dir.join("hold.json");
    std::fs::write(&hold, r#"{"reason":"A backup runs","until":21600000}"#).unwrap();
    let clock = TestClock::new();
    let mut answers = answers;
    let mut account = Timed(
        &clock,
        |hours, path: &str| answers(hours, path, &hold),
        Vec::new(),
    );
    let seen = RefCell::new(Vec::new());
    let events = |event: Event| {
        let what = match event {
            Event::SignInNeeded => "sign in",
            Event::Held { .. } => "held",
            Event::Waiting { cause: "", .. } => "over",
            _ => return,
        };
        seen.borrow_mut().push((what, clock.monotonic()));
    };
    let mut f = Fetcher::new(
        &mut account,
        &clock,
        &events,
        Arc::default(),
        Duration::ZERO,
    );
    f.watch_sign_in = true;
    f.wait_for_allowance = true;
    f.hold_file = Some(hold.clone());
    f.text("GET", TAB, "", None).unwrap();
    drop(f);
    let asked = account.2;
    std::fs::remove_dir_all(dir).unwrap();
    let (last, before) = asked.split_last().unwrap();
    assert!(last.1 == TAB && last.0 >= 6 * HOUR, "{last:?}");
    assert!(before.iter().all(|(_, path)| path == SESSION));
    (asked, seen.into_inner())
}
fn kinds(seen: &[(&'static str, Duration)]) -> Vec<&'static str> {
    seen.iter().map(|(what, _)| *what).collect()
}

/// Only the sign-in is looked after while another program holds the export.
#[test]
fn a_hold_asks_for_nothing_but_the_sign_in_and_says_when_it_ended() {
    let (asked, seen) = held("missing-hold", |hours, _, _| match hours {
        2.0..3.0 => (204, ""),
        _ => (200, ME),
    });
    // Every half hour, and every minute while signed out.
    assert!((60..=75).contains(&asked.len()), "{}", asked.len());
    assert_eq!(kinds(&seen), ["held", "sign in", "over", "held", "over"]);
    assert!(seen[1].1 >= 2 * HOUR && seen[1].1 <= 2 * HOUR + HOUR / 2);
    assert!(seen[3].1 >= 3 * HOUR && seen[3].1 <= 3 * HOUR + HOUR / 30);
}

#[test]
fn faults_and_a_changed_hold_do_not_look_like_a_new_sign_in() {
    let mut n = 0;
    let (_, seen) = held("missing-hold-faults", |hours, _, hold| {
        n += 1;
        if (2.5..2.6).contains(&hours) {
            std::fs::write(hold, r#"{"reason":"Another one","until":21600000}"#).unwrap();
        }
        match hours {
            2.0..3.0 => [(204, ""), (500, ""), (429, ""), (0, "")][n % 4],
            _ => (200, ME),
        }
    });
    assert_eq!(kinds(&seen), ["held", "sign in", "over", "held", "over"]);
    assert!(seen[2].1 >= 3 * HOUR, "{seen:?}");
}

/// The person signs in shortly after the hold is over, or shortly before.
#[test]
fn a_sign_in_that_ended_during_a_hold_is_asked_for_once_and_its_message_goes_away() {
    for back in [5.999, 6.5] {
        let (_, seen) = held("missing-hold-end", |hours, _, _| {
            if (5.0..back).contains(&hours) {
                (204, "")
            } else {
                (200, ME)
            }
        });
        let asked = seen.iter().filter(|(what, _)| *what == "sign in").count();
        assert_eq!(asked, 1, "{seen:?}");
        assert_eq!(seen.last().unwrap().0, "over", "{seen:?}");
        assert!(seen.last().unwrap().1.as_secs_f64() >= back * 3600.0 - 1.0);
    }
}

/// Asks for a tab in an export of all documents, after the first sign-in.
fn ask_unattended(
    answers: &[(u16, &'static str)],
) -> (Result<String, String>, Vec<String>, Vec<String>) {
    let all: Vec<_> = [(200, ME)].iter().chain(answers).copied().collect();
    let mut transport = Answers(all, Vec::new());
    let clock = TestClock::new();
    let said = RefCell::new(Vec::new());
    let events = |event: Event| match event {
        Event::SignInNeeded => said.borrow_mut().push("asked".to_owned()),
        Event::Waiting { cause, .. } => said.borrow_mut().push(cause.to_owned()),
        _ => {}
    };
    let mut f = Fetcher::new(
        &mut transport,
        &clock,
        &events,
        Arc::default(),
        Duration::ZERO,
    );
    f.wait_for_allowance = true;
    f.own_list = true;
    f.wait_for_sign_in(false).unwrap();
    let result = f.text("GET", TAB, "", None);
    drop(f);
    assert!(transport.0.is_empty(), "not asked: {:?}", transport.0);
    (result, transport.1.split_off(1), said.into_inner())
}

#[test]
fn another_account_is_not_an_account_whose_designs_are_all_missing() {
    const OTHER: &str = r#"{"id":"other","name":"Other"}"#;
    let (result, asked, said) = ask_unattended(&[
        (403, GONE),
        (200, OTHER),
        (200, OTHER),
        (200, OTHER),
        (204, ""),
        (200, ME),
        (200, "{}"),
    ]);
    assert_eq!(result.unwrap(), "{}");
    assert_eq!(asked.iter().filter(|path| *path == TAB).count(), 2);
    // Signed out of the wrong account: then nobody is signed in. The person is asked only once.
    assert_eq!(said, ["asked", "sign_in", "other_account", "sign_in", ""]);
}

#[test]
fn a_missing_sign_in_is_still_shown_after_an_outage() {
    let (result, _, said) = ask_unattended(&[
        (403, GONE),
        (204, ""),
        (204, ""),
        // Onshape is away for a minute, and then nobody is signed in still.
        (503, ""),
        (503, ""),
        (503, ""),
        (204, ""),
        (204, ""),
        (200, ME),
        (200, "{}"),
    ]);
    assert_eq!(result.unwrap(), "{}");
    assert_eq!(said, ["asked", "sign_in", "network", "", "sign_in", ""]);
}

#[test]
fn a_deleted_tab_waits_for_a_clear_answer_about_the_sign_in() {
    let (result, asked, said) = ask_unattended(&[
        (403, GONE),
        (500, ""),
        (429, ""),
        (200, ME),
        // Minutes later, the first answer could be from before a new sign-in.
        (403, GONE),
        (200, ME),
    ]);
    assert!(result.unwrap_err().starts_with("Onshape couldn't find"));
    assert_eq!(asked.iter().filter(|path| *path == TAB).count(), 2);
    assert!(!said.iter().any(|what| what == "asked" || what == "sign_in"));
    // With waiting off, it is left for another run.
    let (result, _, sign_ins) = ask(&[(403, GONE), (500, ""), (500, ""), (500, ""), (500, "")]);
    assert!(result.unwrap_err().ends_with("(Onshape answered 403)"));
    assert_eq!(sign_ins, 0);
}

/// Signs in with what the browser has saved: how often, and how it ends.
struct Saved(Answers, usize, saved_sign_in::SignInTry);
impl Transport for Saved {
    fn call(
        &mut self,
        m: &str,
        path: &str,
        q: &str,
        b: Option<Value>,
        bytes: bool,
    ) -> Result<Response, String> {
        self.0.call(m, path, q, b, bytes)
    }
    fn sign_in_again(
        &mut self,
        origin: &str,
        press: &mut dyn FnMut() -> bool,
    ) -> Result<saved_sign_in::SignInTry, String> {
        assert_eq!(origin, "https://cad.onshape.com");
        self.1 += 1;
        if self.2 == saved_sign_in::SignInTry::Done {
            assert!(press());
        }
        Ok(self.2)
    }
}
/// Waits for the sign-in: how often the browser was used, and what the window was told.
fn saved(
    profile: &Path,
    end: saved_sign_in::SignInTry,
    answers: &[(u16, &'static str)],
) -> (usize, Vec<String>) {
    saved_while(profile, end, answers, |f| {
        f.wait_for_sign_in(false).unwrap()
    })
}
fn saved_while(
    profile: &Path,
    end: saved_sign_in::SignInTry,
    answers: &[(u16, &'static str)],
    ask: impl FnOnce(&mut Fetcher),
) -> (usize, Vec<String>) {
    let mut transport = Saved(Answers(answers.to_vec(), Vec::new()), 0, end);
    let clock = TestClock::new();
    let said = RefCell::new(Vec::new());
    let events = |event: Event| match event {
        Event::SignInNeeded => said.borrow_mut().push("asked".to_owned()),
        Event::Waiting { cause, .. } => said.borrow_mut().push(cause.to_owned()),
        _ => {}
    };
    let mut f = Fetcher::new(
        &mut transport,
        &clock,
        &events,
        Arc::default(),
        Duration::ZERO,
    );
    f.saved_sign_in = Some(saved_sign_in::Tried::of(profile));
    ask(&mut f);
    drop(f);
    assert!(transport.0 .0.is_empty());
    (transport.1, said.into_inner())
}

#[test]
fn a_saved_password_brings_the_export_back_without_a_word() {
    let dir = tmp_dir("saved-sign-in");
    let (tries, said) = saved(
        &dir,
        saved_sign_in::SignInTry::Done,
        &[(204, ""), (200, ME)],
    );
    assert_eq!(tries, 1);
    assert!(said.is_empty(), "{said:?}");
    // The next sign-out gets its own try.
    assert!(!saved_sign_in::Tried::of(&dir).noted());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_sign_out_in_the_middle_of_an_export_uses_the_saved_password_too() {
    let dir = tmp_dir("saved-sign-in-middle");
    let (tries, said) = saved_while(
        &dir,
        saved_sign_in::SignInTry::Done,
        &[(401, ""), (204, ""), (200, ME), (200, "the answer")],
        |f| {
            assert_eq!(
                f.text("GET", "/documents/d", "", None).unwrap(),
                "the answer"
            )
        },
    );
    assert_eq!(tries, 1);
    assert!(!said.contains(&"asked".to_owned()), "{said:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_password_that_onshape_did_not_take_is_sent_once_also_after_a_restart() {
    let dir = tmp_dir("saved-sign-in-refused");
    let out = [(204, ""), (204, ""), (204, ""), (200, ME)];
    let (tries, said) = saved(&dir, saved_sign_in::SignInTry::Done, &out);
    assert_eq!(tries, 1);
    assert_eq!(said, ["asked", "sign_in_not_taken", ""]);
    // The app was closed while the sign-in was still missing.
    assert!(saved_sign_in::Tried::of(&dir).note());
    let (tries, said) = saved(&dir, saved_sign_in::SignInTry::Done, &out);
    assert_eq!(tries, 0);
    assert_eq!(said, ["asked", "sign_in_not_taken", ""]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_window_hears_why_the_person_has_to_sign_in() {
    let dir = tmp_dir("saved-sign-in-why");
    for (end, cause) in [
        (saved_sign_in::SignInTry::NotSaved, "sign_in_not_saved"),
        (saved_sign_in::SignInTry::Elsewhere, "sign_in_elsewhere"),
        (saved_sign_in::SignInTry::LeftAlone, "sign_in"),
    ] {
        let (tries, said) = saved(&dir, end, &[(204, ""), (204, ""), (200, ME)]);
        assert_eq!(tries, 1);
        assert_eq!(said, ["asked", cause, ""]);
        assert!(!saved_sign_in::Tried::of(&dir).noted());
    }
    std::fs::remove_dir_all(dir).unwrap();
}
