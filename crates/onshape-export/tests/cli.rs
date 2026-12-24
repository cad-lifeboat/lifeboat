// Exercise the actual executable. These cases fail before browser startup.
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

const LINK: &str =
    "https://cad.onshape.com/documents/0123456789abcdef01234567/w/0123456789abcdef01234567";

struct Temp(std::path::PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "onshape-cli-process-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_onshape-export"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn invalid(out: Output) {
    assert_eq!(out.status.code(), Some(2));
    let stdout = String::from_utf8(out.stdout).unwrap();
    if stdout.starts_with('{') {
        let event: serde_json::Value = serde_json::from_str(stdout.trim_end()).unwrap();
        assert_eq!(event["type"], "finished");
        assert_eq!(event["exit_code"], 2);
    } else {
        // Without --json an argument error prints its one line on stderr and nothing on stdout.
        assert!(stdout.is_empty(), "{stdout}");
    }
    let text = String::from_utf8(out.stderr).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(!text.trim().is_empty());
}

#[test]
fn arguments_and_links_files() {
    let temp = Temp::new();
    for args in [
        vec![],
        vec!["--json"],
        vec!["--out"],
        vec!["--out", "--json"],
        vec!["--out", "out"],
        vec!["--out", "out", "--unknown"],
        vec!["--out", "out", "--links-file", "absent"],
    ] {
        invalid(temp.run(&args));
    }
    for option in ["--out", "--profile", "--state", "--links-file"] {
        invalid(temp.run(&["--json", "--out", "out", option]));
        invalid(temp.run(&["--json", "--out", "out", option, "--json"]));
        invalid(temp.run(&["--json", "--out", "out", option, "x", option, "y", LINK]));
    }
    std::fs::create_dir(temp.0.join("folder")).unwrap();
    for (name, bytes) in [("empty", &b"\r\n  \r\n"[..]), ("nonutf8", &b"\xff"[..])] {
        std::fs::write(temp.0.join(name), bytes).unwrap();
    }
    for name in ["empty", "nonutf8", "folder", "absent"] {
        invalid(temp.run(&["--json", "--out", "out", "--links-file", name]));
    }
    invalid(temp.run(&["--json", "--out", "out", "--links-file", "absent", LINK]));
    std::fs::write(temp.0.join("occupied"), b"keep").unwrap();
    invalid(temp.run(&["--json", "--out", "occupied", LINK]));
    invalid(temp.run(&["--json", "--out", "occupied/child", LINK]));
    assert_eq!(std::fs::read(temp.0.join("occupied")).unwrap(), b"keep");
}

#[test]
fn unsupported_links_file_encodings_name_the_line() {
    let temp = Temp::new();
    let mut little = vec![0xff, 0xfe];
    little.extend(LINK.encode_utf16().flat_map(u16::to_le_bytes));
    let mut big = vec![0xfe, 0xff];
    big.extend(LINK.encode_utf16().flat_map(u16::to_be_bytes));
    let mut windows = format!("{LINK}\r\n{LINK} # ").into_bytes();
    windows.push(0x96);
    for (bytes, line) in [(little, 1), (big, 1), (windows, 2)] {
        std::fs::write(temp.0.join("links"), bytes).unwrap();
        let out = temp.run(&["--out", "out", "--links-file", "links"]);
        let message = String::from_utf8(out.stderr.clone()).unwrap();
        assert!(message.contains(&format!("line {line}")), "{message}");
        assert!(message.contains("UTF-8"));
        invalid(out);
    }
}

#[test]
fn json_startup_failure_and_unicode_paths() {
    let temp = Temp::new();
    // A file in place of the profile guarantees an offline startup failure.
    std::fs::write(temp.0.join("profile"), b"keep").unwrap();
    std::fs::write(
        temp.0.join("链接 list"),
        format!("\u{feff}{LINK}\r\n{LINK}\r\n"),
    )
    .unwrap();
    let out = temp.run(&[
        "--json",
        "--out",
        "输出 folder",
        "--profile",
        "profile",
        "--links-file",
        "链接 list",
    ]);
    assert_eq!(out.status.code(), Some(5));
    assert!(out.stderr.is_empty());
    assert!(temp.0.join("输出 folder").is_dir());
    let events: Vec<serde_json::Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["type"], "error");
    assert_eq!(events[0]["reason"], "export_error");
    assert!(!events[0]["message"].as_str().unwrap().is_empty());
    assert_eq!(events[0]["plain"], events[0]["message"]);
    assert_eq!(events[1]["type"], "finished");
    assert_eq!(events[1]["renamed"], 0);

    assert_eq!(events[1]["exit_code"], out.status.code().unwrap());
}

