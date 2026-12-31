//! "Keep this backup up to date" for Fusion. Its settings are in a file of their own, beside the
//! Onshape ones (schedule.rs), so neither can damage the other.
//!
//! Fusion cannot be used while it exports. So a backup that is due asks first, and starts without
//! an answer only when the person chose that. Fusion is never opened from here: while it is closed,
//! the backup stays due.
//!
//! The caller brings the clock and calls [`look`] every half minute.
use crate::fusion_export::{self, Ended, JobState, Readiness, LOST};
use crate::jobs;
use crate::output::NO_ANSWER;
use crate::schedule::{self, next_after, Every, Outcome, Stored, DAY, HOUR};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const FILE: &str = "fusion-backup-schedule.json";
const VERSION: u32 = 1;
const MINUTE: u64 = 60;
/// How long the message is there before a backup starts by itself.
pub const NOTICE: u64 = 10 * MINUTE;
/// A longer time between two looks means that the computer slept: nobody saw the message.
const GAP: u64 = 2 * MINUTE;
/// A job that Fusion has not started by then is taken back, or it could start hours later.
const TAKEN_WITHIN: u64 = 10 * MINUTE;

const OFF: &str = "The backup is switched off.";
const RUNNING: &str = "The backup has already started. To stop it, open the Fusion page.";
const NOT_ON: &str =
    "Open Fusion and check that the FusionBulkExport add-in is on, then start the backup again.";
const BUSY: &str =
    "Fusion is already exporting, so wait for that export to finish, then start the backup again.";
const WAKING: &str = "Start the backup again in a few seconds.";
const TOO_OLD: &str = "Update the add-in on the Fusion page, quit Fusion and open it again, then start the backup again.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Last {
    pub at: u64,
    pub outcome: Outcome,
    /// With `failed`: a reason code of the add-in, or one of fusion_export.rs. The window has the
    /// words for them.
    #[serde(default)]
    pub reason: Option<String>,
}

/// The export of this backup that Fusion was asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub since: u64,
}

/// A Fusion backup that is switched on: everything in the account, into one folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FusionBackup {
    version: u32,
    pub every: Every,
    pub output_dir: PathBuf,
    /// Start ten minutes after the message without an answer.
    #[serde(default)]
    pub start_by_itself: bool,
    /// When the next backup is due.
    pub next: u64,
    #[serde(default)]
    pub last: Option<Last>,
    /// "In an hour": do not ask before this time.
    #[serde(default)]
    pub later: Option<u64>,
    /// The last notification that Fusion has to be opened, or the folder's drive connected, first.
    #[serde(default)]
    pub reminded: Option<u64>,
    /// Kept in the file, so that a restarted app finds its export again.
    #[serde(default)]
    pub job: Option<Job>,
}

/// The message that is on the screen. Only in memory: after a restart it is shown from the
/// beginning, because nobody could see it in between.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ask {
    /// When the backup starts without an answer. None: it waits for one.
    starts: Option<u64>,
    seen: u64,
    told: u64,
}

/// Where everything is, and what time it is.
pub struct Place<'a> {
    /// The folder of the settings.
    pub dir: &'a Path,
    pub home: &'a Path,
    /// The version of the add-in in Fusion's folder.
    pub installed: Option<&'a str>,
    pub now: SystemTime,
    pub alive: &'a dyn Fn(u32) -> bool,
    /// [`crate::require_backup_folder`] for a folder, or None when the folder does not answer.
    pub folder: &'a dyn Fn(&Path) -> Option<Result<(), String>>,
}

impl Place<'_> {
    fn seconds(&self) -> u64 {
        self.now
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
    }

    /// Whether the folder is there and answers, so that a file in it can be read.
    fn is_there(&self, folder: &Path) -> bool {
        matches!((self.folder)(folder), Some(Ok(())))
    }

    fn readiness(&self) -> Readiness {
        fusion_export::readiness_at(self.home, self.installed, self.now, self.alive)
    }
}

/// Where the backup stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Running,
    NotDue,
    /// Due, and the person chose "In an hour".
    Later,
    /// The folder is empty, is not there, or does not answer. The backup is due, or it has ended and
    /// a file in the folder tells how.
    NoFolder,
    /// Due, but Fusion is closed, or the add-in is off.
    Closed,
    TooOld,
    /// Due, but Fusion exports something else.
    Busy,
    /// Due, and Fusion is ready: the message is shown.
    Asking,
    /// Due, and nothing is known about Fusion this time.
    Unclear,
}

