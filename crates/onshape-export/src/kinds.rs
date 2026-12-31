//! The kinds of files beyond the shapes, drawings, uploaded files, and histories. How strictly
//! Onshape limits their requests shows only in a real export. One rule for all of them: a request
//! limit on one kind ends only that kind for the rest of the export, and says so. The export goes
//! on.
//!
//! With waiting on, a limit of more than five minutes on one kind, or on the histories while a
//! kind waits, puts only that aside: its items stay in their queues, which [`Aside`] closes until
//! the wait is over. The waits themselves are the fetcher's, and as long as for everything else.
use super::*;
use std::collections::{HashSet, VecDeque};

macro_rules! kinds {
    ($($kind:ident => $name:literal, $message:literal,)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Kind {
            $($kind,)+
            /// The shapes of Part Studios, in an export that saves them first.
            Shapes,
            Assemblies,
            Drawings,
        }

        impl Kind {
            #[cfg(test)]
            pub(crate) const ALL: &'static [Self] = &[$(Self::$kind,)+];

            /// How a wait for it names it.
            pub(crate) const fn name(self) -> &'static str {
                match self {
                    $(Self::$kind => $name,)+
                    Self::Shapes => "the STEP files of Part Studios",
                    Self::Assemblies => "the STEP files of assemblies",
                    Self::Drawings => "the drawings",
                }
            }

            /// What is said when a limit ends this kind.
            pub(crate) const fn message(self) -> &'static str {
                match self {
                    $(Self::$kind => $message,)+
                    // These are the export itself: a limit ends the run, or it is waited for.
                    Self::Shapes | Self::Assemblies | Self::Drawings => "Onshape's request limit is reached. A later run goes on.",
                }
            }
        }
    };
}

// In the order in which an export asks for them.
kinds! {
    FeatureStudios => "Feature Studios", "Onshape's request limit for Feature Studios is reached. A later run tries again.",
    VariableStudios => "Variable Studios", "Onshape's request limit for Variable Studios is reached. A later run tries again.",
    DrawingFormats => "the drawing translations", "Onshape's request limit is reached, so the remaining DWG and DXF files are left for a later run. The PDFs are saved.",
    ShapeFormats => "the Parasolid files", "Onshape's request limit is reached, so the remaining Parasolid files are left for a later run. The STEP files are saved.",
    Definitions => "the lists of parts and mates", "Onshape's request limit is reached, so the remaining lists of parts and mates are left for a later run. The STEP files are saved.",
    Parts => "the part properties and parts lists", "Onshape's request limit is reached, so the remaining part properties and parts lists are left for a later run. Your designs are saved.",
    Configurations => "the configurations", "Onshape's request limit is reached, so the remaining configurations are left for a later run. Your designs are saved.",
    VersionPartStudios => "the Part Studios of named versions", "Onshape's request limit is reached, so the remaining Part Studios of named versions are left for a later run. The current state is saved.",
    VersionAssemblies => "the assemblies of named versions", "Onshape's request limit is reached, so the remaining assemblies of named versions are left for a later run. The current state is saved.",
    VersionDrawings => "the drawings of named versions", "Onshape's request limit is reached, so the remaining drawings of named versions are left for a later run. The current state is saved.",
    VersionFiles => "the files of named versions", "Onshape's request limit is reached, so the remaining uploaded files of named versions are left for a later run. The current state is saved.",
    Versions => "the named versions", "Onshape's request limit is reached, so the remaining named versions are left for a later run. The current state is saved.",
}

/// What a tab of the first round waits for by itself. None: nothing that Onshape limits as strictly.
pub(crate) fn main_lane(tab: &Value) -> Option<Kind> {
    match tab["elementType"].as_str() {
        Some("PARTSTUDIO") => Some(Kind::Shapes),
        Some("ASSEMBLY") => Some(Kind::Assemblies),
        _ if drawing::is_drawing(tab) => Some(Kind::Drawings),
        _ => None,
    }
}

/// With more than this many left, they take days: every document then gets its first one before any
/// gets its second.
pub(crate) const MANY: usize = 90;

/// About how many tabs a document has, while it was not looked at yet.
pub(crate) const EACH: usize = 6;

/// The place of the next item that `open` lets through. `begun`: the documents that have one.
pub(crate) fn next_place(
    queue: &VecDeque<Item>,
    begun: &HashSet<String>,
    open: impl Fn(&Item) -> bool,
) -> Option<usize> {
    let without = |item: &Item| !begun.contains(&item.document.link.document_id);
    let mut first = None;
    if queue.len() > MANY {
        first = queue.iter().position(|item| without(item) && open(item));
    }
    first.or_else(|| queue.iter().position(open))
}

