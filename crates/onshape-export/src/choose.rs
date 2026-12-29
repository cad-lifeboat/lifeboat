//! "Choose documents": the list of the account's documents, and which of them an export takes.
use super::*;
use documents::OwnedDocument;
use std::collections::BTreeSet;

/// Which documents [`export_all`] takes, and in what order. The default is every document, in the
/// order of Onshape's list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Choice {
    /// Only these documents, by id in lowercase.
    pub only: Option<BTreeSet<String>>,
    /// Not these documents, by id in lowercase. A document not named here is taken, also when it
    /// is new.
    pub skip: BTreeSet<String>,
    /// The most recently changed documents first, as far as the list says when.
    pub newest_first: bool,
}
impl Choice {
    /// Every document is taken.
    pub(crate) fn takes_all(&self) -> bool {
        self.only.is_none() && self.skip.is_empty()
    }

    /// Leaves the chosen documents in the list, in their order. Returns the ids of `only` that
    /// the list does not have.
    pub(crate) fn apply(&self, documents: &mut Vec<OwnedDocument>) -> Vec<String> {
        let mut missing = Vec::new();
        if let Some(only) = &self.only {
            let listed: HashSet<&str> = documents.iter().map(|d| d.id.as_str()).collect();
            missing.extend(
                only.iter()
                    .filter(|id| !listed.contains(id.as_str()))
                    .cloned(),
            );
        }
        documents.retain(|document| {
            self.only
                .as_ref()
                .is_none_or(|only| only.contains(&document.id))
                && !self.skip.contains(&document.id)
        });
        if self.newest_first {
            // The sort keeps the list's order among equals. Documents without a date come last.
            documents.sort_by(|a, b| b.modified.cmp(&a.modified));
        }
        missing
    }
}

/// One document of the list to choose from.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ListedDocument {
    pub id: String,
    pub name: String,
    /// When the document was last changed, as Onshape's list says it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    /// Whether the folder has saved files of it. None when the folder has no list of saved files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct DocumentChoices {
    pub documents: Vec<ListedDocument>,
    /// Folders Onshape would not list, so documents in them may be missing.
    pub folders_not_opened: usize,
}

/// Read the list of the account's documents in the browser, and export nothing. `events` gets the
/// steps and the request to sign in.
pub fn list_documents(
    opts: &Options,
    events: &dyn Fn(Event),
    cancel: Arc<AtomicBool>,
) -> Result<DocumentChoices, String> {
    let _profile = claim_profile(opts)?;
    events(Event::Step {
        text: "Opening Onshape in the browser…".into(),
    });
    let mut session = open_window(opts, events, &cancel)?;
    list_documents_with_transport(opts, events, cancel, &mut session, &SystemClock)
}

/// [`list_documents`] with an injectable browser request and time interface.
pub fn list_documents_with_transport(
    opts: &Options,
    events: &dyn Fn(Event),
    cancel: Arc<AtomicBool>,
    transport: &mut dyn Transport,
    clock: &dyn Clock,
) -> Result<DocumentChoices, String> {
    let forward = |event: Event| match event {
        Event::Step { .. } | Event::SignInNeeded => events(event),
        Event::Held { reason, .. } => events(Event::Step { text: reason }),
        Event::Now(now) => {
            if let Some(found) = now.found {
                events(Event::Step {
                    text: format!("Documents found so far: {found}"),
                });
            }
        }
        _ => {}
    };
    let mut f = Fetcher::new(transport, clock, &forward, cancel, opts.min_interval);
    f.live_interval = opts.live_interval.clone();
    f.hold_file = opts.hold_file.clone();
    f.saved_sign_in = opts.tried_sign_in();
    f.own_list = true;
    f.listing = true;
    f.company_documents = opts.company_documents;
    f.use_host(opts.host.as_deref().unwrap_or(documents::LIST_HOST))?;
    let host = f.host().to_owned();
    f.wait_for_sign_in(false)?;
    forward(Event::Step {
        text: "Reading the list of your documents…".into(),
    });
    let list = documents::list_owned(&mut f, &forward)?;
    let saved = opts
        .state_file
        .as_deref()
        .and_then(|state_file| saved_documents(state_file, &host));
    Ok(DocumentChoices {
        folders_not_opened: list.folders_not_opened,
        documents: list
            .documents
            .into_iter()
            .map(|document| ListedDocument {
                saved: saved.as_ref().map(|saved| saved.contains(&document.id)),
                id: document.id,
                name: document.name,
                modified: document.modified,
            })
            .collect(),
    })
}

/// The documents with a file in the list of saved files. Only read: a list that an export left in
/// the middle of a change is for the next export to finish.
fn saved_documents(state_file: &Path, listed_at: &str) -> Option<HashSet<String>> {
    let rows: Vec<Value> = serde_json::from_slice(&std::fs::read(state_file).ok()?).ok()?;
    Some(
        rows.iter()
            .filter(|row| {
                // A record without a host is one of cad.onshape.com.
                row["host"].as_str().unwrap_or(documents::LIST_HOST) == listed_at
            })
            .filter_map(|row| row["document"].as_str())
            .map(str::to_ascii_lowercase)
            .collect(),
    )
}
