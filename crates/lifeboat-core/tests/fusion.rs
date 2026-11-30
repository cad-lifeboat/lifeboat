//! The Fusion add-in installer against a fake release feed and a temporary AddIns folder.

use lifeboat_core::fusion::*;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, SystemTime};

struct FakeHttp {
    pages: HashMap<String, Result<Vec<u8>, String>>,
    asked: RefCell<Vec<String>>,
}

impl FakeHttp {
    fn new() -> FakeHttp {
        FakeHttp { pages: HashMap::new(), asked: RefCell::new(Vec::new()) }
    }
    fn page(mut self, url: &str, body: impl Into<Vec<u8>>) -> FakeHttp {
        self.pages.insert(url.into(), Ok(body.into()));
        self
    }
}

impl Http for FakeHttp {
    fn get(&self, url: &str, limit: usize, progress: &mut dyn FnMut(u64, Option<u64>)) -> Result<Vec<u8>, String> {
        self.asked.borrow_mut().push(url.into());
        let body = self.pages.get(url).cloned().unwrap_or_else(|| Err("no connection".into()))?;
        if body.len() > limit {
            return Err("too large".into());
        }
        progress(body.len() as u64, Some(body.len() as u64));
        Ok(body)
    }
}

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn addin_zip(version: &str) -> Vec<u8> {
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buffer);
        let options = zip::write::SimpleFileOptions::default();
        let top = format!("FusionBulkExport-{version}");
        zip.start_file(format!("{top}/README.txt"), options).unwrap();
        zip.write_all(b"readme").unwrap();
        zip.start_file(format!("{top}/FusionBulkExport/FusionBulkExport.manifest"), options).unwrap();
        write!(zip, "{{\"type\": \"addin\", \"version\": \"{version}\"}}").unwrap();
        zip.start_file(format!("{top}/FusionBulkExport/FusionBulkExport.py"), options).unwrap();
        zip.write_all(b"# add-in").unwrap();
        zip.start_file(format!("{top}/FusionBulkExport/fusion_bulk_export/core.py"), options).unwrap();
        zip.write_all(b"# core").unwrap();
        zip.start_file(format!("{top}/FusionBulkExport/install-stamp.json"), options).unwrap();
        write!(zip, "{{\"version\": \"{version}\", \"sha256\": \"x\"}}").unwrap();
        zip.finish().unwrap();
    }
    buffer.into_inner()
}

fn zip_url(version: &str) -> String {
    format!("{DOWNLOAD_PREFIX}v{version}/FusionBulkExport-{version}.zip")
}

fn info(version: &str, protocol: u32, zip: &[u8]) -> String {
    serde_json::json!({"version": version, "zip_url": zip_url(version), "sha256": sha(zip), "protocol": protocol})
        .to_string()
}

fn info_url(version: &str) -> String {
    format!("{DOWNLOAD_PREFIX}v{version}/{RELEASE_INFO_NAME}")
}

fn api_list(versions: &[(&str, bool, bool)]) -> String {
    let releases: Vec<_> = versions
        .iter()
        .map(|(v, draft, pre)| {
            serde_json::json!({"tag_name": format!("v{v}"), "draft": draft, "prerelease": pre,
            "assets": [{"name": RELEASE_INFO_NAME, "browser_download_url": info_url(v)}]})
        })
        .collect();
    serde_json::to_string(&releases).unwrap()
}

struct Dirs {
    _temp: tempfile::TempDir,
    addins: std::path::PathBuf,
    home: std::path::PathBuf,
    previous: std::path::PathBuf,
}

fn dirs() -> Dirs {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().to_path_buf();
    Dirs { addins: root.join("AddIns"), home: root.join("home"), previous: root.join("previous"), _temp: temp }
}

