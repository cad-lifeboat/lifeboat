//! What an export needs to run for days without anybody: it is remembered until it has ended, so
//! that it goes on after a restart of the app or the computer, and the computer stays awake.
use lifeboat_core::jobs::Request;
use lifeboat_core::{fusion_backup, schedule};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const FILE: &str = "running-export.json";
/// Noted once the progress file is there.
const BEGUN: &str = "begun";
const NAME: &str = "io.github.cad-lifeboat.lifeboat.resume";

/// Every choice of a started export, under the names the window starts one with.
pub fn record(request: &Request) -> Value {
    let mut record = json!({
        "links": request.documents,
        "outputDir": request.output_dir,
        "step": request.step,
        "drawings": request.drawings,
        "slow": request.slow,
        "waitForAllowance": request.wait_for_allowance,
        "allDocuments": request.all_documents,
        "allWorkspaces": request.all_workspaces,
        "skipDocuments": request.skip_documents,
        "newestFirst": request.newest_first,
        "versions": request.versions,
        "paused": false,
    });
    // Kept only when chosen: without a choice of folders, the output folder decides again.
    if let Some(folders) = request.folders {
        record["folders"] = json!(folders);
    }
    if request.company_documents {
        record["companyDocuments"] = json!(true);
    }
    if request.linked_documents {
        record["linkedDocuments"] = json!(true);
    }
    if let Some(address) = &request.address {
        record["address"] = json!(address);
    }
    let formats: Vec<&str> = [(request.drawing_dwg, "dwg"), (request.drawing_dxf, "dxf")]
        .into_iter()
        .filter_map(|(wanted, name)| wanted.then_some(name))
        .collect();
    if !formats.is_empty() {
        record["drawingFormats"] = json!(format!("pdf,{}", formats.join(",")));
    }
    if request.configurations {
        record["configurations"] = json!(true);
    }
    if request.shape_parasolid {
        record["shapeFormats"] = json!("step,parasolid");
    }
    record
}

/// Remember a started export, and have the app open at the next login while it is not done.
pub fn remember(dir: &Path, request: &Request) {
    replace(dir, record(request));
    if let Some(entry) = login_entry() {
        entry.add();
    }
}

/// The same folder keeps its mark that progress was saved there, so that a disk which goes away
/// before the first save of this run is still missed.
fn replace(dir: &Path, mut value: Value) {
    let begun = unfinished(dir)
        .is_some_and(|old| old["outputDir"] == value["outputDir"] && old[BEGUN] == true);
    if begun {
        value[BEGUN] = json!(true);
    }
    write(dir, &value);
}

/// Keep a choice the person made while the export runs.
pub fn change(dir: &Path, key: &str, to: bool) {
    if let Some(mut value) = unfinished(dir) {
        value[key] = json!(to);
        write(dir, &value);
    }
}

/// The export has ended, or the person has stopped it.
pub fn forget(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(FILE));
    update_login(dir);
}

/// Whether an export is not done, or the Onshape or Fusion backup is switched on.
fn needed(dir: &Path) -> bool {
    unfinished(dir).is_some()
        || matches!(schedule::load(dir), schedule::Stored::On(_))
        || matches!(fusion_backup::load(dir), schedule::Stored::On(_))
}

/// The app opens at login while one of them needs it.
pub fn update_login(dir: &Path) {
    let Some(entry) = login_entry() else {
        return;
    };
    if needed(dir) {
        entry.add();
    } else {
        entry.remove();
    }
}

/// The export that was running when the app or the computer went down.
pub fn unfinished(dir: &Path) -> Option<Value> {
    let value: Value = serde_json::from_slice(&std::fs::read(dir.join(FILE)).ok()?).ok()?;
    (value["links"].is_array() && value["outputDir"].is_string()).then_some(value)
}

/// The folder that export saves into.
pub fn output_dir(dir: &Path) -> Option<PathBuf> {
    Some(PathBuf::from(unfinished(dir)?["outputDir"].as_str()?))
}

