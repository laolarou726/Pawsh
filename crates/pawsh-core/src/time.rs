//! Zero-dependency Unix epoch helpers and UTC civil calendar formatting.
//!
//! Implements Howard Hinnant's civil-from-days algorithm once so logging, updater, SFTP,
//! SSH telemetry, and session plugins never drift on UTC timestamp math.

use std::time::{SystemTime, UNIX_EPOCH};

/// Returns the current wall-clock time in milliseconds since [`UNIX_EPOCH`] (`0` if clock
/// precedes epoch, saturating at `u64::MAX`).
#[inline]
#[must_use]
pub fn unix_epoch_ms() -> u64 {
    unix_epoch_ms_from(SystemTime::now())
}

/// Converts a [`SystemTime`] into milliseconds since [`UNIX_EPOCH`].
#[inline]
#[must_use]
pub fn unix_epoch_ms_from(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Returns the current wall-clock time in whole seconds since [`UNIX_EPOCH`].
#[inline]
#[must_use]
pub fn unix_epoch_secs() -> u64 {
    unix_epoch_secs_from(SystemTime::now())
}

/// Converts a [`SystemTime`] into whole seconds since [`UNIX_EPOCH`].
#[inline]
#[must_use]
pub fn unix_epoch_secs_from(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Converts a count of days since `1970-01-01` (signed, proleptic Gregorian calendar) into
/// `(year, month: 1..=12, day: 1..=31)` using Howard Hinnant's civil-from-days algorithm.
#[inline]
#[must_use]
pub const fn civil_from_days(days_since_unix_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_unix_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097).cast_unsigned(); // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe.cast_signed() + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = y + if m <= 2 { 1 } else { 0 };
    #[expect(
        clippy::cast_possible_truncation,
        reason = "m is strictly in 1..=12 and d is strictly in 1..=31"
    )]
    (year, m as u32, d as u32)
}

/// Converts a [`SystemTime`] into a UTC `"YYYY-MM-DD"` date tag.
#[must_use]
pub fn utc_date_tag(now: SystemTime) -> String {
    format_epoch_utc_date(unix_epoch_secs_from(now))
}

/// Converts Unix epoch seconds into a UTC `"YYYY-MM-DD"` date string.
#[must_use]
pub fn format_epoch_utc_date(epoch_secs: u64) -> String {
    let days = (epoch_secs / 86_400).cast_signed();
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Converts Unix epoch seconds into `"YYYY-MM-DD HH:MM UTC"`.
#[must_use]
pub fn format_epoch_utc_hm(epoch_secs: u64) -> String {
    let days = (epoch_secs / 86_400).cast_signed();
    let secs_of_day = epoch_secs % 86_400;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02} UTC")
}

/// Converts a [`SystemTime`] into a compact UTC timestamp (`"YYYYMMDD-HHMMSS"`).
#[must_use]
pub fn format_utc_timestamp_compact(now: SystemTime) -> String {
    let secs = unix_epoch_secs_from(now);
    let days = (secs / 86_400).cast_signed();
    let day_secs = secs % 86_400;
    let hour = day_secs / 3600;
    let min = (day_secs % 3600) / 60;
    let sec = day_secs % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}{month:02}{day:02}-{hour:02}{min:02}{sec:02}")
}

/// Converts a [`SystemTime`] into an ISO-8601 UTC timestamp (`"YYYY-MM-DDTHH:MM:SSZ"`).
#[must_use]
pub fn format_utc_timestamp_iso(now: SystemTime) -> String {
    let secs = unix_epoch_secs_from(now);
    let days = (secs / 86_400).cast_signed();
    let day_secs = secs % 86_400;
    let hour = day_secs / 3600;
    let min = (day_secs % 3600) / 60;
    let sec = day_secs % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn civil_from_days_matches_known_dates_and_leap_years() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        // 2000-02-29 (leap day divisible by 400)
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        // 2024-02-29 (standard leap day)
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        // 2026-01-01
        assert_eq!(civil_from_days(20_454), (2026, 1, 1));
    }

    #[test]
    fn utc_timestamp_formatters_match_expected_layouts() {
        assert_eq!(utc_date_tag(UNIX_EPOCH), "1970-01-01");
        assert_eq!(format_epoch_utc_date(0), "1970-01-01");
        assert_eq!(format_epoch_utc_hm(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_utc_timestamp_compact(UNIX_EPOCH), "19700101-000000");
        assert_eq!(format_utc_timestamp_iso(UNIX_EPOCH), "1970-01-01T00:00:00Z");

        let ts = UNIX_EPOCH + Duration::from_secs(1_767_225_600 + 3661);
        assert_eq!(utc_date_tag(ts), "2026-01-01");
        assert_eq!(
            format_epoch_utc_hm(1_767_225_600 + 3661),
            "2026-01-01 01:01 UTC"
        );
        assert_eq!(format_utc_timestamp_compact(ts), "20260101-010101");
        assert_eq!(format_utc_timestamp_iso(ts), "2026-01-01T01:01:01Z");
        assert_eq!(
            unix_epoch_ms_from(UNIX_EPOCH + Duration::from_millis(1234)),
            1234
        );
        assert!(unix_epoch_ms() > 0);
        assert!(unix_epoch_secs() > 0);
    }
}
