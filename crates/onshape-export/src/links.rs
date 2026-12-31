#[derive(Clone, Debug)]
pub struct Link {
    pub host: String,
    pub document_id: String,
    pub kind: String,
    pub workspace_or_version_id: String,
    pub element_id: Option<String>,
    /// With a revision (`m`): a version that is this revision, when one is known.
    pub version: Option<String>,
}
impl Link {
    /// The letter and the id for the requests that Onshape takes only for a workspace or a version:
    /// those that make a file, and those for variables. It answers 404 to them for a revision.
    pub(crate) fn workspace_or_version(&self) -> (&str, &str) {
        match &self.version {
            Some(version) if self.kind == "m" => ("v", version),
            _ => (&self.kind, &self.workspace_or_version_id),
        }
    }
}
pub fn parse_link(link: &str) -> Option<Link> {
    let link = link.trim();
    let link = match (link.strip_prefix('<'), link.strip_suffix('>')) {
        (Some(_), Some(_)) => &link[1..link.len() - 1],
        (None, None) => link,
        _ => return None,
    };
    // A copied address can wrap onto another line.
    let compact: String = link.chars().filter(|c| !c.is_whitespace()).collect();
    let raw = compact
        .strip_prefix("https://")
        .or_else(|| compact.strip_prefix("http://"))?;
    let (authority, path) = raw.split_once('/')?;
    let host = valid_host(authority)?;
    let rest = path.strip_prefix("documents/")?;
    let p: Vec<_> = rest
        .split(['?', '#'])
        .next()?
        .trim_end_matches('/')
        .split('/')
        .collect();
    let hex = |s: &str| s.len() == 24 && s.bytes().all(|c| c.is_ascii_hexdigit());
    if !(p.len() == 3 || p.len() == 5)
        || !hex(p[0])
        || !matches!(p[1], "w" | "v" | "m")
        || !hex(p[2])
    {
        return None;
    }
    if p.len() == 5 && (p[3] != "e" || !hex(p[4])) {
        return None;
    }
    Some(Link {
        host,
        document_id: p[0].to_ascii_lowercase(),
        kind: p[1].into(),
        workspace_or_version_id: p[2].to_ascii_lowercase(),
        element_id: p.get(4).map(|x| x.to_ascii_lowercase()),
        version: None,
    })
}

/// Extract pasted document addresses while preserving physical line numbers in errors.
/// Surrounding prose is allowed; every URL on a line must be a document link.
pub fn parse_pasted_links(input: &str) -> Result<Vec<String>, String> {
    let mut documents = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut errors = Vec::new();
    for (n, line) in input
        .strip_prefix('\u{feff}')
        .unwrap_or(input)
        .lines()
        .enumerate()
    {
        if line.trim().is_empty() {
            continue;
        }
        let candidates: Vec<_> = if line.matches("://").count() == 1 && parse_link(line).is_some() {
            vec![line]
        } else {
            line.split(|c: char| {
                c.is_whitespace()
                    || matches!(
                        c,
                        '<' | '>' | '(' | ')' | '[' | ']' | '"' | '\'' | '`' | ',' | ';'
                    )
            })
            .filter(|word| word.contains("://"))
            .map(|word| word.trim_end_matches(['.', '!', '?', ':']))
            .collect()
        };
        let mut bad = candidates.is_empty();
        for candidate in candidates {
            if let Some(link) = parse_link(candidate) {
                // Queries and fragments only change the view.
                let mut canonical = format!(
                    "https://{}/documents/{}/{}/{}",
                    link.host, link.document_id, link.kind, link.workspace_or_version_id
                );
                if let Some(element) = link.element_id {
                    canonical.push_str(&format!("/e/{element}"));
                }
                if seen.insert(canonical.clone()) {
                    if documents.len() == 500 {
                        return Err(format!("Line {} exceeds the 500-link limit. Split the links into batches of at most 500 unique links.", n + 1));
                    }
                    documents.push(canonical);
                }
            } else {
                bad = true;
            }
        }
        if bad {
            errors.push(n + 1);
        }
    }
    if !errors.is_empty() {
        return Err(bad_lines(&errors));
    }
    if documents.is_empty() {
        return Err("Paste at least one Onshape document link.".into());
    }
    Ok(documents)
}

/// The documents that checked links point to, each once: a link to a tab stands for its document.
pub fn whole_documents(links: &[String]) -> Vec<String> {
    let mut documents: Vec<String> = Vec::new();
    for link in links {
        let document = link.split("/e/").next().unwrap_or(link);
        if !documents.iter().any(|known| known == document) {
            documents.push(document.to_owned());
        }
    }
    documents
}

/// One sentence for all lines without a usable link; at most five are named.
fn bad_lines(lines: &[usize]) -> String {
    let named: Vec<String> = lines.iter().take(5).map(ToString::to_string).collect();
    let what = match (lines, named.as_slice()) {
        ([one], _) => format!("Line {one} is not an Onshape document link."),
        (_, [first, second]) => {
            format!("Lines {first} and {second} are not Onshape document links.")
        }
        (_, [start @ .., last]) if lines.len() <= 5 => {
            format!(
                "Lines {}, and {last} are not Onshape document links.",
                start.join(", ")
            )
        }
        _ => format!(
            "Lines {}, and {} more are not Onshape document links.",
            named.join(", "),
            lines.len() - 5
        ),
    };
    format!("{what} Open the document in Onshape and copy the address bar.")
}

