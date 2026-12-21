//! Configuration schema, per-host auto-logging policy resolution, and TOML persistence
//! for `pawsh.recorder`.

use pawsh_term::ExportScope;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Default export filename template (extension appended automatically per export format).
pub const DEFAULT_EXPORT_FILENAME_TEMPLATE: &str = "{host}_{date}_{time}";
/// Default asciinema `.cast` filename template.
pub const DEFAULT_CAST_FILENAME_TEMPLATE: &str = "{host}_{timestamp}.cast";
/// Default streaming auto-log filename template.
pub const DEFAULT_LOG_FILENAME_TEMPLATE: &str = "{host}_{date}.log";
/// Default per-session bounded capture ring capacity (`4 MiB`) for on-demand transcript export.
pub const DEFAULT_MAX_CAPTURE_BYTES: usize = 4 * 1024 * 1024;
/// Minimum allowed per-session capture buffer (`64 KiB`).
pub const MIN_CAPTURE_BYTES: usize = 64 * 1024;
/// Maximum allowed per-session capture buffer (`32 MiB`).
pub const MAX_CAPTURE_BYTES: usize = 32 * 1024 * 1024;

/// Configurable default export scope stored in `config.toml`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportScopeConfig {
    #[default]
    All,
    Viewport,
}

impl From<ExportScopeConfig> for ExportScope {
    fn from(value: ExportScopeConfig) -> Self {
        match value {
            ExportScopeConfig::All => Self::All,
            ExportScopeConfig::Viewport => Self::Viewport,
        }
    }
}

/// Output format for real-time streaming disk auto-logging.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoLogFormat {
    #[default]
    PlainText,
    RawAnsi,
}

/// Per-SSH-host (or session label) auto-logging override rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostLogPolicy {
    /// Glob pattern matched case-insensitively against hostname or session label (e.g. `"prod-*"`).
    pub host_pattern: String,
    /// Overrides global `auto_log_all` (`true` forces logging on; `false` excludes matching hosts).
    pub enabled: bool,
    /// Optional per-host override for secret redaction.
    pub redact_secrets: Option<bool>,
    /// Optional per-host log filename template override.
    pub filename_template: Option<String>,
    /// Optional per-host target log directory override.
    pub directory: Option<String>,
}

impl Default for HostLogPolicy {
    fn default() -> Self {
        Self {
            host_pattern: String::new(),
            enabled: true,
            redact_secrets: None,
            filename_template: None,
            directory: None,
        }
    }
}

impl HostLogPolicy {
    pub fn new(host_pattern: impl Into<String>, enabled: bool) -> Self {
        Self {
            host_pattern: host_pattern.into().trim().to_string(),
            enabled,
            redact_secrets: None,
            filename_template: None,
            directory: None,
        }
    }

    /// Returns `true` if `candidate` matches this policy's glob pattern (`*` and `?` wildcards).
    pub fn matches(&self, candidate: &str) -> bool {
        let pat = self.host_pattern.trim();
        if pat.is_empty() {
            return false;
        }
        glob_match_ci(pat, candidate.trim())
    }
}

/// Effective resolved logging decision for a newly opened session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveLogPolicy {
    pub enabled: bool,
    pub redact_secrets: bool,
    pub filename_template: String,
    pub directory: Option<String>,
    pub matched_rule: Option<String>,
}

