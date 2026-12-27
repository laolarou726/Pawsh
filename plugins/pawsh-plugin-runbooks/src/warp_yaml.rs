//! Pure-Rust Warp workflow YAML importer (zero external C/YAML dependencies).
//!
//! Supports both single-document and multi-document (`---` separated) Warp workflow YAML files:
//! - `name` (required)
//! - `command` (required; inline, quoted, or YAML block scalar `|`/`|-`/`|+`/`>`/`>-`/`>+`)
//! - `description` (optional; inline, quoted, or block scalar)
//! - `tags` (inline `[a, b]` or block `- tag` sequence)
//! - `author`, `author_url`, `source_url` (optional)
//! - `shells` (optional sequence mapped to step shell language)
//! - `arguments`: list of `{ name, description, default_value }` entries converted directly into
//!   [`RunbookParam`] definitions paired with `{{arg}}` placeholders in `command`.

use crate::markdown::unquote_yaml_scalar;
use crate::model::{
    MAX_RUNBOOK_FILE_BYTES, Runbook, RunbookParam, RunbookSourceFormat, RunbookStep,
};
use pawsh_core::unix_epoch_ms;
use thiserror::Error;
use uuid::Uuid;

/// Maximum number of YAML workflow documents permitted in a single Warp YAML import file.
pub const MAX_WARP_YAML_DOCUMENTS: usize = 256;

/// Errors returned while parsing a Warp workflow YAML document.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum WarpYamlError {
    #[error("Warp workflow YAML exceeds maximum allowed size of {max_bytes} bytes")]
    FileTooLarge { max_bytes: usize },
    #[error("Warp workflow YAML is not valid UTF-8: {0}")]
    InvalidUtf8(String),
    #[error("Warp workflow YAML contains no workflow documents")]
    EmptyFile,
    #[error("Warp workflow YAML exceeds maximum allowed limit of {max_docs} workflows")]
    TooManyDocuments { max_docs: usize },
    #[error("Warp workflow YAML syntax error at line {line}: {detail}")]
    Syntax { line: usize, detail: String },
    #[error("Warp workflow document #{doc_index} is missing required field `{field}`")]
    MissingField {
        doc_index: usize,
        field: &'static str,
    },
}

