//! All histories here are made up. That holds for the field names inside sketches too: nothing in
//! this repository shows what Onshape calls them.
use super::*;
use crate::document_info_tests::{run_with, Account};
use crate::test_support::tmp_dir;

const NOBODY: &dyn Fn(&Path) -> bool = &|_| false;

fn make_all(folder: &Path, state_file: &Path) -> Result<HistoryPages, String> {
    make_history_pages(folder, state_file, &AtomicBool::new(false), &mut |_, _| {})
}

/// A history with these parts. A part that is not named is absent.
fn save(dir: &Path, stem: &str, document: &str, parts: &[(&str, Value)]) -> PathBuf {
    let place = |part: &str| format!("partstudios/gear/{part}.json");
    let files: Fields = parts
        .iter()
        .map(|(part, _)| ((*part).to_owned(), json!(place(part))))
        .collect();
    let manifest = json!({
        "schema": BUNDLE_SCHEMA,
        "fetched_at": "2026-12-23T14:05:00Z",
        "document": {"name": document},
        "elements": [{"id": "gear", "name": "Gear", "type": "PARTSTUDIO", "files": files}],
    });
    let mut entries = vec![(
        "manifest.json".to_owned(),
        manifest.to_string().into_bytes(),
    )];
    for (part, value) in parts {
        entries.push((place(part), value.to_string().into_bytes()));
    }
    let path = dir.join(format!("{stem}.onshape-bundle"));
    std::fs::write(&path, bundle::zip(&entries)).unwrap();
    path
}

/// A history with one extrude.
fn simple(dir: &Path, stem: &str) -> PathBuf {
    let feature = json!({
        "featureId": "e", "featureType": "extrude", "name": "Body", "suppressed": false,
        "parameters": [{"parameterId": "depth", "expression": "12.5 mm"}],
    });
    save(
        dir,
        stem,
        "Doc",
        &[("features", json!({"features": [feature]}))],
    )
}

/// The page of a history, made now.
fn page_of(history: &Path) -> String {
    assert_eq!(make(history, NOBODY), Ok(Made::Written));
    std::fs::read_to_string(beside(history)).unwrap()
}

fn holds(page: &str, wanted: &str) {
    assert!(page.contains(wanted), "not on the page: {wanted}");
}

/// Sets the date of a file so many seconds after now.
fn date_ahead(path: &Path, seconds: u64) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    let date = SystemTime::now() + Duration::from_secs(seconds);
    file.set_modified(date).unwrap();
}

fn record(path: &Path, uploaded: bool) -> resume::HostedRecord {
    resume::HostedRecord {
        host: "cad.onshape.com".into(),
        record: resume::Record {
            document: "d".into(),
            element: "e".into(),
            microversion: "m".into(),
            path: path.to_owned(),
            step_path: None,
            uploaded,
            workspace: None,
            end_mark: None,
            tab: None,
            end_checked: false,
            finish_checked: false,
        },
    }
}

fn full_history(dir: &Path) -> PathBuf {
    let features = json!([
        {"featureId": "s", "featureType": "newSketch", "name": "Base sketch", "suppressed": false,
            "constraints": [
                {"constraintType": "COINCIDENT", "entityId": "a"},
                {"constraintType": "COINCIDENT", "entityId": "b"},
                {"constraintType": "LENGTH", "parameters": [
                    {"parameterId": "length", "expression": "40 mm"},
                ]},
            ]},
        {"featureId": "e", "featureType": "extrude", "name": "Body", "suppressed": false,
            "parameters": [
                {"btType": "BTMParameterQuantity-147", "parameterId": "depth",
                    "expression": "12.5 mm", "value": 0.0, "isInteger": false},
                {"parameterId": "oppositeDirection", "value": true},
            ]},
        {"featureId": "f", "featureType": "fillet", "name": "Edges", "suppressed": false,
            "parameters": [{"parameterId": "radius", "expression": "2 mm"}]},
        {"featureId": "p", "featureType": "extrude", "name": "Old pocket", "suppressed": true,
            "parameters": [{"parameterId": "depth", "expression": "1 in"}]},
        {"featureId": "h", "featureType": "holePattern", "namespace": "d1::m1", "name": "Holes",
            "suppressed": false, "parameters": [{"parameterId": "rows", "items": [
                {"parameters": [{"parameterId": "pitch", "expression": "8 mm"}]},
            ]}]},
        {"featureId": "v", "featureType": "assignVariable", "name": "Wall", "suppressed": false,
            "parameters": [{"parameterId": "lengthValue", "expression": "3 mm"}]},
        {"featureId": "u", "featureType": "futureThing", "name": "New", "suppressed": false,
            "futureField": {"mode": "spiral"}, "parameters": []},
    ]);
    let size = json!({"btType": "BTMConfigurationParameterEnum-105", "message": {
        "parameterId": "List_s", "parameterName": "Size", "defaultValue": "s",
        "options": [
            {"message": {"option": "s", "optionName": "Small"}},
            {"message": {"option": "l", "optionName": "Large"}},
        ],
    }});
    save(
        dir,
        "Gear",
        "Box & lid",
        &[
            (
                "features",
                json!({"features": features, "libraryVersion": 42}),
            ),
            (
                "sketches",
                json!({"sketches": [{"featureId": "s", "lines": [{"typeName": "Line"}]}]}),
            ),
            (
                "variables",
                json!([{"variables": [{"name": "wall", "expression": "#t * 2", "value": "3 mm"}]}]),
            ),
            (
                "configuration",
                json!({"configurationParameters": [size], "currentConfiguration": []}),
            ),
        ],
    )
}

