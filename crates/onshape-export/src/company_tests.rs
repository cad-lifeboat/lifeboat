//! "All documents I own", with the documents of a company or school, and at another address.
use super::*;

const COMPANY: &str = "00000000000000000000cccc";
const HOST: &str = "acme.onshape.com";

fn company_document(n: usize) -> Value {
    with(document(n), "owner", json!({"id": COMPANY, "type": 1}))
}
fn shared_document(n: usize) -> Value {
    with(document(n), "owner", json!({"id": OTHER, "type": 0}))
}

/// An account that also notes the site each request and page load goes to.
struct Sites {
    account: Account,
    asked: std::collections::BTreeSet<String>,
}
impl Sites {
    fn new(pages: Vec<Reply>) -> Self {
        Self {
            account: Account::new(pages),
            asked: Default::default(),
        }
    }
    fn only(&self) -> Vec<&str> {
        self.asked.iter().map(String::as_str).collect()
    }
}
impl Transport for Sites {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        self.account.call(method, path, query, body, binary)
    }
    fn navigate(&mut self, origin: &str) -> Result<(), String> {
        self.asked.insert(origin.trim_end_matches('/').into());
        Ok(())
    }
    fn call_origin(
        &mut self,
        origin: &str,
        method: &str,
        path: &str,
        query: &str,
        body: Option<Value>,
        binary: bool,
    ) -> Result<Response, String> {
        self.asked.insert(origin.into());
        self.account.call(method, path, query, body, binary)
    }
}

fn export(opts: &Options, sites: &mut Sites) -> (Summary, Vec<Event>) {
    let events = RefCell::new(vec![]);
    let summary = export_all_with_transport(
        opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        sites,
        &TestClock(RefCell::new(UNIX_EPOCH)),
        &|_| true,
    )
    .unwrap();
    (summary, events.into_inner())
}
fn listed(events: &[Event]) -> Value {
    let event = events.iter().find(|e| matches!(e, Event::Listed { .. }));
    serde_json::to_value(event.unwrap()).unwrap()
}
fn three_owners() -> Vec<Reply> {
    vec![page(
        vec![document(1), company_document(2), shared_document(3)],
        None,
    )]
}

#[test]
fn company_documents_are_left_out_unless_asked_for() {
    let folder = tests::dir();
    let mut sites = Sites::new(three_owners());
    let (summary, events) = export(&options(&folder), &mut sites);
    assert_eq!(
        listed(&events),
        json!({"type": "listed", "documents": 1, "not_owned": 2, "trashed": 0, "folders": 0, "folders_not_opened": 0})
    );
    assert_eq!((summary.saved, summary.failed), (1, 0));
    assert_eq!(sites.account.count(|p| p.contains(&id(2))), 0);
    assert_eq!(sites.only(), ["https://cad.onshape.com"]);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn asking_for_company_documents_takes_no_private_share_and_saves_nothing_twice() {
    let folder = tests::dir();
    let mut sites = Sites::new(three_owners());
    let mut opts = options(&folder);
    export(&opts, &mut sites);
    opts.company_documents = true;
    let (summary, events) = export(&opts, &mut sites);
    let event = listed(&events);
    assert_eq!(event["documents"], 2);
    assert_eq!(event["company"], 1);
    assert_eq!(event["not_owned"], 1);
    assert_eq!((summary.saved, summary.skipped, summary.failed), (1, 1, 0));
    assert!(folder.join("Doc 2 - Part Studio.onshape-bundle").is_file());
    assert_eq!(sites.account.count(|p| p.contains(&id(3))), 0);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn another_address_is_the_only_site_asked_and_is_kept_in_the_records() {
    // Onshape may name the next page at either address: only its query is used.
    for named in [HOST, "cad.onshape.com"] {
        let folder = tests::dir();
        let next = NEXT.replace("cad.onshape.com", named);
        let mut sites = Sites::new(vec![
            page(
                vec![
                    company_document(1),
                    with(document(4), "isContainer", json!(true)),
                ],
                Some(&next),
            ),
            page(vec![document(2)], None),
        ]);
        for n in [1, 2] {
            let rows = json!([{"id": id(1000 + n), "name": "Main"}, {"id": id(2000 + n), "name": "Branch"}]);
            let reply = Reply::new(200, rows.to_string());
            sites.account.workspaces.insert(id(n), reply);
        }
        let mut opts = options(&folder);
        opts.host = Some(HOST.into());
        opts.company_documents = true;
        opts.all_workspaces = true;
        let (summary, events) = export(&opts, &mut sites);
        assert_eq!(listed(&events)["host"], HOST);
        assert_eq!(listed(&events)["company"], 1);
        assert_eq!((summary.saved, summary.failed), (2, 0), "{named}");
        assert_eq!(sites.account.list_queries().len(), 3);
        assert_eq!(sites.only(), [format!("https://{HOST}")]);
        let state: Value =
            serde_json::from_slice(&std::fs::read(folder.join("state")).unwrap()).unwrap();
        let rows = state.as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row["host"] == HOST), "{state}");
        // The next run finds them saved.
        let (summary, _) = export(&opts, &mut sites);
        assert_eq!((summary.saved, summary.failed), (0, 0));
        std::fs::remove_dir_all(folder).unwrap();
    }
}

#[test]
fn no_other_site_is_ever_asked() {
    let folder = tests::dir();
    let mut sites = Sites::new(three_owners());
    let mut opts = options(&folder);
    opts.host = Some("acme.example.com".into());
    let result = export_all_with_transport(
        &opts,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        &mut sites,
        &TestClock(RefCell::new(UNIX_EPOCH)),
        &|_| true,
    );
    assert!(result.is_err());
    assert!(sites.asked.is_empty() && sites.account.calls.is_empty());
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn choosing_documents_uses_the_chosen_address_and_the_company_choice() {
    let folder = tests::dir();
    let mut sites = Sites::new(three_owners());
    let mut opts = options(&folder);
    opts.host = Some(HOST.into());
    opts.company_documents = true;
    let list = |sites: &mut Sites| {
        list_documents_with_transport(
            &opts,
            &|_| {},
            Arc::new(AtomicBool::new(false)),
            sites,
            &TestClock(RefCell::new(UNIX_EPOCH)),
        )
        .unwrap()
        .documents
    };
    let listed = list(&mut sites);
    let ids: Vec<&str> = listed.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, [id(1), id(2)]);
    // A missing id fails with a link at that address, and the other one is exported.
    let mut chosen = opts.clone();
    chosen.documents.only = Some([id(2), id(9)].into());
    let (summary, events) = export(&chosen, &mut sites);
    assert_eq!((summary.saved, summary.failed), (1, 1));
    assert_eq!(sites.only(), [format!("https://{HOST}")]);
    let link = events.iter().find_map(|event| match event {
        Event::FailedItem { link, .. } => Some(link.clone()),
        _ => None,
    });
    assert_eq!(link, Some(format!("https://{HOST}/documents/{}", id(9))));
    // The list knows what is saved at that address.
    let saved: Vec<_> = list(&mut sites).iter().map(|d| d.saved).collect();
    assert_eq!(saved, [Some(false), Some(true)]);
    std::fs::remove_dir_all(folder).unwrap();
}
