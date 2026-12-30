use super::*;
use crate::tests::dir;

const DOC: &str = "0123456789abcdef01234567";
const AT: &str = "1123456789abcdef01234567";

fn link() -> Link {
    parse_link(&format!("https://cad.onshape.com/documents/{DOC}/w/{AT}")).unwrap()
}

fn listed(summaries: &mut Summaries, out: &Path, name: &str, tabs: &[(&str, &str)]) {
    let tabs: Vec<Value> = tabs
        .iter()
        .map(|(id, name)| json!({"id": id, "name": name, "elementType": "PARTSTUDIO"}))
        .collect();
    let document = Document {
        link: link(),
        mid: "mid".into(),
        name: name.into(),
        workspace: None,
    };
    let opts = Options::new(out.join("profile"), out.to_owned());
    summaries.listed(&document, &(tabs, Vec::new()), &opts);
}

fn saved(state: &mut resume::State, element: &str, mid: &str, path: &Path) {
    std::fs::write(path, b"saved").unwrap();
    state.push(resume::HostedRecord {
        host: "cad.onshape.com".into(),
        record: resume::Record {
            document: DOC.into(),
            element: element.into(),
            microversion: mid.into(),
            path: path.to_owned(),
            step_path: None,
            uploaded: false,
            workspace: None,
            tab: None,
            end_mark: None,
            end_checked: false,
            finish_checked: false,
        },
    });
}

fn write(summaries: &Summaries, out: &Path, state: &resume::State) {
    summaries.write(
        out,
        state,
        &resume::Shapes::default(),
        &resume::Empties::default(),
        UNIX_EPOCH,
    );
}

/// The rows the page holds, read back from it.
fn rows(path: &Path) -> Vec<Value> {
    let html = std::fs::read_to_string(path).unwrap();
    let data = html.split("type=\"application/json\">").nth(1).unwrap();
    let data = data.split("</script>").next().unwrap();
    let data: Value = serde_json::from_str(data).unwrap();
    data["rows"].as_array().unwrap().clone()
}