/// Persisted plugin configuration stored under `[plugins.settings."pawsh.recorder"]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecorderConfig {
    /// Export & recording target directory (`""` falls back to `<home>/Pawsh/recordings` or `<config_root>/recordings`).
    pub export_dir: String,
    /// Filename template (without extension) for one-click `.txt`/`.ans`/`.html` exports.
    pub export_filename_template: String,
    /// Filename template for asciinema v2 `.cast` recordings.
    pub cast_filename_template: String,
    /// Filename template for real-time auto-log files.
    pub log_filename_template: String,
    /// Default buffer scope (`all` vs `viewport`) for one-click exports.
    pub default_export_scope: ExportScopeConfig,
    /// Global real-time auto-logging toggle.
    pub auto_log_all: bool,
    /// Output format for real-time auto-logging (`plain_text` or `raw_ansi`).
    pub auto_log_format: AutoLogFormat,
    /// Whether to prepend `[HH:MM:SS]` to each plain-text auto-logged line.
    pub auto_log_timestamps: bool,
    /// Ordered per-host auto-logging override policies (first match wins).
    pub per_host_policies: Vec<HostLogPolicy>,
    /// Whether to scrub secrets before writing logs or recordings to disk (default: `true`).
    pub redact_secrets: bool,
    /// Optional user-defined regular expressions scrubbed alongside built-in secret patterns.
    pub custom_redaction_patterns: Vec<String>,
    /// Idle time limit in seconds embedded in `.cast` recordings (`None` disables clamping).
    pub idle_time_limit_secs: Option<f64>,
    /// Whether to include `"i"` keyboard input events in `.cast` files (default: `false`).
    pub record_input: bool,
    /// Maximum per-session raw byte buffer retained for on-demand transcript exports.
    pub max_capture_bytes_per_session: usize,
}

impl Default for RecorderConfig {
    fn default() -> Self {
        Self {
            export_dir: String::new(),
            export_filename_template: DEFAULT_EXPORT_FILENAME_TEMPLATE.to_string(),
            cast_filename_template: DEFAULT_CAST_FILENAME_TEMPLATE.to_string(),
            log_filename_template: DEFAULT_LOG_FILENAME_TEMPLATE.to_string(),
            default_export_scope: ExportScopeConfig::All,
            auto_log_all: false,
            auto_log_format: AutoLogFormat::PlainText,
            auto_log_timestamps: true,
            per_host_policies: Vec::new(),
            redact_secrets: true,
            custom_redaction_patterns: Vec::new(),
            idle_time_limit_secs: Some(2.0),
            record_input: false,
            max_capture_bytes_per_session: DEFAULT_MAX_CAPTURE_BYTES,
        }
    }
}

impl RecorderConfig {
    /// Deserializes from an optional plugin TOML table, falling back gracefully to defaults.
    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        let mut cfg = value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default();
        cfg.sanitize();
        cfg
    }

    /// Serializes into a [`toml::Value`] suitable for `HostAction::SavePluginConfig`.
    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }

    /// Clamps numeric settings and ensures templates are never blank.
    pub fn sanitize(&mut self) {
        if self.export_filename_template.trim().is_empty() {
            self.export_filename_template = DEFAULT_EXPORT_FILENAME_TEMPLATE.to_string();
        }
        if self.cast_filename_template.trim().is_empty() {
            self.cast_filename_template = DEFAULT_CAST_FILENAME_TEMPLATE.to_string();
        }
        if self.log_filename_template.trim().is_empty() {
            self.log_filename_template = DEFAULT_LOG_FILENAME_TEMPLATE.to_string();
        }
        self.idle_time_limit_secs = self
            .idle_time_limit_secs
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| v.clamp(0.1, 300.0));
        self.max_capture_bytes_per_session = self
            .max_capture_bytes_per_session
            .clamp(MIN_CAPTURE_BYTES, MAX_CAPTURE_BYTES);
        self.per_host_policies
            .retain(|p| !p.host_pattern.trim().is_empty());
        self.custom_redaction_patterns
            .retain(|p| !p.trim().is_empty());
    }

    /// Resolves the effective export/recordings directory, expanding `~` when present.
    /// Defaults to `<config_root>/recordings` (or `<home>/Pawsh/recordings` if `config_root` is empty).
    pub fn resolved_export_dir(&self, config_root: &Path) -> PathBuf {
        let raw = self.export_dir.trim();
        if !raw.is_empty() {
            return expand_tilde_path(raw);
        }
        if !config_root.as_os_str().is_empty() {
            return config_root.join("recordings");
        }
        if let Some(home) = dirs::home_dir() {
            return home.join("Pawsh").join("recordings");
        }
        PathBuf::from("recordings")
    }

    /// Resolves the effective real-time auto-logging policy for a session given its hostname
    /// and display label. The first matching entry in [`Self::per_host_policies`] overrides the
    /// global [`Self::auto_log_all`] policy.
    pub fn resolve_log_policy(
        &self,
        host: Option<&str>,
        session_label: &str,
    ) -> EffectiveLogPolicy {
        let candidates = [host.unwrap_or(""), session_label];
        for rule in &self.per_host_policies {
            if candidates
                .iter()
                .any(|c| !c.trim().is_empty() && rule.matches(c))
            {
                return EffectiveLogPolicy {
                    enabled: rule.enabled,
                    redact_secrets: rule.redact_secrets.unwrap_or(self.redact_secrets),
                    filename_template: rule
                        .filename_template
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(&self.log_filename_template)
                        .to_string(),
                    directory: rule
                        .directory
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .map(ToString::to_string),
                    matched_rule: Some(rule.host_pattern.clone()),
                };
            }
        }
        EffectiveLogPolicy {
            enabled: self.auto_log_all,
            redact_secrets: self.redact_secrets,
            filename_template: self.log_filename_template.clone(),
            directory: None,
            matched_rule: None,
        }
    }
}

