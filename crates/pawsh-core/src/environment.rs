//! Visual Environment Isolation descriptors (`prod`, `staging`, `dev`, `testing`, `sandbox`,
//! or custom tags) used to tint top-bars, highlight borders, and render subtle watermarks so
//! operators never confuse production hosts with development terminals.

use crate::color::RgbColor;
use serde::{Deserialize, Serialize};

/// Visual styling applied to a window/pane whose active session carries a matching environment tag.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvironmentVisualStyle {
    /// Canonical lowercase slug (e.g. `"prod"`, `"staging"`, `"dev"`, `"testing"`, `"sandbox"`).
    pub id: String,
    /// Short uppercase badge label shown in titlebar/headers (e.g. `"PRODUCTION"`).
    pub label: String,
    /// Optional RGB wash blended onto the window top bar.
    pub titlebar_tint: Option<RgbColor>,
    /// Opacity of `titlebar_tint` (`0.0..=0.65`).
    pub titlebar_tint_alpha: f32,
    /// Optional highlighted border color around the window/pane.
    pub border_color: Option<RgbColor>,
    /// Border thickness in logical pixels (`0.0..=6.0`).
    pub border_width_px: f32,
    /// Optional subtle non-interactive watermark rendered inside the terminal viewport.
    pub watermark_text: Option<String>,
    /// Watermark opacity (`0.0..=0.20`, kept subtle to preserve terminal contrast).
    pub watermark_opacity: f32,
    /// Optional accent color for tab pills carrying this environment tag.
    pub tab_accent: Option<RgbColor>,
    /// Safety guard: prompts before broadcasting commands into sessions tagged with this environment.
    pub require_broadcast_confirm: bool,
    /// Optional automatic terminal theme ID applied when env-isolation auto-theming is enabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_theme_id: Option<String>,
    /// Optional subtle terminal background wash RGB blended onto `term_bg` (disabled under High Contrast).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_bg_tint: Option<RgbColor>,
    /// Opacity of `terminal_bg_tint` (`0.0..=0.20`, kept subtle to preserve terminal contrast).
    #[serde(default)]
    pub terminal_bg_tint_alpha: f32,
}

impl Default for EnvironmentVisualStyle {
    fn default() -> Self {
        Self::dev()
    }
}

impl EnvironmentVisualStyle {
    pub const MAX_TITLEBAR_TINT_ALPHA: f32 = 0.65;
    pub const MAX_BORDER_WIDTH_PX: f32 = 6.0;
    pub const MAX_WATERMARK_OPACITY: f32 = 0.20;
    pub const MAX_TERMINAL_BG_TINT_ALPHA: f32 = 0.20;

