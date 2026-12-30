//! Uploaded files and Feature Studios of which nothing changed although their document did. Each
//! edit gives the whole document a new revision, but a tab has a revision of its own too. When that
//! one and the name of the tab are what they were when the file was saved, the saved file also
//! stands for the new revision of the document, and Onshape is not asked for it.
//!
//! Only for content that nothing outside the tab takes part in. A Part Studio, an assembly, or a
//! drawing can change through another tab or document. So can a Variable Studio, as far as this
//! code can tell: what is saved of it is Onshape's answer with its variables, not what a person
//! typed, and nothing here shows that no other tab has a part in that answer.
use super::*;
use resume::{HostedRecord, SavedTab};

/// Whether the content of tabs with this `elementType` is that of the tab alone.
pub(crate) fn own_content(kind: &str) -> bool {
    matches!(kind, "BLOB" | "FEATURESTUDIO")
}

/// The tab as its row in Onshape's list says. None without a revision of its own.
fn listed(tab: &Value) -> Option<SavedTab> {
    let text = |key: &str| tab[key].as_str().filter(|text| !text.is_empty());
    own_content(text("elementType")?).then_some(())?;
    Some(SavedTab {
        revision: text("microversionId")?.to_owned(),
        name: text("name")?.to_owned(),
    })
}

/// What to note with a file saved at the document revision `mid`. None when the row of the tab is
/// of another revision: the document was edited after it was listed.
pub(crate) fn saved_tab(tab: &Value, mid: &str) -> Option<SavedTab> {
    history_savings::tab_revision(tab, mid)?;
    listed(tab)
}

/// Looks at the tabs of a document that was just listed. Those that did not change get a record at
/// this revision of the document, so they count as saved like in a document without changes. True
/// when there is something new to store.
pub(crate) fn carry_over(
    state: &mut resume::State,
    layout: &folders::Layout,
    seen: &document_info::Seen<'_>,
) -> bool {
    let mut changed = false;
    for tab in &seen.tabs.0 {
        let (Some(now), Some(eid)) = (listed(tab), tab["id"].as_str()) else {
            continue;
        };
        let (host, document) = (seen.link.host.as_str(), seen.link.document_id.as_str());
        changed |= if resume::saved_host(state, host, document, eid, seen.mid) {
            learn(state, layout, seen, tab, now)
        } else {
            carry(state, seen.link, seen.mid, seen.workspace, eid, &now)
        };
    }
    changed
}

/// The same for one tab whose turn has come. Since its document was listed, another workspace can
/// have saved the same content: Feature Studios are saved only after every workspace was listed.
pub(crate) fn carry_tab(
    state: &mut resume::State,
    link: &Link,
    mid: &str,
    workspace: Option<&str>,
    tab: &Value,
) -> bool {
    let (Some(now), Some(eid)) = (saved_tab(tab, mid), tab["id"].as_str()) else {
        return false;
    };
    !resume::saved_host(state, &link.host, &link.document_id, eid, mid)
        && carry(state, link, mid, workspace, eid, &now)
}

/// The workspace that files are named after, when `workspace` is the name of one beside the
/// default one.
fn named_after<'a>(link: &'a Link, workspace: Option<&str>) -> Option<&'a str> {
    workspace.map(|_| link.workspace_or_version_id.as_str())
}

/// Gives the saved file of an unchanged tab a record at this revision of the document.
fn carry(
    state: &mut resume::State,
    link: &Link,
    mid: &str,
    workspace: Option<&str>,
    eid: &str,
    now: &SavedTab,
) -> bool {
    let own = named_after(link, workspace);
    let same = state.of_tab(&link.host, &link.document_id, eid, &now.revision);
    // A file named after another workspace would mislead. One with a plain name is right for all,
    // but that of the workspace itself comes first.
    let found = same
        .into_iter()
        .filter(|(record, _)| record.tab.as_ref() == Some(now))
        .filter(|(record, _)| record.workspace.is_none() || record.workspace.as_deref() == own)
        .max_by_key(|(record, _)| record.workspace.as_deref() == own)
        .map(|(record, size)| (record.clone(), size));
    let Some((mut record, size)) = found else {
        return false;
    };
    record.microversion = mid.to_owned();
    state.push_written(record, size);
    true
}

/// A file saved by an earlier version of the app, which noted only the revision of the document.
/// The document is still at that revision, and a revision never changes, so what is listed now is
/// what was saved. A document can get a new name for a tab without a new revision (saved bundles
/// are renamed for that), so the file must also have the name it would get today.
fn learn(
    state: &mut resume::State,
    layout: &folders::Layout,
    seen: &document_info::Seen<'_>,
    tab: &Value,
    now: SavedTab,
) -> bool {
    let link = seen.link;
    let eid = tab["id"].as_str().unwrap_or("");
    let mut changed = false;
    for index in state.indices(&link.host, &link.document_id, eid, seen.mid) {
        let record = &state[index];
        if record.uploaded && record.tab.is_none() && is_called(record, layout, seen, tab) {
            state.note_tab(index, now.clone());
            changed = true;
        }
    }
    changed
}

/// Whether the file has the name that this tab gives a new file, maybe with a number.
fn is_called(
    record: &HostedRecord,
    layout: &folders::Layout,
    seen: &document_info::Seen<'_>,
    tab: &Value,
) -> bool {
    let workspace = match record.workspace.as_deref() {
        None => None,
        named if named == named_after(seen.link, seen.workspace) => seen.workspace,
        // Of a workspace whose name is not known here.
        Some(_) => return false,
    };
    let name = tab["name"].as_str().unwrap_or("");
    let (stem, extension) = if tab["elementType"] == "BLOB" {
        let (stem, extension) = match workspace {
            Some(workspace) => files::file_name_in(workspace, name),
            None => files::file_name(name),
        };
        let extension = match extension {
            // A name without a file type gets the one that the file shows. A file that an earlier
            // version saved without it is saved once more, with its type, when the document changes.
            None => {
                let open = std::fs::File::open(&record.path);
                match open.and_then(|mut file| files::found_type(&mut file)) {
                    Ok(found) => found.map(str::to_owned),
                    Err(_) => return false,
                }
            }
            named => named,
        };
        (stem, extension)
    } else {
        let in_folder = layout.holds(&record.host, &record.document, &record.path);
        let stem = folders::stem(in_folder, seen.name, workspace, name);
        (stem, Some("fs".to_owned()))
    };
    let end = extension.map(|e| format!(".{e}")).unwrap_or_default();
    record
        .path
        .file_name()
        .and_then(|file| file.to_str())
        .and_then(|file| file.strip_suffix(end.as_str())?.strip_prefix(&stem))
        .is_some_and(|rest| rest.is_empty() || resume::is_number(rest))
}
