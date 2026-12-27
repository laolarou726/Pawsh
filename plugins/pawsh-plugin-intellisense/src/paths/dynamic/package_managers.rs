//! Project & package-manager target providers (Cargo, npm, Make, just).

use super::DynamicCandidate;
use super::MAX_ANCESTOR_DEPTH;
use super::MAX_FAST_SYNC_FILE_BYTES;
use super::MAX_READ_FILE_BYTES;
use super::extract_first_quoted;
use super::extract_quoted_strings;
use super::read_bounded_utf8;
use super::strip_hash_comment;
use super::truncate_preview;
use crate::types::CompletionKind;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// 3. Project Target Providers (Cargo, npm, Make, just, Docker Compose)
// ---------------------------------------------------------------------------

pub(super) fn find_ancestor_file(start: &Path, filenames: &[&str]) -> Option<PathBuf> {
    let mut cur = Some(start);
    let mut depth = 0usize;
    while let Some(dir) = cur {
        if depth >= MAX_ANCESTOR_DEPTH {
            break;
        }
        depth += 1;
        for name in filenames {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        cur = dir.parent();
    }
    None
}

#[derive(Default)]
struct ParsedCargoToml {
    package_name: Option<String>,
    workspace_members: Vec<String>,
    workspace_excludes: Vec<String>,
    bins: Vec<String>,
    examples: Vec<String>,
    features: Vec<(String, String)>,
}

fn parse_cargo_toml_lightweight(content: &str) -> ParsedCargoToml {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Other,
        Package,
        Workspace,
        Bin,
        Example,
        Features,
    }

    let mut parsed = ParsedCargoToml::default();
    let mut section = Section::Other;
    let mut collecting_array: Option<&str> = None; // "members" or "exclude"
    let mut array_buf = String::new();

    for raw_line in content.lines() {
        let line = strip_hash_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }

        if let Some(target_key) = collecting_array {
            array_buf.push(' ');
            array_buf.push_str(line);
            if line.contains(']') {
                let items = extract_quoted_strings(&array_buf);
                if target_key == "members" {
                    parsed.workspace_members.extend(items);
                } else {
                    parsed.workspace_excludes.extend(items);
                }
                collecting_array = None;
                array_buf.clear();
            }
            continue;
        }

        if line.starts_with("[[") && line.ends_with("]]") {
            let hdr = line[2..line.len() - 2].trim();
            section = match hdr {
                "bin" => Section::Bin,
                "example" => Section::Example,
                _ => Section::Other,
            };
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let hdr = line[1..line.len() - 1].trim();
            section = match hdr {
                "package" => Section::Package,
                "workspace" => Section::Workspace,
                "features" => Section::Features,
                _ => Section::Other,
            };
            continue;
        }

        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim().trim_matches(['"', '\'']);
        let val = raw_val.trim();

        match section {
            Section::Package if key == "name" => {
                if let Some(name) = extract_first_quoted(val) {
                    parsed.package_name = Some(name);
                }
            }
            Section::Bin if key == "name" => {
                if let Some(name) = extract_first_quoted(val) {
                    parsed.bins.push(name);
                }
            }
            Section::Example if key == "name" => {
                if let Some(name) = extract_first_quoted(val) {
                    parsed.examples.push(name);
                }
            }
            Section::Workspace if key == "members" || key == "exclude" => {
                if val.contains(']') {
                    let items = extract_quoted_strings(val);
                    if key == "members" {
                        parsed.workspace_members.extend(items);
                    } else {
                        parsed.workspace_excludes.extend(items);
                    }
                } else if val.starts_with('[') {
                    collecting_array = Some(if key == "members" {
                        "members"
                    } else {
                        "exclude"
                    });
                    array_buf.clear();
                    array_buf.push_str(val);
                }
            }
            Section::Features if !key.is_empty() => {
                parsed
                    .features
                    .push((key.to_string(), truncate_preview(val, 64)));
            }
            _ => {}
        }
    }

    parsed
}

fn find_workspace_cargo_toml(start: &Path) -> Option<(PathBuf, ParsedCargoToml)> {
    let mut cur = Some(start);
    let mut depth = 0usize;
    let mut nearest: Option<(PathBuf, ParsedCargoToml)> = None;
    while let Some(dir) = cur {
        if depth >= MAX_ANCESTOR_DEPTH {
            break;
        }
        depth += 1;
        let candidate = dir.join("Cargo.toml");
        if candidate.is_file()
            && let Some(text) = read_bounded_utf8(&candidate, MAX_READ_FILE_BYTES)
        {
            let parsed = parse_cargo_toml_lightweight(&text);
            if !parsed.workspace_members.is_empty() {
                return Some((candidate, parsed));
            }
            if nearest.is_none() {
                nearest = Some((candidate, parsed));
            }
        }
        cur = dir.parent();
    }
    nearest
}

