//! Pure-Rust YAML serializer and parser tailored cleanly for Pawsh snippet bundles
//! (zero C / native dependencies).

use crate::io_format::{EXPORT_SCHEMA_VERSION, SnippetExportBundle, SnippetIoError};
use crate::model::{OsHint, ShellHint, SnippetEntry, normalize_folder_path};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// Serializes `bundle` to clean, canonical pure-Rust YAML (zero C/external dependencies).
pub fn export_to_yaml(bundle: &SnippetExportBundle) -> String {
    let mut out = String::with_capacity(bundle.snippets.len() * 256 + 128);
    let _ = writeln!(out, "schema_version: {}", bundle.schema_version);

    if bundle.folders.is_empty() {
        out.push_str("folders: []\n");
    } else {
        out.push_str("folders:\n");
        for folder in &bundle.folders {
            let _ = writeln!(out, "  - {}", format_yaml_scalar(folder));
        }
    }

    if bundle.snippets.is_empty() {
        out.push_str("snippets: []\n");
        return out;
    }

    out.push_str("snippets:\n");
    for s in &bundle.snippets {
        let _ = writeln!(out, "  - id: {}", format_yaml_scalar(&s.id));
        let _ = writeln!(out, "    title: {}", format_yaml_scalar(&s.title));
        write_yaml_string_field(&mut out, "    command", &s.command, 6);
        if !s.description.is_empty() {
            write_yaml_string_field(&mut out, "    description", &s.description, 6);
        }
        if let Some(folder) = &s.folder {
            let _ = writeln!(out, "    folder: {}", format_yaml_scalar(folder));
        }
        if !s.tags.is_empty() {
            out.push_str("    tags:\n");
            for tag in &s.tags {
                let _ = writeln!(out, "      - {}", format_yaml_scalar(tag));
            }
        }
        let _ = writeln!(out, "    favorite: {}", s.favorite);
        let _ = writeln!(out, "    shell_hint: {}", shell_hint_slug(s.shell_hint));
        let _ = writeln!(out, "    os_hint: {}", os_hint_slug(s.os_hint));
        let _ = writeln!(out, "    auto_execute: {}", s.auto_execute);
        if !s.param_defaults.is_empty() {
            out.push_str("    param_defaults:\n");
            for (k, v) in &s.param_defaults {
                let _ = writeln!(
                    out,
                    "      {}: {}",
                    format_yaml_key(k),
                    format_yaml_scalar(v)
                );
            }
        }
        if s.use_count > 0 {
            let _ = writeln!(out, "    use_count: {}", s.use_count);
        }
    }

    out
}

// ---------------------------------------------------------------------------
// Pure-Rust YAML serializer helpers
// ---------------------------------------------------------------------------

const fn shell_hint_slug(hint: ShellHint) -> &'static str {
    match hint {
        ShellHint::Any => "any",
        ShellHint::Posix => "posix",
        ShellHint::Bash => "bash",
        ShellHint::Zsh => "zsh",
        ShellHint::Fish => "fish",
        ShellHint::PowerShell => "power_shell",
        ShellHint::Cmd => "cmd",
    }
}

fn parse_shell_hint_slug(raw: &str) -> Result<ShellHint, SnippetIoError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "any" => Ok(ShellHint::Any),
        "posix" | "sh" => Ok(ShellHint::Posix),
        "bash" => Ok(ShellHint::Bash),
        "zsh" => Ok(ShellHint::Zsh),
        "fish" => Ok(ShellHint::Fish),
        "power_shell" | "powershell" | "pwsh" => Ok(ShellHint::PowerShell),
        "cmd" => Ok(ShellHint::Cmd),
        other => Err(SnippetIoError::MalformedYaml(format!(
            "unknown shell_hint '{other}'"
        ))),
    }
}

const fn os_hint_slug(hint: OsHint) -> &'static str {
    match hint {
        OsHint::Any => "any",
        OsHint::Linux => "linux",
        OsHint::MacOs => "mac_os",
        OsHint::Windows => "windows",
    }
}

