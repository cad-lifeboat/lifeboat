//! How fast each kind of request comes back, as far as this computer has seen it, and when to look
//! again. Onshape does not say either. Kept beside the saved progress, so that a restart knows how
//! high a limit was, when the next look is due, and how long earlier waits took. The limits are the
//! account's, so they are also kept beside its sign-in: an export into another folder knows them.
//!
//! The file holds numbers and request paths with their ids left out; a website is only a hash.
use super::*;
use std::collections::{BTreeMap, HashMap, HashSet};

const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;
/// The longest step between two looks while little is left.
const LONGEST_STEP: u64 = 4 * HOUR;
/// With this many left or fewer, each look counts: they are spaced further apart.
pub(crate) const SCARCE: u64 = 20;
/// Waits of one kind that differ by no more than this are the same length.
const SLACK: u64 = 10 * MINUTE;
/// Numbers older than this say nothing about the account anymore. Learned waits are kept.
const STALE: u64 = 7 * 24 * HOUR;
const VERSION: u64 = 1;
/// Beside the sign-in, in the browser profile: removed with it by "Forget my Onshape sign-in".
const ACCOUNT: &str = "lifeboat-limits.json";
const DAY: u64 = 24 * HOUR;
/// Waited beyond the time that Onshape gave, or that a day needs.
pub(crate) const MARGIN: u64 = 10 * MINUTE;
/// A kind with a number this low can run out within a day, so what is given out is counted. The
/// number itself can be that of a minute.
const COUNTED: u64 = 200;
/// While the number of a day is not known, this many are taken as safe. Measured on one account:
/// Onshape refused after 80 to 100 STEP files, and after 100 feature lists.
const SAFE: u64 = 80;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kind {
    remaining: u64,
    highest: u64,
    /// When Onshape gave `remaining`. Unknown in the files of earlier versions.
    number_at: Option<u64>,
    /// Short pauses and looks since it ran low.
    tried: usize,
    /// When the numbers were last written, in seconds since 1970, as all times here.
    seen: u64,
    low_since: Option<u64>,
    /// The last time it was still seen low.
    last_low: u64,
    /// When the next look is planned.
    due: Option<u64>,
    /// Long waits: it took more than the first and at most the second number of seconds.
    waits: Vec<(u64, u64)>,
    /// Less than half was left once: from then on it is worth remembering.
    used: bool,
    /// When the day began that Onshape counts: with the first request after the last one ended.
    day: Option<u64>,
    /// What was given out since then.
    given: u64,
    /// What Onshape gave out in a day before it refused.
    per_day: Option<u64>,
    /// When that was seen.
    learned: u64,
    /// The most that came in one day since Onshape refused last.
    most: u64,
    /// Nothing is asked for before this: Onshape said so, or the day's number is nearly reached.
    until: Option<u64>,
    /// When Onshape refused last.
    refused: Option<u64>,
    /// `until` is only 24 hours after that refusal: Onshape's day goes on after it.
    same_day: bool,
    /// Files made since this kind was first seen, to distinguish an item from its account.
    made: u64,
    /// Daily refusals by hashed item path: when, and how many files had been made then.
    daily_items: BTreeMap<String, (u64, u64)>,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    version: u64,
    kinds: BTreeMap<String, Kind>,
}

#[derive(Default)]
pub(crate) struct Limits {
    path: Option<PathBuf>,
    /// The same numbers beside the sign-in, for exports into other folders.
    account: Option<PathBuf>,
    kinds: BTreeMap<String, Kind>,
    /// Kinds read from the file that this run has not asked for yet.
    unread: HashSet<String>,
    /// The planned look of a kind that was low when the last run ended.
    due: HashMap<String, SystemTime>,
    /// Kinds with a wait that also counts without waiting: one that an earlier run saved, or one
    /// that Onshape said in the answer about a file.
    held: HashSet<String>,
    /// Kinds that Onshape has told a number for in this run.
    heard: HashSet<String>,
}

