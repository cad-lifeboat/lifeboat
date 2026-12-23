//! Part properties and parts lists, saved as CSV files.
use super::waiting_tests::TestClock;
use super::*;
use crate::test_support::tmp_dir;
use std::cell::RefCell;

const ID: &str = "0123456789abcdef01234567";

/// A document with Part Studios and assemblies.
struct Server {
    asked: Vec<String>,
    assemblies: usize,
    /// Whether a part has a property of the person's own.
    own: bool,
    /// The list of parts says nothing about such properties, as Onshape's often does.
    unlisted: bool,
    /// The answer for the parts list has no table.
    no_list: bool,
    /// What the metadata and the parts list are answered with, when they are not given.
    status: Option<u16>,
    /// The parts list has no rows.
    empty: bool,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            asked: Vec::new(),
            assemblies: 1,
            own: true,
            unlisted: false,
            no_list: false,
            status: None,
            empty: false,
        }
    }
}

impl Server {
    fn count(&self, end: &str) -> usize {
        self.asked.iter().filter(|path| path.ends_with(end)).count()
    }
    fn metadata(&self) -> usize {
        let asked = self.asked.iter();
        asked.filter(|path| path.starts_with("/metadata/")).count()
    }
}

impl Transport for Server {
    fn call(
        &mut self,
        _: &str,
        path: &str,
        query: &str,
        _: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        self.asked.push(path.to_owned());
        let mut status = 200;
        let value = if path.starts_with("/metadata/") {
            status = self.status.unwrap_or(200);
            let property = |name: &str, value: Value| json!({"name": name, "value": value});
            json!({"items": [{"partId": "a", "properties": [
                property("Name", json!("Bracket")),
                property("Supplier code", json!("-7")),
                property("Material", json!({"displayName": "Steel, mild"})),
                property("Appearance", json!({"color": "red"})),
            ]}]})
        } else if path.ends_with("/bom") {
            assert!(query.ends_with("generateIfAbsent=false"), "{query}");
            status = self.status.unwrap_or(200);
            let rows = if self.empty {
                json!([])
            } else {
                json!([{"headerIdToValue": {"p": "=1+1", "q": 2, "i": 1, "n": "Bracket"}}])
            };
            let mut table = json!({
                "headers": [
                    {"id": "n", "name": "Name"},
                    {"id": "p", "name": "Part number"},
                    {"id": "q", "name": "Quantity"},
                    {"id": "i", "name": "Item"},
                ],
                "rows": rows,
            });
            if self.no_list {
                table = json!({});
            }
            table
        } else if path.starts_with("/parts/") {
            let own = if self.own {
                json!({"57f3": "-7"})
            } else {
                json!({})
            };
            let mut parts = json!([
                {"partId": "a", "name": "Bracket", "partNumber": "=1+1",
                    "description": "a \"long\", flat\nplate", "customProperties": own},
                {"partId": "b", "name": "Bracket", "material": {"displayName": "@brass"},
                    "customProperties": {}},
                {"partId": "c", "name": "Pin", "customProperties": {}},
            ]);
            if self.unlisted {
                for part in parts.as_array_mut().unwrap() {
                    part.as_object_mut().unwrap().remove("customProperties");
                }
            }
            parts
        } else if path.ends_with("/elements") {
            let mut tabs = vec![json!(
                {"id": "studio", "name": "Plates", "elementType": "PARTSTUDIO"}
            )];
            for n in 0..self.assemblies {
                tabs.push(json!(
                    {"id": format!("asm{n}"), "name": format!("Top {n}"), "elementType": "ASSEMBLY"}
                ));
            }
            json!(tabs)
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": "mid"})
        } else if path.ends_with("/features") {
            json!({"features": [{"featureType": "extrude", "featureId": "e"}]})
        } else if path.ends_with("/export/step") || path.ends_with("/translations") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["step"]})
        } else if path.starts_with("/assemblies/") {
            json!({"requestState": "DONE", "resultExternalDataIds": ["step"]})
        } else {
            json!({})
        };
        let text = if path.ends_with("/externaldata/step") {
            "ISO-10303-21;placed partsEND-ISO-10303-21;".to_owned()
        } else {
            value.to_string()
        };
        Ok(Response {
            status,
            text,
            retry_after: None,
            remaining: None,
        })
    }
}

