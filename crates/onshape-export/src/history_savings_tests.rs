//! The same histories with fewer slow requests.
use super::history_savings::{prepare, stands_alone, OFF};
use super::waiting_tests::{answer, id, write_download, TestClock};
use super::*;
use crate::test_support::tmp_dir;
use std::collections::{BTreeMap, VecDeque};

const DOCUMENTS: usize = 60;

/// Sixty documents with a Part Studio that has a feature, and one that has nothing. The first ten
/// hold copies of one tab. In the second run the later half has a new document revision: in
/// documents 45 to 59 the first Part Studio changed, in the others only something else did.
/// Documents 35 to 39 got other workspace units, so the same tab has other bodies, and documents
/// 40 to 44 derive a part from elsewhere.
#[derive(Default)]
struct Account {
    later: bool,
    asked: Vec<String>,
}
impl Account {
    fn count(&self, end: &str) -> usize {
        self.asked.iter().filter(|path| path.ends_with(end)).count()
    }
}
/// The number of the document that a path names.
fn document(path: &str) -> usize {
    let id = path.split('/').nth(3).unwrap();
    usize::from_str_radix(id, 16).unwrap()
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
        query: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.asked.push(path.to_owned());
        let value = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"})
        } else if path == "/documents" {
            let items: Vec<Value> = (0..DOCUMENTS)
                .map(|n| json!({"id": id(n), "name": format!("Doc {n}"), "defaultWorkspace": {"id": id(1000 + n)}}))
                .collect();
            json!({"items": items, "next": null})
        } else if path.ends_with("/currentmicroversion") {
            let changed = self.later && document(path) >= 30;
            json!({"microversion": if changed { "two" } else { "one" }})
        } else if path.ends_with("/elements") {
            let n = document(path);
            let gear = match n {
                0..=9 => "copy".to_owned(),
                45.. if self.later => format!("changed {n}"),
                _ => format!("gear {n}"),
            };
            json!([
                {"id": "gear", "name": "Gear", "elementType": "PARTSTUDIO", "microversionId": gear},
                {"id": "blank", "name": "Blank", "elementType": "PARTSTUDIO", "microversionId": format!("blank {n}")},
            ])
        } else if path.ends_with("/features") {
            let features = if path.ends_with("/blank/features") {
                json!([])
            } else if (40..45).contains(&document(path)) {
                json!([{"featureType": "importDerived", "featureId": "d", "namespace": ""}])
            } else {
                json!([{"featureType": "extrude", "featureId": "e", "namespace": "",
                    "parameters": [{"parameterId": "operationType", "value": "NEW"}]}])
            };
            json!({"serializationVersion": "1.2.3", "features": features})
        } else if path.starts_with("/parts/") && path.ends_with("/blank") {
            json!([])
        } else if path.starts_with("/parts/") {
            json!([{"partId": "p"}])
        } else if path.ends_with("/featurescript") {
            json!({"result": {"bodies": path.split('/').nth(7)}})
        } else if path.ends_with("/bodydetails") {
            let mid = path.split('/').nth(5);
            let units = self.later && (35..40).contains(&document(path));
            // The user left the end mark before the only feature.
            let steps = match query.split('&').next().unwrap() {
                "rollbackBarIndex=1" => 1,
                "rollbackBarIndex=0" | "rollbackBarIndex=-1" => 0,
                other => panic!("asked for the bodies at {other}"),
            };
            json!({"sourceMicroversion": mid, "size": if units { 25.4 } else { 1.0 }, "steps": steps})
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

fn run(dir: &Path, account: &mut Account) {
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts.wait_for_allowance = true;
    opts.shapes_first = true;
    account.asked.clear();
    let clock = TestClock::new();
    let cancel = Arc::default();
    let summary =
        export_all_with_transport(&opts, &|_| {}, cancel, account, &clock, &|_| true).unwrap();
    assert_eq!((summary.failed, summary.halted), (0, None));
    // The check of the saved files accepts what was reused.
    assert!(summary.checked > 0);
    assert_eq!(summary.not_right, 0);
}

/// Of each saved bundle: every member but the manifest, by document, tab, and revision.
type Bundles = BTreeMap<[String; 3], BTreeMap<String, Vec<u8>>>;

fn bundles(dir: &Path) -> Bundles {
    let mut all = Bundles::new();
    for entry in std::fs::read_dir(dir.join("out")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "onshape-bundle") {
            continue;
        }
        let member = |name: &str| bundle::read_member(&path, name).unwrap().unwrap();
        let manifest: Value = serde_json::from_slice(&member("manifest.json")).unwrap();
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let key = [
            text(&manifest["document"]["id"]),
            text(&manifest["root_element"]),
            text(&manifest["document"]["microversion"]),
        ];
        let members = manifest["file_sources"].as_object().unwrap().keys();
        let members = members
            .filter(|name| *name != "manifest.json")
            .map(|name| (name.clone(), member(name)))
            .collect();
        assert!(all.insert(key, members).is_none());
    }
    all
}

