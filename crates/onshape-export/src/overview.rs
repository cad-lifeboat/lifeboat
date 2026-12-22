//! What a window needs to answer "where is my export?": the plan, the place in it, the time left,
//! and what it is waiting for. Built from the run itself, sent as one snapshot.
use crate::Event;
use serde::Serialize;
use std::time::Duration;

/// Documents to finish before the time left is worked out.
const ENOUGH: usize = 25;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Place {
    pub n: usize,
    pub total: usize,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Wait {
    /// `onshape` (a limit) or `network` (no connection, or Onshape is not available).
    pub kind: String,
    /// When it is tried again. Absent for a new try every minute.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// How many Part Studios and assemblies Onshape allowed before the first long break.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub per_round: Option<usize>,
}

/// Hours left, as a range.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct TimeLeft {
    pub low_hours: f64,
    pub high_hours: f64,
    pub mostly_waiting: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Document {
    pub name: String,
    /// `later`, `now`, `saved`, `skipped` (saved by an earlier run), or `failed`.
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Overview {
    /// `running`, `waiting`, `sign_in`, or `finished`.
    pub state: &'static str,
    /// `sign_in`, `count`, `save`, or `done`.
    pub step: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<Place>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<Place>,
    pub saved: usize,
    pub skipped: usize,
    pub failed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eta: Option<TimeLeft>,
    pub eta_after: usize,
    /// Enough documents are done, but the limit's break has not been seen yet.
    pub eta_after_break: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait: Option<Wait>,
    /// Long breaks for Onshape so far.
    pub waits: usize,
    pub documents: Vec<Document>,
}

pub(crate) struct Report {
    view: Overview,
    /// Per document: its items, and how many of them are done, saved now, and failed.
    items: Vec<(usize, usize, usize, usize)>,
    current: usize,
    started: Option<Duration>,
    waiting_since: Option<Duration>,
    waited: Duration,
    worked_items: usize,
    per_round: Option<usize>,
    sent: Option<Duration>,
}

impl Default for Report {
    fn default() -> Self {
        Self {
            view: Overview {
                state: "running",
                step: "sign_in",
                document: None,
                part: None,
                saved: 0,
                skipped: 0,
                failed: 0,
                eta: None,
                eta_after: ENOUGH,
                eta_after_break: false,
                wait: None,
                waits: 0,
                documents: Vec::new(),
            },
            items: Vec::new(),
            current: 0,
            started: None,
            waiting_since: None,
            waited: Duration::ZERO,
            worked_items: 0,
            per_round: None,
            sent: None,
        }
    }
}

impl Report {
    pub fn counting(&mut self) {
        self.view.step = "count";
    }

    /// A document that could not be read at all.
    pub fn unreadable(&mut self, reason: &str) {
        self.view.documents.push(Document {
            name: "A document that could not be opened".into(),
            state: "failed",
            reason: Some(reason.to_owned()),
        });
        self.items.push((0, 0, 0, 1));
        self.count();
    }

    /// The documents to save, in order, each with its number of tabs.
    pub fn found(&mut self, documents: impl IntoIterator<Item = (String, usize)>) -> usize {
        let first = self.items.len();
        for (name, total) in documents {
            self.view.documents.push(Document {
                name,
                // Nothing in it to save.
                state: if total == 0 { "saved" } else { "later" },
                reason: None,
            });
            self.items.push((total, 0, 0, 0));
        }
        self.view.step = "save";
        self.count();
        first
    }

    pub fn item(&mut self, document: usize, name: &str, now: Duration) {
        self.started.get_or_insert(now);
        self.current = document;
        let (total, done, ..) = self.items[document];
        self.view.documents[document].state = "now";
        self.view.document = Some(Place {
            n: document + 1,
            total: self.items.len(),
            name: self.view.documents[document].name.clone(),
        });
        self.view.part = Some(Place {
            n: done + 1,
            total,
            name: name.to_owned(),
        });
    }

    /// The current item is done: `saved`, `skipped`, or failed with its reason.
    pub fn item_done(&mut self, result: Result<bool, &str>, now: Duration) {
        let (total, done, saved, failed) = &mut self.items[self.current];
        *done += 1;
        match result {
            Ok(new) => *saved += usize::from(new),
            Err(reason) => {
                *failed += 1;
                self.view.documents[self.current]
                    .reason
                    .get_or_insert_with(|| reason.to_owned());
            }
        }
        if result != Ok(false) {
            self.worked_items += 1;
        }
        if *done >= *total {
            self.view.documents[self.current].state = if *failed > 0 {
                "failed"
            } else if *saved > 0 {
                "saved"
            } else {
                "skipped"
            };
            self.count();
        }
        self.time_left(now);
    }

    fn count(&mut self) {
        let of = |state| {
            self.view
                .documents
                .iter()
                .filter(|d| d.state == state)
                .count()
        };
        (self.view.saved, self.view.skipped, self.view.failed) =
            (of("saved"), of("skipped"), of("failed"));
        let total = self.items.len();
        self.view.document.get_or_insert_with(Place::default).total = total;
    }

    /// From this run's own speed, breaks included. Tabs saved by an earlier run take no time, so
    /// they do not count as speed; whether the ones ahead are saved already is not known.
    fn time_left(&mut self, now: Duration) {
        let finished = self.view.saved + self.view.failed;
        let left: usize = self
            .items
            .iter()
            .map(|(t, d, ..)| t.saturating_sub(*d))
            .sum();
        let elapsed = now.saturating_sub(self.started.unwrap_or(now));
        self.view.eta = None;
        self.view.eta_after_break = false;
        if finished < ENOUGH || self.worked_items == 0 || left == 0 {
            return;
        }
        // Without a break so far, its length would be missing from the answer. A run that is
        // short enough to end before one needs no guess.
        if self.view.waits == 0 && left > self.worked_items {
            self.view.eta_after_break = true;
            return;
        }
        let hours = elapsed.as_secs_f64() / 3600.0 * left as f64 / self.worked_items as f64;
        self.view.eta = Some(TimeLeft {
            low_hours: hours * 0.75,
            high_hours: hours * 1.35,
            mostly_waiting: self.waited * 2 > elapsed,
        });
    }

    /// `cause` empty: the wait is over.
    pub fn wait(&mut self, cause: &str, until: Option<String>, now: Duration) {
        if let Some(since) = self.waiting_since.take() {
            self.waited += now.saturating_sub(since);
        }
        self.view.wait = None;
        self.view.state = "running";
        match cause {
            "" => {}
            "sign_in" => self.view.state = "sign_in",
            _ => {
                self.waiting_since = Some(now);
                self.view.state = "waiting";
                self.view.wait = Some(Wait {
                    kind: cause.to_owned(),
                    until,
                    per_round: self.per_round,
                });
            }
        }
    }

    /// The first look of a long break, after the short ones did not help.
    pub fn long_break(&mut self) {
        self.view.waits += 1;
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
        Some(Event::Overview(Box::new(self.view.clone())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    fn report(documents: usize) -> Report {
        let mut report = Report::default();
        report.counting();
        report.found((0..documents).map(|n| (format!("Document {n}"), 2)));
        report
    }

    fn save(report: &mut Report, document: usize, now: Duration) {
        for part in 0..2 {
            report.item(document, &format!("Part {part}"), now);
            report.item_done(Ok(true), now);
        }
    }

    #[test]
    fn a_document_is_done_when_all_its_tabs_are() {
        let mut r = report(4);
        r.item(0, "A", HOUR);
        assert_eq!(r.view.part.as_ref().unwrap().n, 1);
        r.item_done(Ok(true), HOUR);
        assert_eq!((r.view.saved, r.view.documents[0].state), (0, "now"));
        r.item(0, "B", HOUR);
        assert_eq!(r.view.part.as_ref().unwrap().n, 2);
        r.item_done(Ok(false), HOUR);
        for result in [Err("broken"), Ok(true)] {
            r.item(1, "C", HOUR);
            r.item_done(result, HOUR);
        }
        for _ in 0..2 {
            r.item(2, "D", HOUR);
            r.item_done(Ok(false), HOUR);
        }
        let states: Vec<_> = r.view.documents.iter().map(|d| d.state).collect();
        assert_eq!(states, ["saved", "failed", "skipped", "later"]);
        assert_eq!(r.view.documents[1].reason.as_deref(), Some("broken"));
        assert_eq!((r.view.saved, r.view.skipped, r.view.failed), (1, 1, 1));
        assert_eq!(r.view.document.as_ref().unwrap().total, 4);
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
        r.long_break();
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
    fn quick_changes_are_sent_once_a_second() {
        let mut r = report(1);
        assert!(r.event(HOUR, true).is_some());
        assert!(r.event(HOUR, true).is_none());
        assert!(r.event(HOUR, false).is_some());
        assert!(r.event(HOUR + Duration::from_secs(1), true).is_some());
    }
}
