//! Is there a newer CAD Lifeboat? Asks GitHub for the latest release; the person installs it.

use crate::fusion::Http;
use crate::version;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

const LATEST: &str = "https://api.github.com/repos/cad-lifeboat/lifeboat/releases/latest";
const PAGE: &str = "https://github.com/cad-lifeboat/lifeboat/releases/tag/";
const MAX_BYTES: usize = 4 * 1024 * 1024;

/// A release newer than this app, and its page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Newer {
    pub version: String,
    pub page: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// The newer release, or None when this app is the newest. An error means nobody could be asked.
pub fn newer(http: &dyn Http, current: &str) -> Result<Option<Newer>, String> {
    let bytes = http.get(LATEST, MAX_BYTES, &mut |_, _| {})?;
    let release: Release =
        serde_json::from_slice(&bytes).map_err(|_| "unreadable answer from GitHub".to_owned())?;
    let version = release
        .tag_name
        .strip_prefix('v')
        .unwrap_or(&release.tag_name);
    // The tag becomes text and part of a link, so only a plain version is taken.
    let plain = version.split('.').count() == 3
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
    if release.draft
        || release.prerelease
        || !plain
        || version::compare(version, current) != Ordering::Greater
    {
        return Ok(None);
    }
    Ok(Some(Newer {
        version: version.to_owned(),
        page: format!("{PAGE}{}", release.tag_name),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Answer(Result<&'static str, &'static str>);

    impl Http for Answer {
        fn get(
            &self,
            url: &str,
            _: usize,
            _: &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<Vec<u8>, String> {
            assert_eq!(url, LATEST);
            self.0
                .map(|text| text.as_bytes().to_vec())
                .map_err(str::to_owned)
        }
    }

    #[test]
    fn names_only_a_newer_published_release() {
        let found = newer(&Answer(Ok(r#"{"tag_name":"v0.10.0"}"#)), "0.2.1").unwrap();
        assert_eq!(
            found,
            Some(Newer {
                version: "0.10.0".into(),
                page: "https://github.com/cad-lifeboat/lifeboat/releases/tag/v0.10.0".into(),
            })
        );
        for same_or_unusable in [
            r#"{"tag_name":"v0.2.1"}"#,
            r#"{"tag_name":"v0.2.0"}"#,
            r#"{"tag_name":"v0.3.0","draft":true}"#,
            r#"{"tag_name":"v0.3.0","prerelease":true}"#,
            r#"{"tag_name":"v9/../../x"}"#,
            r#"{"tag_name":"v0.3"}"#,
        ] {
            assert_eq!(newer(&Answer(Ok(same_or_unusable)), "0.2.1"), Ok(None));
        }
    }

    #[test]
    fn no_answer_is_an_error_not_up_to_date() {
        assert!(newer(&Answer(Err("no connection")), "0.2.1").is_err());
        assert!(newer(&Answer(Ok("<html>")), "0.2.1").is_err());
    }
}