    /// High-visibility red Production isolation preset with broadcast confirmation guard.
    pub fn prod() -> Self {
        Self {
            id: "prod".to_string(),
            label: "PRODUCTION".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0xDC2626)),
            titlebar_tint_alpha: 0.26,
            border_color: Some(RgbColor::from_u32(0xEF4444)),
            border_width_px: 2.0,
            watermark_text: Some("PRODUCTION".to_string()),
            watermark_opacity: 0.055,
            tab_accent: Some(RgbColor::from_u32(0xF87171)),
            require_broadcast_confirm: true,
            terminal_theme_id: None,
            terminal_bg_tint: Some(RgbColor::from_u32(0xDC2626)),
            terminal_bg_tint_alpha: 0.08,
        }
    }

    /// Amber Staging isolation preset.
    pub fn staging() -> Self {
        Self {
            id: "staging".to_string(),
            label: "STAGING".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0xD97706)),
            titlebar_tint_alpha: 0.20,
            border_color: Some(RgbColor::from_u32(0xF59E0B)),
            border_width_px: 1.5,
            watermark_text: Some("STAGING".to_string()),
            watermark_opacity: 0.045,
            tab_accent: Some(RgbColor::from_u32(0xFBBF24)),
            require_broadcast_confirm: false,
            terminal_theme_id: None,
            terminal_bg_tint: Some(RgbColor::from_u32(0xD97706)),
            terminal_bg_tint_alpha: 0.06,
        }
    }

    /// Emerald Development preset.
    pub fn dev() -> Self {
        Self {
            id: "dev".to_string(),
            label: "DEV".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0x059669)),
            titlebar_tint_alpha: 0.14,
            border_color: Some(RgbColor::from_u32(0x10B981)),
            border_width_px: 1.0,
            watermark_text: Some("DEV".to_string()),
            watermark_opacity: 0.035,
            tab_accent: Some(RgbColor::from_u32(0x34D399)),
            require_broadcast_confirm: false,
            terminal_theme_id: None,
            terminal_bg_tint: Some(RgbColor::from_u32(0x059669)),
            terminal_bg_tint_alpha: 0.04,
        }
    }

    /// Violet Testing / QA preset.
    pub fn testing() -> Self {
        Self {
            id: "testing".to_string(),
            label: "TESTING".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0x7C3AED)),
            titlebar_tint_alpha: 0.16,
            border_color: Some(RgbColor::from_u32(0x8B5CF6)),
            border_width_px: 1.0,
            watermark_text: Some("TESTING".to_string()),
            watermark_opacity: 0.04,
            tab_accent: Some(RgbColor::from_u32(0xA78BFA)),
            require_broadcast_confirm: false,
            terminal_theme_id: None,
            terminal_bg_tint: Some(RgbColor::from_u32(0x7C3AED)),
            terminal_bg_tint_alpha: 0.04,
        }
    }

    /// Cyan Sandbox / Ephemeral preset.
    pub fn sandbox() -> Self {
        Self {
            id: "sandbox".to_string(),
            label: "SANDBOX".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0x0891B2)),
            titlebar_tint_alpha: 0.15,
            border_color: Some(RgbColor::from_u32(0x06B6D4)),
            border_width_px: 1.0,
            watermark_text: Some("SANDBOX".to_string()),
            watermark_opacity: 0.035,
            tab_accent: Some(RgbColor::from_u32(0x22D3EE)),
            require_broadcast_confirm: false,
            terminal_theme_id: None,
            terminal_bg_tint: Some(RgbColor::from_u32(0x0891B2)),
            terminal_bg_tint_alpha: 0.04,
        }
    }

    /// Returns all 5 built-in environment isolation presets in canonical order.
    pub fn builtin_presets() -> Vec<Self> {
        vec![
            Self::prod(),
            Self::staging(),
            Self::dev(),
            Self::testing(),
            Self::sandbox(),
        ]
    }

    /// Resolves a built-in preset by canonical ID or common alias (`"production"`, `"stage"`, `"qa"`, etc.).
    pub fn preset(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "prod" | "production" | "prd" => Some(Self::prod()),
            "staging" | "stage" | "stg" => Some(Self::staging()),
            "dev" | "development" => Some(Self::dev()),
            "testing" | "test" | "qa" => Some(Self::testing()),
            "sandbox" | "sbx" | "lab" => Some(Self::sandbox()),
            _ => None,
        }
    }

    /// Returns a copy with opacities and border widths clamped to legible bounds.
    pub fn clamped(&self) -> Self {
        let mut next = self.clone();
        next.titlebar_tint_alpha = clamp_finite(
            self.titlebar_tint_alpha,
            0.20,
            0.0,
            Self::MAX_TITLEBAR_TINT_ALPHA,
        );
        next.border_width_px =
            clamp_finite(self.border_width_px, 1.5, 0.0, Self::MAX_BORDER_WIDTH_PX);
        next.watermark_opacity = clamp_finite(
            self.watermark_opacity,
            0.04,
            0.0,
            Self::MAX_WATERMARK_OPACITY,
        );
        next.terminal_theme_id = self
            .terminal_theme_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        next.terminal_bg_tint_alpha = clamp_finite(
            self.terminal_bg_tint_alpha,
            0.0,
            0.0,
            Self::MAX_TERMINAL_BG_TINT_ALPHA,
        );
        next
    }
}

/// Per-session visual watermark override (e.g. configured from a tab's context menu).
///
/// When present with `enabled == false`, explicitly suppresses any fallback
/// [`EnvironmentVisualStyle`] watermark for that session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionWatermark {
    pub enabled: bool,
    pub text: String,
    pub color: Option<RgbColor>,
    /// Opacity in `0.0..=0.35` (kept subtle so terminal text remains crisp).
    pub opacity: f32,
    /// Relative scale multiplier applied to the base watermark font size (`0.5..=2.5`).
    pub font_scale: f32,
}

impl Default for SessionWatermark {
    fn default() -> Self {
        Self {
            enabled: false,
            text: String::new(),
            color: None,
            opacity: Self::DEFAULT_OPACITY,
            font_scale: Self::DEFAULT_FONT_SCALE,
        }
    }
}

impl SessionWatermark {
    pub const DEFAULT_OPACITY: f32 = 0.06;
    pub const MAX_OPACITY: f32 = 0.35;
    pub const DEFAULT_FONT_SCALE: f32 = 1.0;
    pub const MIN_FONT_SCALE: f32 = 0.5;
    pub const MAX_FONT_SCALE: f32 = 2.5;

    /// Returns a copy with opacity and font scale clamped to safe visual bounds.
    pub fn clamped(&self) -> Self {
        let mut next = self.clone();
        next.opacity = clamp_finite(self.opacity, Self::DEFAULT_OPACITY, 0.0, Self::MAX_OPACITY);
        next.font_scale = clamp_finite(
            self.font_scale,
            Self::DEFAULT_FONT_SCALE,
            Self::MIN_FONT_SCALE,
            Self::MAX_FONT_SCALE,
        );
        next
    }

