//! Backups that were moved or copied: the check of the command and of the window, and the lists
//! that an export into such a folder rewrites.
use super::*;
use crate::test_support::tmp_dir;

const STEP: &[u8] = b"ISO-10303-21;\nHEADER;\nENDSEC;\nEND-ISO-10303-21;\n";
const STATE: &str = "state.json";

fn row(path: &str) -> Value {
    json!({"document": "d", "element": path, "microversion": "m", "path": path,
        "file_size": STEP.len()})
}
fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}
fn write(path: &Path, value: &Value) {
    std::fs::write(path, value.to_string()).unwrap();
}
/// Every file below `dir` with its bytes.
fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            all.extend(snapshot(&path));
        } else {
            all.push((path.clone(), std::fs::read(path).unwrap()));
        }
    }
    all.sort();
    all
}
fn copy(from: &Path, to: &Path) {
    for (path, bytes) in snapshot(from) {
        let target = to.join(path.strip_prefix(from).unwrap());
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(target, bytes).unwrap();
    }
}
fn counts(dir: &Path) -> (usize, usize, usize) {
    let report = verify(&dir.join(STATE)).unwrap();
    (report.checked, report.missing, report.changed)
}
fn window(dir: &Path) -> Vec<(String, Fault, bool)> {
    check_folder(dir, STATE, &AtomicBool::new(false), &mut |_, _| {})
        .unwrap()
        .bad
        .into_iter()
        .map(|bad| (bad.file, bad.fault, bad.replaced))
        .collect()
}

#[test]
fn the_command_and_the_window_agree_on_flat_and_sorted_folders() {
    for sorted in [false, true] {
        let (first, second) = (tmp_dir("mv-first"), tmp_dir("mv-second"));
        let inner = if sorted { "Doc" } else { "" };
        let at = |root: &Path, name: &str| {
            if sorted {
                root.join(inner).join(name)
            } else {
                root.join(name)
            }
        };
        std::fs::create_dir_all(at(&first, "a.step").parent().unwrap()).unwrap();
        let names = ["a.step", "b.step", "c.step"];
        for name in names {
            std::fs::write(at(&first, name), STEP).unwrap();
        }
        let rows = names.map(|name| row(&text(&at(&first, name))));
        write(&first.join(STATE), &json!(rows));
        if sorted {
            write(
                &first.join("state.json.folders"),
                &json!({"sorted": true, "documents": {"cad.onshape.com/d": "Doc"}}),
            );
        }
        assert_eq!(counts(&first), (3, 0, 0));
        assert!(window(&first).is_empty());

        copy(&first, &second);
        assert_eq!(counts(&second), (3, 0, 0));
        std::fs::remove_file(at(&second, "b.step")).unwrap();
        std::fs::write(at(&second, "c.step"), &STEP[..20]).unwrap();
        let before = snapshot(&first);
        assert_eq!(counts(&second), (3, 1, 1));
        let shown = |name: &str| text(at(&second, name).strip_prefix(&second).unwrap());
        assert_eq!(
            window(&second),
            [
                (shown("b.step"), Fault::Missing, true),
                (shown("c.step"), Fault::Size, true),
            ]
        );
        assert_eq!(snapshot(&first), before);
        std::fs::remove_dir_all(first).unwrap();
        std::fs::remove_dir_all(second).unwrap();
    }
}

