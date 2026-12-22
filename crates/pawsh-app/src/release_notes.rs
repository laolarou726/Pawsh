//! Build-time embedded bilingual release notes and a zero-dependency Markdown block/inline
//! parser for displaying formatted "What's New" notes inside the About preferences tab.

use pawsh_core::Locale;

include!(concat!(env!("OUT_DIR"), "/embedded_release_notes.rs"));

/// Returns the embedded release notes Markdown for the running build in `locale`,
/// falling back cleanly to English when Simplified Chinese notes are empty.
#[inline]
pub fn current_release_notes(locale: Locale) -> &'static str {
    match locale {
        Locale::ZhCn if !CURRENT_RELEASE_NOTES_ZH_CN.trim().is_empty() => {
            CURRENT_RELEASE_NOTES_ZH_CN
        }
        _ => CURRENT_RELEASE_NOTES_EN,
    }
}

/// Returns the embedded release date (`YYYY-MM-DD`) when available.
#[inline]
pub fn current_release_date() -> Option<&'static str> {
    let trimmed = CURRENT_RELEASE_DATE.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// Inline styled text fragment produced by [`parse_inline_spans`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InlineSpan {
    Text(String),
    Bold(String),
    Code(String),
}

/// Structured block element produced by [`parse_release_notes_blocks`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleaseNoteBlock {
    Heading { level: u8, title: String },
    Bullet { spans: Vec<InlineSpan> },
    Paragraph { spans: Vec<InlineSpan> },
}

/// Parses release-notes Markdown into headings, bullet items, and paragraphs while skipping
/// HTML comments, collapsible `<details>` wrappers, horizontal rules, and link reference defs.
pub fn parse_release_notes_blocks(markdown: &str) -> Vec<ReleaseNoteBlock> {
    let normalized = markdown.replace("\r\n", "\n");
    let mut blocks = Vec::new();
    let mut para_buf: Vec<&str> = Vec::new();
    let mut in_html_comment = false;

    let flush_para = |buf: &mut Vec<&str>, out: &mut Vec<ReleaseNoteBlock>| {
        if buf.is_empty() {
            return;
        }
        let joined = buf.join(" ");
        buf.clear();
        let trimmed = joined.trim();
        if !trimmed.is_empty() {
            let spans = parse_inline_spans(trimmed);
            if !spans.is_empty() {
                out.push(ReleaseNoteBlock::Paragraph { spans });
            }
        }
    };

    for raw_line in normalized.lines() {
        let trimmed = raw_line.trim();
        if in_html_comment {
            if trimmed.contains("-->") {
                in_html_comment = false;
            }
            continue;
        }
        if trimmed.starts_with("<!--") {
            if !trimmed.contains("-->") {
                in_html_comment = true;
            }
            continue;
        }
        if trimmed.is_empty() {
            flush_para(&mut para_buf, &mut blocks);
            continue;
        }
        if is_structural_noise_line(trimmed) {
            flush_para(&mut para_buf, &mut blocks);
            continue;
        }
        if let Some((level, title)) = parse_heading_line(trimmed) {
            flush_para(&mut para_buf, &mut blocks);
            let clean_title = strip_inline_markup(title);
            if !clean_title.is_empty() {
                blocks.push(ReleaseNoteBlock::Heading {
                    level,
                    title: clean_title,
                });
            }
            continue;
        }
        if let Some(item_text) = parse_bullet_line(trimmed) {
            flush_para(&mut para_buf, &mut blocks);
            let spans = parse_inline_spans(item_text);
            if !spans.is_empty() {
                blocks.push(ReleaseNoteBlock::Bullet { spans });
            }
            continue;
        }
        para_buf.push(trimmed);
    }

    flush_para(&mut para_buf, &mut blocks);
    blocks
}

fn is_structural_noise_line(trimmed: &str) -> bool {
    if trimmed == "---" || trimmed == "***" || trimmed == "___" {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("<details")
        || lower.starts_with("</details")
        || lower.starts_with("<summary")
        || lower.starts_with("</summary")
    {
        return true;
    }
    is_link_reference_def(trimmed)
}

fn is_link_reference_def(trimmed: &str) -> bool {
    let Some(after_open) = trimmed.strip_prefix('[') else {
        return false;
    };
    let Some(close_idx) = after_open.find("]: ") else {
        return false;
    };
    let url = after_open[close_idx + 3..].trim();
    !url.is_empty() && !url.contains(' ')
}

fn parse_heading_line(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=4).contains(&hashes) {
        let rest = &trimmed[hashes..];
        if let Some(title) = rest.strip_prefix(' ') {
            let level = u8::try_from(hashes).ok()?;
            return Some((level, title.trim()));
        }
    }
    None
}