/// Something the person should hear about, or the window should show at once.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Ask {
        by_itself: bool,
    },
    /// Fusion is closed, the add-in is too old, or the folder is not there.
    Remind(Phase),
    Started,
    NotStarted(String),
    /// `ran`: seconds.
    Ended {
        last: Last,
        ran: u64,
    },
}

impl Event {
    /// The title and the text of a notification. None when the window is enough.
    pub fn words(&self) -> Option<(&'static str, String)> {
        let (title, text) = match self {
            Event::Ask { by_itself: true } => (
                "The Fusion backup starts in 10 minutes",
                "Fusion can't be used while it runs. In CAD Lifeboat you can start it now, in an hour, or skip it this time.",
            ),
            Event::Ask { by_itself: false } => (
                "The Fusion backup is ready to start",
                "Fusion can't be used while it runs. Open CAD Lifeboat and click Start now when it suits you.",
            ),
            Event::Remind(Phase::TooOld) => (
                "The Fusion backup is due",
                "The add-in must be updated first. Open the Fusion page of CAD Lifeboat to do that.",
            ),
            Event::Remind(Phase::NoFolder) => (
                "The Fusion backup is due",
                "Its folder is empty, is not there, or does not answer, so connect the drive it is on. CAD Lifeboat shows which folder it is.",
            ),
            Event::Remind(_) => (
                "The Fusion backup is due",
                "Open Fusion with the FusionBulkExport add-in on. CAD Lifeboat tells you before the backup starts.",
            ),
            Event::NotStarted(reason) => {
                return Some(("The Fusion backup could not start", reason.clone()))
            }
            Event::Ended { last, ran } => match last.outcome {
                Outcome::Failed => (
                    "The Fusion backup is not complete",
                    "Open CAD Lifeboat to see why.",
                ),
                // A short one needs no notification, and who stopped one knows it.
                Outcome::Done if *ran >= NOTICE => {
                    ("The Fusion backup is done", "You can use Fusion again.")
                }
                _ => return None,
            },
            Event::Started => return None,
        };
        Some((title, text.to_owned()))
    }
}

/// What the person clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// "Start now", and "Back up now".
    Start,
    /// "In an hour".
    Hour,
    /// "Skip this time".
    Skip,
}

/// What the window shows.
#[derive(Debug, PartialEq, Serialize)]
pub struct View {
    /// `off`, `on`, or `damaged`: the settings cannot be read, so the backup is off.
    pub state: &'static str,
    pub phase: Option<Phase>,
    pub every: Option<Every>,
    pub start_by_itself: bool,
    /// Seconds since 1970, like every time here.
    pub next: Option<u64>,
    pub later: Option<u64>,
    /// While the message is shown: when the backup starts without an answer.
    pub starts: Option<u64>,
    pub last: Option<Last>,
    pub output_dir: Option<String>,
    /// The last export, if it can be kept up to date. It ran to its end, into another folder than
    /// the one of the backup.
    pub offer: Option<String>,
}

pub fn load(dir: &Path) -> Stored<FusionBackup> {
    schedule::read_file(&dir.join(FILE), |backup: &FusionBackup| {
        backup.version == VERSION
            && backup.output_dir.is_absolute()
            // The id becomes a file name.
            && backup.job.as_ref().is_none_or(|job| jobs::valid_id(&job.id))
    })
}

fn save(dir: &Path, backup: &FusionBackup) -> std::io::Result<()> {
    schedule::write_file(&dir.join(FILE), backup)
}

/// Keep the export that ended last up to date. It counts as the first backup.
pub fn switch_on(
    place: &Place,
    asking: &mut Option<Ask>,
    every: Every,
    start_by_itself: bool,
) -> Result<(), String> {
    let finished = fusion_export::last_finished(place.home, &|folder| place.is_there(folder))
        .filter(|finished| finished.ended.is_whole() && finished.output_dir.is_absolute())
        .ok_or("Finish a Fusion export that you started here first.")?;
    let now = place.seconds();
    let last = last_of(finished.ended, now);
    let backup = FusionBackup {
        version: VERSION,
        every,
        output_dir: finished.output_dir,
        start_by_itself,
        next: next_after(every, last.at),
        last: Some(last),
        later: None,
        reminded: None,
        job: None,
    };
    save(place.dir, &backup).map_err(|e| format!("The backup could not be switched on. ({e})"))?;
    *asking = None;
    Ok(())
}

