//! Native Markdown-based runbook parser and lossless round-trip exporter.
//!
//! Format specification:
//! ```markdown
//! ---
//! name: Deploy Service Rollout
//! description: Safe step-by-step checklist
//! tags: [deploy, k8s]
//! author: Platform Team
//! ---
//!
//! ## Step 1: Check cluster status
//!
//! Verify pods are healthy before starting.
//!
//! ```bash
//! kubectl get pods -n {{namespace|Namespace|default}}
//! ```
//! ```

use crate::model::{
    MAX_RUNBOOK_FILE_BYTES, MAX_RUNBOOK_STEPS, Runbook, RunbookParam, RunbookSourceFormat,
    RunbookStep,
};
use pawsh_core::unix_epoch_ms;
use thiserror::Error;
use uuid::Uuid;

/// Errors returned while parsing a native Markdown runbook document.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum MarkdownRunbookError {
    #[error("runbook file exceeds the maximum allowed size of {max_bytes} bytes")]
    FileTooLarge { max_bytes: usize },
    #[error("runbook file is not valid UTF-8: {0}")]
    InvalidUtf8(String),
    #[error("unterminated YAML frontmatter block (missing closing `---`)")]
    UnterminatedFrontmatter,
    #[error("unterminated fenced code block starting at line {line}")]
    UnterminatedCodeFence { line: usize },
    #[error("runbook exceeds the maximum allowed limit of {max_steps} steps")]
    TooManySteps { max_steps: usize },
    #[error("runbook contains no executable fenced code blocks")]
    NoStepsFound,
}

#[derive(Default)]
struct Frontmatter {
    name: Option<String>,
    description: Option<String>,
    tags: Vec<String>,
    author: Option<String>,
    params: Vec<RunbookParam>,
}

/// Parses raw UTF-8 bytes into a [`Runbook`], enforcing [`MAX_RUNBOOK_FILE_BYTES`].
pub fn parse_runbook_markdown_bytes(
    bytes: &[u8],
    fallback_name: Option<&str>,
) -> Result<Runbook, MarkdownRunbookError> {
    if bytes.len() > MAX_RUNBOOK_FILE_BYTES {
        return Err(MarkdownRunbookError::FileTooLarge {
            max_bytes: MAX_RUNBOOK_FILE_BYTES,
        });
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|err| MarkdownRunbookError::InvalidUtf8(err.to_string()))?;
    parse_runbook_markdown(text, fallback_name)
}

