//! Serializes one of each `Event` and checks it against docs/cli-events.schema.json
//! with a tiny checker that understands only `type`, `required`, `const`, and `oneOf`.
use onshape_export::Event;
use serde_json::{json, Value};
use std::path::PathBuf;

fn schema() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/cli-events.schema.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn type_ok(value: &Value, name: &str) -> bool {
    match name {
        "string" => value.is_string(),
        "integer" => value.is_i64() || value.is_u64(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        _ => false,
    }
}

/// Returns the problems found when `value` is checked against one branch.
fn check(branch: &Value, value: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(name) = branch.get("type").and_then(Value::as_str) {
        if !type_ok(value, name) {
            problems.push(format!("expected {name}"));
            return problems;
        }
    }
    if let Some(expected) = branch.get("const") {
        if value != expected {
            problems.push(format!("expected {expected}"));
        }
    }
    let Some(object) = value.as_object() else {
        return problems;
    };
    for key in branch
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let key = key.as_str().unwrap();
        if !object.contains_key(key) {
            problems.push(format!("missing {key}"));
        }
    }
    for (key, sub) in branch
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        if let Some(field) = object.get(key) {
            problems.extend(check(sub, field).into_iter().map(|p| format!("{key}: {p}")));
        }
    }
    problems
}

fn validate(schema: &Value, value: &Value) -> Result<(), String> {
    let branches = schema["oneOf"].as_array().unwrap();
    let matching = branches
        .iter()
        .filter(|b| check(b, value).is_empty())
        .count();
    if matching == 1 {
        Ok(())
    } else {
        Err(format!("{value} matched {matching} branches"))
    }
}

#[test]
fn every_event_matches_the_documented_schema() {
    let schema = schema();
    let events = [
        Event::Step {
            text: "Opening".into(),
        },
        Event::Progress { n: 1, total: 2 },
        Event::Request { count: 3 },
        Event::Allowance {
            day: "2026-01-02".into(),
            remaining: 10,
            low: false,
            dropping_fast: true,
        },
        Event::SignInNeeded,
        Event::Listed {
            documents: 4,
            company: Some(1),
            host: Some("acme.onshape.com".into()),
            not_owned: 3,
            trashed: 2,
            folders: 1,
            folders_not_opened: 1,
        },
        Event::Paused {
            until: "2026-01-02T03:04:05Z".into(),
        },
        Event::Saved {
            path: PathBuf::from("out/file.step"),
        },
        Event::NoStep {
            part_studio: "Part Studio 1".into(),
        },
        Event::EndMark {
            document: "Document 1".into(),
            tab: "Part Studio 1".into(),
            step: 2,
            steps: 4,
            link: "https://cad.onshape.com/documents/x".into(),
        },
        Event::Checked {
            checked: 5,
            not_right: 1,
            not_repaired: 0,
        },
        Event::Error {
            plain: "Could not save.".into(),
        },
        Event::FailedItem {
            document: "Document 1".into(),
            tab: "Part Studio 1".into(),
            reason: "Could not save.".into(),
            link: "https://cad.onshape.com/documents/x".into(),
        },
        Event::Finished {
            renamed: 0,
            skipped: 1,
            saved: 2,
            failed: 3,
            stopped: false,
            halted: Some("limit"),
            folders_not_opened: 2,
            not_saved: [("drawing".to_owned(), 2)].into(),
            empty_tabs: 12,
            same_shape_tabs: 2,
            linked_documents: Some(onshape_export::LinkedDocuments {
                designs: 3,
                documents: 2,
                other_revision: 1,
            }),
            configurations: Some(onshape_export::MoreConfigurations {
                tabs: 17,
                in_all: 81,
                saved: 0,
                not_known: 3,
            }),
        },
        Event::Finished {
            renamed: 0,
            skipped: 0,
            saved: 300,
            failed: 0,
            stopped: false,
            halted: Some("browser_closed"),
            folders_not_opened: 0,
            not_saved: Default::default(),
            empty_tabs: 0,
            same_shape_tabs: 0,
            linked_documents: None,
            configurations: None,
        },
        Event::Finished {
            renamed: 0,
            skipped: 0,
            saved: 0,
            failed: 0,
            stopped: true,
            halted: None,
            folders_not_opened: 0,
            not_saved: Default::default(),
            empty_tabs: 0,
            same_shape_tabs: 0,
            linked_documents: None,
            configurations: None,
        },
    ];
    for event in events {
        let mut value = serde_json::to_value(&event).unwrap();
        // The command-line program adds these keys when it prints the line.
        match &event {
            Event::Error { plain } => {
                value["reason"] = json!("export_error");
                value["message"] = json!(plain);
            }
            Event::Finished { .. } => value["exit_code"] = json!(1),
            _ => {}
        }
        validate(&schema, &value).unwrap();
    }
}

#[test]
fn the_checker_rejects_wrong_types_and_missing_keys() {
    let schema = schema();
    assert!(validate(&schema, &json!({"type": "progress", "n": "1", "total": 2})).is_err());
    assert!(validate(&schema, &json!({"type": "progress", "n": 1})).is_err());
    let finished = json!({"type": "finished", "saved": 0, "failed": 0, "skipped": 0,
        "renamed": 0, "stopped": false, "exit_code": 1});
    assert!(validate(&schema, &finished).is_err(), "folders_not_opened");
    assert!(validate(&schema, &json!({"type": "step", "text": "x", "extra": 1})).is_ok());
}
