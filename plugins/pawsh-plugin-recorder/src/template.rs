//! Safe filename template expansion supporting `{host}`, `{user}`, `{session}`, `{date}`,
//! `{time}`, and `{timestamp}` with strict path-traversal and filesystem sanitization.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use pawsh_core::SessionTarget;
use std::path::{Path, PathBuf};

/// Structured metadata used to render log, recording, and export filename templates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateContext {
    pub host: String,
    pub user: String,
    pub session: String,
    pub timestamp: Timestamp,
}

impl TemplateContext {
    /// Extracts `{host}`, `{user}`, and `{session}` cleanly from a Pawsh [`SessionTarget`].
    pub fn from_target(target: &SessionTarget) -> Self {
        let (host, user) = extract_host_and_user(target);
        let session = target.display_label();
        Self {
            host,
            user,
            session,
            timestamp: Timestamp::now(),
        }
    }

    /// Creates a deterministic context for tests or live previews.
    pub fn new(
        host: impl Into<String>,
        user: impl Into<String>,
        session: impl Into<String>,
        timestamp: Timestamp,
    ) -> Self {
        Self {
            host: host.into(),
            user: user.into(),
            session: session.into(),
            timestamp,
        }
    }
}

/// Renders `template` with `{host}`, `{user}`, `{session}`, `{date}`, `{time}`, `{timestamp}`
/// in the given `tz` timezone, guaranteeing a safe single filename component with zero path
/// separators or `..` traversal segments.
pub fn render_filename_template_in_tz(
    template: &str,
    ctx: &TemplateContext,
    tz: &TimeZone,
    required_ext: Option<&str>,
) -> String {
    let zoned = ctx.timestamp.to_zoned_datetime(tz.clone());
    let dt = zoned.datetime();
    let date = format!("{:04}-{:02}-{:02}", dt.year(), dt.month(), dt.day());
    let time = format!("{:02}-{:02}-{:02}", dt.hour(), dt.minute(), dt.second());
    let ts_compact = format!(
        "{:04}{:02}{:02}_{:02}{:02}{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    );

    let host = sanitize_segment(&ctx.host, "local");
    let user = sanitize_segment(&ctx.user, "user");
    let session = sanitize_segment(&ctx.session, "session");

    let raw = template
        .replace("{host}", &host)
        .replace("{user}", &user)
        .replace("{session}", &session)
        .replace("{date}", &date)
        .replace("{time}", &time)
        .replace("{timestamp}", &ts_compact);

    let mut clean = sanitize_filename(&raw, "pawsh_recording");

    if let Some(ext) = required_ext {
        let dot_ext = if ext.starts_with('.') {
            ext.to_string()
        } else {
            format!(".{ext}")
        };
        if !clean
            .to_ascii_lowercase()
            .ends_with(&dot_ext.to_ascii_lowercase())
        {
            clean.push_str(&dot_ext);
        }
    }
    clean
}

/// Renders `template` using the system local timezone.
pub fn render_filename_template(
    template: &str,
    ctx: &TemplateContext,
    required_ext: Option<&str>,
) -> String {
    render_filename_template_in_tz(template, ctx, &TimeZone::system(), required_ext)
}

/// Resolves a unique output path inside `base_dir` (appending `_2`, `_3`, ... if a file already exists).
pub fn unique_output_path(base_dir: &Path, filename: &str) -> PathBuf {
    let candidate = base_dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(filename);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("recording");
    let ext = path.extension().and_then(|e| e.to_str());
    for n in 2..=10_000u32 {
        let next_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem}_{n}.{e}"),
            _ => format!("{stem}_{n}"),
        };
        let next = base_dir.join(next_name);
        if !next.exists() {
            return next;
        }
    }
    candidate
}

