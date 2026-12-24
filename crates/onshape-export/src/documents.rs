//! The documents the signed-in account owns, read page by page, folders included.
use super::*;

/// The account's own list is read here, unless the person names another Onshape address.
pub(crate) const LIST_HOST: &str = "cad.onshape.com";
/// "My Documents", at most 20 a page (Onshape's limit). Oldest first: a document made while the
/// list is read lands at the end and does not move the pages before it.
const FIRST_PAGE: &str = "filter=0&sortColumn=createdAt&sortOrder=asc&offset=0&limit=20";
/// Start of the message for a listed document that cannot be opened; also how [`Summary`] counts it.
pub(crate) const NO_WORKSPACE: &str = "Onshape's list gave no workspace for the document";
/// Start of the message for a list that ended early; also how the export recognizes it.
pub(crate) const LIST_CUT_OFF: &str = "The list of your documents could not be read to the end";

pub(crate) struct OwnedDocument {
    pub(crate) id: String,
    pub(crate) name: String,
    /// The document's main workspace, or None when the list named none that can be used.
    pub(crate) link: Option<Link>,
    /// The list's whole entry for the document.
    pub(crate) entry: Value,
    /// When it was last changed, if the list says so.
    pub(crate) modified: Option<String>,
    /// The list says that a company or school owns it.
    pub(crate) company: bool,
}

/// Start of the message when the other workspaces of a document could not be listed; also how
/// [`Summary`] counts it.
pub(crate) const NOT_LISTED: &str = "The other workspaces of this document could not be listed";
const BAD_WORKSPACES: &str =
    "Onshape sent a list of workspaces this app cannot read. Update CAD Lifeboat and try again.";

/// The workspaces of a document but its default one, each with its name.
///
/// GET /documents/d/{did}/workspaces. This answer is verified against Onshape only during a real
/// export, so only the id and the name of each row are read. A row without them makes the whole
/// answer unreadable: a workspace must not be left out without a word.
pub(crate) fn other_workspaces(
    f: &mut Fetcher<'_>,
    document: &str,
    default: Option<&str>,
) -> Result<Vec<(Link, String)>, String> {
    // The link parser checks the shape of both ids.
    let host = f.host().to_owned();
    let link = |workspace: &str| {
        parse_link(&format!(
            "https://{host}/documents/{document}/w/{workspace}"
        ))
        .filter(|link| link.document_id == document && link.element_id.is_none())
    };
    // An id of another shape cannot be put in an address as it is.
    if link(&"0".repeat(24)).is_none() {
        return Err(BAD_WORKSPACES.into());
    }
    let answer = f.json(
        "GET",
        &format!("/documents/d/{document}/workspaces"),
        "",
        None,
    )?;
    // Every document has a workspace, so an empty list is not one.
    let rows = answer
        .as_array()
        .filter(|rows| !rows.is_empty())
        .ok_or(BAD_WORKSPACES)?;
    let mut seen = std::collections::HashSet::new();
    let mut others = Vec::new();
    for row in rows {
        let link = row["id"].as_str().and_then(link).ok_or(BAD_WORKSPACES)?;
        let name = row["name"].as_str().ok_or(BAD_WORKSPACES)?;
        let id = &link.workspace_or_version_id;
        if Some(id.as_str()) != default && seen.insert(id.clone()) {
            others.push((link, name.to_owned()));
        }
    }
    Ok(others)
}

/// Folders cost at least one request each, so a list that needs more than this ends with a message.
const MAX_FOLDERS: usize = 2000;
/// Folders inside folders, counted from a folder in the account's own list.
const MAX_DEPTH: usize = 32;

/// Faults of the first page of a folder before it counts as one that cannot be opened.
const FOLDER_TRIES: u32 = 5;
/// Waits of a minute for all such folders together: many broken folders must not cost days.
const FOLDER_WAITS: u32 = 60;

