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
