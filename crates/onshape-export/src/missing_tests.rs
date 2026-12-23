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
        let answers = [(403, GONE), signed_out, (200, ME), (200, "{}")];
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
        assert_eq!(sign_ins, 1);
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

/// An account that is signed out from the second to the third hour, and when it was asked what.
struct SignedOutForAnHour<'a>(&'a TestClock, Vec<(Duration, String)>);
impl Transport for SignedOutForAnHour<'_> {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let hours = self.0.monotonic().as_secs_f64() / 3600.0;
        self.1.push((self.0.monotonic(), path.to_owned()));
        let out = (2.0..3.0).contains(&hours);
        answer(
            if out { 204 } else { 200 },
            if out { "" } else { ME }.to_owned(),
            None,
        )
        .unwrap()
    }
}

/// Another program holds the export for six hours. Only the sign-in is looked after.
#[test]
fn a_hold_asks_for_nothing_but_the_sign_in_and_says_when_it_ended() {
    let dir = tmp_dir("missing-hold");
    std::fs::create_dir_all(&dir).unwrap();
    let hold = dir.join("hold.json");
    std::fs::write(&hold, r#"{"reason":"A backup runs","until":21600000}"#).unwrap();
    let clock = TestClock::new();
    let mut account = SignedOutForAnHour(&clock, Vec::new());
    let seen = RefCell::new(Vec::new());
    let events = |event: Event| match event {
        Event::SignInNeeded => seen.borrow_mut().push(("sign in", clock.monotonic())),
        Event::Held { .. } => seen.borrow_mut().push(("held", clock.monotonic())),
        _ => {}
    };
    let mut f = Fetcher::new(
        &mut account,
        &clock,
        &events,
        Arc::default(),
        Duration::ZERO,
    );
    f.watch_sign_in = true;
    f.hold_file = Some(hold);
    f.text("GET", TAB, "", None).unwrap();
    let hour = Duration::from_secs(3600);
    let (last, before) = account.1.split_last().unwrap();
    assert!(last.1 == TAB && last.0 >= 6 * hour, "{last:?}");
    assert!(before.iter().all(|(_, path)| path == "/users/sessioninfo"));
    // Every half hour, and every minute while signed out.
    assert!((60..=75).contains(&before.len()), "{}", before.len());
    let seen = seen.into_inner();
    let kinds: Vec<_> = seen.iter().map(|(what, _)| *what).collect();
    assert_eq!(kinds, ["held", "sign in", "held"]);
    assert!(seen[1].1 >= 2 * hour && seen[1].1 <= 2 * hour + hour / 2);
    assert!(seen[2].1 >= 3 * hour && seen[2].1 <= 3 * hour + hour / 30);
    std::fs::remove_dir_all(dir).unwrap();
}