struct Folder {
    id: String,
    depth: usize,
}

#[derive(Default)]
pub(crate) struct DocumentList {
    /// The Onshape address the list is read from.
    host: String,
    /// Whether documents that a company or school owns are taken too.
    with_company: bool,
    pub(crate) documents: Vec<OwnedDocument>,
    pub(crate) not_owned: usize,
    pub(crate) trashed: usize,
    /// Every folder found, each once, in the order they are read.
    folders: Vec<Folder>,
    /// The names of the folders and what is in them.
    pub(crate) tree: folders::Tree,
    /// Folders Onshape would not list; documents in them may be missing.
    pub(crate) folders_not_opened: usize,
}
impl DocumentList {
    pub(crate) fn folder_count(&self) -> usize {
        self.folders.len()
    }
    /// Adds what only a second reading of the same list found.
    fn merge(&mut self, newer: DocumentList) {
        let known: std::collections::HashSet<String> =
            self.documents.iter().map(|d| d.id.clone()).collect();
        self.documents.extend(
            newer
                .documents
                .into_iter()
                .filter(|document| !known.contains(&document.id)),
        );
        self.not_owned = newer.not_owned;
        self.trashed = newer.trashed;
        self.folders = newer.folders;
        self.tree.update(newer.tree);
        self.folders_not_opened = self.folders_not_opened.max(newer.folders_not_opened);
    }
}

/// How reading one listing ended, when it did not fail.
enum Listing {
    Read,
    /// Onshape refused to open this folder, or the request for it as invalid, or failed each time.
    Refused,
    /// Onshape answered with the account's own list instead of the folder's.
    NotTheFolder,
}

/// Reads the list. After a pause or a longer wait, reads it once more: pages are counted from the start of the list, so a
/// document deleted during the wait moves another one to a page that was read before.
pub(crate) fn list_owned(
    f: &mut Fetcher<'_>,
    events: &dyn Fn(Event),
) -> Result<DocumentList, String> {
    let before = (f.waits, f.pauses);
    let mut list = read_all(f, events)?;
    if (f.waits, f.pauses) == before {
        return Ok(list);
    }
    events(Event::Step {
        text: "Reading the list once more, because it may have changed during the wait…".into(),
    });
    match read_all(f, events) {
        Ok(newer) => list.merge(newer),
        // The first reading was whole: export that.
        Err(e) if e.starts_with(LIST_CUT_OFF) => events(Event::Step {
            text: "The list could not be read a second time. A document that moved in it during the wait may be missing; the next export finds it.".into(),
        }),
        Err(e) => return Err(e),
    }
    Ok(list)
}

/// Reads every page, or fails: a list that ends early is never returned as if it were whole.
/// Onshape does not say whether documents inside folders are in the account's list, so each folder
/// found is read too. Without folders this sends no extra request.
fn read_all(f: &mut Fetcher<'_>, events: &dyn Fn(Event)) -> Result<DocumentList, String> {
    let mut list = DocumentList {
        host: f.host().into(),
        with_company: f.company_documents,
        ..Default::default()
    };
    let mut seen = std::collections::HashSet::new();
    read_listing(f, None, &mut seen, &mut list)?;
    let mut n = 0;
    while let Some(Folder { id, depth }) = list.folders.get(n) {
        let (id, depth) = (id.clone(), *depth);
        events(Event::Step {
            text: format!("Reading folder {} of {}…", n + 1, list.folders.len()),
        });
        match read_listing(f, Some((&id, depth)), &mut seen, &mut list)? {
            Listing::Read => {}
            Listing::Refused => list.folders_not_opened += 1,
            Listing::NotTheFolder => {
                // The other folders would get the same answer, for a whole list of requests each.
                list.folders_not_opened += list.folders.len() - n;
                break;
            }
        }
        n += 1;
    }
    Ok(list)
}

