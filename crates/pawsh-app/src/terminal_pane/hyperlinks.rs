//! Clickable terminal hyperlinks (OSC 8, bare URLs, and local file paths) with
//! hover tracking, bilingual tooltips, strict URI-scheme validation, and safe
//! argument-vector OS dispatch (zero shell interpolation).

use pawsh_core::Locale;
use pawsh_term::{DetectedLink, LinkTarget};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Active hovered clickable link in a terminal pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoveredLink {
    pub link: DetectedLink,
    /// Human-readable resolved destination shown in the hover tooltip.
    pub display_target: String,
    /// Whether the platform activation modifier (`Cmd` on macOS, `Ctrl` on Windows/Linux) is held.
    pub modifier_active: bool,
}

/// Reason a hyperlink target was refused or failed to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkOpenError {
    EmptyTarget,
    UnsupportedScheme(String),
    ControlCharactersRejected,
    SpawnFailed(String),
}

impl fmt::Display for LinkOpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyTarget => f.write_str("link target is empty"),
            Self::UnsupportedScheme(scheme) => {
                write!(f, "rejected unsupported or dangerous URI scheme: {scheme}")
            }
            Self::ControlCharactersRejected => {
                f.write_str("link target contains disallowed control characters")
            }
            Self::SpawnFailed(err) => write!(f, "failed to launch OS opener: {err}"),
        }
    }
}

impl std::error::Error for LinkOpenError {}

/// Safe OS command specification constructed with direct argv passing (never a shell).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkOpenCommand {
    pub program: &'static str,
    pub args: Vec<String>,
}

/// Returns `true` when the platform hyperlink click modifier is currently held
/// (`Cmd` on macOS; `Ctrl` on Windows and Linux).
#[inline]
#[must_use]
pub const fn is_link_activation_modifier(mods: gpui::Modifiers) -> bool {
    #[cfg(target_os = "macos")]
    {
        mods.platform && !mods.control && !mods.alt
    }
    #[cfg(not(target_os = "macos"))]
    {
        mods.control && !mods.alt && !mods.platform
    }
}

/// Formats a [`LinkTarget`] concisely for hover tooltip display.
#[must_use]
pub fn format_link_target(target: &LinkTarget) -> String {
    match target {
        LinkTarget::Osc8 { uri, .. } => uri.to_string(),
        LinkTarget::Url(url) => url.clone(),
        LinkTarget::FilePath { path, line, col } => match (line, col) {
            (Some(l), Some(c)) => format!("{path}:{l}:{c}"),
            (Some(l), None) => format!("{path}:{l}"),
            _ => path.clone(),
        },
    }
}

/// Returns the bilingual hover tooltip action hint (`Cmd+Click` on macOS, `Ctrl+Click` elsewhere).
#[must_use]
pub const fn link_tooltip_action_hint(locale: Locale, modifier_active: bool) -> &'static str {
    #[cfg(target_os = "macos")]
    {
        match (locale, modifier_active) {
            (Locale::ZhCn, true) => "点击打开链接",
            (Locale::ZhCn, false) => "按住 ⌘ 点击打开",
            (Locale::En, true) => "Click to open",
            (Locale::En, false) => "⌘+Click to open",
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        match (locale, modifier_active) {
            (Locale::ZhCn, true) => "点击打开链接",
            (Locale::ZhCn, false) => "按住 Ctrl 点击打开",
            (Locale::En, true) => "Click to open",
            (Locale::En, false) => "Ctrl+Click to open",
        }
    }
}

/// Returns bilingual context-menu labels for opening/copying a hovered link.
#[must_use]
pub const fn link_context_menu_labels(locale: Locale) -> (&'static str, &'static str) {
    match locale {
        Locale::ZhCn => ("打开链接", "复制链接地址"),
        Locale::En => ("Open Link", "Copy Link"),
    }
}

#[inline]
fn contains_disallowed_control_chars(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7F)
}

/// Extracts a lowercase RFC 3986 URI scheme prefix (before the first `:`), if syntactically valid.
fn extract_uri_scheme(raw: &str) -> Option<String> {
    let colon = raw.find(':')?;
    if colon == 0 {
        return None;
    }
    let scheme = &raw[..colon];
    let mut bytes = scheme.bytes();
    let first = bytes.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    if bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) {
        Some(scheme.to_ascii_lowercase())
    } else {
        None
    }
}