/// The export into this folder has saved something, so its progress file is in it.
pub fn begun(dir: &Path) {
    change(dir, BEGUN, true);
}

/// The same export for the window, which starts it. `away` is set when its progress is not in the
/// folder: then this is an empty place where the disk belongs, and nothing may be saved there.
pub fn to_go_on(dir: &Path, progress: &str) -> Option<Value> {
    let mut value = unfinished(dir)?;
    let begun = value.as_object_mut()?.remove(BEGUN) == Some(json!(true));
    let folder = PathBuf::from(value["outputDir"].as_str()?);
    if begun && !folder.join(progress).is_file() {
        value["away"] = json!(true);
    }
    Some(value)
}

/// The same while the folder does not answer: nobody can say what is in it.
pub fn away(dir: &Path) -> Option<Value> {
    let mut value = unfinished(dir)?;
    value.as_object_mut()?.remove(BEGUN);
    value["away"] = json!(true);
    Some(value)
}

/// Written beside the old file first: a power cut leaves one or the other.
fn write(dir: &Path, value: &Value) {
    let _ = std::fs::create_dir_all(dir);
    let new = dir.join(format!("{FILE}.new"));
    if std::fs::write(&new, value.to_string()).is_ok() {
        let _ = std::fs::rename(new, dir.join(FILE));
    }
}

/// Opens the app at login. A file on macOS and Linux, a value in the registry on Windows.
#[derive(Debug, PartialEq)]
enum LoginEntry {
    File {
        path: PathBuf,
        text: String,
    },
    #[cfg_attr(any(not(windows), test), allow(dead_code))]
    Registry {
        command: String,
    },
}

impl LoginEntry {
    fn add(&self) {
        match self {
            LoginEntry::File { path, text } => {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(path, text);
            }
            LoginEntry::Registry { command } => {
                registry(&[
                    "add", RUN_KEY, "/v", NAME, "/t", "REG_SZ", "/d", command, "/f",
                ]);
            }
        }
    }

    fn remove(&self) {
        match self {
            LoginEntry::File { path, .. } => {
                let _ = std::fs::remove_file(path);
            }
            LoginEntry::Registry { .. } => registry(&["delete", RUN_KEY, "/v", NAME, "/f"]),
        }
    }
}

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

fn registry(args: &[&str]) {
    let mut command = Command::new("reg");
    command.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // no console window
    }
    let _ = command.stdout(Stdio::null()).stderr(Stdio::null()).status();
}

#[cfg(test)]
fn login_entry() -> Option<LoginEntry> {
    None // Tests must never change the person's login settings.
}

#[cfg(not(test))]
fn login_entry() -> Option<LoginEntry> {
    let exe = std::env::current_exe().ok()?;
    #[cfg(windows)]
    return Some(LoginEntry::Registry {
        command: format!("\"{}\"", exe.display()),
    });
    #[cfg(not(windows))]
    {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        if cfg!(target_os = "macos") {
            mac_entry(&home, &exe)
        } else {
            // An AppImage runs from a mount that is gone after a restart.
            let exe = std::env::var_os("APPIMAGE").map_or(exe, PathBuf::from);
            Some(linux_entry(&home, &exe))
        }
    }
}

#[cfg_attr(windows, allow(dead_code))]
fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Only for an installed app: opening a bare program file would show a Terminal window.
#[cfg_attr(windows, allow(dead_code))]
fn mac_entry(home: &Path, exe: &Path) -> Option<LoginEntry> {
    let app = exe.ancestors().nth(3)?;
    if app.extension()? != "app" {
        return None;
    }
    let app = escape_xml(app.to_str()?);
    Some(LoginEntry::File {
        path: home.join(format!("Library/LaunchAgents/{NAME}.plist")),
        text: format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>{NAME}</string>
<key>ProgramArguments</key><array><string>/usr/bin/open</string><string>{app}</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>
"#
        ),
    })
}