    /// Returns `true` when the watermark is enabled, has non-blank text, and visible opacity.
    #[inline]
    pub fn is_visible(&self) -> bool {
        self.enabled && !self.text.trim().is_empty() && self.opacity > 0.001
    }
}

use crate::num::clamp_finite;

/// Structured target metadata extracted from an interactive remote command line
/// (`ssh`, `mosh`, `telnet`, `kubectl exec/attach/debug`, `docker/podman exec/attach`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteCommandContext {
    /// Canonical tool family (`"ssh"`, `"mosh"`, `"telnet"`, `"kubectl"`, `"docker"`, `"podman"`).
    pub tool: &'static str,
    /// Primary target identifiers (hostname, pod/deployment name, container name, context/namespace).
    pub target_candidates: Vec<String>,
    /// Secondary fallback identifiers (e.g. SSH jump host / `ProxyJump`).
    pub secondary_candidates: Vec<String>,
}

/// Returns `true` when `foreground_process` (full path or basename, case-insensitive, optional
/// `.exe`/`.cmd`/`.bat` suffix) matches the canonical remote `tool` returned by
/// [`parse_interactive_remote_command`].
pub fn foreground_process_matches_remote_tool(foreground_process: &str, tool: &str) -> bool {
    let exe = normalize_executable_name(foreground_process);
    match tool {
        "ssh" => matches!(exe.as_str(), "ssh" | "slogin"),
        "mosh" => matches!(exe.as_str(), "mosh" | "mosh-client"),
        "kubectl" => matches!(exe.as_str(), "kubectl" | "oc"),
        "telnet" => exe == "telnet",
        "docker" => exe == "docker",
        "podman" => exe == "podman",
        _ => false,
    }
}

/// Parses a shell command line into a [`RemoteCommandContext`] when it launches an interactive
/// remote/container session (`ssh`, `slogin`, `mosh`, `telnet`, `kubectl/oc exec|attach|debug`,
/// `docker/podman exec|attach`).
///
/// Strictly flag-aware: stops immediately once the target host/resource/container is extracted so
/// trailing remote arguments (e.g. `ssh dev-box "grep production /var/log/app"`) are never
/// inspected. Returns `None` for local shells/distros (`wsl`, `bash`, `pwsh`, etc.), pipes whose
/// tail is a local filter (`ssh host cat | grep foo`), and non-interactive tools.
pub fn parse_interactive_remote_command(command: &str) -> Option<RemoteCommandContext> {
    let segment = extract_final_chain_segment(command)?;
    let tokens = tokenize_shell_words(segment);
    if tokens.is_empty() {
        return None;
    }
    let cmd_tokens = strip_wrappers_and_env(&tokens)?;
    let (raw_exe, args) = cmd_tokens.split_first()?;
    let exe = normalize_executable_name(raw_exe);

    match exe.as_str() {
        "ssh" | "slogin" => parse_ssh_command(args),
        "mosh" | "mosh-client" => parse_mosh_command(args),
        "telnet" => parse_telnet_command(args),
        "kubectl" | "oc" => parse_kubectl_command(args),
        "docker" => parse_container_cli_command("docker", args),
        "podman" => parse_container_cli_command("podman", args),
        _ => None,
    }
}

/// Splits on unquoted `;`, `&&`, `||` to take the final non-empty segment; if that segment
/// contains an unquoted pipe `|`, inspects only the command after the final `|`.
fn extract_final_chain_segment(command: &str) -> Option<&str> {
    let bytes = command.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut last_seg_start = 0usize;
    let mut last_non_empty: Option<&str> = None;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if b == b'\\' && !in_single {
            escaped = true;
            i += 1;
            continue;
        }
        if b == b'\'' && !in_double {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && !in_double {
            let sep_len = if b == b';' {
                1
            } else if (b == b'&' && bytes.get(i + 1) == Some(&b'&'))
                || (b == b'|' && bytes.get(i + 1) == Some(&b'|'))
            {
                2
            } else {
                0
            };
            if sep_len > 0 {
                let seg = command[last_seg_start..i].trim();
                if !seg.is_empty() {
                    last_non_empty = Some(seg);
                }
                i += sep_len;
                last_seg_start = i;
                continue;
            }
        }
        i += 1;
    }

    let tail = command[last_seg_start..].trim();
    let chosen = if tail.is_empty() {
        last_non_empty?
    } else {
        tail
    };

    // Inspect only the last command of an unquoted pipeline (`ssh host cat | grep foo` -> `grep foo`).
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut last_pipe_end = 0usize;
    let cbytes = chosen.as_bytes();
    let mut j = 0usize;
    while j < cbytes.len() {
        let b = cbytes[j];
        if escaped {
            escaped = false;
            j += 1;
            continue;
        }
        if b == b'\\' && !in_single {
            escaped = true;
            j += 1;
            continue;
        }
        if b == b'\'' && !in_double {
            in_single = !in_single;
            j += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            j += 1;
            continue;
        }
        if !in_single && !in_double && b == b'|' {
            last_pipe_end = j + 1;
        }
        j += 1;
    }
    let final_cmd = chosen[last_pipe_end..].trim();
    (!final_cmd.is_empty()).then_some(final_cmd)
}

