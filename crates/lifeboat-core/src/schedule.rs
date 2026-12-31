//! "Keep this backup up to date": the settings, and when the next backup is due. Every time here is
//! seconds since 1970 in UTC, so a time zone or a change to summer time moves nothing. The caller
//! brings the clock.
use crate::jobs::{self, Request};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const FILE: &str = "backup-schedule.json";
const VERSION: u32 = 1;
pub(crate) const HOUR: u64 = 3600;
pub(crate) const DAY: u64 = 24 * HOUR;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Every {
    Day,
    Week,
    Month,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Also what stays when the app or the computer went down during the backup.
    Running,
    Done,
    Failed,
    Stopped,
    SignIn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Last {
    pub at: u64,
    pub outcome: Outcome,
}

/// A backup that is switched on: all documents of the account, into one folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Backup {
    version: u32,
    pub every: Every,
    pub output_dir: PathBuf,
    pub step: bool,
    pub drawings: bool,
    pub slow: bool,
    pub wait_for_allowance: bool,
    pub all_workspaces: bool,
    /// The choices of the first export. A file of an app without them reads as none made.
    #[serde(default)]
    pub skip_documents: Vec<String>,
    #[serde(default)]
    pub newest_first: bool,
    #[serde(default)]
    pub folders: Option<bool>,
    #[serde(default)]
    pub company_documents: bool,
    #[serde(default)]
    pub linked_documents: bool,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub drawing_dwg: bool,
    #[serde(default)]
    pub drawing_dxf: bool,
    #[serde(default)]
    pub configurations: bool,
    #[serde(default)]
    pub shape_parasolid: bool,
    #[serde(default)]
    pub versions: Option<String>,
    /// When the next backup is due.
    pub next: u64,
    pub last: Option<Last>,
}

/// The Onshape backup, or the Fusion one (fusion_backup.rs). Each has a file of its own.
#[derive(Debug, PartialEq)]
pub enum Stored<T = Backup> {
    Off,
    /// The file is there and cannot be used: no backup runs, and the person is told.
    Damaged,
    On(T),
}

pub fn load(dir: &Path) -> Stored {
    read_file(&dir.join(FILE), |backup: &Backup| {
        backup.version == VERSION && backup.output_dir.is_absolute()
    })
}

pub fn save(dir: &Path, backup: &Backup) -> std::io::Result<()> {
    write_file(&dir.join(FILE), backup)
}

/// Switch off. It is fine when there was nothing to switch off.
pub fn remove(dir: &Path) -> std::io::Result<()> {
    remove_file(&dir.join(FILE))
}

pub(crate) fn read_file<T: DeserializeOwned>(
    path: &Path,
    usable: impl FnOnce(&T) -> bool,
) -> Stored<T> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Stored::Off,
        Err(_) => return Stored::Damaged,
    };
    match serde_json::from_slice::<T>(&bytes) {
        Ok(backup) if usable(&backup) => Stored::On(backup),
        _ => Stored::Damaged,
    }
}

/// Written beside the old file first: a power cut leaves one or the other.
pub(crate) fn write_file<T: Serialize>(path: &Path, backup: &T) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let value = serde_json::to_value(backup).map_err(std::io::Error::other)?;
    jobs::write_atomic(path, &value)
}