/// Where the numbers are kept for this progress file.
pub(crate) fn file(state: &Path) -> PathBuf {
    Beside::Limits.path(state)
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// A kind of request without any name or id: a company's website is one, so it is hashed.
fn key(group: &str) -> String {
    let (host, path) = group.split_at(group.find('/').unwrap_or(group.len()));
    // FNV-1a: the same in every version of the app.
    let hash = host.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    let path: Vec<_> = path
        .split('/')
        .map(|part| {
            if part.len() >= 16 && part.bytes().all(|b| b.is_ascii_hexdigit()) {
                "*"
            } else {
                part
            }
        })
        .collect();
    format!("{hash:016x}{}", path.join("/"))
}

/// An item's ids are useful only for equality, and are never written down.
fn item_key(path: &str) -> String {
    Sha256::digest(path.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The length of a wait from the newest waits that agree. One alone is not enough.
fn length(waits: &[(u64, u64)]) -> Option<u64> {
    let (mut after, mut by, mut agreeing) = (0, u64::MAX, 0);
    for &(longer_than, at_most) in waits.iter().rev() {
        let (low, high) = (after.max(longer_than), by.min(at_most));
        if low > high.saturating_add(SLACK) {
            break;
        }
        (after, by, agreeing) = (low, high, agreeing + 1);
    }
    (agreeing >= 2).then_some(by)
}

impl Kind {
    /// Two notes of one kind: the newer numbers count, and of the waits the one that ends later.
    fn merge(&mut self, mut other: Self) {
        if other.seen >= self.seen {
            std::mem::swap(self, &mut other);
        }
        // One that was over when the newer note was written has been waited for.
        if other.until > self.until && other.until > Some(self.seen) {
            (self.until, self.same_day) = (other.until, other.same_day);
        }
        self.refused = self.refused.max(other.refused);
        self.used |= other.used;
    }

    /// Whether pacing falls back to the safe number after a refusal.
    fn safe_number(&self, makes_files: bool) -> bool {
        self.per_day.is_none()
            && self.refused.is_some()
            && ((1..=COUNTED).contains(&self.highest) || self.highest == 0 && makes_files)
    }

    /// Keeps a wait when its two ends are close enough to tell something.
    fn observe(&mut self, after: u64, by: u64) {
        if by >= after && by - after <= LONGEST_STEP + SLACK {
            self.waits.push((after, by));
            if self.waits.len() > 4 {
                self.waits.remove(0);
            }
        }
    }
}

impl Kind {
    /// Onshape said at `now` that nothing more is given out before `end`.
    fn refused(&mut self, now: u64, end: u64) {
        self.until = self.until.max(Some(end.saturating_add(MARGIN)));
        (self.same_day, self.refused) = (false, Some(now));
        // The end is a day after the first request that was counted here: then all of that day
        // are known, and their number is what Onshape gives out.
        if self
            .day
            .is_some_and(|day| (day + DAY).abs_diff(end) <= SLACK)
            && self.given > 0
        {
            (self.per_day, self.learned) = (Some(self.given), now);
        }
        (self.used, self.seen, self.most) = (true, now, self.given);
    }
}

/// How many of a day's number the export asks for. The rest is left for the person's own work.
pub(crate) fn nine_tenths(all: u64) -> u64 {
    (all * 9 / 10).max(1)
}

/// Whether Onshape makes a file for this kind of request. These have a limit a day even when no
/// number is told.
pub(crate) fn makes_files(group: &str) -> bool {
    group.ends_with("/translations") || group.ends_with("/export/step")
}

/// The kinds that Onshape counts together in a day. In a real export the STEP files of Part Studios
/// ran out, the first assembly was refused hours later, and both came back in the same second.
fn same_day_as(key: String) -> Vec<String> {
    const TOGETHER: [&str; 2] = [
        "/partstudios/d/*/w/*/e/*/export/step",
        "/assemblies/d/*/w/*/e/*/translations",
    ];
    let host = TOGETHER.iter().find_map(|path| key.strip_suffix(path));
    match host {
        Some(host) => TOGETHER.map(|path| format!("{host}{path}")).into(),
        None => vec![key],
    }
}

impl Limits {
    /// A missing or damaged file is the same as none.
    pub(crate) fn load(state: Option<&Path>) -> Self {
        Self::load_file(state.map(file))
    }

    fn load_file(path: Option<PathBuf>) -> Self {
        let mut kinds = path
            .as_deref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<Saved>(&bytes).ok())
            .filter(|saved| saved.version == VERSION)
            .map(|saved| saved.kinds)
            .unwrap_or_default();
        // Earlier versions kept a time that Onshape gave only as a length, with equal ends.
        for kind in kinds.values_mut().filter(|kind| kind.day.is_none()) {
            if let (None, Some(since), Some(&(after, by))) =
                (kind.until, kind.low_since, kind.waits.last())
            {
                if after == by {
                    kind.until = Some(since.saturating_add(by) + MARGIN);
                    kind.refused = Some(kind.last_low);
                }
            }
        }
        // Earlier versions took the request for a version for another kind.
        for (key, kind) in std::mem::take(&mut kinds) {
            kinds
                .entry(key.replace("/v/*", "/w/*"))
                .or_default()
                .merge(kind);
        }
        let waiting = kinds.iter().filter(|(_, kind)| kind.until.is_some());
        Self {
            path,
            account: None,
            unread: kinds.keys().cloned().collect(),
            held: waiting.map(|(key, _)| key.clone()).collect(),
            kinds,
            due: HashMap::new(),
            heard: HashSet::new(),
        }
    }

    /// The same, with what exports into other folders learned about this sign-in.
    pub(crate) fn load_shared(state: Option<&Path>, profile: &Path) -> Self {
        // The progress file is what names a run that keeps anything.
        let account = state.map(|_| profile.join(ACCOUNT));
        let mut limits = Self::load(state);
        let known = Self::load_file(account.clone()).kinds;
        for (key, kind) in known {
            match limits.kinds.entry(key) {
                std::collections::btree_map::Entry::Occupied(mut own) => {
                    let own = own.get_mut();
                    let (per_day, learned) = (own.per_day, own.learned);
                    let (mut items, made) = (std::mem::take(&mut own.daily_items), own.made);
                    own.merge(kind);
                    if own.per_day.is_none() {
                        (own.per_day, own.learned) = (per_day, learned);
                    }
                    items.append(&mut own.daily_items);
                    own.daily_items = items;
                    own.made = own.made.max(made);
                }
                std::collections::btree_map::Entry::Vacant(own) => {
                    own.insert(kind);
                }
            }
        }
        limits.unread = limits.kinds.keys().cloned().collect();
        limits.held = limits
            .kinds
            .iter()
            .filter(|(_, kind)| kind.until.is_some())
            .map(|(key, _)| key.clone())
            .collect();
        limits.account = account;
        limits
    }

    /// The same, but nothing is ever written to the file.
    pub(crate) fn only_read(state: Option<&Path>, profile: &Path) -> Self {
        Self {
            path: None,
            account: None,
            ..Self::load_shared(state, profile)
        }
    }

    /// Written at changes only. A failure costs what was learned, never the export.
    fn save(&self) {
        let Some(path) = &self.path else {
            return;
        };
        let saved = Saved {
            version: VERSION,
            kinds: self
                .kinds
                .iter()
                .filter(|(_, kind)| kind.used)
                .map(|(key, kind)| (key.clone(), kind.clone()))
                .collect(),
        };
        if let Ok(bytes) = serde_json::to_vec(&saved) {
            let _ = atomic_write(path, &bytes);
            // Without a browser profile there is no sign-in to keep them for.
            if let Some(account) = &self.account {
                if account.parent().is_some_and(Path::is_dir) {
                    let _ = atomic_write(account, &bytes);
                }
            }
        }
    }

    /// What an earlier run knew: left, highest, and looks so far. Given once for each kind.
    pub(crate) fn restore(&mut self, group: &str, now: SystemTime) -> Option<(u64, u64, usize)> {
        let key = key(group);
        if !self.unread.remove(&key) {
            return None;
        }
        let kind = self.kinds.get_mut(&key)?;
        let now = seconds(now);
        if now.saturating_sub(kind.seen) >= STALE {
            (kind.low_since, kind.due, kind.tried) = (None, None, 0);
            return None;
        }
        // Onshape never told a number for this kind: none left is not what 0 means here, and
        // `rest` knows the wait that was stated.
        if kind.highest == 0 {
            return None;
        }
        if kind.low_since.is_some() {
            // A clock that was set back must not turn the plan into days of waiting.
            let due = kind
                .due
                .unwrap_or(kind.last_low + MINUTE)
                .min(now + LONGEST_STEP + 20 * MINUTE);
            self.due
                .insert(group.to_owned(), UNIX_EPOCH + Duration::from_secs(due));
        }
        Some((kind.remaining, kind.highest, kind.tried))
    }

    /// The look that an earlier run had planned. Given once.
    pub(crate) fn due(&mut self, group: &str) -> Option<SystemTime> {
        self.due.remove(group)
    }

    /// Onshape told how many are left. `tried`: short pauses and looks before this answer.
    pub(crate) fn answered(
        &mut self,
        group: &str,
        now: SystemTime,
        (remaining, highest): (u64, u64),
        low: bool,
        tried: usize,
    ) {
        let now = seconds(now);
        self.heard.insert(key(group));
        let kind = self.kinds.entry(key(group)).or_default();
        let mut changed = false;
        if !kind.used && (low || remaining < highest / 2) {
            (kind.used, changed) = (true, true);
        }
        changed |= kind.used && highest > kind.highest;
        (kind.remaining, kind.highest) = (remaining, highest);
        kind.number_at = Some(now);
        // The clock was set back: how long it has been is not known.
        if kind.low_since.is_some_and(|since| now < since) {
            (kind.low_since, kind.last_low) = (Some(now), now);
        }
        if low {
            changed |= kind.low_since.is_none();
            kind.low_since.get_or_insert(now);
            kind.last_low = now;
            (kind.tried, kind.due) = (tried, None);
        } else if let Some(since) = kind.low_since.take() {
            // Back within the short pauses is no long wait.
            if tried > fetch::SHORT_WAITS.len() {
                kind.observe(kind.last_low.saturating_sub(since), now - since);
            }
            (kind.tried, kind.due) = (0, None);
            changed = true;
        }
        if changed {
            kind.seen = now;
            self.save();
        }
    }

    /// The last answer told no number: the one that is kept is for the pacing only.
    pub(crate) fn without_number(&mut self, group: &str) {
        if let Some(kind) = self.kinds.get_mut(&key(group)) {
            kind.number_at = None;
            if kind.used {
                self.save();
            }
        }
    }

    /// An answer that was no refusal, to a request sent at `sent`.
    pub(crate) fn given(&mut self, group: &str, sent: SystemTime) {
        let sent = seconds(sent);
        let asked = key(group);
        for key in same_day_as(asked.clone()) {
            let other = key != asked;
            self.count(key, sent, other);
        }
    }

    /// `other`: not this kind was asked for, but one that Onshape counts together with it.
    fn count(&mut self, key: String, sent: u64, other: bool) {
        let kind = self.kinds.entry(key).or_default();
        // The wait of the other kind of the same day can end later.
        let over = kind.until.take_if(|until| *until <= sent).is_some();
        // A wait that is over ends the day too, also one that began before the first one counted here.
        let same_day = over && std::mem::take(&mut kind.same_day);
        // No answer of its own says that this one is back, too.
        if over && other {
            (kind.low_since, kind.due, kind.tried) = (None, None, 0);
            (kind.remaining, kind.number_at) = (kind.highest, None);
        }
        if over && !same_day || kind.day.is_none_or(|day| sent < day || sent >= day + DAY) {
            (kind.day, kind.given) = (Some(sent), 0);
        }
        kind.given += 1;
        kind.most = kind.most.max(kind.given);
        // The person's own work can have made it too low, so it is learned again after a week.
        if sent.saturating_sub(kind.learned) >= STALE {
            kind.per_day = None;
        }
        let low = (1..=COUNTED).contains(&kind.highest) || kind.per_day.is_some();
        if over || low || kind.refused.is_some() {
            (kind.used, kind.seen) = (true, sent);
            self.save();
        }
    }

    /// Until when nothing of this kind is asked for: what Onshape said, also to an earlier run, or
    /// the end of the day once nine tenths of what it gives out in one are used.
    pub(crate) fn rest(&mut self, group: &str, now: SystemTime) -> Option<SystemTime> {
        let now = seconds(now);
        let key = key(group);
        // The others without a number cost Onshape little, such as the check who is signed in: a stop
        // there would hold up everything.
        let makes_files = makes_files(&key);
        let kind = self.kinds.get_mut(&key)?;
        let safe_number = kind.safe_number(makes_files);
        // A clock that was set back must not turn this into weeks.
        if kind.until.is_some_and(|until| until > now + STALE) {
            kind.until = None;
        }
        if kind.until.is_none() {
            let full = kind
                .per_day
                .is_some_and(|all| kind.given >= nine_tenths(all));
            let end = kind.day.map(|day| day + DAY + MARGIN);
            kind.until = end.filter(|&end| full && end > now && end <= now + DAY + MARGIN);
            // The number is not known, and a second refusal within 24 hours is not wanted: go on only
            // up to a number that is safe.
            if let (None, None, Some(refused)) = (kind.until, kind.per_day, kind.refused) {
                let end = refused + DAY + MARGIN;
                if safe_number && kind.given >= SAFE && (now..=now + DAY + MARGIN).contains(&end) {
                    (kind.until, kind.same_day) = (Some(end), true);
                }
            }
            if kind.until.is_some() {
                kind.low_since.get_or_insert(now);
                (kind.used, kind.seen) = (true, now);
                self.save();
            }
        }
        let until = self.kinds.get(&key)?.until?;
        (until > now).then(|| UNIX_EPOCH + Duration::from_secs(until))
    }

    /// With waiting off: until when nothing of this kind is asked for. Only a wait that is known
    /// already counts, and none begins here.
    pub(crate) fn held(&self, group: &str, now: SystemTime) -> Option<SystemTime> {
        let key = key(group);
        if !self.held.contains(&key) {
            return None;
        }
        let (now, until) = (seconds(now), self.kinds.get(&key)?.until?);
        // A clock that was set back must not turn this into weeks.
        (until > now && until <= now + STALE).then(|| UNIX_EPOCH + Duration::from_secs(until))
    }

    /// The next look of a kind that is low.
    pub(crate) fn planned(
        &mut self,
        group: &str,
        now: SystemTime,
        until: SystemTime,
        tried: usize,
    ) {
        let kind = self.kinds.entry(key(group)).or_default();
        kind.used = true;
        (kind.due, kind.tried, kind.seen) = (Some(seconds(until)), tried, seconds(now));
        self.save();
    }

    /// Onshape said itself when this kind is back: that is a length too.
    pub(crate) fn told(&mut self, group: &str, now: SystemTime, delay: Duration) {
        let now = seconds(now);
        let kind = self.kinds.entry(key(group)).or_default();
        let since = *kind.low_since.get_or_insert(now);
        let whole = now.saturating_sub(since).saturating_add(delay.as_secs());
        kind.observe(whole, whole);
        let end = now.saturating_add(delay.as_secs());
        (kind.used, kind.last_low, kind.seen) = (true, now, now);
        for key in same_day_as(key(group)) {
            self.kinds.entry(key).or_default().refused(now, end);
        }
        self.save();
    }

    /// Onshape took this request, and refused it in the answer about its file: that is a refusal,
    /// and nothing was given out. `for_a_day`: this kind then rests for 24 hours and the margin.
    /// Onshape did not say when its day began, so this tells nothing about the number of a day.
    pub(crate) fn refused_later(&mut self, group: &str, now: SystemTime, for_a_day: bool) {
        let now = seconds(now);
        for key in same_day_as(key(group)) {
            let kind = self.kinds.entry(key.clone()).or_default();
            kind.given = kind.given.saturating_sub(1);
            kind.most = kind.given;
            (kind.used, kind.seen, kind.refused) = (true, now, Some(now));
            if for_a_day {
                kind.until = kind.until.max(Some(now + DAY + MARGIN));
                kind.same_day = false;
                kind.low_since.get_or_insert(now);
                kind.last_low = now;
                self.held.insert(key);
            }
        }
        self.save();
    }

    /// A completed file is evidence about this kind, rather than about requests of other kinds.
    pub(crate) fn made_file(&mut self, group: &str, path: &str) {
        let kind = self.kinds.entry(key(group)).or_default();
        kind.made = kind.made.saturating_add(1);
        kind.daily_items.remove(&item_key(path));
        if kind.used {
            self.save();
        }
    }

    /// The same item failed on different days, with a file of this kind made in between.
    pub(crate) fn repeated_daily_item(&mut self, group: &str, path: &str, now: SystemTime) -> bool {
        let now = seconds(now);
        let kind = self.kinds.entry(key(group)).or_default();
        let item = item_key(path);
        let previous = kind.daily_items.get(&item).copied();
        let repeated =
            previous.is_some_and(|(at, made)| now.saturating_sub(at) >= DAY && kind.made > made);
        // Keep the first observation within a day, including files made after that refusal.
        if previous.is_none_or(|(at, _)| now < at || now.saturating_sub(at) >= DAY) {
            kind.daily_items.insert(item, (now, kind.made));
        }
        kind.used = true;
        self.save();
        repeated
    }

    /// How long this kind takes to come back, once two waits agree.
    pub(crate) fn learned(&self, group: &str) -> Option<Duration> {
        let kind = self.kinds.get(&key(group))?;
        length(&kind.waits).map(Duration::from_secs)
    }

    /// The limits of this site that an export can run into, for the window. A number counts only on
    /// the day on which Onshape gave it, and a limit that is used up only until it is over, or while
    /// this run looks at it again and again. What an earlier run left is for the pacing alone.
    pub(crate) fn view(&self, host: &str, now: SystemTime) -> Vec<overview::Limit> {
        let (site, now) = (key(host), seconds(now));
        self.kinds
            .iter()
            .filter_map(|(key, kind)| {
                let path = key.strip_prefix(&site)?;
                let name = match path.rsplit('/').next()? {
                    "features" => "features",
                    "featurescript" => "featurescript",
                    "bodydetails" => "body_details",
                    "sketches" => "sketches",
                    "step" => "step",
                    "translations" if path.starts_with("/assemblies/") => "assembly",
                    "translations" if path.starts_with("/drawings/") => "drawing",
                    _ => return None,
                };
                // Without a number, only a refusal that calls for safe pacing says anything.
                if kind.highest <= 1 && !kind.safe_number(makes_files(key)) {
                    return None;
                }
                let learned = length(&kind.waits);
                let over = kind.until.is_some_and(|until| until <= now);
                let until = kind.until.filter(|_| !over);
                let files = makes_files(key);
                let ends = kind.day.map(|day| day.saturating_add(DAY));
                // A look that is planned: until then nothing of this kind is asked for. One further
                // ahead than any look is from a clock that was set back.
                let planned = kind
                    .due
                    .is_some_and(|due| due > now && due <= now + LONGEST_STEP + 20 * MINUTE);
                let looked = self.heard.contains(key) && now.saturating_sub(kind.last_low) < DAY;
                // The number of files is that of a minute: short pauses are no news.
                let long = !files || kind.tried > fetch::SHORT_WAITS.len();
                let closed = until.is_some() || long && (planned || looked);
                // Refused once more after the end that Onshape had given.
                let again = kind.until.is_some_and(|until| kind.last_low > until);
                let low_since = kind.low_since.filter(|_| (!over || again) && closed);
                // The day on which the number was given can be over by now.
                let number_ends = kind
                    .number_at
                    .filter(|&at| at <= now && kind.day.is_none_or(|day| at >= day))
                    .map(|at| (at + DAY).min(ends.unwrap_or(u64::MAX)))
                    .filter(|&end| end > now && !over);
                let left = match kind.low_since {
                    _ if files => None,
                    Some(_) => low_since.map(|_| kind.remaining),
                    None => number_ends.map(|_| kind.remaining),
                };
                let day_ends = ends.filter(|&end| end > now && (!over || kind.same_day));
                let made = files.then(|| day_ends.map_or(0, |_| kind.given));
                let usual = overview::usual_a_day(name);
                let more = usual.is_some_and(|usual| kind.most > usual);
                let a_day = kind
                    .per_day
                    .map(nine_tenths)
                    .or_else(|| kind.safe_number(files).then_some(SAFE));
                Some(overview::Limit {
                    kind: name,
                    left,
                    made,
                    // The same number that the sentence about a day names.
                    made_of: kind
                        .per_day
                        .or(a_day)
                        .or(usual.filter(|_| !more))
                        .filter(|&all| made.is_some_and(|made| made <= all)),
                    known_until: if files {
                        day_ends
                    } else if low_since.is_some() {
                        Some(kind.last_low + DAY)
                    } else {
                        number_ends
                    }
                    .map(|at| at * 1000),
                    highest: kind.highest,
                    waiting: low_since.is_some(),
                    low_since: low_since.map(|since| since * 1000),
                    back_at: until
                        .or_else(|| Some(low_since? + learned?))
                        .map(|at| at * 1000),
                    used_up: until.is_some(),
                    per_day: kind.per_day,
                    a_day: a_day.or_else(|| more.then_some(kind.most)),
                    refused: kind
                        .refused
                        .is_some_and(|at| now.saturating_sub(at) < STALE),
                    learned_seconds: learned,
                    last_wait: kind.waits.last().copied(),
                })
            })
            .collect()
    }

    /// How long to wait before the next look. `usual`: the step when much is left and nothing is
    /// known (today's step). Each look takes one of what is `left`.
    pub(crate) fn step(
        &self,
        group: &str,
        now: SystemTime,
        left: u64,
        usual: Duration,
    ) -> Duration {
        let kind = self.kinds.get(&key(group));
        let elapsed = kind
            .and_then(|kind| kind.low_since)
            .map_or(0, |since| seconds(now).saturating_sub(since));
        let scarce = left <= SCARCE;
        let ahead = kind
            .and_then(|kind| length(&kind.waits))
            .filter(|&length| elapsed < length);
        if let Some(length) = ahead {
            let to_go = length - elapsed + MINUTE;
            let step = if scarce { LONGEST_STEP } else { HOUR };
            return Duration::from_secs(if to_go <= step + 20 * MINUTE {
                to_go
            } else {
                step
            });
        }
        Duration::from_secs(if !scarce {
            if elapsed >= 6 * HOUR {
                HOUR
            } else {
                usual.as_secs()
            }
        } else if left <= 3 {
            LONGEST_STEP
        } else {
            (elapsed / 2).clamp(20 * MINUTE, LONGEST_STEP)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::tmp_dir;
    use std::cell::Cell;
    use std::collections::VecDeque;

    const FEATURES: &str = "/partstudios/d/a/m/b/e/c/features";
    /// Wall time at the start: 30 days after 1970, so that it can be set back.
    const START: u64 = 30 * 24 * HOUR;

    fn hours(n: u64) -> Duration {
        Duration::from_secs(n * HOUR)
    }

    /// Running time and wall time, which the person can change.
    #[derive(Default)]
    struct Time {
        run: Cell<Duration>,
        set_back: Cell<Duration>,
        /// Stop the export, or set the clock back, at this running time.
        stop_at: Cell<Option<Duration>>,
        set_back_at: Cell<Option<Duration>>,
        stop: Arc<AtomicBool>,
    }
    impl Clock for Time {
        fn now(&self) -> SystemTime {
            UNIX_EPOCH + Duration::from_secs(START) + self.run.get() - self.set_back.get()
        }
        fn monotonic(&self) -> Duration {
            self.run.get()
        }
        fn sleep(&self, d: Duration) {
            self.run.set(self.run.get() + d);
            if self.stop_at.get().is_some_and(|at| self.run.get() >= at) {
                self.stop_at.set(None);
                self.stop.store(true, Ordering::Relaxed);
            }
            if self
                .set_back_at
                .get()
                .is_some_and(|at| self.run.get() >= at)
            {
                self.set_back_at.set(None);
                self.set_back.set(hours(72));
            }
        }
    }

    /// One kind of request with a limit: a period from the first request in it, or each request
    /// coming back a period after it was made.
    struct Onshape<'a> {
        time: &'a Time,
        limit: u64,
        period: Duration,
        /// Running time at which the period becomes another one.
        change: Option<(Duration, Duration)>,
        sliding: bool,
        made: VecDeque<Duration>,
        refused: usize,
        asked: Vec<Duration>,
    }
    impl<'a> Onshape<'a> {
        fn new(time: &'a Time, limit: u64, period: Duration) -> Self {
            Self {
                time,
                limit,
                period,
                change: None,
                sliding: false,
                made: VecDeque::new(),
                refused: 0,
                asked: Vec::new(),
            }
        }
    }
    impl Transport for Onshape<'_> {
        fn call(
            &mut self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<Value>,
            _: bool,
        ) -> Result<Response, String> {
            let now = self.time.run.get();
            self.asked.push(now);
            if let Some((at, period)) = self.change {
                if now >= at {
                    self.period = period;
                }
            }
            if self.sliding {
                while self.made.front().is_some_and(|&t| now - t >= self.period) {
                    self.made.pop_front();
                }
            } else if self.made.front().is_some_and(|&t| now - t >= self.period) {
                self.made.clear();
            }
            let full = self.made.len() as u64 >= self.limit;
            if full {
                self.refused += 1;
            } else {
                self.made.push_back(now);
            }
            Ok(Response {
                status: if full { 429 } else { 200 },
                text: "{}".into(),
                retry_after: None,
                remaining: Some(self.limit - self.made.len() as u64),
            })
        }
    }

    /// Asks until the running time `end`, or until the export is stopped. Returns what was
    /// learned by then.
    fn export(
        onshape: &mut Onshape<'_>,
        time: &Time,
        state: Option<&Path>,
        end: Duration,
    ) -> Option<Duration> {
        let mut f = Fetcher::new(
            onshape,
            time,
            &|_| {},
            time.stop.clone(),
            Duration::from_secs(2),
        );
        f.wait_for_allowance = true;
        f.limits = Limits::load(state);
        while time.run.get() < end {
            if let Err(e) = f.call("GET", FEATURES, "", None, false, false) {
                assert_eq!(e, "Export stopped.");
                break;
            }
        }
        f.limits.learned(&format!(
            "cad.onshape.com{}",
            fetch::endpoint_group(FEATURES)
        ))
    }

    #[test]
    fn the_window_sees_only_what_is_known() {
        let mut limits = Limits::default();
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(s);
        let group = |path: &str| format!("cad.onshape.com{path}");
        limits.answered(&group(FEATURES), at(1000), (90, 100), false, 0);
        limits.answered(&group("/documents"), at(1000), (900, 1000), false, 0);
        limits.answered("other.onshape.com/x/features", at(1000), (5, 9), false, 0);
        let view = limits.view("cad.onshape.com", at(1000));
        assert_eq!(view.len(), 1, "{view:?}");
        assert_eq!(
            (view[0].kind, view[0].left, view[0].highest),
            ("features", Some(90), 100)
        );
        assert_eq!((view[0].waiting, view[0].back_at), (false, None));
        // Low, and nothing measured yet: no time.
        limits.answered(&group(FEATURES), at(2000), (9, 100), true, 0);
        let view = limits.view("cad.onshape.com", at(2000));
        assert_eq!((view[0].waiting, view[0].back_at), (true, None));
        // Two waits that agree.
        let kind = limits.kinds.get_mut(&key(&group(FEATURES))).unwrap();
        kind.waits = vec![(17_000, 18_000), (17_100, 18_100)];
        let view = limits.view("cad.onshape.com", at(2000));
        assert_eq!(view[0].learned_seconds, Some(18_000));
        assert_eq!(view[0].back_at, Some(20_000_000));
    }

    #[test]
    fn a_minute_is_not_something_to_learn() {
        let time = Time::default();
        let mut onshape = Onshape::new(&time, 10, Duration::from_secs(MINUTE));
        assert_eq!(export(&mut onshape, &time, None, hours(1)), None);
        assert_eq!(onshape.refused, 0);
    }

    #[test]
    fn periods_of_hours_are_learned_without_a_refusal() {
        for period in [1, 5, 12, 24] {
            let time = Time::default();
            let mut onshape = Onshape::new(&time, 500, hours(period));
            let learned = export(&mut onshape, &time, None, hours(4 * period + 6)).unwrap();
            // Measured from when it ran low, which was 15 minutes after the period began.
            let most = if period < 24 {
                70 * MINUTE
            } else {
                4 * HOUR + 10 * MINUTE
            };
            assert!(
                learned >= hours(period) - Duration::from_secs(20 * MINUTE),
                "{learned:?}"
            );
            assert!(
                learned <= hours(period) + Duration::from_secs(most),
                "{learned:?}"
            );
            assert_eq!(onshape.refused, 0, "{period} h");
        }
    }

    #[test]
    fn a_small_limit_of_12_hours_is_never_refused() {
        let time = Time::default();
        let mut onshape = Onshape::new(&time, 100, hours(12));
        assert!(export(&mut onshape, &time, None, hours(60)).is_some());
        assert_eq!(onshape.refused, 0);
    }

    #[test]
    fn a_refill_that_slides_is_never_refused() {
        let time = Time::default();
        let mut onshape = Onshape::new(&time, 500, hours(2));
        onshape.sliding = true;
        export(&mut onshape, &time, None, hours(24));
        assert_eq!(onshape.refused, 0);
        assert!(onshape.asked.len() > 2000, "{}", onshape.asked.len());
    }

    #[test]
    fn a_period_that_changes_is_learned_again() {
        let time = Time::default();
        let mut onshape = Onshape::new(&time, 500, hours(1));
        onshape.change = Some((hours(6), hours(5)));
        let learned = export(&mut onshape, &time, None, hours(36)).unwrap();
        assert!(
            learned >= hours(5) - Duration::from_secs(20 * MINUTE),
            "{learned:?}"
        );
        assert!(
            learned <= hours(6) + Duration::from_secs(10 * MINUTE),
            "{learned:?}"
        );
        assert_eq!(onshape.refused, 0);
    }

    #[test]
    fn a_restart_in_a_wait_sends_only_the_look_that_was_due() {
        let dir = tmp_dir("limits-restart");
        let state = dir.join("state.json");
        let time = Time::default();
        time.stop_at.set(Some(hours(2)));
        let mut onshape = Onshape::new(&time, 500, hours(5));
        export(&mut onshape, &time, Some(&state), hours(12));
        let before = onshape.asked.len();
        let last = onshape.asked[before - 1];
        time.stop.store(false, Ordering::Relaxed);
        export(&mut onshape, &time, Some(&state), hours(7));
        let step = onshape.asked[before] - last;
        assert!(step >= Duration::from_secs(19 * MINUTE), "{step:?}");
        assert!(step <= Duration::from_secs(21 * MINUTE), "{step:?}");
        assert_eq!(onshape.refused, 0);
        let text = std::fs::read_to_string(file(&state)).unwrap();
        assert!(!text.contains("onshape.com"), "{text}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_file_is_the_same_as_none() {
        let dir = tmp_dir("limits-damaged");
        let state = dir.join("state.json");
        std::fs::write(file(&state), b"{\"version\":1,\"kinds\":[").unwrap();
        let time = Time::default();
        let mut onshape = Onshape::new(&time, 500, hours(1));
        export(&mut onshape, &time, Some(&state), hours(2));
        assert_eq!(onshape.refused, 0);
        let bytes = std::fs::read(file(&state)).unwrap();
        assert!(serde_json::from_slice::<Saved>(&bytes).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_clock_set_back_does_not_stall_a_wait() {
        let time = Time::default();
        time.set_back_at.set(Some(hours(2)));
        let mut onshape = Onshape::new(&time, 500, hours(5));
        export(&mut onshape, &time, None, hours(12));
        assert_eq!(onshape.refused, 0);
        // The second window was used too, not three days later.
        assert!(onshape.asked.len() > 800, "{}", onshape.asked.len());
    }

    #[test]
    fn waits_that_agree_give_a_length() {
        assert_eq!(length(&[(100, 200)]), None);
        assert_eq!(length(&[(100, 200), (150, 300)]), Some(200));
        // One surprise: nothing is known until two agree again.
        assert_eq!(length(&[(100, 200), (150, 300), (5000, 6000)]), None);
        let waits = [(100, 200), (5000, 6000), (5500, 6200)];
        assert_eq!(length(&waits), Some(6000));
    }

    const STEP: &str = "cad.onshape.com/partstudios/d/*/w/*/e/*/export/step";

    #[test]
    fn a_day_that_ended_with_a_refusal_shows_how_many_there_are() {
        let dir = tmp_dir("limits-day");
        let state = dir.join("state.json");
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let mut limits = Limits::load(Some(&state));
        // What the number of a minute looks like.
        limits.answered(STEP, at(0), (9, 10), false, 0);
        for n in 0..80 {
            assert_eq!(limits.rest(STEP, at(n * 20)), None);
            limits.given(STEP, at(n * 20));
        }
        // Onshape gives a day from the first one.
        limits.told(STEP, at(1600), Duration::from_secs(DAY - 1600));
        let back = at(DAY + MARGIN);
        assert_eq!(limits.rest(STEP, at(1601)), Some(back));
        let view = limits.view("cad.onshape.com", at(1601));
        assert_eq!((view[0].per_day, view[0].used_up), (Some(80), true));
        assert_eq!(view[0].back_at, Some((START + DAY + MARGIN) * 1000));
        // The next day it stops by itself, also when it was started again in between.
        for n in 0..72 {
            let mut limits = Limits::load(Some(&state));
            let now = DAY + MARGIN + n * 20;
            assert_eq!(limits.rest(STEP, at(now)), None, "{n}");
            limits.given(STEP, at(now));
        }
        let mut limits = Limits::load(Some(&state));
        let now = at(DAY + MARGIN + 72 * 20);
        assert_eq!(limits.rest(STEP, now), Some(at(2 * (DAY + MARGIN))));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_part_of_a_day_does_not_show_how_many_there_are() {
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let mut limits = Limits::default();
        limits.answered(STEP, at(0), (9, 10), false, 0);
        limits.given(STEP, at(0));
        // Others were made hours before the first one here.
        limits.told(STEP, at(60), hours(10));
        assert_eq!(limits.view("cad.onshape.com", at(60))[0].per_day, None);
        assert!(limits.rest(STEP, at(120)).is_some());
        // The next day begins when that wait is over. Not more is asked for than is safe, until 24
        // hours after the refusal.
        let next = 60 + 10 * HOUR + MARGIN;
        for n in 0..SAFE {
            assert_eq!(limits.rest(STEP, at(next + n)), None);
            limits.given(STEP, at(next + n));
        }
        let safe = 60 + DAY + MARGIN;
        assert_eq!(limits.rest(STEP, at(next + SAFE)), Some(at(safe)));
        // Then the day goes on, and the second refusal shows its number.
        for n in 0..15 {
            assert_eq!(limits.rest(STEP, at(safe + n)), None);
            limits.given(STEP, at(safe + n));
        }
        limits.told(
            STEP,
            at(safe + 50),
            Duration::from_secs(next + DAY - safe - 50),
        );
        let view = |limits: &Limits, now| limits.view("cad.onshape.com", at(now));
        assert_eq!(view(&limits, safe + 50)[0].per_day, Some(95));
        // A clock that was wrong does not stop the export for weeks.
        assert_eq!(limits.rest(STEP, UNIX_EPOCH), None);
        // After a week the number is learned again.
        limits.given(STEP, at(safe + 50 + STALE));
        assert_eq!(view(&limits, safe + 50 + STALE)[0].per_day, None);
    }

    #[test]
    fn the_shown_day_uses_the_same_number_as_pacing() {
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        for highest in [0, 10] {
            let mut limits = Limits::default();
            limits.answered(STEP, at(0), (highest, highest), false, 0);
            limits.given(STEP, at(0));
            limits.told(STEP, at(60), hours(10));
            let next = 60 + 10 * HOUR + MARGIN;
            assert_eq!(limits.view("cad.onshape.com", at(61))[0].a_day, Some(SAFE));
            for n in 0..SAFE {
                assert_eq!(limits.rest(STEP, at(next + n)), None);
                limits.given(STEP, at(next + n));
            }
            assert_eq!(
                limits.rest(STEP, at(next + SAFE)),
                Some(at(60 + DAY + MARGIN))
            );
            // A partial day's refusal did not teach a number. The window must use 80, too.
            let view = limits.view("cad.onshape.com", at(next + SAFE));
            assert_eq!((view[0].per_day, view[0].a_day), (None, Some(SAFE)));
        }
        // A complete day already uses nine tenths for both pacing and the window.
        let mut limits = Limits::default();
        limits.answered(STEP, at(0), (9, 10), false, 0);
        for n in 0..100 {
            limits.given(STEP, at(n));
        }
        limits.told(STEP, at(100), Duration::from_secs(DAY - 100));
        let next = DAY + MARGIN;
        let each = limits.view("cad.onshape.com", at(101))[0].a_day.unwrap();
        assert_eq!(each, 90);
        for n in 0..each {
            assert_eq!(limits.rest(STEP, at(next + n)), None);
            limits.given(STEP, at(next + n));
        }
        assert_eq!(
            limits.rest(STEP, at(next + each)),
            Some(at(next + DAY + MARGIN))
        );
    }

    #[test]
    fn another_folder_knows_what_was_used_up() {
        let dir = tmp_dir("limits-other-folder");
        let profile = dir.join("profile");
        std::fs::create_dir(&profile).unwrap();
        let (one, two) = (dir.join("one.json"), dir.join("two.json"));
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let mut limits = Limits::load_shared(Some(&one), &profile);
        for n in 0..100 {
            limits.given(STEP, at(n));
        }
        limits.told(STEP, at(100), Duration::from_secs(DAY - 100));
        let next = Some(at(DAY + MARGIN));
        assert_eq!(limits.rest(STEP, at(200)), next);

        let mut other = Limits::load_shared(Some(&two), &profile);
        assert_eq!(other.rest(STEP, at(300)), next);
        // What the second folder uses, the first one knows later.
        for n in 0..90 {
            other.given(STEP, at(DAY + MARGIN + n));
        }
        let later = at(DAY + MARGIN + 100);
        assert!(other.rest(STEP, later).is_some());
        let mut first = Limits::load_shared(Some(&one), &profile);
        assert_eq!(first.rest(STEP, later), other.rest(STEP, later));
        // Without the sign-in it is another account's start.
        std::fs::remove_dir_all(&profile).unwrap();
        let three = dir.join("three.json");
        let mut fresh = Limits::load_shared(Some(&three), &profile);
        assert_eq!(fresh.rest(STEP, later), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_repeated_daily_item_needs_another_file_of_its_kind_in_between() {
        let dir = tmp_dir("limits-daily-item");
        let state = dir.join("state.json");
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let mut limits = Limits::load(Some(&state));
        assert!(!limits.repeated_daily_item(STEP, "one", at(0)));
        // The same day is not enough.
        assert!(!limits.repeated_daily_item(STEP, "one", at(60)));
        // No file since the last refusal is not enough, either.
        assert!(!limits.repeated_daily_item(STEP, "one", at(DAY + 60)));
        limits.made_file("cad.onshape.com/drawings/translations", "drawing");
        assert!(!limits.repeated_daily_item(STEP, "one", at(2 * DAY + 60)));
        limits.made_file(STEP, "two");
        let mut limits = Limits::load(Some(&state));
        assert!(limits.repeated_daily_item(STEP, "one", at(3 * DAY + 60)));
        // A successful file of the item itself clears that evidence.
        limits.made_file(STEP, "one");
        assert!(!limits.repeated_daily_item(STEP, "one", at(4 * DAY + 60)));
        // A second refusal on the same day keeps the evidence from the first one.
        assert!(!limits.repeated_daily_item(STEP, "three", at(5 * DAY)));
        limits.made_file(STEP, "two");
        assert!(!limits.repeated_daily_item(STEP, "three", at(5 * DAY + 60)));
        assert!(limits.repeated_daily_item(STEP, "three", at(6 * DAY)));
        // Neither ids nor paths of items are kept in the file.
        let saved = std::fs::read_to_string(file(&state)).unwrap();
        assert!(!saved.contains("one"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn shapes_and_assemblies_are_counted_together() {
        let assembly = "cad.onshape.com/assemblies/d/*/w/*/e/*/translations";
        let drawing = "cad.onshape.com/drawings/d/*/w/*/e/*/translations";
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let mut limits = Limits::default();
        for group in [STEP, assembly] {
            limits.answered(group, at(0), (9, 10), false, 0);
        }
        for n in 0..60 {
            limits.given(STEP, at(n));
        }
        for n in 60..90 {
            limits.given(assembly, at(n));
        }
        limits.told(STEP, at(90), Duration::from_secs(DAY - 90));
        // The other one is not asked for either, and the day's number is that of both.
        let back = Some(at(DAY + MARGIN));
        assert_eq!(limits.rest(STEP, at(100)), back);
        assert_eq!(limits.rest(assembly, at(100)), back);
        assert_eq!(limits.rest(drawing, at(100)), None);
        assert!(limits
            .view("cad.onshape.com", at(100))
            .iter()
            .all(|limit| limit.per_day == Some(90)));
        // The next day stops at nine tenths, whichever was made.
        let next = DAY + MARGIN;
        for n in 0..81 {
            let group = if n % 2 == 0 { STEP } else { assembly };
            assert_eq!(limits.rest(group, at(next + n)), None, "{n}");
            limits.given(group, at(next + n));
        }
        assert!(limits.rest(STEP, at(next + 81)).is_some());
        assert!(limits.rest(assembly, at(next + 81)).is_some());
    }

    #[test]
    fn a_wait_that_is_over_is_not_shown_as_used_up() {
        let assembly = "cad.onshape.com/assemblies/d/*/w/*/e/*/translations";
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let mut limits = Limits::default();
        limits.answered(STEP, at(0), (9, 10), false, 0);
        limits.answered(assembly, at(60), (0, 10), true, 0);
        limits.told(assembly, at(60), Duration::from_secs(DAY - 60));
        let shown = |limits: &Limits, now| {
            let mut view = limits.view("cad.onshape.com", at(now));
            view.sort_by_key(|limit| limit.kind);
            let told = view
                .iter()
                .map(|l| (l.kind, l.used_up, l.waiting, l.made, l.back_at.is_some()));
            told.collect::<Vec<_>>()
        };
        let before = [
            ("assembly", true, true, Some(0), true),
            ("step", true, false, Some(0), true),
        ];
        // The wait ends 10 minutes after the day.
        let end = DAY + MARGIN;
        assert_eq!(shown(&limits, end - 1), before);
        let after = |made: u64| {
            [
                ("assembly", false, false, Some(made), false),
                ("step", false, false, Some(made), false),
            ]
        };
        // Over, also before anything was asked for again.
        assert_eq!(shown(&limits, end), after(0));
        // The shapes go on, and Onshape counts both together.
        assert_eq!(limits.rest(STEP, at(end)), None);
        limits.given(STEP, at(end));
        limits.answered(STEP, at(end), (8, 10), false, 0);
        assert_eq!(shown(&limits, end + 1), after(1));
    }

    #[test]
    fn numbers_of_an_earlier_day_are_not_shown_as_todays() {
        let dir = tmp_dir("limits-earlier-day");
        let state = dir.join("state.json");
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let of = |kind: &str| format!("cad.onshape.com/partstudios/d/*/w/*/e/*/{kind}");
        let mut limits = Limits::load(Some(&state));
        for (kind, numbers) in [
            ("features", (75, 100)),
            ("featurescript", (78, 100)),
            ("sketches", (200, 500)),
        ] {
            limits.answered(&of(kind), at(0), numbers, false, 0);
            limits.given(&of(kind), at(0));
        }
        limits.answered(STEP, at(0), (8, 10), false, 0);
        for n in 0..22 {
            limits.given(STEP, at(n));
        }
        // Used up, and Onshape did not say until when.
        limits.answered(&of("bodydetails"), at(60), (0, 500), true, 0);
        let shown = |limits: &Limits, now| {
            let view = limits.view("cad.onshape.com", at(now));
            let told = view.into_iter().map(|l| {
                assert!(!l.used_up && l.back_at.is_none());
                (l.kind, (l.left, l.waiting, l.made, l.made_of))
            });
            told.collect::<BTreeMap<_, _>>()
        };
        let number = |left| (Some(left), false, None, None);
        let unknown = (None, false, None, None);
        // The run itself is waiting for it.
        assert_eq!(
            shown(&limits, 61)["body_details"],
            (Some(0), true, None, None)
        );

        // A restart on the same day: the numbers are still those of this day. Nothing holds up the
        // kind that ran low, because the next request looks at once.
        let same = shown(&Limits::load(Some(&state)), HOUR);
        assert_eq!(same["features"], number(75));
        assert_eq!(same["featurescript"], number(78));
        assert_eq!(same["sketches"], number(200));
        assert_eq!(same["body_details"], unknown);
        assert_eq!(same["step"], (None, false, Some(22), Some(90)));

        // Yesterday, and three days ago, also without a restart.
        for later in [DAY + HOUR, 3 * DAY] {
            for limits in [&limits, &Limits::load(Some(&state))] {
                let old = shown(limits, later);
                for kind in ["features", "featurescript", "sketches", "body_details"] {
                    assert_eq!(old[kind], unknown, "{kind} after {later}");
                }
                assert_eq!(old["step"], (None, false, Some(0), Some(90)));
            }
        }
        // The pacing keeps what it learned, and the first answer brings today's number.
        let mut next = Limits::load(Some(&state));
        let now = 3 * DAY;
        assert_eq!(next.restore(&of("bodydetails"), at(now)), Some((0, 500, 0)));
        next.given(&of("features"), at(now));
        next.answered(&of("features"), at(now), (99, 100), false, 0);
        assert_eq!(shown(&next, now + 1)["features"], number(99));
        assert_eq!(shown(&next, now + 1)["featurescript"], unknown);

        // A look that an earlier run had planned is still ahead: this kind is closed until then.
        limits.planned(&of("bodydetails"), at(100), at(4 * HOUR), 3);
        let restarted = Limits::load(Some(&state));
        assert!(shown(&restarted, HOUR)["body_details"].1);
        assert_eq!(shown(&restarted, 5 * HOUR)["body_details"], unknown);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_refusal_without_a_number_shows_no_number() {
        let features = format!("cad.onshape.com{FEATURES}");
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let mut limits = Limits::default();
        let shown = |limits: &Limits, now| {
            let limit = limits.view("cad.onshape.com", at(now)).remove(0);
            (limit.left, limit.waiting, limit.used_up)
        };
        limits.answered(&features, at(0), (50, 100), false, 0);
        limits.told(&features, at(10), hours(1));
        assert_eq!(shown(&limits, 11), (Some(50), true, true));
        // Over, and refused once more, without a time: it is closed all the same.
        let end = HOUR + 10 + MARGIN;
        assert_eq!(shown(&limits, end), (None, false, false));
        limits.answered(&features, at(end + 5), (0, 100), true, 0);
        assert_eq!(shown(&limits, end + 6), (Some(0), true, false));
        // It goes on, and no answer told how many are left.
        limits.given(&features, at(end + 70));
        limits.answered(&features, at(end + 70), (100, 100), false, 1);
        limits.without_number(&features);
        assert_eq!(shown(&limits, end + 71), (None, false, false));
        limits.answered(&features, at(end + 80), (98, 100), false, 0);
        assert_eq!(shown(&limits, end + 81), (Some(98), false, false));
    }

    #[test]
    fn a_day_with_more_than_usual_is_what_a_day_brings() {
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let mut limits = Limits::default();
        limits.answered(STEP, at(0), (9, 10), false, 0);
        let day = |limits: &Limits, now| {
            let limit = limits.view("cad.onshape.com", at(now)).remove(0);
            (limit.per_day, limit.a_day)
        };
        for n in 0..90 {
            limits.given(STEP, at(n));
        }
        // 90 are the usual number.
        assert_eq!(day(&limits, 90), (None, None));
        for n in 90..120 {
            limits.given(STEP, at(n));
        }
        assert_eq!(day(&limits, 120), (None, Some(120)));
        // The next day has only begun: the 120 stay.
        for n in 0..50 {
            limits.given(STEP, at(DAY + n));
        }
        assert_eq!(day(&limits, DAY + 50), (None, Some(120)));
        // Refused after 50 on this day: the export asks for nine tenths of that, 45.
        limits.told(STEP, at(DAY + 50), Duration::from_secs(DAY - 50));
        assert_eq!(day(&limits, DAY + 51), (Some(50), Some(45)));
    }

    #[test]
    fn a_refusal_in_the_answer_about_a_file_stops_the_kind_for_a_day() {
        let assembly = "cad.onshape.com/assemblies/d/*/w/*/e/*/translations";
        let drawing = "cad.onshape.com/drawings/d/*/w/*/e/*/translations";
        let dir = tmp_dir("limits-answer");
        let state = dir.join("state.json");
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let mut limits = Limits::load(Some(&state));
        limits.answered(STEP, at(0), (9, 10), false, 0);
        for n in 0..3 {
            limits.given(STEP, at(n));
        }
        limits.refused_later(STEP, at(60), true);
        assert_eq!(limits.kinds[&key(STEP)].given, 2);
        // The same after a restart, for both kinds of the day, with waiting on and off.
        let back = at(60 + DAY + MARGIN);
        let just_before = back - Duration::from_secs(1);
        for mut limits in [limits, Limits::load(Some(&state))] {
            for group in [STEP, assembly] {
                assert_eq!(limits.held(group, just_before), Some(back));
                assert_eq!(limits.rest(group, just_before), Some(back));
                assert_eq!(limits.held(group, back), None);
                assert_eq!(limits.rest(group, back), None);
            }
            assert_eq!(limits.rest(drawing, at(61)), None);
            // It tells nothing about the number of a day. A new day begins after it.
            assert_eq!(limits.view("cad.onshape.com", at(61))[0].per_day, None);
            limits.given(STEP, back);
            let kind = &limits.kinds[&key(STEP)];
            assert_eq!((kind.given, kind.until), (1, None));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_refusal_that_names_a_shorter_time_does_not_stop_the_day() {
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let mut limits = Limits::default();
        limits.given(STEP, at(0));
        limits.refused_later(STEP, at(5), false);
        let kind = &limits.kinds[&key(STEP)];
        assert_eq!((kind.given, kind.refused), (0, Some(START + 5)));
        assert_eq!(limits.rest(STEP, at(6)), None);
    }

    #[test]
    fn without_waiting_only_a_wait_from_before_counts() {
        let dir = tmp_dir("limits-held");
        let state = dir.join("state.json");
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let mut limits = Limits::load(Some(&state));
        limits.told(STEP, at(0), hours(2));
        assert_eq!(limits.held(STEP, at(1)), None);
        let limits = Limits::load(Some(&state));
        assert_eq!(limits.held(STEP, at(1)), Some(at(2 * HOUR + MARGIN)));
        assert_eq!(limits.held(STEP, at(2 * HOUR + MARGIN)), None);
        // A clock that was wrong does not stop anything for weeks.
        assert_eq!(limits.held(STEP, UNIX_EPOCH), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_old_wait_for_versions_counts_only_when_it_ends_after_the_newer_entry() {
        let versions = "cad.onshape.com/partstudios/d/*/v/*/e/*/export/step";
        let dir = tmp_dir("limits-old-wait");
        let state = dir.join("state.json");
        let end = START + 7200;
        for (seen, carried) in [(end - 60, true), (end, false), (end + 60, false)] {
            let mut saved = json!({"version": 1, "kinds": {}});
            saved["kinds"][key(versions)] =
                json!({"seen": START, "day": START, "until": end, "refused": START, "used": true});
            saved["kinds"][key(STEP)] =
                json!({"seen": seen, "day": START, "given": 5, "used": true});
            std::fs::write(file(&state), saved.to_string()).unwrap();
            let limits = Limits::load(Some(&state));
            let kind = &limits.kinds[&key(STEP)];
            assert_eq!(kind.until, carried.then_some(end), "{seen}");
            assert_eq!((kind.given, kind.refused), (5, Some(START)), "{seen}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_later_wait_of_assemblies_outlives_a_shape() {
        let assembly = "cad.onshape.com/assemblies/d/*/w/*/e/*/translations";
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let mut limits = Limits::default();
        limits
            .kinds
            .entry(key(assembly))
            .or_default()
            .refused(START, START + 7200);
        limits.given(STEP, at(60));
        assert_eq!(limits.rest(STEP, at(120)), None);
        assert_eq!(limits.rest(assembly, at(120)), Some(at(7200 + MARGIN)));
    }

    #[test]
    fn a_wait_for_versions_is_kept_whichever_was_used_last() {
        let versions = "cad.onshape.com/partstudios/d/*/v/*/e/*/export/step";
        let workspaces = "cad.onshape.com/partstudios/d/*/w/*/e/*/export/step";
        let dir = tmp_dir("limits-versions");
        let state = dir.join("state.json");
        let back = UNIX_EPOCH + Duration::from_secs(START + 72000 + MARGIN);
        for (waits, other) in [(versions, workspaces), (workspaces, versions)] {
            for seen in [START - 60, START + 60] {
                let mut saved = json!({"version": 1, "kinds": {}});
                saved["kinds"][key(waits)] = json!({"remaining": 0, "highest": 10, "seen": START,
                    "low_since": START, "last_low": START, "waits": [[72000, 72000]], "used": true});
                saved["kinds"][key(other)] =
                    json!({"remaining": 9, "highest": 10, "seen": seen, "used": true});
                std::fs::write(file(&state), saved.to_string()).unwrap();
                let mut limits = Limits::load(Some(&state));
                let now = UNIX_EPOCH + Duration::from_secs(START + 3600);
                assert_eq!(limits.rest(workspaces, now), Some(back), "{waits} {seen}");
                assert_eq!(limits.kinds.len(), 1);
                let kind = limits.kinds.values().next().unwrap();
                assert_eq!(kind.refused, Some(START));
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_kind_without_a_number_is_not_taken_for_used_up_at_the_next_start() {
        let group = "cad.onshape.com/users/sessioninfo";
        let dir = tmp_dir("limits-no-number");
        let state = dir.join("state.json");
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let mut limits = Limits::load(Some(&state));
        limits.told(group, at(0), hours(2));
        let later = STALE + HOUR;
        let mut limits = Limits::load(Some(&state));
        assert_eq!(limits.restore(group, at(later)), None);
        assert_eq!(limits.rest(group, at(later)), None);
        limits.given(group, at(later));
        let mut limits = Limits::load(Some(&state));
        assert_eq!(limits.restore(group, at(later + 60)), None);
        assert_eq!(limits.due(group), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_refused_sign_in_check_does_not_stop_the_day() {
        let at = |s: u64| UNIX_EPOCH + Duration::from_secs(START + s);
        let stops = |group: &str| {
            let mut limits = Limits::default();
            limits.told(group, at(0), hours(2));
            let next = 2 * HOUR + MARGIN;
            for n in 0..=SAFE {
                if limits.rest(group, at(next + n)).is_some() {
                    return true;
                }
                limits.given(group, at(next + n));
            }
            false
        };
        assert!(!stops("cad.onshape.com/users/sessioninfo"));
        assert!(!stops("cad.onshape.com/translations/*"));
        assert!(stops("cad.onshape.com/drawings/d/*/w/*/e/*/translations"));
        assert!(stops(STEP));
    }

    #[test]
    fn a_time_from_an_earlier_version_is_still_waited_for() {
        let dir = tmp_dir("limits-earlier");
        let state = dir.join("state.json");
        let saved = json!({"version": 1, "kinds": {key(STEP): {
            "remaining": 5, "highest": 10, "tried": 0, "seen": START, "low_since": START,
            "last_low": START, "due": null, "waits": [[85007, 85007]], "used": true}}});
        std::fs::write(file(&state), saved.to_string()).unwrap();
        let mut limits = Limits::load(Some(&state));
        let now = UNIX_EPOCH + Duration::from_secs(START + 3600);
        let back = UNIX_EPOCH + Duration::from_secs(START + 85007 + MARGIN);
        assert_eq!(limits.rest(STEP, now), Some(back));
        assert_eq!(limits.rest(STEP, back), None);
        // Not more than is safe before 24 hours after the refusal.
        for _ in 0..SAFE {
            assert_eq!(limits.rest(STEP, back), None);
            limits.given(STEP, back);
        }
        let safe = UNIX_EPOCH + Duration::from_secs(START + DAY + MARGIN);
        assert_eq!(limits.rest(STEP, back), Some(safe));
        assert_eq!(limits.rest(STEP, safe), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn looks_are_spaced_by_what_is_left() {
        let start = UNIX_EPOCH + Duration::from_secs(START);
        let usual = Duration::from_secs(20 * MINUTE);
        let mut limits = Limits::default();
        limits.answered("h/a", start, (8, 100), true, 0);
        let step = |limits: &Limits, after: u64, left| {
            limits
                .step("h/a", start + Duration::from_secs(after), left, usual)
                .as_secs()
        };
        assert_eq!(step(&limits, 0, 48), 20 * MINUTE);
        assert_eq!(step(&limits, 7 * HOUR, 48), HOUR);
        assert_eq!(step(&limits, 10 * MINUTE, 8), 20 * MINUTE);
        assert_eq!(step(&limits, 2 * HOUR, 8), HOUR);
        assert_eq!(step(&limits, 20 * HOUR, 8), 4 * HOUR);
        assert_eq!(step(&limits, 10 * MINUTE, 3), 4 * HOUR);
        // Onshape told the length twice.
        limits.told("h/a", start, hours(12));
        limits.told("h/a", start, hours(12));
        assert_eq!(limits.learned("h/a"), Some(hours(12)));
        assert_eq!(step(&limits, 0, 48), HOUR);
        assert_eq!(step(&limits, 11 * HOUR, 48), HOUR + MINUTE);
        assert_eq!(step(&limits, HOUR, 8), 4 * HOUR);
        assert_eq!(step(&limits, 8 * HOUR, 8), 4 * HOUR + MINUTE);
        // Longer than learned: back to the usual steps.
        assert_eq!(step(&limits, 13 * HOUR, 48), HOUR);
    }

    #[test]
    fn a_restored_plan_is_near_even_when_the_clock_was_set_back() {
        let dir = tmp_dir("limits-clock");
        let state = dir.join("state.json");
        let now = UNIX_EPOCH + Duration::from_secs(START);
        let mut limits = Limits::load(Some(&state));
        limits.answered("h/a", now, (8, 100), true, 0);
        limits.planned("h/a", now, now + hours(1), 4);
        let earlier = now - hours(72);
        let mut limits = Limits::load(Some(&state));
        assert_eq!(limits.restore("h/a", earlier), Some((8, 100, 4)));
        assert_eq!(limits.restore("h/a", earlier), None);
        let due = limits.due("h/a").unwrap();
        assert!(due <= earlier + hours(5), "{due:?}");
        // Numbers of last month say nothing anymore.
        let mut limits = Limits::load(Some(&state));
        assert_eq!(limits.restore("h/a", now + hours(30 * 24)), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn kinds_hold_no_names_or_ids() {
        let a = key("acme.onshape.com/globaltreenodes/folder/0123456789abcdef01234567");
        assert!(a.ends_with("/globaltreenodes/folder/*"), "{a}");
        assert!(!a.contains("acme"));
        assert_ne!(a, key("cad.onshape.com/globaltreenodes/folder/*"));
    }
}
