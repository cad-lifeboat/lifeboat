//! Folders, document files, the overview page, lists of parts, other drawing formats, and named
//! versions in one export, and the folder check of it.
use super::document_info_tests::{run_with, Account};
use super::waiting_tests::{answer, id, write_download, TestClock};
use super::*;
use crate::test_support::tmp_dir;

const FILES: [&str; 4] = [
    "Gear.onshape-bundle",
    "Gear.step",
    "notes.txt",
    "document.json",
];

/// Where a file of a sorted export is.
fn sorted(document: usize, file: &str) -> PathBuf {
    let folder = format!("Doc {document}");
    let name = if file == "document.json" {
        format!("{folder} - {file}")
    } else {
        file.to_owned()
    };
    Path::new(&folder).join(name)
}

fn check(out: &Path) -> FolderCheck {
    check_folder(out, "state.json", &AtomicBool::new(false), &mut |_, _| {}).unwrap()
}

#[test]
fn a_sorted_backup_with_everything_on_is_complete_and_listed() {
    let dir = tmp_dir("together");
    let mut account = Account::new();
    let summary = run_with(&dir, &mut account, true, Folders::Stored);
    assert_eq!((summary.failed, summary.saved), (0, 4));
    let out = dir.join("out");
    for document in 0..2 {
        for file in FILES {
            assert!(out.join(sorted(document, file)).is_file(), "{file}");
        }
    }
    let found = check(&out);
    assert_eq!(found.list, FileList::Read);
    assert!(found.bad.is_empty(), "{:?}", found.bad);
    assert_eq!((found.checked, found.total, found.not_checked), (8, 8, 0));
    assert!(!found.moved);

    let page = std::fs::read_to_string(summary_page_in(&out).unwrap()).unwrap();
    assert!(page.contains("\"files\":8"));
    for link in [
        "./Doc%200/Gear.onshape-bundle",
        "./Doc%200/Gear.step",
        "./Doc%201/notes.txt",
        "./Doc%201/Doc%201%20-%20document.json",
    ] {
        assert!(page.contains(link), "{link}");
    }

    std::fs::remove_file(out.join(sorted(0, "document.json"))).unwrap();
    std::fs::remove_file(out.join(sorted(1, "Gear.step"))).unwrap();
    let mut missing: Vec<PathBuf> = check(&out)
        .bad
        .iter()
        .inspect(|bad| assert_eq!(bad.fault, Fault::Missing))
        .map(|bad| PathBuf::from(&bad.file))
        .collect();
    missing.sort();
    assert_eq!(
        missing,
        [sorted(0, "document.json"), sorted(1, "Gear.step")]
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_folder_of_an_older_version_goes_on_without_fetching_anything_again() {
    let dir = tmp_dir("together-older");
    let mut account = Account::new();
    // As before all of this: no folders, no document files, no list of names.
    run_with(&dir, &mut account, false, Folders::Unused);
    let out = dir.join("out");
    let _ = std::fs::remove_file(out.join("state.json.names"));
    let summary = run_with(&dir, &mut account, true, Folders::Stored);
    assert_eq!((summary.failed, summary.saved), (0, 0));
    let fetched: Vec<&String> = account
        .asked
        .iter()
        .filter(|path| {
            path.ends_with("/features")
                || path.ends_with("/export/step")
                || path.starts_with("/blobelements/")
        })
        .collect();
    assert!(fetched.is_empty(), "{fetched:?}");
    // The folder stays flat, and the new files say what the documents are.
    assert!(out.join("Doc 0 - document.json").is_file());
    assert!(!out.join("Doc 0").exists());
    let found = check(&out);
    assert!(found.bad.is_empty(), "{:?}", found.bad);
    assert_eq!(found.not_checked, 0);
    std::fs::remove_dir_all(dir).unwrap();
}

/// One document with a tab of every kind. "V2" holds it as it is now, "V1" holds an older state.
#[derive(Default)]
struct Everything {
    asked: Vec<String>,
    /// Lists of parts, DWG and DXF files, and the files of older versions are all refused.
    refuse_extras: bool,
    /// How long the last run waited, by its clock.
    waited: Duration,
}

impl Transport for Everything {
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
        body: Option<Value>,
        _: bool,
    ) -> Result<Response, String> {
        let format = body.as_ref().and_then(|body| body["formatName"].as_str());
        let format = format.unwrap_or("").to_ascii_lowercase();
        let drawing = path.starts_with("/drawings/");
        let parts = path.starts_with("/assemblies/") && !path.ends_with("/translations");
        let older = path.contains("/v/")
            && (path.ends_with("/export/step") || path.ends_with("/translations"));
        let other_format = drawing && matches!(format.as_str(), "dwg" | "dxf");
        self.asked.push(if drawing {
            format!("{path} {format}")
        } else {
            path.to_owned()
        });
        if self.refuse_extras && (parts || older || other_format) {
            return answer(400, String::new(), None).unwrap();
        }
        let row = |id: &str, name: &str, day: u8, mid: &str| json!({"id": id, "name": name, "createdAt": format!("2026-01-0{day}T00:00:00Z"), "microversion": mid});
        let done = |id: &str| json!({"requestState": "DONE", "resultExternalDataIds": [id]});
        let value = if path == "/users/sessioninfo" {
            json!({"id": "me", "name": "Test"})
        } else if path == "/documents" {
            json!({"items": [{"id": id(1), "name": "Doc", "defaultWorkspace": {"id": id(2)}}], "next": null})
        } else if path.ends_with("/versions") {
            json!([
                row("v0", "Start", 1, "m0"),
                row("v1", "V1", 2, "old"),
                row("v2", "V2", 3, "now"),
            ])
        } else if path.ends_with("/currentmicroversion") {
            json!({"microversion": "now"})
        } else if path.ends_with("/elements") {
            json!([
                {"id": "gear", "name": "Gear", "elementType": "PARTSTUDIO"},
                {"id": "asm", "name": "Box", "elementType": "ASSEMBLY"},
                {"id": "file", "name": "notes.txt", "elementType": "BLOB", "microversionId": "f1"},
                {"id": "sheet", "name": "Sheet", "elementType": "APPLICATION", "dataType": "onshape-app/drawing"},
            ])
        } else if drawing {
            done(if format.is_empty() { "pdf" } else { &format })
        } else if path.ends_with("/export/step") || path.ends_with("/translations") {
            done("step")
        } else if path.starts_with("/assemblies/") {
            json!({"rootAssembly": {"instances": [
                {"documentId": id(1), "elementId": "gear", "documentMicroversion": "now"},
            ]}})
        } else if path.ends_with("/features") {
            json!({"features": []})
        } else {
            json!({})
        };
        let text = if path.starts_with("/blobelements/") {
            "notes".to_owned()
        } else if path.ends_with("/externaldata/step") {
            "ISO-10303-21;\nEND-ISO-10303-21;\n".to_owned()
        } else if path.ends_with("/externaldata/pdf") {
            "%PDF-1.7\nsheet\n%%EOF\n".to_owned()
        } else if path.ends_with("/externaldata/dwg") {
            "AC1032 sheet".to_owned()
        } else if path.ends_with("/externaldata/dxf") {
            "0\nSECTION\n0\nEOF\n".to_owned()
        } else {
            value.to_string()
        };
        answer(200, text, None).unwrap()
    }
}

fn run_everything(dir: &Path, account: &mut Everything) -> Summary {
    let mut opts = Options::new(dir.join("profile"), dir.join("out"));
    opts.min_interval = Duration::ZERO;
    opts.state_file = Some(dir.join("out/state.json"));
    opts.wait_for_allowance = true;
    opts.shapes_first = true;
    opts.document_info = true;
    opts.folders = Folders::Stored;
    opts.assembly_definitions = true;
    opts.drawing_formats = DrawingFormats {
        dwg: true,
        dxf: true,
    };
    opts.named_versions = NamedVersions::All;
    let clock = TestClock::new();
    account.asked.clear();
    let summary =
        export_all_with_transport(&opts, &|_| {}, Arc::default(), account, &clock, &|_| true)
            .unwrap();
    account.waited = clock.now().duration_since(UNIX_EPOCH).unwrap();
    summary
}

const EVERY_FILE: [&str; 12] = [
    "Gear.onshape-bundle",
    "Gear.step",
    "Box.step",
    "Box.assembly.json",
    "notes.txt",
    "Sheet.pdf",
    "Sheet.dwg",
    "Sheet.dxf",
    "V1 - Gear.step",
    "V1 - Box.step",
    "V1 - Sheet.pdf",
    "Doc - document.json",
];

#[test]
fn everything_goes_into_the_folder_of_its_document_and_is_checked_and_listed() {
    let dir = tmp_dir("together-everything");
    let summary = run_everything(&dir, &mut Everything::default());
    assert_eq!((summary.failed, summary.saved), (0, 7));
    let out = dir.join("out");
    let inside = out.join("Doc");
    for file in EVERY_FILE {
        assert!(inside.join(file).is_file(), "{file}");
    }
    // And the page to read the history, which is no saved item.
    assert!(inside.join("Gear.history.html").is_file());
    assert_eq!(
        std::fs::read_dir(&inside).unwrap().count(),
        EVERY_FILE.len() + 1
    );
    let read = |name: &str| -> Value {
        serde_json::from_slice(&std::fs::read(inside.join(name)).unwrap()).unwrap()
    };
    let parts = read("Box.assembly.json");
    assert_eq!(
        parts["definition"]["rootAssembly"]["instances"][0]["savedFile"],
        "Doc/Gear.step"
    );
    let about = read("Doc - document.json");
    let older = about["versions"].as_array().unwrap();
    let older = older.iter().find(|v| v["id"] == "v1").unwrap();
    for (tab, file) in [
        ("Gear", "Doc/V1 - Gear.step"),
        // Unchanged: named after nothing but itself.
        ("notes.txt", "Doc/notes.txt"),
    ] {
        let row = json!({"tab": tab, "file": file});
        assert!(older["files"].as_array().unwrap().contains(&row), "{older}");
    }

    let found = check(&out);
    assert_eq!(found.list, FileList::Read);
    assert!(found.bad.is_empty(), "{:?}", found.bad);
    assert_eq!((found.checked, found.total, found.not_checked), (12, 12, 0));
    assert!(!found.moved);
    assert!(verify(&out.join("state.json")).unwrap().ok());

    let page = std::fs::read_to_string(summary_page_in(&out).unwrap()).unwrap();
    assert!(page.contains("\"files\":12"));
    for file in EVERY_FILE {
        let link = format!("./Doc/{}", file.replace(' ', "%20"));
        assert!(page.contains(&link), "{link}");
    }
    assert!(page.contains("\"p\":\"./Doc/Gear.history.html\""));

    let gone = ["Box.assembly.json", "Sheet.dwg", "V1 - Box.step"];
    for file in gone {
        std::fs::remove_file(inside.join(file)).unwrap();
    }
    let missing: HashSet<PathBuf> = check(&out)
        .bad
        .iter()
        .map(|bad| PathBuf::from(&bad.file))
        .collect();
    assert_eq!(
        missing,
        gone.map(|file| Path::new("Doc").join(file))
            .into_iter()
            .collect()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_current_state_comes_first_then_the_histories_and_then_the_extras() {
    let dir = tmp_dir("together-order");
    let mut account = Everything::default();
    run_everything(&dir, &mut account);
    let current = |path: &String| !path.contains("/v/");
    let shape_drawing_or_file = |path: &String| {
        current(path)
            && (path.ends_with("/export/step")
                || (path.starts_with("/assemblies/") && path.ends_with("/translations"))
                || path.ends_with(" pdf")
                || path.starts_with("/blobelements/"))
    };
    let extra =
        |path: &String| path.ends_with(" dwg") || path.ends_with(" dxf") || path.contains("/v/");
    let list = |path: &String| {
        current(path) && path.starts_with("/assemblies/") && !path.ends_with("/translations")
    };
    let history = |path: &String| path.ends_with("/features");
    let asked = &account.asked;
    let last_first = asked.iter().rposition(shape_drawing_or_file).unwrap();
    let first_extra = asked.iter().position(extra).unwrap();
    let last_list = asked.iter().rposition(list).unwrap();
    let last_history = asked.iter().rposition(history).unwrap();
    let first_history = asked.iter().position(history).unwrap();
    assert!(last_first < first_history, "{asked:?}");
    assert!(last_list < first_history, "{asked:?}");
    assert!(last_history < first_extra, "{asked:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn refused_extras_do_not_hold_up_the_histories() {
    let dir = tmp_dir("together-refused");
    let mut account = Everything {
        refuse_extras: true,
        ..Everything::default()
    };
    let summary = run_everything(&dir, &mut account);
    // DWG, DXF, and the three files of the older version. A list of parts is never a failure.
    assert_eq!(summary.failed, 5);
    assert!(summary.halted.is_none(), "{:?}", summary.halted);
    assert!(account.asked.iter().any(|path| path.ends_with("/features")));
    assert!(dir.join("out/Doc/Gear.onshape-bundle").is_file());
    assert!(
        account.waited < Duration::from_secs(3600),
        "{:?}",
        account.waited
    );
    std::fs::remove_dir_all(dir).unwrap();
}