fn options(dir: &Path) -> Options {
    let mut opts = Options::new(dir.join("profile"), dir.to_path_buf());
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("state"));
    opts.part_properties = true;
    opts
}

fn run(opts: &Options, server: &mut Server) -> Summary {
    server.asked.clear();
    let events = RefCell::new(Vec::new());
    export_with_transport(
        &[format!("https://cad.onshape.com/documents/{ID}/w/{ID}")],
        opts,
        &|e| events.borrow_mut().push(e),
        Arc::new(AtomicBool::new(false)),
        server,
        &TestClock::new(),
    )
    .unwrap()
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap()
}

const PARTS: &str = "onshape - parts.csv";
const BOM: &str = "onshape - Top 0.bom.csv";

#[test]
fn parts_and_the_parts_list_are_saved_and_asked_for_once() {
    let dir = tmp_dir("parts-saved");
    let opts = options(&dir);
    let mut server = Server::default();
    let summary = run(&opts, &mut server);
    assert_eq!((summary.saved, summary.failed), (2, 0));
    assert_eq!((server.metadata(), server.count("/bom")), (1, 1));
    let parts = read(&dir, PARTS);
    let mut lines = parts.split("\r\n");
    assert_eq!(
        lines.next().unwrap(),
        "\u{feff}Tab,Part name,Part number,Description,Revision,Material,Supplier code,Saved file"
    );
    assert_eq!(
        lines.next().unwrap(),
        "Plates,Bracket,'=1+1,\"a \"\"long\"\", flat\nplate\",,\"Steel, mild\",'-7,onshape - Plates.step"
    );
    assert_eq!(
        lines.next().unwrap(),
        "Plates,Bracket,,,,'@brass,,onshape - Plates.step"
    );
    assert_eq!(
        lines.next().unwrap(),
        "Plates,Pin,,,,,,onshape - Plates.step"
    );
    assert_eq!(
        read(&dir, BOM),
        "\u{feff}Item,Quantity,Name,Part number\r\n1,2,Bracket,'=1+1\r\n"
    );
    assert!(read(&dir, "index.html").contains("parts.csv"));
    assert_eq!(parts::saved_files(&dir.join("state")).len(), 2);

    run(&opts, &mut server);
    assert_eq!((server.metadata(), server.count("/bom")), (0, 0));
    assert_eq!(read(&dir, PARTS), parts);
    assert!(!dir.join("onshape - parts (2).csv").exists());

    // A removed file is written again, without a request.
    std::fs::remove_file(dir.join(PARTS)).unwrap();
    run(&opts, &mut server);
    assert_eq!((server.metadata(), server.count("/bom")), (0, 0));
    assert_eq!(read(&dir, PARTS), parts);

    // One that the person changed stays.
    std::fs::write(dir.join(BOM), "mine").unwrap();
    run(&opts, &mut server);
    assert_eq!(read(&dir, BOM), "mine");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_older_folder_gets_the_files_and_nothing_else_is_fetched_again() {
    let dir = tmp_dir("parts-older");
    let mut opts = options(&dir);
    opts.part_properties = false;
    let mut server = Server {
        own: false,
        ..Server::default()
    };
    run(&opts, &mut server);
    assert_eq!((server.metadata(), server.count("/bom")), (0, 0));
    assert!(!dir.join(PARTS).exists());
    assert!(!dir.join("state.parts").exists());

    opts.part_properties = true;
    let summary = run(&opts, &mut server);
    assert_eq!((summary.saved, summary.skipped), (0, 2));
    // The saved list of parts shows that there are no properties of the person's own.
    assert_eq!((server.metadata(), server.count("/bom")), (0, 1));
    assert!(!server.asked.iter().any(|path| {
        path.contains("/translations")
            || path.ends_with("/export/step")
            || path.starts_with("/parts/")
            || path.ends_with("/features")
    }));
    assert!(read(&dir, PARTS).contains("Plates,Pin"));
    assert!(dir.join(BOM).is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_parts_list_without_rows_has_only_its_header() {
    let dir = tmp_dir("parts-empty");
    let mut server = Server {
        empty: true,
        ..Server::default()
    };
    run(&options(&dir), &mut server);
    assert_eq!(
        read(&dir, BOM),
        "\u{feff}Item,Quantity,Name,Part number\r\n"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_list_of_parts_without_the_field_is_no_answer_about_own_properties() {
    let dir = tmp_dir("parts-unlisted");
    let mut server = Server {
        unlisted: true,
        ..Server::default()
    };
    run(&options(&dir), &mut server);
    assert_eq!(server.metadata(), 1);
    let parts = read(&dir, PARTS);
    assert!(parts.contains(",Supplier code,Saved file\r\n"), "{parts}");
    assert!(parts.contains(",'-7,"), "{parts}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_assembly_without_a_parts_list_is_not_asked_about_again() {
    let dir = tmp_dir("parts-no-list");
    let opts = options(&dir);
    let mut server = Server {
        no_list: true,
        ..Server::default()
    };
    let summary = run(&opts, &mut server);
    assert_eq!((summary.saved, summary.failed), (2, 0));
    assert_eq!(server.count("/bom"), 1);
    assert!(!dir.join(BOM).exists());
    run(&opts, &mut server);
    assert_eq!(server.count("/bom"), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_refusal_is_no_failure_and_only_a_passing_one_is_asked_again() {
    for (status, again) in [(404, 0), (500, 1)] {
        let dir = tmp_dir(&format!("parts-refused-{status}"));
        let opts = options(&dir);
        let mut server = Server {
            status: Some(status),
            ..Server::default()
        };
        let summary = run(&opts, &mut server);
        assert_eq!((summary.saved, summary.failed), (2, 0));
        assert!(summary.halted.is_none());
        // What the list of parts says is there all the same.
        let parts = read(&dir, PARTS);
        assert!(parts.contains("Plates,Pin"));
        assert!(parts.contains(",Saved file,Note\r\n"));
        let note = if again == 0 {
            "Onshape did not give all properties."
        } else {
            "Not all properties are read yet."
        };
        assert!(parts.contains(note), "{parts}");
        assert!(!dir.join(BOM).exists());

        server.status = None;
        run(&opts, &mut server);
        assert_eq!((server.metadata(), server.count("/bom")), (again, again));
        assert_eq!(dir.join(BOM).is_file(), again == 1);
        assert_eq!(read(&dir, PARTS).contains("Supplier code"), again == 1);
        assert_eq!(read(&dir, PARTS).contains(note), again == 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn five_refusals_in_a_row_end_the_asking() {
    let dir = tmp_dir("parts-five");
    let mut server = Server {
        assemblies: 8,
        own: false,
        status: Some(404),
        ..Server::default()
    };
    let summary = run(&options(&dir), &mut server);
    assert_eq!(summary.failed, 0);
    assert_eq!(server.count("/bom"), 5);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn shapes_saved_first_have_their_parts_before_the_histories() {
    let dir = tmp_dir("parts-shapes");
    let mut opts = options(&dir);
    opts.wait_for_allowance = true;
    opts.shapes_first = true;
    let mut server = Server::default();
    run(&opts, &mut server);
    let at = |wanted: &str| {
        let asked = server.asked.iter();
        asked
            .enumerate()
            .find(|(_, path)| path.contains(wanted))
            .unwrap()
            .0
    };
    assert!(at("/metadata/") < at("/features"));
    assert!(at("/bom") < at("/features"));
    assert_eq!(server.metadata(), 1);
    assert!(read(&dir, PARTS).contains("'-7"));
    std::fs::remove_dir_all(dir).unwrap();
}