#[test]
fn paths_written_on_another_system_are_found() {
    let dir = tmp_dir("mv-systems");
    std::fs::create_dir(dir.join("Doc")).unwrap();
    for name in ["a.step", "b.step"] {
        std::fs::write(dir.join("Doc").join(name), STEP).unwrap();
    }
    write(
        &dir.join("state.json.folders"),
        &json!({"sorted": true, "documents": {"cad.onshape.com/d": "Doc"}}),
    );
    for (a, b) in [
        (r"C:\Backup\Doc\a.step", r"\\?\C:\Backup\Doc\b.step"),
        ("/home/someone/backup/Doc/a.step", "/mnt/disk/Doc/b.step"),
    ] {
        write(&dir.join(STATE), &json!([row(a), row(b)]));
        assert_eq!(counts(&dir), (2, 0, 0), "{a}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn files_outside_the_folder_are_never_part_of_it() {
    let (dir, other) = (tmp_dir("mv-inside"), tmp_dir("mv-outside"));
    std::fs::write(other.join("x.step"), STEP).unwrap();
    let up = dir
        .join("..")
        .join(other.file_name().unwrap())
        .join("x.step");
    write(
        &dir.join(STATE),
        &json!([row(&text(&other.join("x.step")))]),
    );
    assert_eq!(counts(&dir), (1, 1, 0));
    write(&dir.join(STATE), &json!([row(&text(&up))]));
    assert_eq!(counts(&dir), (1, 1, 0));
    assert_eq!(window(&dir), [("x.step".to_owned(), Fault::Missing, true)]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(other.join("x.step"), dir.join("y.step")).unwrap();
        symlink(&other, dir.join("Doc")).unwrap();
        let rows = [
            row(&text(&dir.join("y.step"))),
            row(&text(&dir.join("Doc").join("x.step"))),
        ];
        write(&dir.join(STATE), &json!(rows));
        assert_eq!(counts(&dir), (2, 2, 0));
        assert!(window(&dir).iter().all(|(_, _, replaced)| !replaced));
    }
    assert_eq!(std::fs::read(other.join("x.step")).unwrap(), STEP);
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(other).unwrap();
}

#[test]
fn every_list_of_a_copy_names_its_own_files() {
    let (first, second) = (tmp_dir("mv-first"), tmp_dir("mv-second"));
    let bytes = bundle::zip(&[("manifest.json".to_owned(), b"{}".to_vec())]);
    let path = |name: &str| text(&first.join(name));
    std::fs::write(first.join("old.onshape-bundle"), &bytes).unwrap();
    for name in [
        "shape.step",
        "list.json",
        "sheet.dwg",
        "v1.step",
        "large.step",
    ] {
        std::fs::write(first.join(name), STEP).unwrap();
    }
    let parasolid = "**ABCDEFGHIJKLMNOPQRSTUVWXYZ**\n";
    std::fs::write(first.join("shape.x_t"), parasolid).unwrap();
    let record = |name: &str| {
        json!({"document": "d", "element": "e", "microversion": "m", "path": path(name),
            "file_size": bytes.len()})
    };
    write(&first.join(STATE), &json!([record("old.onshape-bundle")]));
    // A rename that was interrupted before its first move.
    write(
        &first.join("state.json.rename"),
        &json!({"moves": [[path("old.onshape-bundle"), path("new.onshape-bundle")]],
            "state": [record("new.onshape-bundle")]}),
    );
    write(
        &first.join("state.json.shapes"),
        &json!([{"host": "cad.onshape.com", "document": "d", "element": "s", "microversion": "m",
            "step": {"path": path("shape.step"), "size": STEP.len(), "crc32": 0}}]),
    );
    write(
        &first.join("state.json.definitions"),
        &json!([{"tab": ["cad.onshape.com", "d", "a", "m"],
            "file": [path("list.json"), STEP.len()]}]),
    );
    write(
        &first.join("state.json.drawings"),
        &json!([{"host": "cad.onshape.com", "document": "d", "element": "w", "microversion": "m",
            "format": "DWG", "files": [{"path": path("sheet.dwg"), "size": STEP.len()}]}]),
    );
    write(
        &first.join("state.json.formats"),
        &json!([{"host": "cad.onshape.com", "document": "d", "element": "s", "microversion": "m",
            "format": "parasolid",
            "files": [{"path": path("shape.x_t"), "size": parasolid.len()}]}]),
    );
    write(
        &first.join("state.json.versions"),
        &json!([{"host": "cad.onshape.com", "document": "d", "document_name": "D",
            "version": {"id": "v", "name": "V1"},
            "tabs": [{"element": "p", "name": "P", "kind": "PARTSTUDIO", "file": path("v1.step"),
                "size": STEP.len()}]}]),
    );
    write(
        &first.join("state.json.configurations"),
        &json!([{"tab": ["cad.onshape.com", "d", "c", "m"], "choices": null,
            "rows": [{"configuration": "size=large", "outcome": "saved",
                "file": [path("large.step"), STEP.len()], "shape": "x"}]}]),
    );
    copy(&first, &second);
    let before = snapshot(&first);

    let state = second.join(STATE);
    assert!(moved::follow(&second, &state).unwrap());
    let name = text(Path::new(first.file_name().unwrap()));
    for (path, contents) in snapshot(&second) {
        if path.to_string_lossy().contains("state.json") {
            assert!(
                !String::from_utf8_lossy(&contents).contains(&name),
                "{path:?}"
            );
        }
    }
    assert!(!moved::follow(&second, &state).unwrap());
    // The rename is finished in the copy.
    let records = resume::load(Some(&state)).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].path, second.join("new.onshape-bundle"));
    assert!(records[0].path.is_file());
    assert_eq!(counts(&second), (7, 0, 0));
    assert_eq!(snapshot(&first), before);
    std::fs::remove_dir_all(first).unwrap();
    std::fs::remove_dir_all(second).unwrap();
}

#[test]
fn a_progress_file_kept_elsewhere_is_left_alone() {
    let (out, progress) = (tmp_dir("mv-out"), tmp_dir("mv-progress"));
    let state = progress.join(STATE);
    write(&state, &json!([row("/somewhere/else/a.step")]));
    let before = std::fs::read(&state).unwrap();
    assert!(!moved::follow(&out, &state).unwrap());
    assert_eq!(std::fs::read(&state).unwrap(), before);
    std::fs::remove_dir_all(out).unwrap();
    std::fs::remove_dir_all(progress).unwrap();
}