impl Dirs {
    fn target(&self) -> Target<'_> {
        Target { addins: &self.addins, home: &self.home, previous_dir: &self.previous }
    }
    fn put_installed(&self, version: &str) {
        let dir = self.addins.join(ADDIN_NAME);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("FusionBulkExport.manifest"), format!("{{\"version\": \"{version}\"}}")).unwrap();
        fs::write(dir.join("errors.log"), "old run").unwrap();
    }
    fn agent_file(&self, busy: Option<&str>, updated: &str, pid: u32) {
        let dir = self.home.join(".cad-export").join("agents");
        fs::create_dir_all(&dir).unwrap();
        let value = serde_json::json!({"protocol": 1, "version": "0.4.2", "pid": pid, "updated": updated, "busy": busy});
        fs::write(dir.join("fusion-bulk-export.json"), value.to_string()).unwrap();
    }
}

fn now_iso() -> String {
    // Seconds since the epoch -> a UTC ISO time string, through the library's own parser's inverse.
    let secs = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() as i64;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    // civil_from_days
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000000+00:00", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn no_progress() -> impl FnMut(&str, u64, Option<u64>) {
    |_, _, _| {}
}

// --- choosing a release -----------------------------------------------------------------------

#[test]
fn a_newer_compatible_release_is_offered() {
    let zip = addin_zip("0.5.0");
    let http = FakeHttp::new().page(LATEST_RELEASE_INFO_URL, info("0.5.0", 1, &zip));
    let offer = choose_offer(&http);
    assert_eq!(offer.version, "0.5.0");
    assert_eq!(offer.source, Source::Latest);
    assert_eq!(offer.zip_url.as_deref(), Some(zip_url("0.5.0").as_str()));
    assert!(offer.note.is_none());
}

#[test]
fn an_unknown_protocol_falls_back_to_the_newest_older_compatible_release() {
    let new = addin_zip("0.6.0");
    let old = addin_zip("0.5.1");
    let http = FakeHttp::new()
        .page(LATEST_RELEASE_INFO_URL, info("0.6.0", 2, &new))
        .page(RELEASES_API_URL, api_list(&[("0.7.0", true, false), ("0.6.1", false, true), ("0.6.0", false, false), ("0.5.1", false, false), ("0.5.0", false, false)]))
        .page(&info_url("0.6.0"), info("0.6.0", 2, &new))
        .page(&info_url("0.5.1"), info("0.5.1", 1, &old));
    let offer = choose_offer(&http);
    assert_eq!(offer.version, "0.5.1");
    assert_eq!(offer.source, Source::Older);
    assert!(offer.note.unwrap().contains("0.6.0"));
    // Drafts and pre-releases were never read.
    let asked = http.asked.borrow();
    assert!(!asked.iter().any(|u| u.contains("0.7.0") || u.contains("0.6.1")));
}

#[test]
fn github_down_means_the_built_in_copy() {
    let offer = choose_offer(&FakeHttp::new());
    assert_eq!(offer.source, Source::BuiltIn);
    assert_eq!(offer.version, BUILTIN_VERSION);
    assert!(offer.zip_url.is_none());
    assert!(offer.note.is_some());
}

#[test]
fn no_compatible_release_means_the_built_in_copy() {
    let new = addin_zip("0.6.0");
    let http = FakeHttp::new()
        .page(LATEST_RELEASE_INFO_URL, info("0.6.0", 2, &new))
        .page(RELEASES_API_URL, api_list(&[("0.6.0", false, false)]))
        .page(&info_url("0.6.0"), info("0.6.0", 2, &new));
    assert_eq!(choose_offer(&http).source, Source::BuiltIn);
}

#[test]
fn a_release_older_than_the_built_in_copy_is_not_offered() {
    let zip = addin_zip("0.4.1");
    let http = FakeHttp::new().page(LATEST_RELEASE_INFO_URL, info("0.4.1", 1, &zip));
    assert_eq!(choose_offer(&http).source, Source::BuiltIn);
}

#[test]
fn a_download_from_elsewhere_is_never_offered() {
    let zip = addin_zip("0.5.0");
    let body = serde_json::json!({"version": "0.5.0", "zip_url": "https://example.com/x.zip", "sha256": sha(&zip), "protocol": 1});
    let http = FakeHttp::new().page(LATEST_RELEASE_INFO_URL, body.to_string());
    assert_eq!(choose_offer(&http).source, Source::BuiltIn);
}

