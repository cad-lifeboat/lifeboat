use super::*;
pub(crate) fn utc_now() -> String {
    iso(SystemTime::now())
}
pub(crate) fn iso(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(secs: u64) -> String {
        iso(UNIX_EPOCH + Duration::from_secs(secs))
    }
    #[test]
    fn epoch_and_end_of_first_day() {
        assert_eq!(at(0), "1970-01-01T00:00:00Z");
        assert_eq!(at(86399), "1970-01-01T23:59:59Z");
        assert_eq!(at(86400), "1970-01-02T00:00:00Z");
    }
    #[test]
    fn leap_days_and_century_rules() {
        assert_eq!(at(951782400), "2000-02-29T00:00:00Z");
        assert_eq!(at(951868800), "2000-03-01T00:00:00Z");
        assert_eq!(at(1709164800), "2024-02-29T00:00:00Z");
        assert_eq!(at(4102444800), "2100-01-01T00:00:00Z");
        // 2100 is not a leap year.
        assert_eq!(at(4107542400), "2100-03-01T00:00:00Z");
        assert_eq!(at(4107542399), "2100-02-28T23:59:59Z");
    }
    #[test]
    fn time_before_the_epoch_reads_as_the_epoch() {
        assert_eq!(
            iso(UNIX_EPOCH - Duration::from_secs(5)),
            "1970-01-01T00:00:00Z"
        );
    }
    #[test]
    fn utc_now_has_the_fixed_shape() {
        let now = utc_now();
        let b = now.as_bytes();
        assert_eq!(b.len(), 20);
        for (i, c) in b.iter().enumerate() {
            match i {
                4 | 7 => assert_eq!(*c, b'-'),
                10 => assert_eq!(*c, b'T'),
                13 | 16 => assert_eq!(*c, b':'),
                19 => assert_eq!(*c, b'Z'),
                _ => assert!(c.is_ascii_digit(), "{now}"),
            }
        }
    }
}