/// Parses a Markdown runbook string (with optional YAML frontmatter, ordered headings, prose
/// notes, and fenced code blocks) into a [`Runbook`].
pub fn parse_runbook_markdown(
    input: &str,
    fallback_name: Option<&str>,
) -> Result<Runbook, MarkdownRunbookError> {
    if input.len() > MAX_RUNBOOK_FILE_BYTES {
        return Err(MarkdownRunbookError::FileTooLarge {
            max_bytes: MAX_RUNBOOK_FILE_BYTES,
        });
    }

    let normalized = input.replace("\r\n", "\n");
    let trimmed_bom = normalized.strip_prefix('\u{feff}').unwrap_or(&normalized);
    let lines: Vec<&str> = trimmed_bom.lines().collect();

    let (frontmatter, body_start_idx) = parse_frontmatter(&lines)?;

    let mut h1_title: Option<String> = None;
    let mut preamble_notes: Vec<String> = Vec::new();
    let mut current_heading: Option<String> = None;
    let mut heading_block_count: usize = 0;
    let mut current_notes: Vec<String> = Vec::new();
    let mut steps: Vec<RunbookStep> = Vec::new();

    let mut idx = body_start_idx;
    while idx < lines.len() {
        let line = lines[idx];
        let trimmed = line.trim();

        // Detect opening code fence (3+ backticks or 3+ tildes)
        if let Some((fence_char, fence_len, info_lang)) = parse_fence_open(trimmed) {
            let start_line_no = idx + 1;
            idx += 1;
            let mut cmd_lines: Vec<&str> = Vec::new();
            let mut closed = false;
            while idx < lines.len() {
                if is_fence_close(lines[idx].trim(), fence_char, fence_len) {
                    closed = true;
                    idx += 1;
                    break;
                }
                cmd_lines.push(lines[idx]);
                idx += 1;
            }
            if !closed {
                return Err(MarkdownRunbookError::UnterminatedCodeFence {
                    line: start_line_no,
                });
            }

            let command = cmd_lines.join("\n").trim().to_string();
            if command.is_empty() {
                continue;
            }
            if steps.len() >= MAX_RUNBOOK_STEPS {
                return Err(MarkdownRunbookError::TooManySteps {
                    max_steps: MAX_RUNBOOK_STEPS,
                });
            }

            heading_block_count += 1;
            let base_title = current_heading
                .as_deref()
                .filter(|t| !t.is_empty())
                .map_or_else(
                    || format!("Step {}", steps.len() + 1),
                    |h| {
                        if heading_block_count == 1 {
                            h.to_string()
                        } else {
                            format!("{h} ({heading_block_count})")
                        }
                    },
                );
            let notes = join_trimmed_notes(&current_notes);
            current_notes.clear();
            let language = normalize_fence_language(info_lang);
            steps.push(RunbookStep::new(base_title, notes, language, command));
            continue;
        }

        // Heading detection (`#`, `##`, `###`)
        if let Some(title) = strip_heading_level(trimmed, 1) {
            if h1_title.is_none() && steps.is_empty() && current_heading.is_none() {
                h1_title = Some(title.to_string());
            } else {
                current_heading = Some(title.to_string());
                heading_block_count = 0;
                current_notes.clear();
            }
            idx += 1;
            continue;
        }
        if let Some(title) =
            strip_heading_level(trimmed, 2).or_else(|| strip_heading_level(trimmed, 3))
        {
            current_heading = Some(title.to_string());
            heading_block_count = 0;
            current_notes.clear();
            idx += 1;
            continue;
        }

        // Accumulate prose notes either into runbook preamble or the current step section.
        if current_heading.is_none() && steps.is_empty() {
            preamble_notes.push(line.to_string());
        } else {
            current_notes.push(line.to_string());
        }
        idx += 1;
    }

    if steps.is_empty() {
        return Err(MarkdownRunbookError::NoStepsFound);
    }

    let name = frontmatter
        .name
        .or(h1_title)
        .or_else(|| {
            fallback_name
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
        })
        .unwrap_or_else(|| "Untitled Runbook".to_string());

    let description = frontmatter
        .description
        .unwrap_or_else(|| join_trimmed_notes(&preamble_notes));

    Ok(Runbook {
        id: Uuid::new_v4().simple().to_string(),
        name,
        description,
        tags: frontmatter.tags,
        author: frontmatter.author,
        source_format: RunbookSourceFormat::NativeMarkdown,
        params: frontmatter.params,
        steps,
        updated_at_ms: unix_epoch_ms(),
    })
}

/// Exports `runbook` to a deterministic native Markdown document that round-trips cleanly
/// through [`parse_runbook_markdown`].
#[must_use]
pub fn export_runbook_markdown(runbook: &Runbook) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str("name: ");
    out.push_str(&format_yaml_scalar(&runbook.name));
    out.push('\n');
    if !runbook.description.trim().is_empty() {
        out.push_str("description: ");
        out.push_str(&format_yaml_scalar(&runbook.description));
        out.push('\n');
    }
    if !runbook.tags.is_empty() {
        out.push_str("tags: [");
        for (i, tag) in runbook.tags.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(&format_yaml_scalar(tag));
        }
        out.push_str("]\n");
    }
    if let Some(ref author) = runbook.author
        && !author.trim().is_empty()
    {
        out.push_str("author: ");
        out.push_str(&format_yaml_scalar(author));
        out.push('\n');
    }
    if !runbook.params.is_empty() {
        out.push_str("params:\n");
        for param in &runbook.params {
            if param.name.trim().is_empty() {
                continue;
            }
            out.push_str("  - name: ");
            out.push_str(&format_yaml_scalar(param.name.trim()));
            out.push('\n');
            if let Some(ref prompt) = param.prompt
                && !prompt.trim().is_empty()
            {
                out.push_str("    prompt: ");
                out.push_str(&format_yaml_scalar(prompt.trim()));
                out.push('\n');
            }
            if let Some(ref def) = param.default_value
                && !def.is_empty()
            {
                out.push_str("    default: ");
                out.push_str(&format_yaml_scalar(def));
                out.push('\n');
            }
            if !param.choices.is_empty() {
                out.push_str("    choices: [");
                for (i, choice) in param.choices.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&format_yaml_scalar(choice));
                }
                out.push_str("]\n");
            }
        }
    }
    out.push_str("---\n");

    for step in &runbook.steps {
        out.push('\n');
        out.push_str("## ");
        out.push_str(step.title.trim());
        out.push('\n');
        if !step.notes.trim().is_empty() {
            out.push('\n');
            out.push_str(step.notes.trim());
            out.push('\n');
        }
        out.push('\n');
        let fence = choose_safe_fence(&step.command);
        let lang = if step.language.trim().is_empty() {
            "bash"
        } else {
            step.language.trim()
        };
        out.push_str(&fence);
        out.push_str(lang);
        out.push('\n');
        out.push_str(step.command.trim_end_matches('\n'));
        out.push('\n');
        out.push_str(&fence);
        out.push('\n');
    }

    out
}

