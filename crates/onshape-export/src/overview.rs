//! What a window needs to answer "where is my export?": the plan, the place in it, the time left,
//! and what it is waiting for. Built from the run itself, sent as one snapshot.
use crate::Event;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, time::Duration};

/// Documents to finish before the time left is worked out.
const ENOUGH: usize = 25;
/// Shapes to save before their time left is worked out.
const SHAPES_ENOUGH: usize = 10;
/// STEP files in a day, while the account's own number is not known: measured on one account. One
/// that gave out more than this without a refusal has no such limit.
const STEPS_A_DAY: u64 = 90;
/// The same for the histories of Part Studios.
const HISTORIES_A_DAY: u64 = 100;
/// The number above for a kind of [`Limit`]. Assemblies share theirs with the STEP files.
pub(crate) fn usual_a_day(kind: &str) -> Option<u64> {
    match kind {
        "step" | "assembly" => Some(STEPS_A_DAY),
        "features" => Some(HISTORIES_A_DAY),
        _ => None,
    }
}
/// Hours a break takes at least, as long as none was measured. The shortest one seen in a real
/// account was a little under five hours.
const BREAK_AT_LEAST: f64 = 5.0;
/// A limit whose highest number is lower than this does not show how long the histories take.
const COUNTS: u64 = 20;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Place {
    pub n: usize,
    pub total: usize,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Wait {
    /// `onshape` (a limit), `network` (no connection, or Onshape is not available), `list`,
    /// `refused`, `held` (another program on this computer holds the export), or, about the output
    /// folder, `disk_full`, `disk_gone` (it is not there), or `disk_unwritable`.
    pub kind: String,
    /// When it began, in milliseconds since 1970.
    pub since: u64,
    /// The reason that program gave.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When it is tried again. Absent for a new try every minute.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// How many tabs Onshape allowed before the first long break.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub per_round: Option<usize>,
}

/// What is done right now. The window counts the seconds itself. Times are milliseconds since 1970.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Now {
    /// `sign_in`, `connect`, `list`, `document`, `tabs`, `geometry`, `file`, or `make_` or `load_`
    /// with `step`, `assembly`, or `drawing`.
    pub doing: &'static str,
    /// When this work began, over all its tries.
    pub since: u64,
    /// When anything last arrived.
    pub heard: u64,
    pub answered: bool,
    pub bytes: u64,
    pub attempt: u32,
    pub attempts: u32,
    /// When a request without an answer is given up.
    pub gives_up: Option<u64>,
    /// The last try failed, and the next one is at this time.
    pub retry_at: Option<u64>,
    /// Documents found so far, while the list is read.
    pub found: Option<usize>,
}

/// Milliseconds since 1970.
pub(crate) fn millis(at: std::time::SystemTime) -> u64 {
    at.duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LastSaved {
    pub name: String,
    pub at: u64,
}

/// One line of what happened.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Happened {
    pub at: u64,
    /// `saved`, `shape` (saved, its history follows), `failed`, `waited`, `tried_again`, `sign_in_needed`, `signed_in`, or
    /// `browser_opened`.
    pub what: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// How long a wait took.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u64>,
    /// The kind of a wait, or the reason of a failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Lines of what happened that are kept.
const HAPPENED: usize = 20;

/// The check of the saved files at the end.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Check {
    /// Tabs looked at, and tabs to look at.
    pub n: usize,
    pub total: usize,
    /// Files looked at, and how many of them were not right.
    pub files: usize,
    pub not_right: usize,
}

/// Hours left, as a range.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct TimeLeft {
    pub low_hours: f64,
    pub high_hours: f64,
    pub mostly_waiting: bool,
    /// The length of Onshape's breaks is not measured yet, so the two ends are far apart.
    pub rough: bool,
}

impl TimeLeft {
    /// Not later than another time, when there is one.
    fn at_most(mut self, other: Option<Self>) -> Self {
        if let Some(other) = other {
            self.low_hours = self.low_hours.min(other.low_hours);
            self.high_hours = self.high_hours.min(other.high_hours);
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Document {
    pub name: String,
    /// `later`, `now`, `shape` (every shape is saved, histories are missing), `saved`, `skipped`
    /// (saved by an earlier run), or `failed`.
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Its tabs whose STEP file goes only up to their end mark, in words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_mark: Option<String>,
}

/// A tab of the current document.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Tab {
    /// The tab's id and its workspace, only to find it again.
    #[serde(skip)]
    pub id: String,
    pub name: String,
    /// As in [`Document`].
    pub state: &'static str,
    /// `part_studio`, `assembly`, `drawing`, or `file`.
    pub kind: &'static str,
    /// The shape of this Part Studio is saved, its history not yet.
    pub shape: bool,
}

/// The first round of an export that saves the shapes before the histories.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Shapes {
    /// Documents of which every shape is saved.
    pub saved: usize,
    pub total: usize,
    /// All shapes are through, and the histories are being saved.
    pub done: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eta: Option<TimeLeft>,
}

/// What is left of one of Onshape's limits.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Limit {
    /// `features`, `featurescript`, `body_details`, `sketches`, `step`, `assembly`, or `drawing`.
    pub kind: &'static str,
    /// None: Onshape has not told it today, and a number of an earlier day says nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<u64>,
    /// For files, whose number left is that of a minute: how many were made on this day, which began
    /// with the first of them. Assemblies and STEP files are counted together.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub made: Option<u64>,
    /// Out of about how many.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub made_of: Option<u64>,
    /// When `left` and `made` are those of an earlier day, in milliseconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub known_until: Option<u64>,
    /// The highest number seen.
    pub highest: u64,
    /// It ran low, and the export waits until it is back.
    pub waiting: bool,
    /// Since when it is low, in milliseconds since 1970, also from before a restart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub low_since: Option<u64>,
    /// When it should be back, in milliseconds since 1970. Only from lengths that were measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub back_at: Option<u64>,
    /// Nothing of this kind is asked for before `back_at`: Onshape's number for a day is used up.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub used_up: bool,
    /// About how many Onshape gives out in a day, once a day has shown it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub per_day: Option<u64>,
    /// How many the export asks for in a day: a part of `per_day`, or the safe number after a
    /// refusal. Without either, the most that came in a day, when that is more than usual.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub a_day: Option<u64>,
    /// Onshape refused this kind for hours in the last days, so it does have such a number.
    #[serde(skip)]
    pub refused: bool,
    /// How long it takes to come back, once two waits agree.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub learned_seconds: Option<u64>,
    /// The last break took more than the first and at most the second number of seconds.
    #[serde(skip)]
    pub last_wait: Option<(u64, u64)>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Overview {
    /// `running`, `waiting`, `sign_in`, or `finished`.
    pub state: &'static str,
    /// `sign_in`, `count`, `save`, `check`, or `done`.
    pub step: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<Check>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<Place>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<Place>,
    pub saved: usize,
    pub skipped: usize,
    pub failed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eta: Option<TimeLeft>,
    /// When the hours in all times left were worked out, in milliseconds since 1970: they count from
    /// then, not from when the page is drawn.
    pub eta_at: u64,
    /// Until every document has at least one shape and one history. It comes when that takes days,
    /// or a limit a day was seen, and clearly less time than everything. Then it stays until every
    /// document has both.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub each_document: Option<TimeLeft>,
    pub eta_after: usize,
    /// Enough documents are done, but the limit's break has not been seen yet.
    pub eta_after_break: bool,
    /// Somebody signed in with another account than the one the export began with.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub other_account: bool,
    /// The sign-in is missing, and why CAD Lifeboat did not do it by itself: `not_saved`,
    /// `not_taken`, or `elsewhere`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sign_in_note: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait: Option<Wait>,
    /// Long breaks for Onshape since the export was started or carried on last.
    pub waits: usize,
    /// When the first of them began, in milliseconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waits_since: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_saved: Option<LastSaved>,
    /// Newest first.
    pub history: Vec<Happened>,
    /// The tabs of the current document.
    pub tabs: Vec<Tab>,
    /// Only when the shapes are saved first. The other counts are of complete documents.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shapes: Option<Shapes>,
    pub limits: Vec<Limit>,
    pub documents: Vec<Document>,
}

/// What a reused history costs beside a new one. It asks for no feature list and no evaluation, but
/// still for about 3 body details, of which Onshape allows 500 for each 100 feature lists.
const REUSED_COSTS: f64 = 0.6;

pub(crate) struct Report<'a> {
    /// Tabs whose history can be taken from an earlier bundle: see [`REUSED_COSTS`].
    reused: std::collections::HashSet<String>,
    view: Overview,
    /// For the times of day. Tests of the counts alone need none.
    clock: Option<&'a dyn crate::Clock>,
    /// The person was asked to sign in and has not done it yet, also while the connection is gone.
    signing_in: bool,
    /// The person is asked now, and the history has no line about it yet.
    asked: bool,
    /// The window shows the day when every document has something.
    each_shown: bool,
    items: Vec<Tally>,
    /// Where each document is in the list, by its id.
    places: HashMap<String, usize>,
    current: usize,
    current_tab: String,
    started: Option<Duration>,
    waiting_since: Option<Duration>,
    waited: Duration,
    /// Signed out, held, or paused by the person: that says nothing about the speed.
    away_since: Option<Duration>,
    away: Duration,
    worked_items: usize,
    per_round: Option<usize>,
    /// How long the last break takes, when that was learned.
    period: Option<Duration>,
    /// The most items between two breaks, and the items done at the last one.
    round: usize,
    at_break: usize,
    /// Long breaks in the current round.
    breaks: usize,
    sent: Option<Duration>,
    /// The history has lines that were not kept for the next start yet.
    unkept: bool,
    /// When the current wait began, in milliseconds since 1970.
    wait_began: u64,
    /// Shapes saved by this run, and when the first of them was begun.
    worked_shapes: usize,
    shapes_started: Option<Duration>,
}