/// Extracts `(host, user)` hints from a [`SessionTarget`] (supporting SSH JSON payloads,
/// `user@host` subtitles, and local shells).
pub fn extract_host_and_user(target: &SessionTarget) -> (String, String) {
    let mut host: Option<String> = None;
    let mut user: Option<String> = None;

    if let Some(obj) = target.payload.as_object() {
        for key in ["host", "hostname", "address"] {
            if let Some(val) = obj.get(key).and_then(|v| v.as_str())
                && !val.trim().is_empty()
            {
                host = Some(val.trim().to_string());
                break;
            }
        }
        for key in ["username", "user"] {
            if let Some(val) = obj.get(key).and_then(|v| v.as_str())
                && !val.trim().is_empty()
            {
                user = Some(val.trim().to_string());
                break;
            }
        }
    }

    if (host.is_none() || user.is_none())
        && let Some(sub) = target.subtitle.as_deref()
        && let Some((u, h_port)) = sub.split_once('@')
    {
        if user.is_none() && !u.trim().is_empty() {
            user = Some(u.trim().to_string());
        }
        if host.is_none() {
            let h = h_port.split(':').next().unwrap_or(h_port).trim();
            if !h.is_empty() {
                host = Some(h.to_string());
            }
        }
    }

    let resolved_host = host.unwrap_or_else(|| {
        if target.is_local() {
            "local".to_string()
        } else {
            target.display_label()
        }
    });
    let resolved_user = user.unwrap_or_else(|| {
        std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "local".to_string())
    });
    (resolved_host, resolved_user)
}

/// Sanitizes a placeholder value so it cannot inject path separators or illegal characters.
pub fn sanitize_segment(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_underscore = false;
    for ch in raw.trim().chars() {
        let allowed = ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.');
        if allowed {
            out.push(ch);
            prev_underscore = false;
        } else if !prev_underscore {
            out.push('_');
            prev_underscore = true;
        }
    }
    let trimmed = out.trim_matches(['_', '.']);
    if trimmed.is_empty() || trimmed.contains("..") {
        fallback.to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

/// Sanitizes an entire rendered filename, guaranteeing no directory traversal or OS-forbidden chars.
fn sanitize_filename(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    while out.contains("..") {
        out = out.replace("..", "_");
    }
    let trimmed = out.trim_matches([' ', '.', '_']);
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.chars().take(180).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_all_placeholders_deterministically_in_utc() {
        // 2026-05-14T09:30:45Z
        let ts: Timestamp = "2026-05-14T09:30:45Z".parse().unwrap();
        let ctx = TemplateContext::new("prod-web-01.example.com", "deploy", "SSH Web", ts);

        let rendered = render_filename_template_in_tz(
            "{user}@{host}_{session}_{date}_{time}_{timestamp}",
            &ctx,
            &TimeZone::UTC,
            Some("cast"),
        );
        assert_eq!(
            rendered,
            "deploy@prod-web-01.example.com_SSH_Web_2026-05-14_09-30-45_20260514_093045.cast"
        );
    }

    #[test]
    fn blocks_path_traversal_and_unsafe_characters_in_templates() {
        let ts: Timestamp = "2026-01-02T03:04:05Z".parse().unwrap();
        let ctx = TemplateContext::new("../../etc/passwd", "root:admin", "a/b\\c*?\"", ts);

        let rendered = render_filename_template_in_tz(
            "../{host}_{user}_{session}",
            &ctx,
            &TimeZone::UTC,
            Some(".log"),
        );
        assert!(!rendered.contains('/'));
        assert!(!rendered.contains('\\'));
        assert!(!rendered.contains(".."));
        assert!(!rendered.contains(':'));
        assert!(
            Path::new(&rendered)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("log"))
        );
    }

    #[test]
    fn extracts_ssh_host_and_user_from_session_target() {
        let target = SessionTarget {
            transport_id: "ssh".to_string(),
            label: "Prod API".to_string(),
            subtitle: Some("ops@api.prod.internal:2222".to_string()),
            icon_path: None,
            color_tag: None,
            env_tag: Some("prod".to_string()),
            payload: serde_json::json!({ "host": "api.prod.internal", "username": "ops" }),
        };
        let (host, user) = extract_host_and_user(&target);
        assert_eq!(host, "api.prod.internal");
        assert_eq!(user, "ops");
    }
}