/// Lightweight non-panicking shell word tokenizer handling single/double quotes and backslashes.
fn tokenize_shell_words(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                cur.push(ch);
            }
            continue;
        }
        if in_double {
            if ch == '"' {
                in_double = false;
            } else if ch == '\\' {
                if let Some(&next) = chars.peek() {
                    if matches!(next, '"' | '\\' | '$' | '`') {
                        cur.push(next);
                        chars.next();
                    } else {
                        cur.push(ch);
                    }
                } else {
                    cur.push(ch);
                }
            } else {
                cur.push(ch);
            }
            continue;
        }
        match ch {
            '\'' => {
                in_single = true;
                in_token = true;
            }
            '"' => {
                in_double = true;
                in_token = true;
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                    in_token = true;
                }
            }
            c if c.is_whitespace() => {
                if in_token {
                    tokens.push(std::mem::take(&mut cur));
                    in_token = false;
                }
            }
            _ => {
                cur.push(ch);
                in_token = true;
            }
        }
    }
    if in_token {
        tokens.push(cur);
    }
    tokens
}

fn is_env_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn strip_wrappers_and_env(mut tokens: &[String]) -> Option<&[String]> {
    loop {
        while let Some(first) = tokens.first() {
            if is_env_assignment(first) {
                tokens = &tokens[1..];
            } else {
                break;
            }
        }
        let first = tokens.first()?;
        let exe = normalize_executable_name(first);
        match exe.as_str() {
            "env" => {
                tokens = &tokens[1..];
                while let Some(tok) = tokens.first() {
                    if tok == "--" {
                        tokens = &tokens[1..];
                        break;
                    }
                    if is_env_assignment(tok) {
                        tokens = &tokens[1..];
                    } else if matches!(tok.as_str(), "-u" | "-C" | "-S" | "--unset" | "--chdir") {
                        tokens = tokens.get(2..).unwrap_or(&[]);
                    } else if tok.starts_with('-') && tok != "-" {
                        tokens = &tokens[1..];
                    } else {
                        break;
                    }
                }
            }
            "sudo" => {
                tokens = &tokens[1..];
                while let Some(tok) = tokens.first() {
                    if tok == "--" {
                        tokens = &tokens[1..];
                        break;
                    }
                    if matches!(tok.as_str(), "-u" | "-g" | "-h" | "-p" | "-C" | "-T" | "-D") {
                        tokens = tokens.get(2..).unwrap_or(&[]);
                    } else if tok.starts_with('-') && tok != "-" {
                        tokens = &tokens[1..];
                    } else {
                        break;
                    }
                }
            }
            "command" | "exec" | "time" | "noglob" | "nocorrect" | "nohup" => {
                tokens = &tokens[1..];
                while let Some(tok) = tokens.first() {
                    if tok == "--" {
                        tokens = &tokens[1..];
                        break;
                    }
                    if tok.starts_with('-') && tok != "-" {
                        tokens = &tokens[1..];
                    } else {
                        break;
                    }
                }
            }
            _ => return Some(tokens),
        }
    }
}

fn normalize_executable_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    let lower = base.to_ascii_lowercase();
    for suffix in [".exe", ".cmd", ".bat"] {
        if let Some(stripped) = lower.strip_suffix(suffix) {
            return stripped.to_string();
        }
    }
    lower
}

fn strip_user_port_and_scheme(raw: &str) -> String {
    let mut s = raw.trim();
    if let Some(rest) = s
        .strip_prefix("ssh://")
        .or_else(|| s.strip_prefix("SSH://"))
    {
        s = rest;
    }
    if let Some((host_part, _)) = s.split_once('/') {
        s = host_part;
    }
    if let Some((_, host_part)) = s.rsplit_once('@') {
        s = host_part;
    }
    if let Some(rest) = s.strip_prefix('[') {
        if let Some((ipv6, _)) = rest.split_once(']') {
            return ipv6.trim().to_string();
        }
        return rest.trim().to_string();
    }
    // Strip single `:port` suffix (leaving raw IPv6 literals with multiple colons intact).
    if let Some((host, port)) = s.rsplit_once(':')
        && !host.contains(':')
        && !port.is_empty()
        && port.chars().all(|c| c.is_ascii_digit())
    {
        return host.trim().to_string();
    }
    s.trim().to_string()
}