fn parse_frontmatter(lines: &[&str]) -> Result<(Frontmatter, usize), MarkdownRunbookError> {
    let mut start = 0usize;
    while start < lines.len() && lines[start].trim().is_empty() {
        start += 1;
    }
    if start >= lines.len() || lines[start].trim() != "---" {
        return Ok((Frontmatter::default(), 0));
    }

    let mut end = None;
    for (idx, line) in lines.iter().enumerate().skip(start + 1) {
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            end = Some(idx);
            break;
        }
    }
    let Some(close_idx) = end else {
        return Err(MarkdownRunbookError::UnterminatedFrontmatter);
    };

    let mut fm = Frontmatter::default();
    let mut in_tags_list = false;
    let mut in_params_list = false;
    let mut cur_param: Option<RunbookParam> = None;

    let flush_param = |cur: &mut Option<RunbookParam>, out: &mut Vec<RunbookParam>| {
        if let Some(param) = cur.take()
            && !param.name.trim().is_empty()
        {
            out.push(param);
        }
    };

    for raw in &lines[start + 1..close_idx] {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw
            .bytes()
            .take_while(|b| *b == b' ' || *b == b'\t')
            .count();
        if in_tags_list {
            if let Some(item) = trimmed.strip_prefix('-') {
                let tag = unquote_yaml_scalar(item.trim());
                if !tag.is_empty() && !fm.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                    fm.tags.push(tag);
                }
                continue;
            }
            in_tags_list = false;
        }
        if in_params_list {
            if indent > 0 || trimmed.starts_with('-') {
                if let Some(after_dash) = trimmed.strip_prefix('-') {
                    flush_param(&mut cur_param, &mut fm.params);
                    let mut p = RunbookParam {
                        name: String::new(),
                        prompt: None,
                        default_value: None,
                        choices: Vec::new(),
                    };
                    let rest = after_dash.trim();
                    if let Some((k, v)) = rest.split_once(':') {
                        apply_frontmatter_param_field(&mut p, k, v);
                    }
                    cur_param = Some(p);
                    continue;
                }
                if let Some(ref mut p) = cur_param
                    && let Some((k, v)) = trimmed.split_once(':')
                {
                    apply_frontmatter_param_field(p, k, v);
                    continue;
                }
            }
            flush_param(&mut cur_param, &mut fm.params);
            in_params_list = false;
        }
        if let Some((raw_k, raw_v)) = trimmed.split_once(':') {
            let key = raw_k.trim().to_ascii_lowercase();
            let val = raw_v.trim();
            match key.as_str() {
                "name" | "title" => {
                    let s = unquote_yaml_scalar(val);
                    if !s.is_empty() {
                        fm.name = Some(s);
                    }
                }
                "description" | "desc" => {
                    let s = unquote_yaml_scalar(val);
                    if !s.is_empty() {
                        fm.description = Some(s);
                    }
                }
                "author" => {
                    let s = unquote_yaml_scalar(val);
                    if !s.is_empty() {
                        fm.author = Some(s);
                    }
                }
                "tags" => {
                    if val.is_empty() {
                        in_tags_list = true;
                    } else {
                        for tag in parse_inline_yaml_list(val) {
                            if !tag.is_empty()
                                && !fm.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag))
                            {
                                fm.tags.push(tag);
                            }
                        }
                    }
                }
                "params" | "arguments" if val.is_empty() => {
                    in_params_list = true;
                }
                _ => {}
            }
        }
    }
    flush_param(&mut cur_param, &mut fm.params);

    Ok((fm, close_idx + 1))
}