#[cfg_attr(windows, allow(dead_code))]
fn linux_entry(home: &Path, exe: &Path) -> LoginEntry {
    // The desktop entry format: quote the program, and escape what is special inside quotes.
    let exe = exe
        .display()
        .to_string()
        .replace('\\', "\\\\\\\\")
        .replace('"', "\\\\\"")
        .replace('$', "\\\\$")
        .replace('`', "\\\\`")
        .replace('%', "%%");
    LoginEntry::File {
        path: home.join(format!(".config/autostart/{NAME}.desktop")),
        text: format!("[Desktop Entry]\nType=Application\nName=CAD Lifeboat\nExec=\"{exe}\"\n"),
    }
}

/// Keeps the computer from going to sleep by itself. The screen may still turn off and lock, and
/// closing the lid still puts it to sleep.
pub struct Awake(Option<Child>);

impl Awake {
    pub fn new() -> Self {
        #[cfg(windows)]
        // SAFETY: a plain call without pointers. The state belongs to this thread and ends with it.
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
        }
        let mut command = if cfg!(target_os = "macos") {
            // Ends with this app, whatever happens to it.
            let mut command = Command::new("/usr/bin/caffeinate");
            command.args(["-i", "-w", &std::process::id().to_string()]);
            command
        } else if cfg!(target_os = "linux") {
            let mut command = Command::new("systemd-inhibit");
            command.args([
                "--what=idle:sleep",
                "--who=CAD Lifeboat",
                "--why=An export is running",
            ]);
            command.args(["tail", "-f", "/dev/null", "--pid"]);
            command.arg(std::process::id().to_string());
            command
        } else {
            return Self(None);
        };
        Self(
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok(),
        )
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        #[cfg(windows)]
        // SAFETY: as above.
        unsafe {
            SetThreadExecutionState(ES_CONTINUOUS);
        }
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(windows)]
const ES_CONTINUOUS: u32 = 0x8000_0000;
#[cfg(windows)]
const ES_SYSTEM_REQUIRED: u32 = 1;
#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn SetThreadExecutionState(flags: u32) -> u32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_that_goes_on_still_misses_its_disk() {
        let dir = std::env::temp_dir().join(format!("lifeboat-early-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let request = json!({"links": ["a"], "outputDir": dir.join("disk")});
        replace(&dir, request.clone());
        // Nothing was saved yet, so an empty folder is right.
        assert_eq!(to_go_on(&dir, "progress"), Some(request.clone()));
        begun(&dir);
        replace(&dir, request);
        assert_eq!(to_go_on(&dir, "progress").unwrap()["away"], true);
        // Another folder starts without that mark.
        replace(
            &dir,
            json!({"links": ["b"], "outputDir": dir.join("other")}),
        );
        assert!(to_go_on(&dir, "progress").unwrap().get("away").is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unfinished_export_is_remembered_with_later_choices() {
        let dir = std::env::temp_dir().join(format!("lifeboat-unfinished-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(unfinished(&dir).is_none());
        change(&dir, "paused", true);
        assert!(unfinished(&dir).is_none(), "a choice alone is no export");
        write(
            &dir,
            &json!({"links": ["a"], "outputDir": "/exports", "slow": false, "paused": false}),
        );
        change(&dir, "paused", true);
        change(&dir, "slow", true);
        let value = unfinished(&dir).unwrap();
        assert_eq!(
            (&value["paused"], &value["slow"]),
            (&json!(true), &json!(true))
        );
        assert_eq!(value["links"], json!(["a"]));
        assert_eq!(output_dir(&dir), Some(PathBuf::from("/exports")));
        std::fs::write(dir.join(FILE), "{\"links\":").unwrap();
        assert!(unfinished(&dir).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_export_does_not_go_on_in_an_empty_place_where_its_disk_belongs() {
        let dir = std::env::temp_dir().join(format!("lifeboat-away-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("disk");
        std::fs::create_dir_all(&folder).unwrap();
        assert!(to_go_on(&dir, "progress").is_none());
        write(&dir, &json!({"links": ["a"], "outputDir": folder}));
        // Nothing was saved yet, so an empty folder is right.
        let expected = json!({"links": ["a"], "outputDir": folder});
        assert_eq!(to_go_on(&dir, "progress"), Some(expected.clone()));
        begun(&dir);
        let away = to_go_on(&dir, "progress").unwrap();
        assert_eq!(away["away"], json!(true));
        assert!(away.get("begun").is_none());
        // A folder that does not answer is waited for in the same way.
        assert_eq!(super::away(&dir), Some(away));
        std::fs::write(folder.join("progress"), "[]").unwrap();
        assert_eq!(to_go_on(&dir, "progress"), Some(expected));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_export_of_all_documents_is_remembered_with_every_choice() {
        let dir = std::env::temp_dir().join(format!("lifeboat-all-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let request = Request {
            documents: Vec::new(),
            output_dir: PathBuf::from("/exports/chosen"),
            step: false,
            drawings: false,
            drawing_dwg: false,
            drawing_dxf: false,
            configurations: false,
            shape_parasolid: false,
            slow: true,
            wait_for_allowance: true,
            all_documents: true,
            all_workspaces: true,
            skip_documents: vec!["0123456789abcdef01234567".into()],
            newest_first: true,
            folders: Some(false),
            company_documents: false,
            linked_documents: true,
            address: None,
            versions: Some("3".into()),
        };
        write(&dir, &record(&request));
        assert_eq!(
            unfinished(&dir).unwrap(),
            json!({"links": [], "outputDir": "/exports/chosen", "step": false,
                "drawings": false, "slow": true, "waitForAllowance": true,
                "allDocuments": true, "allWorkspaces": true,
                "skipDocuments": ["0123456789abcdef01234567"], "newestFirst": true,
                "folders": false, "linkedDocuments": true, "versions": "3", "paused": false})
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn any_backup_keeps_the_app_opening_at_login() {
        let dir = std::env::temp_dir().join(format!("lifeboat-needed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!needed(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        let folder = std::env::temp_dir();
        let onshape = json!({"version": 1, "every": "week", "output_dir": folder, "step": true,
            "drawings": true, "slow": false, "wait_for_allowance": true, "all_workspaces": false,
            "next": 1, "last": null});
        let fusion = json!({"version": 1, "every": "week", "output_dir": folder, "next": 1});
        for (file, value) in [(schedule::FILE, onshape), (fusion_backup::FILE, fusion)] {
            std::fs::write(dir.join(file), value.to_string()).unwrap();
            assert!(needed(&dir), "{file}");
            std::fs::remove_file(dir.join(file)).unwrap();
            assert!(!needed(&dir), "{file}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_app_opens_at_login_from_where_it_is_installed() {
        let home = Path::new("/home/x");
        let exe = Path::new("/Applications/CAD & Lifeboat.app/Contents/MacOS/lifeboat");
        let Some(LoginEntry::File { path, text }) = mac_entry(home, exe) else {
            panic!("no entry");
        };
        assert!(path.ends_with(format!("Library/LaunchAgents/{NAME}.plist")));
        assert!(text.contains("<string>/Applications/CAD &amp; Lifeboat.app</string>"));
        assert!(mac_entry(home, Path::new("/usr/local/bin/lifeboat")).is_none());

        let LoginEntry::File { path, text } = linux_entry(home, Path::new("/opt/100% my/app"))
        else {
            panic!("no entry");
        };
        assert!(path.ends_with(format!(".config/autostart/{NAME}.desktop")));
        assert!(text.contains("Exec=\"/opt/100%% my/app\"\n"));
    }
}
