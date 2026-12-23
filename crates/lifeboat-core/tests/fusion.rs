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
        FakeHttp {
            pages: HashMap::new(),
            asked: RefCell::new(Vec::new()),
        }
    }
    fn page(mut self, url: &str, body: impl Into<Vec<u8>>) -> FakeHttp {
        self.pages.insert(url.into(), Ok(body.into()));
        self
    }
}

impl Http for FakeHttp {
    fn get(
        &self,
        url: &str,
        limit: usize,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Vec<u8>, String> {
        self.asked.borrow_mut().push(url.into());
        let body = self
            .pages
            .get(url)
            .cloned()
            .unwrap_or_else(|| Err("no connection".into()))?;
        if body.len() > limit {
            return Err("too large".into());
        }
        progress(body.len() as u64, Some(body.len() as u64));
        Ok(body)
    }
}

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn addin_zip(version: &str) -> Vec<u8> {
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buffer);
        let options = zip::write::SimpleFileOptions::default();
        let top = format!("FusionBulkExport-{version}");
        zip.start_file(format!("{top}/README.txt"), options)
            .unwrap();
        zip.write_all(b"readme").unwrap();
        zip.start_file(
            format!("{top}/FusionBulkExport/FusionBulkExport.manifest"),
            options,
        )
        .unwrap();
        write!(zip, "{{\"type\": \"addin\", \"version\": \"{version}\"}}").unwrap();
        zip.start_file(
            format!("{top}/FusionBulkExport/FusionBulkExport.py"),
            options,
        )
        .unwrap();
        zip.write_all(b"# add-in").unwrap();
        zip.start_file(
            format!("{top}/FusionBulkExport/fusion_bulk_export/core.py"),
            options,
        )
        .unwrap();
        zip.write_all(b"# core").unwrap();
        zip.start_file(
            format!("{top}/FusionBulkExport/install-stamp.json"),
            options,
        )
        .unwrap();
        write!(zip, "{{\"version\": \"{version}\", \"sha256\": \"x\"}}").unwrap();
        for required in [
            "fusion_bulk_export/__init__.py",
            "fusion_bulk_export/autorun.py",
            "fusion_bulk_export/checks.py",
            "fusion_bulk_export/command.py",
            "fusion_bulk_export/errors.py",
            "fusion_bulk_export/f3z.py",
            "fusion_bulk_export/fusion.py",
            "fusion_bulk_export/jobs.py",
            "fusion_bulk_export/journal.py",
            "fusion_bulk_export/lock.py",
            "fusion_bulk_export/memory.py",
            "fusion_bulk_export/names.py",
            "fusion_bulk_export/picker.py",
            "fusion_bulk_export/power.py",
            "fusion_bulk_export/report.py",
            "fusion_bulk_export/results.py",
            "fusion_bulk_export/settings.py",
            "fusion_bulk_export/staging.py",
            "fusion_bulk_export/toollibs.py",
            "fusion_bulk_export/upaxis.py",
            "fusion_bulk_export/words.py",
            "resources/16x16.png",
            "resources/16x16@2x.png",
            "resources/32x32.png",
            "resources/32x32@2x.png",
            "resources/64x64.png",
            "resources/64x64@2x.png",
            "ui/summary.html",
            "ui/summary.js",
            "ui/tree.html",
            "ui/tree.js",
        ] {
            zip.start_file(format!("{top}/FusionBulkExport/{required}"), options)
                .unwrap();
            zip.write_all(b"fixture").unwrap();
        }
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
    Dirs {
        addins: root.join("AddIns"),
        home: root.join("home"),
        previous: root.join("previous"),
        _temp: temp,
    }
}

impl Dirs {
    fn target(&self) -> Target<'_> {
        Target {
            addins: &self.addins,
            home: &self.home,
            previous_dir: &self.previous,
        }
    }
    fn put_installed(&self, version: &str) {
        let dir = self.addins.join(ADDIN_NAME);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("FusionBulkExport.manifest"),
            format!("{{\"version\": \"{version}\"}}"),
        )
        .unwrap();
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
    let secs = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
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
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000000+00:00",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn no_progress() -> impl FnMut(&str, u64, Option<u64>) {
    |_, _, _| {}
}

// --- choosing a release -----------------------------------------------------------------------

#[test]
fn a_newer_compatible_release_is_offered() {
    let zip = addin_zip("9.5.0");
    let http = FakeHttp::new().page(LATEST_RELEASE_INFO_URL, info("9.5.0", 1, &zip));
    let offer = choose_offer(&http);
    assert_eq!(offer.version, "9.5.0");
    assert_eq!(offer.source, Source::Latest);
    assert_eq!(offer.zip_url.as_deref(), Some(zip_url("9.5.0").as_str()));
    assert!(offer.note.is_none());
}