fn push_unique_non_empty(out: &mut Vec<String>, val: &str) {
    let trimmed = val.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return;
    }
    if !out
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(trimmed))
    {
        out.push(trimmed.to_string());
    }
}

fn collect_jump_hosts(spec: &str, out: &mut Vec<String>) {
    for part in spec.split(',') {
        let host = strip_user_port_and_scheme(part);
        push_unique_non_empty(out, &host);
    }
}

fn is_ssh_value_flag(ch: char) -> bool {
    matches!(
        ch,
        'B' | 'b'
            | 'c'
            | 'D'
            | 'E'
            | 'e'
            | 'F'
            | 'I'
            | 'i'
            | 'J'
            | 'L'
            | 'l'
            | 'm'
            | 'O'
            | 'o'
            | 'p'
            | 'Q'
            | 'R'
            | 'S'
            | 'W'
            | 'w'
    )
}

fn parse_ssh_command(args: &[String]) -> Option<RemoteCommandContext> {
    if args.is_empty() {
        return Some(RemoteCommandContext {
            tool: "ssh",
            target_candidates: Vec::new(),
            secondary_candidates: Vec::new(),
        });
    }

    let mut target_candidates = Vec::new();
    let mut secondary_candidates = Vec::new();
    let mut end_of_flags = false;
    let mut i = 0usize;

    while i < args.len() {
        let tok = args[i].as_str();
        if !end_of_flags {
            if tok == "--" {
                end_of_flags = true;
                i += 1;
                continue;
            }
            if tok.starts_with('-') && tok.len() > 1 {
                let flags = &tok[1..];
                let mut chars = flags.chars();
                while let Some(ch) = chars.next() {
                    if matches!(ch, 'V' | 'G' | 'Q' | 'O') {
                        return None;
                    }
                    if is_ssh_value_flag(ch) {
                        let attached: &str = chars.as_str();
                        let val = if attached.is_empty() {
                            i += 1;
                            args.get(i).map_or("", String::as_str)
                        } else {
                            attached
                        };
                        if ch == 'J' {
                            collect_jump_hosts(val, &mut secondary_candidates);
                        } else if ch == 'o' {
                            let val_trim = val.trim();
                            if val_trim
                                .get(..10)
                                .is_some_and(|p| p.eq_ignore_ascii_case("proxyjump="))
                                && let Some(rest) = val_trim.get(10..)
                                && !rest.is_empty()
                            {
                                collect_jump_hosts(rest, &mut secondary_candidates);
                            } else if val_trim
                                .get(..9)
                                .is_some_and(|p| p.eq_ignore_ascii_case("proxyjump"))
                                && val_trim
                                    .as_bytes()
                                    .get(9)
                                    .is_some_and(u8::is_ascii_whitespace)
                                && let Some(rest) = val_trim.get(10..)
                                && !rest.trim().is_empty()
                            {
                                collect_jump_hosts(rest.trim(), &mut secondary_candidates);
                            }
                        }
                        break;
                    }
                }
                i += 1;
                continue;
            }
        }

        let host = strip_user_port_and_scheme(tok);
        push_unique_non_empty(&mut target_candidates, &host);
        break;
    }

    if target_candidates.is_empty() && secondary_candidates.is_empty() {
        return None;
    }
    Some(RemoteCommandContext {
        tool: "ssh",
        target_candidates,
        secondary_candidates,
    })
}

fn parse_mosh_command(args: &[String]) -> Option<RemoteCommandContext> {
    if args.is_empty() {
        return Some(RemoteCommandContext {
            tool: "mosh",
            target_candidates: Vec::new(),
            secondary_candidates: Vec::new(),
        });
    }

    let mut target_candidates = Vec::new();
    let mut end_of_flags = false;
    let mut i = 0usize;

    while i < args.len() {
        let tok = args[i].as_str();
        if !end_of_flags {
            if tok == "--" {
                end_of_flags = true;
                i += 1;
                continue;
            }
            if matches!(
                tok,
                "-p" | "--ssh"
                    | "--port"
                    | "--bind-server"
                    | "--predict"
                    | "--client"
                    | "--server"
                    | "--family"
            ) {
                i += 2;
                continue;
            }
            if tok.starts_with('-') && tok.len() > 1 {
                i += 1;
                continue;
            }
        }
        let host = strip_user_port_and_scheme(tok);
        push_unique_non_empty(&mut target_candidates, &host);
        break;
    }

    (!target_candidates.is_empty()).then_some(RemoteCommandContext {
        tool: "mosh",
        target_candidates,
        secondary_candidates: Vec::new(),
    })
}