fn parse_os_hint_slug(raw: &str) -> Result<OsHint, SnippetIoError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "any" => Ok(OsHint::Any),
        "linux" => Ok(OsHint::Linux),
        "mac_os" | "macos" | "darwin" => Ok(OsHint::MacOs),
        "windows" | "win" => Ok(OsHint::Windows),
        other => Err(SnippetIoError::MalformedYaml(format!(
            "unknown os_hint '{other}'"
        ))),
    }
}

fn write_yaml_string_field(out: &mut String, key_prefix: &str, value: &str, block_indent: usize) {
    if value.contains('\n') && !value.contains('\r') && !value.chars().any(is_yaml_control_char) {
        let chomp = if value.ends_with('\n') { "|" } else { "|-" };
        let _ = writeln!(out, "{key_prefix}: {chomp}");
        let pad = " ".repeat(block_indent);
        let stripped = value.strip_suffix('\n').unwrap_or(value);
        for line in stripped.split('\n') {
            if line.is_empty() {
                out.push('\n');
            } else {
                let _ = writeln!(out, "{pad}{line}");
            }
        }
    } else {
        let _ = writeln!(out, "{key_prefix}: {}", format_yaml_scalar(value));
    }
}

fn is_yaml_control_char(ch: char) -> bool {
    ch.is_control() && ch != '\n' && ch != '\t'
}

fn format_yaml_key(key: &str) -> String {
    if !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && !is_yaml_reserved_word(key)
    {
        key.to_string()
    } else {
        quote_yaml_double(key)
    }
}

fn format_yaml_scalar(s: &str) -> String {
    if needs_yaml_quoting(s) {
        quote_yaml_double(s)
    } else {
        s.to_string()
    }
}

fn needs_yaml_quoting(s: &str) -> bool {
    if s.is_empty() || s.trim() != s || is_yaml_reserved_word(s) {
        return true;
    }
    if s.starts_with([
        '-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@',
        '`',
    ]) {
        return true;
    }
    if s.contains(": ") || s.ends_with(':') || s.contains(" #") {
        return true;
    }
    s.chars()
        .any(|c| c.is_control() || matches!(c, '\n' | '\r' | '\t' | '{' | '}' | '[' | ']' | '"'))
}

fn is_yaml_reserved_word(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "true" | "false" | "null" | "~" | "yes" | "no" | "on" | "off"
    ) || s.parse::<i64>().is_ok()
        || s.parse::<f64>().is_ok()
}

fn quote_yaml_double(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ---------------------------------------------------------------------------
// Pure-Rust YAML parser tailored cleanly for Pawsh snippet bundles
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct YamlLine<'a> {
    line_no: usize,
    indent: usize,
    content: &'a str,
    raw: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum YamlValue {
    Null,
    Bool(bool),
    Int(u64),
    Str(String),
    Seq(Vec<YamlValue>),
    Map(BTreeMap<String, YamlValue>),
}

pub(crate) fn parse_yaml_bundle(input: &str) -> Result<SnippetExportBundle, SnippetIoError> {
    let lines = preprocess_yaml_lines(input)?;
    if lines.is_empty() {
        return Err(SnippetIoError::EmptyImport);
    }
    let mut idx = 0usize;
    let root = parse_yaml_node(&lines, &mut idx, lines[0].indent)?;
    if idx < lines.len() {
        return Err(SnippetIoError::MalformedYaml(format!(
            "unexpected trailing YAML content at line {}",
            lines[idx].line_no
        )));
    }
    yaml_value_to_bundle(root)
}

fn preprocess_yaml_lines(input: &str) -> Result<Vec<YamlLine<'_>>, SnippetIoError> {
    let mut out = Vec::new();
    for (i, raw_line) in input.lines().enumerate() {
        let line_no = i + 1;
        let raw = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let leading_tabs = raw.chars().take_while(|c| *c == '\t').count();
        if leading_tabs > 0 {
            return Err(SnippetIoError::MalformedYaml(format!(
                "tabs are not allowed for YAML indentation at line {line_no}"
            )));
        }
        let indent = raw.bytes().take_while(|&b| b == b' ').count();
        let trimmed = raw[indent..].trim_end();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if indent == 0 && (trimmed == "---" || trimmed == "...") {
            continue;
        }
        out.push(YamlLine {
            line_no,
            indent,
            content: trimmed,
            raw,
        });
    }
    Ok(out)
}