#[test]
fn an_unknown_protocol_falls_back_to_the_newest_older_compatible_release() {
    let new = addin_zip("9.6.0");
    let old = addin_zip("9.5.1");
    let http = FakeHttp::new()
        .page(LATEST_RELEASE_INFO_URL, info("9.6.0", 2, &new))
        .page(
            RELEASES_API_URL,
            api_list(&[
                ("9.7.0", true, false),
                ("9.6.1", false, true),
                ("9.6.0", false, false),
                ("9.5.1", false, false),
                ("9.5.0", false, false),
            ]),
        )
        .page(&info_url("9.6.0"), info("9.6.0", 2, &new))
        .page(&info_url("9.5.1"), info("9.5.1", 1, &old));
    let offer = choose_offer(&http);
    assert_eq!(offer.version, "9.5.1");
    assert_eq!(offer.source, Source::Older);
    assert!(offer.note.unwrap().contains("9.6.0"));
    // Drafts and pre-releases were never read.
    let asked = http.asked.borrow();
    assert!(!asked
        .iter()
        .any(|u| u.contains("9.7.0") || u.contains("9.6.1")));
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
fn offline_fallback_uses_plain_words() {
    for error in [
        "no connection",
        "no connection (Connection Failed)",
        "the GitHub download timed out",
    ] {
        let mut http = FakeHttp::new();
        http.pages
            .insert(LATEST_RELEASE_INFO_URL.into(), Err(error.into()));
        let offer = choose_offer(&http);
        assert_eq!(offer.source, Source::BuiltIn);
        assert_eq!(
            offer.note.as_deref(),
            Some("GitHub could not be reached, so CAD Lifeboat offers the copy built into it.")
        );
    }
}

#[test]
fn offline_release_list_uses_plain_words() {
    let zip = addin_zip("9.6.0");
    let mut http = FakeHttp::new().page(LATEST_RELEASE_INFO_URL, info("9.6.0", 2, &zip));
    http.pages.insert(
        RELEASES_API_URL.into(),
        Err("no connection (Connection Failed)".into()),
    );
    let offer = choose_offer(&http);
    assert_eq!(offer.source, Source::BuiltIn);
    let note = offer.note.unwrap();
    assert!(note
        .contains("GitHub could not be reached, so CAD Lifeboat offers the copy built into it."));
    assert!(!note.contains("Connection Failed"));
    assert!(note.contains("9.6.0"));
}

#[test]
fn no_compatible_release_means_the_built_in_copy() {
    let new = addin_zip("9.6.0");
    let http = FakeHttp::new()
        .page(LATEST_RELEASE_INFO_URL, info("9.6.0", 2, &new))
        .page(RELEASES_API_URL, api_list(&[("9.6.0", false, false)]))
        .page(&info_url("9.6.0"), info("9.6.0", 2, &new));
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
    let zip = addin_zip("9.5.0");
    let body = serde_json::json!({"version": "9.5.0", "zip_url": "https://example.com/x.zip", "sha256": sha(&zip), "protocol": 1});
    let http = FakeHttp::new().page(LATEST_RELEASE_INFO_URL, body.to_string());
    assert_eq!(choose_offer(&http).source, Source::BuiltIn);
}

#[test]
fn the_built_in_zip_matches_its_published_checksum_and_version() {
    assert_eq!(sha(BUILTIN_ZIP), BUILTIN_SHA256);
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(BUILTIN_ZIP)).unwrap();
    let manifest_name = archive
        .file_names()
        .filter_map(Result::ok)
        .find(|name| name.ends_with("/FusionBulkExport/FusionBulkExport.manifest"))
        .expect("built-in add-in manifest")
        .into_owned();
    let manifest: serde_json::Value =
        serde_json::from_reader(archive.by_name(&manifest_name).unwrap()).unwrap();
    assert_eq!(manifest["version"].as_str(), Some(BUILTIN_VERSION));
    let d = dirs();
    let done = install_offer(
        &FakeHttp::new(),
        &Offer::built_in(None),
        &d.target(),
        &mut no_progress(),
    )
    .unwrap();
    assert_eq!(done.version, BUILTIN_VERSION);
    assert_eq!(
        installed(&d.addins).unwrap().version.as_deref(),
        Some(BUILTIN_VERSION)
    );
}

// --- installing -------------------------------------------------------------------------------

#[test]
fn installs_into_an_empty_addins_folder() {
    let d = dirs();
    let zip = addin_zip("9.5.0");
    let http = FakeHttp::new()
        .page(&zip_url("9.5.0"), zip.clone())
        .page(LATEST_RELEASE_INFO_URL, info("9.5.0", 1, &zip));
    let offer = choose_offer(&http);
    let mut phases = Vec::new();
    let done = install_offer(&http, &offer, &d.target(), &mut |phase, _, _| {
        phases.push(phase.to_owned())
    })
    .unwrap();
    assert_eq!(done.previous, None);
    assert!(!done.restart_fusion);
    let dir = d.addins.join(ADDIN_NAME);
    assert!(dir.join("FusionBulkExport.py").is_file());
    assert!(dir.join("fusion_bulk_export").join("core.py").is_file());
    assert!(
        !dir.join("README.txt").exists(),
        "only the add-in folder is installed"
    );
    assert!(!d.addins.join(".FusionBulkExport-installing").exists());
    assert!(phases.contains(&"download".to_owned()) && phases.contains(&"install".to_owned()));
}

#[test]
fn an_update_moves_the_old_folder_out_of_addins_and_keeps_it() {
    let d = dirs();
    d.put_installed("0.4.2");
    let zip = addin_zip("9.5.0");
    let done = install_zip(&zip, &sha(&zip), "9.5.0", &d.target(), &mut no_progress()).unwrap();
    let previous = done.previous.unwrap();
    assert!(previous.starts_with(&d.previous));
    assert_eq!(
        fs::read_to_string(previous.join("errors.log")).unwrap(),
        "old run"
    );
    assert_eq!(
        installed(&d.addins).unwrap().version.as_deref(),
        Some("9.5.0")
    );
    // Only one add-in folder is left in AddIns for Fusion to list.
    let names: Vec<_> = fs::read_dir(&d.addins)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(names, vec![std::ffi::OsString::from(ADDIN_NAME)]);
}

#[test]
fn a_bad_checksum_is_refused_and_nothing_is_written() {
    let d = dirs();
    d.put_installed("0.4.2");
    let zip = addin_zip("9.5.0");
    let error = install_zip(
        &zip,
        &"0".repeat(64),
        "9.5.0",
        &d.target(),
        &mut no_progress(),
    )
    .unwrap_err();
    assert!(
        matches!(&error, InstallError::Refused(t) if t.contains("checksum")),
        "{error}"
    );
    assert_eq!(
        installed(&d.addins).unwrap().version.as_deref(),
        Some("0.4.2")
    );
    assert!(!d.previous.exists());
}

#[test]
fn a_zip_with_another_version_inside_is_refused() {
    let d = dirs();
    let zip = addin_zip("0.4.9");
    let error =
        install_zip(&zip, &sha(&zip), "9.5.0", &d.target(), &mut no_progress()).unwrap_err();
    assert!(matches!(error, InstallError::Refused(_)));
    assert!(installed(&d.addins).is_none());
}

#[test]
fn a_newer_installed_add_in_is_never_downgraded() {
    let d = dirs();
    d.put_installed("99.0.0");
    let zip = addin_zip("9.5.0");
    let error =
        install_zip(&zip, &sha(&zip), "9.5.0", &d.target(), &mut no_progress()).unwrap_err();
    assert!(
        matches!(&error, InstallError::Refused(t) if t.contains("newer")),
        "{error}"
    );
    assert_eq!(
        installed(&d.addins).unwrap().version.as_deref(),
        Some("99.0.0")
    );
    assert_eq!(
        plan(installed(&d.addins).as_ref(), "9.5.0"),
        Plan::InstalledIsNewer {
            installed: "99.0.0".into()
        }
    );
}

#[test]
fn nothing_is_replaced_while_fusion_exports() {
    let d = dirs();
    d.put_installed("0.4.2");
    d.agent_file(Some("button"), &now_iso(), std::process::id());
    let zip = addin_zip("9.5.0");
    let error =
        install_zip(&zip, &sha(&zip), "9.5.0", &d.target(), &mut no_progress()).unwrap_err();
    assert!(
        matches!(&error, InstallError::Refused(t) if t.contains("exporting")),
        "{error}"
    );
    assert_eq!(
        installed(&d.addins).unwrap().version.as_deref(),
        Some("0.4.2")
    );
}