fn apply_frontmatter_param_field(param: &mut RunbookParam, raw_k: &str, raw_v: &str) {
    let key = raw_k.trim().to_ascii_lowercase();
    let val = raw_v.trim();
    match key.as_str() {
        "name" => {
            let s = unquote_yaml_scalar(val);
            if !s.is_empty() {
                param.name = s;
            }
        }
        "prompt" | "description" | "desc" => {
            let s = unquote_yaml_scalar(val);
            if !s.is_empty() {
                param.prompt = Some(s);
            }
        }
        "default" | "default_value" => {
            let s = unquote_yaml_scalar(val);
            if !s.is_empty() {
                param.default_value = Some(s);
            }
        }
        "choices" => {
            let parsed: Vec<String> = parse_inline_yaml_list(val)
                .into_iter()
                .filter(|c| !c.is_empty())
                .collect();
            if !parsed.is_empty() {
                param.choices = parsed;
            }
        }
        _ => {}
    }
}

fn parse_inline_yaml_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for ch in inner.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => {
                cur.push(ch);
                escaped = true;
            }
            '\'' if !in_double => {
                in_single = !in_single;
                cur.push(ch);
            }
            '"' if !in_single => {
                in_double = !in_double;
                cur.push(ch);
            }
            ',' if !in_single && !in_double => {
                let s = unquote_yaml_scalar(cur.trim());
                if !s.is_empty() {
                    items.push(s);
                }
                cur.clear();
            }
            other => cur.push(other),
        }
    }
    let tail = unquote_yaml_scalar(cur.trim());
    if !tail.is_empty() {
        items.push(tail);
    }
    items
}

pub(crate) fn unquote_yaml_scalar(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') | None => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                }
            } else {
                out.push(ch);
            }
        }
        return out;
    }
    if trimmed.len() >= 2 && trimmed.starts_with('\'') && trimmed.ends_with('\'') {
        return trimmed[1..trimmed.len() - 1].replace("''", "'");
    }
    trimmed.to_string()
}

fn format_yaml_scalar(raw: &str) -> String {
    let needs_quote = raw.is_empty()
        || raw.starts_with(' ')
        || raw.ends_with(' ')
        || raw.contains([
            ':', '#', '[', ']', '{', '}', ',', '"', '\'', '\n', '\r', '\t',
        ])
        || matches!(
            raw.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "~" | "---" | "..."
        );
    if !needs_quote {
        return raw.to_string();
    }
    let escaped = raw
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t");
    format!("\"{escaped}\"")
}

fn parse_fence_open(trimmed: &str) -> Option<(char, usize, &str)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    let info = trimmed[count..].trim();
    // CommonMark: backtick info strings may not contain backticks (prevents inline code confusion).
    if first == '`' && info.contains('`') {
        return None;
    }
    Some((first, count, info))
}

fn is_fence_close(trimmed: &str, fence_char: char, min_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == fence_char).count();
    count >= min_len && trimmed[count..].trim().is_empty()
}

fn normalize_fence_language(info: &str) -> String {
    let token = info
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if token.is_empty() {
        "bash".to_string()
    } else {
        token
    }
}

fn choose_safe_fence(command: &str) -> String {
    let mut max_run = 0usize;
    let mut cur = 0usize;
    for ch in command.chars() {
        if ch == '`' {
            cur += 1;
            max_run = max_run.max(cur);
        } else {
            cur = 0;
        }
    }
    "`".repeat(max_run.max(2) + 1)
}

fn strip_heading_level(trimmed: &str, level: usize) -> Option<&str> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if hashes != level {
        return None;
    }
    let rest = trimmed.get(hashes..)?;
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let title = rest.trim().trim_end_matches('#').trim();
    (!title.is_empty()).then_some(title)
}

fn join_trimmed_notes(lines: &[String]) -> String {
    let mut start = 0usize;
    while start < lines.len() && lines[start].trim().is_empty() {
        start += 1;
    }
    let mut end = lines.len();
    while end > start && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    if start >= end {
        return String::new();
    }
    lines[start..end].join("\n")
}