/// Accept a single Onshape DNS label, without ports or user information.
pub fn valid_host(host: &str) -> Option<String> {
    let host = host.to_ascii_lowercase();
    let label = host.strip_suffix(".onshape.com")?;
    if !(1..=63).contains(&label.len())
        || label.starts_with('-')
        || label.ends_with('-')
        || !label
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return None;
    }
    Some(host)
}

#[cfg(test)]
mod tests {
    use super::*;
    const IDS: &str = "/documents/0123456789abcdef01234567/w/0123456789abcdef01234567";
    #[test]
    fn a_link_to_a_tab_stands_for_its_document_once() {
        let document =
            "https://cad.onshape.com/documents/abcdef0123456789abcdef01/w/abcdef0123456789abcdef02";
        let pasted = format!(
            "{document}/e/abcdef0123456789abcdef03\n{document}\n{document}/e/abcdef0123456789abcdef04?renderMode=0"
        );
        let links = parse_pasted_links(&pasted).unwrap();
        assert_eq!(links.len(), 3);
        assert_eq!(whole_documents(&links), [document]);
    }

    #[test]
    fn pasted_text_extracts_unique_addresses() {
        let base = format!("https://cad.onshape.com{IDS}");
        let version = base.replace("/w/", "/v/");
        let microversion = base.replace("/w/", "/m/");
        let company = base.replace("cad.onshape.com", "company.onshape.com");
        let input = format!(
            "Read {base}, {version}; then {microversion}.\n[design]({company}) and <{base}>!\n{base}?view=1#tab\n{}",
            base.to_uppercase().replace("HTTPS://", "https://").replace("/DOCUMENTS/", "/documents/").replace("/W/", "/w/")
        );
        assert_eq!(
            parse_pasted_links(&input).unwrap(),
            vec![base, version, microversion, company]
        );
    }

    #[test]
    fn pasted_errors_name_every_original_line_once() {
        let good = format!("https://cad.onshape.com{IDS}");
        let input = format!("\n{good}\nprivate text\n\n{good} https://example.com/nope ftp://cad.onshape.com{IDS}\nhttps://cad.onshape.com/documents/bad");
        let error = parse_pasted_links(&input).unwrap_err();
        assert!(error.starts_with("Lines 3, 5, and 6 are not Onshape document links. Open "));
        assert_eq!(error.lines().count(), 1);
        for (count, start) in [
            (1, "Line 1 is not an Onshape document link. "),
            (2, "Lines 1 and 2 are not "),
            (5, "Lines 1, 2, 3, 4, and 5 are not "),
            (200, "Lines 1, 2, 3, 4, 5, and 195 more are not "),
        ] {
            let error = parse_pasted_links(&"bad\n".repeat(count)).unwrap_err();
            assert!(error.starts_with(start), "{error}");
        }
        assert!(!error.contains("private text"));
        assert!(!error.contains("example.com"));
        assert!(parse_pasted_links(" \n\n")
            .unwrap_err()
            .starts_with("Paste at least one"));
    }

