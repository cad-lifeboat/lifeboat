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
fn folder(n: usize) -> Value {
    json!({"id": id(n), "name": format!("Folder {n}"), "isContainer": true, "resourceType": "folder"})
}
fn first_page_of(n: usize) -> String {
    format!(
        "filter=0&sortColumn=createdAt&sortOrder=asc&offset=0&limit=20&parentId={}",
        id(n)
    )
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
    /// Pages by folder id, the same way. A folder that is not here is empty.
    folders: std::collections::HashMap<String, Vec<Reply>>,
    refused: Option<String>,
    calls: Vec<(String, String)>,
}
impl Account {
    fn new(pages: Vec<Reply>) -> Self {
        Self {
            session: json!({"id": ME, "name": "Test Person"}),
            pages,
            folders: Default::default(),
            refused: None,
            calls: vec![],
        }
    }
    fn folder(mut self, n: usize, pages: Vec<Reply>) -> Self {
        self.folders.insert(id(n), pages);
        self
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
            let n = usize::from(query.contains("offset=20"));
            match query.split_once("&parentId=") {
                None => self.pages[n].clone(),
                Some((_, folder)) => match self.folders.get(folder) {
                    Some(pages) => pages[n].clone(),
                    None => page(vec![], None),
                },
            }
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
        json!({"type": "listed", "documents": 3, "not_owned": 1, "trashed": 1, "folders": 1, "folders_not_opened": 0})
    );
    assert_eq!(run.asked, Some(3));
    assert_eq!(run.outcome(), (3, 0, 0));
    assert_eq!(run.halted(), None);
    assert_eq!(
        account.list_queries(),
        [
            "filter=0&sortColumn=createdAt&sortOrder=asc&offset=0&limit=20",
            NEXT.split_once('?').unwrap().1,
            first_page_of(4).as_str(),
        ]
    );
    // No total is claimed before the last document was looked at.
    let progress: Vec<_> = run
        .events
        .iter()
        .filter_map(|e| match e {
            Event::Progress { n, total } => Some((*n, *total)),
            _ => None,
        })
        .collect();
    assert_eq!(progress, [(1, 0), (2, 0), (3, 3)]);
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
    // Nothing of the list is kept, so the message must not say that the next run carries on.
    let message = run.summary.halted.as_deref().unwrap();
    assert!(message.contains("nothing was exported"), "{message}");
    assert!(message.contains("read from the start"), "{message}");
    assert!(!message.contains("where it stopped"), "{message}");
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
    // The names are in the local list only.
    let list = std::fs::read_to_string(folder.join(FAILED_LIST)).unwrap();
    let lines: Vec<_> = list.lines().collect();
    assert_eq!(lines.len(), 4, "{list}");
    assert!(lines[2].starts_with("Doc 3\t\tOnshape's list gave no workspace"));
    assert!(lines[3].starts_with("Doc 2\t\tOnshape refused access"));
    assert!(lines[3].ends_with(&format!("/documents/{}/w/{}", id(2), id(1002))));
    let log = std::fs::read_to_string(folder.join("lifeboat-onshape.log")).unwrap();
    assert!(!log.contains("Doc "));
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

#[test]
fn an_account_without_folders_costs_no_extra_request() {
    let dir = tests::dir();
    let mut account = Account::new(vec![
        page(vec![document(1)], Some(NEXT)),
        page(vec![document(2)], None),
    ]);
    let run = run(&dir, &mut account);
    assert_eq!(account.list_queries().len(), 2);
    assert_eq!(run.listed().unwrap()["folders"], 0);
    assert_eq!(run.outcome(), (2, 0, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn folders_in_folders_are_read_and_each_document_is_exported_once() {
    let dir = tests::dir();
    let more = format!("{NEXT}&parentId={}", id(101));
    // Document 1 is in the list, in folder 100, and in folder 101. Folder 101 has two pages.
    let mut account = Account::new(vec![page(vec![document(1), folder(100)], None)])
        .folder(
            100,
            vec![page(vec![document(1), document(2), folder(101)], None)],
        )
        .folder(
            101,
            vec![
                page(vec![document(3), document(1)], Some(&more)),
                page(
                    vec![
                        document(4),
                        with(document(5), "owner", json!({"id": OTHER})),
                        with(document(6), "trash", json!(true)),
                    ],
                    None,
                ),
            ],
        );
    let run = run(&dir, &mut account);
    assert_eq!(
        run.listed().unwrap(),
        json!({"type": "listed", "documents": 4, "not_owned": 1, "trashed": 1, "folders": 2, "folders_not_opened": 0})
    );
    assert_eq!(run.asked, Some(4));
    assert_eq!(run.outcome(), (4, 0, 0));
    assert_eq!(run.summary.folders_not_opened, 0);
    // One request for each page: the list, folder 100, and folder 101 twice.
    assert_eq!(
        account.list_queries()[1..],
        [
            first_page_of(100).as_str(),
            first_page_of(101).as_str(),
            more.split_once('?').unwrap().1,
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_loop_of_folders_is_read_once() {
    let dir = tests::dir();
    let mut account = Account::new(vec![page(vec![folder(100)], None)])
        .folder(100, vec![page(vec![folder(101)], None)])
        .folder(101, vec![page(vec![folder(100), document(1)], None)]);
    let run = run(&dir, &mut account);
    assert_eq!(account.list_queries().len(), 3);
    assert_eq!(run.listed().unwrap()["folders"], 2);
    assert_eq!(run.summary.folders_not_opened, 0);
    assert_eq!(run.outcome(), (1, 0, 0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_folder_read_only_in_part_exports_nothing() {
    let more = format!("{NEXT}&parentId={}", id(100));
    let first = || page(vec![document(2)], Some(&more));
    for (pages, reason) in [
        (
            vec![first(), Reply::new(403, String::new())],
            "one of its folders",
        ),
        (vec![Reply::new(200, "{}".into())], "could not be read"),
        (
            vec![first(), Reply::new(500, String::new())],
            "is unavailable",
        ),
        // The folder opened, so this is a page that is missing, not a refused folder.
        (
            vec![first(), Reply::new(400, String::new())],
            "answered 400",
        ),
        (vec![first(), first()], "same page twice"),
        // The next page leaves the folder.
        (vec![page(vec![document(2)], Some(NEXT))], "next page"),
    ] {
        let dir = tests::dir();
        let mut account =
            Account::new(vec![page(vec![document(1), folder(100)], None)]).folder(100, pages);
        let run = run(&dir, &mut account);
        assert!(run.listed().is_none(), "{reason}");
        assert_eq!(run.asked, None);
        assert_eq!(run.outcome(), (0, 0, 0));
        assert_eq!(run.halted(), Some("list_incomplete"));
        let message = run.summary.halted.as_deref().unwrap();
        assert!(message.contains(reason), "{message}");
        assert_eq!(account.count(|p| p.starts_with("/documents/")), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// The count is in the event, the summary, the last step, and the log.
fn assert_not_opened(run: &Run, dir: &Path, count: usize, sentence: &str) {
    assert_eq!(run.listed().unwrap()["folders_not_opened"], count);
    assert_eq!(run.summary.folders_not_opened, count);
    assert_eq!(run.halted(), None);
    assert!(run
        .events
        .iter()
        .any(|e| matches!(e, Event::Step { text } if text.starts_with(sentence))));
    let finished = serde_json::to_value(run.events.last().unwrap()).unwrap();
    assert_eq!(finished["folders_not_opened"], count);
    let log = std::fs::read_to_string(dir.join("lifeboat-onshape.log")).unwrap();
    assert_eq!(log.matches(sentence).count(), 1, "{log}");
}

#[test]
fn a_folder_onshape_will_not_open_is_counted_and_the_rest_is_exported() {
    for status in [400, 403, 404, 500] {
        refused_folder(status);
    }
}

fn refused_folder(status: u16) {
    let dir = tests::dir();
    let odd = with(folder(102), "id", json!("a&b"));
    let mut account = Account::new(vec![page(
        vec![document(1), folder(100), folder(101), odd],
        None,
    )])
    .folder(100, vec![Reply::new(status, String::new())])
    .folder(101, vec![page(vec![document(2)], None)]);
    let run = run(&dir, &mut account);
    assert_eq!(run.outcome(), (2, 0, 0), "{status}");
    assert_not_opened(
        &run,
        &dir,
        2,
        "2 folders could not be opened, so documents in them may be missing.",
    );
    // The id that does not fit in an address is never sent.
    // After a 403 the sign-in is checked and the folder is asked for once more. After a 500 it is
    // asked for twice more.
    let again = match status {
        403 => 1,
        500 => 2,
        _ => 0,
    };
    assert_eq!(account.list_queries().len(), 3 + again, "{status}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_ignored_folder_parameter_is_noticed_after_one_folder() {
    let dir = tests::dir();
    let whole = || page(vec![document(1), folder(100), folder(101)], None);
    let mut account = Account::new(vec![whole()])
        .folder(100, vec![whole()])
        .folder(101, vec![whole()]);
    let run = run(&dir, &mut account);
    assert_eq!(account.list_queries().len(), 2);
    assert_eq!(run.outcome(), (1, 0, 0));
    assert_not_opened(&run, &dir, 2, "2 folders could not be opened");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn too_many_or_too_deep_folders_end_with_a_message() {
    let many = Account::new(vec![page(
        (0..2001).map(|n| folder(5000 + n)).collect(),
        None,
    )]);
    let deep = (100..140).fold(
        Account::new(vec![page(vec![folder(100)], None)]),
        |account, n| account.folder(n, vec![page(vec![folder(n + 1)], None)]),
    );
    for (mut account, requests, reason) in [
        (many, 1, "more than 2000 folders"),
        (deep, 33, "more than 32 levels deep"),
    ] {
        let dir = tests::dir();
        let run = run(&dir, &mut account);
        assert_eq!(account.list_queries().len(), requests);
        assert_eq!(run.halted(), Some("list_incomplete"));
        assert!(run.summary.halted.as_deref().unwrap().contains(reason));
        assert_eq!(run.outcome(), (0, 0, 0));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn the_request_allowance_can_run_out_while_folders_are_read() {
    let dir = tests::dir();
    let mut limit = Reply::new(429, String::new());
    limit.retry_after = Some("7200".into());
    let mut account = Account::new(vec![page(
        vec![document(1), folder(100), folder(101)],
        None,
    )])
    .folder(100, vec![page(vec![document(2)], None)])
    .folder(101, vec![limit]);
    let run = run(&dir, &mut account);
    assert!(run.listed().is_none());
    assert_eq!(run.asked, None);
    assert_eq!(run.outcome(), (0, 0, 0));
    assert_eq!(run.halted(), Some("limit"));
    assert_eq!(account.count(|p| p.starts_with("/documents/")), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn folders_that_always_fail_are_waited_for_one_hour_in_all() {
    let dir = tests::dir();
    let fault = || vec![Reply::new(500, String::new())];
    let mut account = Account::new(vec![page(
        vec![document(1), folder(100), folder(101)],
        None,
    )])
    .folder(100, fault())
    .folder(101, fault());
    let mut opts = Options::new(dir.join("profile"), dir.clone());
    opts.min_interval = Duration::ZERO;
    opts.wait_for_allowance = true;
    let clock = TestClock(RefCell::new(UNIX_EPOCH));
    let summary = export_all_with_transport(
        &opts,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        &mut account,
        &clock,
        &|_| true,
    )
    .unwrap();
    assert_eq!((summary.saved, summary.failed), (1, 0));
    assert_eq!(summary.halted, None);
    assert_eq!(summary.folders_not_opened, 2);
    let hour = Duration::from_secs(3600);
    assert!(clock.monotonic() >= hour && clock.monotonic() < hour + hour / 4);
    // The waits get longer, so an hour does not cost hundreds of requests.
    assert!(account.calls.len() < 100, "{}", account.calls.len());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_last_list_of_failed_items_stays_until_this_run_exports() {
    let dir = tests::dir();
    let list = dir.join(FAILED_LIST);
    let read = || std::fs::read_to_string(&list).unwrap();
    std::fs::write(&list, "earlier").unwrap();
    let account = || Account::new(vec![page(vec![document(1)], None)]);
    let go = || Arc::new(AtomicBool::new(false));

    // Not confirmed.
    let declined = run_with(&dir, &mut account(), go(), &|| false);
    assert_eq!(declined.asked, Some(1));
    assert_eq!(read(), "earlier");
    // The saved progress cannot be read.
    std::fs::create_dir(dir.join("state")).unwrap();
    let unreadable = run(&dir, &mut account());
    assert_eq!((unreadable.asked, unreadable.outcome()), (None, (0, 0, 1)));
    assert_eq!(read(), "earlier");
    std::fs::remove_dir(dir.join("state")).unwrap();
    // This run exports, so its own list replaces the earlier one.
    let mut refused = account();
    refused.refused = Some(id(1));
    assert_eq!(run(&dir, &mut refused).outcome(), (0, 0, 1));
    assert!(read().contains("Doc 1") && !read().contains("earlier"));
    assert_eq!(run(&dir, &mut account()).outcome(), (1, 0, 0));
    assert!(!list.exists());
    std::fs::remove_dir_all(dir).unwrap();
}
