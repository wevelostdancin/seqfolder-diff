//! UTC timestamps without a date/time dependency.
//!
//! Manifests store nanoseconds since the Unix epoch. People read UTC dates, so this module
//! formats them with the civil-from-days algorithm (Howard Hinnant) and nothing else.

use std::time::{SystemTime, UNIX_EPOCH};

/// Nanoseconds since the Unix epoch, now.
pub fn now_ns() -> i64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(elapsed.as_nanos()).unwrap_or(i64::MAX)
}

/// Formats `ns` as an RFC 3339 UTC timestamp, e.g. `2026-12-16T11:14:05Z`.
pub fn format_rfc3339(ns: i64) -> String {
    let (year, month, day, hour, minute, second) = parts(ns);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Formats `ns` for people, e.g. `2026-12-16 11:14:05 UTC`.
pub fn format_utc(ns: i64) -> String {
    let (year, month, day, hour, minute, second) = parts(ns);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

/// The current UTC time in RFC 3339 form.
pub fn now_rfc3339() -> String {
    format_rfc3339(now_ns())
}

fn parts(ns: i64) -> (i64, u32, u32, u32, u32, u32) {
    let seconds = ns.div_euclid(1_000_000_000);
    let days = seconds.div_euclid(86_400);
    let of_day = seconds.rem_euclid(86_400) as u32;
    let (year, month, day) = civil_from_days(days);
    let hour = of_day / 3_600;
    let minute = of_day % 3_600 / 60;
    let second = of_day % 60;
    (year, month, day, hour, minute, second)
}

/// Days since 1970-01-01 → (year, month 1–12, day 1–31), proleptic Gregorian calendar.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    // Shift the epoch to 0000-03-01, where leap days fall at the end of the 400-year cycle.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_and_known_instants() {
        assert_eq!(format_rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(
            format_rfc3339(1_797_419_645_000_000_000),
            "2026-12-16T11:14:05Z"
        );
        assert_eq!(
            format_utc(1_797_419_645_000_000_000),
            "2026-12-16 11:14:05 UTC"
        );
        assert_eq!(
            format_rfc3339(1_709_208_000_000_000_000),
            "2024-02-29T12:00:00Z"
        );
        assert_eq!(
            format_rfc3339(946_684_800_000_000_000),
            "2000-01-01T00:00:00Z"
        );
    }

    #[test]
    fn subsecond_values_round_down_to_the_second() {
        assert_eq!(format_rfc3339(999_999_999), "1970-01-01T00:00:00Z");
        assert_eq!(format_rfc3339(1_000_000_000), "1970-01-01T00:00:01Z");
        assert_eq!(
            format_rfc3339(1_797_419_645_999_999_999),
            "2026-12-16T11:14:05Z"
        );
    }

    #[test]
    fn pre_epoch_instants_are_negative_and_floor_correctly() {
        assert_eq!(format_rfc3339(-1), "1969-12-31T23:59:59Z");
        assert_eq!(format_rfc3339(-1_000_000_000), "1969-12-31T23:59:59Z");
        assert_eq!(format_rfc3339(-1_000_000_001), "1969-12-31T23:59:58Z");
        assert_eq!(format_rfc3339(-86_400_000_000_000), "1969-12-31T00:00:00Z");
    }

    #[test]
    fn leap_years_and_year_boundaries() {
        assert_eq!(
            format_rfc3339(1_709_164_800_000_000_000),
            "2024-02-29T00:00:00Z"
        );
        assert_eq!(
            format_rfc3339(1_735_689_599_000_000_000),
            "2024-12-31T23:59:59Z"
        );
        assert_eq!(
            format_rfc3339(1_735_689_600_000_000_000),
            "2025-01-01T00:00:00Z"
        );
        // 2100 is not a leap year.
        assert_eq!(
            format_rfc3339(4_107_542_400_000_000_000),
            "2100-03-01T00:00:00Z"
        );
    }

    #[test]
    fn now_is_plausible() {
        let now = now_ns();
        assert!(now > 1_700_000_000_000_000_000);
        assert!(now_rfc3339().ends_with('Z'));
    }
}