#[derive(Clone, Debug, Default)]
struct WarpArgumentDraft {
    name: Option<String>,
    description: Option<String>,
    default_value: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct WarpWorkflowDraft {
    name: Option<String>,
    command: Option<String>,
    description: Option<String>,
    tags: Vec<String>,
    author: Option<String>,
    shells: Vec<String>,
    arguments: Vec<WarpArgumentDraft>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlockScalarStyle {
    Literal,
    Folded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChompingMode {
    Clip,
    Strip,
    Keep,
}

/// Parses raw UTF-8 bytes of a Warp workflow `.yaml`/`.yml` file into one or more [`Runbook`]s.
pub fn parse_warp_yaml_bytes(bytes: &[u8]) -> Result<Vec<Runbook>, WarpYamlError> {
    if bytes.len() > MAX_RUNBOOK_FILE_BYTES {
        return Err(WarpYamlError::FileTooLarge {
            max_bytes: MAX_RUNBOOK_FILE_BYTES,
        });
    }
    let text =
        std::str::from_utf8(bytes).map_err(|err| WarpYamlError::InvalidUtf8(err.to_string()))?;
    parse_warp_yaml(text)
}

/// Parses a single-document or multi-document (`---`) Warp workflow YAML string into [`Runbook`]s.
pub fn parse_warp_yaml(input: &str) -> Result<Vec<Runbook>, WarpYamlError> {
    if input.len() > MAX_RUNBOOK_FILE_BYTES {
        return Err(WarpYamlError::FileTooLarge {
            max_bytes: MAX_RUNBOOK_FILE_BYTES,
        });
    }

    let normalized = input.replace("\r\n", "\n");
    let text = normalized.strip_prefix('\u{feff}').unwrap_or(&normalized);
    let raw_lines: Vec<(usize, &str)> = text.lines().enumerate().map(|(i, l)| (i + 1, l)).collect();

    // Split into document slices at top-level `---` / `...` markers.
    let mut docs: Vec<Vec<(usize, &str)>> = Vec::new();
    let mut current: Vec<(usize, &str)> = Vec::new();
    for (line_no, line) in raw_lines {
        let trimmed = line.trim();
        let is_top_marker =
            !line.starts_with([' ', '\t']) && (trimmed == "---" || trimmed == "...");
        if is_top_marker {
            if has_meaningful_yaml(&current) {
                docs.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            continue;
        }
        current.push((line_no, line));
    }
    if has_meaningful_yaml(&current) {
        docs.push(current);
    }

    if docs.is_empty() {
        return Err(WarpYamlError::EmptyFile);
    }
    if docs.len() > MAX_WARP_YAML_DOCUMENTS {
        return Err(WarpYamlError::TooManyDocuments {
            max_docs: MAX_WARP_YAML_DOCUMENTS,
        });
    }

    let mut runbooks = Vec::with_capacity(docs.len());
    for (doc_idx, doc_lines) in docs.iter().enumerate() {
        let draft = parse_single_document(doc_lines)?;
        runbooks.push(draft_into_runbook(doc_idx + 1, draft)?);
    }
    Ok(runbooks)
}

fn has_meaningful_yaml(lines: &[(usize, &str)]) -> bool {
    lines.iter().any(|(_, line)| {
        let t = line.trim();
        !t.is_empty() && !t.starts_with('#')
    })
}

fn parse_single_document(lines: &[(usize, &str)]) -> Result<WarpWorkflowDraft, WarpYamlError> {
    let mut draft = WarpWorkflowDraft::default();
    let mut idx = 0usize;

    while idx < lines.len() {
        let (line_no, raw_line) = lines[idx];
        if raw_line.starts_with('\t') {
            return Err(WarpYamlError::Syntax {
                line: line_no,
                detail: "tabs are not valid YAML indentation".to_string(),
            });
        }
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            idx += 1;
            continue;
        }

        let indent = leading_spaces(raw_line);
        if indent > 0 {
            return Err(WarpYamlError::Syntax {
                line: line_no,
                detail: format!("unexpected indentation at top level: `{trimmed}`"),
            });
        }

        let Some((key_raw, val_raw)) = split_yaml_mapping(trimmed) else {
            return Err(WarpYamlError::Syntax {
                line: line_no,
                detail: format!("expected `key: value` mapping, found `{trimmed}`"),
            });
        };

        let key = key_raw.trim().to_ascii_lowercase();
        let val = strip_inline_yaml_comment(val_raw.trim());

        match key.as_str() {
            "name" => {
                let (s, next_idx) = parse_scalar_or_block(val, indent, lines, idx)?;
                draft.name = Some(s);
                idx = next_idx;
            }
            "command" => {
                let (s, next_idx) = parse_scalar_or_block(val, indent, lines, idx)?;
                draft.command = Some(s);
                idx = next_idx;
            }
            "description" => {
                let (s, next_idx) = parse_scalar_or_block(val, indent, lines, idx)?;
                draft.description = Some(s);
                idx = next_idx;
            }
            "author" => {
                let (s, next_idx) = parse_scalar_or_block(val, indent, lines, idx)?;
                if !s.is_empty() {
                    draft.author = Some(s);
                }
                idx = next_idx;
            }
            "tags" => {
                if val.is_empty() {
                    let (items, next_idx) = parse_block_string_sequence(lines, idx + 1, indent)?;
                    for tag in items {
                        if !tag.is_empty()
                            && !draft.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag))
                        {
                            draft.tags.push(tag);
                        }
                    }
                    idx = next_idx;
                } else {
                    for tag in parse_flow_string_list(val, line_no)? {
                        if !tag.is_empty()
                            && !draft.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag))
                        {
                            draft.tags.push(tag);
                        }
                    }
                    idx += 1;
                }
            }
            "shells" => {
                if val.is_empty() {
                    let (items, next_idx) = parse_block_string_sequence(lines, idx + 1, indent)?;
                    draft.shells = items;
                    idx = next_idx;
                } else {
                    draft.shells = parse_flow_string_list(val, line_no)?;
                    idx += 1;
                }
            }
            "arguments" => {
                if val.is_empty() {
                    let (args, next_idx) = parse_block_arguments_sequence(lines, idx + 1, indent)?;
                    draft.arguments = args;
                    idx = next_idx;
                } else {
                    if val != "[]" {
                        draft.arguments = parse_flow_arguments_list(val, line_no)?;
                    }
                    idx += 1;
                }
            }
            _ => {
                // Skip unknown optional Warp fields (`author_url`, `source_url`, etc.) including
                // any nested block scalar or indented block beneath them.
                if parse_block_scalar_header(val).is_some() {
                    let (_, next_idx) = parse_scalar_or_block(val, indent, lines, idx)?;
                    idx = next_idx;
                } else if val.is_empty() {
                    idx += 1;
                    while idx < lines.len() {
                        let (_, next_raw) = lines[idx];
                        let t = next_raw.trim();
                        if t.is_empty() || t.starts_with('#') || leading_spaces(next_raw) > indent {
                            idx += 1;
                        } else {
                            break;
                        }
                    }
                } else {
                    idx += 1;
                }
            }
        }
    }

    Ok(draft)
}

