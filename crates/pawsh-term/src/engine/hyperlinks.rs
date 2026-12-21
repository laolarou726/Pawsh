//! Fast viewport & row-level hyperlink scanner covering explicit OSC 8 links,
//! bare URLs (`http://`, `https://`, `mailto:`, `file://`), and local file paths
//! with optional `:line` / `:line:col` or `(line,col)` suffixes (Windows & POSIX).

use std::sync::{Arc, OnceLock};

use pawsh_core::{CellFlags, RowFlags, TerminalRow, TerminalSnapshot};
use regex::Regex;

/// Target metadata resolved for a [`DetectedLink`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LinkTarget {
    /// Explicit OSC 8 hyperlink embedded in terminal cell metadata.
    Osc8 { id: Option<Arc<str>>, uri: Arc<str> },
    /// Implicit bare URL (`http://`, `https://`, `mailto:`, `file://`).
    Url(String),
    /// Local filesystem path with optional 1-based line and column offsets.
    FilePath {
        path: String,
        line: Option<u32>,
        col: Option<u32>,
    },
}

/// Detected clickable link span `[start_col, end_col)` on a single viewport row.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DetectedLink {
    pub row: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub matched_text: String,
    pub target: LinkTarget,
}

impl DetectedLink {
    #[inline]
    pub const fn contains_col(&self, col: usize) -> bool {
        col >= self.start_col && col < self.end_col
    }
}

/// Extracted single-row UTF-8 text together with an optional byte-to-column mapping table.
///
/// For pure ASCII rows (`RowFlags::ASCII_ONLY`), `col_map` is `None` and `byte_offset == col`
/// with zero extra heap allocation.
pub(crate) struct RowTextMap {
    pub(crate) text: String,
    /// Sorted `(byte_offset, col_start, col_end)` entries per codepoint when non-ASCII/wide.
    col_map: Option<Vec<(usize, usize, usize)>>,
}

impl RowTextMap {
    /// Extracts clean searchable text and cell column mapping from `row`.
    pub(crate) fn from_row(row: &TerminalRow) -> Self {
        let Some(last_vis) = row.last_visible_col else {
            return Self {
                text: String::new(),
                col_map: None,
            };
        };
        let end = (usize::from(last_vis) + 1).min(row.cells.len());

        if row.row_flags.contains(RowFlags::ASCII_ONLY)
            && !row.row_flags.contains(RowFlags::HAS_ZEROWIDTH)
            && !row.row_flags.contains(RowFlags::HAS_WIDE_OR_ICON)
        {
            let mut text = String::with_capacity(end);
            for cell in &row.cells[..end] {
                let ch = if cell.ch == '\0' { ' ' } else { cell.ch };
                text.push(ch);
            }
            return Self {
                text,
                col_map: None,
            };
        }

        let mut text = String::with_capacity(end);
        let mut map = Vec::with_capacity(end);
        for (col, cell) in row.cells[..end].iter().enumerate() {
            if cell
                .flags
                .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let span = if cell.flags.contains(CellFlags::WIDE_CHAR) {
                2
            } else {
                1
            };
            let col_end = (col + span).min(row.cells.len());
            let ch = if cell.ch == '\0' { ' ' } else { cell.ch };
            let byte_off = text.len();
            map.push((byte_off, col, col_end));
            text.push(ch);

            if cell.flags.contains(CellFlags::HAS_ZEROWIDTH)
                && let Some(extra) = row.extra(cell.extra_idx)
                && let Some(zw) = extra.zerowidth.as_deref()
            {
                for zc in zw.chars() {
                    let z_off = text.len();
                    map.push((z_off, col, col_end));
                    text.push(zc);
                }
            }
        }

        Self {
            text,
            col_map: Some(map),
        }
    }