/// Reads all pages of the account's own list, or of one folder (its id and depth). With waiting
/// on, a fault is tried again without an end.
fn read_listing(
    f: &mut Fetcher<'_>,
    folder: Option<(&str, usize)>,
    seen: &mut std::collections::HashSet<String>,
    list: &mut DocumentList,
) -> Result<Listing, String> {
    let Some(mut query) = first_page(folder.map(|(id, _)| id)) else {
        return Ok(Listing::Refused);
    };
    let mut pages = std::collections::HashSet::new();
    let first = query.clone();
    // Faults in a row, for the schedule of the tries.
    let mut tries = 0;
    loop {
        pages.insert(query.clone());
        let page = match f.json("GET", "/documents", &query, None) {
            Ok(page) => page,
            Err(e) => {
                f.check()?;
                // These end the run in their own way, with their own message.
                if fetch::ends_run(&e) {
                    return Err(e);
                }
                // The usual texts for these two speak of one document and its link.
                let refused = e.starts_with("Onshape refused access to this document")
                    || e.starts_with(fetch::NOT_FOUND);
                // One folder this account may not open must not keep it from all its other
                // documents. Only for the first page: after that, the folder is known to open.
                // A fault counts only when Onshape answers another request, and with waiting
                // on only after some tries.
                let fault = fetch::server_fault(&e);
                if folder.is_some()
                    && pages.len() == 1
                    && (refused
                        || e.ends_with("(Onshape answered 400)")
                        || (fault
                            && (!f.wait_for_allowance
                                || tries >= FOLDER_TRIES
                                || f.folder_waits >= FOLDER_WAITS)
                            && f.session_works()?))
                {
                    return Ok(Listing::Refused);
                }
                if f.wait_for_allowance {
                    let later = refused || fetch::payment_or_permission(&e);
                    f.folder_waits += u32::from(folder.is_some());
                    f.wait_for_page(fault_wait(&mut tries, later))?;
                    pages.remove(&query);
                    continue;
                }
                let reason: &str = match (refused, folder) {
                    (true, None) => "Onshape did not give this account its list of documents.",
                    (true, Some(_)) => {
                        "Onshape did not give this account the contents of one of its folders."
                    }
                    (false, _) => &e,
                };
                return Err(cut_off(seen.len(), reason));
            }
        };
        let depth = folder.map_or(0, |(_, depth)| depth);
        if let Err(reason) = read_page(&page, f.user_id.as_deref(), depth, seen, list) {
            // Too many or too deep folders stay so. An answer that cannot be read may not.
            if f.wait_for_allowance && reason == UNREADABLE {
                f.wait_for_page(fault_wait(&mut tries, false))?;
                pages.remove(&query);
                continue;
            }
            return Err(cut_off(seen.len(), &reason));
        }
        f.found(list.documents.len());
        // No folder is inside itself: this is the account's own list again.
        if folder.is_some_and(|(id, _)| lists(&page, id)) {
            return Ok(Listing::NotTheFolder);
        }
        list.tree.note(&page, folder.map(|(id, _)| id));
        // Only the query is used. At another address, Onshape may still name the usual one.
        let next =
            next_query(&page, &list.host).or_else(|e| next_query(&page, LIST_HOST).map_err(|_| e));
        let next = match (next, folder) {
            // A next page that no longer names the folder is a page of another list.
            (Ok(Some(next)), Some((id, _))) if !names_folder(&next, id) => Err(BAD_NEXT),
            (Ok(Some(next)), _) if pages.contains(&next) => {
                Err("Onshape sent the same page twice.")
            }
            (next, _) => next,
        };
        match next {
            Ok(None) => return Ok(Listing::Read),
            Ok(Some(next)) => {
                tries = 0;
                query = next;
            }
            // Read this list from its start again: what was read is not added twice.
            Err(_) if f.wait_for_allowance => {
                f.wait_for_page(fault_wait(&mut tries, false))?;
                pages.clear();
                query.clone_from(&first);
            }
            Err(reason) => return Err(cut_off(seen.len(), reason)),
        }
    }
}

