//! Version strings like "0.4.3": compared by their numbers, so "0.10.0" > "0.9.9".

use std::cmp::Ordering;

/// The numbers of a version ("0.4.3" -> [0, 4, 3]); None when it has none.
pub fn numbers(version: &str) -> Option<Vec<u64>> {
    let mut result = Vec::new();
    let mut current: Option<u64> = None;
    for ch in version.chars() {
        if let Some(digit) = ch.to_digit(10) {
            current = Some(
                current
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(digit as u64),
            );
        } else if let Some(value) = current.take() {
            result.push(value);
        }
    }
    if let Some(value) = current {
        result.push(value);
    }
    if result.is_empty() {
        None
    } else {
        Some(result)
    }
}

/// Compare two versions by their numbers; missing parts count as 0 ("1.2" == "1.2.0").
pub fn compare(a: &str, b: &str) -> Ordering {
    let split = |v: &str| {
        let v = v
            .strip_prefix('v')
            .unwrap_or(v)
            .split('+')
            .next()
            .unwrap_or(v);
        let (core, pre) = v
            .split_once('-')
            .map_or((v, None), |(c, p)| (c, Some(p.to_owned())));
        (numbers(core).unwrap_or_default(), pre)
    };
    let ((a, ap), (b, bp)) = (split(a), split(b));
    for i in 0..a.len().max(b.len()) {
        let ordering = a
            .get(i)
            .copied()
            .unwrap_or(0)
            .cmp(&b.get(i).copied().unwrap_or(0));
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    match (ap, bp) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => {
            let mut a = a.split('.');
            let mut b = b.split('.');
            loop {
                match (a.next(), b.next()) {
                    (None, None) => return Ordering::Equal,
                    (None, Some(_)) => return Ordering::Less,
                    (Some(_), None) => return Ordering::Greater,
                    (Some(a), Some(b)) => {
                        let numeric = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
                        let order = match (numeric(a), numeric(b)) {
                            (true, true) => {
                                let (a, b) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
                                a.len().cmp(&b.len()).then_with(|| a.cmp(b))
                            }
                            (true, false) => Ordering::Less,
                            (false, true) => Ordering::Greater,
                            (false, false) => a.cmp(b),
                        };
                        if order != Ordering::Equal {
                            return order;
                        }
                    }
                }
            }
        }
    }
}

/// True for a plain release version: three dot-separated numbers ("0.4.3").
pub fn is_plain(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty() && part.len() <= 6 && part.bytes().all(|b| b.is_ascii_digit())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_by_numbers() {
        assert_eq!(compare("0.10.0", "0.9.9"), Ordering::Greater);
        assert_eq!(compare("0.4.3", "0.4.3"), Ordering::Equal);
        assert_eq!(compare("1.2", "1.2.0"), Ordering::Equal);
        assert_eq!(compare("0.4.2", "0.4.3"), Ordering::Less);
    }

    #[test]
    fn plain_versions_only() {
        assert!(is_plain("0.4.3"));
        assert!(!is_plain("0.4"));
        assert!(!is_plain("0.4.3-rc.1"));
        assert!(!is_plain("v0.4.3"));
    }
}

#[cfg(test)]
mod regression_tests {
    use super::*;
    #[test]
    fn prerelease_precedes_release_and_ignores_build_numbers() {
        assert_eq!(compare("v1.2.3-rc.9", "1.2.3"), Ordering::Less);
        assert_eq!(compare("1.2.3+build.9", "v1.2.3"), Ordering::Equal);
        assert_eq!(compare("1.2.3-rc.10", "1.2.3-rc.2"), Ordering::Greater);
    }
}