/// The requests of both runs for feature lists, evaluations, and body details, and what was saved.
fn two_runs(dir: &Path) -> ([(usize, usize, usize); 2], Bundles) {
    let mut account = Account::default();
    let slow = |account: &Account| {
        let [features, traced, bodies] =
            ["/features", "/featurescript", "/bodydetails"].map(|end| account.count(end));
        (features, traced, bodies)
    };
    run(dir, &mut account);
    let first = slow(&account);
    account.later = true;
    run(dir, &mut account);
    ([first, slow(&account)], bundles(dir))
}

#[test]
fn the_same_histories_are_saved_with_fewer_slow_requests() {
    let before_dir = tmp_dir("history-before");
    OFF.with(|off| off.set(true));
    let (before, old) = two_runs(&before_dir);
    OFF.with(|off| off.set(false));
    let after_dir = tmp_dir("history-after");
    let (after, new) = two_runs(&after_dir);
    // Feature lists and evaluations: 360 before, 260 now. No body details are asked for twice.
    assert_eq!(before, [(120, 120, 120), (60, 60, 60)]);
    assert_eq!(after, [(120, 60, 120), (55, 25, 60)]);
    assert_eq!(old.len(), 3 * DOCUMENTS);
    assert!(old.keys().eq(new.keys()));
    for (key, mut members) in old {
        // The one difference: nothing was evaluated where there is nothing.
        if key[1] == "blank" {
            let traced = "partstudios/blank/featurescript-final.json";
            assert!(members.remove(traced).is_some());
        }
        assert_eq!(members, new[&key], "{key:?}");
    }
    // A reused answer says at which document revision it was asked.
    let path = std::fs::read_dir(after_dir.join("out"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("Doc 30 - Gear (2)")
                && path.extension().is_some_and(|e| e == "onshape-bundle")
        })
        .unwrap();
    let manifest = bundle::read_member(&path, "manifest.json")
        .unwrap()
        .unwrap();
    let manifest: Value = serde_json::from_slice(&manifest).unwrap();
    let sources = &manifest["file_sources"];
    assert_eq!(
        sources["partstudios/gear/features.json"]["microversion"],
        "one"
    );
    assert_eq!(
        sources["partstudios/gear/sketches.json"]["microversion"],
        "two"
    );
    assert_eq!(manifest["elements"][0]["microversionId"], "gear 30");
    std::fs::remove_dir_all(before_dir).unwrap();
    std::fs::remove_dir_all(after_dir).unwrap();
}

