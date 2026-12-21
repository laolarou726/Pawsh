//! Pure-Rust Tabby `config.yaml` importer (zero external YAML crate dependencies).
//!
//! Parses Tabby's indentation-based `groups:` and `profiles:` YAML sections, resolving group IDs,
//! `jumpHost` profile references, `privateKeys`, `agentForward`, `x11`, `proxyCommand`, and
//! SOCKS5/HTTP proxy fields.

use crate::importers::{
    ImportError, ImportReport, ImportSourceFormat, ImportWarning, ImportedAuthHint, ImportedHost,
    clean_opt_str,
};
use crate::types::{ProxyConfig, ProxyKind};
use std::collections::HashMap;
use std::path::PathBuf;

/// Imports SSH profiles from a Tabby `config.yaml` string.
pub fn import_tabby_yaml(content: &str) -> Result<ImportReport, ImportError> {
    let cleaned = content.trim_start_matches('\u{feff}');
    let doc = parse_yaml_subset(cleaned).map_err(|msg| ImportError::Parse {
        format: ImportSourceFormat::TabbyYaml.display_name(),
        message: msg,
    })?;

    let mut report = ImportReport::new(ImportSourceFormat::TabbyYaml);

    // 1. Build group id -> display name lookup.
    let mut group_map: HashMap<String, String> = HashMap::new();
    if let Some(YamlNode::Seq(groups)) = doc.get_map_key("groups") {
        for g in groups {
            if let (Some(id), Some(name)) = (g.get_str("id"), g.get_str("name")) {
                group_map.insert(id.to_string(), name.to_string());
            }
        }
    }

    let Some(YamlNode::Seq(profiles)) = doc.get_map_key("profiles") else {
        return Ok(report);
    };

    // 2. Build profile id -> name/host lookup for Tabby `jumpHost` references.
    let mut profile_id_map: HashMap<String, String> = HashMap::new();
    for prof in profiles {
        if let Some(id) = prof.get_str("id") {
            let label = prof
                .get_str("name")
                .or_else(|| prof.get_map_key("options").and_then(|o| o.get_str("host")));
            if let Some(target) = label {
                profile_id_map.insert(id.to_string(), target.to_string());
            }
        }
    }

    // 3. Extract SSH profiles (`type: ssh`).
    for prof in profiles {
        let ptype = prof.get_str("type").unwrap_or_default();
        if !ptype.eq_ignore_ascii_case("ssh") {
            if !ptype.is_empty() {
                report.skipped += 1;
            }
            continue;
        }

        let Some(opts) = prof.get_map_key("options") else {
            report.skipped += 1;
            report.warnings.push(ImportWarning::new(
                prof.get_str("name").map(ToString::to_string),
                "Tabby SSH profile missing 'options' section",
            ));
            continue;
        };

        let Some(host) = clean_opt_str(opts.get_str("host")) else {
            report.skipped += 1;
            report.warnings.push(ImportWarning::new(
                prof.get_str("name").map(ToString::to_string),
                "Tabby SSH profile missing options.host",
            ));
            continue;
        };

        let name = clean_opt_str(prof.get_str("name")).unwrap_or_else(|| host.clone());
        let port = opts
            .get_str("port")
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(22);
        let username = clean_opt_str(opts.get_str("user"));
        let group =
            clean_opt_str(prof.get_str("group")).map(|g| group_map.get(&g).cloned().unwrap_or(g));

        let jump_host = clean_opt_str(opts.get_str("jumpHost"))
            .map(|j| profile_id_map.get(&j).cloned().unwrap_or(j));
        let proxy_command = clean_opt_str(opts.get_str("proxyCommand"));
        let forward_agent = opts.get_bool("agentForward").unwrap_or(false);
        let forward_x11 = opts.get_bool("x11").unwrap_or(false);
        let startup_command = clean_opt_str(opts.get_str("input"));

        let proxy = parse_tabby_proxy(opts);
        let private_keys = extract_string_list(opts.get_map_key("privateKeys"));
        let auth = match opts.get_str("auth").map(str::to_ascii_lowercase).as_deref() {
            Some("password") => ImportedAuthHint::Password,
            Some("agent") => ImportedAuthHint::Agent,
            Some("keyboardinteractive" | "keyboard-interactive") => {
                ImportedAuthHint::KeyboardInteractive
            }
            Some("publickey" | "public-key") => ImportedAuthHint::PrivateKey {
                path: private_keys.first().map(PathBuf::from),
                key_name: None,
                passphrase_protected: false,
            },
            _ if !private_keys.is_empty() => ImportedAuthHint::PrivateKey {
                path: Some(PathBuf::from(&private_keys[0])),
                key_name: None,
                passphrase_protected: false,
            },
            _ if forward_agent => ImportedAuthHint::Agent,
            _ => ImportedAuthHint::Auto,
        };

        report.hosts.push(ImportedHost {
            name,
            host,
            port,
            username,
            group,
            tags: Vec::new(),
            jump_host,
            proxy_command,
            proxy,
            auth,
            forward_agent,
            forward_x11,
            startup_command,
            notes: None,
            source_format: ImportSourceFormat::TabbyYaml,
        });
    }

    Ok(report)
}