#[test]
fn installing_while_fusion_runs_idle_asks_for_a_restart() {
    let d = dirs();
    d.put_installed("0.4.2");
    d.agent_file(None, &now_iso(), std::process::id());
    let zip = addin_zip("9.5.0");
    let done = install_zip(&zip, &sha(&zip), "9.5.0", &d.target(), &mut no_progress()).unwrap();
    assert!(done.restart_fusion);
}

#[cfg(unix)]
#[test]
fn a_developer_link_is_left_alone() {
    let d = dirs();
    let checkout = d.home.join("checkout");
    fs::create_dir_all(&checkout).unwrap();
    fs::write(
        checkout.join("FusionBulkExport.manifest"),
        "{\"version\": \"0.1.0\"}",
    )
    .unwrap();
    fs::create_dir_all(&d.addins).unwrap();
    std::os::unix::fs::symlink(&checkout, d.addins.join(ADDIN_NAME)).unwrap();
    let zip = addin_zip("9.5.0");
    assert!(install_zip(&zip, &sha(&zip), "9.5.0", &d.target(), &mut no_progress()).is_err());
    assert!(checkout.join("FusionBulkExport.manifest").is_file());
}

#[test]
fn old_copies_are_pruned_to_the_newest_three() {
    let d = dirs();
    for (i, version) in ["0.4.0", "0.4.1", "0.4.2", "0.4.3", "9.5.0"]
        .iter()
        .enumerate()
    {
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
    assert_eq!(
        agent_at(&d.home, SystemTime::now(), &never),
        Agent::NotRunning
    );
    d.agent_file(Some("job"), &now_iso(), 1);
    assert!(
        agent_at(&d.home, SystemTime::now(), &never).is_busy(),
        "fresh heartbeat: running"
    );
    let later = SystemTime::now() + Duration::from_secs(600);
    assert!(
        agent_at(&d.home, later, &always).is_busy(),
        "stale heartbeat, Fusion alive: still busy"
    );
    assert_eq!(
        agent_at(&d.home, later, &never),
        Agent::NotRunning,
        "stale heartbeat, Fusion gone"
    );
}

#[test]
fn agent_reports_optional_fusion_call() {
    let d = dirs();
    d.agent_file(Some("job"), &now_iso(), 1);
    let path = d.home.join(".cad-export/agents/fusion-bulk-export.json");
    let mut value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let old = serde_json::to_value(agent_at(&d.home, SystemTime::now(), &|_| true)).unwrap();
    assert!(old.get("fusion_call").is_none());
    for kind in ["open", "export", "close", "listing", "references"] {
        value["fusion_call"] = serde_json::json!({"kind": kind, "seconds": 961});
        fs::write(&path, value.to_string()).unwrap();
        let agent = agent_at(&d.home, SystemTime::now(), &|_| true);
        assert!(
            matches!(&agent, Agent::Running { fusion_call: Some(call), .. }
            if call.kind == kind && call.seconds == 961.0)
        );
        assert_eq!(
            serde_json::to_value(agent).unwrap()["fusion_call"],
            serde_json::json!({"kind": kind, "seconds": 961.0})
        );
    }
    for call in [
        serde_json::Value::Null,
        serde_json::json!({"kind": "unknown", "seconds": 900}),
        serde_json::json!({"kind": "open", "seconds": -1}),
        serde_json::json!({"kind": "open", "seconds": "900"}),
    ] {
        value["fusion_call"] = call;
        fs::write(&path, value.to_string()).unwrap();
        assert!(matches!(
            agent_at(&d.home, SystemTime::now(), &|_| true),
            Agent::Running {
                fusion_call: None,
                ..
            }
        ));
    }
    d.agent_file(Some("job"), &now_iso(), 1);
    assert_eq!(
        serde_json::to_value(agent_at(&d.home, SystemTime::now(), &|_| true)).unwrap(),
        old
    );
}

#[test]
fn parses_the_add_ins_timestamps() {
    let t = parse_utc("1970-01-02T00:00:01.500000+00:00").unwrap();
    assert_eq!(
        t.duration_since(SystemTime::UNIX_EPOCH).unwrap(),
        Duration::from_millis(86_401_500)
    );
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
    assert!(addins_dir_for("windows", &env)
        .unwrap()
        .ends_with("Autodesk/Autodesk Fusion 360/API/AddIns"));
    assert!(addins_dir_for("macos", &env)
        .unwrap()
        .starts_with("/Users/x/Library/Application Support"));
    assert_eq!(addins_dir_for("linux", &env), None);
}

#[test]
fn github_faults_explain_fallback_and_asset_failure_keeps_old_copy() {
    for code in [403, 429, 500, 503] {
        let fault = format!("GitHub answered {code}");
        let mut http = FakeHttp::new();
        http.pages
            .insert(LATEST_RELEASE_INFO_URL.into(), Err(fault.clone()));
        let offer = choose_offer(&http);
        assert_eq!(offer.source, Source::BuiltIn);
        assert!(offer.note.unwrap().contains(&fault));

        let zip = addin_zip("9.6.0");
        http.pages.insert(
            LATEST_RELEASE_INFO_URL.into(),
            Ok(info("9.6.0", 2, &zip).into_bytes()),
        );
        http.pages
            .insert(RELEASES_API_URL.into(), Err(fault.clone()));
        assert!(choose_offer(&http).note.unwrap().contains(&fault));

        http.pages.insert(
            LATEST_RELEASE_INFO_URL.into(),
            Ok(info("9.6.0", 1, &zip).into_bytes()),
        );
        http.pages.insert(zip_url("9.6.0"), Err(fault.clone()));
        let d = dirs();
        d.put_installed("0.4.2");
        let done =
            install_offer(&http, &choose_offer(&http), &d.target(), &mut no_progress()).unwrap();
        assert_eq!(done.version, BUILTIN_VERSION);
        assert!(done.built_in_instead);
        assert_eq!(
            installed(&d.addins).unwrap().version.as_deref(),
            Some(BUILTIN_VERSION)
        );
    }
}

#[test]
fn release_url_must_name_the_declared_version() {
    let mut body: serde_json::Value =
        serde_json::from_str(&info("9.5.0", 1, &addin_zip("9.5.0"))).unwrap();
    body["zip_url"] = zip_url("9.6.0").into();
    assert_eq!(
        choose_offer(&FakeHttp::new().page(LATEST_RELEASE_INFO_URL, body.to_string())).source,
        Source::BuiltIn
    );
}

#[test]
fn checksum_matching_incomplete_archive_keeps_old_copy() {
    let d = dirs();
    d.put_installed("0.4.2");
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buffer);
        zip.start_file(
            "release/FusionBulkExport/FusionBulkExport.manifest",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(br#"{"version":"9.5.0"}"#).unwrap();
        zip.finish().unwrap();
    }
    let zip = buffer.into_inner();
    assert!(install_zip(&zip, &sha(&zip), "9.5.0", &d.target(), &mut no_progress()).is_err());
    assert_eq!(
        installed(&d.addins).unwrap().version.as_deref(),
        Some("0.4.2")
    );
}

#[test]
fn damaged_downloads_keep_old_copy() {
    let valid = addin_zip("9.5.0");
    for bytes in [
        Vec::new(),
        b"<html>error</html>".to_vec(),
        valid[..valid.len() / 2].to_vec(),
    ] {
        let d = dirs();
        d.put_installed("0.4.2");
        let http = FakeHttp::new()
            .page(LATEST_RELEASE_INFO_URL, info("9.5.0", 1, &valid))
            .page(&zip_url("9.5.0"), bytes);
        assert_eq!(
            install_offer(&http, &choose_offer(&http), &d.target(), &mut no_progress())
                .unwrap()
                .version,
            BUILTIN_VERSION
        );
        assert_eq!(
            installed(&d.addins).unwrap().version.as_deref(),
            Some(BUILTIN_VERSION)
        );
    }
}

#[cfg(unix)]
#[test]
fn readonly_crash_staging_is_removed() {
    use std::os::unix::fs::PermissionsExt;
    let d = dirs();
    d.put_installed("0.4.2");
    let staging = d.addins.join(".FusionBulkExport-installing");
    fs::create_dir_all(staging.join("nested")).unwrap();
    fs::write(staging.join("nested/partial"), b"partial").unwrap();
    fs::set_permissions(
        staging.join("nested/partial"),
        fs::Permissions::from_mode(0o400),
    )
    .unwrap();
    fs::set_permissions(staging.join("nested"), fs::Permissions::from_mode(0o500)).unwrap();
    let zip = addin_zip("9.5.0");
    let result = install_zip(&zip, &sha(&zip), "9.5.0", &d.target(), &mut no_progress());
    // Restore access so a failing test can clean up.
    if staging.join("nested").exists() {
        fs::set_permissions(staging.join("nested"), fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn staging_write_failure_keeps_old_copy() {
    let d = dirs();
    d.put_installed("0.4.2");
    let zip = addin_zip("9.5.0");
    let mut injected = false;
    let result = install_zip(
        &zip,
        &sha(&zip),
        "9.5.0",
        &d.target(),
        &mut |phase, _, _| {
            if phase == "install" && !injected {
                injected = true;
                // Block the next file write without depending on the test account's permissions.
                fs::create_dir(
                    d.addins
                        .join(".FusionBulkExport-installing/FusionBulkExport.py"),
                )
                .unwrap();
            }
        },
    );
    assert!(result.is_err());
    assert_eq!(
        installed(&d.addins).unwrap().version.as_deref(),
        Some("0.4.2")
    );
    assert!(!d.previous.exists());
}

#[test]
fn missing_or_malformed_release_metadata_uses_builtin_with_reason() {
    for body in [
        b"".to_vec(),
        b"<html>error</html>".to_vec(),
        br#"{"version":"9.5.0"}"#.to_vec(),
    ] {
        let offer = choose_offer(&FakeHttp::new().page(LATEST_RELEASE_INFO_URL, body));
        assert_eq!(offer.source, Source::BuiltIn);
        assert!(offer.note.unwrap().contains("unreadable"));
    }
    let mut body: serde_json::Value =
        serde_json::from_str(&info("9.5.0", 1, &addin_zip("9.5.0"))).unwrap();
    body["sha256"] = "not a checksum".into();
    let offer = choose_offer(&FakeHttp::new().page(LATEST_RELEASE_INFO_URL, body.to_string()));
    assert_eq!(offer.source, Source::BuiltIn);
    assert!(offer.note.unwrap().contains("checksum"));
}

#[cfg(unix)]
#[test]
fn readonly_addins_keeps_working_copy() {
    use std::os::unix::fs::PermissionsExt;
    let d = dirs();
    d.put_installed("0.4.2");
    fs::set_permissions(&d.addins, fs::Permissions::from_mode(0o500)).unwrap();
    let zip = addin_zip("9.5.0");
    let result = install_zip(&zip, &sha(&zip), "9.5.0", &d.target(), &mut no_progress());
    fs::set_permissions(&d.addins, fs::Permissions::from_mode(0o700)).unwrap();
    let error = result.unwrap_err().to_string();
    assert!(error.contains("writable"), "{error}");
    assert_eq!(
        installed(&d.addins).unwrap().version.as_deref(),
        Some("0.4.2")
    );
}

#[test]
fn empty_environment_does_not_produce_relative_addins() {
    assert_eq!(addins_dir_for("windows", &|_| Some("".into())), None);
    assert_eq!(addins_dir_for("macos", &|_| Some("".into())), None);
}

#[cfg(unix)]
#[test]
fn stale_developer_link_is_left_alone() {
    let d = dirs();
    fs::create_dir_all(&d.addins).unwrap();
    let missing = d.home.join("missing checkout");
    let link = d.addins.join(ADDIN_NAME);
    std::os::unix::fs::symlink(&missing, &link).unwrap();
    assert_eq!(
        plan(installed(&d.addins).as_ref(), BUILTIN_VERSION),
        Plan::DeveloperLink
    );
    assert!(install_zip(
        BUILTIN_ZIP,
        BUILTIN_SHA256,
        BUILTIN_VERSION,
        &d.target(),
        &mut no_progress()
    )
    .is_err());
    assert_eq!(fs::read_link(link).unwrap(), missing);
}

#[test]
fn redirected_addins_can_be_created_on_a_fresh_install() {
    let d = dirs();
    let base = d.home.join("redirected é space");
    let addins =
        addins_dir_for("windows", &|name| (name == "APPDATA").then(|| base.clone())).unwrap();
    let target = Target {
        addins: &addins,
        home: &d.home,
        previous_dir: &d.previous,
    };
    install_zip(
        BUILTIN_ZIP,
        BUILTIN_SHA256,
        BUILTIN_VERSION,
        &target,
        &mut no_progress(),
    )
    .unwrap();
    assert_eq!(
        installed(&addins).unwrap().version.as_deref(),
        Some(BUILTIN_VERSION)
    );
}

#[test]
fn machine_install_does_not_redirect_per_user_addins() {
    let d = dirs();
    let roaming = d.home.join("roaming é space");
    let machine = d.home.join("machine install");
    fs::create_dir_all(&machine).unwrap();
    let env = |name: &str| match name {
        "APPDATA" => Some(roaming.clone()),
        "PROGRAMDATA" | "PROGRAMFILES" | "LOCALAPPDATA" => Some(machine.clone()),
        _ => None,
    };
    assert_eq!(
        addins_dir_for("windows", &env),
        Some(roaming.join("Autodesk/Autodesk Fusion 360/API/AddIns"))
    );
}

#[cfg(feature = "net")]
#[test]
fn net_rejects_insecure_and_foreign_urls_before_connecting() {
    for url in [
        "http://github.com/file",
        "https://example.invalid/file",
        "https://github.com.evil.invalid/file",
        "https://user@github.com/file",
    ] {
        let error = NetHttp::new().get(url, 32, &mut |_, _| {}).unwrap_err();
        assert!(error.contains("HTTPS GitHub"), "{url}: {error}");
    }
}

#[test]
fn rate_limit_failure_keeps_builtin_fallback_and_explanation() {
    let mut http = FakeHttp::new();
    http.pages.insert(
        LATEST_RELEASE_INFO_URL.into(),
        Err("GitHub rate limit reached. Retry after 60. Try again later.".into()),
    );
    let offer = choose_offer(&http);
    assert_eq!(offer.source, Source::BuiltIn);
    assert!(offer.note.unwrap().contains("rate limit"));
}

#[test]
fn backslash_traversal_in_an_archive_keeps_old_copy() {
    let d = dirs();
    d.put_installed("0.4.2");
    let mut buffer = std::io::Cursor::new(addin_zip("9.5.0"));
    {
        let mut archive = zip::ZipWriter::new_append(&mut buffer).unwrap();
        archive
            .start_file(
                "release/FusionBulkExport/..\\..\\outside.py",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        archive.write_all(b"# unexpected file").unwrap();
        archive.finish().unwrap();
    }
    let bytes = buffer.into_inner();
    assert!(install_zip(
        &bytes,
        &sha(&bytes),
        "9.5.0",
        &d.target(),
        &mut no_progress()
    )
    .is_err());
    assert_eq!(
        installed(&d.addins).unwrap().version.as_deref(),
        Some("0.4.2")
    );
}

#[test]
fn zip_entries_preserve_unix_modes_and_check_crc() {
    use std::io::Read;
    let mut buffer = std::io::Cursor::new(Vec::new());
    {
        let mut archive = zip::ZipWriter::new(&mut buffer);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .unix_permissions(0o755)
            .system(zip::System::Unix);
        archive
            .start_file("release/FusionBulkExport/tool.py", options)
            .unwrap();
        archive.write_all(b"payload").unwrap();
        archive.finish().unwrap();
    }
    let mut bytes = buffer.into_inner();
    let offset;
    {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        let mut entry = archive.by_index(0).unwrap();
        assert_eq!(entry.unix_mode().unwrap() & 0o777, 0o755);
        assert!(entry.enclosed_name().is_some());
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        assert_eq!(data, b"payload");
        offset = entry.data_start().expect("known once the entry is read") as usize;
    }
    bytes[offset] ^= 1;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    assert!(archive
        .by_index(0)
        .unwrap()
        .read_to_end(&mut Vec::new())
        .is_err());
}

#[test]
fn job_result_optional_diagnostics() {
    let old: JobResult = serde_json::from_str(r#"{"counts":{"exported":2}}"#).unwrap();
    assert_eq!(old.counts["exported"], 2);
    assert!(old.stopped_code.is_none());
    assert!(old.seconds_per_step.is_none());
    assert!(old.stall_max_seconds.is_none());
    assert!(old.stalls_over_5s.is_none());
    let new: JobResult = serde_json::from_str(
        r#"{
        "counts":{"exported":2},
        "seconds_per_step":{"open":1.5,"step":2,"f3d":3,"formats":4,"close":0.5},
        "stall_max_seconds":6.5,"stalls_over_5s":0,"stopped_code":"memory"
    }"#,
    )
    .unwrap();
    assert_eq!(new.seconds_per_step.unwrap()["close"], 0.5);
    assert_eq!(new.stall_max_seconds, Some(6.5));
    assert_eq!(new.stalls_over_5s, Some(0));
    assert_eq!(new.stopped_code.as_deref(), Some("memory"));
}

#[test]
fn latest_finished_job_result_reaches_command_payload() {
    let home = tempfile::tempdir().unwrap();
    let jobs = home.path().join(".cad-export/jobs");
    fs::create_dir_all(&jobs).unwrap();
    let result = home.path().join("autorun-result.json");
    fs::write(
        &result,
        r#"{"counts":{"exported":1},"seconds_per_step":{"open":2}}"#,
    )
    .unwrap();
    fs::write(
        jobs.join("finished.status.json"),
        serde_json::to_vec(&serde_json::json!({
            "state":"done", "finished":"2026-12-14T12:00:00Z", "result":result
        }))
        .unwrap(),
    )
    .unwrap();
    let parsed = latest_job_result(home.path()).unwrap();
    assert_eq!(parsed.counts["exported"], 1);
    assert_eq!(parsed.seconds_per_step.unwrap()["open"], 2.0);
}

#[test]
fn unavailable_release_check_plans_against_builtin_without_downgrading() {
    for error in [
        "no connection",
        "GitHub rate limit reached. Try again later.",
    ] {
        let mut http = FakeHttp::new();
        http.pages
            .insert(LATEST_RELEASE_INFO_URL.into(), Err(error.into()));
        let offer = choose_offer(&http);
        assert_eq!(offer.version, BUILTIN_VERSION);
        assert!(offer.note.is_some());
        let installed = Installed {
            path: "unused".into(),
            version: Some("99.0.0".into()),
            is_link: false,
        };
        assert_eq!(
            plan(Some(&installed), &offer.version),
            Plan::InstalledIsNewer {
                installed: "99.0.0".into()
            }
        );
        let installed = Installed {
            version: Some(BUILTIN_VERSION.into()),
            ..installed
        };
        assert_eq!(plan(Some(&installed), &offer.version), Plan::UpToDate);
    }
}

#[test]
fn running_progress_reads_status_fields_and_ignores_finished_or_partial_files() {
    let home = tempfile::tempdir().unwrap();
    let jobs = home.path().join(".cad-export/jobs");
    fs::create_dir_all(&jobs).unwrap();
    assert!(running_job_progress(home.path()).is_none());
    fs::write(jobs.join("partial.status.json"), b"{").unwrap();
    fs::write(
        jobs.join("done.status.json"),
        br#"{"state":"done","updated":"2099-01-01T00:00:00Z"}"#,
    )
    .unwrap();
    fs::write(
        jobs.join("old.status.json"),
        br#"{"state":"running","updated":"2026-12-01T00:00:00Z"}"#,
    )
    .unwrap();
    fs::write(jobs.join("live.status.json"), br#"{"state":"running","updated":"2026-12-01T00:01:00Z","progress":{"done":3,"total":7},"counts":{"failed":0},"extra":true}"#).unwrap();
    let progress = running_job_progress(home.path()).unwrap();
    assert_eq!(progress.done, Some(3));
    assert_eq!(progress.total, Some(7));
    assert_eq!(progress.failed, Some(0));
    assert_eq!(progress.updated.as_deref(), Some("2026-12-01T00:01:00Z"));
    fs::write(jobs.join("live.status.json"), br#"{"state":"done"}"#).unwrap();
    let progress = running_job_progress(home.path()).unwrap();
    assert!(progress.total.is_none());
    assert!(progress.failed.is_none());
}

#[test]
fn live_step_reader_is_best_effort_and_allows_only_recent_known_steps() {
    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("progress.json");
    assert!(read_job_step(output.path()).is_none());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    for step in [
        "references",
        "link_tree",
        "open",
        "inspect",
        "f3d",
        "step",
        "formats",
        "close",
        "thumbnail",
    ] {
        fs::write(
            &path,
            serde_json::json!({"step":step,"started":now - 65.0,"name":"private"}).to_string(),
        )
        .unwrap();
        let progress = read_job_step(output.path()).unwrap();
        assert_eq!(progress.step, step);
        // Reading a number back from JSON can change its last digit.
        assert!((progress.started - (now - 65.0)).abs() < 0.001);
        assert_eq!(progress.minutes_left, None);
    }
    for (left, expected) in [
        (serde_json::json!(20), Some(20)),
        (serde_json::json!(0), None),
        (serde_json::json!("20"), None),
        (serde_json::json!(-5), None),
    ] {
        fs::write(
            &path,
            serde_json::json!({"step":"open","started":now,"minutes_left":left}).to_string(),
        )
        .unwrap();
        assert_eq!(read_job_step(output.path()).unwrap().minutes_left, expected);
    }
    for bad in [
        String::new(),
        "{".into(),
        "{}".into(),
        "[]".into(),
        serde_json::json!({"step":"unknown","started":now}).to_string(),
        serde_json::json!({"step":"open","started":now - 86401.0}).to_string(),
        serde_json::json!({"step":"open","started":now + 3600.0}).to_string(),
        serde_json::json!({"step":"open","started":"today"}).to_string(),
    ] {
        fs::write(&path, bad).unwrap();
        assert!(read_job_step(output.path()).is_none());
    }
}

#[test]
fn running_job_reads_step_from_its_request_output() {
    let home = tempfile::tempdir().unwrap();
    let jobs = home.path().join(".cad-export/jobs");
    fs::create_dir_all(&jobs).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    fs::write(
        home.path().join("progress.json"),
        serde_json::json!({"step":"open","started":now}).to_string(),
    )
    .unwrap();
    fs::write(
        jobs.join("live.json"),
        serde_json::json!({"output_dir":home.path()}).to_string(),
    )
    .unwrap();
    fs::write(jobs.join("live.status.json"), r#"{"state":"running"}"#).unwrap();
    assert_eq!(
        running_job_progress(home.path())
            .unwrap()
            .step
            .unwrap()
            .step,
        "open"
    );
    fs::write(jobs.join("live.status.json"), r#"{"state":"done"}"#).unwrap();
    assert!(running_job_progress(home.path()).is_none());
}

#[test]
fn finished_output_targets_exist_and_preserve_spaces_and_unicode() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("export space 日本語");
    let mut result: JobResult = serde_json::from_str("{}").unwrap();
    result.result_path = Some(folder.join("autorun-result.json"));
    assert!(finished_output_path(&result, false).is_err());
    fs::create_dir(&folder).unwrap();
    assert_eq!(finished_output_path(&result, false).unwrap(), folder);
    assert!(finished_output_path(&result, true).is_err());
    fs::write(folder.join("index.html"), "report").unwrap();
    assert_eq!(
        finished_output_path(&result, true).unwrap(),
        folder.join("index.html")
    );
}

#[cfg(unix)]
#[test]
fn finished_report_refuses_a_link_elsewhere() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("export");
    fs::create_dir(&folder).unwrap();
    let outside = temp.path().join("outside.html");
    fs::write(&outside, "outside").unwrap();
    std::os::unix::fs::symlink(outside, folder.join("index.html")).unwrap();
    let mut result: JobResult = serde_json::from_str("{}").unwrap();
    result.result_path = Some(folder.join("autorun-result.json"));
    assert!(finished_output_path(&result, true).is_err());
    assert!(finished_output_path(&result, false).is_ok());
}

#[test]
fn fake_home_version_matrix_with_fake_release_answers() {
    for online in [false, true] {
        for current in [Some("0.0.1"), Some(BUILTIN_VERSION), Some("99.0.0"), None] {
            let d = dirs();
            d.put_installed(current.unwrap_or("damaged"));
            if current.is_none() {
                fs::write(
                    d.addins.join(ADDIN_NAME).join("FusionBulkExport.manifest"),
                    b"{",
                )
                .unwrap();
            }
            let mut http = FakeHttp::new();
            if online {
                http = http
                    .page(
                        LATEST_RELEASE_INFO_URL,
                        info(BUILTIN_VERSION, 1, BUILTIN_ZIP),
                    )
                    .page(&zip_url(BUILTIN_VERSION), BUILTIN_ZIP);
            }
            let offer = choose_offer(&http);
            let before = installed(&d.addins).unwrap();
            assert_eq!(before.version.as_deref(), current);
            let expected = match current {
                Some("99.0.0") => Plan::InstalledIsNewer {
                    installed: "99.0.0".into(),
                },
                Some(v) if v == BUILTIN_VERSION => Plan::UpToDate,
                _ => Plan::Update {
                    from: current.map(str::to_owned),
                },
            };
            assert_eq!(plan(Some(&before), &offer.version), expected);
            let result = install_offer(&http, &offer, &d.target(), &mut no_progress());
            if current == Some("99.0.0") {
                assert!(result.is_err());
                assert_eq!(installed(&d.addins).unwrap(), before);
            } else {
                result.unwrap();
                assert_eq!(
                    installed(&d.addins).unwrap().version.as_deref(),
                    Some(BUILTIN_VERSION)
                );
                assert!(d
                    .addins
                    .join(ADDIN_NAME)
                    .join("FusionBulkExport.py")
                    .is_file());
            }
        }
    }
}

#[test]
fn export_or_newer_install_during_staging_keeps_working_copy() {
    for export in [false, true] {
        let d = dirs();
        d.put_installed("0.0.1");
        let mut changed = false;
        let result = install_zip(
            BUILTIN_ZIP,
            BUILTIN_SHA256,
            BUILTIN_VERSION,
            &d.target(),
            &mut |phase, _, _| {
                if phase == "install" && !changed {
                    changed = true;
                    if export {
                        d.agent_file(Some("job"), &now_iso(), std::process::id());
                    } else {
                        d.put_installed("99.0.0");
                    }
                }
            },
        );
        assert!(changed);
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains(if export { "exporting" } else { "newer" }),
            "{error}"
        );
        assert_eq!(
            installed(&d.addins).unwrap().version.as_deref(),
            Some(if export { "0.0.1" } else { "99.0.0" })
        );
        assert_eq!(
            fs::read_to_string(d.addins.join(ADDIN_NAME).join("errors.log")).unwrap(),
            "old run"
        );
        assert!(!d.previous.exists());
        assert!(!d.addins.join(".FusionBulkExport-installing").exists());
    }
}

#[test]
fn busy_export_leaves_pending_recovery_untouched() {
    let d = dirs();
    d.put_installed("0.0.1");
    let backup = d.addins.join(".FusionBulkExport-previous");
    fs::rename(d.addins.join(ADDIN_NAME), &backup).unwrap();
    d.agent_file(Some("job"), &now_iso(), std::process::id());
    let error = install_offer(
        &FakeHttp::new(),
        &Offer::built_in(None),
        &d.target(),
        &mut no_progress(),
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("exporting"));
    assert!(backup.join("FusionBulkExport.manifest").is_file());
    assert!(!d.addins.join(ADDIN_NAME).exists());
    assert!(!d.previous.exists());
}

#[test]
fn fusion_file_edge_cases_are_best_effort() {
    use lifeboat_core::fusion::{agent_at, latest_job_result, running_job_progress, Agent};
    let huge = " ".repeat(1024 * 1024 + 1);
    // Unknown fields from later add-ins remain compatible; malformed inputs are best effort.
    for (label, contents, running, finished) in [
        ("missing", None, false, false),
        ("partial", Some("{"), false, false),
        ("array", Some("[]"), false, false),
        ("null", Some("null"), false, false),
        (
            "types",
            Some(r#"{"state":{},"updated":[],"counts":false}"#),
            false,
            false,
        ),
        ("huge", Some(huge.as_str()), false, false),
        (
            "future",
            Some(r#"{"state":"running","future":{"v":2},"progress":{"done":2}}"#),
            true,
            false,
        ),
        (
            "finished",
            Some(r#"{"state":"done","future":true}"#),
            false,
            true,
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let jobs = home.path().join(".cad-export/jobs");
        let agents = home.path().join(".cad-export/agents");
        fs::create_dir_all(&jobs).unwrap();
        fs::create_dir_all(&agents).unwrap();
        if let Some(text) = contents {
            fs::write(jobs.join("edge.status.json"), text).unwrap();
            fs::write(agents.join("fusion-bulk-export.json"), text).unwrap();
        }
        assert_eq!(
            running_job_progress(home.path()).is_some(),
            running,
            "{label}"
        );
        assert_eq!(
            latest_job_result(home.path()).is_some(),
            finished,
            "{label}"
        );
        let agent = agent_at(home.path(), std::time::SystemTime::now(), &|_| false);
        // Partial JSON deliberately means the add-in is rewriting its heartbeat.
        assert_eq!(
            matches!(agent, Agent::Running { .. }),
            label == "partial",
            "{label}"
        );
    }
}

#[test]
fn fusion_result_file_edge_cases() {
    use lifeboat_core::fusion::latest_job_result;
    let huge = " ".repeat(1024 * 1024 + 1);
    for (contents, valid) in [
        (None, false),
        (Some("{"), false),
        (Some("[]"), false),
        (Some("null"), false),
        (Some(huge.as_str()), false),
        (Some(r#"{"counts":{"exported":{}}}"#), false),
        (Some(r#"{"counts":{"exported":2},"future":[]}"#), true),
    ] {
        let home = tempfile::tempdir().unwrap();
        let jobs = home.path().join(".cad-export/jobs");
        fs::create_dir_all(&jobs).unwrap();
        let result = home.path().join("result.json");
        fs::write(
            jobs.join("edge.status.json"),
            serde_json::json!({"state":"done", "result":result}).to_string(),
        )
        .unwrap();
        if let Some(text) = contents {
            fs::write(&result, text).unwrap();
        }
        assert_eq!(latest_job_result(home.path()).is_some(), valid);
    }
}

#[test]
fn timeout_and_checksum_failure_keep_working_current_install() {
    for timeout in [true, false] {
        let d = dirs();
        d.put_installed(BUILTIN_VERSION);
        let mut http = FakeHttp::new();
        let zip = addin_zip("99.0.0");
        http.pages.insert(
            zip_url("99.0.0"),
            if timeout {
                Err("the GitHub download timed out".into())
            } else {
                Ok(b"wrong checksum".to_vec())
            },
        );
        http = http.page(LATEST_RELEASE_INFO_URL, info("99.0.0", 1, &zip));
        let offer = choose_offer(&http);
        let error = install_offer(&http, &offer, &d.target(), &mut no_progress())
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(if timeout { "timed out" } else { "checksum" }),
            "{error}"
        );
        assert_eq!(error.lines().count(), 1);
        assert_eq!(
            installed(&d.addins).unwrap().version.as_deref(),
            Some(BUILTIN_VERSION)
        );
        assert_eq!(
            fs::read_to_string(d.addins.join(ADDIN_NAME).join("errors.log")).unwrap(),
            "old run"
        );
        assert!(!d.previous.exists());
    }
}

#[test]
fn older_metadata_explains_builtin_and_cannot_replace_newer_install() {
    let d = dirs();
    d.put_installed("99.0.0");
    let http = FakeHttp::new().page(LATEST_RELEASE_INFO_URL, info("0.0.1", 1, BUILTIN_ZIP));
    let offer = choose_offer(&http);
    assert_eq!(offer.source, Source::BuiltIn);
    let note = offer.note.as_ref().unwrap();
    assert!(note.contains("older"), "{note}");
    assert_eq!(note.lines().count(), 1);
    let error = install_offer(&http, &offer, &d.target(), &mut no_progress())
        .unwrap_err()
        .to_string();
    assert!(error.contains("newer"), "{error}");
    assert_eq!(error.lines().count(), 1);
    assert_eq!(http.asked.borrow().len(), 1);
    assert_eq!(
        installed(&d.addins).unwrap().version.as_deref(),
        Some("99.0.0")
    );
}

#[test]
fn half_copied_staging_is_discarded_without_downgrading() {
    let d = dirs();
    d.put_installed("99.0.0");
    let staging = d.addins.join(".FusionBulkExport-installing");
    fs::create_dir_all(&staging).unwrap();
    fs::write(staging.join("FusionBulkExport.py"), b"partial").unwrap();
    let error = install_offer(
        &FakeHttp::new(),
        &Offer::built_in(None),
        &d.target(),
        &mut no_progress(),
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("newer"), "{error}");
    assert_eq!(error.lines().count(), 1);
    assert!(!staging.exists());
    assert_eq!(
        installed(&d.addins).unwrap().version.as_deref(),
        Some("99.0.0")
    );
    assert_eq!(
        fs::read_to_string(d.addins.join(ADDIN_NAME).join("errors.log")).unwrap(),
        "old run"
    );
}

#[test]
fn offering_a_new_builtin_does_not_replace_the_installed_addin() {
    let d = dirs();
    d.put_installed("0.0.1");
    let offer = Offer::built_in(None);
    assert_eq!(
        plan(installed(&d.addins).as_ref(), &offer.version),
        Plan::Update {
            from: Some("0.0.1".into())
        }
    );
    assert_eq!(
        installed(&d.addins).unwrap().version.as_deref(),
        Some("0.0.1")
    );
    assert_eq!(
        fs::read_to_string(d.addins.join(ADDIN_NAME).join("errors.log")).unwrap(),
        "old run"
    );
    assert!(!d.previous.exists());
}

/// The agent file of an add-in that reports `progress`, as its docs show it.
fn reporting_agent() -> serde_json::Value {
    serde_json::json!({
        "protocol": 1, "version": "0.9.0", "pid": 1, "updated": "2026-11-23T09:33:20+00:00",
        "busy": "button", "job": null, "features": ["export", "button_progress"],
        "progress": {
            "done": 11, "total": 40, "current_number": 12, "failed": 1,
            "step": "step", "step_started": "2026-11-23T09:33:12+00:00", "minutes_left": 25,
            "started": "2026-11-23T09:12:40+00:00", "updated": "2026-11-23T09:33:12+00:00"
        }
    })
}

/// The agent as the page gets it.
fn agent_seen(value: &serde_json::Value) -> serde_json::Value {
    let d = dirs();
    let agents = d.home.join(".cad-export/agents");
    fs::create_dir_all(&agents).unwrap();
    fs::write(agents.join("fusion-bulk-export.json"), value.to_string()).unwrap();
    let now = parse_utc("2026-11-23T09:33:22Z").unwrap();
    serde_json::to_value(agent_at(&d.home, now, &|_| true)).unwrap()
}

#[test]
fn agent_reports_how_far_an_export_from_the_button_is() {
    let started = parse_utc("2026-11-23T09:33:12Z")
        .unwrap()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let expected = serde_json::json!({
        "done": 11, "total": 40, "failed": 1,
        "started": "2026-11-23T09:12:40+00:00", "updated": "2026-11-23T09:33:12+00:00",
        "step": {"step": "step", "started": started, "minutes_left": null}, "minutes_left": 25
    });
    let mut value = reporting_agent();
    assert_eq!(agent_seen(&value)["progress"], expected);
    // An autorun.json job is a job without an id.
    value["busy"] = "job".into();
    assert_eq!(agent_seen(&value)["progress"], expected);
    // A job with an id reports in its status file, and without an export there is nothing.
    value["job"] = "some-job".into();
    assert!(agent_seen(&value).get("progress").is_none());
    value["job"] = serde_json::Value::Null;
    value["busy"] = serde_json::Value::Null;
    assert!(agent_seen(&value).get("progress").is_none());
    // An add-in that does not list the feature reads as before.
    let mut old = reporting_agent();
    old["features"] = serde_json::json!(["export"]);
    assert_eq!(
        agent_seen(&old),
        serde_json::json!({"state": "running", "version": "0.9.0", "busy": "button"})
    );
}

#[test]
fn a_bad_part_of_the_progress_counts_as_not_reported_and_breaks_nothing_else() {
    use serde_json::json;
    let good = agent_seen(&reporting_agent());
    // (the part of the file, its bad values, the part the page gets)
    let cases = [
        (
            "done",
            vec![
                json!(null),
                json!("11"),
                json!(-1),
                json!(1.5),
                json!(1e300),
                json!([]),
            ],
            "done",
        ),
        // 10 is below `done`.
        (
            "total",
            vec![
                json!(null),
                json!("40"),
                json!(-1),
                json!(10),
                json!(1e300),
                json!({}),
            ],
            "total",
        ),
        (
            "failed",
            vec![json!(null), json!(true), json!(-1), json!(u64::MAX)],
            "failed",
        ),
        (
            "started",
            vec![
                json!(null),
                json!(5),
                json!("soon"),
                json!("2099-01-01T00:00:00Z"),
            ],
            "started",
        ),
        (
            "updated",
            vec![
                json!(null),
                json!(5),
                json!(""),
                json!("2099-01-01T00:00:00Z"),
            ],
            "updated",
        ),
        (
            "step",
            vec![json!(null), json!(3), json!("a new step"), json!(["open"])],
            "step",
        ),
        (
            "step_started",
            vec![
                json!(null),
                json!(5),
                json!("2026-11-21T09:33:12Z"),
                json!("2099-01-01T00:00:00Z"),
            ],
            "step",
        ),
        (
            "minutes_left",
            vec![json!(null), json!("25"), json!(0), json!(-3), json!(1e300)],
            "minutes_left",
        ),
    ];
    for (key, bad, part) in cases {
        for value in bad.into_iter().map(Some).chain([None]) {
            let mut file = reporting_agent();
            let progress = file["progress"].as_object_mut().unwrap();
            match &value {
                Some(value) => progress.insert(key.into(), value.clone()),
                None => progress.remove(key),
            };
            let mut expected = good.clone();
            expected["progress"][part] = json!(null);
            assert_eq!(agent_seen(&file), expected, "{key}: {value:?}");
        }
    }
    // Nothing usable: the add-in still counts as one that reports, with nothing known yet.
    for progress in [json!(null), json!([]), json!("x"), json!(7), json!({})] {
        let mut file = reporting_agent();
        file["progress"] = progress;
        let seen = agent_seen(&file);
        assert_eq!(seen["busy"], "button");
        let parts = seen["progress"].as_object().unwrap();
        assert!(parts.values().all(|part| part.is_null()), "{parts:?}");
    }
    let mut file = reporting_agent();
    file["progress"]["minutes_left"] = json!(2.2);
    assert_eq!(agent_seen(&file)["progress"]["minutes_left"], 3);
}