fn expand_workspace_member_dirs(
    ws_root: &Path,
    members: &[String],
    excludes: &[String],
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for pat in members {
        if dirs.len() >= 128 {
            break;
        }
        if let Some(prefix) = pat.strip_suffix("/*").or_else(|| pat.strip_suffix("\\*")) {
            let parent = ws_root.join(prefix);
            if let Ok(rd) = fs::read_dir(&parent) {
                let mut children: Vec<PathBuf> = rd
                    .flatten()
                    .filter(|e| e.file_type().is_ok_and(|ft| ft.is_dir()))
                    .map(|e| e.path())
                    .collect();
                children.sort();
                for child in children {
                    let rel = child
                        .strip_prefix(ws_root)
                        .map_or_default(|p| p.to_string_lossy().replace('\\', "/"));
                    if !excludes.iter().any(|ex| ex == &rel) && child.join("Cargo.toml").is_file() {
                        dirs.push(child);
                    }
                }
            }
        } else if !excludes.iter().any(|ex| ex == pat) {
            let p = ws_root.join(pat);
            if p.join("Cargo.toml").is_file() {
                dirs.push(p);
            }
        }
    }
    dirs
}

pub fn collect_cargo_packages(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some((manifest_path, parsed)) = find_workspace_cargo_toml(cwd) else {
        return Vec::new();
    };
    let root_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if let Some(pkg) = parsed.package_name
        && seen.insert(pkg.clone())
    {
        out.push(DynamicCandidate {
            label: pkg.clone(),
            insert_text: pkg,
            kind: CompletionKind::Target,
            detail: Some("package".to_string()),
            description: "Cargo package".to_string(),
            source_tag: "Cargo.toml",
            append_space: true,
            is_primary: true,
        });
    }

    for member_dir in expand_workspace_member_dirs(
        root_dir,
        &parsed.workspace_members,
        &parsed.workspace_excludes,
    ) {
        if let Some(text) =
            read_bounded_utf8(&member_dir.join("Cargo.toml"), MAX_FAST_SYNC_FILE_BYTES)
        {
            let member = parse_cargo_toml_lightweight(&text);
            if let Some(name) = member.package_name
                && seen.insert(name.clone())
            {
                let rel = member_dir
                    .strip_prefix(root_dir)
                    .map_or_default(|p| p.to_string_lossy().replace('\\', "/"));
                out.push(DynamicCandidate {
                    label: name.clone(),
                    insert_text: name,
                    kind: CompletionKind::Target,
                    detail: Some("member".to_string()),
                    description: if rel.is_empty() {
                        "Workspace member".to_string()
                    } else {
                        format!("Workspace member ({rel})")
                    },
                    source_tag: "Cargo.toml",
                    append_space: true,
                    is_primary: false,
                });
            }
        }
    }
    out
}