/// Expands a leading `~` or `~/` / `~\` against the user's home directory.
pub fn expand_tilde_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~"
        && let Some(home) = dirs::home_dir()
    {
        return home;
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

/// Case-insensitive glob matching supporting `*` (0+ chars) and `?` (single char).
pub fn glob_match_ci(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_host_policy_overrides_global_auto_log_in_both_directions() {
        let mut cfg = RecorderConfig {
            auto_log_all: false,
            redact_secrets: true,
            ..RecorderConfig::default()
        };
        cfg.per_host_policies.push(HostLogPolicy {
            host_pattern: "prod-*".to_string(),
            enabled: true,
            redact_secrets: Some(true),
            filename_template: Some("audit_{host}_{date}.log".to_string()),
            directory: None,
        });
        cfg.per_host_policies
            .push(HostLogPolicy::new("bastion.internal", true));

        let prod = cfg.resolve_log_policy(Some("prod-db-01"), "prod-db-01");
        assert!(prod.enabled);
        assert!(prod.redact_secrets);
        assert_eq!(prod.filename_template, "audit_{host}_{date}.log");
        assert_eq!(prod.matched_rule.as_deref(), Some("prod-*"));

        let dev = cfg.resolve_log_policy(Some("dev-box"), "dev-box");
        assert!(!dev.enabled);
        assert!(dev.matched_rule.is_none());

        // Flip global auto_log_all ON and exclude local sessions via per-host policy.
        cfg.auto_log_all = true;
        cfg.per_host_policies
            .insert(0, HostLogPolicy::new("local*", false));
        let local = cfg.resolve_log_policy(None, "Local Shell");
        assert!(!local.enabled);
        assert_eq!(local.matched_rule.as_deref(), Some("local*"));
    }

    #[test]
    fn config_roundtrips_through_toml_and_sanitizes_bounds() {
        let mut cfg = RecorderConfig {
            auto_log_all: true,
            auto_log_format: AutoLogFormat::RawAnsi,
            idle_time_limit_secs: Some(3.5),
            per_host_policies: vec![HostLogPolicy::new("*.prod.corp", true)],
            custom_redaction_patterns: vec![r"CORP_KEY_[0-9]+".to_string()],
            ..RecorderConfig::default()
        };
        cfg.sanitize();
        let val = cfg.to_toml();
        let parsed = RecorderConfig::from_toml(Some(&val));
        assert_eq!(parsed, cfg);
    }
}
