//! Configurations that Onshape has and the backup does not. Unless **Every configuration** is on,
//! only the default one of each tab is saved, which the files alone do not show. How many a Part
//! Studio has is in its saved history, so nothing is asked of Onshape for this.
use super::*;

/// Beyond this many, the number says nothing more. It also keeps every sum a whole number in the
/// window, which counts in floating point.
const MANY: u64 = 1_000_000;

/// The configurations Onshape has of one tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Offered {
    /// Of its lists and checkboxes, with the default one. 1 when it has none.
    pub in_all: u64,
    /// It also takes numbers or texts, which cannot be counted.
    pub inputs: bool,
    /// Beside the default one: saved ones, and those that are neither saved nor accounted for.
    pub saved: u64,
    pub missing: u64,
}

impl Offered {
    pub(crate) fn default_only(in_all: u64, inputs: bool) -> Self {
        let in_all = in_all.clamp(1, MANY);
        Self {
            in_all,
            inputs,
            saved: 0,
            missing: in_all - 1,
        }
    }

    pub(crate) fn all_saved(&self) -> bool {
        self.missing == 0 && !self.inputs
    }

    /// Why the tab is not whole. None when every configuration is saved.
    pub(crate) fn text(&self) -> Option<String> {
        if self.all_saved() {
            return None;
        }
        let counted = match (self.missing, self.saved) {
            (0, _) => String::new(),
            (_, 0) => format!(
                "Onshape has {} configurations of it, and only the default one is saved.",
                count(self.in_all)
            ),
            (_, saved) => format!(
                "Only {} of its {} configurations are saved.",
                count(saved + 1),
                count(self.in_all)
            ),
        };
        let inputs = match (self.inputs, counted.is_empty()) {
            (false, _) => "",
            (true, true) => {
                "It can be configured with numbers or texts, and only their default values are saved."
            }
            (true, false) => " It also takes numbers or texts, saved with their default values.",
        };
        Some(counted + inputs)
    }
}

/// Written with commas. The page and the window do the same.
fn count(n: u64) -> String {
    if n >= MANY {
        return "more than 1,000,000".into();
    }
    let digits = n.to_string();
    let mut text = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// What a backup lacks of the configurations. It is said when an export ends and on the overview page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct MoreConfigurations {
    /// Saved tabs with configurations that are not saved.
    pub tabs: usize,
    /// All configurations of these tabs, with the default ones. 0 when there are only inputs.
    pub in_all: u64,
    /// Those of them that are saved beside the default ones.
    pub saved: u64,
    /// Saved tabs whose configurations are not known: assemblies, and histories not saved yet.
    pub not_known: usize,
}

impl MoreConfigurations {
    /// One saved tab. None: it is not known what Onshape has.
    pub(crate) fn add(&mut self, offered: Option<Offered>) {
        let Some(offered) = offered else {
            self.not_known += 1;
            return;
        };
        if offered.all_saved() {
            return;
        }
        self.tabs += 1;
        // With only its numbers and texts left, its lists and checkboxes are all accounted for.
        if offered.missing > 0 {
            self.in_all = self.in_all.saturating_add(offered.in_all);
            self.saved = self.saved.saturating_add(offered.saved);
        }
    }

    pub(crate) fn any(&self) -> bool {
        self.tabs > 0 || self.not_known > 0
    }
}

