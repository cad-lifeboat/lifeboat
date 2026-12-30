//! The other configurations of a Part Studio or an assembly, each as one more STEP file beside the
//! default one. Each is one more translation, so they come after all current shapes, drawings, and
//! files. With waiting on, they use the time that the histories have to wait.
//!
//! Which choices a tab has, and what became of each, is kept beside the progress file, with
//! `.configurations` added to its name, so that older versions can still read the progress file.
//!
//! How Onshape takes the choice is known from its documentation only. A file is therefore kept only
//! when its shape differs from the default one, and from every other saved for this tab.
use super::*;
use more_configurations::Offered;
use resume::SavedRecords;
use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    io::{BufRead, Seek},
};

/// Configurations of one tab that are looked at, the default one included.
pub(crate) const MOST: u64 = 50;
/// After this many refusals or failures in a row, no more are asked for.
const GIVE_UP_AFTER: usize = 5;
/// How the configuration is asked for. Raise this number when the request changes: tabs for
/// which Onshape gave only the default shape are then asked about again.
const REQUEST: u32 = 1;
/// After this many tabs in a row where every configuration came back with the default shape, no
/// more are asked for in this run: then it is most likely the answer and not the designs.
const UNCHANGED_TABS: usize = 3;

/// Host, document, tab, and revision.
type Key = [String; 4];

/// A list or a checkbox. The default comes first, when the answer says which it is.
#[derive(Clone, Serialize, Deserialize)]
struct Parameter {
    id: String,
    /// What each choice is in a request, and in a file name.
    options: Vec<(String, String)>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Choices {
    parameters: Vec<Parameter>,
    /// Names of the inputs without a list, such as numbers: their default values are used.
    unlisted: Vec<String>,
    /// Whether the first choice of every parameter is its default.
    default_first: bool,
}

impl Choices {
    /// Read tolerantly: Onshape answers in more than one form.
    fn read(answer: &Value) -> Option<Self> {
        let parameters = answer["configurationParameters"].as_array()?;
        let mut choices = Self {
            default_first: true,
            ..Self::default()
        };
        for parameter in parameters {
            let body = parameter.get("message").unwrap_or(parameter);
            let kind = ["btType", "typeName"]
                .iter()
                .find_map(|key| parameter[*key].as_str())
                .unwrap_or("");
            let id = body["parameterId"].as_str().unwrap_or("");
            let name = body["parameterName"].as_str().unwrap_or(id);
            let (options, default) = if kind.contains("Enum") {
                let options: Vec<(String, String)> = body["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|option| {
                        let option = option.get("message").unwrap_or(option);
                        let value = option["option"].as_str()?;
                        let shown = option["optionName"].as_str().unwrap_or(value);
                        Some((value.to_owned(), shown.to_owned()))
                    })
                    .collect();
                let default = body["defaultValue"].as_str().map(str::to_owned);
                (options, default)
            } else if kind.contains("Boolean") {
                let options = vec![
                    ("false".to_owned(), format!("{name} off")),
                    ("true".to_owned(), format!("{name} on")),
                ];
                let default = body["defaultValue"].as_bool().map(|on| on.to_string());
                (options, default)
            } else {
                (Vec::new(), None)
            };
            if id.is_empty() || options.is_empty() {
                choices.unlisted.push(name.to_owned());
                continue;
            }
            let mut options = options;
            match options
                .iter()
                .position(|(value, _)| Some(value) == default.as_ref())
            {
                Some(at) => options[..=at].rotate_right(1),
                None => choices.default_first = false,
            }
            choices.parameters.push(Parameter {
                id: id.to_owned(),
                options,
            });
        }
        Some(choices)
    }

    fn total(&self) -> u64 {
        self.parameters.iter().fold(1, |total, parameter| {
            total.saturating_mul(parameter.options.len() as u64)
        })
    }