#[test]
fn the_built_in_zip_matches_its_published_checksum_and_version() {
    assert_eq!(sha(BUILTIN_ZIP), BUILTIN_SHA256);
    let d = dirs();
    let done = install_offer(&FakeHttp::new(), &Offer::built_in(None), &d.target(), &mut no_progress()).unwrap();
    assert_eq!(done.version, BUILTIN_VERSION);
    assert_eq!(installed(&d.addins).unwrap().version.as_deref(), Some(BUILTIN_VERSION));
}

// --- installing -------------------------------------------------------------------------------

#[test]
fn installs_into_an_empty_addins_folder() {
    let d = dirs();
    let zip = addin_zip("0.5.0");
    let http = FakeHttp::new().page(&zip_url("0.5.0"), zip.clone()).page(LATEST_RELEASE_INFO_URL, info("0.5.0", 1, &zip));
    let offer = choose_offer(&http);
    let mut phases = Vec::new();
    let done = install_offer(&http, &offer, &d.target(), &mut |phase, _, _| phases.push(phase.to_owned())).unwrap();
    assert_eq!(done.previous, None);
    assert!(!done.restart_fusion);
    let dir = d.addins.join(ADDIN_NAME);
    assert!(dir.join("FusionBulkExport.py").is_file());
    assert!(dir.join("fusion_bulk_export").join("core.py").is_file());
    assert!(!dir.join("README.txt").exists(), "only the add-in folder is installed");
    assert!(!d.addins.join(".FusionBulkExport-installing").exists());
    assert!(phases.contains(&"download".to_owned()) && phases.contains(&"install".to_owned()));
}

#[test]
fn an_update_moves_the_old_folder_out_of_addins_and_keeps_it() {
    let d = dirs();
    d.put_installed("0.4.2");
    let zip = addin_zip("0.5.0");
    let done = install_zip(&zip, &sha(&zip), "0.5.0", &d.target(), &mut no_progress()).unwrap();
    let previous = done.previous.unwrap();
    assert!(previous.starts_with(&d.previous));
    assert_eq!(fs::read_to_string(previous.join("errors.log")).unwrap(), "old run");
    assert_eq!(installed(&d.addins).unwrap().version.as_deref(), Some("0.5.0"));
    // Only one add-in folder is left in AddIns for Fusion to list.
    let names: Vec<_> = fs::read_dir(&d.addins).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(names, vec![std::ffi::OsString::from(ADDIN_NAME)]);
}

#[test]
fn a_bad_checksum_is_refused_and_nothing_is_written() {
    let d = dirs();
    d.put_installed("0.4.2");
    let zip = addin_zip("0.5.0");
    let error = install_zip(&zip, &"0".repeat(64), "0.5.0", &d.target(), &mut no_progress()).unwrap_err();
    assert!(matches!(&error, InstallError::Refused(t) if t.contains("checksum")), "{error}");
    assert_eq!(installed(&d.addins).unwrap().version.as_deref(), Some("0.4.2"));
    assert!(!d.previous.exists());
}

#[test]
fn a_zip_with_another_version_inside_is_refused() {
    let d = dirs();
    let zip = addin_zip("0.4.9");
    let error = install_zip(&zip, &sha(&zip), "0.5.0", &d.target(), &mut no_progress()).unwrap_err();
    assert!(matches!(error, InstallError::Refused(_)));
    assert!(installed(&d.addins).is_none());
}

#[test]
fn a_newer_installed_add_in_is_never_downgraded() {
    let d = dirs();
    d.put_installed("0.9.0");
    let zip = addin_zip("0.5.0");
    let error = install_zip(&zip, &sha(&zip), "0.5.0", &d.target(), &mut no_progress()).unwrap_err();
    assert!(matches!(&error, InstallError::Refused(t) if t.contains("newer")), "{error}");
    assert_eq!(installed(&d.addins).unwrap().version.as_deref(), Some("0.9.0"));
    assert_eq!(plan(installed(&d.addins).as_ref(), "0.5.0"), Plan::InstalledIsNewer { installed: "0.9.0".into() });
}