pub(crate) fn remove_file(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// One day, week, or calendar month after `from`. A month from January 31 ends on the last day of
/// February.
pub fn next_after(every: Every, from: u64) -> u64 {
    match every {
        Every::Day => from.saturating_add(DAY),
        Every::Week => from.saturating_add(7 * DAY),
        Every::Month => {
            // Far past any real clock, so that the arithmetic below cannot overflow.
            let from = from.min(1 << 40);
            let (year, month, day) = civil((from / DAY) as i64);
            let (year, month) = if month == 12 {
                (year + 1, 1)
            } else {
                (year, month + 1)
            };
            let day = day.min(month_length(year, month));
            days(year, month, day) as u64 * DAY + from % DAY
        }
    }
}

/// Year, month, and day of a day counted from 1970-01-01.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// The other way around.
fn days(year: i64, month: u32, day: u32) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = i64::from(if month > 2 { month - 3 } else { month + 9 });
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn month_length(year: i64, month: u32) -> u32 {
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    (days(next_year, next_month, 1) - days(year, month, 1)) as u32
}

impl Backup {
    /// Whether the folder is there with something in it. The export before the first backup saved
    /// into it, so an empty one is only the place where the disk belongs.
    pub fn folder_there(&self) -> bool {
        std::fs::read_dir(&self.output_dir).is_ok_and(|mut entries| entries.next().is_some())
    }

    /// Switched on after a finished export, which counts as the first backup. None when the export
    /// was not one of all documents.
    pub fn after(request: &Request, every: Every, outcome: Outcome, now: u64) -> Option<Backup> {
        request.all_documents.then(|| Backup {
            version: VERSION,
            every,
            output_dir: request.output_dir.clone(),
            step: request.step,
            drawings: request.drawings,
            slow: request.slow,
            wait_for_allowance: request.wait_for_allowance,
            all_workspaces: request.all_workspaces,
            skip_documents: request.skip_documents.clone(),
            newest_first: request.newest_first,
            folders: request.folders,
            company_documents: request.company_documents,
            linked_documents: request.linked_documents,
            address: request.address.clone(),
            drawing_dwg: request.drawing_dwg,
            drawing_dxf: request.drawing_dxf,
            configurations: request.configurations,
            shape_parasolid: request.shape_parasolid,
            versions: request.versions.clone(),
            next: next_after(every, now),
            last: Some(Last { at: now, outcome }),
        })
    }

    pub fn request(&self) -> Request {
        Request {
            documents: Vec::new(),
            output_dir: self.output_dir.clone(),
            step: self.step,
            drawings: self.drawings,
            drawing_dwg: self.drawing_dwg,
            drawing_dxf: self.drawing_dxf,
            configurations: self.configurations,
            shape_parasolid: self.shape_parasolid,
            slow: self.slow,
            wait_for_allowance: self.wait_for_allowance,
            all_documents: true,
            all_workspaces: self.all_workspaces,
            skip_documents: self.skip_documents.clone(),
            newest_first: self.newest_first,
            folders: self.folders,
            company_documents: self.company_documents,
            linked_documents: self.linked_documents,
            address: self.address.clone(),
            versions: self.versions.clone(),
        }
    }

    /// Whether an export is a backup of these documents into this folder: one that leaves out
    /// more documents, or reads another list, is not.
    pub fn covers(&self, request: &Request) -> bool {
        request.all_documents
            && request.output_dir == self.output_dir
            && request.address == self.address
            && (request.company_documents || !self.company_documents)
            && (request.linked_documents || !self.linked_documents)
            && request
                .skip_documents
                .iter()
                .all(|id| self.skip_documents.contains(id))
    }

    /// A date more than one period ahead means that the clock was set back: count from now. True
    /// when the date changed and has to be saved.
    pub fn correct(&mut self, now: u64) -> bool {
        let latest = next_after(self.every, now);
        let wrong = self.next > latest.saturating_add(DAY);
        if wrong {
            self.next = latest;
        }
        wrong
    }

    /// The date has come. However many dates passed while the computer was off, this is one backup:
    /// [`Backup::begin`] counts the next one from now. Never within an hour of the last start or
    /// end, so that a clock that jumps cannot run one backup after the other.
    pub fn due(&self, now: u64) -> bool {
        now >= self.next && self.last.is_none_or(|last| now.abs_diff(last.at) >= HOUR)
    }

    /// A backup starts. The next date is set at once, so that nothing repeats it after a crash.
    pub fn begin(&mut self, now: u64) {
        self.note(Outcome::Running, now);
    }

    /// A backup ended. A long one does not make the next one due at once.
    pub fn note(&mut self, outcome: Outcome, now: u64) {
        self.next = next_after(self.every, now);
        self.last = Some(Last { at: now, outcome });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-21 12:00:00 UTC, a Monday.
    const MONDAY: u64 = 1_797_854_400;

    fn request(dir: &Path) -> Request {
        Request {
            documents: Vec::new(),
            output_dir: dir.to_path_buf(),
            step: false,
            drawings: true,
            drawing_dwg: true,
            drawing_dxf: true,
            configurations: true,
            shape_parasolid: true,
            slow: true,
            wait_for_allowance: true,
            all_documents: true,
            all_workspaces: true,
            skip_documents: vec!["0123456789abcdef01234567".into()],
            newest_first: true,
            folders: Some(false),
            company_documents: true,
            linked_documents: true,
            address: Some("acme.onshape.com".into()),
            versions: Some("3".into()),
        }
    }

    fn backup(every: Every) -> Backup {
        let dir = std::env::temp_dir();
        Backup::after(&request(&dir), every, Outcome::Done, MONDAY).unwrap()
    }

    /// The timer of the app with a fake clock: how often a backup starts at these times.
    fn runs(backup: &mut Backup, times: impl IntoIterator<Item = u64>) -> usize {
        let mut count = 0;
        for now in times {
            backup.correct(now);
            if backup.due(now) {
                backup.begin(now);
                count += 1;
            }
        }
        count
    }

    #[test]
    fn periods_are_days_weeks_and_calendar_months() {
        assert_eq!(next_after(Every::Day, MONDAY), MONDAY + DAY);
        assert_eq!(next_after(Every::Week, MONDAY), MONDAY + 7 * DAY);
        assert_eq!(next_after(Every::Month, MONDAY), MONDAY + 31 * DAY);
        let at = |year, month, day| days(year, month, day) as u64 * DAY + 5;
        for (from, to) in [
            (at(2027, 1, 31), at(2027, 2, 28)),
            (at(2028, 1, 31), at(2028, 2, 29)),
            (at(2027, 3, 31), at(2027, 4, 30)),
            (at(2027, 12, 15), at(2028, 1, 15)),
        ] {
            assert_eq!(next_after(Every::Month, from), to);
        }
        assert_eq!(civil((MONDAY / DAY) as i64), (2026, 12, 21));
        assert!(next_after(Every::Month, u64::MAX) > 0);
    }

    #[test]
    fn missed_dates_run_once() {
        let mut backup = backup(Every::Day);
        let later = MONDAY + 30 * DAY;
        assert_eq!(runs(&mut backup, (0..600).map(|n| later + n * 30)), 1);
        assert_eq!(backup.next, later + DAY);
    }

    #[test]
    fn a_week_of_timer_ticks_is_one_backup_a_day() {
        let mut backup = backup(Every::Day);
        let ticks = (1..=7 * 24 * 60).map(|minute| MONDAY + minute * 60);
        assert_eq!(runs(&mut backup, ticks), 7);
    }

    #[test]
    fn a_clock_set_back_counts_from_now() {
        let mut backup = backup(Every::Week);
        let back = MONDAY - 400 * DAY;
        assert!(backup.correct(back));
        assert_eq!(backup.next, back + 7 * DAY);
        assert!(!backup.correct(back));
        assert_eq!(runs(&mut backup, [back + 7 * DAY]), 1);
    }

    #[test]
    fn a_clock_that_jumps_does_not_loop() {
        let mut backup = backup(Every::Day);
        // Every 30 seconds the clock is two days ahead, then right again.
        let ticks = (0..2000).map(|n| MONDAY + n * 30 + (n % 2) * 2 * DAY);
        let count = runs(&mut backup, ticks);
        assert!(count <= 20, "{count} backups in under 17 hours");
    }

    #[test]
    fn the_end_of_a_long_backup_moves_the_date() {
        let mut backup = backup(Every::Day);
        backup.begin(MONDAY + DAY);
        backup.note(Outcome::Done, MONDAY + 4 * DAY);
        assert!(!backup.due(MONDAY + 4 * DAY + 2 * HOUR));
        assert_eq!(backup.next, MONDAY + 5 * DAY);
    }

    #[test]
    fn an_empty_folder_is_not_the_folder_of_the_backup() {
        let dir = std::env::temp_dir().join(format!("lifeboat-there-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let backup = Backup::after(&request(&dir), Every::Day, Outcome::Done, MONDAY).unwrap();
        assert!(!backup.folder_there());
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!backup.folder_there());
        std::fs::write(dir.join("saved.step"), "x").unwrap();
        assert!(backup.folder_there());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_backup_keeps_the_folder_and_options_of_its_export() {
        let dir = std::env::temp_dir().join(format!("lifeboat-backup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load(&dir), Stored::Off);
        remove(&dir).unwrap();
        let asked = request(&dir);
        let backup = Backup::after(&asked, Every::Month, Outcome::Failed, MONDAY).unwrap();
        assert_eq!(backup.request(), asked);
        save(&dir, &backup).unwrap();
        assert_eq!(load(&dir), Stored::On(backup.clone()));

        // A file of an app without the later choices reads as none made.
        let mut value = serde_json::to_value(&backup).unwrap();
        for key in [
            "skip_documents",
            "newest_first",
            "folders",
            "company_documents",
            "linked_documents",
            "address",
            "drawing_dwg",
            "drawing_dxf",
            "configurations",
            "shape_parasolid",
            "versions",
        ] {
            value.as_object_mut().unwrap().remove(key);
        }
        std::fs::write(dir.join(FILE), value.to_string()).unwrap();
        let Stored::On(older) = load(&dir) else {
            panic!("an older file is read");
        };
        assert!(older.request().skip_documents.is_empty() && older.address.is_none());
        let older = older.request();
        assert!(!older.drawing_dwg && !older.drawing_dxf && older.versions.is_none());
        assert!(!older.configurations);
        assert!(!older.linked_documents);
        assert!(!older.shape_parasolid);

        // A file of an app with more fields is read; a damaged one or another version means off.
        let mut value = serde_json::to_value(&backup).unwrap();
        value["added_later"] = true.into();
        std::fs::write(dir.join(FILE), value.to_string()).unwrap();
        assert_eq!(load(&dir), Stored::On(backup));
        value["version"] = 2.into();
        for text in [value.to_string(), "{\"version\":".into(), String::new()] {
            std::fs::write(dir.join(FILE), text).unwrap();
            assert_eq!(load(&dir), Stored::Damaged);
        }
        remove(&dir).unwrap();
        assert_eq!(load(&dir), Stored::Off);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_an_export_of_all_documents_into_that_folder_is_the_backup() {
        let backup = backup(Every::Day);
        let mut other = backup.request();
        assert!(backup.covers(&other));
        other.output_dir = other.output_dir.join("elsewhere");
        assert!(!backup.covers(&other));
        // More documents than the backup's still cover it; fewer, or another list, do not.
        let mut choice = backup.request();
        choice.skip_documents.clear();
        assert!(backup.covers(&choice));
        choice.skip_documents = vec!["another".into()];
        assert!(!backup.covers(&choice));
        let mut company = backup.request();
        company.company_documents = false;
        assert!(!backup.covers(&company));
        let mut linked = backup.request();
        linked.linked_documents = false;
        assert!(!backup.covers(&linked));
        let mut address = backup.request();
        address.address = None;
        assert!(!backup.covers(&address));
        let mut links = backup.request();
        links.all_documents = false;
        assert!(!backup.covers(&links));
        assert!(Backup::after(&links, Every::Day, Outcome::Done, MONDAY).is_none());
    }
}