/// The message to end `kind` with, when this error is a request limit.
pub(crate) fn limit(kind: Kind, error: &str) -> Option<&'static str> {
    error
        .starts_with(fetch::LIMIT_REACHED)
        .then(|| kind.message())
}

/// Something that waits for a limit of its own while the rest of the export goes on: one of the
/// kinds, or the histories (None).
struct Waiting {
    lane: Option<Kind>,
    until: SystemTime,
    /// A translation answered with the limit: it has been waited for once.
    after_limit: bool,
}

fn name(lane: Option<Kind>) -> &'static str {
    lane.map_or("the histories", Kind::name)
}

/// What is put aside now. Its items stay in their queues, which the export passes over until the
/// wait is over. Only with waiting on.
#[derive(Default)]
pub(crate) struct Aside(Vec<Waiting>);

impl Aside {
    pub(crate) fn open(&self, lane: Option<Kind>, now: SystemTime) -> bool {
        !self.0.iter().any(|w| w.lane == lane && w.until > now)
    }

    /// The first tab of the first round whose kind is not waiting, or that asks for nothing because
    /// it is `saved`. `one_each`: no second shape of a document yet. While they take days, an
    /// assembly comes after the shapes, unless its document has nothing else: Onshape counts both
    /// together.
    pub(crate) fn main(
        &self,
        queue: &mut VecDeque<Item>,
        now: SystemTime,
        begun: &HashSet<String>,
        one_each: bool,
        saved: impl Fn(&Item) -> bool,
    ) -> Option<Item> {
        let second = |item: &Item| begun.contains(&item.document.link.document_id);
        let days = one_each || queue.len() > MANY;
        let studios: HashSet<&str> = queue
            .iter()
            .filter(|item| days && main_lane(&item.tab) == Some(Kind::Shapes))
            .map(|item| item.document.link.document_id.as_str())
            .collect();
        let later = |item: &Item| {
            main_lane(&item.tab) == Some(Kind::Assemblies)
                && (second(item) || studios.contains(item.document.link.document_id.as_str()))
        };
        let open = |item: &Item| match main_lane(&item.tab) {
            None => true,
            Some(Kind::Shapes) if one_each && second(item) => saved(item),
            Some(Kind::Assemblies) if one_each && later(item) => saved(item),
            Some(kind) => self.open(Some(kind), now) || saved(item),
        };
        let first = |item: &Item| open(item) && (!later(item) || saved(item));
        let at = days.then(|| next_place(queue, begun, first)).flatten();
        let at = at.or_else(|| next_place(queue, begun, open))?;
        queue.remove(at)
    }

    /// The first studio whose kind is not waiting.
    pub(crate) fn studio(&self, queue: &mut VecDeque<Item>, now: SystemTime) -> Option<Item> {
        let at = queue
            .iter()
            .position(|item| self.open(Some(studios::kind(&item.tab)), now))?;
        queue.remove(at)
    }

    /// Before one thing of `lane` is asked for. The histories are only put aside while something
    /// else is `left`, or waits and is over sooner.
    pub(crate) fn begin(&mut self, f: &mut Fetcher<'_>, lane: Option<Kind>, left: bool) {
        let before = self.0.iter().position(|w| w.lane == lane);
        f.waited_before = before.is_some_and(|at| self.0.remove(at).after_limit);
        // What was prepared before a wait may be gone after it.
        f.waits += usize::from(f.waited_before);
        f.others_from = match lane {
            _ if !f.wait_for_allowance => None,
            Some(_) => Some(f.time()),
            None if left => Some(f.time()),
            None => {
                let now = f.time();
                let ends = self.0.iter().map(|w| w.until);
                ends.filter(|until| *until > now).min()
            }
        };
        // Only the histories pass None. Their STEP files are another kind, so that a history which
        // still needs one waits by itself.
        f.others_from_step = (f.wait_for_allowance && lane.is_none()).then(|| f.time());
    }

    /// After it. True: it was put aside, and its item goes back to the front of its queue. When
    /// [`Fetcher::aside_for_step`] said so before, only this history waits, with the shapes.
    pub(crate) fn end(
        &mut self,
        f: &mut Fetcher<'_>,
        lane: Option<Kind>,
        events: &dyn Fn(Event),
    ) -> bool {
        f.others_from = None;
        f.others_from_step = None;
        f.waited_before = false;
        let for_step = f.aside_for_step().is_some();
        let Some((until, after_limit)) = f.take_aside() else {
            return false;
        };
        let lane = if for_step { Some(Kind::Shapes) } else { lane };
        if for_step {
            // One after another can wait for the same thing. Which of them was refused is kept with
            // the history.
            if let Some(known) = self.0.iter_mut().find(|w| w.lane == lane) {
                if known.until > f.time() {
                    known.until = known.until.max(until);
                    return true;
                }
            }
            self.0.retain(|w| w.lane != lane);
        }
        events(Event::Step {
            text: format!(
                "Onshape's limit for {} is reached until {}. The rest goes on, and CAD Lifeboat comes back to them then.",
                name(lane),
                time::iso(until)
            ),
        });
        self.0.push(Waiting {
            lane,
            until,
            after_limit: after_limit && !for_step,
        });
        true
    }