fn draft_into_runbook(
    doc_index: usize,
    draft: WarpWorkflowDraft,
) -> Result<Runbook, WarpYamlError> {
    let name = draft
        .name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or(WarpYamlError::MissingField {
            doc_index,
            field: "name",
        })?;
    let command = draft
        .command
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or(WarpYamlError::MissingField {
            doc_index,
            field: "command",
        })?;
    let description = draft.description.unwrap_or_default().trim().to_string();

    let params: Vec<RunbookParam> = draft
        .arguments
        .into_iter()
        .filter_map(|arg| {
            let arg_name = arg.name?.trim().to_string();
            if arg_name.is_empty() {
                return None;
            }
            Some(RunbookParam {
                name: arg_name,
                prompt: arg
                    .description
                    .map(|d| d.trim().to_string())
                    .filter(|d| !d.is_empty()),
                default_value: arg.default_value,
                choices: Vec::new(),
            })
        })
        .collect();

    let language = draft
        .shells
        .first()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "bash".to_string());

    let step = RunbookStep::new(name.clone(), description.clone(), language, command);

    Ok(Runbook {
        id: Uuid::new_v4().simple().to_string(),
        name,
        description,
        tags: draft.tags,
        author: draft.author,
        source_format: RunbookSourceFormat::WarpYaml,
        params,
        steps: vec![step],
        updated_at_ms: unix_epoch_ms(),
    })
}

fn parse_scalar_or_block(
    val: &str,
    parent_indent: usize,
    lines: &[(usize, &str)],
    idx: usize,
) -> Result<(String, usize), WarpYamlError> {
    if let Some((style, chomping, explicit_indent)) = parse_block_scalar_header(val) {
        let mut collected: Vec<&str> = Vec::new();
        let mut cursor = idx + 1;
        let mut block_indent: Option<usize> = explicit_indent.map(|n| parent_indent + n);

        while cursor < lines.len() {
            let (_, line) = lines[cursor];
            if line.trim().is_empty() {
                collected.push(line);
                cursor += 1;
                continue;
            }
            let ind = leading_spaces(line);
            if ind <= parent_indent {
                break;
            }
            let target_indent = if let Some(b) = block_indent {
                b
            } else {
                block_indent = Some(ind);
                ind
            };
            if ind < target_indent {
                break;
            }
            collected.push(line);
            cursor += 1;
        }

        let content_indent = block_indent.unwrap_or(parent_indent + 2);
        let stripped: Vec<&str> = collected
            .into_iter()
            .map(|l| {
                if l.trim().is_empty() {
                    ""
                } else {
                    l.get(content_indent..).unwrap_or_else(|| l.trim_start())
                }
            })
            .collect();

        let rendered = render_block_scalar(&stripped, style, chomping);
        return Ok((rendered, cursor));
    }

    if val.is_empty() {
        return Ok((String::new(), idx + 1));
    }

    // Validate balanced quotes for quoted single-line scalars.
    validate_quoted_scalar(val, lines[idx].0)?;
    Ok((unquote_yaml_scalar(val), idx + 1))
}

fn parse_block_scalar_header(val: &str) -> Option<(BlockScalarStyle, ChompingMode, Option<usize>)> {
    let trimmed = val.trim();
    let first = trimmed.chars().next()?;
    let style = match first {
        '|' => BlockScalarStyle::Literal,
        '>' => BlockScalarStyle::Folded,
        _ => return None,
    };
    let rest = trimmed[1..].trim();
    let mut chomping = ChompingMode::Clip;
    let mut explicit_indent = None;
    for ch in rest.chars() {
        match ch {
            '-' => chomping = ChompingMode::Strip,
            '+' => chomping = ChompingMode::Keep,
            '1'..='9' => {
                explicit_indent = ch.to_digit(10).map(|d| d as usize);
            }
            _ => return None,
        }
    }
    Some((style, chomping, explicit_indent))
}

