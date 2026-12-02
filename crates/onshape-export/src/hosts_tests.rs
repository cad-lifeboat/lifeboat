use super::*;
use std::cell::RefCell;

const ID: &str = "0123456789abcdef01234567";

struct Fake {
    navigations: Vec<String>,
    requests: Vec<(String, String)>,
    probes: usize,
}
impl Transport for Fake {
    fn navigate(&mut self, origin: &str) -> Result<(), String> {
        self.navigations.push(origin.into());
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
        self.requests.push((origin.into(), path.into()));
        self.call(method, path, query, body, binary)
    }
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let text = if path == "/users/sessioninfo" {
            self.probes += 1;
            if self.probes % 2 == 1 { "" } else { "{}" }.into()
        } else if path.ends_with("currentmicroversion") {
            json!({"microversion":"mid"}).to_string()
        } else if path.ends_with("/elements") {
            json!([{"id":ID,"name":"Assembly","elementType":"ASSEMBLY"}]).to_string()
        } else if path == format!("/documents/{ID}") {
            json!({"name":"Document"}).to_string()
        } else {
            panic!("unexpected request {path}");
        };
        Ok(Response {
            status: 200,
            text,
            retry_after: None,
        })
    }
}
struct NoWait;
impl Clock for NoWait {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH
    }
    fn sleep(&self, _: Duration) {}
}

#[test]
fn enterprise_transport_and_hosted_resume() {
    let root = std::env::temp_dir().join(format!("onshape-hosts-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let output = root.join("saved.step");
    std::fs::write(&output, b"step").unwrap();
    let state_path = root.join("state.json");
    // Historical files lack a host.
    std::fs::write(
        &state_path,
        json!([{
            "document":ID, "element":ID, "microversion":"mid", "path":output
        }])
        .to_string(),
    )
    .unwrap();
    let mut state = resume::load(Some(&state_path)).unwrap();
    assert_eq!(state[0].host, "cad.onshape.com");
    assert!(resume::saved_host(&state, "cad.onshape.com", ID, ID, "mid"));
    assert!(!resume::saved_host(
        &state,
        "acme.onshape.com",
        ID,
        ID,
        "mid"
    ));
    state.push(resume::HostedRecord {
        host: "acme.onshape.com".into(),
        record: resume::Record {
            document: ID.into(),
            element: ID.into(),
            microversion: "mid".into(),
            path: output.clone(),
            step_path: None,
        },
    });
    resume::store(Some(&state_path), &state).unwrap();
    let mut opts = Options::new(root.join("profile"), root.clone());
    opts.state_file = Some(state_path.clone());
    let mut fake = Fake {
        navigations: vec![],
        requests: vec![],
        probes: 0,
    };
    let events = RefCell::new(Vec::new());
    let run = |links: &[String], fake: &mut Fake| {
        export_with_transport(
            links,
            &opts,
            &|e| events.borrow_mut().push(e),
            Arc::new(AtomicBool::new(false)),
            fake,
            &NoWait,
        )
        .unwrap()
    };
    let link = |host: &str| format!("https://{host}/documents/{ID}/w/{ID}");
    let result = run(&[link("acme.onshape.com")], &mut fake);
    assert_eq!((result.failed, result.skipped), (0, 1));
    assert_eq!(fake.navigations, ["https://acme.onshape.com/"]);
    assert!(!fake.requests.is_empty());
    assert!(fake
        .requests
        .iter()
        .all(|(origin, _)| origin == "https://acme.onshape.com"));
    assert!(events
        .borrow()
        .iter()
        .any(|e| matches!(e, Event::Step { text }
        if text == "Sign in to acme.onshape.com in the browser window.")));
    let result = run(
        &[
            link("acme.onshape.com"),
            link("cad.onshape.com"),
            link("acme.onshape.com"),
        ],
        &mut fake,
    );
    assert_eq!((result.failed, result.skipped), (0, 2));
    assert_eq!(
        &fake.navigations[1..],
        ["https://acme.onshape.com/", "https://cad.onshape.com/"]
    );
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|e| matches!(e, Event::SignInNeeded))
            .count(),
        3
    );
    let state = resume::load(Some(&state_path)).unwrap();
    assert_eq!(state.len(), 2);
    for host in ["acme.onshape.com", "cad.onshape.com"] {
        assert!(resume::saved_host(&state, host, ID, ID, "mid"));
    }
    std::fs::remove_dir_all(root).unwrap();
}

/// A company host whose sign-in goes through a single sign-on page on another site: the window
/// is away from Onshape (status 0) for a while, also in the middle of the export, and the export
/// waits for the person instead of giving up.
struct SingleSignOn {
    away: usize,
    calls: Vec<String>,
}
impl Transport for SingleSignOn {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.calls.push(path.into());
        // Off to the identity provider for the first probes, and once more when the export
        // first asks for the document (a session that ran out and was sent back to sign in).
        let away = self.away > 0
            || (path == format!("/documents/{ID}")
                && self.calls.iter().filter(|c| *c == path).count() == 1);
        if away {
            self.away = self.away.saturating_sub(1);
            return Ok(Response {
                status: 0,
                text: String::new(),
                retry_after: None,
            });
        }
        let text = if path == "/users/sessioninfo" {
            "{}".into()
        } else if path.ends_with("currentmicroversion") {
            json!({"microversion":"mid"}).to_string()
        } else if path.ends_with("/elements") {
            json!([{"id":ID,"name":"Assembly","elementType":"ASSEMBLY"}]).to_string()
        } else if path == format!("/documents/{ID}") {
            json!({"name":"Document"}).to_string()
        } else {
            panic!("unexpected request {path}");
        };
        Ok(Response {
            status: 200,
            text,
            retry_after: None,
        })
    }
}

#[test]
fn enterprise_single_sign_on_page_waits() {
    let root = std::env::temp_dir().join(format!("onshape-sso-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let output = root.join("saved.step");
    std::fs::write(&output, b"step").unwrap();
    let state_path = root.join("state.json");
    let state = vec![resume::HostedRecord {
        host: "acme.onshape.com".into(),
        record: resume::Record {
            document: ID.into(),
            element: ID.into(),
            microversion: "mid".into(),
            path: output,
            step_path: None,
        },
    }];
    resume::store(Some(&state_path), &state).unwrap();
    let mut opts = Options::new(root.join("profile"), root.clone());
    opts.state_file = Some(state_path);
    let mut sso = SingleSignOn {
        away: 3,
        calls: vec![],
    };
    let events = RefCell::new(Vec::new());
    let result = export_with_transport(
        &[format!("https://acme.onshape.com/documents/{ID}/w/{ID}")],
        &opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        &mut sso,
        &NoWait,
    )
    .unwrap();
    assert_eq!((result.failed, result.skipped), (0, 1));
    assert!(
        sso.calls
            .iter()
            .filter(|c| *c == "/users/sessioninfo")
            .count()
            >= 4
    );
    assert!(events
        .borrow()
        .iter()
        .any(|e| matches!(e, Event::Step { text }
        if text == "Sign in to acme.onshape.com in the browser window.")));
    std::fs::remove_dir_all(root).unwrap();
}