/// An export that runs goes on. One that Fusion has not started is taken back.
pub fn switch_off(place: &Place, asking: &mut Option<Ask>) -> Result<(), String> {
    let stored = load(place.dir);
    schedule::remove_file(&place.dir.join(FILE))
        .map_err(|e| format!("The backup could not be switched off. ({e})"))?;
    *asking = None;
    if let Stored::On(FusionBackup { job: Some(job), .. }) = stored {
        let waiting = !fusion_export::has_ended(place.home, &job.id)
            && fusion_export::job_at(place.home, &job.id, place.now, place.alive)
                == JobState::Waiting;
        if waiting {
            fusion_export::withdraw(place.home, &job.id);
        }
    }
    Ok(())
}

/// Change "Start by itself". A message on the screen begins again. Its ten minutes depend on the new choice.
/// The person is at the window, so no notification comes.
pub fn set_start_by_itself(
    place: &Place,
    asking: &mut Option<Ask>,
    start_by_itself: bool,
) -> Result<(), String> {
    let Stored::On(mut backup) = load(place.dir) else {
        return Err(OFF.into());
    };
    backup.start_by_itself = start_by_itself;
    save(place.dir, &backup).map_err(|e| format!("This could not be saved. ({e})"))?;
    if let Some(ask) = asking {
        let now = place.seconds();
        *ask = Ask {
            starts: start_by_itself.then_some(now + NOTICE),
            seen: now,
            told: now,
        };
    }
    Ok(())
}

/// The person started an export on the Fusion page. Into the folder of the backup, it is the
/// backup, however soon it ends.
pub fn started(place: &Place, asking: &mut Option<Ask>, id: &str, folder: &Path) -> Option<Event> {
    let Stored::On(mut backup) = load(place.dir) else {
        return None;
    };
    let before = backup.clone();
    // The backup before it may have ended since the last look: that end is noted first.
    let ended = if backup.job.as_ref().is_some_and(|job| job.id != id) {
        backup.follow(place)
    } else {
        None
    };
    if backup.job.is_none() && backup.output_dir == folder {
        backup.begin(id.to_owned(), place.seconds());
        *asking = None;
    }
    if backup != before {
        // When this fails, the running export is found by its folder.
        let _ = save(place.dir, &backup);
    }
    ended
}

/// See how the running backup is doing, and whether the next one is due.
pub fn look(place: &Place, asking: &mut Option<Ask>) -> Option<Event> {
    let Stored::On(mut backup) = load(place.dir) else {
        *asking = None;
        return None;
    };
    let before = backup.clone();
    let event = backup.look(place, asking);
    // When this fails, the running export is found again by its folder.
    if backup != before && save(place.dir, &backup).is_err() {
        // The next look would not know that this was told. The window has a line about it.
        return event.filter(|event| !matches!(event, Event::Remind(_)));
    }
    event
}

/// The person clicked one of the buttons.
pub fn answer(place: &Place, asking: &mut Option<Ask>, answer: Answer) -> Result<(), String> {
    let Stored::On(mut backup) = load(place.dir) else {
        return Err(OFF.into());
    };
    // An export that ended a moment ago is not in the way.
    backup.follow(place);
    let result = backup.answer(place, answer);
    if result.is_ok() {
        *asking = None;
    }
    let saved = save(place.dir, &backup);
    result?;
    // A started export is found again by its folder. A date that was not kept would be forgotten.
    match (answer, saved) {
        (Answer::Hour | Answer::Skip, Err(e)) => Err(format!("This could not be saved. ({e})")),
        _ => Ok(()),
    }
}