fn parse_telnet_command(args: &[String]) -> Option<RemoteCommandContext> {
    if args.is_empty() {
        return Some(RemoteCommandContext {
            tool: "telnet",
            target_candidates: Vec::new(),
            secondary_candidates: Vec::new(),
        });
    }

    let mut target_candidates = Vec::new();
    let mut end_of_flags = false;
    let mut i = 0usize;

    while i < args.len() {
        let tok = args[i].as_str();
        if !end_of_flags {
            if tok == "--" {
                end_of_flags = true;
                i += 1;
                continue;
            }
            if matches!(tok, "-l" | "-b" | "-e" | "-n") {
                i += 2;
                continue;
            }
            if tok.starts_with('-') && tok.len() > 1 {
                i += 1;
                continue;
            }
        }
        let host = strip_user_port_and_scheme(tok);
        push_unique_non_empty(&mut target_candidates, &host);
        break;
    }

    (!target_candidates.is_empty()).then_some(RemoteCommandContext {
        tool: "telnet",
        target_candidates,
        secondary_candidates: Vec::new(),
    })
}

fn strip_k8s_resource_prefix(raw: &str) -> &str {
    for prefix in [
        "pod/",
        "pods/",
        "po/",
        "deploy/",
        "deployment/",
        "deployments/",
        "sts/",
        "statefulset/",
        "statefulsets/",
        "svc/",
        "service/",
        "services/",
    ] {
        if raw.len() > prefix.len() && raw[..prefix.len()].eq_ignore_ascii_case(prefix) {
            return &raw[prefix.len()..];
        }
    }
    raw
}

fn parse_kubectl_command(args: &[String]) -> Option<RemoteCommandContext> {
    let mut context: Option<String> = None;
    let mut namespace: Option<String> = None;
    let mut subcommand: Option<&str> = None;
    let mut resource: Option<String> = None;
    let mut i = 0usize;

    while i < args.len() {
        let tok = args[i].as_str();
        if tok == "--" {
            break;
        }
        if let Some(val) = tok.strip_prefix("--context=") {
            context = Some(val.to_string());
            i += 1;
            continue;
        }
        if tok == "--context" {
            if let Some(val) = args.get(i + 1) {
                context = Some(val.clone());
            }
            i += 2;
            continue;
        }
        if let Some(val) = tok.strip_prefix("--namespace=") {
            namespace = Some(val.to_string());
            i += 1;
            continue;
        }
        if tok == "-n" || tok == "--namespace" {
            if let Some(val) = args.get(i + 1) {
                namespace = Some(val.clone());
            }
            i += 2;
            continue;
        }
        if matches!(
            tok,
            "--kubeconfig"
                | "--cluster"
                | "--user"
                | "-c"
                | "--container"
                | "-s"
                | "--server"
                | "--token"
                | "--as"
                | "--as-group"
                | "--as-uid"
                | "--request-timeout"
                | "-f"
                | "--filename"
                | "--image"
                | "--target"
        ) {
            i += 2;
            continue;
        }
        if tok.starts_with('-') && tok.len() > 1 {
            i += 1;
            continue;
        }

        if subcommand.is_none() {
            if !matches!(
                tok.to_ascii_lowercase().as_str(),
                "exec" | "attach" | "debug"
            ) {
                return None;
            }
            subcommand = Some(tok);
            i += 1;
            continue;
        }

        resource = Some(strip_k8s_resource_prefix(tok).to_string());
        break;
    }

    subcommand?;
    let mut target_candidates = Vec::new();
    if let Some(ctx) = context {
        push_unique_non_empty(&mut target_candidates, &ctx);
    }
    if let Some(ns) = namespace {
        push_unique_non_empty(&mut target_candidates, &ns);
    }
    if let Some(res) = resource {
        push_unique_non_empty(&mut target_candidates, &res);
    }
    Some(RemoteCommandContext {
        tool: "kubectl",
        target_candidates,
        secondary_candidates: Vec::new(),
    })
}

