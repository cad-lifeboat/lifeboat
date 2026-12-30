//! One STEP file for each configuration, beside the default one.
use super::waiting_tests::TestClock;
use super::*;
use crate::test_support::tmp_dir;
use std::cell::RefCell;

const ID: &str = "0123456789abcdef01234567";
const TAB: &str = "abcdef0123456789abcdef01";

/// A document with one tab, which has a list of sizes, a checkbox, and a number.
#[derive(Default)]
struct Server {
    part_studio: bool,
    /// Assemblies besides the first one.
    more: usize,
    /// Tabs for which the choice is not taken.
    ignored: Vec<String>,
    /// Translations of those tabs, by their place in `made`.
    plain: HashSet<usize>,
    /// The whole document is linked, not only the first tab.
    all_tabs: bool,
    asked: Vec<String>,
    /// The configuration of each translation started; None is the default one.
    made: Vec<Option<String>>,
}

impl Server {
    fn configured(&self) -> Vec<String> {
        self.made.iter().flatten().cloned().collect()
    }
    /// "same" is a size Onshape does not take, and "broken" one it cannot build. Numbering and
    /// header differ each time.
    fn step(&self, id: usize) -> String {
        let chosen = self.made[id].as_deref().unwrap_or("");
        let chosen = if self.plain.contains(&id) { "" } else { chosen };
        let size = if chosen.contains("List_s=large") {
            2.0
        } else {
            1.0
        };
        let holes = if chosen.contains("holes=true") {
            0.5
        } else {
            0.0
        };
        format!("ISO-10303-21;\nHEADER;FILE_NAME('{id}');ENDSEC;\nDATA;\n#{id}7=CARTESIAN_POINT('p;{id}',({size:.1},{holes},0.));\nENDSEC;\nEND-ISO-10303-21;\n")
    }
}

impl Transport for Server {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        _: &str,
        body: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.asked.push(path.to_owned());
        let kind = if self.part_studio {
            "PARTSTUDIO"
        } else {
            "ASSEMBLY"
        };
        let text = if path.ends_with("/configuration") {
            json!({"configurationParameters": [
                {"btType": "BTMConfigurationParameterEnum-105", "parameterId": "List_s",
                    "defaultValue": "small", "options": [
                        {"option": "small", "optionName": "Small"},
                        {"option": "large", "optionName": "Large"},
                        {"option": "same", "optionName": "Same"},
                        {"option": "broken", "optionName": "Broken"},
                    ]},
                {"btType": "BTMConfigurationParameterBoolean-2550", "parameterId": "holes",
                    "parameterName": "Holes", "defaultValue": false},
                {"btType": "BTMConfigurationParameterQuantity-1826", "parameterId": "len",
                    "parameterName": "Length"},
            ]})
            .to_string()
        } else if path.ends_with("/elements") {
            let tabs = (0..=self.more)
                .map(|n| json!({"id": tab(n), "name": name(n), "elementType": kind}))
                .collect();
            Value::Array(tabs).to_string()
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": "mid"}).to_string()
        } else if path.ends_with("/translations") || path.ends_with("/export/step") {
            let chosen = body.unwrap()["configuration"].as_str().map(str::to_owned);
            let ignored = self.ignored.iter().any(|id| path.contains(id.as_str()));
            let broken = !ignored
                && chosen
                    .as_deref()
                    .is_some_and(|c| c.contains("List_s=broken"));
            if ignored {
                self.plain.insert(self.made.len());
            }
            self.made.push(chosen);
            if broken {
                json!({"requestState": "FAILED"}).to_string()
            } else {
                json!({"requestState": "DONE", "resultExternalDataIds": [format!("{}", self.made.len() - 1)]})
                    .to_string()
            }
        } else if let Some((_, id)) = path.split_once("/externaldata/") {
            self.step(id.parse().unwrap())
        } else if path.starts_with("/parts/") {
            json!([{"partId": "a", "bodyType": "solid"}]).to_string()
        } else if path.ends_with("/features") {
            json!({"features": [{"featureType": "extrude", "featureId": "e"}]}).to_string()
        } else {
            "{}".into()
        };
        Ok(Response {
            status: 200,
            text,
            retry_after: None,
            remaining: None,
        })
    }
}

fn tab(n: usize) -> String {
    match n {
        0 => TAB.to_owned(),
        n => format!("{n:024x}"),
    }
}

fn name(n: usize) -> String {
    match n {
        0 => "Top".to_owned(),
        n => format!("Top {n}"),
    }
}

fn options(dir: &Path) -> Options {
    let mut opts = Options::new(dir.join("profile"), dir.to_path_buf());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("state"));
    opts.configurations = true;
    opts
}

fn run(opts: &Options, server: &mut Server) -> (Summary, Vec<Event>) {
    let events = RefCell::new(Vec::new());
    let mut link = format!("https://cad.onshape.com/documents/{ID}/w/{ID}");
    if !server.all_tabs {
        link += &format!("/e/{TAB}");
    }
    let summary = export_with_transport(
        &[link],
        opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        server,
        &TestClock::new(),
    )
    .unwrap();
    (summary, events.into_inner())
}

