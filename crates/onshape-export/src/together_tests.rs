//! Folders, document files, and the overview page in one export, and the folder check of it.
use super::document_info_tests::{run_with, Account};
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
