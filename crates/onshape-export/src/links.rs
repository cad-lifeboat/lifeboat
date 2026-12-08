#[derive(Clone, Debug)]
pub struct Link {
    pub host: String,
    pub document_id: String,
    pub kind: String,
    pub workspace_or_version_id: String,
    pub element_id: Option<String>,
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
    })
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