pub fn collect_cargo_bins(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(manifest) = find_ancestor_file(cwd, &["Cargo.toml"]) else {
        return Vec::new();
    };
    let Some(text) = read_bounded_utf8(&manifest, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    let parsed = parse_cargo_toml_lightweight(&text);
    let crate_dir = manifest.parent().unwrap_or_else(|| Path::new("."));
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for bin in parsed.bins {
        if seen.insert(bin.clone()) {
            out.push(make_cargo_target(bin, "bin", "Cargo binary target"));
        }
    }
    if crate_dir.join("src").join("main.rs").is_file()
        && let Some(pkg) = parsed.package_name
        && seen.insert(pkg.clone())
    {
        out.push(make_cargo_target(
            pkg,
            "bin",
            "Default Cargo binary (src/main.rs)",
        ));
    }
    collect_rs_targets_in_dir(
        &crate_dir.join("src").join("bin"),
        "bin",
        &mut seen,
        &mut out,
    );
    out
}

pub fn collect_cargo_examples(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(manifest) = find_ancestor_file(cwd, &["Cargo.toml"]) else {
        return Vec::new();
    };
    let Some(text) = read_bounded_utf8(&manifest, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    let parsed = parse_cargo_toml_lightweight(&text);
    let crate_dir = manifest.parent().unwrap_or_else(|| Path::new("."));
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for ex in parsed.examples {
        if seen.insert(ex.clone()) {
            out.push(make_cargo_target(ex, "example", "Cargo example target"));
        }
    }
    collect_rs_targets_in_dir(&crate_dir.join("examples"), "example", &mut seen, &mut out);
    out
}

pub fn collect_cargo_features(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(manifest) = find_ancestor_file(cwd, &["Cargo.toml"]) else {
        return Vec::new();
    };
    let Some(text) = read_bounded_utf8(&manifest, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    let parsed = parse_cargo_toml_lightweight(&text);
    let mut seen = HashSet::new();
    parsed
        .features
        .into_iter()
        .filter(|(k, _)| seen.insert(k.clone()))
        .map(|(feat, deps)| {
            let is_default = feat == "default";
            DynamicCandidate {
                label: feat.clone(),
                insert_text: feat,
                kind: CompletionKind::Target,
                detail: Some("feature".to_string()),
                description: if deps.is_empty() {
                    "Cargo feature".to_string()
                } else {
                    format!("Feature = {deps}")
                },
                source_tag: "Cargo.toml",
                append_space: true,
                is_primary: is_default,
            }
        })
        .collect()
}

fn collect_rs_targets_in_dir(
    dir: &Path,
    kind_label: &'static str,
    seen: &mut HashSet<String>,
    out: &mut Vec<DynamicCandidate>,
) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut names = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file()
            && p.extension().is_some_and(|e| e == "rs")
            && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
        {
            names.push(stem.to_string());
        } else if p.is_dir()
            && p.join("main.rs").is_file()
            && let Some(dir_name) = p.file_name().and_then(|s| s.to_str())
        {
            names.push(dir_name.to_string());
        }
    }
    names.sort();
    for name in names {
        if seen.insert(name.clone()) {
            let desc = if kind_label == "bin" {
                "Cargo binary (src/bin)"
            } else {
                "Cargo example (examples/)"
            };
            out.push(make_cargo_target(name, kind_label, desc));
        }
    }
}

fn make_cargo_target(name: String, detail: &str, description: &str) -> DynamicCandidate {
    DynamicCandidate {
        label: name.clone(),
        insert_text: name,
        kind: CompletionKind::Target,
        detail: Some(detail.to_string()),
        description: description.to_string(),
        source_tag: "Cargo.toml",
        append_space: true,
        is_primary: false,
    }
}

// --- npm scripts (`package.json`, zero-dependency RFC-8259 parser) ---

pub fn collect_npm_scripts(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(pkg_path) = find_ancestor_file(cwd, &["package.json"]) else {
        return Vec::new();
    };
    let Some(content) = read_bounded_utf8(&pkg_path, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    parse_npm_scripts_json(&content)
}

/// Parses strictly the top-level `"scripts"` object from `package.json`.
pub fn parse_npm_scripts_json(content: &str) -> Vec<DynamicCandidate> {
    let scripts = extract_top_level_json_string_map(content, "scripts");
    scripts
        .into_iter()
        .map(|(name, cmd)| {
            let is_common = matches!(
                name.as_str(),
                "dev" | "start" | "build" | "test" | "lint" | "check"
            );
            DynamicCandidate {
                label: name.clone(),
                insert_text: name,
                kind: CompletionKind::Target,
                detail: Some("script".to_string()),
                description: truncate_preview(&cmd, 80),
                source_tag: "package.json",
                append_space: true,
                is_primary: is_common,
            }
        })
        .collect()
}

struct JsonCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonCursor<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn eat(&mut self, expected: u8) -> bool {
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse_string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            match b {
                b'"' => return Some(out),
                b'\\' => {
                    let esc = *self.bytes.get(self.pos)?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            if self.pos + 4 <= self.bytes.len() {
                                let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
                                    .ok()?;
                                self.pos += 4;
                                if let Ok(code) = u32::from_str_radix(hex, 16)
                                    && let Some(ch) = char::from_u32(code)
                                {
                                    out.push(ch);
                                }
                            }
                        }
                        other => out.push(other as char),
                    }
                }
                _ => {
                    // Decode full UTF-8 sequence starting at `self.pos - 1`.
                    let start = self.pos - 1;
                    let rest = std::str::from_utf8(&self.bytes[start..]).ok()?;
                    let ch = rest.chars().next()?;
                    self.pos = start + ch.len_utf8();
                    out.push(ch);
                }
            }
        }
        None
    }

    fn skip_value(&mut self, depth: usize) -> bool {
        if depth > 64 {
            return false;
        }
        let Some(b) = self.peek() else {
            return false;
        };
        match b {
            b'"' => self.parse_string().is_some(),
            b'{' => {
                self.pos += 1;
                if self.eat(b'}') {
                    return true;
                }
                loop {
                    if self.parse_string().is_none() || !self.eat(b':') {
                        return false;
                    }
                    if !self.skip_value(depth + 1) {
                        return false;
                    }
                    if self.eat(b',') {
                        continue;
                    }
                    return self.eat(b'}');
                }
            }
            b'[' => {
                self.pos += 1;
                if self.eat(b']') {
                    return true;
                }
                loop {
                    if !self.skip_value(depth + 1) {
                        return false;
                    }
                    if self.eat(b',') {
                        continue;
                    }
                    return self.eat(b']');
                }
            }
            b't' => self.eat_literal(b"true"),
            b'f' => self.eat_literal(b"false"),
            b'n' => self.eat_literal(b"null"),
            b'-' | b'0'..=b'9' => {
                while self.pos < self.bytes.len()
                    && matches!(
                        self.bytes[self.pos],
                        b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'
                    )
                {
                    self.pos += 1;
                }
                true
            }
            _ => false,
        }
    }

    fn eat_literal(&mut self, lit: &[u8]) -> bool {
        self.skip_ws();
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            true
        } else {
            false
        }
    }
}