/// The query for the first page of the account's own list, or of a folder. None: an id of another
/// shape cannot be put in an address as it is.
pub(crate) fn first_page(folder: Option<&str>) -> Option<String> {
    let Some(id) = folder else {
        return Some(FIRST_PAGE.to_owned());
    };
    let plain = |c: u8| c.is_ascii_alphanumeric() || c == b'-' || c == b'_';
    (!id.is_empty() && id.bytes().all(plain)).then(|| format!("{FIRST_PAGE}&parentId={id}"))
}

/// One page of the list by itself: its documents that can be opened, the ids of its folders, and
/// the query of the next page. None when it cannot be read.
pub(crate) fn read_one(
    f: &Fetcher<'_>,
    page: &Value,
) -> Option<(Vec<Link>, Vec<String>, Option<String>)> {
    let mut list = DocumentList {
        host: f.host().into(),
        with_company: true,
        ..Default::default()
    };
    let mut seen = std::collections::HashSet::new();
    read_page(page, f.user_id.as_deref(), 0, &mut seen, &mut list).ok()?;
    let next = next_query(page, &list.host).or_else(|_| next_query(page, LIST_HOST));
    Some((
        list.documents.into_iter().filter_map(|d| d.link).collect(),
        list.folders.into_iter().map(|folder| folder.id).collect(),
        next.ok()?,
    ))
}

/// Every minute for the first hour, then every 20 minutes. `later`: an hour, after an answer that
/// refuses.
fn fault_wait(tries: &mut u32, later: bool) -> Duration {
    let minutes = if later {
        60
    } else if *tries < 60 {
        1
    } else {
        20
    };
    *tries += 1;
    Duration::from_secs(60 * minutes)
}

fn cut_off(read: usize, reason: &str) -> String {
    format!("{LIST_CUT_OFF}, so nothing was exported. Entries read: {read}. {reason}")
}

/// Says how many folders could not be opened. Used at the end of the run and in the log.
pub fn not_opened_text(folders: usize) -> String {
    let (what, them) = if folders == 1 {
        ("folder", "it")
    } else {
        ("folders", "them")
    };
    format!(
        "{folders} {what} could not be opened, so documents in {them} may be missing. Export those documents with their links."
    )
}

/// Whether the page has an entry with this id.
pub(crate) fn lists(page: &Value, id: &str) -> bool {
    page["items"].as_array().is_some_and(|items| {
        items
            .iter()
            .filter_map(|item| item["id"].as_str())
            .any(|item| item.eq_ignore_ascii_case(id))
    })
}

fn names_folder(query: &str, id: &str) -> bool {
    query
        .split('&')
        .filter_map(|part| part.strip_prefix("parentId="))
        .any(|parent| parent.eq_ignore_ascii_case(id))
}