/// A document's tabs: how many are known, done, saved now, and failed.
#[derive(Clone, Default)]
struct Tally {
    total: usize,
    done: usize,
    saved: usize,
    failed: usize,
    /// Its tabs were listed, so the total is known.
    looked: bool,
    tabs: Vec<Tab>,
    /// Every shape in it is saved.
    safe: bool,
}

/// The name of a document from a link, until Onshape has told it.
const UNNAMED: &str = "A document that is not opened yet";

impl Default for Report<'_> {
    fn default() -> Self {
        Self {
            reused: Default::default(),
            view: Overview {
                state: "running",
                step: "sign_in",
                check: None,
                document: None,
                part: None,
                saved: 0,
                skipped: 0,
                failed: 0,
                eta: None,
                eta_at: 0,
                each_document: None,
                eta_after: ENOUGH,
                eta_after_break: false,
                other_account: false,
                sign_in_note: None,
                wait: None,
                waits: 0,
                waits_since: None,
                last_saved: None,
                history: Vec::new(),
                tabs: Vec::new(),
                shapes: None,
                limits: Vec::new(),
                documents: Vec::new(),
            },
            clock: None,
            signing_in: false,
            asked: false,
            each_shown: false,
            items: Vec::new(),
            places: HashMap::new(),
            current: 0,
            current_tab: String::new(),
            started: None,
            waiting_since: None,
            waited: Duration::ZERO,
            away_since: None,
            away: Duration::ZERO,
            worked_items: 0,
            per_round: None,
            period: None,
            round: 0,
            at_break: 0,
            breaks: 0,
            sent: None,
            unkept: false,
            wait_began: 0,
            worked_shapes: 0,
            shapes_started: None,
        }
    }
}

impl<'a> Report<'a> {
    pub fn new(clock: &'a dyn crate::Clock) -> Self {
        Self {
            clock: Some(clock),
            ..Default::default()
        }
    }

    fn at(&self) -> u64 {
        self.clock.map_or(0, |clock| millis(clock.now()))
    }

    fn part_name(&self) -> Option<String> {
        self.view.part.as_ref().map(|part| part.name.clone())
    }

    fn happened(&mut self, what: &'static str, seconds: Option<u64>, detail: Option<String>) {
        let about_item = matches!(what, "saved" | "failed" | "tried_again");
        let line = Happened {
            at: self.at(),
            what: what.to_owned(),
            name: self.part_name().filter(|_| about_item),
            seconds,
            detail,
        };
        let history = &mut self.view.history;
        // Tries of the same thing in a row are one line, with the time of the last.
        if what == "tried_again"
            && history
                .first()
                .is_some_and(|last| last.what.as_str() == what && last.name == line.name)
        {
            history.remove(0);
        }
        history.insert(0, line);
        history.truncate(HAPPENED);
        self.unkept = true;
    }

    /// What an earlier run of this export had kept.
    pub fn happened_before(&mut self, lines: Vec<Happened>) {
        self.view.history.extend(lines);
        self.view.history.truncate(HAPPENED);
    }

    /// The history, when it changed since the last call.
    pub fn new_lines(&mut self) -> Option<Vec<Happened>> {
        std::mem::take(&mut self.unkept).then(|| self.view.history.clone())
    }

    /// The history of this tab can be taken from an earlier bundle.
    pub(crate) fn reused(&mut self, tab: String) {
        self.reused.insert(tab);
    }

    pub fn shapes_first(&mut self) {
        self.view.shapes = Some(Shapes {
            saved: 0,
            total: 0,
            done: false,
            eta: None,
        });
    }

    /// The first round is through: the time left is now that of the histories.
    pub fn histories(&mut self, now: Duration) {
        if let Some(shapes) = &mut self.view.shapes {
            (shapes.done, shapes.eta) = (true, None);
        }
        self.started = Some(now);
        self.waited = Duration::ZERO;
        self.away = Duration::ZERO;
        // Breaks of the first round say nothing about those of the histories.
        self.worked_items = 0;
        self.at_break = 0;
        self.breaks = 0;
        self.round = 0;
        self.period = None;
        self.per_round = None;
        self.time_left(now);
    }

    /// The shape of a Part Studio: saved now, saved before, or failed. Its history follows later.
    pub fn shape_done(
        &mut self,
        document: usize,
        id: &str,
        result: Result<bool, String>,
        now: Duration,
    ) {
        let saved = result.is_ok();
        if result == Ok(true) {
            let at = self.at();
            self.view.last_saved = self.part_name().map(|name| LastSaved { name, at });
            self.happened("shape", None, None);
            self.worked_shapes += 1;
        }
        self.current_tab.clear();
        if let Some(tab) = self.items[document].tabs.iter_mut().find(|t| t.id == id) {
            (tab.state, tab.shape) = ("later", saved);
        }
        // Nothing is done in it until its next tab.
        self.set(document, "later");
        self.settle(document);
        self.time_left(now);
    }

    pub fn tried_again(&mut self) {
        self.happened("tried_again", None, None);
    }

    /// The person is asked to sign in. The wait for it, which can be told several times, follows.
    pub fn asked_to_sign_in(&mut self) {
        self.asked = true;
    }

    pub fn browser_opened(&mut self) {
        self.happened("browser_opened", None, None);
    }

    pub fn counting(&mut self) {
        self.view.step = "count";
    }

    /// The place of a document in the list, adding it when it is new. Its tabs are found later.
    pub fn document(&mut self, id: &str, name: Option<&str>) -> usize {
        if let Some(&place) = self.places.get(id) {
            if let Some(name) = name {
                name.clone_into(&mut self.view.documents[place].name);
            }
            return place;
        }
        let place = self.items.len();
        self.places.insert(id.to_owned(), place);
        self.view.documents.push(Document {
            name: name.unwrap_or(UNNAMED).to_owned(),
            state: "later",
            reason: None,
            end_mark: None,
        });
        self.items.push(Tally::default());
        self.view.document.get_or_insert_with(Place::default).total = self.items.len();
        place
    }

    /// One more tab of this document is to be saved.
    pub fn tab_found(&mut self, document: usize, tab: Tab) {
        self.items[document].total += 1;
        self.items[document].tabs.push(tab);
        self.settle(document);
    }

    /// The tabs of this document were listed.
    pub fn looked(&mut self, document: usize) {
        self.items[document].looked = true;
        self.settle(document);
    }

    /// The document, or a part of it, could not be listed.
    pub fn document_failed(&mut self, document: usize, reason: &str) {
        self.items[document].failed += 1;
        self.items[document].looked = true;
        self.view.documents[document]
            .reason
            .get_or_insert_with(|| reason.to_owned());
        self.settle(document);
    }