fn parse_tabby_proxy(opts: &YamlNode) -> Option<ProxyConfig> {
    if let Some(host) = clean_opt_str(opts.get_str("socksProxyHost")) {
        let port = opts
            .get_str("socksProxyPort")
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(1080);
        return Some(ProxyConfig {
            kind: ProxyKind::Socks5,
            host,
            port,
            username: None,
            auth_required: false,
        });
    }
    if let Some(host) = clean_opt_str(opts.get_str("httpProxyHost")) {
        let port = opts
            .get_str("httpProxyPort")
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(8080);
        return Some(ProxyConfig {
            kind: ProxyKind::HttpConnect,
            host,
            port,
            username: None,
            auth_required: false,
        });
    }
    None
}

fn extract_string_list(node: Option<&YamlNode>) -> Vec<String> {
    let Some(YamlNode::Seq(items)) = node else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|n| match n {
            YamlNode::Scalar(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
            _ => None,
        })
        .collect()
}

// ============================================================================
// Focused Pure-Rust YAML Subset Parser (mappings, sequences, flow lists, quotes)
// ============================================================================

#[derive(Clone, Debug)]
enum YamlNode {
    Map(Vec<(String, YamlNode)>),
    Seq(Vec<YamlNode>),
    Scalar(String),
    Null,
}