    /// Converts a UTF-8 byte span `[byte_start, byte_end)` into a half-open cell column span.
    pub(crate) fn byte_span_to_cols(&self, byte_start: usize, byte_end: usize) -> (usize, usize) {
        let Some(map) = &self.col_map else {
            return (byte_start, byte_end);
        };
        if map.is_empty() {
            return (0, 0);
        }
        let s_pos = map.partition_point(|&(b, _, _)| b < byte_start);
        let start_col = if s_pos < map.len() && map[s_pos].0 == byte_start {
            map[s_pos].1
        } else {
            map[s_pos.saturating_sub(1)].1
        };

        let e_pos = map.partition_point(|&(b, _, _)| b < byte_end);
        let end_col = if e_pos > 0 {
            map[e_pos - 1].2
        } else {
            start_col + 1
        };
        (start_col, end_col.max(start_col))
    }
}

fn url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?i)\b(?:https?://[^\s<>"{}|\\^`\x00-\x1f]+|file://[^\s<>"{}|\\^`\x00-\x1f]+|mailto:[A-Za-z0-9.!#$%&'*+/=?^_`{|}~-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+)"#,
        )
        .expect("valid url regex")
    })
}

fn file_path_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        // Matches:
        // 1. Windows drive paths: C:\foo\bar.rs:42:10 or E:/GitHub/Pawsh/Cargo.toml:12
        // 2. Home/relative dot paths: ~/foo/bar, ./src/main.rs:10:5, ../Cargo.toml
        // 3. POSIX absolute paths: /usr/local/src/app.rs:42:10 (at least one segment)
        // 4. Bare relative paths with separator: crates/pawsh-term/src/lib.rs:42:10 or src\main.rs(12,4)
        Regex::new(
            r#"(?:[A-Za-z]:[\\/][^\s'"`<>|*?()\[\]{},;]+|~[/\\][^\s'"`<>|*?()\[\]{},;]+|\.{1,2}[/\\][^\s'"`<>|*?()\[\]{},;]+|/(?:[A-Za-z0-9._+@~-]+/)*[A-Za-z0-9._+@~-]+(?::\d+(?::\d+)?)?|[A-Za-z0-9._-]+(?:[/\\][A-Za-z0-9._@+-]+)+(?:\(\d+(?:,\d+)?\)|:\d+(?::\d+)?)?)"#,
        )
        .expect("valid file path regex")
    })
}