fn extract_top_level_json_string_map(content: &str, target_key: &str) -> Vec<(String, String)> {
    let mut cur = JsonCursor::new(content);
    if !cur.eat(b'{') {
        return Vec::new();
    }
    if cur.eat(b'}') {
        return Vec::new();
    }
    while let Some(key) = cur.parse_string() {
        if !cur.eat(b':') {
            break;
        }
        if key == target_key {
            let mut out = Vec::new();
            if !cur.eat(b'{') {
                break;
            }
            if cur.eat(b'}') {
                return out;
            }
            while let Some(k) = cur.parse_string() {
                if !cur.eat(b':') {
                    break;
                }
                if cur.peek() == Some(b'"') {
                    if let Some(v) = cur.parse_string() {
                        out.push((k, v));
                    } else {
                        break;
                    }
                } else if !cur.skip_value(1) {
                    break;
                }
                if cur.eat(b',') {
                    continue;
                }
                let _ = cur.eat(b'}');
                break;
            }
            return out;
        } else if !cur.skip_value(1) {
            break;
        }
        if !cur.eat(b',') {
            break;
        }
    }
    Vec::new()
}

// --- Make targets ---

pub fn collect_make_targets(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(mk) = find_ancestor_file(cwd, &["GNUmakefile", "Makefile", "makefile"]) else {
        return Vec::new();
    };
    let Some(content) = read_bounded_utf8(&mk, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    parse_makefile_targets(&content)
}

pub fn parse_makefile_targets(content: &str) -> Vec<DynamicCandidate> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut pending_doc: Option<String> = None;
    let mut in_define = false;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            pending_doc = None;
            continue;
        }
        if trimmed.starts_with('#') {
            let doc = trimmed.trim_start_matches('#').trim();
            if !doc.is_empty() {
                pending_doc = Some(doc.to_string());
            }
            continue;
        }
        if raw_line.starts_with('\t') || raw_line.starts_with(' ') {
            pending_doc = None;
            continue;
        }
        if trimmed.starts_with("define ") {
            in_define = true;
            pending_doc = None;
            continue;
        }
        if trimmed == "endef" {
            in_define = false;
            pending_doc = None;
            continue;
        }
        if in_define {
            continue;
        }
        let first_word = trimmed.split_whitespace().next().unwrap_or("");
        if matches!(
            first_word,
            "ifeq"
                | "ifneq"
                | "ifdef"
                | "ifndef"
                | "else"
                | "endif"
                | "include"
                | "-include"
                | "sinclude"
                | "export"
                | "unexport"
                | "override"
                | "vpath"
        ) {
            pending_doc = None;
            continue;
        }

        let Some(colon_idx) = trimmed.find(':') else {
            pending_doc = None;
            continue;
        };
        let lhs = trimmed[..colon_idx].trim();
        let rhs = &trimmed[colon_idx + 1..];
        // Skip variable assignments (`FOO := bar`, `FOO ::= bar`, `FOO = a:b`).
        if lhs.is_empty() || lhs.contains('=') || rhs.starts_with('=') || rhs.starts_with(":=") {
            pending_doc = None;
            continue;
        }

        let inline_doc = rhs
            .split_once("##")
            .map(|(_, d)| d.trim().to_string())
            .filter(|d| !d.is_empty());
        let doc = inline_doc
            .or_else(|| pending_doc.take())
            .unwrap_or_else(|| "Makefile target".to_string());

        for target in lhs.split_whitespace() {
            if target.starts_with('.')
                || target.contains(['%', '$', '(', ')', '*', '?'])
                || !seen.insert(target.to_string())
            {
                continue;
            }
            out.push(DynamicCandidate {
                label: target.to_string(),
                insert_text: target.to_string(),
                kind: CompletionKind::Target,
                detail: Some("make".to_string()),
                description: truncate_preview(&doc, 80),
                source_tag: "Makefile",
                append_space: true,
                is_primary: matches!(target, "all" | "build" | "test" | "run" | "clean"),
            });
        }
        pending_doc = None;
    }

    out
}