fn parse_container_cli_command(
    tool: &'static str,
    args: &[String],
) -> Option<RemoteCommandContext> {
    let mut context: Option<String> = None;
    let mut subcommand_found = false;
    let mut saw_container_group = false;
    let mut container: Option<String> = None;
    let mut i = 0usize;

    while i < args.len() {
        let tok = args[i].as_str();
        if tok == "--" {
            i += 1;
            if subcommand_found && let Some(next) = args.get(i) {
                container = Some(next.clone());
            }
            break;
        }
        if !subcommand_found {
            if let Some(val) = tok.strip_prefix("--context=") {
                context = Some(val.to_string());
                i += 1;
                continue;
            }
            if tok == "--context" {
                if let Some(val) = args.get(i + 1) {
                    context = Some(val.clone());
                }
                i += 2;
                continue;
            }
            if matches!(tok, "-H" | "--host" | "--config" | "-l" | "--log-level") {
                i += 2;
                continue;
            }
            if tok.starts_with('-') && tok.len() > 1 {
                i += 1;
                continue;
            }
            if !saw_container_group && tok.eq_ignore_ascii_case("container") {
                saw_container_group = true;
                i += 1;
                continue;
            }
            if matches!(tok.to_ascii_lowercase().as_str(), "exec" | "attach") {
                subcommand_found = true;
                i += 1;
                continue;
            }
            return None;
        }

        if matches!(
            tok,
            "-e" | "--env"
                | "--env-file"
                | "-u"
                | "--user"
                | "-w"
                | "--workdir"
                | "--detach-keys"
                | "--sig-proxy"
        ) {
            i += 2;
            continue;
        }
        if tok.starts_with('-') && tok.len() > 1 {
            i += 1;
            continue;
        }
        container = Some(tok.to_string());
        break;
    }

    if !subcommand_found {
        return None;
    }
    let mut target_candidates = Vec::new();
    if let Some(ctx) = context {
        push_unique_non_empty(&mut target_candidates, &ctx);
    }
    if let Some(c) = container {
        push_unique_non_empty(&mut target_candidates, &c);
    }
    Some(RemoteCommandContext {
        tool,
        target_candidates,
        secondary_candidates: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_environment_presets_resolve_and_clamp() {
        assert_eq!(EnvironmentVisualStyle::builtin_presets().len(), 5);
        let prod = EnvironmentVisualStyle::preset("PRODUCTION").unwrap();
        assert_eq!(prod.id, "prod");
        assert!(prod.require_broadcast_confirm);
        assert_eq!(EnvironmentVisualStyle::preset("stg").unwrap().id, "staging");
        assert_eq!(EnvironmentVisualStyle::preset("qa").unwrap().id, "testing");
        assert!(EnvironmentVisualStyle::preset("unknown").is_none());

        let mut extreme = prod;
        extreme.titlebar_tint_alpha = 9.0;
        extreme.border_width_px = -5.0;
        extreme.watermark_opacity = f32::NAN;
        let c = extreme.clamped();
        assert_eq!(
            c.titlebar_tint_alpha,
            EnvironmentVisualStyle::MAX_TITLEBAR_TINT_ALPHA
        );
        assert_eq!(c.border_width_px, 0.0);
        assert!((c.watermark_opacity - 0.04).abs() < 1e-6);
    }

    #[test]
    fn session_watermark_defaults_and_clamping() {
        let default_wm = SessionWatermark::default();
        assert!(!default_wm.enabled);
        assert!(!default_wm.is_visible());
        assert!((default_wm.opacity - SessionWatermark::DEFAULT_OPACITY).abs() < 1e-6);
        assert!((default_wm.font_scale - SessionWatermark::DEFAULT_FONT_SCALE).abs() < 1e-6);

        let extreme = SessionWatermark {
            enabled: true,
            text: "PROD-DB".to_string(),
            color: Some(RgbColor::from_u32(0xEF4444)),
            opacity: 5.0,
            font_scale: f32::NAN,
        };
        let clamped = extreme.clamped();
        assert!(clamped.is_visible());
        assert!((clamped.opacity - SessionWatermark::MAX_OPACITY).abs() < 1e-6);
        assert!((clamped.font_scale - SessionWatermark::DEFAULT_FONT_SCALE).abs() < 1e-6);

        let tiny_scale = SessionWatermark {
            enabled: true,
            text: "   ".to_string(),
            color: None,
            opacity: -1.0,
            font_scale: 0.1,
        }
        .clamped();
        assert!(!tiny_scale.is_visible());
        assert_eq!(tiny_scale.opacity, 0.0);
        assert!((tiny_scale.font_scale - SessionWatermark::MIN_FONT_SCALE).abs() < 1e-6);
    }

    #[test]
    fn parse_interactive_remote_command_handles_tools_flags_and_trailing_args() {
        // SSH with key path containing `prod`, port, jump host, and trailing remote command
        let ctx = parse_interactive_remote_command(
            r#"ssh -i ~/.ssh/prod_key -p 2222 -J ops@prod-bastion.corp:22 dev-box.internal "grep production /var/log/app""#,
        )
        .expect("ssh parsed");
        assert_eq!(ctx.tool, "ssh");
        assert_eq!(ctx.target_candidates, vec!["dev-box.internal"]);
        assert_eq!(ctx.secondary_candidates, vec!["prod-bastion.corp"]);

        // SSH with attached flags and IPv6
        let ctx_v6 = parse_interactive_remote_command("ssh -p2222 ops@[2001:db8::1]:22").unwrap();
        assert_eq!(ctx_v6.target_candidates, vec!["2001:db8::1"]);

        // SSH ProxyJump via -o
        let ctx_pj = parse_interactive_remote_command(
            "ssh -o ProxyJump=bastion-a.prod,ops@bastion-b.prod:2222 app-01.dev",
        )
        .unwrap();
        assert_eq!(ctx_pj.target_candidates, vec!["app-01.dev"]);
        assert_eq!(
            ctx_pj.secondary_candidates,
            vec!["bastion-a.prod", "bastion-b.prod"]
        );

        // Non-interactive SSH invocations return None
        assert!(parse_interactive_remote_command("ssh -V").is_none());
        assert!(parse_interactive_remote_command("ssh -G prod-web").is_none());
        assert!(parse_interactive_remote_command("ssh-keygen -t ed25519").is_none());
        assert!(parse_interactive_remote_command("scp file prod-web:/tmp").is_none());

        // Bare process names return empty candidates
        let bare = parse_interactive_remote_command("ssh.exe").unwrap();
        assert_eq!(bare.tool, "ssh");
        assert_eq!(bare.target_candidates, Vec::<String>::new());

        // Command chains & pipelines
        let chained = parse_interactive_remote_command("clear && sudo -u ops ssh prod-web-01")
            .expect("chained ssh");
        assert_eq!(chained.target_candidates, vec!["prod-web-01"]);
        assert!(
            parse_interactive_remote_command("ssh prod-web cat /var/log/a | grep production")
                .is_none()
        );

        // Env assignments and wrappers
        let wrapped =
            parse_interactive_remote_command("FOO=bar env -u BAR ssh ops@api.prod.internal")
                .unwrap();
        assert_eq!(wrapped.target_candidates, vec!["api.prod.internal"]);

        // Mosh & Telnet
        let mosh =
            parse_interactive_remote_command("mosh --ssh='ssh -p 2222' -p 60001 ops@prod-mosh")
                .unwrap();
        assert_eq!(mosh.tool, "mosh");
        assert_eq!(mosh.target_candidates, vec!["prod-mosh"]);
        let telnet = parse_interactive_remote_command("telnet -l admin core-sw.prod 23").unwrap();
        assert_eq!(telnet.tool, "telnet");
        assert_eq!(telnet.target_candidates, vec!["core-sw.prod"]);

        // Kubectl exec/attach/debug vs get
        let k8s = parse_interactive_remote_command(
            "kubectl --context=prod-eu -n payments exec -it pod/api-0 -- sh -c 'echo production'",
        )
        .unwrap();
        assert_eq!(k8s.tool, "kubectl");
        assert_eq!(k8s.target_candidates, vec!["prod-eu", "payments", "api-0"]);
        assert!(parse_interactive_remote_command("kubectl --context prod get pods").is_none());
        let oc = parse_interactive_remote_command("oc attach -n stage deploy/web").unwrap();
        assert_eq!(oc.tool, "kubectl");
        assert_eq!(oc.target_candidates, vec!["stage", "web"]);

        // Docker/Podman exec/attach ignores -e NODE_ENV=production and trailing command
        let docker = parse_interactive_remote_command(
            "docker exec -it -e NODE_ENV=production dev-api bash -c 'cat production.log'",
        )
        .unwrap();
        assert_eq!(docker.tool, "docker");
        assert_eq!(docker.target_candidates, vec!["dev-api"]);
        let podman = parse_interactive_remote_command(
            "podman --context prod-host container exec -u root web-1 sh",
        )
        .unwrap();
        assert_eq!(podman.tool, "podman");
        assert_eq!(podman.target_candidates, vec!["prod-host", "web-1"]);
        assert!(parse_interactive_remote_command("docker build -t prod .").is_none());

        // Local shells / WSL / ordinary commands must return None
        for local_cmd in [
            "wsl",
            "wsl.exe -d Ubuntu",
            "bash",
            "pwsh",
            "cargo test production",
            "git log --grep=production",
            "echo PRODUCTION",
        ] {
            assert!(
                parse_interactive_remote_command(local_cmd).is_none(),
                "expected None for `{local_cmd}`"
            );
        }

        // Foreground process matcher
        assert!(foreground_process_matches_remote_tool(
            r"C:\Windows\System32\OpenSSH\ssh.exe",
            "ssh"
        ));
        assert!(foreground_process_matches_remote_tool("slogin", "ssh"));
        assert!(foreground_process_matches_remote_tool(
            "mosh-client",
            "mosh"
        ));
        assert!(foreground_process_matches_remote_tool("oc", "kubectl"));
        assert!(!foreground_process_matches_remote_tool("pwsh.exe", "ssh"));
    }

    #[test]
    fn parse_ssh_option_handles_multibyte_utf8_without_panicking() {
        // Byte indices 9 and 10 land inside multi-byte UTF-8 characters.
        let parsed =
            parse_interactive_remote_command("ssh -o 测试选项名称=1 prod.example.com").unwrap();
        assert_eq!(parsed.tool, "ssh");
        assert_eq!(parsed.target_candidates, vec!["prod.example.com"]);
        assert_eq!(parsed.secondary_candidates, Vec::<String>::new());
    }
}