#[test]
fn names_cannot_leave_the_data_and_links_stay_beside_the_page() {
    let out = dir();
    let hostile = "</script><img src=x onerror=alert(1)> \"'&\u{202e}\u{2028}";
    let mut summaries = Summaries::default();
    listed(
        &mut summaries,
        &out,
        hostile,
        &[("a", "javascript:alert(1)")],
    );
    let mut state = resume::State::default();
    saved(&mut state, "a", "mid", &out.join("a #1%&.step"));
    write(&summaries, &out, &state);
    let html = std::fs::read_to_string(out.join("index.html")).unwrap();
    // The two script elements of the page itself, and nothing from a name.
    assert_eq!(html.matches("</script>").count(), 2);
    assert!(!html.contains("<img"));
    assert!(!html.contains('\u{2028}'));
    let rows = rows(&out.join("index.html"));
    assert_eq!(rows[0]["d"], hostile);
    assert_eq!(rows[0]["t"], "javascript:alert(1)");
    assert_eq!(rows[0]["s"], "complete");
    assert_eq!(rows[0]["f"][0]["h"], "./a%20%231%25%26.step");
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn a_page_of_someone_else_is_never_replaced() {
    let out = dir();
    let mut summaries = Summaries::default();
    listed(&mut summaries, &out, "Doc", &[("a", "Tab")]);
    let mut state = resume::State::default();
    saved(&mut state, "a", "mid", &out.join("a.step"));
    std::fs::write(out.join("index.html"), b"mine").unwrap();
    assert_eq!(find(&out), None);
    write(&summaries, &out, &state);
    let other = out.join("lifeboat-overview.html");
    assert_eq!(find(&out), Some(other.clone()));
    // The second time, our own page is replaced, also when the first name became free.
    std::fs::remove_file(out.join("index.html")).unwrap();
    listed(&mut summaries, &out, "Renamed", &[("a", "Tab")]);
    write(&summaries, &out, &state);
    assert!(!out.join("index.html").exists());
    assert_eq!(rows(&other)[0]["d"], "Renamed");
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn an_uploaded_file_stays_even_when_it_looks_like_the_page() {
    let out = dir();
    let summaries = Summaries::default();
    let mut state = resume::State::default();
    let upload = out.join("index.html");
    saved(&mut state, "a", "mid", &upload);
    std::fs::write(&upload, MARKER).unwrap();
    state.records_mut()[0].record.uploaded = true;
    write(&summaries, &out, &state);
    assert_eq!(std::fs::read_to_string(&upload).unwrap(), MARKER);
    assert!(out.join("lifeboat-overview.html").exists());
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn failures_and_names_outlive_a_restart() {
    let out = dir();
    let state_file = out.join("state.json");
    let mut summaries = Summaries::load(Some(&state_file));
    listed(&mut summaries, &out, "Doc", &[("a", "One"), ("b", "Two")]);
    summaries.note(&Event::FailedItem {
        document: "Doc".into(),
        tab: "Two".into(),
        reason: "Refused.".into(),
        link: format!("https://cad.onshape.com/documents/{DOC}/w/{AT}/e/b"),
    });
    let mut state = resume::State::default();
    saved(&mut state, "a", "mid", &out.join("a.step"));
    // A file of a document whose name was never kept here.
    saved(&mut state, "z", "mid", &out.join("Old - Part.step"));
    state.records_mut()[1].record.document = "f".repeat(24);
    write(&summaries, &out, &state);

    let again = Summaries::load(Some(&state_file));
    write(&again, &out, &state);
    let rows = rows(&out.join("index.html"));
    let row = |tab: &str| rows.iter().find(|row| row["t"] == tab).unwrap();
    assert_eq!(row("One")["s"], "complete");
    assert_eq!(row("Two")["s"], "failed");
    assert_eq!(row("Two")["r"], "Refused.");
    assert_eq!(
        row("Old - Part")["d"],
        format!("Document {}", "f".repeat(24))
    );
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn a_tab_saved_before_an_edit_shows_as_changed() {
    let out = dir();
    let mut summaries = Summaries::default();
    listed(&mut summaries, &out, "Doc", &[("a", "Tab")]);
    let mut state = resume::State::default();
    saved(&mut state, "a", "before", &out.join("a.step"));
    write(&summaries, &out, &state);
    let rows = rows(&out.join("index.html"));
    assert_eq!(rows[0]["s"], "older");
    assert_eq!(rows[0]["f"][0]["old"], true);
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn a_page_that_cannot_be_written_is_no_error_and_the_wait_is_ten_minutes() {
    let out = dir();
    let mut summaries = Summaries::default();
    listed(&mut summaries, &out, "Doc", &[("a", "Tab")]);
    let mut state = resume::State::default();
    saved(&mut state, "a", "mid", &out.join("a.step"));
    write(&summaries, &out.join("a.step"), &state);
    assert!(!summaries.due(Duration::from_secs(5)));
    assert!(!summaries.due(Duration::from_secs(604)));
    assert!(summaries.due(Duration::from_secs(605)));
    assert!(!summaries.due(Duration::from_secs(606)));
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn a_shape_saved_before_an_edit_and_its_files_are_listed_and_counted() {
    let out = dir();
    let state_file = out.join("state.json");
    let mut summaries = Summaries::load(Some(&state_file));
    listed(&mut summaries, &out, "Doc", &[("a", "Tab")]);
    let mut state = resume::State::default();
    saved(&mut state, "a", "mid", &out.join("Tab (2).step"));
    // The tab changed after its shape and Parasolid file, and before its history.
    let step = out.join("Tab.step");
    std::fs::write(&step, b"saved").unwrap();
    let mut shapes = resume::Shapes::load(Some(&state_file));
    shapes
        .add(resume::Shape {
            host: "cad.onshape.com".into(),
            document: DOC.into(),
            element: "a".into(),
            microversion: "before".into(),
            step: Some(resume::StepFile {
                path: step,
                size: 5,
                crc32: 0,
            }),
        })
        .unwrap();
    let parasolid = out.join("Tab.x_t");
    std::fs::write(&parasolid, b"saved").unwrap();
    let row = json!([{"host": "cad.onshape.com", "document": DOC, "element": "a",
        "microversion": "before", "format": "parasolid",
        "files": [{"path": parasolid, "size": 5}]}]);
    std::fs::write(Beside::Formats.path(&state_file), row.to_string()).unwrap();
    summaries.write(
        &out,
        &state,
        &shapes,
        &resume::Empties::default(),
        UNIX_EPOCH,
    );
    let rows = rows(&out.join("index.html"));
    assert_eq!(rows[0]["s"], "complete");
    let files: Vec<(&str, bool)> = rows[0]["f"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| (file["n"].as_str().unwrap(), file["old"].as_bool().unwrap()))
        .collect();
    assert_eq!(
        files,
        [
            ("Tab (2).step", false),
            ("Tab.step", true),
            ("Tab.x_t", true)
        ]
    );
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn a_design_that_uses_a_document_does_not_hide_why_that_document_failed() {
    let out = dir();
    let opts = Options::new(out.join("profile"), out.clone());
    let failed = |at: &str| Event::FailedItem {
        document: "Doc".into(),
        tab: String::new(),
        reason: format!("Refused {at}."),
        link: format!("https://cad.onshape.com/documents/{DOC}/{at}"),
    };
    let used = Document {
        link: Link {
            kind: "m".into(),
            workspace_or_version_id: "old".into(),
            ..link()
        },
        mid: "old".into(),
        name: "Doc".into(),
        workspace: None,
    };
    let tab = json!({"id": "a", "name": "Tab", "elementType": "PARTSTUDIO"});
    let tabs = (vec![tab], Vec::new());

    // The document itself failed: that stays when an older revision of it is opened.
    let mut summaries = Summaries::default();
    summaries.note(&failed(&format!("w/{AT}")));
    assert!(summaries.failed_itself("cad.onshape.com", DOC));
    summaries.listed_use(&used, &tabs, &opts);
    assert!(summaries.docs[0].failed.is_some());
    assert!(summaries.docs[0].tabs[0].used);

    // Only the older revision failed: that is over once it opens.
    let mut summaries = Summaries::default();
    summaries.note(&failed("m/old"));
    summaries.use_failed("cad.onshape.com", DOC);
    assert!(!summaries.failed_itself("cad.onshape.com", DOC));
    summaries.listed_use(&used, &tabs, &opts);
    assert!(summaries.docs[0].failed.is_none());
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn a_document_known_only_through_a_design_is_not_said_to_have_no_tabs() {
    let out = dir();
    let opts = Options::new(out.join("profile"), out.clone());
    let mut summaries = Summaries::default();
    listed(&mut summaries, &out, "Doc", &[("a", "Tab")]);
    let mut state = resume::State::default();
    saved(&mut state, "a", "mid", &out.join("a.step"));
    let other = |kind: &str| Document {
        link: parse_link(&format!(
            "https://cad.onshape.com/documents/{AT}/{kind}/{AT}"
        ))
        .unwrap(),
        mid: AT.into(),
        name: "Other".into(),
        workspace: None,
    };
    let none = (Vec::new(), Vec::new());
    let shown = |summaries: &Summaries| {
        write(summaries, &out, &state);
        let rows = rows(&out.join("index.html"));
        let row = rows.iter().find(|row| row["d"] == "Other");
        row.map(|row| row["s"].clone())
    };
    // The tab that is used is of a kind that is not saved, or is gone. Said again by a later run.
    for _ in 0..2 {
        summaries.listed_use(&other("m"), &none, &opts);
        assert_eq!(shown(&summaries), None);
    }
    // The person exports it too, and there it has no tabs. A design that uses it changes nothing.
    summaries.listed(&other("w"), &none, &opts);
    assert_eq!(shown(&summaries), Some(json!("none")));
    summaries.listed_use(&other("m"), &none, &opts);
    assert_eq!(shown(&summaries), Some(json!("none")));
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn a_design_whose_file_cannot_be_read_keeps_its_links_or_counts_as_not_checked() {
    let out = dir();
    let document = Document {
        link: link(),
        mid: "mid".into(),
        name: "Doc".into(),
        workspace: None,
    };
    let tab = json!({"id": "a", "name": "Box", "elementType": "ASSEMBLY"});
    let opts = Options::new(out.join("profile"), out.clone());
    let mut state = resume::State::default();
    saved(&mut state, "a", "mid", &out.join("Box.step"));
    let list = out.join("Box.assembly.json");
    let begun = || {
        let mut summaries = Summaries::default();
        let tabs = (vec![tab.clone()], Vec::new());
        summaries.listed(&document, &tabs, &opts);
        let item = Item {
            document: document.clone(),
            tab: tab.clone(),
        };
        summaries.parts_list(&item, Some(&list));
        summaries
    };
    // How many other documents the page names, and how many designs it could not check.
    let said = |summaries: &Summaries| {
        write(summaries, &out, &state);
        let html = std::fs::read_to_string(out.join("index.html")).unwrap();
        let data = html.split("type=\"application/json\">").nth(1).unwrap();
        let data = data.split("</script>").next().unwrap();
        let data: Value = serde_json::from_str(data).unwrap();
        let others = data["others"].as_array().map_or(0, Vec::len);
        (others, data["unread"].as_u64().unwrap_or(0))
    };
    let part = json!({"documentId": "other", "elementId": "gear", "documentMicroversion": "r"});
    let file = json!({"document": {"id": DOC},
        "definition": {"rootAssembly": {"instances": [part]}}});
    std::fs::write(&list, file.to_string()).unwrap();
    let known = begun();
    assert_eq!(said(&known), (1, 0));

    // It is there and cannot be read.
    std::fs::remove_file(&list).unwrap();
    std::fs::create_dir(&list).unwrap();
    assert_eq!(said(&known), (1, 0));
    let new = begun();
    assert_eq!(said(&new), (0, 1));

    // It can be read again, in the same run.
    std::fs::remove_dir(&list).unwrap();
    std::fs::write(&list, file.to_string()).unwrap();
    assert_eq!(said(&new), (1, 0));
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn the_page_counts_designs_whose_files_do_not_say_what_they_use() {
    let out = dir();
    let unread = |path: &Path| {
        let html = std::fs::read_to_string(path).unwrap();
        let data = html.split("type=\"application/json\">").nth(1).unwrap();
        let data = data.split("</script>").next().unwrap();
        let data: Value = serde_json::from_str(data).unwrap();
        data["unread"].as_u64()
    };
    let document = Document {
        link: link(),
        mid: "mid".into(),
        name: "Doc".into(),
        workspace: None,
    };
    let tab = json!({"id": "a", "name": "Box", "elementType": "ASSEMBLY"});
    let opts = Options::new(out.join("profile"), out.clone());
    let mut summaries = Summaries::default();
    summaries.listed(&document, &(vec![tab.clone()], Vec::new()), &opts);
    let mut state = resume::State::default();
    saved(&mut state, "a", "mid", &out.join("Box.step"));
    write(&summaries, &out, &state);
    let page = out.join("index.html");
    assert_eq!(unread(&page), Some(1));

    let list = out.join("Box.assembly.json");
    std::fs::write(&list, "{}").unwrap();
    summaries.parts_list(&Item { document, tab }, Some(&list));
    write(&summaries, &out, &state);
    assert_eq!(unread(&page), None);
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn the_end_mark_of_a_version_comes_without_advice_that_cannot_help() {
    let out = dir();
    let opts = Options::new(out.join("profile"), out.clone());
    let tab = json!({"id": "a", "name": "Tab", "elementType": "PARTSTUDIO"});
    let mut state = resume::State::default();
    saved(&mut state, "a", "mid", &out.join("a.onshape-bundle"));
    state.records_mut()[0].record.end_checked = true;
    for (kind, fixed) in [("w", false), ("v", true), ("m", true)] {
        let address = format!("https://cad.onshape.com/documents/{DOC}/{kind}/{AT}");
        let document = Document {
            link: parse_link(&address).unwrap(),
            mid: "mid".into(),
            name: "Doc".into(),
            workspace: None,
        };
        let mut summaries = Summaries::default();
        summaries.listed(&document, &(vec![tab.clone()], Vec::new()), &opts);
        summaries.note(&Event::EndMark {
            document: "Doc".into(),
            tab: "Tab".into(),
            step: 1,
            steps: 3,
            link: format!("{address}/e/a"),
        });
        write(&summaries, &out, &state);
        let rows = rows(&out.join("index.html"));
        assert_eq!(rows[0]["s"], "end_mark");
        assert_eq!(rows[0]["r"], end_mark_text(1, 3, fixed), "{kind}");
    }
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn the_end_mark_of_a_version_leaves_room_for_its_configurations() {
    let out = dir();
    let opts = Options::new(out.join("profile"), out.clone());
    let address = format!("https://cad.onshape.com/documents/{DOC}/m/{AT}");
    let document = Document {
        link: parse_link(&address).unwrap(),
        mid: AT.into(),
        name: "Doc".into(),
        workspace: None,
    };
    let tab = json!({"id": "a", "name": "Tab", "elementType": "PARTSTUDIO"});
    let tabs = (vec![tab], Vec::new());
    let mut summaries = Summaries::default();
    summaries.listed_use(&document, &tabs, &opts);
    summaries.note(&Event::EndMark {
        document: "Doc".into(),
        tab: "Tab".into(),
        step: 1,
        steps: 3,
        link: format!("{address}/e/a"),
    });
    let offered = Offered::default_only(8, false);
    summaries.docs[0].tabs[0].configurations = Some((AT.into(), Some(offered)));
    // Listed again in a later run: what the history said about it stays.
    summaries.listed_use(&document, &tabs, &opts);
    let mut state = resume::State::default();
    saved(&mut state, "a", AT, &out.join("a.onshape-bundle"));
    state.records_mut()[0].record.end_checked = true;
    write(&summaries, &out, &state);
    let rows = rows(&out.join("index.html"));
    assert_eq!(rows[0]["t"], "Tab (as used in another design)");
    assert_eq!(rows[0]["s"], "end_mark");
    let mark = end_mark_text(1, 3, true);
    let more = offered.text().unwrap();
    assert_eq!(rows[0]["r"], format!("{mark} {more}"));
    std::fs::remove_dir_all(out).unwrap();
}

#[test]
fn a_history_nobody_looked_at_is_not_said_to_have_the_finished_shape() {
    let out = dir();
    let mut summaries = Summaries::default();
    listed(&mut summaries, &out, "Doc", &[("a", "Tab")]);
    summaries.note(&Event::EndMark {
        document: "Doc".into(),
        tab: "Tab".into(),
        step: 2,
        steps: 4,
        link: format!("https://cad.onshape.com/documents/{DOC}/w/{AT}/e/a"),
    });
    let mut state = resume::State::default();
    saved(&mut state, "a", "mid", &out.join("a.onshape-bundle"));
    let record = &mut state.records_mut()[0].record;
    (record.end_mark, record.end_checked) = (Some([2, 4]), true);
    for looked in [false, true] {
        state.records_mut()[0].record.finish_checked = looked;
        write(&summaries, &out, &state);
        let rows = rows(&out.join("index.html"));
        let row = &rows[0];
        assert_eq!(row["s"], "end_mark");
        let words = row["r"].as_str().unwrap();
        assert!(words.contains("step 2 of 4"), "{words}");
        assert_eq!(words.contains("has the finished shape"), looked, "{words}");
        assert_eq!(words.contains("can lack"), !looked, "{words}");
    }
    std::fs::remove_dir_all(out).unwrap();
}