impl YamlNode {
    fn get_map_key(&self, key: &str) -> Option<&YamlNode> {
        let Self::Map(entries) = self else {
            return None;
        };
        entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    fn get_str(&self, key: &str) -> Option<&str> {
        match self.get_map_key(key)? {
            Self::Scalar(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn get_bool(&self, key: &str) -> Option<bool> {
        match self.get_str(key)?.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" => Some(true),
            "false" | "no" | "off" => Some(false),
            _ => None,
        }
    }
}

struct YamlLine<'a> {
    indent: usize,
    text: &'a str,
}

fn parse_yaml_subset(input: &str) -> Result<YamlNode, String> {
    let lines: Vec<YamlLine<'_>> = input
        .lines()
        .filter_map(|raw| {
            let no_cr = raw.strip_suffix('\r').unwrap_or(raw);
            let stripped = strip_yaml_comment(no_cr);
            let trimmed_end = stripped.trim_end();
            if trimmed_end.trim().is_empty()
                || trimmed_end.trim() == "---"
                || trimmed_end.trim() == "..."
            {
                return None;
            }
            let indent = trimmed_end.bytes().take_while(|&b| b == b' ').count();
            Some(YamlLine {
                indent,
                text: &trimmed_end[indent..],
            })
        })
        .collect();

    if lines.is_empty() {
        return Ok(YamlNode::Map(Vec::new()));
    }
    let mut pos = 0usize;
    let base_indent = lines[0].indent;
    parse_yaml_block(&lines, &mut pos, base_indent)
}

fn parse_yaml_block(
    lines: &[YamlLine<'_>],
    pos: &mut usize,
    min_indent: usize,
) -> Result<YamlNode, String> {
    if *pos >= lines.len() || lines[*pos].indent < min_indent {
        return Ok(YamlNode::Null);
    }
    let block_indent = lines[*pos].indent;
    if is_seq_item(lines[*pos].text) {
        parse_yaml_seq(lines, pos, block_indent)
    } else {
        parse_yaml_map(lines, pos, block_indent)
    }
}

fn is_seq_item(text: &str) -> bool {
    text == "-" || text.starts_with("- ")
}

fn parse_yaml_seq(
    lines: &[YamlLine<'_>],
    pos: &mut usize,
    seq_indent: usize,
) -> Result<YamlNode, String> {
    let mut items = Vec::new();
    while *pos < lines.len() && lines[*pos].indent == seq_indent && is_seq_item(lines[*pos].text) {
        let rest = lines[*pos]
            .text
            .strip_prefix('-')
            .unwrap_or("")
            .trim_start();
        *pos += 1;

        if rest.is_empty() {
            if *pos < lines.len() && lines[*pos].indent > seq_indent {
                let next_indent = lines[*pos].indent;
                items.push(parse_yaml_block(lines, pos, next_indent)?);
            } else {
                items.push(YamlNode::Null);
            }
            continue;
        }

        // Inline map start inside a sequence item: `- id: foo` followed by indented sibling keys.
        if let Some((k, v_raw)) = split_yaml_key_val(rest) {
            let mut entries = Vec::new();
            let val = parse_yaml_value(v_raw, lines, pos, seq_indent + 1)?;
            entries.push((k, val));

            if *pos < lines.len() && lines[*pos].indent > seq_indent {
                let child_indent = lines[*pos].indent;
                if let YamlNode::Map(extra) = parse_yaml_map(lines, pos, child_indent)? {
                    entries.extend(extra);
                }
            }
            items.push(YamlNode::Map(entries));
        } else {
            items.push(parse_inline_yaml_scalar_or_flow(rest));
        }
    }
    Ok(YamlNode::Seq(items))
}

fn parse_yaml_map(
    lines: &[YamlLine<'_>],
    pos: &mut usize,
    map_indent: usize,
) -> Result<YamlNode, String> {
    let mut entries = Vec::new();
    while *pos < lines.len() && lines[*pos].indent == map_indent && !is_seq_item(lines[*pos].text) {
        let line = lines[*pos].text;
        let Some((key, val_raw)) = split_yaml_key_val(line) else {
            // Skip unrecognized continuation/scalar lines safely instead of aborting whole config.
            *pos += 1;
            continue;
        };
        *pos += 1;
        let val = parse_yaml_value(val_raw, lines, pos, map_indent)?;
        entries.push((key, val));
    }
    Ok(YamlNode::Map(entries))
}

fn parse_yaml_value(
    val_raw: &str,
    lines: &[YamlLine<'_>],
    pos: &mut usize,
    parent_indent: usize,
) -> Result<YamlNode, String> {
    let trimmed = val_raw.trim();
    if trimmed.is_empty() {
        if *pos < lines.len() {
            let next_indent = lines[*pos].indent;
            if next_indent > parent_indent
                || (next_indent == parent_indent && is_seq_item(lines[*pos].text))
            {
                return parse_yaml_block(lines, pos, next_indent);
            }
        }
        return Ok(YamlNode::Null);
    }
    if trimmed == "|" || trimmed == ">" || trimmed == "|-" || trimmed == ">-" {
        // Consume literal/folded block scalar lines indented further than parent.
        let mut collected = Vec::new();
        while *pos < lines.len() && lines[*pos].indent > parent_indent {
            collected.push(lines[*pos].text);
            *pos += 1;
        }
        let joiner = if trimmed.starts_with('|') { "\n" } else { " " };
        return Ok(YamlNode::Scalar(collected.join(joiner)));
    }
    Ok(parse_inline_yaml_scalar_or_flow(trimmed))
}

fn parse_inline_yaml_scalar_or_flow(raw: &str) -> YamlNode {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" || trimmed == "~" {
        return YamlNode::Null;
    }
    if trimmed == "[]" {
        return YamlNode::Seq(Vec::new());
    }
    if trimmed == "{}" {
        return YamlNode::Map(Vec::new());
    }
    if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let items = split_flow_items(inner)
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(|s| parse_inline_yaml_scalar_or_flow(&s))
            .collect();
        return YamlNode::Seq(items);
    }
    if let Some(inner) = trimmed.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        let mut entries = Vec::new();
        for item in split_flow_items(inner) {
            if let Some((k, v)) = split_yaml_key_val(&item) {
                entries.push((k, parse_inline_yaml_scalar_or_flow(v)));
            }
        }
        return YamlNode::Map(entries);
    }
    YamlNode::Scalar(unquote_yaml_scalar(trimmed))
}

fn split_yaml_key_val(line: &str) -> Option<(String, &str)> {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let bytes = line.as_bytes();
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
                let next_is_boundary =
                    idx + 1 == bytes.len() || bytes[idx + 1].is_ascii_whitespace();
                if next_is_boundary {
                    let key = unquote_yaml_scalar(line[..idx].trim());
                    let val = line[idx + 1..].trim();
                    return Some((key, val));
                }
            }
            _ => {}
        }
    }
    None
}