#[test]
fn each_configuration_is_saved_once_and_only_when_its_shape_is_new() {
    let dir = tmp_dir("configurations");
    let mut server = Server::default();
    let mut without = options(&dir);
    without.configurations = false;
    run(&without, &mut server);
    assert!(server.configured().is_empty());
    assert!(!server.asked.iter().any(|p| p.ends_with("/configuration")));
    assert!(!dir.join("state.configurations").exists());
    let progress = std::fs::read(dir.join("state")).unwrap();

    let (summary, events) = run(&options(&dir), &mut server);
    assert_eq!((summary.skipped, summary.failed), (1, 0));
    assert_eq!(server.configured().len(), 7);
    assert_eq!(server.configured()[0], "List_s=small;holes=true");
    for name in ["Small, Holes on", "Large, Holes off", "Large, Holes on"] {
        assert!(
            dir.join(format!("onshape - Top ({name}).step")).is_file(),
            "{name}"
        );
    }
    for name in ["Same, Holes off", "Same, Holes on", "Broken, Holes off"] {
        assert!(!dir.join(format!("onshape - Top ({name}).step")).exists());
    }
    let told = |wanted: &str| {
        events
            .iter()
            .any(|e| matches!(e, Event::Step { text } if text.contains(wanted)))
    };
    assert!(told("no list of values for Length"));
    assert!(told("the same shape"));
    assert!(told("cannot build"));
    assert_eq!(std::fs::read(dir.join("state")).unwrap(), progress);
    let report = verify(&dir.join("state")).unwrap();
    assert!(report.ok());
    assert_eq!(report.checked, 4);

    // Nothing is left to ask for.
    server.made.clear();
    server.asked.clear();
    run(&options(&dir), &mut server);
    assert!(server.made.is_empty());
    assert!(!server.asked.iter().any(|p| p.ends_with("/configuration")));

    // Only a file that is gone is made again.
    std::fs::remove_file(dir.join("onshape - Top (Large, Holes off).step")).unwrap();
    run(&options(&dir), &mut server);
    assert_eq!(server.configured(), ["List_s=large;holes=false"]);
    assert!(verify(&dir.join("state")).unwrap().ok());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn with_shapes_first_the_configurations_come_after_the_history() {
    let dir = tmp_dir("configurations-shapes");
    let mut server = Server {
        part_studio: true,
        ..Server::default()
    };
    let mut opts = options(&dir);
    opts.shapes_first = true;
    opts.wait_for_allowance = true;
    run(&opts, &mut server);
    assert_eq!(server.made[0], None);
    assert_eq!(server.configured().len(), 7);
    let last = server
        .asked
        .iter()
        .rposition(|p| p.ends_with("/export/step"))
        .unwrap();
    let history = server
        .asked
        .iter()
        .position(|p| p.ends_with("/features"))
        .unwrap();
    let default = server
        .asked
        .iter()
        .position(|p| p.ends_with("/export/step"));
    assert!(default.unwrap() < history && history < last);
    std::fs::remove_dir_all(dir).unwrap();
}

fn said(events: &[Event], wanted: &str) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::Step { text } if text.contains(wanted)))
        .count()
}