fn render_block_scalar(lines: &[&str], style: BlockScalarStyle, chomping: ChompingMode) -> String {
    let mut trailing_empty = 0usize;
    while trailing_empty < lines.len() && lines[lines.len() - 1 - trailing_empty].is_empty() {
        trailing_empty += 1;
    }
    let body = &lines[..lines.len() - trailing_empty];
    if body.is_empty() {
        return String::new();
    }

    let mut out = match style {
        BlockScalarStyle::Literal => body.join("\n"),
        BlockScalarStyle::Folded => {
            let mut acc = String::new();
            for (i, &line) in body.iter().enumerate() {
                if i == 0 {
                    acc.push_str(line);
                } else if line.is_empty() {
                    acc.push('\n');
                } else if body[i - 1].is_empty() {
                    acc.push_str(line);
                } else {
                    acc.push(' ');
                    acc.push_str(line);
                }
            }
            acc
        }
    };

    match chomping {
        ChompingMode::Strip => {}
        ChompingMode::Clip => out.push('\n'),
        ChompingMode::Keep => {
            out.push('\n');
            for _ in 0..trailing_empty {
                out.push('\n');
            }
        }
    }
    out
}

fn parse_block_string_sequence(
    lines: &[(usize, &str)],
    start_idx: usize,
    parent_indent: usize,
) -> Result<(Vec<String>, usize), WarpYamlError> {
    let mut items = Vec::new();
    let mut idx = start_idx;
    while idx < lines.len() {
        let (line_no, raw) = lines[idx];
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            idx += 1;
            continue;
        }
        let ind = leading_spaces(raw);
        if ind < parent_indent || (ind == parent_indent && !trimmed.starts_with('-')) {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix('-') {
            let val = strip_inline_yaml_comment(rest.trim());
            validate_quoted_scalar(val, line_no)?;
            let item = unquote_yaml_scalar(val);
            if !item.is_empty() {
                items.push(item);
            }
            idx += 1;
        } else {
            return Err(WarpYamlError::Syntax {
                line: line_no,
                detail: format!("expected `- item` in sequence, found `{trimmed}`"),
            });
        }
    }
    Ok((items, idx))
}

fn parse_block_arguments_sequence(
    lines: &[(usize, &str)],
    start_idx: usize,
    parent_indent: usize,
) -> Result<(Vec<WarpArgumentDraft>, usize), WarpYamlError> {
    let mut args: Vec<WarpArgumentDraft> = Vec::new();
    let mut idx = start_idx;
    let mut item_indent: Option<usize> = None;

    while idx < lines.len() {
        let (line_no, raw) = lines[idx];
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            idx += 1;
            continue;
        }
        let ind = leading_spaces(raw);
        if ind < parent_indent || (ind == parent_indent && !trimmed.starts_with('-')) {
            break;
        }

        if let Some(after_dash) = trimmed.strip_prefix('-')
            && (after_dash.is_empty() || after_dash.starts_with(' '))
        {
            if item_indent.is_none() {
                item_indent = Some(ind);
            }
            let mut draft = WarpArgumentDraft::default();
            let inline = after_dash.trim();
            if inline.starts_with('{') && inline.ends_with('}') {
                draft = parse_flow_argument_object(inline, line_no)?;
                args.push(draft);
                idx += 1;
                continue;
            }
            if !inline.is_empty() {
                let Some((k, v)) = split_yaml_mapping(inline) else {
                    return Err(WarpYamlError::Syntax {
                        line: line_no,
                        detail: format!("expected argument field mapping, found `{inline}`"),
                    });
                };
                let (parsed_val, next_idx) = parse_scalar_or_block(
                    strip_inline_yaml_comment(v.trim()),
                    ind + 2,
                    lines,
                    idx,
                )?;
                assign_argument_field(&mut draft, k.trim(), parsed_val);
                args.push(draft);
                idx = next_idx;
                continue;
            }
            args.push(draft);
            idx += 1;
            continue;
        }

        let Some(current_arg) = args.last_mut() else {
            return Err(WarpYamlError::Syntax {
                line: line_no,
                detail: format!("unexpected line before first argument entry: `{trimmed}`"),
            });
        };
        let Some((k, v)) = split_yaml_mapping(trimmed) else {
            return Err(WarpYamlError::Syntax {
                line: line_no,
                detail: format!("expected `key: value` inside argument entry, found `{trimmed}`"),
            });
        };
        let (parsed_val, next_idx) =
            parse_scalar_or_block(strip_inline_yaml_comment(v.trim()), ind, lines, idx)?;
        assign_argument_field(current_arg, k.trim(), parsed_val);
        idx = next_idx;
    }

    Ok((args, idx))
}

fn assign_argument_field(draft: &mut WarpArgumentDraft, key: &str, value: String) {
    match key.to_ascii_lowercase().as_str() {
        "name" => draft.name = Some(value),
        "description" | "desc" => draft.description = Some(value),
        "default_value" | "default" => {
            if value.eq_ignore_ascii_case("null") || value == "~" {
                draft.default_value = None;
            } else {
                draft.default_value = Some(value);
            }
        }
        _ => {}
    }
}

