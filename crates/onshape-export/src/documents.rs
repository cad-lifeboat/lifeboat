//! The documents the signed-in account owns, read page by page.
use super::*;

/// The account's own list is read here. A company's Onshape address is not covered.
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
}

#[derive(Default)]
pub(crate) struct DocumentList {
    pub(crate) documents: Vec<OwnedDocument>,
    pub(crate) not_owned: usize,
    pub(crate) trashed: usize,
    pub(crate) folders: usize,
}

/// Reads every page, or fails: a list that ends early is never returned as if it were whole.
pub(crate) fn list_owned(f: &mut Fetcher<'_>) -> Result<DocumentList, String> {
    let mut list = DocumentList::default();
    let mut seen = std::collections::HashSet::new();
    let mut pages = std::collections::HashSet::new();
    let mut query = FIRST_PAGE.to_owned();
    loop {
        if !pages.insert(query.clone()) {
            return Err(cut_off(seen.len(), "Onshape sent the same page twice."));
        }
        let page = match f.json("GET", "/documents", &query, None) {
            Ok(page) => page,
            Err(e) => {
                f.check()?;
                // These end the run in their own way, with their own message.
                if e.starts_with(fetch::LIMIT_REACHED)
                    || e.starts_with("The browser window was closed.")
                {
                    return Err(e);
                }
                // The usual texts for these two speak of one document and its link.
                let refused = e.starts_with("Onshape refused access to this document")
                    || e.starts_with(fetch::NOT_FOUND);
                let reason = if refused {
                    "Onshape did not give this account its list of documents."
                } else {
                    &e
                };
                return Err(cut_off(seen.len(), reason));
            }
        };
        let next = read_page(&page, f.user_id.as_deref(), &mut seen, &mut list)
            .and_then(|()| next_query(&page, LIST_HOST));
        match next {
            Ok(Some(next)) => query = next,
            Ok(None) => return Ok(list),
            Err(reason) => return Err(cut_off(seen.len(), reason)),
        }
    }
}

fn cut_off(read: usize, reason: &str) -> String {
    format!("{LIST_CUT_OFF}, so nothing was exported. Entries read: {read}. {reason}")
}

fn read_page(
    page: &Value,
    user_id: Option<&str>,
    seen: &mut std::collections::HashSet<String>,
    list: &mut DocumentList,
) -> Result<(), &'static str> {
    let unreadable = "Onshape sent an answer that could not be read. Try again later.";
    for item in page["items"].as_array().ok_or(unreadable)? {
        let id = item["id"].as_str().ok_or(unreadable)?.to_ascii_lowercase();
        if !seen.insert(id.clone()) {
            continue;
        }
        if item["trash"] == true {
            list.trashed += 1;
            continue;
        }
        if item["isContainer"] == true {
            list.folders += 1;
            continue;
        }
        // Onshape does not say whether "My Documents" can hold documents shared by someone else.
        // Leave one out only when both ids are known, so a missing field never hides a document.
        if let (Some(owner), Some(user)) = (item["owner"]["id"].as_str(), user_id) {
            if !owner.eq_ignore_ascii_case(user) {
                list.not_owned += 1;
                continue;
            }
        }
        let link = item["defaultWorkspace"]["id"].as_str().and_then(|w| {
            // The link parser also checks the shape of both ids.
            parse_link(&format!("https://{LIST_HOST}/documents/{id}/w/{w}"))
        });
        list.documents.push(OwnedDocument {
            name: item["name"].as_str().unwrap_or("onshape").to_owned(),
            id,
            link,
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