/// The sentence for the end of an export and for the overview page. The window has the same one:
/// `configurationsText` in `ui/app.js`.
pub fn more_configurations_text(more: &MoreConfigurations) -> String {
    let tabs = |n: usize| {
        let word = if n == 1 { "tab" } else { "tabs" };
        format!("{} {word}", count(n as u64))
    };
    let mut text = String::new();
    if more.tabs > 0 {
        let have = if more.tabs == 1 { "has" } else { "have" };
        let each = if more.tabs == 1 { "" } else { " of each" };
        let start = format!("{} {have} more configurations in Onshape", tabs(more.tabs));
        text = match (more.in_all, more.saved) {
            (0, _) => format!("{start} than are saved."),
            (all, 0) => format!(
                "{start} ({} in all), and only the default one{each} is saved.",
                count(all)
            ),
            (all, saved) => format!(
                "{start} than are saved ({} in all, {} saved beside the default one{each}).",
                count(all),
                count(saved)
            ),
        };
    }
    if more.not_known > 0 {
        text += &match (more.tabs, more.not_known) {
            (0, 1) => {
                "For 1 tab, CAD Lifeboat can’t tell whether it has more configurations than the saved one."
                    .into()
            },
            (0, n) => format!(
                "For {}, such as assemblies, CAD Lifeboat can’t tell whether they have more configurations than the saved one.",
                tabs(n)
            ),
            (_, 1) => " For 1 other tab, this is not known.".into(),
            (_, n) => format!(
                " For {} others, such as assemblies, this is not known.",
                count(n as u64)
            ),
        };
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_says_what_is_not_saved_of_it() {
        assert_eq!(Offered::default_only(1, false).text(), None);
        assert_eq!(
            Offered::default_only(8, false).text().unwrap(),
            "Onshape has 8 configurations of it, and only the default one is saved."
        );
        assert_eq!(
            Offered::default_only(1, true).text().unwrap(),
            "It can be configured with numbers or texts, and only their default values are saved."
        );
        assert_eq!(
            Offered::default_only(1200, true).text().unwrap(),
            "Onshape has 1,200 configurations of it, and only the default one is saved. \
             It also takes numbers or texts, saved with their default values."
        );
        let some = Offered {
            saved: 49,
            missing: 70,
            ..Offered::default_only(120, false)
        };
        assert_eq!(
            some.text().unwrap(),
            "Only 50 of its 120 configurations are saved."
        );
        let all = Offered {
            saved: 7,
            missing: 0,
            ..Offered::default_only(8, false)
        };
        assert_eq!(all.text(), None);
        assert!(Offered::default_only(u64::MAX, false)
            .text()
            .unwrap()
            .starts_with("Onshape has more than 1,000,000 configurations"));
    }

    #[test]
    fn the_end_says_how_many_tabs_and_configurations() {
        let mut more = MoreConfigurations::default();
        more.add(Some(Offered::default_only(1, false)));
        assert!(!more.any());
        assert_eq!(more_configurations_text(&more), "");
        more.add(Some(Offered::default_only(8, false)));
        assert_eq!(
            more_configurations_text(&more),
            "1 tab has more configurations in Onshape (8 in all), and only the default one is saved."
        );
        more.add(Some(Offered::default_only(1, true)));
        more.add(None);
        assert_eq!(
            more,
            MoreConfigurations {
                tabs: 2,
                in_all: 8,
                saved: 0,
                not_known: 1
            }
        );
        assert_eq!(
            more_configurations_text(&more),
            "2 tabs have more configurations in Onshape (8 in all), and only the default one of each is saved. \
             For 1 other tab, this is not known."
        );
        more.add(Some(Offered {
            saved: 49,
            missing: 70,
            ..Offered::default_only(120, false)
        }));
        assert_eq!(
            more_configurations_text(&more),
            "3 tabs have more configurations in Onshape than are saved (128 in all, 49 saved beside the default one of each). \
             For 1 other tab, this is not known."
        );
        let mut inputs = MoreConfigurations::default();
        inputs.add(Some(Offered {
            saved: 4,
            missing: 0,
            ..Offered::default_only(8, true)
        }));
        assert_eq!(
            more_configurations_text(&inputs),
            "1 tab has more configurations in Onshape than are saved."
        );
        let unknown = MoreConfigurations {
            not_known: 3,
            ..Default::default()
        };
        assert_eq!(
            more_configurations_text(&unknown),
            "For 3 tabs, such as assemblies, CAD Lifeboat can’t tell whether they have more configurations than the saved one."
        );
    }
}