/// `depth` is that of the folder the page belongs to, or 0 for the account's own list.
fn read_page(
    page: &Value,
    user_id: Option<&str>,
    depth: usize,
    seen: &mut std::collections::HashSet<String>,
    list: &mut DocumentList,
) -> Result<(), String> {
    for item in page["items"].as_array().ok_or(UNREADABLE)? {
        let id = item["id"].as_str().ok_or(UNREADABLE)?.to_ascii_lowercase();
        if !seen.insert(id.clone()) {
            continue;
        }
        if item["trash"] == true {
            list.trashed += 1;
            continue;
        }
        if item["isContainer"] == true {
            if list.folders.len() == MAX_FOLDERS {
                return Err(format!(
                    "There are more than {MAX_FOLDERS} folders. Export the documents with their links instead."
                ));
            }
            if depth == MAX_DEPTH {
                return Err(format!(
                    "Folders are more than {MAX_DEPTH} levels deep. Export the documents with their links instead."
                ));
            }
            list.folders.push(Folder {
                id: item["id"].as_str().ok_or(UNREADABLE)?.to_owned(),
                depth: depth + 1,
            });
            continue;
        }
        // Onshape does not say whether "My Documents" can hold documents shared by someone else.
        // Leave one out only when both ids are known, so a missing field never hides a document.
        // Onshape's owner type 1 is a company; a school's account is one too.
        let company = item["owner"]["type"] == 1;
        if let (Some(owner), Some(user)) = (item["owner"]["id"].as_str(), user_id) {
            if !owner.eq_ignore_ascii_case(user) && !(company && list.with_company) {
                list.not_owned += 1;
                continue;
            }
        }
        let link = item["defaultWorkspace"]["id"].as_str().and_then(|w| {
            // The link parser also checks the shape of both ids.
            parse_link(&format!("https://{}/documents/{id}/w/{w}", list.host))
        });
        list.documents.push(OwnedDocument {
            name: item["name"].as_str().unwrap_or("onshape").to_owned(),
            id,
            link,
            entry: item.clone(),
            modified: item["modifiedAt"].as_str().map(str::to_owned),
            company,
        });
    }
    Ok(())
}

/// The query of the next page, or None at the end of the list. Only the query is taken from
/// Onshape's address, and only when it names the document list on the same host.
fn next_query(page: &Value, host: &str) -> Result<Option<String>, &'static str> {
    let next = match &page["next"] {
        Value::Null => return Ok(None),
        Value::String(next) if next.is_empty() => return Ok(None),
        Value::String(next) => next,
        _ => return Err(BAD_NEXT),
    };
    let (path, query) = next
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .filter(|(authority, _)| authority.eq_ignore_ascii_case(host))
        .and_then(|(_, rest)| rest.split('#').next())
        .and_then(|rest| rest.split_once('?'))
        .ok_or(BAD_NEXT)?;
    // "api/documents" or, with a version, "api/v10/documents".
    let version = path
        .strip_prefix("api/")
        .and_then(|rest| rest.strip_suffix("documents"))
        .ok_or(BAD_NEXT)?;
    let versioned = version
        .strip_prefix('v')
        .and_then(|rest| rest.strip_suffix('/'))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()));
    if query.is_empty() || !(version.is_empty() || versioned) {
        return Err(BAD_NEXT);
    }
    Ok(Some(query.to_owned()))
}
const UNREADABLE: &str = "Onshape sent an answer that could not be read. Try again later.";
const BAD_NEXT: &str = "Onshape named a next page this app cannot use.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_page_must_be_the_document_list_on_the_same_host() {
        let next = |value: Value| next_query(&json!({ "next": value }), LIST_HOST);
        for end in [Value::Null, json!("")] {
            assert_eq!(next(end), Ok(None));
        }
        assert_eq!(next_query(&json!({}), LIST_HOST), Ok(None));
        for good in [
            "https://cad.onshape.com/api/documents?filter=0&offset=20",
            "https://cad.onshape.com/api/v10/documents?filter=0&offset=20#x",
        ] {
            assert_eq!(next(json!(good)), Ok(Some("filter=0&offset=20".into())));
        }
        for bad in [
            json!(7),
            json!("https://cad.onshape.com.example.com/api/documents?offset=20"),
            json!("https://user@cad.onshape.com/api/documents?offset=20"),
            json!("https://other.onshape.com/api/documents?offset=20"),
            json!("http://cad.onshape.com/api/documents?offset=20"),
            json!("https://cad.onshape.com/api/users?offset=20"),
            json!("https://cad.onshape.com/api/v/documents?offset=20"),
            json!("https://cad.onshape.com/api/v10/x/documents?offset=20"),
            json!("https://cad.onshape.com/api/documents"),
            json!("https://cad.onshape.com/api/documents?"),
        ] {
            assert_eq!(next(bad.clone()), Err(BAD_NEXT), "{bad}");
        }
    }
}