/// Trims unbalanced trailing punctuation (`.`, `,`, `;`, `:`, `!`, `?`, `'`, `"`, `)`, `]`, `}`)
/// from a matched URL while keeping balanced delimiters like `Rust_(programming_language)`.
pub(crate) fn trim_balanced_url(raw: &str) -> &str {
    let mut s = raw;
    while let Some(last) = s.chars().last() {
        let should_trim = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' => true,
            ')' => count_char(s, ')') > count_char(s, '('),
            ']' => count_char(s, ']') > count_char(s, '['),
            '}' => count_char(s, '}') > count_char(s, '{'),
            _ => false,
        };
        if should_trim {
            s = &s[..s.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    s
}

#[inline]
fn count_char(s: &str, needle: char) -> usize {
    s.bytes().filter(|&b| b == needle as u8).count()
}

/// Parses a file-path token with optional `:line`, `:line:col`, `:line:col:`, or `(line,col)`
/// location suffix into `(clean_path, line, col)`.
pub fn parse_file_path_target(raw: &str) -> Option<(String, Option<u32>, Option<u32>)> {
    let mut trimmed = raw.trim_end_matches(['.', ',', ';', '!', '?', '\'', '"', ']']);
    // Strip single trailing diagnostic colon (e.g. `src/main.rs:42:10:` from rustc/gcc).
    if let Some(without_colon) = trimmed.strip_suffix(':') {
        trimmed = without_colon;
    }
    if trimmed.is_empty() {
        return None;
    }

    // Check MSVC / TypeScript `(line,col)` or `(line)` suffix first.
    if let Some(open) = trimmed.rfind('(')
        && trimmed.ends_with(')')
        && open > 0
    {
        let inside = &trimmed[open + 1..trimmed.len() - 1];
        let mut parts = inside.split(',');
        if let Some(line_str) = parts.next()
            && let Ok(line) = line_str.trim().parse::<u32>()
            && line > 0
        {
            let col = match parts.next() {
                Some(col_str) => match col_str.trim().parse::<u32>() {
                    Ok(c) if c > 0 && parts.next().is_none() => Some(c),
                    _ => return None,
                },
                None => None,
            };
            let path = &trimmed[..open];
            if is_plausible_file_path(path, true) {
                return Some((path.to_string(), Some(line), col));
            }
        }
    }

    // Check `:line:col` or `:line` suffix (preserving Windows drive colon at index 1!).
    let min_colon_idx = if trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
        2
    } else {
        0
    };

    let mut path_part = trimmed;
    let mut line: Option<u32> = None;
    let mut col: Option<u32> = None;

    if let Some(last_colon) = path_part.rfind(':')
        && last_colon > min_colon_idx
        && let Ok(num1) = path_part[last_colon + 1..].parse::<u32>()
        && num1 > 0
    {
        let before_last = &path_part[..last_colon];
        if let Some(prev_colon) = before_last.rfind(':')
            && prev_colon > min_colon_idx
            && let Ok(num0) = before_last[prev_colon + 1..].parse::<u32>()
            && num0 > 0
        {
            path_part = &before_last[..prev_colon];
            line = Some(num0);
            col = Some(num1);
        } else {
            path_part = before_last;
            line = Some(num1);
        }
    }

    if !is_plausible_file_path(path_part, line.is_some()) {
        return None;
    }

    Some((path_part.to_string(), line, col))
}

fn is_plausible_file_path(path: &str, has_line_suffix: bool) -> bool {
    if path.len() < 2 {
        return false;
    }
    // Reject URLs accidentally matched as relative paths.
    if path.contains("://") {
        return false;
    }
    let bytes = path.as_bytes();
    let is_windows_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    let is_home_or_dot = path.starts_with("~/")
        || path.starts_with("~\\")
        || path.starts_with("./")
        || path.starts_with("../")
        || path.starts_with(".\\")
        || path.starts_with("..\\");
    let is_posix_abs = path.starts_with('/');

    // Reject purely numeric date/ratio tokens like `2026/12/21` or `10/20`.
    if !is_windows_drive
        && !is_home_or_dot
        && !is_posix_abs
        && path
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'/' || b == b'-' || b == b'.')
    {
        return false;
    }

    if is_windows_drive || is_home_or_dot || has_line_suffix {
        return true;
    }

    let last_seg = path.rsplit(['/', '\\']).next().unwrap_or("");
    if last_seg.is_empty() {
        return false;
    }

    if is_posix_abs {
        // Require at least two path components (e.g. `/etc/hosts` or `/tmp/foo.log`)
        // or a filename with an extension at root to avoid false hits on CLI flags/slashes.
        let slash_count = path.bytes().filter(|&b| b == b'/').count();
        return slash_count >= 2 || last_seg.contains('.');
    }

    // Bare relative path (`dir/file.ext` or `crates/pawsh-core/Cargo.toml`):
    // require either a plausible file extension or >= 2 separators.
    let sep_count = path.bytes().filter(|&b| b == b'/' || b == b'\\').count();
    let has_ext = last_seg.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && !ext.is_empty()
            && ext.len() <= 12
            && ext
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    });
    has_ext || sep_count >= 2
}

#[inline]
fn overlaps_any(existing: &[DetectedLink], start_col: usize, end_col: usize) -> bool {
    existing
        .iter()
        .any(|link| start_col < link.end_col && end_col > link.start_col)
}