fn parse_bullet_line(trimmed: &str) -> Option<&str> {
    trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("• "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn strip_inline_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for span in parse_inline_spans(input) {
        match span {
            InlineSpan::Text(s) | InlineSpan::Bold(s) | InlineSpan::Code(s) => out.push_str(&s),
        }
    }
    out
}

/// Parses inline `**bold**`, `` `code` ``, and `[label](url)` links (rendering `label`).
/// Preserves UTF-8 boundaries cleanly for English and CJK text.
pub fn parse_inline_spans(input: &str) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut plain = String::new();
    let mut rest = input;

    let flush_plain = |buf: &mut String, out: &mut Vec<InlineSpan>| {
        if !buf.is_empty() {
            out.push(InlineSpan::Text(std::mem::take(buf)));
        }
    };

    while !rest.is_empty() {
        if let Some(after_tick) = rest.strip_prefix('`')
            && let Some(end_idx) = after_tick.find('`')
        {
            let code = &after_tick[..end_idx];
            if !code.is_empty() {
                flush_plain(&mut plain, &mut spans);
                spans.push(InlineSpan::Code(code.to_string()));
                rest = &after_tick[end_idx + 1..];
                continue;
            }
        }

        if let Some(after_stars) = rest.strip_prefix("**")
            && let Some(end_idx) = after_stars.find("**")
        {
            let bold = &after_stars[..end_idx];
            if !bold.is_empty() {
                flush_plain(&mut plain, &mut spans);
                // Flatten nested inline backticks inside bold markers cleanly (e.g. **`v0.4.0`**).
                let cleaned = bold.replace('`', "");
                spans.push(InlineSpan::Bold(cleaned));
                rest = &after_stars[end_idx + 2..];
                continue;
            }
        }

        if let Some(after_open) = rest.strip_prefix('[')
            && let Some(mid_idx) = after_open.find("](")
        {
            let label = &after_open[..mid_idx];
            let after_mid = &after_open[mid_idx + 2..];
            if let Some(close_idx) = after_mid.find(')')
                && !label.is_empty()
                && !label.contains('\n')
            {
                flush_plain(&mut plain, &mut spans);
                let label_cleaned = label.replace('`', "");
                if label.starts_with('`') && label.ends_with('`') && label.len() > 2 {
                    spans.push(InlineSpan::Code(label_cleaned));
                } else {
                    spans.push(InlineSpan::Text(label_cleaned));
                }
                rest = &after_mid[close_idx + 1..];
                continue;
            }
        }

        let ch = rest.chars().next().expect("valid utf-8");
        plain.push(ch);
        rest = &rest[ch.len_utf8()..];
    }

    flush_plain(&mut plain, &mut spans);
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_release_notes_are_populated_for_both_locales() {
        assert_eq!(CURRENT_RELEASE_VERSION, env!("CARGO_PKG_VERSION"));
        let en = current_release_notes(Locale::En);
        let zh = current_release_notes(Locale::ZhCn);
        assert!(
            !en.trim().is_empty(),
            "English release notes should be embedded"
        );
        assert!(
            !zh.trim().is_empty(),
            "zh-CN release notes should be embedded"
        );
        let date = current_release_date().expect("release date should be embedded");
        assert_eq!(
            date.len(),
            10,
            "expected YYYY-MM-DD release date, got {date:?}"
        );
        assert!(
            date.as_bytes()[4] == b'-'
                && date.as_bytes()[7] == b'-'
                && date
                    .bytes()
                    .enumerate()
                    .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit()),
            "expected YYYY-MM-DD release date, got {date:?}"
        );

        let en_blocks = parse_release_notes_blocks(en);
        let zh_blocks = parse_release_notes_blocks(zh);
        assert!(
            en_blocks
                .iter()
                .any(|b| matches!(b, ReleaseNoteBlock::Heading { .. }))
        );
        assert!(
            en_blocks
                .iter()
                .any(|b| matches!(b, ReleaseNoteBlock::Bullet { .. }))
        );
        assert!(
            zh_blocks
                .iter()
                .any(|b| matches!(b, ReleaseNoteBlock::Bullet { .. }))
        );
    }

    #[test]
    fn parser_handles_headings_bullets_inline_styles_cjk_and_noise() {
        let md = "\
<!-- pawsh:notes:en:start -->
### Highlights

Expanded from 16 to **22 plugins** in Pawsh `v0.4.0`.

- **Tab Groups (`pawsh.tabs`)**: Collapsible groups & [docs](https://pawsh.larou.io).
  * 中文列表：**高亮**与 `代码` 混排。

---
<details>
<summary>hidden</summary>
</details>
[0.4.0]: https://github.com/laolarou726/Pawsh/releases/tag/v0.4.0
";
        let blocks = parse_release_notes_blocks(md);
        assert_eq!(blocks.len(), 4);
        assert_eq!(
            blocks[0],
            ReleaseNoteBlock::Heading {
                level: 3,
                title: "Highlights".to_string(),
            }
        );
        assert_eq!(
            blocks[1],
            ReleaseNoteBlock::Paragraph {
                spans: vec![
                    InlineSpan::Text("Expanded from 16 to ".to_string()),
                    InlineSpan::Bold("22 plugins".to_string()),
                    InlineSpan::Text(" in Pawsh ".to_string()),
                    InlineSpan::Code("v0.4.0".to_string()),
                    InlineSpan::Text(".".to_string()),
                ],
            }
        );
        assert_eq!(
            blocks[2],
            ReleaseNoteBlock::Bullet {
                spans: vec![
                    InlineSpan::Bold("Tab Groups (pawsh.tabs)".to_string()),
                    InlineSpan::Text(": Collapsible groups & ".to_string()),
                    InlineSpan::Text("docs".to_string()),
                    InlineSpan::Text(".".to_string()),
                ],
            }
        );
        assert_eq!(
            blocks[3],
            ReleaseNoteBlock::Bullet {
                spans: vec![
                    InlineSpan::Text("中文列表：".to_string()),
                    InlineSpan::Bold("高亮".to_string()),
                    InlineSpan::Text("与 ".to_string()),
                    InlineSpan::Code("代码".to_string()),
                    InlineSpan::Text(" 混排。".to_string()),
                ],
            }
        );
    }
}