    fn set_tab(&mut self, document: usize, id: &str, state: &'static str) {
        let tabs = &mut self.items[document].tabs;
        if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == id) {
            tab.state = state;
        }
    }

    pub fn limits(&mut self, limits: Vec<Limit>) {
        self.view.limits = limits;
    }

    pub fn item(&mut self, document: usize, id: &str, name: &str, now: Duration) {
        self.set_tab(document, id, "now");
        id.clone_into(&mut self.current_tab);
        if self.started.is_none() {
            self.away = Duration::ZERO;
        }
        self.started.get_or_insert(now);
        self.shapes_started.get_or_insert(now);
        self.view.step = "save";
        // Drawings are saved last, so a document can be left before it is done.
        let before = std::mem::replace(&mut self.current, document);
        if before != document {
            self.settle(before);
        }
        let Tally { total, done, .. } = self.items[document];
        self.set(document, "now");
        self.view.document = Some(Place {
            n: document + 1,
            total: self.items.len(),
            name: self.view.documents[document].name.clone(),
        });
        // In the first of two rounds nothing is done yet: there it is the place in the list.
        let listed = self.items[document]
            .tabs
            .iter()
            .position(|tab| tab.id == id);
        let n = listed
            .filter(|_| self.view.shapes.is_some())
            .unwrap_or(done)
            + 1;
        self.view.part = Some(Place {
            n,
            total,
            name: name.to_owned(),
        });
    }

    /// The current item is done: `saved`, `skipped`, or failed with its reason.
    pub fn item_done(&mut self, result: Result<bool, &str>, now: Duration) {
        match result {
            Ok(true) => {
                let at = self.at();
                self.view.last_saved = self.part_name().map(|name| LastSaved { name, at });
                self.happened("saved", None, None);
            }
            Ok(false) => {}
            Err(reason) => self.happened("failed", None, Some(reason.to_owned())),
        }
        self.finish_item(result, now);
    }

    /// The STEP file of the current item, just done, goes only up to its end mark.
    pub fn end_mark(&mut self, tab: &str, text: &str) {
        let document = &mut self.view.documents[self.current];
        let line = format!("{tab}: {text}");
        match &mut document.end_mark {
            Some(lines) if lines.contains(&line) => {}
            Some(lines) => {
                lines.push(' ');
                lines.push_str(&line);
            }
            None => document.end_mark = Some(line),
        }
    }

    /// The current item is done and had nothing to write, so no file is named as saved.
    pub fn item_empty(&mut self, now: Duration) {
        self.finish_item(Ok(true), now);
    }

    fn finish_item(&mut self, result: Result<bool, &str>, now: Duration) {
        let id = std::mem::take(&mut self.current_tab);
        let state = match result {
            Ok(true) => "saved",
            Ok(false) => "skipped",
            Err(_) => "failed",
        };
        self.set_tab(self.current, &id, state);
        let tally = &mut self.items[self.current];
        tally.done += 1;
        match result {
            Ok(new) => tally.saved += usize::from(new),
            Err(reason) => {
                tally.failed += 1;
                self.view.documents[self.current]
                    .reason
                    .get_or_insert_with(|| reason.to_owned());
            }
        }
        if result != Ok(false) {
            self.worked_items += 1;
        }
        self.settle(self.current);
        self.time_left(now);
    }

    /// The saved files are being checked.
    pub fn checking(&mut self, n: usize, total: usize, files: usize, not_right: usize) {
        self.view.step = "check";
        self.view.part = None;
        self.view.eta = None;
        self.view.each_document = None;
        self.each_shown = false;
        self.view.eta_after_break = false;
        self.view.check = Some(Check {
            n,
            total,
            files,
            not_right,
        });
    }

    /// A tab that was done is to be saved again. `new`: this run had saved it.
    pub fn item_again(&mut self, document: usize, id: &str, new: bool) {
        self.set_tab(document, id, "later");
        let tally = &mut self.items[document];
        tally.done = tally.done.saturating_sub(1);
        tally.saved = tally.saved.saturating_sub(usize::from(new));
        self.settle(document);
    }

    /// A tab that was done turns out to have failed.
    pub fn item_lost(&mut self, document: usize, id: &str, new: bool, reason: &str) {
        self.set_tab(document, id, "failed");
        let tally = &mut self.items[document];
        tally.saved = tally.saved.saturating_sub(usize::from(new));
        tally.failed += 1;
        self.view.documents[document]
            .reason
            .get_or_insert_with(|| reason.to_owned());
        self.settle(document);
    }

    /// The state of a document from its tabs.
    fn settle(&mut self, document: usize) {
        let Some(tally) = self.items.get(document) else {
            return;
        };
        // One that could not be listed has no tabs, and nothing of it is safe.
        let safe = tally.looked
            && (tally.failed == 0 || !tally.tabs.is_empty())
            && tally.tabs.iter().all(|tab| {
                tab.shape || tab.kind == "drawing" || matches!(tab.state, "saved" | "skipped")
            });
        let state = if tally.looked && tally.done >= tally.total {
            if tally.failed > 0 {
                "failed"
            } else if tally.saved > 0 || tally.total == 0 {
                "saved"
            } else {
                "skipped"
            }
        } else if document == self.current && self.view.documents[document].state == "now" {
            "now"
        } else if safe && self.view.shapes.is_some() {
            "shape"
        } else {
            "later"
        };
        let total = self.items.len();
        let before = std::mem::replace(&mut self.items[document].safe, safe);
        if let Some(shapes) = &mut self.view.shapes {
            shapes.saved = shapes.saved + usize::from(safe) - usize::from(before);
            shapes.total = total;
        }
        self.set(document, state);
    }

    /// Changes a document's state and the counts with it.
    fn set(&mut self, document: usize, state: &'static str) {
        let before = std::mem::replace(&mut self.view.documents[document].state, state);
        if before == state {
            return;
        }
        if let Some(count) = self.count_of(before) {
            *count = count.saturating_sub(1);
        }
        if let Some(count) = self.count_of(state) {
            *count += 1;
        }
    }

    fn count_of(&mut self, state: &str) -> Option<&mut usize> {
        match state {
            "saved" => Some(&mut self.view.saved),
            "skipped" => Some(&mut self.view.skipped),
            "failed" => Some(&mut self.view.failed),
            _ => None,
        }
    }

    fn time_left(&mut self, now: Duration) {
        self.shapes_left(now);
        // While the shapes are saved, the speed says nothing about the histories.
        if self.view.shapes.as_ref().is_some_and(|s| !s.done) {
            self.view.eta = None;
        } else {
            self.own_speed(now);
        }
        if self.view.eta.is_none() {
            self.view.eta = self.rough();
            // Both go on side by side: the slower one decides.
            let shapes = self.view.shapes.as_ref().and_then(|shapes| shapes.eta);
            let shapes = shapes.filter(|shapes| shapes.mostly_waiting);
            if shapes.is_some() || self.histories_need_days() {
                for time in [shapes, self.histories_by_day()].into_iter().flatten() {
                    let all = self.view.eta.get_or_insert(time);
                    all.low_hours = all.low_hours.max(time.low_hours);
                    all.high_hours = all.high_hours.max(time.high_hours);
                    all.rough |= time.rough && time.high_hours >= all.high_hours;
                }
            }
            self.view.eta_after_break &= self.view.eta.is_none();
        }
        self.view.each_document = self.each_document();
        self.each_shown = self.view.each_document.is_some();
        self.view.eta_at = self.at();
    }

    /// Onshape has shown that it gives out only so many of this kind in a day.
    fn counted(&self, kind: &str) -> bool {
        let mut limits = self.view.limits.iter();
        limits.any(|limit| {
            limit.kind == kind && (limit.per_day.is_some() || limit.used_up || limit.refused)
        })
    }

    /// The shapes are through, and Onshape counts the histories by the day: it refused them, or it
    /// refused the shapes and never gave out more histories than usual.
    fn histories_need_days(&self) -> bool {
        let mut limits = self.view.limits.iter();
        let many = limits.any(|limit| limit.kind == "features" && limit.a_day.is_some());
        self.view.shapes.as_ref().is_some_and(|shapes| shapes.done)
            && (self.counted("features") || self.counted("step") && !many)
    }

    /// The time for the histories in an export of days, when Onshape gives out only so many in a day.
    /// None when they fit into a day, or when only the breaks between them are known.
    fn histories_by_day(&self) -> Option<TimeLeft> {
        let mut limits = self.view.limits.iter();
        let limit = limits.find(|limit| limit.kind == "features");
        if limit.is_some_and(|limit| limit.learned_seconds.is_some() && limit.per_day.is_none()) {
            return None;
        }
        let left = self.histories_ahead();
        let time = self.by_day("features", left)?;
        (time.high_hours > 24.0).then_some(time)
    }

    /// Until every document has one shape and one history: those come before any second one.
    fn each_document(&self) -> Option<TimeLeft> {
        let all_shapes = self.view.shapes.as_ref()?.eta;
        let all = self.view.eta;
        let through = |tab: &Tab| matches!(tab.state, "saved" | "skipped");
        let without = |kinds: &[&str], has: &dyn Fn(&Tab) -> bool| {
            let missing = self.items.iter().filter(|tally| {
                let mut tabs = tally.tabs.iter().filter(|tab| kinds.contains(&tab.kind));
                let open = tabs.clone().any(|tab| tab.state != "failed");
                !tally.looked || open && !tabs.any(has)
            });
            missing.count() as f64
        };
        let shapes = without(&["part_studio", "assembly"], &|tab| {
            tab.shape || through(tab)
        });
        let histories = without(&["part_studio"], &through);
        let ends = [
            // The first ones take no longer than all of them.
            self.by_day("step", shapes)
                .map(|time| time.at_most(all_shapes)),
            self.first_histories(histories),
        ];
        let time = ends
            .into_iter()
            .flatten()
            .max_by(|a, b| a.high_hours.total_cmp(&b.high_hours))?
            .at_most(all);
        // After a restart it is not known whether the window had shown it, so a limit that was seen
        // is enough, also on the last day.
        let days = time.high_hours > 24.0 || self.counted("step") || self.counted("features");
        let sooner =
            all.is_some_and(|all| all.mostly_waiting && time.high_hours + 24.0 < all.high_hours);
        (self.each_shown || days && sooner).then_some(time)
    }

    /// The time for one history of each of `left` documents.
    fn first_histories(&self, left: f64) -> Option<TimeLeft> {
        let mut limits = self.view.limits.iter();
        let breaks = limits.find(|limit| {
            limit.kind == "features"
                && limit.per_day.is_none()
                && limit.learned_seconds.is_some()
                && limit.highest >= COUNTS
        });
        if breaks.is_none() {
            return self.by_day("features", left);
        }
        // The breaks are known: Onshape does not count these by the day.
        let soon = TimeLeft {
            low_hours: 0.0,
            high_hours: 24.0,
            mostly_waiting: false,
            rough: false,
        };
        (left > 0.0).then(|| self.by_breaks(left).unwrap_or(soon))
    }

    /// The time for `left` files of a kind that Onshape counts by the day. None when nothing is left.
    fn by_day(&self, kind: &str, left: f64) -> Option<TimeLeft> {
        let limit = self.view.limits.iter().find(|limit| limit.kind == kind);
        let known = limit.and_then(|limit| limit.per_day).filter(|all| *all > 0);
        let each = limit
            .and_then(|limit| limit.a_day)
            .or_else(|| usual_a_day(kind))?;
        let days = (left / each.max(1) as f64).ceil();
        let back = limit.filter(|l| l.used_up).and_then(|l| l.back_at);
        let begins = back.map_or(0.0, |at| at.saturating_sub(self.at()) as f64 / 3_600_000.0);
        (left > 0.0).then_some(TimeLeft {
            low_hours: begins + (days - 1.0) * 24.0,
            high_hours: begins + days * 24.0,
            mostly_waiting: true,
            rough: known.is_none(),
        })
    }

    /// From this run's own speed, breaks included. Tabs saved by an earlier run take no time, so
    /// they do not count as speed; whether the ones ahead are saved already is not known. A
    /// document that was not looked at yet counts as many tabs as the others have on average.
    fn own_speed(&mut self, now: Duration) {
        let begun = self
            .items
            .iter()
            .filter(|t| t.done > 0 || t.failed > 0)
            .count();
        let looked = self.items.iter().filter(|t| t.looked).count();
        let known: usize = self
            .items
            .iter()
            .filter(|t| t.looked)
            .map(|t| t.total)
            .sum();
        let unlooked = self.items.len() - looked;
        let ahead = (known * unlooked).checked_div(looked).unwrap_or_default();
        let left = ahead
            + self
                .items
                .iter()
                .map(|t| t.total.saturating_sub(t.done))
                .sum::<usize>();
        let elapsed = self.elapsed(self.started, now);
        self.view.eta = None;
        self.view.eta_after_break = false;
        if begun < ENOUGH || self.worked_items == 0 || left == 0 {
            return;
        }
        // Without a break so far, its length would be missing from the answer. A run that is
        // short enough to end before one needs no guess.
        if self.breaks == 0 && left > self.worked_items {
            self.view.eta_after_break = true;
            return;
        }
        let each = |time: Duration| time.as_secs_f64() / 3600.0 / self.worked_items as f64;
        let (low, high, mostly_waiting) = match self.period {
            // The breaks ahead take as long as learned: one more may or may not be needed.
            Some(period) if self.round > 0 => {
                let work = each(elapsed.saturating_sub(self.waited)) * left as f64;
                let breaks = (left / self.round) as f64 * period.as_secs_f64() / 3600.0;
                let one = period.as_secs_f64() / 3600.0;
                (work + breaks, work + breaks + one, breaks > work)
            }
            _ => {
                let hours = each(elapsed) * left as f64;
                (hours, hours, self.waited * 2 > elapsed)
            }
        };
        self.view.eta = Some(TimeLeft {
            low_hours: low * 0.75,
            high_hours: high * 1.35,
            mostly_waiting,
            rough: false,
        });
    }

    /// The time since then that the export could work in.
    fn elapsed(&self, since: Option<Duration>, now: Duration) -> Duration {
        let away = self
            .away_since
            .map_or(Duration::ZERO, |at| now.saturating_sub(at));
        now.saturating_sub(since.unwrap_or(now))
            .saturating_sub(self.away + away)
    }

    /// The person had paused the export for this long.
    pub fn idle(&mut self, time: Duration, now: Duration) {
        // A wait for the sign-in counts this time itself.
        if self.away_since.is_none() {
            self.away += time;
        }
        self.time_left(now);
    }

    fn part_studios(&self, open: impl Fn(&Tab) -> bool) -> f64 {
        self.tabs_ahead("part_studio", open)
    }

    /// How many tabs of this kind for which `open` is true are ahead. A document that was not
    /// looked at yet counts as many as the others have on average.
    fn tabs_ahead(&self, kind: &str, open: impl Fn(&Tab) -> bool) -> f64 {
        let studios = |t: &Tally| t.tabs.iter().filter(|t| t.kind == kind).count();
        let looked = self.items.iter().filter(|t| t.looked);
        let (count, known) = looked.fold((0, 0), |(n, sum), t| (n + 1, sum + studios(t)));
        let listed = self.items.iter().flat_map(|t| &t.tabs);
        let open = listed.filter(|tab| tab.kind == kind && open(tab)).count();
        let each = known as f64 / f64::from(count.max(1));
        open as f64 + each * (self.items.len() - count as usize) as f64
    }

    /// The time left for the shapes, from their own speed.
    fn shapes_left(&mut self, now: Duration) {
        let left = self
            .part_studios(|tab| !tab.shape && !matches!(tab.state, "saved" | "skipped" | "failed"));
        let enough = self.worked_shapes >= SHAPES_ENOUGH;
        let elapsed = self.elapsed(self.shapes_started, now);
        let each = elapsed.as_secs_f64() / 3600.0 / self.worked_shapes.max(1) as f64;
        if let Some(shapes) = self.view.shapes.as_mut().filter(|shapes| !shapes.done) {
            shapes.eta = enough.then_some(TimeLeft {
                low_hours: each * left * 0.75,
                high_hours: each * left * 1.35,
                mostly_waiting: false,
                rough: false,
            });
        }
        // Onshape counts the files of assemblies in the same day.
        let assemblies = self.tabs_ahead("assembly", |tab| {
            !matches!(tab.state, "saved" | "skipped" | "failed")
        });
        if let Some(time) = self.steps_by_day(left + assemblies) {
            if let Some(shapes) = self.view.shapes.as_mut().filter(|shapes| !shapes.done) {
                shapes.eta = Some(time);
            }
        }
    }

    /// The time for `left` STEP files, of which Onshape gives out only so many in a day. None when
    /// they fit into this day.
    fn steps_by_day(&self, left: f64) -> Option<TimeLeft> {
        let limit = self.view.limits.iter().find(|limit| limit.kind == "step");
        // More than usual came, and Onshape never refused: then it has no such number here.
        let many = self.worked_shapes as u64 > STEPS_A_DAY
            || limit.is_some_and(|limit| limit.a_day.is_some());
        if many && !self.counted("step") {
            return None;
        }
        let waits = limit.is_some_and(|limit| limit.used_up && limit.back_at.is_some());
        let time = self.by_day("step", left)?;
        (waits || time.high_hours > 24.0).then_some(time)
    }

    /// How many histories are ahead. One that is reused costs less.
    fn histories_ahead(&self) -> f64 {
        let open = |tab: &Tab| !matches!(tab.state, "saved" | "skipped" | "failed");
        let tabs = self.items.iter().flat_map(|t| &t.tabs);
        let reused = tabs
            .filter(|tab| open(tab) && self.reused.contains(&tab.id))
            .count();
        self.part_studios(open) - (1.0 - REUSED_COSTS) * reused as f64
    }

    /// The time for the histories from Onshape's limit, while the length of its breaks is not
    /// learned: as long as the only one so far, or, in the first one, between [`BREAK_AT_LEAST`],
    /// or as long as it takes already, and a day.
    fn rough(&self) -> Option<TimeLeft> {
        self.by_breaks(self.histories_ahead())
    }

    /// The same for so many histories.
    fn by_breaks(&self, left: f64) -> Option<TimeLeft> {
        let limit = self.view.limits.iter().find(|l| l.kind == "features")?;
        let round = limit
            .highest
            .saturating_sub(crate::fetch::reserve(limit.highest));
        // A limit that was hardly used does not show how high it is.
        let measured = limit.learned_seconds.map(|s| (s, s)).or(limit.last_wait);
        if limit.highest < COUNTS || !limit.waiting && measured.is_none() {
            return None;
        }
        // Not told today: after a day all of them are back.
        let known = limit.left.unwrap_or(limit.highest);
        let breaks = ((left - known as f64) / round as f64).max(0.0).ceil();
        let low_since = limit.low_since.unwrap_or(u64::MAX);
        let so_far = self.at().saturating_sub(low_since) as f64 / 3_600_000.0;
        let (low, high) = match measured {
            Some((low, high)) => (low as f64 / 3600.0, high as f64 / 3600.0),
            None => (so_far.max(BREAK_AT_LEAST), so_far.max(24.0)),
        };
        (breaks > 0.0).then_some(TimeLeft {
            low_hours: breaks * low,
            high_hours: breaks * high,
            mostly_waiting: true,
            rough: limit.learned_seconds.is_none(),
        })
    }

    /// `cause` empty: the wait is over.
    pub fn wait(&mut self, cause: &'static str, until: Option<String>, now: Duration) {
        if let Some(since) = self.waiting_since.take() {
            self.waited += now.saturating_sub(since);
        }
        let away = self.away_since.take();
        if let Some(since) = away {
            self.away += now.saturating_sub(since);
        }
        let at = self.at();
        let mut waited = false;
        if let Some(wait) = self.view.wait.take() {
            waited = true;
            let seconds = at.saturating_sub(self.wait_began) / 1000;
            if seconds >= 5 {
                self.happened("waited", Some(seconds), Some(wait.kind));
            }
        }
        self.view.other_account = cause == "other_account";
        self.view.sign_in_note = cause.strip_prefix("sign_in_");
        // The end of an outage or a hold in between is no sign-in.
        if cause.is_empty() && !waited && std::mem::take(&mut self.signing_in) {
            self.happened("signed_in", None, None);
        }
        self.view.state = "running";
        match cause {
            // The hours that were told before are old by now.
            "" if away.is_some() => self.time_left(now),
            "" => {}
            "sign_in" | "sign_in_not_saved" | "sign_in_not_taken" | "sign_in_elsewhere" => {
                self.view.state = "sign_in";
                self.signing_in = true;
                self.away_since = Some(now);
                if std::mem::take(&mut self.asked) {
                    self.happened("sign_in_needed", None, None);
                }
            }
            "other_account" => {
                self.view.state = "sign_in";
                self.signing_in = true;
                self.away_since = Some(now);
            }
            _ => {
                if cause == "held" {
                    self.away_since = Some(now);
                } else {
                    self.waiting_since = Some(now);
                }
                self.view.state = "waiting";
                self.wait_began = at;
                // Each look at a limit that is still low ends one wait and begins the next one, and
                // so does a restart. The person waits since the limit ran low.
                let low = self.view.limits.iter().filter(|limit| limit.waiting);
                let low = low.filter_map(|limit| limit.low_since).min();
                self.view.wait = Some(Wait {
                    kind: cause.to_owned(),
                    since: low
                        .filter(|_| cause == "onshape")
                        .map_or(at, |low| low.min(at)),
                    reason: None,
                    until,
                    per_round: self.per_round,
                });
                // Nothing goes on without a sign-in: the dates that were told stay.
                if !self.signing_in {
                    self.time_left(now);
                }
            }
        }
    }

    /// Another program on this computer holds the export.
    pub fn held(&mut self, reason: &str, until: Option<String>, now: Duration) {
        self.wait("held", until, now);
        if let Some(wait) = &mut self.view.wait {
            wait.reason = Some(reason.to_owned());
        }
    }

    /// The first look of a long break, after the short ones did not help.
    pub fn long_break(&mut self, period: Option<Duration>) {
        self.view.waits += 1;
        let at = self.at();
        self.view.waits_since.get_or_insert(at);
        self.breaks += 1;
        self.period = period;
        let since = self.worked_items.saturating_sub(self.at_break);
        if since >= 10 {
            self.round = self.round.max(since);
        }
        self.at_break = self.worked_items;
        if self.per_round.is_none() && self.worked_items >= 10 {
            self.per_round = Some(self.worked_items);
        }
    }

    pub fn finish(&mut self) {
        self.view.state = "finished";
        self.view.step = "done";
        self.view.wait = None;
        self.view.part = None;
        self.view.eta = None;
        self.view.each_document = None;
        self.view.eta_after_break = false;
    }

    /// The snapshot, unless one was sent less than a second ago and this one can wait.
    pub fn event(&mut self, now: Duration, can_wait: bool) -> Option<Event> {
        if can_wait
            && self
                .sent
                .is_some_and(|sent| now.saturating_sub(sent) < Duration::from_secs(1))
        {
            return None;
        }
        self.sent = Some(now);
        if let Some(tally) = self.items.get(self.current) {
            self.view.tabs.clone_from(&tally.tabs);
        }
        Some(Event::Overview(Box::new(self.view.clone())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    fn tab(id: &str) -> Tab {
        Tab {
            id: id.into(),
            name: format!("Tab {id}"),
            state: "later",
            kind: "part_studio",
            shape: false,
        }
    }

    fn report(documents: usize) -> Report<'static> {
        let mut report = Report::default();
        report.counting();
        for n in 0..documents {
            let place = report.document(&n.to_string(), Some(&format!("Document {n}")));
            report.tab_found(place, tab(""));
            report.tab_found(place, tab(""));
            report.looked(place);
        }
        report
    }

    fn save(report: &mut Report, document: usize, now: Duration) {
        for part in 0..2 {
            report.item(document, "", &format!("Part {part}"), now);
            report.item_done(Ok(true), now);
        }
    }

    #[test]
    fn a_document_is_done_when_all_its_tabs_are() {
        let mut r = report(4);
        r.item(0, "", "A", HOUR);
        assert_eq!(r.view.part.as_ref().unwrap().n, 1);
        r.item_done(Ok(true), HOUR);
        assert_eq!((r.view.saved, r.view.documents[0].state), (0, "now"));
        r.item(0, "", "B", HOUR);
        assert_eq!(r.view.part.as_ref().unwrap().n, 2);
        r.item_done(Ok(false), HOUR);
        for result in [Err("broken"), Ok(true)] {
            r.item(1, "", "C", HOUR);
            r.item_done(result, HOUR);
        }
        for _ in 0..2 {
            r.item(2, "", "D", HOUR);
            r.item_done(Ok(false), HOUR);
        }
        let states: Vec<_> = r.view.documents.iter().map(|d| d.state).collect();
        assert_eq!(states, ["saved", "failed", "skipped", "later"]);
        assert_eq!(r.view.documents[1].reason.as_deref(), Some("broken"));
        assert_eq!((r.view.saved, r.view.skipped, r.view.failed), (1, 1, 1));
        assert_eq!(r.view.document.as_ref().unwrap().total, 4);
    }

    #[test]
    fn documents_are_counted_before_their_tabs_are_known() {
        let mut r = Report::default();
        let first = r.document("a", None);
        let second = r.document("b", Some("B"));
        let third = r.document("c", Some("C"));
        assert_eq!(r.document("a", Some("A")), first);
        assert_eq!(r.view.document.as_ref().unwrap().total, 3);
        assert_eq!(r.view.documents[0].name, "A");
        // A drawing is saved last: until then its document is not done.
        r.tab_found(first, tab(""));
        r.tab_found(first, tab(""));
        r.looked(first);
        r.item(first, "", "Part", HOUR);
        r.item_done(Ok(true), HOUR);
        r.tab_found(second, tab(""));
        r.looked(second);
        r.item(second, "", "File", HOUR);
        r.item_done(Ok(true), HOUR);
        assert_eq!((r.view.saved, r.view.documents[0].state), (1, "later"));
        r.item(first, "", "Drawing", HOUR);
        r.item_done(Ok(false), HOUR);
        assert_eq!((r.view.saved, r.view.documents[0].state), (2, "saved"));
        r.document_failed(third, "Onshape refused it.");
        assert_eq!((r.view.saved, r.view.failed), (2, 1));
        // A tab found later, as in another workspace, takes the document back.
        r.tab_found(second, tab(""));
        assert_eq!((r.view.saved, r.view.documents[1].state), (1, "later"));
    }

    #[test]
    fn the_time_left_is_told_only_when_it_is_known() {
        let mut r = report(300);
        for n in 0..24 {
            save(&mut r, n, HOUR * n as u32 / 24);
        }
        assert!(r.view.eta.is_none() && !r.view.eta_after_break);
        // Enough documents, but no break seen: its length would be missing.
        save(&mut r, 24, HOUR);
        assert!(r.view.eta.is_none() && r.view.eta_after_break);
        r.wait("onshape", None, HOUR);
        r.long_break(None);
        r.wait("", None, HOUR * 5);
        save(&mut r, 25, HOUR * 5);
        // 26 documents in 5 hours, 274 left: 52.7 hours.
        let eta = r.view.eta.unwrap();
        assert!((39.0..40.0).contains(&eta.low_hours), "{eta:?}");
        assert!((71.0..72.0).contains(&eta.high_hours), "{eta:?}");
        assert!(eta.mostly_waiting);
        assert_eq!(r.per_round, Some(50));
        r.finish();
        assert!(r.view.eta.is_none());
    }

    #[test]
    fn a_learned_break_length_sets_the_time_left() {
        let mut r = report(300);
        for n in 0..25 {
            save(&mut r, n, HOUR * n as u32 / 25);
        }
        r.wait("onshape", None, HOUR);
        r.long_break(Some(HOUR * 12));
        r.wait("", None, HOUR * 13);
        save(&mut r, 25, HOUR * 13);
        // 548 tabs left, 50 a round: 10 or 11 breaks of 12 hours, and 11 hours of work.
        let eta = r.view.eta.unwrap();
        assert!((97.0..99.0).contains(&eta.low_hours), "{eta:?}");
        assert!((192.0..194.0).contains(&eta.high_hours), "{eta:?}");
        assert!(eta.mostly_waiting);
    }

    #[test]
    fn a_run_that_ends_before_a_break_needs_none() {
        let mut r = report(40);
        for n in 0..30 {
            save(&mut r, n, HOUR * n as u32 / 30);
        }
        let eta = r.view.eta.unwrap();
        assert!(eta.high_hours < 1.0 && !eta.mostly_waiting, "{eta:?}");
    }

    #[test]
    fn waits_and_the_sign_in_show_and_end() {
        let mut r = report(3);
        r.wait("onshape", Some("1970-01-01T01:00:00Z".into()), HOUR);
        assert_eq!(r.view.state, "waiting");
        assert_eq!(
            r.view.wait.as_ref().unwrap().until.as_deref(),
            Some("1970-01-01T01:00:00Z")
        );
        r.wait("sign_in", None, HOUR * 2);
        assert_eq!((r.view.state, r.view.wait.is_none()), ("sign_in", true));
        r.wait("", None, HOUR * 3);
        assert_eq!(r.view.state, "running");
        assert_eq!(r.waited, HOUR);
    }

    #[test]
    fn what_happened_is_kept_with_its_times() {
        struct At(std::cell::Cell<u64>);
        impl crate::Clock for At {
            fn now(&self) -> std::time::SystemTime {
                std::time::UNIX_EPOCH + Duration::from_secs(self.0.get())
            }
            fn sleep(&self, _: Duration) {}
        }
        let clock = At(std::cell::Cell::new(100));
        let mut r = Report::new(&clock);
        let place = r.document("a", Some("A"));
        for _ in 0..30 {
            r.tab_found(place, tab(""));
        }
        r.item(place, "", "Gear", HOUR);
        r.tried_again();
        clock.0.set(104);
        r.tried_again();
        clock.0.set(110);
        r.item_done(Ok(true), HOUR);
        r.held("Paused by a test on this computer", None, HOUR);
        assert_eq!(
            r.view.wait.as_ref().unwrap().reason.as_deref(),
            Some("Paused by a test on this computer")
        );
        clock.0.set(170);
        r.wait("", None, HOUR);
        r.asked_to_sign_in();
        r.wait("sign_in", None, HOUR);
        r.wait("", None, HOUR);
        let lines: Vec<_> = r
            .view
            .history
            .iter()
            .map(|h| (h.what.as_str(), h.at, h.seconds))
            .collect();
        assert_eq!(
            lines,
            [
                ("signed_in", 170_000, None),
                ("sign_in_needed", 170_000, None),
                ("waited", 170_000, Some(60)),
                ("saved", 110_000, None),
                ("tried_again", 104_000, None),
            ]
        );
        assert_eq!(r.view.history[2].detail.as_deref(), Some("held"));
        assert_eq!(
            r.view.last_saved,
            Some(LastSaved {
                name: "Gear".into(),
                at: 110_000
            })
        );
        for _ in 0..25 {
            r.item(place, "", "Gear", HOUR);
            r.item_done(Err("broken"), HOUR);
        }
        assert_eq!(r.view.history.len(), HAPPENED);
        assert_eq!(r.view.history[0].detail.as_deref(), Some("broken"));
        assert_eq!(r.view.last_saved.as_ref().unwrap().at, 110_000);
    }

    #[test]
    fn the_tabs_of_the_current_document_show_their_state() {
        let mut r = Report::default();
        let (a, b) = (r.document("a", Some("A")), r.document("b", Some("B")));
        for id in ["1", "2", "3"] {
            r.tab_found(a, tab(id));
        }
        r.tab_found(b, tab("4"));
        let states = |r: &mut Report| {
            let Some(Event::Overview(view)) = r.event(HOUR, false) else {
                panic!("no overview")
            };
            view.tabs.iter().map(|tab| tab.state).collect::<Vec<_>>()
        };
        r.item(a, "1", "One", HOUR);
        assert_eq!(states(&mut r), ["now", "later", "later"]);
        r.item_done(Ok(true), HOUR);
        r.item(a, "2", "Two", HOUR);
        r.item_done(Err("broken"), HOUR);
        r.item(a, "3", "Three", HOUR);
        r.item_done(Ok(false), HOUR);
        assert_eq!(states(&mut r), ["saved", "failed", "skipped"]);
        r.item_again(a, "1", true);
        assert_eq!(states(&mut r), ["later", "failed", "skipped"]);
        r.item(b, "4", "Four", HOUR);
        assert_eq!(states(&mut r), ["now"]);
    }

    #[test]
    fn shapes_and_histories_are_counted_apart() {
        let mut r = Report::default();
        r.shapes_first();
        let (a, b) = (r.document("a", Some("A")), r.document("b", Some("B")));
        r.tab_found(a, tab("1"));
        r.tab_found(a, tab("2"));
        let mut sheet = tab("3");
        sheet.kind = "drawing";
        r.tab_found(a, sheet);
        r.looked(a);
        let counts = |r: &mut Report| {
            let Some(Event::Overview(view)) = r.event(HOUR, false) else {
                panic!("no overview")
            };
            let states: Vec<_> = view.documents.iter().map(|d| d.state).collect();
            let shapes = view.shapes.unwrap();
            ((shapes.saved, shapes.total, view.saved), states)
        };
        r.item(a, "1", "One", HOUR);
        r.shape_done(a, "1", Ok(true), HOUR);
        r.tab_found(b, tab("4"));
        r.looked(b);
        assert_eq!(counts(&mut r), ((0, 2, 0), vec!["later", "later"]));
        r.item(a, "2", "Two", HOUR);
        r.shape_done(a, "2", Ok(false), HOUR);
        // The drawing is still ahead, but every shape of A is safe.
        assert_eq!(counts(&mut r), ((1, 2, 0), vec!["shape", "later"]));
        r.item(b, "4", "Four", HOUR);
        r.shape_done(b, "4", Err("broken".into()), HOUR);
        assert_eq!(counts(&mut r).0, (1, 2, 0));
        r.item(a, "3", "Sheet", HOUR);
        r.item_done(Ok(true), HOUR);
        r.long_break(Some(HOUR));
        r.histories(HOUR);
        assert_eq!((r.breaks, r.period, r.view.waits), (0, None, 1));
        for (document, id) in [(a, "1"), (a, "2"), (b, "4")] {
            r.item(document, id, "Part", HOUR);
            r.item_done(Ok(true), HOUR);
        }
        assert_eq!(counts(&mut r), ((2, 2, 2), vec!["saved", "saved"]));
    }

    #[test]
    fn hours_without_a_sign_in_do_not_count_as_speed() {
        let mut r = Report::default();
        r.shapes_first();
        let place = r.document("a", Some("Gear"));
        for part in 0..30 {
            r.tab_found(place, tab(&part.to_string()));
        }
        r.looked(place);
        r.item(place, "0", "Gear", Duration::ZERO);
        for part in 0..10 {
            r.shape_done(place, &part.to_string(), Ok(true), HOUR);
        }
        let high = |r: &Report| r.view.shapes.as_ref().unwrap().eta.unwrap().high_hours;
        // 20 more at 10 an hour.
        assert!((high(&r) - 2.7).abs() < 0.01, "{}", high(&r));
        // Three days later somebody signs in again.
        r.wait("sign_in", None, HOUR);
        r.wait("", None, HOUR * 73);
        assert!((high(&r) - 2.7).abs() < 0.01, "{}", high(&r));
        // The same for a pause by the person, and for another program that holds the export.
        r.idle(HOUR * 10, HOUR * 83);
        r.held("busy", None, HOUR * 83);
        r.wait("", None, HOUR * 90);
        // Paused while it waited for the sign-in: the same hours count once.
        r.wait("sign_in", None, HOUR * 90);
        r.idle(HOUR * 5, HOUR * 96);
        r.wait("", None, HOUR * 96);
        assert!((high(&r) - 2.7).abs() < 0.01, "{}", high(&r));
    }

    #[test]
    fn step_files_that_need_days_say_so() {
        let mut r = Report::default();
        r.shapes_first();
        let place = r.document("a", Some("Gear"));
        for part in 0..200 {
            r.tab_found(place, tab(&part.to_string()));
        }
        r.looked(place);
        let mut step = Limit {
            kind: "step",
            left: Some(0),
            highest: 10,
            waiting: true,
            low_since: Some(0),
            back_at: Some(6 * 3_600_000),
            used_up: true,
            per_day: None,
            a_day: None,
            refused: false,
            learned_seconds: None,
            last_wait: None,
            ..Default::default()
        };
        let hours = |r: &mut Report, limit: &Limit| {
            r.limits(vec![limit.clone()]);
            r.wait("onshape", None, HOUR);
            r.wait("", None, HOUR);
            let eta = r.view.shapes.as_ref().unwrap().eta.unwrap();
            // Everything takes at least as long as the shapes.
            assert!(r.view.eta.unwrap().high_hours >= eta.high_hours);
            (eta.low_hours, eta.high_hours, eta.rough)
        };
        // It begins in 6 hours. 200 shapes at 90 a day: 3 days.
        assert_eq!(hours(&mut r, &step), (54.0, 78.0, true));
        // The account's own number, of which nine tenths are used: 5 days.
        (step.per_day, step.a_day) = (Some(50), Some(45));
        assert_eq!(hours(&mut r, &step), (102.0, 126.0, false));
        // Assemblies count toward the same number: 30 more take one day more.
        for id in 0..30 {
            let mut assembly = tab(&format!("assembly {id}"));
            assembly.kind = "assembly";
            r.tab_found(place, assembly);
        }
        assert_eq!(hours(&mut r, &step), (126.0, 150.0, false));
    }

    #[test]
    fn the_slower_of_shapes_and_histories_sets_the_end() {
        let mut r = Report::default();
        r.shapes_first();
        let place = r.document("a", Some("Gear"));
        for part in 0..300 {
            r.tab_found(place, tab(&part.to_string()));
        }
        r.looked(place);
        for part in 0..250 {
            r.shape_done(place, &part.to_string(), Ok(true), HOUR);
        }
        let limit = |kind, per_day: Option<u64>, learned_seconds| Limit {
            kind,
            left: Some(0),
            highest: 10,
            waiting: false,
            low_since: None,
            back_at: (kind == "step").then_some(6 * 3_600_000),
            used_up: kind == "step",
            per_day,
            a_day: per_day.map(crate::limits::nine_tenths),
            refused: false,
            learned_seconds,
            last_wait: None,
            ..Default::default()
        };
        let ends = |r: &mut Report, features: Option<Limit>| {
            let mut limits = vec![limit("step", None, None)];
            limits.extend(features);
            r.limits(limits);
            r.wait("network", None, HOUR);
            r.wait("", None, HOUR);
            let shapes = r.view.shapes.as_ref().unwrap().eta.unwrap();
            (shapes.high_hours, r.view.eta.unwrap().high_hours)
        };
        // 50 shapes come in the day that begins in 6 hours. 300 histories take 3 days.
        assert_eq!(ends(&mut r, None), (30.0, 72.0));
        // Nine tenths of the account's own number, 60: 54 a day.
        let own = limit("features", Some(60), None);
        assert_eq!(ends(&mut r, Some(own)), (30.0, 144.0));
        // The breaks are known: Onshape does not count these by the day.
        let breaks = limit("features", None, Some(5 * 3600));
        assert_eq!(ends(&mut r, Some(breaks)), (30.0, 30.0));
    }

    #[test]
    fn the_day_when_every_document_has_something_comes_first() {
        let mut r = Report::default();
        r.shapes_first();
        for n in 0..150 {
            let place = r.document(&n.to_string(), Some("Gear"));
            for part in 0..6 {
                r.tab_found(place, tab(&format!("{n}/{part}")));
            }
            r.looked(place);
        }
        let limit = |kind, back_at: Option<u64>| Limit {
            kind,
            left: Some(0),
            highest: 10,
            waiting: back_at.is_some(),
            low_since: None,
            back_at,
            used_up: back_at.is_some(),
            per_day: None,
            a_day: None,
            refused: false,
            learned_seconds: None,
            last_wait: None,
            ..Default::default()
        };
        let time = |r: &mut Report| {
            r.wait("network", None, HOUR);
            r.wait("", None, HOUR);
            (r.view.each_document, r.view.eta.unwrap().high_hours)
        };
        r.limits(vec![limit("step", Some(12 * 3_600_000))]);
        // 150 first shapes at 90 a day, beginning in 12 hours. All 900 take 10 days.
        let (each, all) = time(&mut r);
        assert_eq!(each.unwrap().high_hours, 60.0);
        assert_eq!(all, 252.0);
        // A document with one shape needs no other, but still a history: 150 of those at 100 a day.
        for n in 0..149 {
            r.shape_done(n, &format!("{n}/0"), Ok(true), HOUR);
        }
        assert_eq!(time(&mut r).0.unwrap().high_hours, 48.0);
        for n in 0..149 {
            r.set_tab(n, &format!("{n}/0"), "saved");
        }
        // One document is left, and its shape comes with the next ones.
        assert_eq!(time(&mut r).0.unwrap().high_hours, 36.0);
        r.shape_done(149, "149/0", Ok(true), HOUR);
        r.set_tab(149, "149/0", "saved");
        assert_eq!(time(&mut r).0, None);
    }

    /// Documents with 6 Part Studios each, in an export that saves the shapes first.
    fn studios(r: &mut Report, documents: usize) {
        r.shapes_first();
        for n in 0..documents {
            let place = r.document(&n.to_string(), Some("Gear"));
            for part in 0..6 {
                r.tab_found(place, tab(&format!("{n}/{part}")));
            }
            r.looked(place);
        }
    }

    fn day_limit(kind: &'static str, back_hours: Option<u64>, a_day: Option<u64>) -> Limit {
        Limit {
            kind,
            left: Some(0),
            highest: 10,
            waiting: back_hours.is_some(),
            low_since: None,
            back_at: back_hours.map(|hours| hours * 3_600_000),
            used_up: back_hours.is_some(),
            per_day: None,
            a_day,
            refused: back_hours.is_some(),
            learned_seconds: None,
            last_wait: None,
            ..Default::default()
        }
    }

    /// The hours until every document has something, worked out again.
    fn first_date(r: &mut Report) -> Option<f64> {
        r.wait("network", None, HOUR);
        r.wait("", None, HOUR);
        r.view.each_document.map(|time| time.high_hours)
    }

    #[test]
    fn dates_after_a_partial_day_refusal_use_the_safe_pace() {
        let mut limits = crate::limits::Limits::default();
        let group = "cad.onshape.com/partstudios/d/*/w/*/e/*/export/step";
        limits.given(group, std::time::UNIX_EPOCH);
        limits.refused_later(group, std::time::UNIX_EPOCH, true);
        let mut r = Report::default();
        r.limits(limits.view("cad.onshape.com", std::time::UNIX_EPOCH));
        // The first day starts after the refusal's full wait, including its margin.
        let begins = 24.0 + crate::limits::MARGIN as f64 / 3600.0;
        for left in [170.0, 187.0] {
            let time = r.by_day("step", left).unwrap();
            assert_eq!(time.low_hours, begins + 48.0);
            assert_eq!(time.high_hours, begins + 72.0);
        }
    }

    #[test]
    fn the_first_date_counts_with_the_accounts_own_numbers() {
        let mut r = Report::default();
        studios(&mut r, 150);
        // The app asks for 45 a day, of 50: 150 first shapes take 4 days after 12 hours.
        let mut step = day_limit("step", Some(12), Some(45));
        step.per_day = Some(50);
        r.limits(vec![step]);
        assert_eq!(first_date(&mut r), Some(108.0));
        // 160 came in a day: one day after 12 hours. 150 histories at the usual 100 take 2 days.
        let step = day_limit("step", Some(12), Some(160));
        r.limits(vec![step.clone()]);
        assert_eq!(first_date(&mut r), Some(48.0));
        // 160 histories came in a day, too: the shapes decide.
        r.limits(vec![step, day_limit("features", None, Some(160))]);
        assert_eq!(first_date(&mut r), Some(36.0));
    }

    #[test]
    fn a_limit_that_was_refused_still_counts_after_its_wait() {
        let mut r = Report::default();
        studios(&mut r, 150);
        for n in 0..100 {
            r.shape_done(n, &format!("{n}/0"), Ok(true), HOUR);
        }
        let eta = |r: &mut Report, step: Limit| {
            r.limits(vec![step]);
            first_date(r);
            r.view.shapes.as_ref().unwrap().eta.unwrap()
        };
        // 800 shapes are left, at 90 a day: 9 days.
        let mut step = day_limit("step", None, None);
        step.refused = true;
        assert_eq!(eta(&mut r, step.clone()).high_hours, 216.0);
        // Never refused after more than 90: only the own speed counts.
        step.refused = false;
        assert!(!eta(&mut r, step).mostly_waiting);
    }

    #[test]
    fn the_first_date_stays_until_every_document_has_both() {
        let mut r = Report::default();
        studios(&mut r, 50);
        // 50 documents fit into one day, so there was no date to begin with.
        assert_eq!(first_date(&mut r), None);

        let mut r = Report::default();
        studios(&mut r, 150);
        r.limits(vec![day_limit("step", Some(12), None)]);
        // 150 shapes at 90 a day: 2 days after 12 hours.
        assert_eq!(first_date(&mut r), Some(60.0));
        for n in 0..150 {
            r.shape_done(n, &format!("{n}/0"), Ok(true), HOUR);
        }
        for n in 0..50 {
            r.set_tab(n, &format!("{n}/0"), "saved");
        }
        // 100 histories are left, at 100 a day: the last day.
        assert_eq!(first_date(&mut r), Some(24.0));
        // The first round ends. 850 histories are left, at 100 a day: 9 days for everything.
        r.histories(HOUR);
        assert_eq!(r.view.eta.unwrap().high_hours, 216.0);
        assert_eq!(first_date(&mut r), Some(24.0));
        // The histories are used up for 6 hours: a day after that.
        r.limits(vec![day_limit("features", Some(6), None)]);
        assert_eq!(first_date(&mut r), Some(30.0));
        for n in 50..149 {
            r.set_tab(n, &format!("{n}/0"), "saved");
        }
        assert_eq!(first_date(&mut r), Some(30.0));
        r.set_tab(149, "149/0", "saved");
        assert_eq!(first_date(&mut r), None);
    }

    #[test]
    fn the_first_date_is_there_on_its_last_day_after_a_restart() {
        let mut r = Report::default();
        studios(&mut r, 50);
        let mut step = day_limit("step", None, None);
        // Nothing was refused: 50 documents fit into the day.
        r.limits(vec![step.clone()]);
        assert_eq!(first_date(&mut r), None);
        // Refused yesterday: 50 shapes and 50 histories come in one day, all 300 shapes in 4.
        step.refused = true;
        r.limits(vec![step]);
        assert_eq!(first_date(&mut r), Some(24.0));
        assert_eq!(r.view.eta.unwrap().high_hours, 96.0);
    }

    #[test]
    fn the_time_for_everything_outlives_the_first_round_only_with_a_limit_a_day() {
        let after_shapes = |limits: Vec<Limit>| {
            let mut r = Report::default();
            studios(&mut r, 100);
            r.limits(limits);
            r.histories(HOUR);
            r.view.eta.map(|time| time.high_hours)
        };
        let mut step = day_limit("step", None, None);
        // Onshape never refused anything: its breaks are not known yet.
        assert_eq!(after_shapes(vec![step.clone()]), None);
        // It refused shapes. 600 histories at the usual 100 a day: 6 days.
        step.refused = true;
        assert_eq!(after_shapes(vec![step.clone()]), Some(144.0));
        // 160 histories came in a day without a refusal: they have no such limit.
        let many = day_limit("features", None, Some(160));
        assert_eq!(after_shapes(vec![step, many]), None);
        // The app asks for 54 a day, of 60, also when the length of its waits is known: 600 take 12
        // days after 6 hours.
        let mut own = day_limit("features", Some(6), Some(54));
        (own.per_day, own.learned_seconds) = (Some(60), Some(86_400));
        assert_eq!(after_shapes(vec![own]), Some(294.0));
    }

    struct Wall(std::cell::Cell<u64>);
    impl crate::Clock for Wall {
        fn now(&self) -> std::time::SystemTime {
            std::time::UNIX_EPOCH + Duration::from_secs(self.0.get())
        }
        fn sleep(&self, _: Duration) {}
    }

    #[test]
    fn the_dates_stay_while_the_sign_in_is_missing() {
        let clock = Wall(std::cell::Cell::new(100));
        let mut r = Report::new(&clock);
        studios(&mut r, 150);
        r.limits(vec![day_limit("step", Some(12), None)]);
        assert!(first_date(&mut r).is_some());
        let dates = |r: &Report| (r.view.eta_at, r.view.eta, r.view.each_document);
        let before = dates(&r);
        assert_eq!(before.0, 100_000);
        r.asked_to_sign_in();
        r.wait("sign_in", None, HOUR);
        // Ten hours later the connection was gone for a while, and still nobody has signed in.
        clock.0.set(36_100);
        assert!(first_date(&mut r).is_some());
        r.wait("sign_in", None, HOUR);
        assert_eq!(dates(&r), before);
        // Signed in: from the next look on, the hours count from then.
        r.wait("", None, HOUR);
        first_date(&mut r);
        assert_eq!(r.view.eta_at, 36_100_000);
    }

    #[test]
    fn a_connection_that_comes_and_goes_asks_for_no_new_sign_in() {
        let lines = |r: &Report| {
            let history = r.view.history.iter();
            history.map(|line| line.what.clone()).collect::<Vec<_>>()
        };
        let mut r = report(3);
        r.asked_to_sign_in();
        r.wait("sign_in", None, HOUR);
        for _ in 0..3 {
            r.wait("network", None, HOUR);
            r.wait("", None, HOUR);
            r.wait("sign_in", None, HOUR);
        }
        assert_eq!(lines(&r), ["sign_in_needed"]);
        // The person signs in while the connection is gone.
        r.wait("network", None, HOUR);
        r.wait("", None, HOUR);
        r.wait("", None, HOUR);
        assert_eq!(lines(&r), ["signed_in", "sign_in_needed"]);
        // The next day the person is asked again.
        r.asked_to_sign_in();
        r.wait("sign_in", None, HOUR);
        assert_eq!(lines(&r)[0], "sign_in_needed");
        assert_eq!(lines(&r).len(), 3);
    }

    #[test]
    fn a_first_break_gives_a_rough_time_and_its_real_start() {
        let mut r = Report::default();
        for n in 0..10 {
            let place = r.document(&n.to_string(), Some("Gear"));
            for part in 0..20 {
                r.tab_found(place, tab(&format!("{n}/{part}")));
            }
            r.looked(place);
        }
        let limit = |waiting, learned_seconds, last_wait| Limit {
            kind: "features",
            left: Some(10),
            highest: 100,
            waiting,
            low_since: waiting.then_some(0),
            back_at: None,
            used_up: false,
            per_day: None,
            a_day: None,
            refused: false,
            learned_seconds,
            last_wait,
            ..Default::default()
        };
        r.limits(vec![limit(false, None, None)]);
        r.wait("network", None, HOUR);
        r.wait("", None, HOUR);
        // Not low yet: nothing is known about a break.
        assert_eq!(r.view.eta, None);
        r.limits(vec![limit(true, None, None)]);
        r.wait("onshape", None, HOUR);
        assert_eq!(r.view.wait.as_ref().unwrap().since, 0);
        // 200 Part Studios, 10 left now, 90 after each break: 3 breaks.
        let eta = r.view.eta.unwrap();
        assert_eq!(
            (eta.low_hours, eta.high_hours, eta.rough),
            (15.0, 72.0, true)
        );
        // One break was measured: the range is narrower, and stays rough.
        r.limits(vec![limit(false, None, Some((7 * 3600, 8 * 3600)))]);
        r.wait("onshape", None, HOUR);
        let eta = r.view.eta.unwrap();
        assert_eq!(
            (eta.low_hours, eta.high_hours, eta.rough),
            (21.0, 24.0, true)
        );
        r.limits(vec![limit(
            true,
            Some(6 * 3600),
            Some((7 * 3600, 8 * 3600)),
        )]);
        r.wait("onshape", None, HOUR);
        let eta = r.view.eta.unwrap();
        assert_eq!(
            (eta.low_hours, eta.high_hours, eta.rough),
            (18.0, 18.0, false)
        );
    }

    #[test]
    fn what_happened_outlives_a_restart() {
        let mut r = Report::default();
        let place = r.document("a", Some("A"));
        r.tab_found(place, tab("1"));
        r.item(place, "1", "Gear", HOUR);
        assert_eq!(r.new_lines(), None);
        r.item_done(Ok(true), HOUR);
        let lines = r.new_lines().unwrap();
        assert_eq!(r.new_lines(), None);
        let text = serde_json::to_vec(&lines).unwrap();
        let mut next = Report::default();
        next.happened_before(serde_json::from_slice(&text).unwrap());
        assert_eq!(next.new_lines(), None);
        next.browser_opened();
        let what: Vec<_> = next
            .view
            .history
            .iter()
            .map(|line| line.what.as_str())
            .collect();
        assert_eq!(what, ["browser_opened", "saved"]);
        assert_eq!(next.view.history[1].name.as_deref(), Some("Gear"));
    }

    #[test]
    fn quick_changes_are_sent_once_a_second() {
        let mut r = report(1);
        assert!(r.event(HOUR, true).is_some());
        assert!(r.event(HOUR, true).is_none());
        assert!(r.event(HOUR, false).is_some());
        assert!(r.event(HOUR + Duration::from_secs(1), true).is_some());
    }
}