/// Scans a single [`TerminalRow`] for explicit OSC 8 hyperlinks, bare URLs, and local file paths.
///
/// Priority order for overlapping spans: `OSC 8 > URL > FilePath`.
pub fn scan_row_links(row: &TerminalRow, row_idx: usize) -> Vec<DetectedLink> {
    let mut results = Vec::new();

    // 1. Explicit OSC 8 hyperlinks (fast path skipped completely unless `RowFlags::HAS_HYPERLINKS`).
    if row.row_flags.contains(RowFlags::HAS_HYPERLINKS) {
        let len = row.cells.len();
        let mut col = 0usize;
        while col < len {
            if let Some(spec) = row.hyperlink_at(col) {
                let start = col;
                let mut text = String::new();
                while col < len && row.hyperlink_at(col) == Some(spec) {
                    let cell = &row.cells[col];
                    if !cell.flags.intersects(
                        CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER,
                    ) {
                        text.push(cell.ch);
                        if cell.flags.contains(CellFlags::HAS_ZEROWIDTH)
                            && let Some(extra) = row.extra(cell.extra_idx)
                            && let Some(zw) = extra.zerowidth.as_deref()
                        {
                            text.push_str(zw);
                        }
                    }
                    col += 1;
                }
                results.push(DetectedLink {
                    row: row_idx,
                    start_col: start,
                    end_col: col,
                    matched_text: text,
                    target: LinkTarget::Osc8 {
                        id: spec.id.clone(),
                        uri: Arc::clone(&spec.uri),
                    },
                });
            } else {
                col += 1;
            }
        }
    }

    if row.last_visible_col.is_none() {
        return results;
    }

    let text_map = RowTextMap::from_row(row);
    if text_map.text.is_empty() {
        return results;
    }

    // 2. Implicit bare URLs (`http://`, `https://`, `file://`, `mailto:`).
    let bytes = text_map.text.as_bytes();
    let has_colon = memchr::memchr(b':', bytes).is_some();
    if has_colon {
        for m in url_regex().find_iter(&text_map.text) {
            let trimmed = trim_balanced_url(m.as_str());
            if trimmed.is_empty() {
                continue;
            }
            let byte_start = m.start();
            let byte_end = byte_start + trimmed.len();
            let (start_col, end_col) = text_map.byte_span_to_cols(byte_start, byte_end);
            if start_col < end_col && !overlaps_any(&results, start_col, end_col) {
                results.push(DetectedLink {
                    row: row_idx,
                    start_col,
                    end_col,
                    matched_text: trimmed.to_string(),
                    target: LinkTarget::Url(trimmed.to_string()),
                });
            }
        }
    }

    // 3. Implicit local file paths with optional `:line[:col]` or `(line,col)`.
    let has_path_sep = memchr::memchr2(b'/', b'\\', bytes).is_some();
    if has_path_sep {
        for m in file_path_regex().find_iter(&text_map.text) {
            let raw = m.as_str();
            let byte_start = m.start();
            // Reject paths glued directly onto alphanumeric/word characters (e.g. inside identifiers).
            if byte_start > 0 {
                let prev = text_map.text[..byte_start].chars().last().unwrap_or(' ');
                if prev.is_alphanumeric() || prev == '_' || prev == ':' {
                    continue;
                }
            }
            // Trim trailing punctuation before parsing so matched_text matches parsed extent.
            let clean_token = raw
                .trim_end_matches(['.', ',', ';', '!', '?', '\'', '"', ']'])
                .trim_end_matches(':');
            let Some((path, line, col)) = parse_file_path_target(clean_token) else {
                continue;
            };
            let byte_end = byte_start + clean_token.len();
            let (start_col, end_col) = text_map.byte_span_to_cols(byte_start, byte_end);
            if start_col < end_col && !overlaps_any(&results, start_col, end_col) {
                results.push(DetectedLink {
                    row: row_idx,
                    start_col,
                    end_col,
                    matched_text: clean_token.to_string(),
                    target: LinkTarget::FilePath { path, line, col },
                });
            }
        }
    }

    results.sort_by_key(|link| link.start_col);
    results
}

/// Scans all visible rows of `snapshot` for explicit OSC 8 hyperlinks, bare URLs, and file paths.
pub fn scan_viewport_links(snapshot: &TerminalSnapshot) -> Vec<DetectedLink> {
    let mut out = Vec::new();
    for (row_idx, row) in snapshot.rows.iter().enumerate() {
        out.extend(scan_row_links(row, row_idx));
    }
    out
}

