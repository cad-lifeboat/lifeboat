//! "All documents I own": the paged list, what is left out, and the export that follows.
use super::*;
use std::cell::{Cell, RefCell};

#[path = "choose_tests.rs"]
mod choose_tests;

#[path = "company_tests.rs"]
mod company;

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
    /// The answer about the workspaces of a document, by its id.
    workspaces: std::collections::HashMap<String, Reply>,
    /// The revision of a workspace that is not at "mid".
    revisions: std::collections::HashMap<String, String>,
    /// More tabs of every document.
    tabs: Vec<Value>,
    calls: Vec<(String, String)>,
}
impl Account {
    fn new(pages: Vec<Reply>) -> Self {
        Self {
            session: json!({"id": ME, "name": "Test Person"}),
            pages,
            folders: Default::default(),
            refused: None,
            workspaces: Default::default(),
            revisions: Default::default(),
            tabs: vec![],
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
        } else if let Some(document) = path.strip_suffix("/workspaces") {
            let document = document.rsplit('/').next().unwrap();
            self.workspaces[document].clone()
        } else if path.contains("/externaldata/") {
            Reply::new(200, "%PDF-1.7\n%%EOF".into())
        } else {
            let text = if path == "/users/sessioninfo" {
                self.session.clone()
            } else if path.ends_with("currentmicroversion") {
                let workspace = path.split('/').nth(5).unwrap();
                let revision = self.revisions.get(workspace);
                json!({"microversion": revision.map_or("mid", String::as_str)})
            } else if path.ends_with("/elements") {
                let mut tabs = self.tabs.clone();
                let part_studio =
                    json!({"id": id(1), "name": "Part Studio", "elementType": "PARTSTUDIO"});
                tabs.insert(0, part_studio);
                Value::Array(tabs)
            } else if path.starts_with("/drawings/") {
                json!({"requestState": "DONE", "resultExternalDataIds": ["pdf"]})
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
    run_options(&options(folder), account, cancel, answer)
}
/// With the other workspaces of each document.
fn run_all(folder: &Path, account: &mut Account) -> Run {
    let mut opts = options(folder);
    opts.all_workspaces = true;
    run_options(&opts, account, Arc::new(AtomicBool::new(false)), &|| true)
}
fn options(folder: &Path) -> Options {
    let mut opts = Options::new(folder.join("profile"), folder.into());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(folder.join("state"));
    opts
}
fn run_options(
    opts: &Options,
    account: &mut Account,
    cancel: Arc<AtomicBool>,
    answer: &dyn Fn() -> bool,
) -> Run {
    let events = RefCell::new(vec![]);
    let asked = Cell::new(None);
    let summary = export_all_with_transport(
        opts,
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
fn folders_that_always_fail_are_tried_for_a_while_and_then_named() {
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
    let minute = Duration::from_secs(60);
    assert!(clock.monotonic() >= 10 * minute, "{:?}", clock.monotonic());
    assert!(clock.monotonic() < 75 * minute, "{:?}", clock.monotonic());
    assert!(account.calls.len() < 150, "{}", account.calls.len());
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

/// Onshape's answer about workspaces, with more in each row than the export reads.
fn workspaces(rows: &[(usize, &str)]) -> Reply {
    let rows: Vec<Value> = rows
        .iter()
        .map(|(n, name)| json!({"id": id(*n), "name": name, "type": "workspace", "isReadOnly": false}))
        .collect();
    Reply::new(200, Value::Array(rows).to_string())
}
/// Documents 1 and 2, each with a drawing. Document 1 also has a workspace with changes, 2001,
/// and one without, 2002.
fn branched() -> Account {
    let mut account = Account::new(vec![page(vec![document(1), document(2)], None)]);
    account.tabs = vec![json!({"id": id(9), "name": "Sheet", "elementType": "DRAWING"})];
    account.workspaces.insert(
        id(1),
        workspaces(&[(2001, "New lid?"), (1001, "Main"), (2002, "Same")]),
    );
    account
        .workspaces
        .insert(id(2), workspaces(&[(1002, "Main")]));
    account.revisions.insert(id(2001), "changed".into());
    account
}
fn files(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("Doc") && !name.ends_with(".history.html"))
        .collect();
    names.sort();
    names
}
const DEFAULT_FILES: [&str; 4] = [
    "Doc 1 - Part Studio.onshape-bundle",
    "Doc 1 - Sheet.pdf",
    "Doc 2 - Part Studio.onshape-bundle",
    "Doc 2 - Sheet.pdf",
];
const OTHER_FILES: [&str; 2] = [
    "Doc 1 - workspace New lid_ - Part Studio.onshape-bundle",
    "Doc 1 - workspace New lid_ - Sheet.pdf",
];
fn all_files() -> Vec<&'static str> {
    let mut names = [&DEFAULT_FILES[..], &OTHER_FILES[..]].concat();
    names.sort_unstable();
    names
}

#[test]
fn other_workspaces_are_not_asked_about_unless_wanted() {
    let dir = tests::dir();
    let mut account = branched();
    assert_eq!(run(&dir, &mut account).outcome(), (4, 0, 0));
    assert_eq!(files(&dir), DEFAULT_FILES);
    assert_eq!(account.count(|p| p.ends_with("/workspaces")), 0);
    for n in [2001, 2002] {
        assert_eq!(account.count(|p| p.contains(&id(n))), 0);
    }
    assert!(!std::fs::read_to_string(dir.join("state"))
        .unwrap()
        .contains("\"workspace\""));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn other_workspaces_come_after_every_default_one_and_their_drawings_last() {
    let dir = tests::dir();
    let mut account = branched();
    let run = run_all(&dir, &mut account);
    assert_eq!(run.asked, Some(2));
    assert_eq!(run.outcome(), (6, 0, 0));
    assert_eq!(files(&dir), all_files());
    // The order of what is saved and asked for.
    let order: Vec<String> = account
        .calls
        .iter()
        .filter_map(|(path, _)| {
            let parts: Vec<&str> = path.split('/').collect();
            let what = match parts.last().copied() {
                Some("translations") => "drawing",
                Some("variables") => "model",
                Some("workspaces") => return Some(format!("workspaces of {}", parts[3])),
                _ => return None,
            };
            Some(format!("{what} in {}", parts[5]))
        })
        .collect();
    let wanted = [
        ("model in", 1001),
        ("model in", 1002),
        ("workspaces of", 1),
        ("model in", 2001),
        ("workspaces of", 2),
        ("drawing in", 1001),
        ("drawing in", 1002),
        ("drawing in", 2001),
    ];
    assert_eq!(order, wanted.map(|(what, n)| format!("{what} {}", id(n))));
    // No total is claimed before the last workspace was looked at.
    let progress: Vec<_> = run
        .events
        .iter()
        .filter_map(|e| match e {
            Event::Progress { n, total } => Some((*n, *total)),
            _ => None,
        })
        .collect();
    assert_eq!(
        progress,
        [(1, 0), (2, 0), (3, 0), (4, 6), (5, 6), (6, 6), (6, 6)]
    );
    // The records tell the workspaces apart, and --verify knows their files.
    let rows: Vec<Value> =
        serde_json::from_slice(&std::fs::read(dir.join("state")).unwrap()).unwrap();
    for row in &rows {
        let other = row["path"].as_str().unwrap().contains("workspace New lid");
        assert_eq!(other, row["workspace"] == id(2001), "{row}");
        assert_eq!(other, row.get("workspace").is_some(), "{row}");
    }
    let report = verify(&dir.join("state")).unwrap();
    assert!(report.ok() && report.checked == 6, "{report:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn saved_workspaces_are_not_downloaded_or_renamed_again() {
    let dir = tests::dir();
    let mut account = branched();
    // The default workspaces were saved by an earlier run without the option.
    assert_eq!(run(&dir, &mut account).outcome(), (4, 0, 0));
    assert_eq!(run_all(&dir, &mut account).outcome(), (2, 4, 0));
    // The default workspace moved on, and the one without changes is still at the saved revision.
    account.revisions.insert(id(1001), "edited".into());
    assert_eq!(run_all(&dir, &mut account).outcome(), (2, 6, 0));
    let mut wanted = all_files();
    wanted.extend([
        "Doc 1 - Part Studio (2).onshape-bundle",
        "Doc 1 - Sheet (2).pdf",
    ]);
    wanted.sort_unstable();
    assert_eq!(files(&dir), wanted);
    account.calls.clear();
    let again = run_all(&dir, &mut account);
    assert_eq!((again.outcome(), again.summary.renamed), ((0, 8, 0), 0));
    assert_eq!(files(&dir), wanted);
    assert_eq!(
        account.count(|p| p.contains("/e/") || p.contains("/externaldata/")),
        0
    );
    // The default workspace is changed to the other one: its files keep their names.
    account.pages = vec![page(
        vec![
            with(document(1), "defaultWorkspace", json!({"id": id(2001)})),
            document(2),
        ],
        None,
    )];
    let changed = run(&dir, &mut account);
    assert_eq!((changed.outcome(), changed.summary.renamed), ((0, 4, 0), 0));
    assert_eq!(files(&dir), wanted);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_renamed_document_renames_the_bundles_of_all_its_workspaces() {
    let dir = tests::dir();
    let mut account = branched();
    account.tabs.clear();
    assert_eq!(run_all(&dir, &mut account).outcome(), (3, 0, 0));
    // Without the state file, a bundle still says which workspace it is named after.
    std::fs::remove_file(dir.join("state")).unwrap();
    let renamed = with(document(1), "name", json!("Doc one"));
    account.pages = vec![page(vec![renamed, document(2)], None)];
    let run = run_all(&dir, &mut account);
    assert_eq!((run.outcome(), run.summary.renamed), ((0, 1, 0), 2));
    assert_eq!(
        files(&dir),
        [
            "Doc 2 - Part Studio.onshape-bundle",
            "Doc one - Part Studio.onshape-bundle",
            "Doc one - workspace New lid_ - Part Studio.onshape-bundle",
        ]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_unusable_answer_about_workspaces_fails_only_the_other_ones() {
    let row = |value: Value| Reply::new(200, value.to_string());
    let long = format!("{}/e/{}", id(2001), id(3));
    for (reply, reason) in [
        (Reply::new(400, String::new()), "answered 400"),
        (Reply::new(403, String::new()), "refused access"),
        (Reply::new(404, String::new()), "couldn't find"),
        (Reply::new(500, String::new()), "is unavailable"),
        (Reply::new(200, "not json".into()), "could not be read"),
        (row(json!({"items": []})), "cannot read"),
        (row(json!([])), "cannot read"),
        (row(json!([{"id": id(2001)}])), "cannot read"),
        (row(json!([{"name": "x"}])), "cannot read"),
        (row(json!([{"id": "a/b", "name": "x"}])), "cannot read"),
        (row(json!([{"id": long, "name": "x"}])), "cannot read"),
    ] {
        let dir = tests::dir();
        let mut account = branched();
        account.workspaces.insert(id(1), reply);
        let run = run_all(&dir, &mut account);
        assert_eq!(run.outcome(), (4, 0, 1), "{reason}");
        assert_eq!(run.halted(), None);
        assert_eq!(files(&dir), DEFAULT_FILES);
        assert!(run
            .summary
            .failure_guidance()
            .starts_with("1 failed: the other workspaces"));
        let list = std::fs::read_to_string(dir.join(FAILED_LIST)).unwrap();
        let line = list.lines().last().unwrap();
        assert!(
            line.starts_with("Doc 1 (other workspaces)\t\tThe other workspaces of this document"),
            "{line}"
        );
        assert!(line.contains(reason), "{line}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn the_same_bad_answer_five_times_ends_the_questions_but_not_the_run() {
    let dir = tests::dir();
    let mut account = branched();
    account.pages = vec![page((1..=8).map(document).collect(), None)];
    for n in 1..=8 {
        account
            .workspaces
            .insert(id(n), Reply::new(200, "{}".into()));
    }
    let run = run_all(&dir, &mut account);
    // Every document is counted, and all default drawings are saved.
    assert_eq!(run.outcome(), (16, 0, 8));
    assert_eq!(run.halted(), None);
    assert_eq!(account.count(|p| p.ends_with("/workspaces")), 5);
    let list = std::fs::read_to_string(dir.join(FAILED_LIST)).unwrap();
    assert_eq!(list.matches("were not asked for").count(), 3, "{list}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_workspace_that_does_not_open_is_named_and_the_rest_is_saved() {
    let dir = tests::dir();
    let mut account = branched();
    account.refused = Some(id(2001));
    let run = run_all(&dir, &mut account);
    assert_eq!(run.outcome(), (4, 0, 1));
    assert_eq!(files(&dir), DEFAULT_FILES);
    let list = std::fs::read_to_string(dir.join(FAILED_LIST)).unwrap();
    let line = list.lines().last().unwrap();
    assert!(line.starts_with("Doc 1 (workspace New lid?)\t\t"), "{line}");
    assert!(line.ends_with(&format!("/documents/{}/w/{}", id(1), id(2001))));
    let log = std::fs::read_to_string(dir.join("lifeboat-onshape.log")).unwrap();
    assert!(!log.contains("Doc ") && !log.contains("New lid"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_document_without_a_default_workspace_still_has_its_workspaces_saved() {
    let dir = tests::dir();
    let mut account = branched();
    account.pages = vec![page(
        vec![with(document(1), "defaultWorkspace", Value::Null)],
        None,
    )];
    account
        .workspaces
        .insert(id(1), workspaces(&[(2001, "New lid?")]));
    let run = run_all(&dir, &mut account);
    assert_eq!(run.outcome(), (2, 0, 1));
    assert_eq!(files(&dir), OTHER_FILES);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_export_of_links_never_asks_about_other_workspaces() {
    let dir = tests::dir();
    let mut account = branched();
    let mut opts = options(&dir);
    opts.all_workspaces = true;
    let link = format!("https://cad.onshape.com/documents/{}/w/{}", id(1), id(1001));
    let summary = export_with_transport(
        &[link],
        &opts,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        &mut account,
        &TestClock(RefCell::new(UNIX_EPOCH)),
    )
    .unwrap();
    assert_eq!((summary.saved, summary.failed), (2, 0));
    assert_eq!(account.count(|p| p.ends_with("/workspaces")), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Exports with the choice stored for the output folder.
fn run_sorted(folder: &Path, account: &mut Account, choice: Folders) -> Run {
    let mut opts = options(folder);
    opts.folders = choice;
    run_options(&opts, account, Arc::new(AtomicBool::new(false)), &|| true)
}

#[test]
fn files_are_sorted_into_onshape_and_document_folders_once() {
    let row = folder(4);
    let folder = tests::dir();
    let account = || {
        Account::new(vec![page(
            vec![
                document(1),
                row.clone(),
                with(document(3), "name", json!("Doc 1")),
            ],
            None,
        )])
        .folder(4, vec![page(vec![document(2)], None)])
    };
    let files = [
        folder.join("Doc 1").join("Part Studio.onshape-bundle"),
        folder.join("Doc 1 (2)").join("Part Studio.onshape-bundle"),
        folder
            .join("Folder 4")
            .join("Doc 2")
            .join("Part Studio.onshape-bundle"),
    ];
    let mut first = account();
    let run = run_sorted(&folder, &mut first, Folders::Stored);
    assert_eq!(run.outcome(), (3, 0, 0));
    for file in &files {
        assert!(file.is_file(), "{}", file.display());
    }
    // Without the progress file, the bundles are found in their folders again.
    std::fs::remove_file(folder.join("state")).unwrap();
    for _ in 0..2 {
        let mut again = account();
        let run = run_sorted(&folder, &mut again, Folders::Stored);
        assert_eq!(run.outcome(), (0, 3, 0));
        assert_eq!(again.count(|p| p.ends_with("/features")), 0);
    }
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn saved_files_never_move_when_folders_are_switched_on() {
    let folder = tests::dir();
    let account = |documents: Vec<Value>| Account::new(vec![page(documents, None)]);
    let flat = folder.join("Doc 1 - Part Studio.onshape-bundle");
    let run = run_sorted(
        &folder,
        &mut account(vec![document(1)]),
        Folders::Chosen(false),
    );
    assert_eq!(run.outcome(), (1, 0, 0));
    assert!(flat.is_file());
    let both = || vec![document(1), document(2)];
    let run = run_sorted(&folder, &mut account(both()), Folders::Chosen(true));
    assert_eq!(run.outcome(), (1, 1, 0));
    assert!(flat.is_file());
    assert!(folder
        .join("Doc 2")
        .join("Part Studio.onshape-bundle")
        .is_file());
    // A skipped document gets no folder, and a renamed one keeps its files where they are.
    assert!(!folder.join("Doc 1").exists());
    let renamed = vec![document(1), with(document(2), "name", json!("New name"))];
    let run = run_sorted(&folder, &mut account(renamed), Folders::Stored);
    assert_eq!(run.outcome(), (0, 2, 0));
    assert!(!folder.join("New name").exists());
    assert!(folder
        .join("Doc 2")
        .join("Part Studio.onshape-bundle")
        .is_file());
    std::fs::remove_dir_all(folder).unwrap();
}