    /// The configurations to ask for, without the default one: what a request says, and what a
    /// file name says. The last parameter changes fastest.
    fn wanted(&self) -> Vec<(String, String)> {
        if self.parameters.is_empty() {
            return Vec::new();
        }
        (u64::from(self.default_first)..self.total().min(MOST))
            .map(|mut index| {
                let mut chosen = Vec::new();
                for parameter in self.parameters.iter().rev() {
                    let count = parameter.options.len() as u64;
                    let (value, shown) = &parameter.options[(index % count) as usize];
                    index /= count;
                    chosen.push((
                        format!("{}={}", encode(&parameter.id), encode(value)),
                        shown,
                    ));
                }
                chosen.reverse();
                let request: Vec<&str> = chosen.iter().map(|(r, _)| r.as_str()).collect();
                let shown: Vec<&str> = chosen.iter().map(|(_, s)| s.as_str()).collect();
                (request.join(";"), label(&shown))
            })
            .collect()
    }
}

/// One configuration to ask for, as a request says it, and whether it is known not to be the
/// default one. None: the tab has no list and no checkbox.
pub(crate) fn one_choice(answer: &Value) -> Option<(String, bool)> {
    let choices = Choices::read(answer)?;
    let (configuration, _) = choices.wanted().into_iter().next()?;
    Some((configuration, choices.default_first))
}

/// What Onshape has of a Part Studio, from the answer that its history holds.
pub(crate) fn offered(answer: &Value) -> Option<Offered> {
    let choices = Choices::read(answer)?;
    Some(Offered::default_only(
        choices.total(),
        !choices.unlisted.is_empty(),
    ))
}

/// The same for each tab whose configurations were asked for, with what is saved of them. The key
/// is the host, the document, the tab, and the revision.
pub(crate) fn offered_tabs(state_file: &Path) -> HashMap<[String; 4], Offered> {
    let tabs = read_tabs(&side_file(state_file)).into_iter();
    tabs.filter_map(|tab| {
        let choices = tab.choices?;
        let all = Offered::default_only(choices.total(), !choices.unlisted.is_empty());
        let default = u64::from(choices.default_first);
        // A noted file that is not there is not saved.
        let rows = || tab.rows.iter().filter(|row| row.done());
        let saved = rows().filter(|row| row.file.is_some()).count() as u64;
        let missing = (all.in_all.saturating_sub(default))
            .saturating_sub(rows().count() as u64)
            .min(all.missing);
        Some((
            tab.tab,
            Offered {
                saved,
                missing,
                ..all
            },
        ))
    })
    .collect()
}

/// Percent-encoding, as in the configuration strings Onshape hands out.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"_.-~".contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

/// The names of the choices as a part of a file name, kept short.
fn label(names: &[&str]) -> String {
    let names: Vec<String> = names.iter().map(|name| bundle::safe_name(name)).collect();
    let mut label = String::new();
    for c in names.join(", ").chars() {
        if label.len() + c.len_utf8() > 70 {
            break;
        }
        label.push(c);
    }
    label.trim_end_matches([',', ' ', '.']).to_owned()
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Saved,
    /// The shape is that of a file saved already, so it may not be this configuration.
    Same,
    Empty,
    CannotBuild,
}

#[derive(Clone, Serialize, Deserialize)]
struct Row {
    configuration: String,
    outcome: Outcome,
    /// The saved file and its size.
    file: Option<(PathBuf, u64)>,
    /// What tells its shape from another.
    shape: Option<String>,
}