#[test]
fn the_last_bodies_are_of_the_finished_design_wherever_the_end_mark_is() {
    let dir = tmp_dir("history-end-mark");
    run(&dir, &mut Account::default());
    let mut seen = 0;
    for members in bundles(&dir).values() {
        for (name, bytes) in members {
            let Some((_, file)) = name.split_once("/bodydetails/") else {
                continue;
            };
            if file == "index.json" {
                continue;
            }
            let bodies: Value = serde_json::from_slice(bytes).unwrap();
            let index = file.strip_suffix(".json").unwrap();
            assert_eq!(bodies["steps"].to_string(), index, "{name}");
            seen += 1;
        }
    }
    // Two of each Part Studio with a feature.
    assert_eq!(seen, 2 * DOCUMENTS);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_a_part_studio_that_uses_nothing_from_outside_stands_alone() {
    let answer = |feature: Value| json!({"features": [feature]});
    let own = json!({"featureType": "extrude", "namespace": "",
        "parameters": [{"btType": "BTMParameterQuantity-147", "expression": "5 mm"}]});
    assert!(stands_alone(&answer(own)));
    for outside in [
        json!({"featureType": "importDerived"}),
        json!({"featureType": "importForeign"}),
        json!({"featureType": "gear", "namespace": "e123::m456"}),
        json!({"featureType": "extrude", "parameters": [{"expression": "#width / 2"}]}),
        json!({"featureType": "extrude", "parameters": [{"btType": "BTMParameterReferenceBlob-1679"}]}),
        json!({}),
    ] {
        assert!(!stands_alone(&answer(outside.clone())), "{outside}");
    }
    assert!(!stands_alone(&json!({})));
}

#[test]
fn documents_that_are_complete_soonest_come_first() {
    let item = |document: usize, tab: &str| {
        let link = format!(
            "https://cad.onshape.com/documents/{}/w/{}",
            id(document),
            id(1000)
        );
        Item {
            document: Document {
                link: parse_link(&link).unwrap(),
                mid: "mid".into(),
                name: "Doc".into(),
                workspace: None,
            },
            tab: json!({"id": tab}),
        }
    };
    let queue = || -> VecDeque<Item> {
        [(1, "a"), (1, "b"), (1, "c"), (2, "d"), (3, "e"), (3, "f")]
            .map(|(document, tab)| item(document, tab))
            .into()
    };
    let order = |newest_first: bool| {
        let mut queue = queue();
        let state = resume::State::default();
        prepare(&mut queue, &state, newest_first, &mut Default::default());
        let tabs = queue.iter().map(|item| item.tab["id"].as_str().unwrap());
        tabs.collect::<String>()
    };
    assert_eq!(order(false), "defabc");
    assert_eq!(order(true), "abcdef");
}

/// Onshape refuses the first evaluation.
#[derive(Default)]
struct RefusedOnce {
    asked: Vec<String>,
}
impl Transport for RefusedOnce {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.asked.push(path.to_owned());
        let asked = self.asked.iter().filter(|p| p.ends_with("/featurescript"));
        if path.ends_with("/featurescript") && asked.count() == 1 {
            return answer(400, String::new(), None).unwrap();
        }
        let value = if path.ends_with("/features") {
            json!({"features": [{"featureType": "newSketch", "featureId": "s"}]})
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": "mid"})
        } else {
            json!({})
        };
        answer(200, value.to_string(), None).unwrap()
    }
}

#[test]
fn a_further_try_does_not_ask_for_the_feature_list_again() {
    let dir = tmp_dir("history-once");
    let opts = Options::new(dir.join("profile"), dir.clone());
    let clock = TestClock::new();
    let mut account = RefusedOnce::default();
    let mut f = Fetcher::new(
        &mut account,
        &clock,
        &|_| {},
        Arc::new(AtomicBool::new(false)),
        Duration::ZERO,
    );
    let link = format!("https://cad.onshape.com/documents/{}/w/{}", id(1), id(2));
    let link = parse_link(&link).unwrap();
    let tab = json!({"id": "gear", "name": "Gear"});
    let mut save = || bundle::save(&mut f, &link, "mid", "Doc", None, &tab, &opts);
    assert!(save().is_err());
    assert!(save().is_ok());
    let asked = |end: &str| account.asked.iter().filter(|p| p.ends_with(end)).count();
    assert_eq!((asked("/features"), asked("/featurescript")), (1, 2));
    std::fs::remove_dir_all(dir).unwrap();
}