/// Resolves the clickable [`DetectedLink`] covering viewport cell `(col, row)`, if any.
pub fn link_at_cell(snapshot: &TerminalSnapshot, col: usize, row: usize) -> Option<DetectedLink> {
    let term_row = snapshot.row(row)?;
    // Fast O(link_len) check for explicit OSC 8 links without regex scanning.
    if let Some((start_col, end_col, spec)) = term_row.hyperlink_span_at(col) {
        let mut text = String::new();
        for c in start_col..end_col {
            if let Some(cell) = term_row.cell(c)
                && !cell
                    .flags
                    .intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER)
            {
                text.push(cell.ch);
            }
        }
        return Some(DetectedLink {
            row,
            start_col,
            end_col,
            matched_text: text,
            target: LinkTarget::Osc8 {
                id: spec.id.clone(),
                uri: Arc::clone(&spec.uri),
            },
        });
    }
    scan_row_links(term_row, row)
        .into_iter()
        .find(|link| link.contains_col(col))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::TerminalEngine;
    use pawsh_core::TerminalSize;

    #[test]
    fn scans_bare_urls_with_balanced_punctuation_and_schemes() {
        let mut engine = TerminalEngine::new(TerminalSize::new(120, 6), 100);
        engine.process_bytes(
            b"See (https://en.wikipedia.org/wiki/Rust_(programming_language)).\r\nEmail dev@example.com or mailto:ops@pawsh.dev; open file:///tmp/report.html!\r\n",
        );
        let snap = engine.snapshot();
        let links = scan_viewport_links(&snap);

        assert_eq!(links.len(), 3, "links: {links:?}");
        assert_eq!(
            links[0].target,
            LinkTarget::Url(
                "https://en.wikipedia.org/wiki/Rust_(programming_language)".to_string()
            )
        );
        assert_eq!(links[0].row, 0);
        assert_eq!(links[0].start_col, 5);

        assert_eq!(
            links[1].target,
            LinkTarget::Url("mailto:ops@pawsh.dev".to_string())
        );
        assert_eq!(
            links[2].target,
            LinkTarget::Url("file:///tmp/report.html".to_string())
        );
    }

    #[test]
    fn scans_posix_and_windows_file_paths_with_line_and_col() {
        let mut engine = TerminalEngine::new(TerminalSize::new(120, 6), 100);
        engine.process_bytes(
            b"error at crates/pawsh-term/src/lib.rs:42:10: boom\r\nC:\\Users\\dev\\src\\main.rs:99:3 and /var/log/syslog:12 and ~/notes.md\r\nignore date 2026/12/21 and ratio 3/4\r\n",
        );
        let snap = engine.snapshot();
        let links = scan_viewport_links(&snap);

        assert_eq!(links.len(), 4, "links: {links:?}");
        assert_eq!(
            links[0].target,
            LinkTarget::FilePath {
                path: "crates/pawsh-term/src/lib.rs".to_string(),
                line: Some(42),
                col: Some(10),
            }
        );
        assert_eq!(
            links[1].target,
            LinkTarget::FilePath {
                path: r"C:\Users\dev\src\main.rs".to_string(),
                line: Some(99),
                col: Some(3),
            }
        );
        assert_eq!(
            links[2].target,
            LinkTarget::FilePath {
                path: "/var/log/syslog".to_string(),
                line: Some(12),
                col: None,
            }
        );
        assert_eq!(
            links[3].target,
            LinkTarget::FilePath {
                path: "~/notes.md".to_string(),
                line: None,
                col: None,
            }
        );

        let hit = link_at_cell(&snap, 12, 0).expect("expected file path hit");
        assert_eq!(hit.target, links[0].target);
    }

    #[test]
    fn parses_msvc_parenthesized_line_and_col() {
        assert_eq!(
            parse_file_path_target("src/app/main.ts(42,10)"),
            Some(("src/app/main.ts".to_string(), Some(42), Some(10)))
        );
        assert_eq!(
            parse_file_path_target("src/app/main.ts(42)"),
            Some(("src/app/main.ts".to_string(), Some(42), None))
        );
    }
}