pub fn view(place: &Place, asking: &Option<Ask>) -> View {
    let stored = load(place.dir);
    let state = match &stored {
        Stored::On(_) => "on",
        Stored::Off => "off",
        Stored::Damaged => "damaged",
    };
    let mut backup = match stored {
        Stored::On(backup) => Some(backup),
        _ => None,
    };
    if let Some(backup) = &mut backup {
        // An export that ended since the last look does not run. The next look saves and tells it.
        let ended = backup
            .job
            .as_ref()
            .is_some_and(|job| fusion_export::has_ended(place.home, &job.id));
        if ended {
            backup.follow(place);
        }
    }
    let running = matches!(place.readiness(), Readiness::Busy | Readiness::Ours);
    let offer = fusion_export::last_finished(place.home, &|folder| place.is_there(folder))
        .filter(|finished| {
            !running
                && finished.ended.is_whole()
                && finished.output_dir.is_absolute()
                && backup
                    .as_ref()
                    .is_none_or(|backup| backup.output_dir != finished.output_dir)
        })
        .map(|finished| finished.id);
    let phase = backup.as_ref().map(|backup| backup.phase(place));
    View {
        state,
        phase,
        every: backup.as_ref().map(|b| b.every),
        start_by_itself: backup.as_ref().is_some_and(|b| b.start_by_itself),
        next: backup.as_ref().map(|b| b.next),
        later: backup.as_ref().and_then(|b| b.later),
        starts: asking
            .filter(|_| phase == Some(Phase::Asking))
            .and_then(|ask| ask.starts),
        last: backup.as_ref().and_then(|b| b.last.clone()),
        output_dir: backup.map(|b| b.output_dir.display().to_string()),
        offer,
    }
}

/// The add-in's own time counts, so that an export that ended while the app was closed does not
/// move the next date. A time ahead of the clock is not one.
fn last_of(ended: Ended, now: u64) -> Last {
    Last {
        at: ended.at.filter(|at| *at <= now).unwrap_or(now),
        outcome: ended.outcome,
        reason: ended.reason,
    }
}

impl FusionBackup {
    /// A time further ahead than it can be means that the clock was set back: count from now.
    fn correct(&mut self, now: u64) {
        let latest = next_after(self.every, now);
        if self.next > latest.saturating_add(DAY) {
            self.next = latest;
        }
        self.later = self.later.map(|later| later.min(now + HOUR));
    }

    /// However many dates passed while the computer was off, this is one backup: its end sets the
    /// next date. Never within an hour of the last end, like the Onshape backup.
    fn due(&self, now: u64) -> bool {
        now >= self.next
            && self
                .last
                .as_ref()
                .is_none_or(|last| now.abs_diff(last.at) >= HOUR)
    }

    fn phase(&self, place: &Place) -> Phase {
        let now = place.seconds();
        if self.job.is_some() {
            return if self.waits_for_folder(place) {
                Phase::NoFolder
            } else {
                Phase::Running
            };
        }
        if !self.due(now) {
            return Phase::NotDue;
        }
        if self.later.is_some_and(|later| now < later) {
            return Phase::Later;
        }
        if !place.is_there(&self.output_dir) {
            return Phase::NoFolder;
        }
        match place.readiness() {
            Readiness::Ready => Phase::Asking,
            Readiness::Off => Phase::Closed,
            Readiness::Busy | Readiness::Ours => Phase::Busy,
            Readiness::Unclear => Phase::Unclear,
            Readiness::TooOld => Phase::TooOld,
        }
    }

    /// Fusion has ended the export, but whether it could read everything is in a file in the
    /// folder, which cannot be read now.
    fn waits_for_folder(&self, place: &Place) -> bool {
        self.job
            .as_ref()
            .is_some_and(|job| fusion_export::end_is_in_folder(place.home, &job.id))
            && !place.is_there(&self.output_dir)
    }

    fn look(&mut self, place: &Place, asking: &mut Option<Ask>) -> Option<Event> {
        let now = place.seconds();
        self.correct(now);
        if let Some(ended) = self.follow(place) {
            *asking = None;
            return Some(ended);
        }
        let phase = self.phase(place);
        match phase {
            Phase::Asking => return self.ask(place, asking),
            // The message stays as it is until more is known.
            Phase::Unclear => return None,
            _ => *asking = None,
        }
        // A backup that has just ended is not due again: the window shows what it waits for.
        let due = self
            .job
            .as_ref()
            .is_none_or(|job| self.due(now) && now.abs_diff(job.since) >= DAY);
        let remind = matches!(phase, Phase::Closed | Phase::TooOld | Phase::NoFolder)
            && due
            && self.reminded.is_none_or(|at| now.abs_diff(at) >= DAY);
        if !remind {
            return None;
        }
        self.reminded = Some(now);
        Some(Event::Remind(phase))
    }