#[test]
fn a_page_shows_the_whole_history() {
    let dir = tmp_dir("history-page-whole");
    let history = full_history(&dir);
    std::fs::write(history.with_extension("step"), b"ISO-10303-21;").unwrap();
    let page = page_of(&history);
    // For the eyes of a person who works on this repository.
    let lane = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.lane");
    if lane.is_dir() {
        std::fs::copy(beside(&history), lane.join("example.history.html")).unwrap();
    }

    holds(&page, "<h1>History of <bdi>Gear</bdi></h1>");
    holds(&page, "<dt>Document</dt><dd><bdi>Box &amp; lid</bdi></dd>");
    holds(&page, "<bdi>2026-12-23 at 14:05 UTC</bdi>");
    holds(&page, "<bdi>7 features, 1 of them suppressed</bdi>");
    holds(&page, "it is no CAD file");
    holds(&page, "details:not([open])::details-content");
    holds(&page, "The STEP file with the same name");

    // The sketch, with its lists by kind and what was typed.
    holds(&page, "<p class=\"kind\">Sketch · Not suppressed</p>");
    holds(&page, "<h4><bdi>constraints</bdi></h4>");
    holds(
        &page,
        "<bdi>LENGTH</bdi></th><td>1</td><td><bdi>40 mm</bdi></td>",
    );
    holds(&page, "<bdi>COINCIDENT</bdi></th><td>2</td><td></td>");
    holds(&page, "<h4><bdi>sketch data › lines</bdi></h4>");
    holds(&page, "<bdi>Line</bdi></th><td>1</td>");

    holds(&page, "<h3><bdi>Body</bdi></h3>");
    holds(&page, "<p class=\"kind\">Extrude · Not suppressed</p>");
    holds(
        &page,
        "<bdi>depth</bdi></th><td><bdi>12.5 mm</bdi></td></tr>",
    );
    holds(&page, "<bdi>oppositeDirection</bdi></th><td>yes</td></tr>");
    holds(&page, "<bdi>depth › isInteger</bdi></th><td>no</td></tr>");
    holds(&page, "<p class=\"kind\">Fillet · Not suppressed</p>");
    holds(&page, "<bdi>radius</bdi></th><td><bdi>2 mm</bdi></td></tr>");
    let off = "<li class=\"off\"><h3><bdi>Old pocket</bdi></h3>\n<p class=\"kind\">Extrude · <b>Suppressed</b></p>";
    holds(&page, off);
    assert_eq!(page.matches("<li class=\"off\">").count(), 1);

    // A list in a list, a variable, and what this version does not know.
    holds(&page, "<bdi>holePattern</bdi> (a custom feature)");
    holds(&page, "<b><bdi>pitch</bdi></b>: <bdi>8 mm</bdi>");
    holds(&page, "<p class=\"kind\">Variable · Not suppressed</p>");
    holds(
        &page,
        "<p class=\"kind\"><bdi>futureThing</bdi> · Not suppressed</p>",
    );
    holds(&page, "<bdi>futureField</bdi></th><td><ul><li><span class=\"key\"><bdi>mode</bdi></span>: <bdi>spiral</bdi>");
    holds(&page, "<bdi>libraryVersion</bdi></th><td>42</td>");

    holds(
        &page,
        "<bdi>wall</bdi></th><td><bdi>#t * 2</bdi></td><td><bdi>3 mm</bdi></td></tr>",
    );
    holds(&page, "<bdi>Size</bdi> <span class=\"note\">(<bdi>List_s</bdi>)</span></th><td>List</td><td><bdi>Small</bdi></td>");
    holds(
        &page,
        "<li><bdi>Large</bdi> <span class=\"note\">(<bdi>l</bdi>)</span></li>",
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// The page of a history with these parts.
fn page_with(name: &str, parts: &[(&str, Value)]) -> String {
    let dir = tmp_dir(name);
    let page = page_of(&save(&dir, "a", "Doc", parts));
    std::fs::remove_dir_all(dir).unwrap();
    page
}

#[test]
fn a_number_without_a_unit_is_marked_and_other_fields_stay_beside_a_bare_number() {
    let quantity = |id: &str, expression: &str, count: bool| {
        json!({"btType": "BTMParameterQuantity-147", "parameterId": id,
            "expression": expression, "isInteger": count})
    };
    let features = json!({"features": [{"featureType": "extrude", "parameters": [
        quantity("plain", "12.5", false),
        quantity("divided", "3 / 4", false),
        quantity("unit", "7 mm", false),
        quantity("zero", "0", false),
        quantity("count", "4", true),
        quantity("variable", "#wall", false),
        {"parameterId": "bare", "value": 31, "oddField": "furlong"},
    ]}]});
    let page = page_with("history-page-units", &[("features", features)]);
    let mark = "<span class=\"note\">(typed without a unit)</span></td>";
    holds(&page, &format!("<bdi>12.5</bdi> {mark}"));
    holds(&page, &format!("<bdi>3 / 4</bdi> {mark}"));
    assert_eq!(page.matches(mark).count(), 2);
    holds(&page, "Onshape uses the unit set in the document");
    // Not folded away: the field can be the unit.
    holds(
        &page,
        "<bdi>bare</bdi></th><td>31<ul><li><span class=\"key\"><bdi>oddField</bdi></span>: <bdi>furlong</bdi>",
    );
}

#[test]
fn what_was_picked_in_the_model_is_a_number_and_its_codes_are_folded() {
    let query = json!({"btType": "BTMIndividualQuery-138", "deterministicIds": ["JDC"]});
    let faces = |queries: Value| {
        json!({"btType": "BTMParameterQueryList-148", "parameterId": "faces",
            "filter": {"btType": "BTOrFilter-167", "operand1": {"geometryType": "PLANE"}},
            "queries": queries})
    };
    let page = |queries: Value| {
        let features =
            json!({"features": [{"featureType": "extrude", "parameters": [faces(queries)]}]});
        page_with("history-page-picked", &[("features", features)])
    };
    for (queries, words) in [
        (json!([query]), "1 selection in the model"),
        (json!([query, query]), "2 selections in the model"),
        (json!([]), "0 selections in the model"),
    ] {
        let page = page(queries);
        holds(&page, &format!("<bdi>faces</bdi></th><td>{words}</td>"));
        // Nothing is left out: the codes are with the other fields.
        let folded = page.find("Other fields of this feature").unwrap();
        assert!(page.find("PLANE").unwrap() > folded);
    }
    // A value that a person typed is never folded away.
    let page = page(json!([{"expression": "7 mm"}]));
    let folded = page.find("Other fields of this feature").unwrap();
    assert!(page.find("7 mm").unwrap() < folded);
}

#[test]
fn what_is_not_whole_or_not_known_is_said() {
    let deep = (0..DEPTH + 2).fold(json!({"expression": "9 mm"}), |value, _| json!([value]));
    let features = json!({"isComplete": false, "features": [
        {"featureId": "s", "featureType": "newSketch", "parameters": [],
            "constraints": [{"constraintType": "LENGTH", "deep": deep}]},
        {"featureId": "e", "featureType": "extrude"},
    ]});
    let page = page_with(
        "history-page-not-whole",
        &[
            ("features", features),
            ("configuration", json!(["unknown form"])),
        ],
    );
    holds(
        &page,
        "Onshape marked this list of features as not complete.",
    );
    // What lies too deep to be looked at is not passed over.
    holds(
        &page,
        "<bdi>LENGTH</bdi></th><td>1</td><td> … There may be more in the archive.</td>",
    );
    assert!(!page.contains("9 mm"));
    // A sketch with lists has values. An extrude without any says so.
    assert_eq!(
        page.matches("No values are saved with this feature.")
            .count(),
        1
    );
    holds(&page, "No configuration options are listed.");
    assert!(!page.contains("This Part Studio has no configuration options."));
    holds(&page, "<bdi>unknown form</bdi>");

    let parts = [
        ("features", json!({"isComplete": true, "features": []})),
        ("configuration", json!({"configurationParameters": []})),
    ];
    let page = page_with("history-page-is-whole", &parts);
    assert!(!page.contains("not complete"));
    holds(&page, "This Part Studio has no configuration options.");
}

#[test]
fn a_shape_that_ends_at_the_end_mark_is_not_called_the_whole_design() {
    let dir = tmp_dir("history-page-end-mark");
    let steps = json!([{"featureType": "extrude"}, {"featureType": "fillet"}]);
    let words = "only as far as step 1 of 2, because the end mark in Onshape stood there.";
    for (stem, bar, shape, said) in [
        ("up", 1, true, true),
        ("end", 2, true, false),
        ("no-shape", 1, false, false),
    ] {
        let list = json!({"rollbackIndex": bar, "features": steps});
        let history = save(&dir, stem, "Doc", &[("features", list)]);
        if shape {
            std::fs::write(history.with_extension("step"), b"ISO-10303-21;").unwrap();
        }
        let page = page_of(&history);
        assert_eq!(page.contains(words), said, "{stem}");
        holds(&page, "<bdi>2 features</bdi>");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_configuration_shows_the_names_people_know_and_the_short_ones() {
    let answer = json!({
        "configurationParameters": [
            {"btType": "BTMConfigurationParameterEnum-105", "parameterId": "List_s",
                "parameterName": "Size", "defaultValue": "s",
                "options": [{"option": "s", "optionName": "Small"}]},
            {"typeName": "BTMConfigurationParameterBoolean", "message":
                {"parameterId": "holes", "defaultValue": false}},
        ],
        "currentConfiguration": [
            {"parameterId": "List_s", "parameterValue": "s"},
            {"oddField": 5, "message": {"parameterId": "holes", "parameterValue": "true"}},
            "odd setting",
        ],
    });
    let parts = [
        ("features", json!({"features": []})),
        ("configuration", answer),
    ];
    let page = page_with("history-page-options", &parts);
    let size = "<bdi>Size</bdi> <span class=\"note\">(<bdi>List_s</bdi>)</span></th><td>";
    holds(&page, &format!("{size}List</td><td><bdi>Small</bdi></td>"));
    holds(&page, &format!("{size}<bdi>s</bdi></td>"));
    // Without a name of its own, the short one is there once.
    holds(&page, "<bdi>holes</bdi></th><td>Checkbox</td><td>no</td>");
    holds(&page, "<bdi>holes</bdi></th><td><bdi>true</bdi></td>");
    holds(&page, "<bdi>holes › oddField</bdi></th><td>5</td>");
    holds(
        &page,
        "<bdi>Setting 3</bdi></th><td><bdi>odd setting</bdi></td>",
    );
}

#[test]
fn a_number_typed_as_a_formula_without_a_unit_is_marked() {
    let typed = |expression: &str| {
        let parameter = json!({"btType": "BTMParameterQuantity-147", "parameterId": "x",
            "expression": expression, "isInteger": false});
        let fields = parameter.as_object().unwrap();
        without_unit(fields, "expression", &fields["expression"])
    };
    for plain in ["sqrt(2)", "PI / 4", "1e3", "atan2(1, 2)", "max(3, 4)"] {
        assert!(typed(plain), "{plain}");
    }
    for other in ["sqrt(2) * in", "#wall * 2", "45°", "3\"", "0", ""] {
        assert!(!typed(other), "{other}");
    }
}

#[test]
fn a_number_option_shows_its_default_and_no_odd_form_is_dropped() {
    let answer = json!({
        "configurationParameters": [
            {"btType": "BTMConfigurationParameterQuantity-1826", "parameterId": "Width",
                "rangeAndDefault": {"minValue": 1.5, "defaultValue": 27.5, "units": "millimeter"}},
            {"message": {"btType": "BTMConfigurationParameterEnum-105", "parameterId": "kind",
                "parameterName": 61, "options": {"odd": "list-form"}}},
            {"btType": "BTMConfigurationParameterEnum-105", "parameterId": "size",
                "options": [{"message": {"option": 62, "optionName": "Big", "message": "inner"}}]},
        ],
        "currentConfiguration": [{"parameterId": 63, "parameterValue": "on"}],
    });
    let variables = json!([{"variables": [{"name": 64, "expression": "2 mm"}]}]);
    let parts = [
        ("features", json!({"features": []})),
        ("configuration", answer),
        ("variables", variables),
    ];
    let page = page_with("history-page-odd-forms", &parts);
    holds(
        &page,
        "<bdi>Width</bdi></th><td>Number</td><td>27.5 <bdi>millimeter</bdi></td>",
    );
    // The limits stay with the other fields.
    holds(&page, "<bdi>Width › rangeAndDefault</bdi></th>");
    holds(&page, "<bdi>minValue</bdi></span>: 1.5");
    holds(&page, "<bdi>kind</bdi></th><td>List</td>");
    holds(&page, "<bdi>kind › parameterName</bdi></th><td>61</td>");
    holds(&page, "<bdi>list-form</bdi>");
    holds(&page, "<bdi>size › Big › option</bdi></th><td>62</td>");
    holds(
        &page,
        "<bdi>size › Big › message</bdi></th><td><bdi>inner</bdi></td>",
    );
    holds(&page, "<bdi>(no name) › parameterId</bdi></th><td>63</td>");
    holds(&page, "<bdi>(no name) › name</bdi></th><td>64</td>");
}

/// A disk error is made with permissions, which only Unix has in this form.
#[cfg(unix)]
#[test]
fn a_history_that_cannot_be_opened_gets_no_page_and_one_later() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp_dir("history-page-not-read");
    let history = simple(&dir, "a");
    let mode = |mode: u32| {
        std::fs::set_permissions(&history, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(0);
    // The administrator can open every file, so there is nothing to see then.
    if std::fs::File::open(&history).is_err() {
        assert!(lacks_page(&history));
        let report = make_all(&dir, &dir.join("state.json")).unwrap();
        assert_eq!((report.made, report.not_made.len()), (0, 1));
        let reason = &report.not_made[0].reason;
        assert!(reason.contains("could not be opened"), "{reason}");
        assert!(!beside(&history).exists());
    }
    mode(0o600);
    assert_eq!(make(&history, NOBODY), Ok(Made::Written));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_full_disk_is_named_without_an_export() {
    let full = Trouble::NotWritten("No space left on device (os error 28)".into());
    assert_eq!(
        full.to_string(),
        "The page could not be written, because the disk is full."
    );
    let other = Trouble::NotWritten("Permission denied (os error 13)".into()).to_string();
    assert!(other.contains("os error 13"), "{other}");
    assert!(!other.contains("export"), "{other}");
}

#[test]
fn names_and_values_are_only_ever_text() {
    let dir = tmp_dir("history-page-hostile");
    let hostile = "</style></bdi><script>alert(1)</script><img src=x onerror='a'>\"&\u{202e}";
    let feature = json!({
        "featureId": hostile, "featureType": hostile, "name": hostile, hostile: hostile,
        "parameters": [
            {"parameterId": hostile, "expression": hostile, hostile: [hostile]},
            {"parameterId": "link", "value": "javascript:alert(1)"},
            {"parameterId": "address", "value": "https://example.com/"},
        ],
    });
    let sketch = json!({"featureId": "s", "featureType": "newSketch", hostile: [
        {"aType": hostile, "expression": hostile, hostile: 1},
    ]});
    let variable = json!({"name": hostile, "expression": hostile, "value": hostile, hostile: 1});
    let option = json!({"btType": hostile, "parameterName": hostile, "defaultValue": hostile,
        "options": [{"option": hostile, "optionName": "x"}, {hostile: hostile}]});
    let history = save(
        &dir,
        "a",
        hostile,
        &[
            (
                "features",
                json!({"features": [feature, sketch], hostile: hostile}),
            ),
            ("sketches", json!({hostile: hostile})),
            (
                "variables",
                json!([{"variables": [variable], hostile: hostile}]),
            ),
            (
                "configuration",
                json!({"configurationParameters": [option], hostile: hostile}),
            ),
        ],
    );
    let page = page_of(&history);
    assert!(!page.contains("<script"));
    assert!(!page.contains("<img"));
    assert_eq!(page.matches("</style>").count(), 1);
    // The only links are the three to the parts of the page itself.
    assert_eq!(page.matches("<a ").count(), 3);
    assert_eq!(page.matches("<a href=\"#").count(), 3);
    holds(&page, "<td><bdi>javascript:alert(1)</bdi></td>");
    holds(&page, "&lt;script&gt;alert(1)&lt;/script&gt;");
    assert_eq!(
        page.matches("<bdi>").count(),
        page.matches("</bdi>").count()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn absent_parts_are_named_and_damaged_histories_give_one_reason() {
    let dir = tmp_dir("history-page-damaged");
    let history = simple(&dir, "a");
    let page = page_of(&history);
    let absent = "Onshape did not give this part when the history was saved.";
    assert_eq!(page.matches(absent).count(), 2);
    holds(&page, "No shape was saved with this history");

    let whole = std::fs::read(&history).unwrap();
    let mut changed = whole.clone();
    let at = whole.windows(4).position(|text| text == b"12.5").unwrap();
    changed[at] = b'9';
    let bad = dir.join("bad.onshape-bundle");
    for bytes in [
        &whole[..whole.len() / 2],
        &changed[..],
        &b""[..],
        &b"no archive"[..],
        &whole[1..],
    ] {
        std::fs::write(&bad, bytes).unwrap();
        assert_eq!(make(&bad, NOBODY), Err(Trouble::Damaged));
        assert!(!beside(&bad).exists());
    }
    // A file that the disk does not give is not called damaged.
    std::fs::remove_file(&bad).unwrap();
    let trouble = make(&bad, NOBODY).unwrap_err();
    assert!(matches!(trouble, Trouble::NotRead(_)), "{trouble:?}");
    assert_eq!(trouble.outcome(), "no history page: not read");
    assert!(!trouble.to_string().contains("damaged"), "{trouble}");
    assert!(!lacks_page(&bad));

    // Whole archives, but no histories.
    let empty = bundle::zip(&[("manifest.json".to_owned(), b"{}".to_vec())]);
    std::fs::write(&bad, empty).unwrap();
    assert_eq!(make(&bad, NOBODY), Err(Trouble::Unknown));
    let odd = save(&dir, "odd", "Doc", &[("features", json!({"features": 5}))]);
    assert_eq!(make(&odd, NOBODY), Err(Trouble::Unknown));

    // A damaged part that can be missing leaves the rest readable.
    let odd = save(
        &dir,
        "part",
        "Doc",
        &[
            ("features", json!({"features": []})),
            ("variables", json!("odd-variables")),
        ],
    );
    let mut bytes = std::fs::read(&odd).unwrap();
    let at = bytes.windows(13).position(|text| text == b"odd-variables");
    bytes[at.unwrap()] = b'O';
    std::fs::write(&odd, bytes).unwrap();
    let page = page_of(&odd);
    holds(
        &page,
        "This part of the archive is damaged, so it cannot be shown.",
    );
    holds(&page, "This Part Studio has no features.");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_history_of_2000_features_has_them_all() {
    let dir = tmp_dir("history-page-many");
    let features: Vec<Value> = (0..2000)
        .map(|n| {
            json!({"featureId": n.to_string(), "featureType": "extrude", "name": format!("Step {n}"),
                "parameters": [{"parameterId": "depth", "expression": format!("{n} mm")}]})
        })
        .collect();
    let history = save(
        &dir,
        "a",
        "Doc",
        &[("features", json!({"features": features}))],
    );
    let page = page_of(&history);
    assert_eq!(page.matches("<li><h3>").count(), 2000);
    holds(&page, "<bdi>2000 features</bdi>");
    holds(&page, "<bdi>1999 mm</bdi>");
    assert!(!page.contains("This page is full."));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn nesting_and_size_have_an_end() {
    let dir = tmp_dir("history-page-limits");
    let nested = |levels: usize| {
        let deep = (0..levels).fold(json!("the-bottom"), |value, _| json!([value]));
        json!({"features": [{"featureType": "extrude", "deep": deep}]})
    };
    let history = save(&dir, "deep", "Doc", &[("features", nested(60))]);
    let page = page_of(&history);
    holds(&page, "nested too deep for this page");
    assert!(!page.contains("the-bottom"));
    // More than the parser takes.
    let history = save(&dir, "deeper", "Doc", &[("features", nested(200))]);
    assert_eq!(make(&history, NOBODY), Err(Trouble::Damaged));

    // Small in the archive, and huge in memory.
    let many = vec![json!({}); 700_000];
    let history = save(
        &dir,
        "wide",
        "Doc",
        &[("features", json!({"features": many}))],
    );
    assert_eq!(make(&history, NOBODY), Err(Trouble::TooLarge));

    // Values, features, and pages that are longer than their places.
    let long = "&".repeat(MOST_TEXT + 1);
    let set: Vec<Value> = (0..30)
        .map(|n| json!({"parameterId": format!("p{n}"), "expression": long}))
        .collect();
    let features = vec![json!({"featureType": "extrude", "parameters": set}); 70];
    let history = save(
        &dir,
        "long",
        "Doc",
        &[("features", json!({"features": features}))],
    );
    let page = page_of(&history);
    holds(&page, "… (cut here; it has 2001 characters)");
    holds(&page, "more, only in the archive</td></tr>");
    holds(&page, "<b>This page is full.</b>");
    assert!(page.len() < MOST_PAGE + 4 * MOST_SECTION, "{}", page.len());
    assert_eq!(make(&history, NOBODY), Ok(Made::Current));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_page_is_written_once_and_again_only_when_it_is_old() {
    let dir = tmp_dir("history-page-again");
    let history = simple(&dir, "v1.2 Gear");
    let page = beside(&history);
    assert_eq!(page, dir.join("v1.2 Gear.history.html"));
    let first = page_of(&history);
    let date = modified(&page).unwrap();
    assert_eq!(make(&history, NOBODY), Ok(Made::Current));
    assert_eq!(modified(&page).unwrap(), date);

    // The history is newer, also when its date is ahead of the clock.
    date_ahead(&history, 3600);
    assert_eq!(make(&history, NOBODY), Ok(Made::Written));
    assert_eq!(make(&history, NOBODY), Ok(Made::Current));
    assert_eq!(std::fs::read_to_string(&page).unwrap(), first);

    // A page of an earlier version of this program.
    let old = first.replacen("history page 1 ", "history page 0 ", 1);
    std::fs::write(&page, old).unwrap();
    assert_eq!(make(&history, NOBODY), Ok(Made::Written));
    assert_eq!(std::fs::read_to_string(&page).unwrap(), first);

    // A history that was completed where it is, at a time when the clock was behind.
    let first = std::fs::read_to_string(&page).unwrap();
    let parts = [("features", json!({"features": []}))];
    assert_eq!(save(&dir, "v1.2 Gear", "Doc", &parts), history);
    let file = std::fs::File::options().write(true).open(&history).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000))
        .unwrap();
    drop(file);
    assert!(lacks_page(&history));
    assert_eq!(make(&history, NOBODY), Ok(Made::Written));
    assert_ne!(std::fs::read_to_string(&page).unwrap(), first);
    assert_eq!(make(&history, NOBODY), Ok(Made::Current));

    // Nothing but the history and its page is left behind.
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_page_of_a_person_is_never_replaced() {
    let dir = tmp_dir("history-page-theirs");
    let history = simple(&dir, "a");
    let page = beside(&history);
    let whole = page_of(&history);

    // Changed, of the same length, and cut off.
    let changed = [
        whole.replace("Body", "Mine, with a note"),
        whole.replace("Body", "Mine"),
        whole[..whole.len() - 9].to_owned(),
    ];
    for text in changed {
        std::fs::write(&page, &text).unwrap();
        date_ahead(&history, 3600);
        assert_eq!(make(&history, NOBODY), Ok(Made::Kept));
        assert_eq!(std::fs::read_to_string(&page).unwrap(), text);
        assert!(readable(&page));
    }
    // A file of their own under the name of the page.
    std::fs::write(&page, b"mine").unwrap();
    assert_eq!(make(&history, NOBODY), Ok(Made::Kept));
    assert_eq!(std::fs::read(&page).unwrap(), b"mine");
    assert!(!readable(&page));

    // A copy of a page of ours that they uploaded to Onshape.
    std::fs::write(&page, &whole).unwrap();
    assert_eq!(make(&history, &|path| path == page), Ok(Made::Kept));
    assert_eq!(make(&history, NOBODY), Ok(Made::Written));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_page_follows_its_renamed_history() {
    let dir = tmp_dir("history-page-rename");
    let progress = dir.join("state.json");
    let old = simple(&dir, "Old");
    let changed = page_of(&old).replace("Body", "Mine");
    std::fs::write(beside(&old), &changed).unwrap();
    let mut state = resume::State::default();
    state.push(record(&old, false));
    resume::store(Some(&progress), &state).unwrap();
    let mut rename = |stem: &str| {
        let (host, progress) = ("cad.onshape.com", Some(progress.as_path()));
        resume::rename_saved(&mut state, progress, host, "d", "e", "m", stem)
    };
    assert_eq!(rename("New"), Ok(true));
    let page = dir.join("New.history.html");
    assert!(!beside(&old).exists());
    assert_eq!(std::fs::read_to_string(&page).unwrap(), changed);

    // A file that is there already stays, and so does the page.
    std::fs::write(dir.join("Third.history.html"), b"mine").unwrap();
    assert_eq!(rename("Third"), Ok(true));
    let third = std::fs::read(dir.join("Third.history.html")).unwrap();
    assert_eq!(third, b"mine");
    assert!(page.is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_end_of_an_export_makes_what_is_missing_and_goes_on_after_a_failure() {
    let dir = tmp_dir("history-page-missing");
    let out = dir.join("out");
    std::fs::create_dir(&out).unwrap();
    let (good, upload) = (simple(&out, "good"), simple(&out, "upload"));
    let elsewhere = simple(&dir, "elsewhere");
    let bad = out.join("bad.onshape-bundle");
    std::fs::write(&bad, b"no archive").unwrap();
    let mut state = resume::State::default();
    for (path, uploaded) in [
        (&bad, false),
        (&good, false),
        (&upload, true),
        (&elsewhere, false),
    ] {
        state.push(record(path, uploaded));
    }
    let steps = std::cell::RefCell::new(Vec::new());
    let events = |event: Event| {
        if let Event::Step { text } = event {
            steps.borrow_mut().push(text);
        }
    };
    let mut failed = Vec::new();
    let mut run = |stopped: bool| {
        let cancel = AtomicBool::new(stopped);
        make_missing(&out, &state, &cancel, &events, &mut |record, trouble| {
            failed.push((record.path.clone(), trouble.outcome()));
        });
    };
    run(true);
    assert!(!beside(&good).exists());
    run(false);
    assert!(beside(&good).is_file());
    // An uploaded file is no history, whatever its name says.
    assert!(!beside(&upload).exists());
    assert!(!beside(&elsewhere).exists());
    assert_eq!(failed, [(bad, "no history page: damaged")]);
    assert_eq!(
        steps.borrow().last().unwrap(),
        "Writing pages to read 2 histories…"
    );

    let quiet = |_: Event| {};
    let mut log = run_log::RunLog::open(&out, &quiet);
    let outcome = Trouble::NotWritten("a reason with a name".into()).outcome();
    let identity = ("h", "d", "e");
    item_log(&mut log, &SystemClock, identity, outcome, None, UNIX_EPOCH).unwrap();
    drop(log);
    let log = std::fs::read_to_string(out.join("lifeboat-onshape.log")).unwrap();
    assert!(log.contains("\tno history page: not written\t-\t"), "{log}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_export_into_folders_makes_the_pages_and_the_overview_links_to_them() {
    let dir = tmp_dir("history-page-export");
    let out = dir.join("out");
    let pages: Vec<PathBuf> = (0..2)
        .map(|n| out.join(format!("Doc {n}/Gear.history.html")))
        .collect();
    let mut account = Account::new();
    let summary = run_with(&dir, &mut account, true, Folders::Stored);
    assert_eq!((summary.failed, summary.saved), (0, 4));
    let link = "\"p\":\"./Doc%201/Gear.history.html\"";
    let overview = || std::fs::read_to_string(out.join("index.html")).unwrap();
    holds(&overview(), link);
    for page in &pages {
        holds(&std::fs::read_to_string(page).unwrap(), "Extrude · ");
    }

    // Nothing changed: the same pages. One that was removed comes back, without a request for it.
    let dates: Vec<_> = pages.iter().map(|page| modified(page)).collect();
    std::fs::remove_file(&pages[1]).unwrap();
    let summary = run_with(&dir, &mut account, true, Folders::Stored);
    assert_eq!((summary.failed, summary.saved), (0, 0));
    assert!(!account.asked.iter().any(|path| path.ends_with("/features")));
    assert_eq!(modified(&pages[0]), dates[0]);
    assert!(readable(&pages[1]));

    // The pages are neither checked nor missed, and the links hold in a moved folder.
    let moved = dir.join("moved");
    std::fs::rename(&out, &moved).unwrap();
    let check =
        |state: &str| check_folder(&moved, state, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
    let found = check("state.json");
    assert!(found.bad.is_empty(), "{:?}", found.bad);
    let without_a_list = check("absent.json").not_checked;
    for n in 0..2 {
        std::fs::remove_file(moved.join(format!("Doc {n}/Gear.history.html"))).unwrap();
    }
    assert_eq!(check("absent.json").not_checked, without_a_list);
    assert!(check("state.json").bad.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pages_for_a_backup_that_is_already_there() {
    let dir = tmp_dir("history-page-backup");
    let mut account = Account::new();
    run_with(&dir, &mut account, true, Folders::Stored);
    let (out, state_file) = (dir.join("out"), dir.join("out/state.json"));
    let index = out.join("index.html");
    let link = |n: usize| format!("\"p\":\"./Doc%20{n}/Gear.history.html\",");
    // As an earlier version left it.
    let mut overview = std::fs::read_to_string(&index).unwrap();
    for n in 0..2 {
        std::fs::remove_file(out.join(format!("Doc {n}/Gear.history.html"))).unwrap();
        overview = overview.replace(&link(n), "");
    }
    std::fs::write(&index, &overview).unwrap();
    let state = std::fs::read(&state_file).unwrap();

    // The check of the folder counts them.
    let without = || {
        let never = AtomicBool::new(false);
        let found = check_folder(&out, "state.json", &never, &mut |_, _| {}).unwrap();
        found.without_page
    };
    assert_eq!(without(), 2);

    // Stopped before the first one, and with its progress to the end.
    let mut told = Vec::new();
    let mut run = |stopped: bool| {
        let cancel = AtomicBool::new(stopped);
        make_history_pages(&out, &state_file, &cancel, &mut |n, total| {
            told.push((n, total));
        })
        .unwrap()
    };
    let report = run(true);
    assert_eq!((report.made, report.stopped), (0, true));
    let report = run(false);
    assert_eq!(told, [(0, 2), (1, 2), (2, 2)]);
    assert_eq!(without(), 0);
    let wanted = HistoryPages {
        histories: 2,
        made: 2,
        ..Default::default()
    };
    assert_eq!(report, wanted);
    let linked = std::fs::read_to_string(&index).unwrap();
    holds(&linked, &link(0));
    holds(&linked, &link(1));
    assert_eq!(std::fs::read(&state_file).unwrap(), state);

    // The second time, nothing is written.
    let date = modified(&index);
    let report = make_all(&out, &state_file).unwrap();
    assert_eq!((report.made, report.already_there), (0, 2));
    assert_eq!(modified(&index), date);

    // The lists name the files in the first folder. So the overview in a copy gets its links later.
    let copy = dir.join("copy");
    std::fs::create_dir_all(copy.join("Doc 0")).unwrap();
    for name in [
        "index.html",
        "state.json",
        "state.json.names",
        "Doc 0/Gear.onshape-bundle",
    ] {
        std::fs::copy(out.join(name), copy.join(name)).unwrap();
    }
    let before = std::fs::read(copy.join("index.html")).unwrap();
    let report = make_all(&copy, &copy.join("state.json")).unwrap();
    assert_eq!((report.made, report.overview_waits), (1, true));
    assert_eq!(std::fs::read(copy.join("index.html")).unwrap(), before);

    // Without a progress file and an overview, with one damaged history and one page of a person.
    let plain = dir.join("plain");
    std::fs::create_dir(&plain).unwrap();
    simple(&plain, "good");
    std::fs::write(beside(&simple(&plain, "own")), b"mine").unwrap();
    std::fs::write(plain.join("bad.onshape-bundle"), b"no archive").unwrap();
    let report = make_all(&plain, &plain.join("state.json")).unwrap();
    assert_eq!((report.histories, report.made, report.kept), (3, 1, 1));
    assert_eq!(report.not_made.len(), 1);
    assert_eq!(report.not_made[0].file, "bad.onshape-bundle");
    assert_eq!(report.not_made[0].reason, Trouble::Damaged.to_string());
    assert!(!report.overview_waits);
    assert!(!plain.join("index.html").exists());

    // A folder in use, and one that is not there.
    let held = resume::lock(Some(&state_file)).unwrap();
    let refused = make_all(&out, &state_file).unwrap_err();
    assert_eq!(refused, FOLDER_IN_USE);
    drop(held);
    assert!(make_all(&dir.join("absent"), &state_file).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