/// Validates that `raw` is a safe URL using an allowlisted scheme (`http`, `https`, `mailto`, `file`).
pub fn validate_safe_url(raw: &str) -> Result<String, LinkOpenError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(LinkOpenError::EmptyTarget);
    }
    if contains_disallowed_control_chars(trimmed) {
        return Err(LinkOpenError::ControlCharactersRejected);
    }

    let Some(scheme) = extract_uri_scheme(trimmed) else {
        return Err(LinkOpenError::UnsupportedScheme("<missing>".to_string()));
    };

    match scheme.as_str() {
        "http" | "https" => {
            let after = &trimmed[scheme.len()..];
            let Some(rest) = after.strip_prefix("://") else {
                return Err(LinkOpenError::UnsupportedScheme(scheme));
            };
            if rest.is_empty() || rest.starts_with('/') {
                return Err(LinkOpenError::EmptyTarget);
            }
            Ok(trimmed.to_string())
        }
        "mailto" => {
            let addr = &trimmed[scheme.len() + 1..];
            if addr.is_empty() || !addr.contains('@') {
                return Err(LinkOpenError::EmptyTarget);
            }
            Ok(trimmed.to_string())
        }
        "file" => {
            let after = &trimmed[scheme.len()..];
            let Some(rest) = after.strip_prefix("://") else {
                return Err(LinkOpenError::UnsupportedScheme(scheme));
            };
            if rest.is_empty() {
                return Err(LinkOpenError::EmptyTarget);
            }
            Ok(trimmed.to_string())
        }
        other => Err(LinkOpenError::UnsupportedScheme(other.to_string())),
    }
}

/// Resolves a local file path target cleanly against `~` and an optional OSC 7 session `cwd`.
pub fn resolve_local_file_path(raw: &str, cwd: Option<&str>) -> Result<String, LinkOpenError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(LinkOpenError::EmptyTarget);
    }
    if contains_disallowed_control_chars(trimmed) {
        return Err(LinkOpenError::ControlCharactersRejected);
    }
    if trimmed.contains("://") {
        return Err(LinkOpenError::UnsupportedScheme(
            extract_uri_scheme(trimmed).unwrap_or_else(|| "unknown".to_string()),
        ));
    }

    let expanded: PathBuf = if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        if let Some(home) = dirs::home_dir() {
            home.join(rest)
        } else {
            PathBuf::from(trimmed)
        }
    } else if trimmed == "~" {
        dirs::home_dir().unwrap_or_else(|| PathBuf::from(trimmed))
    } else {
        let candidate = Path::new(trimmed);
        let is_windows_drive = trimmed.len() >= 3
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
            && (trimmed.as_bytes()[2] == b'\\' || trimmed.as_bytes()[2] == b'/');
        if candidate.is_absolute() || is_windows_drive {
            candidate.to_path_buf()
        } else if let Some(base) = cwd.map(str::trim).filter(|c| !c.is_empty()) {
            Path::new(base).join(candidate)
        } else {
            candidate.to_path_buf()
        }
    };

    let mut out = expanded.to_string_lossy().into_owned();
    if out.is_empty() {
        return Err(LinkOpenError::EmptyTarget);
    }
    // Prevent leading `-` from being interpreted as an option flag by `open` / `xdg-open`.
    if out.starts_with('-') {
        out.insert_str(0, "./");
    }
    Ok(out)
}