    /// Show the message, or start when its time is over.
    fn ask(&mut self, place: &Place, asking: &mut Option<Ask>) -> Option<Event> {
        let now = place.seconds();
        let before = *asking;
        let shown = before.filter(|ask| now >= ask.seen && now - ask.seen <= GAP);
        let starts = shown.and_then(|ask| ask.starts);
        if starts.is_some_and(|starts| now >= starts) {
            *asking = None;
            return Some(match self.start(place) {
                Ok(()) => Event::Started,
                Err(reason) => {
                    // Not the same notification every ten minutes.
                    self.later = Some(now + HOUR);
                    Event::NotStarted(reason)
                }
            });
        }
        // Settings that cannot be saved would forget the start and its end, and Fusion would be
        // taken again and again. So nothing starts by itself then. Once they can be saved again,
        // the ten minutes begin.
        let new_minutes = self.start_by_itself && starts.is_none() && save(place.dir, self).is_ok();
        let starts = starts.or(new_minutes.then_some(now + NOTICE));
        // One notification for a message, and one more for each day that it waits. Ten new minutes
        // before a start are always told.
        let tell = new_minutes || before.is_none_or(|ask| now.abs_diff(ask.told) >= DAY);
        *asking = Some(Ask {
            starts,
            seen: now,
            told: before.filter(|_| !tell).map_or(now, |ask| ask.told),
        });
        tell.then_some(Event::Ask {
            by_itself: starts.is_some(),
        })
    }

    fn answer(&mut self, place: &Place, answer: Answer) -> Result<(), String> {
        if self.waits_for_folder(place) {
            (place.folder)(&self.output_dir).ok_or(NO_ANSWER)??;
        }
        if self.job.is_some() {
            return Err(RUNNING.into());
        }
        let now = place.seconds();
        match answer {
            Answer::Start => return self.start(place),
            Answer::Hour => self.later = Some(now + HOUR),
            Answer::Skip => {
                self.next = next_after(self.every, now);
                self.later = None;
                self.reminded = None;
            }
        }
        Ok(())
    }

    fn start(&mut self, place: &Place) -> Result<(), String> {
        // Fusion would create the folder, also where a drive is missing. Into an empty one it would
        // export everything again, maybe onto the wrong disk.
        (place.folder)(&self.output_dir).ok_or(NO_ANSWER)??;
        match place.readiness() {
            Readiness::Ready => {}
            Readiness::Off => return Err(NOT_ON.into()),
            Readiness::Busy | Readiness::Ours => return Err(BUSY.into()),
            Readiness::Unclear => return Err(WAKING.into()),
            Readiness::TooOld => return Err(TOO_OLD.into()),
        }
        let id = fusion_export::start_at(
            place.home,
            place.installed,
            &self.output_dir,
            place.now,
            place.alive,
        )?;
        self.begin(id, place.seconds());
        Ok(())
    }

    fn begin(&mut self, id: String, now: u64) {
        self.job = Some(Job { id, since: now });
        self.later = None;
        self.reminded = None;
    }

    /// Note how the export of this backup ended. Any export that Lifeboat started into the same
    /// folder is one, as for Onshape.
    fn follow(&mut self, place: &Place) -> Option<Event> {
        let now = place.seconds();
        let Some(job) = self.job.clone() else {
            let id =
                fusion_export::running_into(place.home, &self.output_dir, place.now, place.alive)?;
            self.begin(id, now);
            return None;
        };
        // The folder is asked again at the next look, so that no backup counts as complete without
        // it.
        if self.waits_for_folder(place) {
            return None;
        }
        let nothing_saved = Ended {
            outcome: Outcome::Stopped,
            reason: None,
            at: None,
        };
        let ended = match fusion_export::job_at(place.home, &job.id, place.now, place.alive) {
            JobState::Running => return None,
            JobState::Waiting => {
                let closed = place.readiness() == Readiness::Off;
                let too_long = now.abs_diff(job.since) >= TAKEN_WITHIN;
                if closed || too_long {
                    fusion_export::withdraw(place.home, &job.id);
                    self.job = None;
                    self.next = self.next.min(now);
                    self.later = too_long.then_some(now + HOUR);
                }
                return None;
            }
            // The add-in writes a status within moments. One that stays like this is damaged.
            JobState::Unclear if now.abs_diff(job.since) < TAKEN_WITHIN => return None,
            JobState::Gone => nothing_saved,
            JobState::Lost | JobState::Unclear => Ended {
                outcome: Outcome::Failed,
                reason: Some(LOST.into()),
                at: None,
            },
            JobState::Ended(ended) => ended,
        };
        let last = last_of(ended, now);
        self.job = None;
        self.next = next_after(self.every, last.at);
        self.last = Some(last.clone());
        Some(Event::Ended {
            ran: last.at.saturating_sub(job.since),
            last,
        })
    }
}