// --- Just recipes ---

pub fn collect_just_recipes(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(jf) = find_ancestor_file(cwd, &["justfile", "Justfile", ".justfile"]) else {
        return Vec::new();
    };
    let Some(content) = read_bounded_utf8(&jf, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    parse_justfile_recipes(&content)
}

pub fn parse_justfile_recipes(content: &str) -> Vec<DynamicCandidate> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut doc_lines: Vec<String> = Vec::new();
    let mut is_private = false;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            doc_lines.clear();
            is_private = false;
            continue;
        }
        // Indented recipe body line.
        if raw_line.starts_with(' ') || raw_line.starts_with('\t') {
            doc_lines.clear();
            is_private = false;
            continue;
        }
        if let Some(comment) = trimmed.strip_prefix('#') {
            let clean = comment.trim();
            if !clean.is_empty() && !clean.starts_with('!') {
                doc_lines.push(clean.to_string());
            }
            continue;
        }
        // Recipe attributes like `[private]` or `[doc("Build release")]`.
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let attr = trimmed[1..trimmed.len() - 1].trim();
            if attr == "private" {
                is_private = true;
            } else if let Some(rest) = attr.strip_prefix("doc(")
                && let Some(d) = extract_first_quoted(rest)
            {
                doc_lines.clear();
                doc_lines.push(d);
            }
            continue;
        }

        // `alias b := build`
        if let Some(rest) = trimmed.strip_prefix("alias ") {
            if let Some((lhs, rhs)) = rest.split_once(":=") {
                let alias_name = lhs.trim();
                let target = rhs.trim();
                if is_valid_just_ident(alias_name)
                    && !alias_name.starts_with('_')
                    && seen.insert(alias_name.to_string())
                {
                    out.push(DynamicCandidate {
                        label: alias_name.to_string(),
                        insert_text: alias_name.to_string(),
                        kind: CompletionKind::Target,
                        detail: Some("alias".to_string()),
                        description: format!("Alias for `{target}`"),
                        source_tag: "justfile",
                        append_space: true,
                        is_primary: false,
                    });
                }
            }
            doc_lines.clear();
            is_private = false;
            continue;
        }

        // Skip keywords & variable assignments (`foo := bar`).
        let first_word = trimmed.split_whitespace().next().unwrap_or("");
        if matches!(first_word, "set" | "export" | "import" | "mod" | "unexport") {
            doc_lines.clear();
            is_private = false;
            continue;
        }

        let Some(colon_idx) = trimmed.find(':') else {
            doc_lines.clear();
            is_private = false;
            continue;
        };
        if trimmed[colon_idx..].starts_with(":=") {
            doc_lines.clear();
            is_private = false;
            continue;
        }

        let header = trimmed[..colon_idx].trim();
        let recipe_head = header.strip_prefix('@').unwrap_or(header);
        let recipe_name = recipe_head.split_whitespace().next().unwrap_or("");

        if !is_private
            && !recipe_name.starts_with('_')
            && is_valid_just_ident(recipe_name)
            && seen.insert(recipe_name.to_string())
        {
            let description = if doc_lines.is_empty() {
                "Just recipe".to_string()
            } else {
                truncate_preview(&doc_lines.join(" "), 80)
            };
            out.push(DynamicCandidate {
                label: recipe_name.to_string(),
                insert_text: recipe_name.to_string(),
                kind: CompletionKind::Target,
                detail: Some("just".to_string()),
                description,
                source_tag: "justfile",
                append_space: true,
                is_primary: out.is_empty(),
            });
        }
        doc_lines.clear();
        is_private = false;
    }

    out
}

fn is_valid_just_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}