    #[test]
    fn thousand_pasted_lines_keep_order_and_deduplicate() {
        let input = (0..1000)
            .map(|n| {
                format!(
                    "https://company.onshape.com/documents/{:024x}/m/{:024x}",
                    n % 500,
                    1
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let links = parse_pasted_links(&input).unwrap();
        assert_eq!(links.len(), 500);
        assert_eq!(links[0], input.lines().next().unwrap());
        assert_eq!(links[499], input.lines().nth(499).unwrap());
    }

    #[test]
    fn unusual_pasted_text_and_large_batches() {
        let base = format!("https://cad.onshape.com{IDS}");
        let input = format!("\u{feff}{base}\r\n<{base}>\r\n\"{base}\"\r\n[text]({base})\r\n{base} # note\r\n{base} notes");
        assert_eq!(parse_pasted_links(&input).unwrap(), vec![base]);
        let input = (0..100_000)
            .map(|n| {
                format!(
                    "https://cad.onshape.com/documents/{:024x}/w/{:024x}\r\n",
                    n % 499,
                    1
                )
            })
            .collect::<String>();
        let links = parse_pasted_links(&input).unwrap();
        assert_eq!(links.len(), 499);
        assert_eq!(links[0], input.lines().next().unwrap());
        assert_eq!(links[498], input.lines().nth(498).unwrap());
    }

    #[test]
    fn pasted_view_variants_are_accepted_once() {
        let base = format!("https://company.onshape.com{IDS}/e/abcdef0123456789abcdef01");
        let input = format!(
            " \n  {base}?mode=1#tab  \n\n{base}/\n{}\n{base}#view",
            base.replace("https://", "http://")
        );
        assert_eq!(parse_pasted_links(&input).unwrap(), vec![base]);
    }

    #[test]
    fn workspace_and_version_are_distinct_revision_requests() {
        let workspace = format!("https://cad.onshape.com{IDS}");
        let version = workspace.replace("/w/", "/v/");
        let input = format!("{workspace}\n{version}\n{workspace}\n{version}");
        assert_eq!(
            parse_pasted_links(&input).unwrap(),
            vec![workspace, version]
        );
    }

    #[test]
    fn excess_unique_links_name_the_original_line() {
        let input = (0..501)
            .map(|n| format!("https://cad.onshape.com/documents/{n:024x}/w/{:024x}", 1))
            .collect::<Vec<_>>()
            .join("\n");
        let error = parse_pasted_links(&format!("\n{input}")).unwrap_err();
        assert!(error.starts_with("Line 502 exceeds the 500-link limit."));
        assert!(error.contains("Split the links"));
        assert_eq!(error.lines().count(), 1);
    }

    #[test]
    fn pasted_link_forms() {
        for kind in ["w", "v", "m"] {
            let raw = format!(" <http://CAD.onshape.com/documents/ABCDEF0123456789ABCDEF01/{kind}/ABCDEF0123456789ABCDEF02/\n e/ABCDEF0123456789ABCDEF03/?x=1#tab> ");
            let link = parse_link(&raw).expect("pasted link");
            assert_eq!(link.document_id, "abcdef0123456789abcdef01");
            assert_eq!(link.workspace_or_version_id, "abcdef0123456789abcdef02");
            assert_eq!(link.element_id.as_deref(), Some("abcdef0123456789abcdef03"));
        }
    }
    #[test]
    fn hosts_and_links() {
        for host in [
            "cad.onshape.com",
            "acme.onshape.com",
            "ACME.Onshape.COM",
            "a.onshape.com",
            "a-b.onshape.com",
            "0.onshape.com",
        ] {
            assert_eq!(valid_host(host), Some(host.to_ascii_lowercase()));
            assert_eq!(
                parse_link(&format!("https://{host}{IDS}")).unwrap().host,
                host.to_ascii_lowercase()
            );
        }
        let longest = format!("{}.onshape.com", "a".repeat(63));
        assert!(valid_host(&longest).is_some());
        assert!(parse_link(&format!("https://{longest}{IDS}")).is_some());
        for host in [
            "onshape.com",
            "a.b.onshape.com",
            "onshape.com.evil.com",
            "evilonshape.com",
            "127.0.0.1",
            "[::1]",
            "-acme.onshape.com",
            "acme-.onshape.com",
            ".onshape.com",
            "ac_me.onshape.com",
            "acme.onshape.com:443",
            "acme.onshape.com:80",
            "user@acme.onshape.com",
            "user:pass@cad.onshape.com",
            "acme.onshape.com.",
            "ácme.onshape.com",
        ] {
            assert!(valid_host(host).is_none(), "{host}");
            assert!(
                parse_link(&format!("https://{host}{IDS}")).is_none(),
                "{host}"
            );
        }
        let too_long = format!("{}.onshape.com", "a".repeat(64));
        assert!(valid_host(&too_long).is_none());
        assert!(parse_link(&format!("https://{too_long}{IDS}")).is_none());
        for scheme in ["ftp", "file"] {
            assert!(parse_link(&format!("{scheme}://acme.onshape.com{IDS}")).is_none());
        }
    }
    #[test]
    fn link_shapes_that_are_refused() {
        let id = "0123456789abcdef01234567";
        let base = format!("https://cad.onshape.com/documents/{id}/w/{id}");
        assert!(parse_link(&base).is_some());
        assert!(parse_link(&format!("{base}/")).is_some());
        for bad in [
            String::new(),
            format!("<{base}"),
            format!("{base}>"),
            format!("cad.onshape.com/documents/{id}/w/{id}"),
            format!("https://cad.onshape.com/document/{id}/w/{id}"),
            format!("https://cad.onshape.com/documents/{id}/x/{id}"),
            format!("https://cad.onshape.com/documents/{id}/w"),
            format!("https://cad.onshape.com/documents/{id}/w/{id}/e"),
            format!("{base}/x/{id}"),
            format!("{base}/e/{id}/extra"),
            format!("{base}/e/{}", &id[1..]),
            format!("https://cad.onshape.com/documents/{}/w/{id}", &id[1..]),
            format!("https://cad.onshape.com/documents/{}g/w/{id}", &id[1..]),
            "https://cad.onshape.com".to_owned(),
        ] {
            assert!(parse_link(&bad).is_none(), "{bad}");
        }
    }
    #[test]
    fn link_keeps_kind_and_lowercases_ids() {
        let link = parse_link(
            "https://cad.onshape.com/documents/ABCDEF0123456789ABCDEF01/v/ABCDEF0123456789ABCDEF02",
        )
        .unwrap();
        assert_eq!(link.kind, "v");
        assert_eq!(link.document_id, "abcdef0123456789abcdef01");
        assert_eq!(link.workspace_or_version_id, "abcdef0123456789abcdef02");
        assert!(link.element_id.is_none());
    }
}