fn split_flow_items(inner: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut depth = 0usize;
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
            '[' | '{' if !in_single && !in_double => {
                depth += 1;
                cur.push(ch);
            }
            ']' | '}' if !in_single && !in_double => {
                depth = depth.saturating_sub(1);
                cur.push(ch);
            }
            ',' if !in_single && !in_double && depth == 0 => {
                out.push(std::mem::take(&mut cur).trim().to_string());
            }
            _ => cur.push(ch),
        }
    }
    let tail = cur.trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

fn unquote_yaml_scalar(raw: &str) -> String {
    if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        return raw[1..raw.len() - 1].replace("''", "'");
    }
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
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
    raw.to_string()
}

fn strip_yaml_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut prev_ws = true;
    for (idx, ch) in line.char_indices() {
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
            '#' if !in_single && !in_double && prev_ws => return &line[..idx],
            c if c.is_ascii_whitespace() => prev_ws = true,
            _ => prev_ws = false,
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_tabby_config_yaml_profiles_groups_keys_proxies_and_jump_hosts() {
        let yaml = r#"
version: 7
groups:
  - id: grp-prod
    name: Production
profiles:
  - type: local
    name: PowerShell
    options:
      command: pwsh.exe
  - id: ssh-bastion
    type: ssh
    name: Corp Bastion
    group: grp-prod
    options:
      host: bastion.corp.example
      port: 22
      user: jump
      auth: agent
      agentForward: true
      socksProxyHost: 127.0.0.1
      socksProxyPort: 1080
  - id: ssh-app
    type: ssh
    name: "Prod API: Primary" # inline comment
    group: grp-prod
    options:
      host: 10.1.2.3
      port: 2222
      user: deploy
      auth: publicKey
      privateKeys:
        - ~/.ssh/id_prod_ed25519
      jumpHost: ssh-bastion
      x11: true
      proxyCommand: "cloudflared access ssh --hostname %h"
"#;

        let report = import_tabby_yaml(yaml).unwrap();
        assert_eq!(report.format, Some(ImportSourceFormat::TabbyYaml));
        assert_eq!(report.hosts.len(), 2);
        assert_eq!(report.skipped, 1);

        let bastion = &report.hosts[0];
        assert_eq!(bastion.name, "Corp Bastion");
        assert_eq!(bastion.host, "bastion.corp.example");
        assert_eq!(bastion.group.as_deref(), Some("Production"));
        assert_eq!(bastion.auth, ImportedAuthHint::Agent);
        assert!(bastion.forward_agent);
        assert_eq!(
            bastion.proxy,
            Some(ProxyConfig {
                kind: ProxyKind::Socks5,
                host: "127.0.0.1".into(),
                port: 1080,
                username: None,
                auth_required: false,
            })
        );

        let app = &report.hosts[1];
        assert_eq!(app.name, "Prod API: Primary");
        assert_eq!(app.host, "10.1.2.3");
        assert_eq!(app.port, 2222);
        assert_eq!(app.username.as_deref(), Some("deploy"));
        assert_eq!(app.jump_host.as_deref(), Some("Corp Bastion"));
        assert!(app.forward_x11);
        assert_eq!(
            app.proxy_command.as_deref(),
            Some("cloudflared access ssh --hostname %h")
        );
        assert_eq!(
            app.auth,
            ImportedAuthHint::PrivateKey {
                path: Some(PathBuf::from("~/.ssh/id_prod_ed25519")),
                key_name: None,
                passphrase_protected: false,
            }
        );
    }
}