    /// Nothing else is left: sit out the wait that ends first. False when nothing is put aside.
    pub(crate) fn wait(&mut self, f: &mut Fetcher<'_>) -> Result<bool, String> {
        let Some(next) = self.0.iter().min_by_key(|w| w.until) else {
            return Ok(false);
        };
        let (until, what) = (next.until, name(next.lane));
        if until > f.time() {
            f.wait_aside(until, what)?;
        } else {
            let now = f.time();
            self.0.retain(|w| w.until > now);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queue(tabs: &[(&str, &str)]) -> VecDeque<Item> {
        let item = |&(document, tab): &(&str, &str)| Item {
            document: Document {
                link: Link {
                    host: "cad.onshape.com".into(),
                    document_id: document.into(),
                    kind: "w".into(),
                    workspace_or_version_id: "w".into(),
                    element_id: None,
                    version: None,
                },
                mid: "m".into(),
                name: document.into(),
                workspace: None,
            },
            tab: json!({"id": tab, "elementType": "PARTSTUDIO"}),
        };
        tabs.iter().map(item).collect()
    }

    #[test]
    fn when_they_take_days_every_document_gets_one_first() {
        let begun = HashSet::from(["a".to_owned()]);
        let mut tabs = vec![("a", "2"), ("a", "3"), ("b", "1"), ("c", "1")];
        // Few are left: one document after another.
        assert_eq!(next_place(&queue(&tabs), &begun, |_| true), Some(0));
        tabs.resize(MANY + 1, ("a", "4"));
        let many = queue(&tabs);
        assert_eq!(next_place(&many, &begun, |_| true), Some(2));
        let open = |item: &Item| item.document.link.document_id != "b";
        assert_eq!(next_place(&many, &begun, open), Some(3));
        let all = ["a", "b", "c"].map(str::to_owned).into();
        assert_eq!(next_place(&many, &all, |_| true), Some(0));
        assert_eq!(next_place(&many, &begun, |_| false), None);
        // While many documents are still to be looked at, no second shape is taken, however few
        // tabs are known.
        let (aside, now) = (Aside::default(), UNIX_EPOCH);
        let mut few = queue(&[("a", "2"), ("a", "3"), ("b", "1")]);
        let mut next = |one_each| {
            let item = aside.main(&mut few, now, &begun, one_each, |_| false);
            item.map(|item| item.document.link.document_id)
        };
        assert_eq!(next(true).as_deref(), Some("b"));
        assert_eq!(next(true), None);
        assert_eq!(next(false).as_deref(), Some("a"));
    }

    #[test]
    fn assemblies_wait_for_the_shapes_unless_a_document_has_nothing_else() {
        let mut items = queue(&[
            ("a", "asm"),
            ("a", "1"),
            ("a", "2"),
            ("b", "asm"),
            ("c", "1"),
        ]);
        for at in [0, 3] {
            items[at].tab["elementType"] = json!("ASSEMBLY");
        }
        let (aside, now, mut begun) = (Aside::default(), UNIX_EPOCH, HashSet::new());
        let mut order = Vec::new();
        while let Some(item) = aside.main(&mut items, now, &begun, true, |_| false) {
            let document = item.document.link.document_id;
            order.push(format!("{document} {}", item.tab["id"].as_str().unwrap()));
            begun.insert(document);
        }
        assert_eq!(order, ["a 1", "b asm", "c 1"]);
        // Once every document has one and few are left, they come as they stand.
        let item = aside.main(&mut items, now, &begun, false, |_| false);
        assert_eq!(item.unwrap().tab["id"], "asm");
        // While many are left, the shapes still come first.
        let mut many = queue(&[("a", "1"); MANY + 1]);
        many[0].tab["elementType"] = json!("ASSEMBLY");
        let item = aside.main(&mut many, now, &begun, false, |_| false);
        assert_eq!(item.unwrap().tab["elementType"], "PARTSTUDIO");
        many.retain(|item| item.tab["elementType"] == "ASSEMBLY");
        let item = aside.main(&mut many, now, &begun, false, |_| false);
        assert!(item.is_some());
    }
}
