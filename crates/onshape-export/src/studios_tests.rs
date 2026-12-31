//! Exports of Feature Studios and Variable Studios.
use super::waiting_tests::{answer, id, write_download, TestClock};
use super::*;
use crate::test_support::tmp_dir;

const CODE: &str = "FeatureScript 2368;\r\n// gears\n";

/// One document with a Feature Studio, a Variable Studio, and a Part Studio, in this order.
struct Account {
    asked: Vec<String>,
    mid: &'static str,
    code: &'static str,
    /// Tabs listed beside the Part Studio.
    tabs: Vec<Value>,
    /// Every request about variables is answered with this status.
    variables: u16,
}
impl Account {
    fn new() -> Self {
        Self {
            asked: Vec::new(),
            mid: "mid",
            code: CODE,
            tabs: vec![
                json!({"id": "code", "name": "Helpers", "elementType": "FEATURESTUDIO"}),
                json!({"id": "vars", "name": "Sizes", "elementType": "VARIABLESTUDIO"}),
                json!({"id": "gear", "name": "Gear", "elementType": "PARTSTUDIO"}),
            ],
            variables: 200,
        }
    }
    fn count(&self, part: &str) -> usize {
        self.asked.iter().filter(|path| path.contains(part)).count()
    }
    fn first(&self, part: &str) -> usize {
        self.asked
            .iter()
            .position(|path| path.contains(part))
            .unwrap_or_else(|| panic!("never asked: {part}"))
    }
}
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
        self.asked.push(path.to_owned());
        if path.starts_with("/variables/") && self.variables != 200 {
            return answer(self.variables, String::new(), None).unwrap();
        }
        let value = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"})
        } else if path == "/documents" {
            let item = json!({"id": id(1), "name": "Doc", "defaultWorkspace": {"id": id(2)}});
            json!({"items": [item], "next": null})
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": self.mid})
        } else if path.ends_with("/elements") {
            json!(self.tabs)
        } else if path.starts_with("/featurestudios/") {
            json!({"contents": self.code, "serializationVersion": "1"})
        } else if path.starts_with("/variables/") {
            json!([{"variables": [{"name": "width", "expression": "4 mm"}]}])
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

fn run(dir: &Path, account: &mut Account) -> Summary {
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts.wait_for_allowance = true;
    opts.shapes_first = true;
    let clock = TestClock::new();
    export_all_with_transport(&opts, &|_| {}, Arc::default(), account, &clock, &|_| true).unwrap()
}

#[test]
fn studios_are_saved_skipped_and_saved_again_after_an_edit() {
    let dir = tmp_dir("studios");
    let out = dir.join("out");
    let code = out.join("Doc - Helpers.fs");
    let variables = out.join("Doc - Sizes.variables.json");
    let mut account = Account::new();
    let summary = run(&dir, &mut account);
    assert_eq!((summary.saved, summary.failed), (3, 0));
    assert!(summary.not_saved.is_empty());
    // Onshape has no address for the variables of a revision.
    let of_studio = format!("/variables/d/{}/w/{}/e/", id(1), id(2));
    assert_eq!(account.count(&of_studio), 2, "{:?}", account.asked);
    assert_eq!(std::fs::read(&code).unwrap(), CODE.as_bytes());
    let saved: Value = serde_json::from_slice(&std::fs::read(&variables).unwrap()).unwrap();
    assert_eq!(saved[0]["variables"][0]["expression"], "4 mm");
    // After the shape, and before the history.
    assert!(account.first("/export/step") < account.first("/featurestudios/"));
    assert!(account.first("/variables/") < account.first("/e/gear/features"));
    // As an uploaded file, so that no version of the app reads it as anything else.
    let rows: Vec<Value> =
        serde_json::from_slice(&std::fs::read(out.join("state.json")).unwrap()).unwrap();
    let uploaded = rows.iter().filter(|row| row["uploaded"] == true).count();
    assert_eq!(uploaded, 2);
    assert!(verify(&out.join("state.json")).unwrap().ok());

    let mut account = Account::new();
    let summary = run(&dir, &mut account);
    assert_eq!((summary.saved, summary.skipped), (0, 3));
    assert_eq!(
        account.count("/featurestudios/") + account.count("/variables/"),
        0
    );

    let mut account = Account::new();
    (account.mid, account.code) = ("edited", "");
    let summary = run(&dir, &mut account);
    assert_eq!((summary.saved, summary.failed), (3, 0));
    // An empty one is done, and the earlier file is kept.
    assert_eq!(
        std::fs::read(out.join("Doc - Helpers (2).fs")).unwrap(),
        b""
    );
    assert_eq!(std::fs::read(&code).unwrap(), CODE.as_bytes());
    assert!(out.join("Doc - Sizes (2).variables.json").is_file());
    let mut account = Account::new();
    (account.mid, account.code) = ("edited", "");
    assert_eq!(run(&dir, &mut account).skipped, 3);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn refused_studios_are_given_up_on_and_never_stop_the_export() {
    let dir = tmp_dir("studios-refused");
    let mut account = Account::new();
    account.variables = 404;
    account.tabs = (0..8)
        .map(|n| json!({"id": format!("v{n}"), "name": format!("Sizes {n}"), "elementType": "VARIABLESTUDIO"}))
        .collect();
    account
        .tabs
        .push(json!({"id": "gear", "name": "Gear", "elementType": "PARTSTUDIO"}));
    let summary = run(&dir, &mut account);
    assert!(summary.halted.is_none(), "{:?}", summary.halted);
    assert_eq!((summary.saved, summary.failed), (1, 8));
    // Only the first 5 are asked for, each some times, and the history still follows. That one asks
    // for the variables of the Part Studio itself.
    let asked: HashSet<&String> = account
        .asked
        .iter()
        .filter(|path| path.starts_with("/variables/") && !path.contains("/e/gear/"))
        .collect();
    assert_eq!(asked.len(), 5);
    let histories = account.asked.iter().filter(|p| p.ends_with("/features"));
    assert_eq!(histories.count(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}