#[test]
fn relative_out_folder_is_accepted_on_every_system() {
    let temp = Temp::new();
    // A file in place of the profile guarantees an offline startup failure after --out is used.
    std::fs::write(temp.0.join("profile"), b"keep").unwrap();
    let out = temp.run(&[
        "--json",
        "--out",
        "relative/out",
        "--profile",
        "profile",
        LINK,
    ]);
    assert_eq!(out.status.code(), Some(5), "{:?}", out.stdout);
    assert!(temp.0.join("relative").join("out").is_dir());
    invalid(temp.run(&["--json", "--out", "", LINK]));
}

#[test]
fn help_documents_exit_codes() {
    let temp = Temp::new();
    let out = temp.run(&["--help"]);
    assert!(out.status.success());
    let help = String::from_utf8(out.stdout).unwrap();
    for code in [
        "0 done",
        "1 not everything",
        "2 invalid",
        "3 sign",
        "4 browser",
        "5 other",
        "130 stopped",
    ] {
        assert!(help.contains(code), "{code}");
    }
    assert!(temp.run(&["--version"]).status.success());
}

#[test]
fn json_preflight_errors_have_stable_reasons() {
    let temp = Temp::new();
    std::fs::write(temp.0.join("occupied"), b"keep").unwrap();
    for (args, reason) in [
        (vec!["--unknown", "--json"], "invalid_arguments"),
        (vec!["--out", "--json"], "invalid_arguments"),
        (
            vec!["--json", "--out", "out", "bad link"],
            "invalid_arguments",
        ),
        (
            vec!["--json", "--out", "out", "--links-file", "absent"],
            "invalid_arguments",
        ),
        (
            vec!["--json", "--out", "occupied", LINK],
            "output_unwritable",
        ),
    ] {
        let out = temp.run(&args);
        assert_eq!(out.status.code(), Some(2));
        let final_event: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(final_event["type"], "finished");
        assert_eq!(final_event["exit_code"], out.status.code().unwrap());
        let text = String::from_utf8(out.stderr).unwrap();
        assert_eq!(text.lines().count(), 1);
        let value: serde_json::Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(value["type"], "error");
        assert_eq!(value["reason"], reason);
        assert!(!value["message"].as_str().unwrap().is_empty());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn missing_default_profile_is_json() {
    let temp = Temp::new();
    let out = Command::new(env!("CARGO_BIN_EXE_onshape-export"))
        .current_dir(&temp.0)
        .env_remove("HOME")
        .env_remove("XDG_DATA_HOME")
        .args(["--json", "--out", "out", LINK])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let value: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(value["reason"], "profile_unavailable");
    assert!(value["message"].as_str().unwrap().contains("--profile DIR"));
}

#[test]
fn option_edge_cases() {
    let temp = Temp::new();
    for option in ["--out", "--profile", "--state", "--links-file"] {
        invalid(temp.run(&[option]));
        invalid(temp.run(&[option, "--no-step"]));
        invalid(temp.run(&[option, "x", option, "y", LINK]));
    }
    for option in ["--json", "--no-step", "--no-drawings"] {
        invalid(temp.run(&["--out", "out", option, option, LINK]));
    }
    invalid(temp.run(&["--unknown\noption"]));
    for flag in ["--help", "-h", "--version", "-V"] {
        for args in [
            vec![flag],
            vec!["--unknown", flag],
            vec!["--out", flag],
            vec!["--out", "out", LINK, flag],
            vec!["--links-file", "absent", flag],
        ] {
            let out = temp.run(&args);
            assert_eq!(out.status.code(), Some(0), "{args:?}");
            assert!(out.stderr.is_empty());
            let text = String::from_utf8(out.stdout).unwrap();
            assert!(text.starts_with(if flag == "--help" || flag == "-h" {
                "Usage:"
            } else {
                "onshape-export "
            }));
        }
    }
    std::fs::create_dir(temp.0.join("folder")).unwrap();
    std::fs::write(temp.0.join("empty"), b"").unwrap();
    std::fs::write(temp.0.join("occupied"), b"keep").unwrap();
    for name in ["absent", "folder", "empty"] {
        invalid(temp.run(&["--out", "out", "--links-file", name]));
    }
    // A file destination proves valid links after -- reached output preflight.
    let out = temp.run(&["--out", "occupied", "--", LINK]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("Choose a writable folder"));
    invalid(out);
    invalid(temp.run(&["--out", "occupied", LINK]));
    for flag in ["--help", "-h", "--version", "-V"] {
        invalid(temp.run(&["--out", "out", "--", flag]));
    }
}

#[test]
fn plain_export_stdout_contains_only_summary() {
    let temp = Temp::new();
    std::fs::write(temp.0.join("profile"), b"keep").unwrap();
    let out = temp.run(&["--out", "out", "--profile", "profile", LINK]);
    assert_eq!(out.status.code(), Some(5));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1);
    assert!(stdout.starts_with("Finished:"));
    assert!(!out.stderr.is_empty());
}

#[test]
fn verify_reports_counts_and_exit_codes() {
    let temp = Temp::new();
    let out = temp.0.join("out");
    std::fs::create_dir(&out).unwrap();
    let step = out.join("a.step");
    std::fs::write(&step, b"ISO-10303-21;\nEND-ISO-10303-21;\n").unwrap();
    let bad = out.join("b.step");
    std::fs::write(&bad, b"nothing").unwrap();
    let state = out.join(".onshape-export-state.json");
    let row = |path: &std::path::Path| serde_json::json!({"document": "d", "element": "e", "microversion": "m", "path": path});
    std::fs::write(&state, serde_json::json!([row(&step)]).to_string()).unwrap();
    let ok = temp.run(&["--verify", "out"]);
    assert_eq!(ok.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(ok.stdout).unwrap(),
        "Verified: 1 checked, 0 missing, 0 changed, 0 bad bundles, 0 bad STEP, 0 bad PDF, 0 bad Parasolid\n"
    );
    std::fs::write(
        &state,
        serde_json::json!([row(&step), row(&bad)]).to_string(),
    )
    .unwrap();
    let out = temp.run(&["--verify", "out", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    let event: serde_json::Value = serde_json::from_str(stdout.trim_end()).unwrap();
    assert_eq!(event["type"], "finished");
    assert_eq!(event["checked"], 2);
    assert_eq!(event["bad_step"], 1);
    assert_eq!(event["bad_pdf"], 0);
    assert_eq!(event["bad_parasolid"], 0);
    assert_eq!(event["missing"], 0);
    assert_eq!(event["exit_code"], 1);
    // No state file: an error, still one finished object in JSON.
    std::fs::remove_file(&state).unwrap();
    let out = temp.run(&["--verify", "out", "--json"]);
    assert_eq!(out.status.code(), Some(2));
    let event: serde_json::Value =
        serde_json::from_str(String::from_utf8(out.stdout).unwrap().trim_end()).unwrap();
    assert_eq!(event["exit_code"], 2);
}

/// A ZIP archive without compression, as an export writes it.
fn archive(members: &[(&str, String)]) -> Vec<u8> {
    let crc32 = |data: &[u8]| {
        !data.iter().fold(!0u32, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ (0xedb8_8320 * (crc & 1))
            })
        })
    };
    let (mut out, mut list) = (Vec::<u8>::new(), Vec::<u8>::new());
    for (name, text) in members {
        let size = text.len() as u32;
        // From the needed version to the length of the extra field: the same in both headers.
        let mut about = Vec::<u8>::new();
        for number in [20u16, 0x0800, 0, 0, 0] {
            about.extend(number.to_le_bytes());
        }
        for number in [crc32(text.as_bytes()), size, size] {
            about.extend(number.to_le_bytes());
        }
        about.extend((name.len() as u16).to_le_bytes());
        about.extend([0; 2]);
        list.extend(0x0201_4b50u32.to_le_bytes());
        list.extend(20u16.to_le_bytes());
        list.extend(&about);
        list.extend([0; 10]);
        list.extend((out.len() as u32).to_le_bytes());
        list.extend(name.bytes());
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend(&about);
        out.extend(name.bytes());
        out.extend(text.bytes());
    }
    let start = out.len() as u32;
    out.extend(&list);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0; 4]);
    for _ in 0..2 {
        out.extend((members.len() as u16).to_le_bytes());
    }
    out.extend((list.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0; 2]);
    out
}

