//! "All documents I own": the paged list, what is left out, and the export that follows.
use super::*;
use std::cell::{Cell, RefCell};

const ME: &str = "00000000000000000000aaaa";
const OTHER: &str = "00000000000000000000bbbb";
const NEXT: &str = "https://cad.onshape.com/api/v10/documents?filter=0&sortColumn=createdAt&sortOrder=asc&offset=20&limit=20";

struct TestClock(RefCell<SystemTime>);
impl Clock for TestClock {
    fn now(&self) -> SystemTime {
        *self.0.borrow()
    }
    fn sleep(&self, d: Duration) {
        *self.0.borrow_mut() += d;
    }
}

fn id(n: usize) -> String {
    format!("{n:024x}")
}
fn document(n: usize) -> Value {
    json!({
        "id": id(n), "name": format!("Doc {n}"), "trash": false, "isContainer": false,
        "owner": {"id": ME, "type": 0}, "defaultWorkspace": {"id": id(1000 + n)}
    })
}
fn with(mut document: Value, key: &str, value: Value) -> Value {
    document[key] = value;
    document
}
fn page(items: Vec<Value>, next: Option<&str>) -> Reply {
    let mut page = json!({"href": "x", "items": items});
    if let Some(next) = next {
        page["next"] = json!(next);
    }
    Reply::new(200, page.to_string())
}

#[derive(Clone)]
struct Reply {
    status: u16,
    text: String,
    retry_after: Option<String>,
}
impl Reply {
    fn new(status: u16, text: String) -> Self {
        Self {
            status,
            text,
            retry_after: None,
        }
    }
}

/// An account whose list has the given pages; page two answers offset=20.
struct Account {
    session: Value,
    pages: Vec<Reply>,
    refused: Option<String>,
    calls: Vec<(String, String)>,
}
impl Account {
    fn new(pages: Vec<Reply>) -> Self {
        Self {
            session: json!({"id": ME, "name": "Test Person"}),
            pages,
            refused: None,
            calls: vec![],
        }
    }
    fn count(&self, matches: impl Fn(&str) -> bool) -> usize {
        self.calls.iter().filter(|(path, _)| matches(path)).count()
    }
    fn list_queries(&self) -> Vec<&str> {
        self.calls
            .iter()
            .filter(|(path, _)| path == "/documents")
            .map(|(_, query)| query.as_str())
            .collect()
    }
}
impl Transport for Account {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        query: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.calls.push((path.into(), query.into()));
        let reply = if path == "/documents" {
            self.pages[usize::from(query.contains("offset=20"))].clone()
        } else if self.refused.as_ref().is_some_and(|id| path.contains(id)) {
            Reply::new(403, String::new())
        } else {
            let text = if path == "/users/sessioninfo" {
                self.session.clone()
            } else if path.ends_with("currentmicroversion") {
                json!({"microversion": "mid"})
            } else if path.ends_with("/elements") {
                json!([{"id": id(1), "name": "Part Studio", "elementType": "PARTSTUDIO"}])
            } else if path.ends_with("features") {
                json!({"features": [{"featureType": "newSketch", "featureId": "s"}]})
            } else {
                json!({})
            };
            Reply::new(200, text.to_string())
        };
        Ok(Response {
            status: reply.status,
            text: reply.text,
            retry_after: reply.retry_after,
            remaining: None,
        })
    }
}

struct Run {
    summary: Summary,
    events: Vec<Event>,
    /// The number of documents the person was asked about.
    asked: Option<usize>,
}
impl Run {
    fn listed(&self) -> Option<Value> {
        self.events
            .iter()
            .find(|e| matches!(e, Event::Listed { .. }))
            .map(|e| serde_json::to_value(e).unwrap())
    }
    fn halted(&self) -> Option<&'static str> {
        match self.events.last() {
            Some(Event::Finished { halted, .. }) => *halted,
            other => panic!("the last event must be finished: {other:?}"),
        }
    }
    fn outcome(&self) -> (usize, usize, usize) {
        let s = &self.summary;
        (s.saved, s.skipped, s.failed)
    }
}

