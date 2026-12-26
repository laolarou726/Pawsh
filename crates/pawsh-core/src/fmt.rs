//! Shared human-readable byte, rate, duration, and UTF-8 string truncation formatters.
//!
//! Eliminates divergent copies across `pawsh-app`, `pawsh-term`, `pawsh-ui`, and plugins.

use std::fmt::Write as _;

const KIB: f64 = 1024.0;
const MIB: f64 = KIB * 1024.0;
const GIB: f64 = MIB * 1024.0;
const TIB: f64 = GIB * 1024.0;

/// Appends a human-readable binary byte size (`"0 B"`, `"1.4 KB"`, `"24.6 MB"`, `"2.10 GB"`,
/// `"1.25 TB"`) directly into `out` without intermediate allocations.
pub fn format_bytes_into(bytes: u64, out: &mut String) {
    let b = bytes as f64;
    if bytes < 1024 {
        let _ = write!(out, "{bytes} B");
    } else if b < MIB {
        let _ = write!(out, "{:.1} KB", b / KIB);
    } else if b < GIB {
        let _ = write!(out, "{:.1} MB", b / MIB);
    } else if b < TIB {
        let _ = write!(out, "{:.2} GB", b / GIB);
    } else {
        let _ = write!(out, "{:.2} TB", b / TIB);
    }
}

/// Formats a byte count into a human-readable string (`"512 B"`, `"12.4 KB"`, `"4.8 MB"`,
/// `"1.20 GB"`, `"1.25 TB"`).
#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    let mut out = String::with_capacity(12);
    format_bytes_into(bytes, &mut out);
    out
}

/// Formats a throughput rate (`"0 B/s"`, `"48.2 KB/s"`, `"12.4 MB/s"`, `"1.20 GB/s"`).
#[must_use]
pub fn format_rate(bytes_per_sec: u64) -> String {
    let mut out = String::with_capacity(14);
    format_bytes_into(bytes_per_sec, &mut out);
    out.push_str("/s");
    out
}

/// Formats a duration in milliseconds into a concise human-readable string
/// (`"0ms"`, `"450ms"`, `"2.4s"`, `"15s"`, `"1m 05s"`, `"1h 02m"`).
#[must_use]
pub fn format_duration_ms(ms: u64) -> String {
    if ms < 1_000 {
        format!("{ms}ms")
    } else if ms < 9_950 {
        let tenths = (ms + 50) / 100;
        let secs = tenths / 10;
        let frac = tenths % 10;
        format!("{secs}.{frac}s")
    } else if ms < 59_500 {
        let secs = (ms + 500) / 1_000;
        format!("{secs}s")
    } else if ms < 3_600_000 {
        let total_secs = if ms < 60_000 { 60 } else { ms / 1_000 };
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        format!("{mins}m {secs:02}s")
    } else {
        let total_mins = ms / 60_000;
        let hours = total_mins / 60;
        let mins = total_mins % 60;
        format!("{hours}h {mins:02}m")
    }
}

/// Clamps byte index `idx` downward to the nearest valid UTF-8 character boundary in `s`
/// (`<= idx.min(s.len())`).
#[inline]
#[must_use]
pub fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Truncates `text` to at most `max_chars` Unicode scalar values, appending `'…'` when clipped.
///
/// Single-pass over `text.char_indices()`; returns `text` unchanged when its character count is
/// `<= max_chars`, and `""` when `max_chars == 0`.
#[must_use]
pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let keep = max_chars - 1;
    let mut indices = text.char_indices();
    let mut split_at = 0usize;
    let mut count = 0usize;
    while count < keep {
        if let Some((idx, ch)) = indices.next() {
            split_at = idx + ch.len_utf8();
            count += 1;
        } else {
            return text.to_string();
        }
    }
    match indices.next() {
        None => text.to_string(),
        Some(_) if indices.next().is_none() => text.to_string(),
        Some(_) => {
            let mut out = String::with_capacity(split_at + '…'.len_utf8());
            out.push_str(&text[..split_at]);
            out.push('…');
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_bytes_and_rate_cover_all_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1024), "1.0 KB");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MB");
        assert_eq!(format_bytes(2 * 1024 * 1024 * 1024), "2.00 GB");
        assert_eq!(format_bytes(3 * 1024_u64.pow(4)), "3.00 TB");
        assert_eq!(format_rate(2048), "2.0 KB/s");

        let mut buf = String::from("size=");
        format_bytes_into(4096, &mut buf);
        assert_eq!(buf, "size=4.0 KB");
    }

    #[test]
    fn format_duration_ms_rounds_cleanly_across_thresholds() {
        assert_eq!(format_duration_ms(0), "0ms");
        assert_eq!(format_duration_ms(999), "999ms");
        assert_eq!(format_duration_ms(1_000), "1.0s");
        assert_eq!(format_duration_ms(2_449), "2.4s");
        assert_eq!(format_duration_ms(2_450), "2.5s");
        assert_eq!(format_duration_ms(9_949), "9.9s");
        assert_eq!(format_duration_ms(9_950), "10s");
        assert_eq!(format_duration_ms(59_499), "59s");
        assert_eq!(format_duration_ms(59_500), "1m 00s");
        assert_eq!(format_duration_ms(65_000), "1m 05s");
        assert_eq!(format_duration_ms(3_600_000), "1h 00m");
        assert_eq!(format_duration_ms(3_720_000), "1h 02m");
    }

    #[test]
    fn clamp_char_boundary_and_truncate_chars_handle_utf8_and_edges() {
        let s = "a你好b";
        assert_eq!(clamp_char_boundary(s, 0), 0);
        assert_eq!(clamp_char_boundary(s, 1), 1);
        assert_eq!(clamp_char_boundary(s, 2), 1);
        assert_eq!(clamp_char_boundary(s, 3), 1);
        assert_eq!(clamp_char_boundary(s, 4), 4);
        assert_eq!(clamp_char_boundary(s, 99), s.len());

        assert_eq!(truncate_chars("hello", 0), "");
        assert_eq!(truncate_chars("", 1), "");
        assert_eq!(truncate_chars("a", 1), "a");
        assert_eq!(truncate_chars("ab", 1), "…");
        assert_eq!(truncate_chars("abc", 3), "abc");
        assert_eq!(truncate_chars("abcd", 3), "ab…");
        assert_eq!(truncate_chars("你好世界", 4), "你好世界");
        assert_eq!(truncate_chars("你好世界", 3), "你好…");
        assert_eq!(truncate_chars("hi", 10), "hi");
    }
}