#[test]
fn only_the_default_shape_is_said_once_and_tried_again_only_by_a_newer_request() {
    let dir = tmp_dir("configurations-ignored");
    let mut server = Server {
        ignored: vec![tab(0)],
        ..Server::default()
    };
    let (summary, events) = run(&options(&dir), &mut server);
    assert_eq!(server.configured().len(), 7);
    assert_eq!((summary.same_shape_tabs, summary.failed), (1, 0));
    assert_eq!(said(&events, "for all 7 configurations of Top"), 1);
    assert_eq!(said(&events, "the same shape"), 1);
    assert!(events.iter().any(|e| matches!(
        e,
        Event::Finished {
            same_shape_tabs: 1,
            ..
        }
    )));
    let side = dir.join("state.configurations");
    let noted: Value = serde_json::from_slice(&std::fs::read(&side).unwrap()).unwrap();
    assert_eq!(noted[0]["rows"], json!([]));
    assert_eq!(noted[0]["tried"], 1);

    // The same version asks nothing.
    server.made.clear();
    server.plain.clear();
    let (summary, events) = run(&options(&dir), &mut server);
    assert!(server.made.is_empty());
    assert_eq!(summary.same_shape_tabs, 0);
    assert_eq!(said(&events, "the same shape"), 0);

    // One that asks in another way does, here with success.
    let older = std::fs::read_to_string(&side)
        .unwrap()
        .replace("\"tried\": 1", "\"tried\": 0");
    std::fs::write(&side, older).unwrap();
    server.ignored.clear();
    let (summary, _) = run(&options(&dir), &mut server);
    assert_eq!(server.configured().len(), 7);
    assert_eq!(summary.same_shape_tabs, 0);
    assert!(dir.join("onshape - Top (Large, Holes on).step").is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

fn page_rows(dir: &Path) -> (String, Vec<Value>) {
    let html = std::fs::read_to_string(dir.join("index.html")).unwrap();
    let data = html.split("type=\"application/json\">").nth(1).unwrap();
    let data: Value = serde_json::from_str(data.split("</script>").next().unwrap()).unwrap();
    let rows = data["rows"].as_array().unwrap().clone();
    (data["note"].as_str().unwrap().to_owned(), rows)
}

#[test]
fn the_end_and_the_page_say_how_many_configurations_are_not_saved() {
    let dir = tmp_dir("configurations-default-only");
    let mut opts = options(&dir);
    opts.configurations = false;
    let mut server = Server {
        part_studio: true,
        ..Server::default()
    };
    let lacks = MoreConfigurations {
        tabs: 1,
        in_all: 8,
        saved: 0,
        not_known: 0,
    };
    // The second run finds everything saved, and knows it from the first one.
    for again in [false, true] {
        server.asked.clear();
        let (summary, events) = run(&opts, &mut server);
        assert_eq!(summary.configurations.as_ref(), Some(&lacks));
        assert!(events.iter().any(|e| matches!(
            e,
            Event::Finished { configurations: Some(said), .. } if *said == lacks
        )));
        let (note, rows) = page_rows(&dir);
        assert_eq!(note, more_configurations_text(&lacks));
        assert_eq!(rows[0]["s"], "configurations");
        assert_eq!(
            rows[0]["r"],
            "Onshape has 8 configurations of it, and only the default one is saved. \
             It also takes numbers or texts, saved with their default values."
        );
        // The number comes from the saved history: only saving that asks.
        let asked = server
            .asked
            .iter()
            .filter(|p| p.ends_with("/configuration"));
        assert_eq!(asked.count(), usize::from(!again));
    }

    // With all of them asked for, only the number that Onshape would take is left.
    let (summary, _) = run(&options(&dir), &mut server);
    let left = summary.configurations.unwrap();
    assert_eq!((left.tabs, left.in_all, left.not_known), (1, 0, 0));
    assert_eq!(
        page_rows(&dir).1[0]["r"],
        "It can be configured with numbers or texts, and only their default values are saved."
    );

    // A file that is no longer there is not saved, whatever was noted.
    let gone = configurations::side_files(&dir.join("state"));
    std::fs::remove_file(&gone[0].path).unwrap();
    let (summary, _) = run(&opts, &mut server);
    let left = summary.configurations.unwrap();
    assert_eq!((left.tabs, left.in_all), (1, 8));
    assert_eq!(left.saved, gone.len() as u64 - 1);

    // Without the names, what is saved is not said to be whole.
    std::fs::remove_file(dir.join("state.names")).unwrap();
    let state = resume::load(Some(&dir.join("state"))).unwrap();
    let mut page = summary_page::Summaries::default();
    page.look_at_configurations(&state, Duration::from_secs(60));
    let lacks = page.write(
        &dir,
        &state,
        &resume::Shapes::default(),
        &resume::Empties::default(),
        UNIX_EPOCH,
    );
    assert_eq!(lacks.unwrap().not_known, 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_assembly_is_not_said_to_be_whole() {
    let dir = tmp_dir("configurations-assembly");
    let mut opts = options(&dir);
    opts.configurations = false;
    let mut server = Server::default();
    let (summary, _) = run(&opts, &mut server);
    let lacks = summary.configurations.unwrap();
    assert_eq!((lacks.tabs, lacks.not_known), (0, 1));
    assert!(!server.asked.iter().any(|p| p.ends_with("/configuration")));
    let (note, rows) = page_rows(&dir);
    assert_eq!(rows[0]["s"], "complete");
    assert_eq!(note, more_configurations_text(&lacks));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn after_three_tabs_with_only_the_default_shape_no_more_are_asked_for() {
    let dir = tmp_dir("configurations-three");
    let mut server = Server {
        more: 3,
        ignored: (0..=3).map(tab).collect(),
        all_tabs: true,
        ..Server::default()
    };
    let (summary, events) = run(&options(&dir), &mut server);
    assert_eq!(summary.same_shape_tabs, 3);
    assert_eq!(server.configured().len(), 21);
    let choices = server
        .asked
        .iter()
        .filter(|p| p.ends_with("/configuration"));
    assert_eq!(choices.count(), 3);
    assert_eq!(said(&events, "no more configurations are asked for"), 1);

    // The next run asks only about the tab that was left.
    server.made.clear();
    server.plain.clear();
    let (summary, _) = run(&options(&dir), &mut server);
    assert_eq!(summary.same_shape_tabs, 1);
    assert_eq!(server.configured().len(), 7);
    std::fs::remove_dir_all(dir).unwrap();
}
