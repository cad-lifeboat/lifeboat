#[derive(Clone, Debug)]
pub struct Link {
    pub host: String,
    pub document_id: String,
    pub kind: String,
    pub workspace_or_version_id: String,
    pub element_id: Option<String>,
}
pub fn parse_link(link: &str) -> Option<Link> {
    let raw = link.trim().strip_prefix("https://")?;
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
    if !(p.len() == 3 || p.len() == 5) || !hex(p[0]) || !matches!(p[1], "w" | "v") || !hex(p[2]) {
        return None;
    }
    if p.len() == 5 && (p[3] != "e" || !hex(p[4])) {
        return None;
    }
    Some(Link {
        host,
        document_id: p[0].into(),
        kind: p[1].into(),
        workspace_or_version_id: p[2].into(),
        element_id: p.get(4).map(|x| x.to_string()),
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
        for scheme in ["http", "ftp"] {
            assert!(parse_link(&format!("{scheme}://acme.onshape.com{IDS}")).is_none());
        }
    }
}