fn parse_yaml_node(
    lines: &[YamlLine<'_>],
    idx: &mut usize,
    min_indent: usize,
) -> Result<YamlValue, SnippetIoError> {
    if *idx >= lines.len() {
        return Ok(YamlValue::Null);
    }
    let first = &lines[*idx];
    if first.indent < min_indent {
        return Ok(YamlValue::Null);
    }
    if is_seq_item(first.content) {
        parse_yaml_seq(lines, idx, first.indent)
    } else if split_yaml_mapping(first.content).is_some() {
        parse_yaml_map(lines, idx, first.indent)
    } else {
        let val = parse_yaml_inline_value(first.content, first.line_no)?;
        *idx += 1;
        Ok(val)
    }
}

fn is_seq_item(content: &str) -> bool {
    content == "-" || content.starts_with("- ")
}

fn parse_yaml_seq(
    lines: &[YamlLine<'_>],
    idx: &mut usize,
    seq_indent: usize,
) -> Result<YamlValue, SnippetIoError> {
    let mut items = Vec::new();
    while *idx < lines.len() {
        let line = &lines[*idx];
        if line.indent < seq_indent {
            break;
        }
        if line.indent > seq_indent {
            return Err(SnippetIoError::MalformedYaml(format!(
                "unexpected indentation at line {}",
                line.line_no
            )));
        }
        if !is_seq_item(line.content) {
            break;
        }
        let rest = line.content.strip_prefix('-').unwrap_or("").trim_start();
        let line_no = line.line_no;
        let item_col = line.indent + 2;
        *idx += 1;

        if rest.is_empty() {
            if *idx < lines.len() && lines[*idx].indent > seq_indent {
                items.push(parse_yaml_node(lines, idx, lines[*idx].indent)?);
            } else {
                items.push(YamlValue::Null);
            }
            continue;
        }

        if let Some((raw_k, raw_v)) = split_yaml_mapping(rest) {
            let mut map = BTreeMap::new();
            let key = parse_yaml_key(raw_k, line_no)?;
            let val = parse_yaml_map_value(lines, idx, raw_v, item_col, line_no)?;
            map.insert(key, val);
            // Parse any sibling mapping keys indented >= item_col
            while *idx < lines.len() && lines[*idx].indent >= item_col {
                if lines[*idx].indent != item_col {
                    return Err(SnippetIoError::MalformedYaml(format!(
                        "misaligned mapping key at line {}",
                        lines[*idx].line_no
                    )));
                }
                let sib = &lines[*idx];
                let Some((sk, sv)) = split_yaml_mapping(sib.content) else {
                    return Err(SnippetIoError::MalformedYaml(format!(
                        "expected 'key: value' at line {}",
                        sib.line_no
                    )));
                };
                let s_line_no = sib.line_no;
                *idx += 1;
                let skey = parse_yaml_key(sk, s_line_no)?;
                let sval = parse_yaml_map_value(lines, idx, sv, item_col, s_line_no)?;
                map.insert(skey, sval);
            }
            items.push(YamlValue::Map(map));
        } else {
            items.push(parse_yaml_inline_value(rest, line_no)?);
        }
    }
    Ok(YamlValue::Seq(items))
}

fn parse_yaml_map(
    lines: &[YamlLine<'_>],
    idx: &mut usize,
    map_indent: usize,
) -> Result<YamlValue, SnippetIoError> {
    let mut map = BTreeMap::new();
    while *idx < lines.len() {
        let line = &lines[*idx];
        if line.indent < map_indent {
            break;
        }
        if line.indent > map_indent {
            return Err(SnippetIoError::MalformedYaml(format!(
                "unexpected indentation at line {}",
                line.line_no
            )));
        }
        if is_seq_item(line.content) {
            break;
        }
        let Some((raw_k, raw_v)) = split_yaml_mapping(line.content) else {
            return Err(SnippetIoError::MalformedYaml(format!(
                "expected 'key: value' at line {}",
                line.line_no
            )));
        };
        let line_no = line.line_no;
        *idx += 1;
        let key = parse_yaml_key(raw_k, line_no)?;
        let val = parse_yaml_map_value(lines, idx, raw_v, map_indent, line_no)?;
        map.insert(key, val);
    }
    Ok(YamlValue::Map(map))
}

fn parse_yaml_map_value(
    lines: &[YamlLine<'_>],
    idx: &mut usize,
    raw_v: &str,
    parent_indent: usize,
    line_no: usize,
) -> Result<YamlValue, SnippetIoError> {
    let trimmed = strip_inline_comment(raw_v).trim();
    if trimmed.is_empty() {
        if *idx < lines.len() && lines[*idx].indent > parent_indent {
            return parse_yaml_node(lines, idx, lines[*idx].indent);
        }
        // Allow YAML sequence items aligned with parent mapping key (`key:\n- a`)
        if *idx < lines.len()
            && lines[*idx].indent == parent_indent
            && is_seq_item(lines[*idx].content)
        {
            return parse_yaml_seq(lines, idx, parent_indent);
        }
        return Ok(YamlValue::Null);
    }

    if matches!(trimmed, "|" | "|-" | "|+" | ">" | ">-" | ">+") {
        let folded = trimmed.starts_with('>');
        let strip_final = trimmed.ends_with('-');
        return Ok(YamlValue::Str(collect_block_scalar(
            lines,
            idx,
            parent_indent,
            folded,
            strip_final,
        )));
    }

    parse_yaml_inline_value(trimmed, line_no)
}

fn collect_block_scalar(
    lines: &[YamlLine<'_>],
    idx: &mut usize,
    parent_indent: usize,
    folded: bool,
    strip_final: bool,
) -> String {
    let mut collected: Vec<(usize, String)> = Vec::new();
    let mut base_indent: Option<usize> = None;

    while *idx < lines.len() {
        let line = &lines[*idx];
        if line.indent <= parent_indent {
            break;
        }
        let block_indent = *base_indent.get_or_insert(line.indent);
        let slice_start = block_indent.min(line.raw.len());
        collected.push((line.line_no, line.raw[slice_start..].to_string()));
        *idx += 1;
    }

    if collected.is_empty() {
        return String::new();
    }

    let mut out = String::new();
    for (i, (line_no, text)) in collected.iter().enumerate() {
        if i > 0 {
            let prev_line_no = collected[i - 1].0;
            let blank_gap = line_no.saturating_sub(prev_line_no + 1);
            if blank_gap > 0 {
                for _ in 0..=blank_gap {
                    out.push('\n');
                }
            } else if folded {
                out.push(' ');
            } else {
                out.push('\n');
            }
        }
        out.push_str(text);
    }
    if !strip_final {
        out.push('\n');
    }
    out
}

fn split_yaml_mapping(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut bracket_depth = 0usize;

    for (i, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_double {
            match b {
                b'\\' => escaped = true,
                b'"' => in_double = false,
                _ => {}
            }
            continue;
        }
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            continue;
        }
        match b {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b'[' | b'{' => bracket_depth += 1,
            b']' | b'}' => bracket_depth = bracket_depth.saturating_sub(1),
            b':' if bracket_depth == 0 => {
                let next_ok = i + 1 == bytes.len() || bytes[i + 1].is_ascii_whitespace();
                if next_ok {
                    let key = s[..i].trim();
                    if !key.is_empty() {
                        let val = if i + 1 < bytes.len() { &s[i + 1..] } else { "" };
                        return Some((key, val));
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_inline_comment(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (i, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_double {
            match b {
                b'\\' => escaped = true,
                b'"' => in_double = false,
                _ => {}
            }
            continue;
        }
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            continue;
        }
        match b {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b'#' if i == 0 || bytes[i - 1].is_ascii_whitespace() => {
                return &s[..i];
            }
            _ => {}
        }
    }
    s
}

fn parse_yaml_key(raw: &str, line_no: usize) -> Result<String, SnippetIoError> {
    let trimmed = raw.trim();
    if trimmed.starts_with('"') || trimmed.starts_with('\'') {
        parse_yaml_quoted_string(trimmed, line_no)
    } else {
        Ok(trimmed.to_string())
    }
}

fn parse_yaml_inline_value(raw: &str, line_no: usize) -> Result<YamlValue, SnippetIoError> {
    let s = strip_inline_comment(raw).trim();
    if s.is_empty() || s.eq_ignore_ascii_case("null") || s == "~" {
        return Ok(YamlValue::Null);
    }
    if s.starts_with('"') || s.starts_with('\'') {
        return Ok(YamlValue::Str(parse_yaml_quoted_string(s, line_no)?));
    }
    if s.starts_with('[') {
        return parse_yaml_flow_seq(s, line_no);
    }
    if s.starts_with('{') {
        return parse_yaml_flow_map(s, line_no);
    }
    if s.eq_ignore_ascii_case("true") {
        return Ok(YamlValue::Bool(true));
    }
    if s.eq_ignore_ascii_case("false") {
        return Ok(YamlValue::Bool(false));
    }
    if let Ok(n) = s.parse::<u64>() {
        return Ok(YamlValue::Int(n));
    }
    Ok(YamlValue::Str(s.to_string()))
}

fn parse_yaml_quoted_string(s: &str, line_no: usize) -> Result<String, SnippetIoError> {
    if s.starts_with('"') {
        if !s.ends_with('"') || s.len() < 2 {
            return Err(SnippetIoError::MalformedYaml(format!(
                "unterminated double-quoted string at line {line_no}"
            )));
        }
        let inner = &s[1..s.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch != '\\' {
                out.push(ch);
                continue;
            }
            let Some(esc) = chars.next() else {
                return Err(SnippetIoError::MalformedYaml(format!(
                    "dangling backslash escape at line {line_no}"
                )));
            };
            match esc {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                '/' => out.push('/'),
                '0' => out.push('\0'),
                'u' => {
                    let mut hex = String::with_capacity(4);
                    for _ in 0..4 {
                        if let Some(h) = chars.next() {
                            hex.push(h);
                        }
                    }
                    let code = u32::from_str_radix(&hex, 16).map_err(|_| {
                        SnippetIoError::MalformedYaml(format!(
                            "invalid \\u escape at line {line_no}"
                        ))
                    })?;
                    let decoded = char::from_u32(code).ok_or_else(|| {
                        SnippetIoError::MalformedYaml(format!(
                            "invalid unicode scalar at line {line_no}"
                        ))
                    })?;
                    out.push(decoded);
                }
                other => out.push(other),
            }
        }
        return Ok(out);
    }

    if s.starts_with('\'') {
        if !s.ends_with('\'') || s.len() < 2 {
            return Err(SnippetIoError::MalformedYaml(format!(
                "unterminated single-quoted string at line {line_no}"
            )));
        }
        let inner = &s[1..s.len() - 1];
        return Ok(inner.replace("''", "'"));
    }

    Ok(s.to_string())
}

fn parse_yaml_flow_seq(s: &str, line_no: usize) -> Result<YamlValue, SnippetIoError> {
    if !s.ends_with(']') {
        return Err(SnippetIoError::MalformedYaml(format!(
            "unterminated flow sequence '[' at line {line_no}"
        )));
    }
    let inner = s[1..s.len() - 1].trim();
    if inner.is_empty() {
        return Ok(YamlValue::Seq(Vec::new()));
    }
    let parts = split_flow_items(inner, line_no)?;
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        out.push(parse_yaml_inline_value(part, line_no)?);
    }
    Ok(YamlValue::Seq(out))
}

fn parse_yaml_flow_map(s: &str, line_no: usize) -> Result<YamlValue, SnippetIoError> {
    if !s.ends_with('}') {
        return Err(SnippetIoError::MalformedYaml(format!(
            "unterminated flow mapping '{{' at line {line_no}"
        )));
    }
    let inner = s[1..s.len() - 1].trim();
    if inner.is_empty() {
        return Ok(YamlValue::Map(BTreeMap::new()));
    }
    let parts = split_flow_items(inner, line_no)?;
    let mut map = BTreeMap::new();
    for part in parts {
        let Some((k, v)) = split_yaml_mapping(part) else {
            return Err(SnippetIoError::MalformedYaml(format!(
                "expected 'key: value' inside flow mapping at line {line_no}"
            )));
        };
        map.insert(
            parse_yaml_key(k, line_no)?,
            parse_yaml_inline_value(v, line_no)?,
        );
    }
    Ok(YamlValue::Map(map))
}

fn split_flow_items(inner: &str, line_no: usize) -> Result<Vec<&str>, SnippetIoError> {
    let mut out = Vec::new();
    let bytes = inner.as_bytes();
    let mut start = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut depth = 0usize;

    for (i, &b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_double {
            match b {
                b'\\' => escaped = true,
                b'"' => in_double = false,
                _ => {}
            }
            continue;
        }
        if in_single {
            if b == b'\'' {
                in_single = false;
            }
            continue;
        }
        match b {
            b'"' => in_double = true,
            b'\'' => in_single = true,
            b'[' | b'{' => depth += 1,
            b']' | b'}' => {
                if depth == 0 {
                    return Err(SnippetIoError::MalformedYaml(format!(
                        "unbalanced closing delimiter at line {line_no}"
                    )));
                }
                depth -= 1;
            }
            b',' if depth == 0 => {
                let seg = inner[start..i].trim();
                if !seg.is_empty() {
                    out.push(seg);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    if in_single || in_double || depth != 0 {
        return Err(SnippetIoError::MalformedYaml(format!(
            "unterminated quote or bracket in flow collection at line {line_no}"
        )));
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    Ok(out)
}

fn yaml_value_to_bundle(root: YamlValue) -> Result<SnippetExportBundle, SnippetIoError> {
    match root {
        YamlValue::Seq(items) => {
            let mut snippets = Vec::with_capacity(items.len());
            for item in items {
                snippets.push(yaml_value_to_snippet(item)?);
            }
            Ok(SnippetExportBundle {
                schema_version: EXPORT_SCHEMA_VERSION,
                folders: Vec::new(),
                snippets,
            })
        }
        YamlValue::Map(mut map) => {
            let schema_version = match map.remove("schema_version") {
                None | Some(YamlValue::Null) => EXPORT_SCHEMA_VERSION,
                Some(YamlValue::Int(n)) => u32::try_from(n).unwrap_or(u32::MAX),
                Some(other) => {
                    return Err(SnippetIoError::MalformedYaml(format!(
                        "expected integer schema_version, got {other:?}"
                    )));
                }
            };
            let folders = match map.remove("folders") {
                None | Some(YamlValue::Null) => Vec::new(),
                Some(YamlValue::Seq(items)) => items
                    .into_iter()
                    .map(yaml_as_string)
                    .collect::<Result<Vec<_>, _>>()?,
                Some(_) => {
                    return Err(SnippetIoError::MalformedYaml(
                        "'folders' must be a YAML sequence".to_string(),
                    ));
                }
            };
            let snippets = match map.remove("snippets") {
                None | Some(YamlValue::Null) => Vec::new(),
                Some(YamlValue::Seq(items)) => items
                    .into_iter()
                    .map(yaml_value_to_snippet)
                    .collect::<Result<Vec<_>, _>>()?,
                Some(_) => {
                    return Err(SnippetIoError::MalformedYaml(
                        "'snippets' must be a YAML sequence".to_string(),
                    ));
                }
            };
            Ok(SnippetExportBundle {
                schema_version,
                folders,
                snippets,
            })
        }
        _ => Err(SnippetIoError::MalformedYaml(
            "root YAML document must be a mapping or snippet sequence".to_string(),
        )),
    }
}

fn yaml_value_to_snippet(val: YamlValue) -> Result<SnippetEntry, SnippetIoError> {
    let YamlValue::Map(map) = val else {
        return Err(SnippetIoError::MalformedYaml(
            "each snippet entry must be a YAML mapping".to_string(),
        ));
    };
    let mut entry = SnippetEntry::default();
    for (k, v) in map {
        match k.as_str() {
            "id" => {
                let s = yaml_as_string(v)?;
                if !s.trim().is_empty() {
                    entry.id = s;
                }
            }
            "title" => entry.title = yaml_as_string(v)?,
            "command" => entry.command = yaml_as_string(v)?,
            "description" => entry.description = yaml_as_string(v)?,
            "folder" => {
                if matches!(v, YamlValue::Null) {
                    entry.folder = None;
                } else {
                    entry.folder = normalize_folder_path(&yaml_as_string(v)?);
                }
            }
            "tags" => match v {
                YamlValue::Null => entry.tags.clear(),
                YamlValue::Seq(items) => {
                    entry.tags = items
                        .into_iter()
                        .map(yaml_as_string)
                        .collect::<Result<Vec<_>, _>>()?;
                }
                _ => {
                    return Err(SnippetIoError::MalformedYaml(
                        "'tags' must be a YAML sequence".to_string(),
                    ));
                }
            },
            "favorite" => entry.favorite = yaml_as_bool(v)?,
            "shell_hint" => entry.shell_hint = parse_shell_hint_slug(&yaml_as_string(v)?)?,
            "os_hint" => entry.os_hint = parse_os_hint_slug(&yaml_as_string(v)?)?,
            "auto_execute" => entry.auto_execute = yaml_as_bool(v)?,
            "param_defaults" => match v {
                YamlValue::Null => entry.param_defaults.clear(),
                YamlValue::Map(pm) => {
                    for (pk, pv) in pm {
                        entry.param_defaults.insert(pk, yaml_as_string(pv)?);
                    }
                }
                _ => {
                    return Err(SnippetIoError::MalformedYaml(
                        "'param_defaults' must be a YAML mapping".to_string(),
                    ));
                }
            },
            "use_count" => match v {
                YamlValue::Int(n) => entry.use_count = n,
                YamlValue::Null => entry.use_count = 0,
                _ => {
                    return Err(SnippetIoError::MalformedYaml(
                        "'use_count' must be a non-negative integer".to_string(),
                    ));
                }
            },
            _ => {
                // Ignore unknown forward-compatible fields cleanly
            }
        }
    }
    Ok(entry)
}

fn yaml_as_string(v: YamlValue) -> Result<String, SnippetIoError> {
    match v {
        YamlValue::Str(s) => Ok(s),
        YamlValue::Int(n) => Ok(n.to_string()),
        YamlValue::Bool(b) => Ok(b.to_string()),
        YamlValue::Null => Ok(String::new()),
        other => Err(SnippetIoError::MalformedYaml(format!(
            "expected scalar string, got {other:?}"
        ))),
    }
}

fn yaml_as_bool(v: YamlValue) -> Result<bool, SnippetIoError> {
    match v {
        YamlValue::Bool(b) => Ok(b),
        YamlValue::Str(s) if s.eq_ignore_ascii_case("true") => Ok(true),
        YamlValue::Str(s) if s.eq_ignore_ascii_case("false") => Ok(false),
        other => Err(SnippetIoError::MalformedYaml(format!(
            "expected boolean, got {other:?}"
        ))),
    }
}