fn run(folder: &Path, account: &mut Account) -> Run {
    run_with(folder, account, Arc::new(AtomicBool::new(false)), &|| true)
}
fn run_with(
    folder: &Path,
    account: &mut Account,
    cancel: Arc<AtomicBool>,
    answer: &dyn Fn() -> bool,
) -> Run {
    let mut opts = Options::new(folder.join("profile"), folder.into());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(folder.join("state"));
    let events = RefCell::new(vec![]);
    let asked = Cell::new(None);
    let summary = export_all_with_transport(
        &opts,
        &|e| events.borrow_mut().push(e),
        cancel,
        account,
        &TestClock(RefCell::new(UNIX_EPOCH)),
        &|documents| {
            asked.set(Some(documents));
            answer()
        },
    )
    .unwrap();
    Run {
        summary,
        events: events.into_inner(),
        asked: asked.get(),
    }
}

#[test]
fn every_page_is_read_and_only_own_documents_are_exported() {
    let folder = tests::dir();
    // Both pages are short: only a missing `next` ends the list. Document 2 is on both.
    let mut account = Account::new(vec![
        page(
            vec![
                document(1),
                document(2),
                with(document(3), "trash", json!(true)),
                with(document(4), "isContainer", json!(true)),
                with(document(5), "owner", json!({"id": OTHER})),
            ],
            Some(NEXT),
        ),
        page(vec![document(2), document(6)], None),
    ]);
    let run = run(&folder, &mut account);
    assert_eq!(
        run.listed().unwrap(),
        json!({"type": "listed", "documents": 3, "not_owned": 1, "trashed": 1, "folders": 1})
    );
    assert_eq!(run.asked, Some(3));
    assert_eq!(run.outcome(), (3, 0, 0));
    assert_eq!(run.halted(), None);
    assert_eq!(
        account.list_queries(),
        [
            "filter=0&sortColumn=createdAt&sortOrder=asc&offset=0&limit=20",
            NEXT.split_once('?').unwrap().1,
        ]
    );
    // The full number of items is known before the first one is saved.
    assert!(run
        .events
        .iter()
        .all(|e| !matches!(e, Event::Progress { total, .. } if *total != 3)));
    for n in [1, 2, 6] {
        assert!(folder
            .join(format!("Doc {n} - Part Studio.onshape-bundle"))
            .is_file());
        // The list already gave the name, so it is not asked for again.
        assert_eq!(account.count(|p| p == format!("/documents/{}", id(n))), 0);
    }
    for n in [3, 4, 5] {
        assert_eq!(account.count(|p| p.contains(&id(n))), 0);
    }
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn an_empty_account_ends_without_a_question() {
    let folder = tests::dir();
    let mut account = Account::new(vec![page(vec![], None)]);
    let run = run(&folder, &mut account);
    assert_eq!(run.listed().unwrap()["documents"], 0);
    assert_eq!(run.asked, None);
    assert_eq!(run.outcome(), (0, 0, 0));
    assert_eq!(run.halted(), None);
    assert_eq!(account.count(|p| p.starts_with("/documents/")), 0);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_list_cut_off_on_page_two_is_an_error_and_exports_nothing() {
    let first = || page(vec![document(1), document(2)], Some(NEXT));
    let foreign = "https://example.com/api/documents?offset=40";
    for (second, reason) in [
        (Reply::new(500, String::new()), "Onshape is unavailable"),
        (Reply::new(403, String::new()), "did not give this account"),
        (Reply::new(404, String::new()), "did not give this account"),
        (Reply::new(200, "not json".into()), "could not be read"),
        (Reply::new(200, "{}".into()), "could not be read"),
        (page(vec![json!({"name": "x"})], None), "could not be read"),
        (page(vec![document(3)], Some(foreign)), "next page"),
        (page(vec![document(3)], Some(NEXT)), "same page twice"),
    ] {
        let folder = tests::dir();
        let mut account = Account::new(vec![first(), second]);
        let run = run(&folder, &mut account);
        assert!(run.listed().is_none(), "{reason}");
        assert_eq!(run.asked, None);
        assert_eq!(run.outcome(), (0, 0, 0));
        assert_eq!(run.halted(), Some("list_incomplete"));
        let message = run.summary.halted.as_deref().unwrap();
        assert!(message.starts_with("The list of your documents could not be read to the end"));
        assert!(message.contains(reason), "{message}");
        assert!(run
            .events
            .iter()
            .any(|e| matches!(e, Event::Error { plain } if plain == message)));
        assert_eq!(account.count(|p| p.starts_with("/documents/")), 0);
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[test]
fn the_request_allowance_can_run_out_while_listing() {
    let folder = tests::dir();
    let mut limit = Reply::new(429, String::new());
    limit.retry_after = Some("7200".into());
    let mut account = Account::new(vec![page(vec![document(1)], Some(NEXT)), limit]);
    let run = run(&folder, &mut account);
    assert!(run.listed().is_none());
    assert_eq!(run.outcome(), (0, 0, 0));
    assert_eq!(run.halted(), Some("limit"));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_document_without_access_or_workspace_does_not_stop_the_rest() {
    let folder = tests::dir();
    let mut account = Account::new(vec![page(
        vec![
            document(1),
            document(2),
            with(document(3), "defaultWorkspace", Value::Null),
            document(4),
        ],
        None,
    )]);
    account.refused = Some(id(2));
    let run = run(&folder, &mut account);
    assert_eq!(run.asked, Some(4));
    assert_eq!(run.outcome(), (2, 0, 2));
    assert_eq!(run.halted(), None);
    let guidance = run.summary.failure_guidance();
    assert_eq!(guidance.lines().count(), 2, "{guidance}");
    assert!(guidance.contains("refused access"));
    assert!(guidance.contains("no workspace"));
    assert!(!guidance.contains("Doc 3"));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_second_run_skips_saved_items_and_picks_up_new_documents() {
    let folder = tests::dir();
    let mut account = Account::new(vec![page(vec![document(1), document(2)], None)]);
    assert_eq!(run(&folder, &mut account).outcome(), (2, 0, 0));
    account.pages = vec![page(vec![document(1), document(2), document(3)], None)];
    account.calls.clear();
    assert_eq!(run(&folder, &mut account).outcome(), (1, 2, 0));
    // A saved document costs two requests: its revision and its tabs.
    assert_eq!(account.count(|p| p.contains(&id(1001))), 1);
    assert_eq!(account.count(|p| p.contains(&format!("/d/{}/", id(1)))), 2);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn an_unknown_owner_never_hides_a_document() {
    for (session, owner) in [
        (json!({}), json!({"id": OTHER})),
        (json!({"id": ME}), Value::Null),
    ] {
        let folder = tests::dir();
        let mut account = Account::new(vec![page(vec![with(document(1), "owner", owner)], None)]);
        account.session = session;
        let run = run(&folder, &mut account);
        assert_eq!(run.listed().unwrap()["not_owned"], 0);
        assert_eq!(run.outcome(), (1, 0, 0));
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[test]
fn nothing_is_exported_without_the_go_ahead() {
    for stop in [false, true] {
        let folder = tests::dir();
        let mut account = Account::new(vec![page(vec![document(1)], None)]);
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let run = run_with(&folder, &mut account, cancel, &|| {
            flag.store(stop, Ordering::Relaxed);
            false
        });
        assert_eq!(run.asked, Some(1));
        assert_eq!(run.outcome(), (0, 0, 0));
        assert_eq!(run.summary.stopped, stop);
        assert_eq!(account.count(|p| p.starts_with("/documents/")), 0);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