#[test]
fn history_pages_are_made_without_a_browser() {
    let temp = Temp::new();
    let folder = temp.0.join("out");
    std::fs::create_dir_all(folder.join("Doc")).unwrap();
    let manifest = serde_json::json!({
        "schema": "onshape-bundle/1",
        "document": {"name": "Doc"},
        "elements": [{"id": "e", "name": "Gear", "files": {"features": "features.json"}}],
    });
    let features = serde_json::json!({"features": [
        {"featureType": "extrude", "name": "Body", "suppressed": false,
            "parameters": [{"parameterId": "depth", "expression": "12.5 mm"}]},
    ]});
    let history = archive(&[
        ("manifest.json", manifest.to_string()),
        ("features.json", features.to_string()),
    ]);
    std::fs::write(folder.join("Doc/Gear.onshape-bundle"), history).unwrap();
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();

    let first = temp.run(&["--history-pages", "out"]);
    assert_eq!(
        text(first.stdout),
        "History pages: 1 made, 0 already there, 0 of your own kept, 0 not made\n"
    );
    assert_eq!(text(first.stderr), "");
    assert_eq!(first.status.code(), Some(0));
    let page = std::fs::read_to_string(folder.join("Doc/Gear.history.html")).unwrap();
    assert!(page.contains("12.5 mm"));

    let second = temp.run(&["--history-pages", "out", "--json"]);
    assert_eq!(second.status.code(), Some(0));
    let event: serde_json::Value = serde_json::from_str(text(second.stdout).trim_end()).unwrap();
    assert_eq!(
        event,
        serde_json::json!({"type": "finished", "histories": 1, "made": 0, "already_there": 1,
            "kept": 0, "not_made": [], "folders_not_opened": 0, "overview_waits": false, "exit_code": 0})
    );

    // One damaged history has its line, and the others are not kept from their pages.
    std::fs::write(folder.join("Bad.onshape-bundle"), b"no archive").unwrap();
    let bad = temp.run(&["--history-pages", "out"]);
    assert_eq!(bad.status.code(), Some(1));
    assert!(text(bad.stdout).ends_with("1 already there, 0 of your own kept, 1 not made\n"));
    let error = text(bad.stderr);
    assert_eq!(error.lines().count(), 1, "{error}");
    assert!(error.starts_with("Bad.onshape-bundle: "), "{error}");
    let bad = temp.run(&["--history-pages", "out", "--json"]);
    let event: serde_json::Value = serde_json::from_str(text(bad.stdout).trim_end()).unwrap();
    assert_eq!(event["not_made"][0]["file"], "Bad.onshape-bundle");
    assert_eq!(event["exit_code"], 1);

    invalid(temp.run(&["--history-pages", "absent"]));
    invalid(temp.run(&["--history-pages", "absent", "--json"]));
    invalid(temp.run(&["--history-pages", "out", LINK]));
    invalid(temp.run(&["--history-pages", "out", "--verify", "out"]));
}