fn parse_flow_string_list(raw: &str, line_no: usize) -> Result<Vec<String>, WarpYamlError> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') != trimmed.ends_with(']') {
        return Err(WarpYamlError::Syntax {
            line: line_no,
            detail: format!("unbalanced brackets in flow sequence: `{trimmed}`"),
        });
    }
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    let mut items = Vec::new();
    for part in split_top_level_commas(inner) {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        validate_quoted_scalar(p, line_no)?;
        items.push(unquote_yaml_scalar(p));
    }
    Ok(items)
}

fn parse_flow_arguments_list(
    raw: &str,
    line_no: usize,
) -> Result<Vec<WarpArgumentDraft>, WarpYamlError> {
    let trimmed = raw.trim();
    let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Err(WarpYamlError::Syntax {
            line: line_no,
            detail: format!("invalid inline arguments list: `{trimmed}`"),
        });
    };
    let mut out = Vec::new();
    for part in split_top_level_commas(inner) {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        out.push(parse_flow_argument_object(p, line_no)?);
    }
    Ok(out)
}

fn parse_flow_argument_object(
    raw: &str,
    line_no: usize,
) -> Result<WarpArgumentDraft, WarpYamlError> {
    let Some(inner) = raw
        .trim()
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
    else {
        return Err(WarpYamlError::Syntax {
            line: line_no,
            detail: format!("expected inline argument mapping `{{...}}`, found `{raw}`"),
        });
    };
    let mut draft = WarpArgumentDraft::default();
    for field in split_top_level_commas(inner) {
        let f = field.trim();
        if f.is_empty() {
            continue;
        }
        let Some((k, v)) = split_yaml_mapping(f) else {
            return Err(WarpYamlError::Syntax {
                line: line_no,
                detail: format!("invalid inline argument field `{f}`"),
            });
        };
        let v_trim = v.trim();
        validate_quoted_scalar(v_trim, line_no)?;
        assign_argument_field(&mut draft, k.trim(), unquote_yaml_scalar(v_trim));
    }
    Ok(draft)
}

fn split_top_level_commas(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth_brace = 0usize;
    let mut depth_bracket = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for (idx, ch) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '{' if !in_single && !in_double => depth_brace += 1,
            '}' if !in_single && !in_double => depth_brace = depth_brace.saturating_sub(1),
            '[' if !in_single && !in_double => depth_bracket += 1,
            ']' if !in_single && !in_double => depth_bracket = depth_bracket.saturating_sub(1),
            ',' if !in_single && !in_double && depth_brace == 0 && depth_bracket == 0 => {
                parts.push(&input[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&input[start..]);
    parts
}

fn split_yaml_mapping(line: &str) -> Option<(&str, &str)> {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            ':' if !in_single && !in_double => {
                let after = line.get(idx + 1..).unwrap_or("");
                if after.is_empty() || after.starts_with([' ', '\t']) {
                    return Some((&line[..idx], after));
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_inline_yaml_comment(val: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut prev_ws = true;
    for (idx, ch) in val.char_indices() {
        if escaped {
            escaped = false;
            prev_ws = false;
            continue;
        }
        match ch {
            '\\' if in_double => {
                escaped = true;
                prev_ws = false;
            }
            '\'' if !in_double => {
                in_single = !in_single;
                prev_ws = false;
            }
            '"' if !in_single => {
                in_double = !in_double;
                prev_ws = false;
            }
            '#' if !in_single && !in_double && prev_ws => {
                return val[..idx].trim_end();
            }
            c if c.is_ascii_whitespace() => prev_ws = true,
            _ => prev_ws = false,
        }
    }
    val
}

fn validate_quoted_scalar(val: &str, line_no: usize) -> Result<(), WarpYamlError> {
    let trimmed = val.trim();
    if trimmed.starts_with('"') && (trimmed.len() < 2 || !trimmed.ends_with('"')) {
        return Err(WarpYamlError::Syntax {
            line: line_no,
            detail: "unterminated double-quoted string".to_string(),
        });
    }
    if trimmed.starts_with('\'') && (trimmed.len() < 2 || !trimmed.ends_with('\'')) {
        return Err(WarpYamlError::Syntax {
            line: line_no,
            detail: "unterminated single-quoted string".to_string(),
        });
    }
    Ok(())
}

fn leading_spaces(line: &str) -> usize {
    line.bytes().take_while(|&b| b == b' ').count()
}