/// Builds a safe, direct-argv OS opener command for `target` without ever invoking a shell.
pub fn build_safe_open_command(
    target: &LinkTarget,
    cwd: Option<&str>,
) -> Result<LinkOpenCommand, LinkOpenError> {
    let resolved_arg = match target {
        LinkTarget::Osc8 { uri, .. } => validate_safe_url(uri)?,
        LinkTarget::Url(url) => validate_safe_url(url)?,
        LinkTarget::FilePath { path, .. } => resolve_local_file_path(path, cwd)?,
    };

    #[cfg(target_os = "macos")]
    {
        Ok(LinkOpenCommand {
            program: "open",
            args: vec![resolved_arg],
        })
    }

    #[cfg(target_os = "windows")]
    {
        // Use `rundll32.exe url.dll,FileProtocolHandler <target>` via direct `CreateProcessW`
        // argv passing — NEVER `cmd /C start`, which would evaluate shell metacharacters.
        Ok(LinkOpenCommand {
            program: "rundll32.exe",
            args: vec!["url.dll,FileProtocolHandler".to_string(), resolved_arg],
        })
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Ok(LinkOpenCommand {
            program: "xdg-open",
            args: vec![resolved_arg],
        })
    }
}

/// Safely opens a validated URL or local file path in the default OS browser or editor/handler.
pub fn open_link_target(target: &LinkTarget, cwd: Option<&str>) -> Result<(), LinkOpenError> {
    let cmd = build_safe_open_command(target, cwd)?;
    Command::new(cmd.program)
        .args(&cmd.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| LinkOpenError::SpawnFailed(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn accepts_safe_url_schemes_and_rejects_dangerous_schemes_and_control_chars() {
        for safe in [
            "https://pawsh.dev/docs?a=1&b=2",
            "http://127.0.0.1:8080/health",
            "HTTPS://EXAMPLE.COM/Path",
            "mailto:ops@pawsh.dev",
            "file:///tmp/report.html",
        ] {
            assert!(
                validate_safe_url(safe).is_ok(),
                "expected safe URL to be accepted: {safe}"
            );
        }

        for dangerous in [
            "",
            "   ",
            "javascript:alert(1)",
            "JAVASCRIPT:void(0)",
            "vbscript:msgbox(1)",
            "data:text/html,<script>alert(1)</script>",
            "cmd://calc.exe",
            "ms-msdt:/id PCWDiagnostic",
            "shell:startup",
            "ftp://example.com/file",
            "https://example.com/foo\nbar",
            "https://example.com/foo\rbar",
            "https://example.com/foo\0bar",
            "https://",
            "mailto:not-an-email",
            "file://",
        ] {
            assert!(
                validate_safe_url(dangerous).is_err(),
                "expected dangerous/malformed URL to be rejected: {dangerous:?}"
            );
        }
    }

    #[test]
    fn build_safe_open_command_never_uses_shell_and_passes_metacharacters_as_literal_arg() {
        let tricky_url = LinkTarget::Url("https://example.com/?a=1&b=$(whoami)|cat;id".to_string());
        let cmd = build_safe_open_command(&tricky_url, None).expect("tricky https url allowed");
        assert!(
            !matches!(
                cmd.program,
                "cmd" | "cmd.exe" | "sh" | "bash" | "powershell" | "pwsh"
            ),
            "opener must never invoke a shell interpreter: {}",
            cmd.program
        );
        assert_eq!(
            cmd.args.last().map(String::as_str),
            Some("https://example.com/?a=1&b=$(whoami)|cat;id")
        );

        let osc8_bad = LinkTarget::Osc8 {
            id: None,
            uri: Arc::from("javascript:alert(1)"),
        };
        assert!(matches!(
            build_safe_open_command(&osc8_bad, None),
            Err(LinkOpenError::UnsupportedScheme(s)) if s == "javascript"
        ));
    }

    #[test]
    fn resolves_relative_file_paths_against_cwd_and_guards_leading_dash() {
        let rel = LinkTarget::FilePath {
            path: "crates/pawsh-app/src/main.rs".to_string(),
            line: Some(42),
            col: Some(10),
        };
        assert_eq!(
            format_link_target(&rel),
            "crates/pawsh-app/src/main.rs:42:10"
        );

        let resolved = resolve_local_file_path("src/lib.rs", Some("/workspace/pawsh"))
            .expect("relative path resolves");
        assert!(resolved.ends_with("lib.rs"));
        assert!(resolved.contains("pawsh"));

        let dash_guarded = resolve_local_file_path("-rf", None).expect("dash guarded");
        assert_eq!(dash_guarded, "./-rf");

        assert_eq!(
            resolve_local_file_path("foo\nbar", None),
            Err(LinkOpenError::ControlCharactersRejected)
        );
    }
}