impl Row {
    fn done(&self) -> bool {
        self.file.as_ref().is_none_or(|(path, size)| {
            std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == *size)
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Tab {
    tab: Key,
    /// None: Onshape does not give the configurations of this tab.
    choices: Option<Choices>,
    rows: Vec<Row>,
    /// The request that only gave the default shape for this tab. It is not made again.
    #[serde(default)]
    tried: Option<u32>,
}

fn side_file(state_file: &Path) -> PathBuf {
    Beside::Configurations.path(state_file)
}

/// A missing or damaged list is an empty one.
fn read_tabs(path: &Path) -> Vec<Tab> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Every configuration file that is noted beside this state file. Only reads.
pub(crate) fn side_files(state_file: &Path) -> Vec<SideFile> {
    let mut files = Vec::new();
    for tab in read_tabs(&side_file(state_file)) {
        let [host, document, element, microversion] = tab.tab;
        for (path, size) in tab.rows.into_iter().filter_map(|row| row.file) {
            files.push(SideFile {
                host: host.clone(),
                document: document.clone(),
                element: element.clone(),
                microversion: microversion.clone(),
                path,
                size,
                uploaded: false,
            });
        }
    }
    files
}

/// What the export lends for saving.
pub(crate) struct Run<'a, 'f, 'l> {
    pub f: &'a mut Fetcher<'f>,
    pub opts: &'a Options,
    pub events: &'a dyn Fn(Event),
    pub log: &'a std::cell::RefCell<run_log::RunLog<'l>>,
    pub clock: &'a dyn Clock,
    pub free_space: &'a dyn Fn(&Path) -> std::io::Result<u64>,
    /// Tabs of this run whose configurations all came back with the default shape.
    pub same_shape_tabs: &'a mut usize,
    /// The website the browser is on.
    pub host: &'a mut String,
    pub state: &'a resume::State,
    pub shapes: &'a resume::Shapes,
}

/// The configurations of one export.
#[derive(Default)]
pub(crate) struct Configurations {
    wanted: bool,
    path: Option<PathBuf>,
    tabs: HashMap<Key, Tab>,
    /// Tabs taken in this run.
    queued: HashSet<Key>,
    /// Those of them that are here only because a design uses them.
    used: HashSet<Key>,
    waiting: VecDeque<Item>,
    /// Refused requests in a row.
    refused: usize,
    /// Onshape's request limit was reached: no more are asked for in this run.
    limited: bool,
    /// Tabs in a row where only the default shape came back.
    unchanged: usize,
    told: bool,
    /// What a tab that was put aside had found out before.
    held: HashMap<Key, Held>,
}

/// Found out about a tab, and not noted yet.
#[derive(Default)]
struct Held {
    unchanged: Vec<(Row, String)>,
    cannot: Vec<String>,
    differs: bool,
}

fn key(item: &Item) -> Key {
    let link = &item.document.link;
    [
        link.host.clone(),
        link.document_id.clone(),
        item.tab["id"].as_str().unwrap_or("").to_owned(),
        item.document.mid.clone(),
    ]
}

/// The saved STEP file of the default configuration.
fn default_step(
    state: &resume::State,
    shapes: &resume::Shapes,
    [host, d, e, m]: &Key,
) -> Option<PathBuf> {
    let steps = state
        .matching(host, d, e, m)
        .into_iter()
        .filter(|record| !record.uploaded)
        .flat_map(|record| {
            let own = record.path.extension().is_some_and(|e| e == "step");
            [record.step_path.clone(), own.then(|| record.path.clone())]
        });
    let shape = shapes
        .get(host, d, e, m)
        .and_then(|shape| shape.step.as_ref())
        .map(|step| step.path.clone());
    steps.flatten().chain(shape).find(|path| path.is_file())
}

impl Configurations {
    pub(crate) fn load(state_file: Option<&Path>, wanted: bool) -> Self {
        let path = state_file.map(side_file);
        let tabs = path
            .as_deref()
            .filter(|_| wanted)
            .map(read_tabs)
            .unwrap_or_default();
        Self {
            wanted,
            path,
            tabs: tabs.into_iter().map(|tab| (tab.tab.clone(), tab)).collect(),
            ..Self::default()
        }
    }

    /// Take a Part Studio or an assembly, once in a run.
    pub(crate) fn queue(&mut self, link: &Link, mid: &str, name: &str, tab: &Value, used: bool) {
        let kind = tab["elementType"].as_str();
        if !self.wanted || !matches!(kind, Some("PARTSTUDIO" | "ASSEMBLY")) {
            return;
        }
        let item = Item {
            document: Document {
                link: link.clone(),
                mid: mid.to_owned(),
                name: name.to_owned(),
                workspace: None,
            },
            tab: tab.clone(),
        };
        if self.queued.insert(key(&item)) {
            if used {
                self.used.insert(key(&item));
            }
            self.waiting.push_back(item);
        }
    }

    pub(crate) fn pop(&mut self) -> Option<Item> {
        self.waiting.pop_front()
    }

    /// Whether something is still to be asked for.
    pub(crate) fn left(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// One that was put aside, to be taken first again.
    pub(crate) fn put_back(&mut self, item: Item) {
        self.waiting.push_front(item);
    }

    fn store(&self) -> Result<(), String> {
        let tabs: Vec<&Tab> = self.tabs.values().collect();
        resume::store(self.path.as_deref(), &tabs)
    }

    fn note(&mut self, key: &Key, row: Row) -> Result<(), String> {
        if let Some(tab) = self.tabs.get_mut(key) {
            tab.rows
                .retain(|old| old.configuration != row.configuration);
            tab.rows.push(row);
        }
        self.store()
    }

    /// Save what is missing of one tab. An error ends the run; nothing else is a failure.
    pub(crate) fn save(&mut self, run: &mut Run<'_, '_, '_>, item: Item) -> Result<(), String> {
        let key = key(&item);
        // Without the default STEP file there is nothing to tell another shape from.
        let Some(default) = default_step(run.state, run.shapes, &key) else {
            return Ok(());
        };
        if self.limited || self.refused >= GIVE_UP_AFTER || self.unchanged >= UNCHANGED_TABS {
            return Ok(());
        }
        let link = &item.document.link;
        let tab_name = item.tab["name"].as_str().unwrap_or("the tab");
        let first_time = !self.tabs.contains_key(&key);
        if first_time && !self.read_choices(run, &item, &key)? {
            return Ok(());
        }
        if self
            .tabs
            .get(&key)
            .is_some_and(|tab| tab.tried == Some(REQUEST))
        {
            return Ok(());
        }
        let Some((choices, rows)) = self
            .tabs
            .get(&key)
            .and_then(|tab| Some((tab.choices.clone()?, tab.rows.clone())))
        else {
            return Ok(());
        };
        let held = self.held.remove(&key).unwrap_or_default();
        let missing: Vec<(String, String)> = choices
            .wanted()
            .into_iter()
            .filter(|(configuration, _)| {
                !rows
                    .iter()
                    .any(|row| row.configuration == *configuration && row.done())
                    && !held.cannot.contains(configuration)
                    && !held
                        .unchanged
                        .iter()
                        .any(|(row, _)| row.configuration == *configuration)
            })
            .collect();
        if (first_time || !missing.is_empty()) && !choices.unlisted.is_empty() {
            let unlisted: Vec<&str> = choices.unlisted.iter().map(String::as_str).collect();
            (run.events)(Event::Step {
                text: format!(
                    "{tab_name}: there is no list of values for {}, so the default is used there.",
                    join_list(&unlisted, "and")
                ),
            });
        }
        if (first_time || !missing.is_empty())
            && !choices.parameters.is_empty()
            && choices.total() > MOST
        {
            (run.events)(Event::Step {
                text: format!(
                    "{tab_name} has {} configurations. Only the first {MOST} are saved, and {} are left out.",
                    choices.total(),
                    choices.total() - MOST
                ),
            });
        }
        if missing.is_empty() && held.unchanged.is_empty() && held.cannot.is_empty() {
            return Ok(());
        }
        self.ready(run, link)?;
        let default_shape = shape(&default);
        let Some(default_shape) = default_shape else {
            (run.events)(Event::Step {
                text: format!("{tab_name}: its STEP file has no points to compare with, so no other configuration is saved."),
            });
            return Ok(());
        };
        let identity = (
            link.host.as_str(),
            link.document_id.as_str(),
            key[2].as_str(),
        );
        // Whether Onshape has shown for this tab that it takes the choice. Failed translations are
        // noted only then: otherwise the request itself may be at fault.
        let mut differs = held.differs || !rows.is_empty();
        // Until then, the ones with the default shape are not noted, each with what to say of it.
        let mut unchanged = held.unchanged;
        // Whether one is left for a later run.
        let mut later = false;
        let mut cannot = held.cannot;
        let mut failed_in_a_row = 0;
        let count = missing.len();
        for (n, (configuration, label)) in missing.into_iter().enumerate() {
            if self.limited {
                later = true;
                break;
            }
            if failed_in_a_row >= GIVE_UP_AFTER || self.refused >= GIVE_UP_AFTER {
                later = true;
                (run.events)(Event::Step {
                    text: format!("{tab_name}: {GIVE_UP_AFTER} configurations in a row were not saved, so the rest are left for a later run."),
                });
                break;
            }
            self.ready(run, link)?;
            (run.events)(Event::Step {
                text: format!(
                    "Saving {tab_name} ({label}), configuration {} of {count}…",
                    n + 1
                ),
            });
            let started = run.clock.now();
            let dir = default.parent().unwrap_or(&run.opts.out_dir).to_owned();
            let stem = format!(
                "{} ({label})",
                default.file_stem().unwrap_or_default().to_string_lossy()
            );
            let exported = match self.export(run, &item, &dir, &configuration) {
                Ok(exported) => exported,
                Err(e) => {
                    let held = Held {
                        unchanged,
                        cannot,
                        differs,
                    };
                    self.held.insert(key, held);
                    return Err(e);
                }
            };
            let (result, bytes, note) = match exported {
                Ok(mut pending) => {
                    let file = pending.file();
                    let size = file.metadata().map_err(bundle::save_error)?.len();
                    let empty = assembly::empty_file(file);
                    let found = shape_of(file);
                    // One that cannot be told from the default one.
                    let as_default =
                        !empty && found.as_ref().is_none_or(|found| *found == default_shape);
                    // The same shape as the default one, or as another file of this tab, may be
                    // a choice that Onshape did not take.
                    let new = found.filter(|found| {
                        !as_default
                            && !self.tabs.get(&key).is_some_and(|tab| {
                                tab.rows.iter().any(|row| {
                                    row.configuration != configuration
                                        && row.shape.as_ref() == Some(found)
                                        && row.done()
                                })
                            })
                    });
                    self.refused = 0;
                    failed_in_a_row = 0;
                    differs |= !as_default;
                    let mut row = Row {
                        configuration,
                        outcome: Outcome::Same,
                        file: None,
                        shape: None,
                    };
                    if empty {
                        row.outcome = Outcome::Empty;
                        self.note(&key, row)?;
                        let note = format!(
                            "{tab_name} ({label}): there is nothing in this configuration, so no file is saved."
                        );
                        ("empty", None, Some(note))
                    } else if let Some(found) = new {
                        let path = run.f.output_file(&dir, &stem, Some("step"))?;
                        row.outcome = Outcome::Saved;
                        row.file = Some((path.clone(), size));
                        row.shape = Some(found);
                        // Noted first: a note without a file counts for nothing, while a file
                        // without a note would be downloaded again.
                        self.note(&key, row)?;
                        pending.commit_new(&path).map_err(bundle::save_error)?;
                        (run.events)(Event::Saved {
                            path: bundle::display_path(&path),
                        });
                        ("configuration", Some(size), None)
                    } else {
                        let note = format!(
                            "{tab_name} ({label}): Onshape gave the same shape as for a file that is saved already, so this one is not saved."
                        );
                        if differs {
                            self.note(&key, row)?;
                            ("same shape", None, Some(note))
                        } else {
                            unchanged.push((row, note));
                            ("same shape", None, None)
                        }
                    }
                }
                Err(e) if e.ends_with(fetch::TRANSLATION_FAILED) => {
                    failed_in_a_row += 1;
                    cannot.push(configuration);
                    let note =
                        format!("{tab_name} ({label}): Onshape cannot build this configuration.");
                    ("no configuration", None, Some(note))
                }
                Err(e) => {
                    let changed = e.starts_with(bundle::CHANGED);
                    // A refusal about a document of somebody else says nothing about others. The
                    // rest of this tab would be refused too.
                    let not_given = self.used.contains(&key) && linked::no_access(&e);
                    self.refused += usize::from(!changed && !not_given);
                    later = true;
                    let note = if self.limited {
                        Kind::Configurations.message().into()
                    } else {
                        format!(
                            "{tab_name} ({label}): this configuration could not be saved this time. A later run tries again. {}",
                            e.trim()
                        )
                    };
                    if changed || not_given {
                        (run.events)(Event::Step { text: note });
                        break;
                    }
                    ("configuration later", None, Some(note))
                }
            };
            if let Some(text) = note {
                (run.events)(Event::Step { text });
            }
            item_log(
                &mut run.log.borrow_mut(),
                run.clock,
                identity,
                result,
                bytes,
                started,
            )?;
        }
        if differs {
            self.unchanged = 0;
            for configuration in cannot {
                let row = Row {
                    configuration,
                    outcome: Outcome::CannotBuild,
                    file: None,
                    shape: None,
                };
                self.note(&key, row)?;
            }
        }
        if unchanged.is_empty() {
            return Ok(());
        }
        if !differs && !later {
            return self.only_default(run, &key, tab_name, unchanged.len());
        }
        for (row, text) in unchanged {
            if differs {
                self.note(&key, row)?;
            }
            (run.events)(Event::Step { text });
        }
        Ok(())
    }

    /// Every configuration that came back has the default shape: Onshape may not have taken the
    /// choice. So none is noted as done, only that this request was tried for the tab.
    fn only_default(
        &mut self,
        run: &mut Run<'_, '_, '_>,
        key: &Key,
        tab_name: &str,
        count: usize,
    ) -> Result<(), String> {
        if let Some(tab) = self.tabs.get_mut(key) {
            tab.tried = Some(REQUEST);
        }
        self.store()?;
        *run.same_shape_tabs += 1;
        self.unchanged += 1;
        let what = if count == 1 {
            format!("the other configuration of {tab_name}, so it was not saved")
        } else {
            format!("all {count} configurations of {tab_name}, so none was saved")
        };
        (run.events)(Event::Step {
            text: format!(
                "Onshape gave the same shape for {what}. Open the tab in Onshape and check that they differ."
            ),
        });
        if self.unchanged == UNCHANGED_TABS {
            (run.events)(Event::Step {
                text: format!("That was so for {UNCHANGED_TABS} tabs in a row, so no more configurations are asked for in this export. This is most likely how Onshape answers the request, and not your designs."),
            });
        }
        Ok(())
    }

    fn ready(&mut self, run: &mut Run<'_, '_, '_>, link: &Link) -> Result<(), String> {
        run.f.check()?;
        disk::check(&run.opts.out_dir, run.free_space, run.events, false)?;
        if link.host != *run.host {
            run.f.use_host(&link.host)?;
            run.f.wait_for_sign_in(false)?;
            run.host.clone_from(&link.host);
        }
        if !self.told {
            (run.events)(Event::Step {
                text: "Now the other configurations of Part Studios and assemblies. Each one is one more STEP export.".into(),
            });
            self.told = true;
        }
        Ok(())
    }

    /// Note which choices a tab has: from its saved history when there is one, else with one
    /// request. False: not this time.
    fn read_choices(
        &mut self,
        run: &mut Run<'_, '_, '_>,
        item: &Item,
        key: &Key,
    ) -> Result<bool, String> {
        let [host, document, element, microversion] = key;
        let member = format!("partstudios/{element}/configuration.json");
        let saved = run
            .state
            .matching(host, document, element, microversion)
            .into_iter()
            .filter(|record| !record.uploaded)
            .filter(|record| {
                record
                    .path
                    .extension()
                    .is_some_and(|e| e == "onshape-bundle")
            })
            .find_map(|record| bundle::read_member(&record.path, &member).ok().flatten())
            .and_then(|data| serde_json::from_slice::<Value>(&data).ok())
            .and_then(|answer| Choices::read(&answer));
        let choices = match saved {
            Some(choices) => Some(choices),
            None => {
                self.ready(run, &item.document.link)?;
                let answer = run.f.json(
                    "GET",
                    &format!("/elements/d/{document}/m/{microversion}/e/{element}/configuration"),
                    "",
                    None,
                );
                match answer.map(|answer| Choices::read(&answer)) {
                    Ok(Some(choices)) => {
                        self.refused = 0;
                        Some(choices)
                    }
                    Err(e) if definitions::would_not_give(&e) => None,
                    // A limit on these requests must not cost what comes after them.
                    Err(e) if kinds::limit(Kind::Configurations, &e).is_some() => {
                        self.limited = true;
                        (run.events)(Event::Step {
                            text: Kind::Configurations.message().into(),
                        });
                        return Ok(false);
                    }
                    Err(e) if fetch::ends_run(&e) => return Err(e),
                    _ => {
                        run.f.check()?;
                        self.refused += 1;
                        let tab_name = item.tab["name"].as_str().unwrap_or("the tab");
                        (run.events)(Event::Step {
                            text: format!("{tab_name}: its configurations could not be read this time. A later run tries again."),
                        });
                        return Ok(false);
                    }
                }
            }
        };
        self.tabs.insert(
            key.clone(),
            Tab {
                tab: key.clone(),
                choices,
                rows: Vec::new(),
                tried: None,
            },
        );
        self.store()?;
        Ok(true)
    }

    /// Have one configuration made, and load it into a new file in `dir`. The outer error ends
    /// the run, the inner one is about this configuration only.
    fn export(
        &mut self,
        run: &mut Run<'_, '_, '_>,
        item: &Item,
        dir: &Path,
        configuration: &str,
    ) -> Result<Result<PendingFile, String>, String> {
        let (mut tried_again, mut waited) = (false, std::mem::take(&mut run.f.waited_before));
        loop {
            let waits = run.f.waits;
            let e = match translate(run.f, item, dir, configuration) {
                Ok(pending) => return Ok(Ok(pending)),
                Err(e) => e,
            };
            run.f.check()?;
            // The export waits for the disk, and then saves this once more.
            if let Some(reason) = disk::trouble(&e).filter(|_| !fetch::ends_run(&e)) {
                return Err(reason.into());
            }
            let gone = disk::gone(&run.opts.out_dir);
            let broken = disk::halt_reason(&e)
                .or(gone)
                .or_else(|| disk::unwritable(&run.opts.out_dir));
            if let Some(reason) = broken {
                return Err(if gone.is_some() { e } else { reason.to_owned() });
            }
            // The same rules as for a whole tab: see `Fetcher::only_this_limit`.
            if fetch::translation_limit(&e) {
                if run.f.only_this_limit(&e, waited)? {
                    return Ok(Err(fetch::item_limit(&e, waited)));
                }
                if run.opts.wait_for_allowance {
                    waited = true;
                    run.f.wait_for_limit()?;
                    continue;
                }
            }
            // A limit on these requests must not cost what comes after them.
            if kinds::limit(Kind::Configurations, &e).is_some() {
                self.limited = true;
                return Ok(Err(e));
            }
            if fetch::ends_run(&e) {
                return Err(e);
            }
            // What Onshape was preparing before a long wait may be gone after it.
            if run.f.waits > waits && !tried_again {
                tried_again = true;
                continue;
            }
            return Ok(Err(e));
        }
    }
}

// The requests of the default STEP file, with `configuration` in the body.
fn translate(
    f: &mut Fetcher<'_>,
    item: &Item,
    dir: &Path,
    configuration: &str,
) -> Result<PendingFile, String> {
    let link = &item.document.link;
    let eid = item.tab["id"].as_str().unwrap_or("");
    let at = format!(
        "d/{}/{}/{}/e/{eid}",
        link.document_id, link.kind, link.workspace_or_version_id
    );
    let (path, mut body) = if item.tab["elementType"] == "ASSEMBLY" {
        (
            format!("/assemblies/{at}/translations"),
            assembly::step_request(),
        )
    } else {
        (
            format!("/partstudios/{at}/export/step"),
            bundle::step_request(),
        )
    };
    body["configuration"] = json!(configuration);
    let mut pending =
        PendingFile::new(&dir.join("configuration.step")).map_err(bundle::save_error)?;
    translation::run(f, &link.document_id, &path, body, "STEP", pending.file())?;
    bundle::still_at(f, link, &item.document.mid)?;
    f.check()?;
    Ok(pending)
}

fn shape(path: &Path) -> Option<String> {
    shape_of(&mut std::fs::File::open(path).ok()?)
}

/// What tells one shape from another: the points, directions, radii, and colors in a STEP file,
/// and how many faces, solids, and placed parts it has. Names, dates, numbering, and order say
/// nothing. None: not a STEP file with points. Read in pieces, since these files can be large.
pub(crate) fn shape_of(file: &mut std::fs::File) -> Option<String> {
    file.rewind().ok()?;
    let mut reader = std::io::BufReader::new(&mut *file);
    let mut values = BTreeSet::new();
    let mut counts = [0u64; 3];
    let mut points = false;
    let mut statement = Vec::new();
    let mut quotes = 0;
    loop {
        let start = statement.len();
        if reader.read_until(b';', &mut statement).ok()? == 0 {
            break;
        }
        // A semicolon inside a quoted string does not end the statement.
        quotes += statement[start..].iter().filter(|&&b| b == b'\'').count();
        if quotes % 2 == 1 {
            continue;
        }
        let whole = std::mem::take(&mut statement);
        quotes = 0;
        let text = String::from_utf8_lossy(&whole);
        let text = text.strip_suffix(';').unwrap_or(&text);
        let Some((id, body)) = text.split_once('=') else {
            continue;
        };
        if !id.trim_start().starts_with('#') {
            continue;
        }
        let body = body.trim();
        let name = body.split('(').next().unwrap_or("").trim();
        match name {
            "ADVANCED_FACE" => counts[0] += 1,
            "MANIFOLD_SOLID_BREP" => counts[1] += 1,
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE" => counts[2] += 1,
            _ => {}
        }
        let tells = matches!(
            name,
            "CARTESIAN_POINT"
                | "DIRECTION"
                | "COLOUR_RGB"
                | "COORDINATES_LIST"
                | "CIRCLE"
                | "ELLIPSE"
                | "CYLINDRICAL_SURFACE"
                | "CONICAL_SURFACE"
                | "SPHERICAL_SURFACE"
                | "TOROIDAL_SURFACE"
        ) || body.contains("B_SPLINE");
        if tells {
            points |= matches!(name, "CARTESIAN_POINT" | "COORDINATES_LIST");
            let mut value = name.to_owned();
            // Outside the quoted strings, only the numbers count.
            for part in body.split('\'').step_by(2) {
                for token in part.split(['(', ')', ',']) {
                    if let Ok(number) = token.trim().parse::<f64>() {
                        let number = if number.abs() < 1e-10 { 0.0 } else { number };
                        value.push_str(&format!(" {number:.8e}"));
                    }
                }
            }
            values.insert(<[u8; 32]>::from(Sha256::digest(value.as_bytes())));
        }
    }
    if !points {
        return None;
    }
    let mut hash = Sha256::new();
    for count in counts {
        hash.update(count.to_le_bytes());
    }
    for value in values {
        hash.update(value);
    }
    Some(
        hash.finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_comes_first_and_at_most_fifty_are_asked_for() {
        let options: Vec<Value> = (0..30)
            .map(|n| json!({"option": format!("o{n}"), "optionName": format!("{n} mm")}))
            .collect();
        let choices = Choices::read(&json!({"configurationParameters": [
            {"btType": "BTMConfigurationParameterEnum-105", "parameterId": "List_a",
                "options": options, "defaultValue": "o2"},
            {"typeName": "BTMConfigurationParameterBoolean", "message":
                {"parameterId": "b c", "parameterName": "Holes", "defaultValue": true}},
            {"btType": "BTMConfigurationParameterQuantity-1826", "parameterId": "q",
                "parameterName": "Length"},
        ]}))
        .unwrap();
        assert_eq!(choices.unlisted, ["Length"]);
        assert_eq!(choices.total(), 60);
        let wanted = choices.wanted();
        assert_eq!(wanted.len(), 49);
        assert_eq!(
            wanted[0],
            (
                "List_a=o2;b%20c=false".to_owned(),
                "2 mm, Holes off".to_owned()
            )
        );
        assert_eq!(wanted[1].0, "List_a=o0;b%20c=true");
    }
}