#[test]
fn nothing_is_replaced_while_fusion_exports() {
    let d = dirs();
    d.put_installed("0.4.2");
    d.agent_file(Some("button"), &now_iso(), std::process::id());
    let zip = addin_zip("0.5.0");
    let error = install_zip(&zip, &sha(&zip), "0.5.0", &d.target(), &mut no_progress()).unwrap_err();
    assert!(matches!(&error, InstallError::Refused(t) if t.contains("exporting")), "{error}");
    assert_eq!(installed(&d.addins).unwrap().version.as_deref(), Some("0.4.2"));
}

#[test]
fn installing_while_fusion_runs_idle_asks_for_a_restart() {
    let d = dirs();
    d.put_installed("0.4.2");
    d.agent_file(None, &now_iso(), std::process::id());
    let zip = addin_zip("0.5.0");
    let done = install_zip(&zip, &sha(&zip), "0.5.0", &d.target(), &mut no_progress()).unwrap();
    assert!(done.restart_fusion);
}

#[cfg(unix)]
#[test]
fn a_developer_link_is_left_alone() {
    let d = dirs();
    let checkout = d.home.join("checkout");
    fs::create_dir_all(&checkout).unwrap();
    fs::write(checkout.join("FusionBulkExport.manifest"), "{\"version\": \"0.1.0\"}").unwrap();
    fs::create_dir_all(&d.addins).unwrap();
    std::os::unix::fs::symlink(&checkout, d.addins.join(ADDIN_NAME)).unwrap();
    let zip = addin_zip("0.5.0");
    assert!(install_zip(&zip, &sha(&zip), "0.5.0", &d.target(), &mut no_progress()).is_err());
    assert!(checkout.join("FusionBulkExport.manifest").is_file());
}

#[test]
fn old_copies_are_pruned_to_the_newest_three() {
    let d = dirs();
    for (i, version) in ["0.4.0", "0.4.1", "0.4.2", "0.4.3", "0.5.0"].iter().enumerate() {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
        let zip = addin_zip(version);
        install_zip(&zip, &sha(&zip), version, &d.target(), &mut no_progress()).unwrap();
    }
    assert_eq!(fs::read_dir(&d.previous).unwrap().count(), 3);
}

// --- the agent file ---------------------------------------------------------------------------

#[test]
fn agent_file_rules() {
    let d = dirs();
    let never = |_: u32| false;
    let always = |_: u32| true;
    assert_eq!(agent_at(&d.home, SystemTime::now(), &never), Agent::NotRunning);
    d.agent_file(Some("job"), &now_iso(), 1);
    assert!(agent_at(&d.home, SystemTime::now(), &never).is_busy(), "fresh heartbeat: running");
    let later = SystemTime::now() + Duration::from_secs(600);
    assert!(agent_at(&d.home, later, &always).is_busy(), "stale heartbeat, Fusion alive: still busy");
    assert_eq!(agent_at(&d.home, later, &never), Agent::NotRunning, "stale heartbeat, Fusion gone");
}

#[test]
fn parses_the_add_ins_timestamps() {
    let t = parse_utc("1970-01-02T00:00:01.500000+00:00").unwrap();
    assert_eq!(t.duration_since(SystemTime::UNIX_EPOCH).unwrap(), Duration::from_millis(86_401_500));
    assert!(parse_utc("2026-11-23T09:30:11Z").is_some());
    assert!(parse_utc("2026-11-23T09:30:11+02:00").is_none());
    assert!(parse_utc("yesterday").is_none());
}

#[test]
fn addins_folder_per_system() {
    let env = |name: &str| match name {
        "APPDATA" => Some(Path::new("C:/Users/x/AppData/Roaming").to_path_buf()),
        "HOME" => Some(Path::new("/Users/x").to_path_buf()),
        _ => None,
    };
    assert!(addins_dir_for("windows", &env).unwrap().ends_with("Autodesk/Autodesk Fusion 360/API/AddIns"));
    assert!(addins_dir_for("macos", &env).unwrap().starts_with("/Users/x/Library/Application Support"));
    assert_eq!(addins_dir_for("linux", &env), None);
}
