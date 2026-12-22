//! Core data models, configuration schema, and low-allocation human-readable formatters
//! for `pawsh.telemetry`.

use crate::i18n::TelemetryKey;
use pawsh_plugin_api::TerminalBarDock;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::time::Duration;

/// Origin of a [`TelemetrySnapshot`]: either the local machine or a connected SSH remote host.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TelemetrySource {
    Local,
    Remote { host: String },
}

impl TelemetrySource {
    /// Returns `true` when this snapshot comes from a remote SSH transport.
    #[inline]
    pub fn is_remote(&self) -> bool {
        matches!(self, Self::Remote { .. })
    }

    /// Short host label when remote.
    #[inline]
    pub fn remote_host(&self) -> Option<&str> {
        match self {
            Self::Local => None,
            Self::Remote { host } => Some(host.as_str()),
        }
    }
}

/// Lifecycle / health state of the active telemetry probe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TelemetryStatus {
    /// Fresh telemetry sample is ready for rendering.
    Ready,
    /// Initial collection or warm-up probe is currently running.
    Collecting,
    /// Remote host lacks supported telemetry endpoints (e.g. restricted network appliance).
    Unsupported,
    /// Temporary transport error or disconnected session.
    Unavailable(String),
}

/// Complete, immutable system telemetry sample rendered in the bar or status strip.
#[derive(Clone, Debug, PartialEq)]
pub struct TelemetrySnapshot {
    pub source: TelemetrySource,
    pub cpu_usage_pct: f32,
    pub cpu_model: String,
    pub cpu_cores: usize,
    pub mem_used_bytes: u64,
    pub mem_total_bytes: u64,
    pub net_rx_bytes_per_sec: u64,
    pub net_tx_bytes_per_sec: u64,
    pub load_avg: Option<(f32, f32, f32)>,
    pub uptime_secs: Option<u64>,
    pub status: TelemetryStatus,
}

impl TelemetrySnapshot {
    /// Creates an initial "collecting" placeholder snapshot for `source`.
    pub fn collecting(source: TelemetrySource) -> Self {
        Self {
            source,
            cpu_usage_pct: 0.0,
            cpu_model: String::new(),
            cpu_cores: 0,
            mem_used_bytes: 0,
            mem_total_bytes: 0,
            net_rx_bytes_per_sec: 0,
            net_tx_bytes_per_sec: 0,
            load_avg: None,
            uptime_secs: None,
            status: TelemetryStatus::Collecting,
        }
    }

    /// Creates an "unsupported" snapshot (stops retrying restricted remote appliances).
    pub fn unsupported(source: TelemetrySource) -> Self {
        Self {
            status: TelemetryStatus::Unsupported,
            ..Self::collecting(source)
        }
    }

    /// Creates a temporary "unavailable" snapshot with a concise reason string.
    pub fn unavailable(source: TelemetrySource, reason: impl Into<String>) -> Self {
        Self {
            status: TelemetryStatus::Unavailable(reason.into()),
            ..Self::collecting(source)
        }
    }

    /// Memory utilization percentage clamped to `0.0..=100.0`.
    #[inline]
    pub fn mem_usage_pct(&self) -> f32 {
        if self.mem_total_bytes == 0 {
            return 0.0;
        }
        #[expect(
            clippy::cast_possible_truncation,
            reason = "memory usage percentage is clamped to [0.0, 100.0] where f32 precision is sufficient"
        )]
        let pct = ((self.mem_used_bytes as f64 / self.mem_total_bytes as f64) * 100.0)
            .clamp(0.0, 100.0) as f32;
        pct
    }

    /// Returns a concise, display-friendly CPU model name stripped of verbose trademark/clock suffixes.
    pub fn short_cpu_model(&self) -> String {
        compact_cpu_model(&self.cpu_model)
    }
}

/// Cleans verbose CPU brand strings such as `"Intel(R) Core(TM) i9-13900K CPU @ 3.00GHz"`
/// into concise labels (`"Intel Core i9-13900K"`).
pub fn compact_cpu_model(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let without_freq = trimmed.split(" @ ").next().unwrap_or(trimmed);
    let mut out = String::with_capacity(without_freq.len().min(48));
    let mut prev_space = false;
    for token in without_freq.split_whitespace() {
        let cleaned = token
            .replace("(R)", "")
            .replace("(TM)", "")
            .replace("(tm)", "")
            .replace("(r)", "");
        let piece = cleaned.trim();
        if piece.is_empty()
            || piece.eq_ignore_ascii_case("CPU")
            || piece.eq_ignore_ascii_case("Processor")
            || piece.eq_ignore_ascii_case("with")
            || piece.eq_ignore_ascii_case("Radeon")
            || piece.eq_ignore_ascii_case("Graphics")
        {
            if piece.eq_ignore_ascii_case("with") {
                break;
            }
            continue;
        }
        if prev_space {
            out.push(' ');
        }
        out.push_str(piece);
        prev_space = true;
    }
    if out.chars().count() > 34 {
        let mut truncated: String = out.chars().take(33).collect();
        truncated.push('…');
        truncated
    } else {
        out
    }
}

/// Dock position of the telemetry UI in the workspace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(
    clippy::enum_variant_names,
    reason = "public serde enum whose variant names match UI and config terminology"
)]
pub enum TelemetryPosition {
    #[default]
    TopBar,
    BottomBar,
    StatusBar,
}

impl TelemetryPosition {
    pub const ALL: [Self; 3] = [Self::TopBar, Self::BottomBar, Self::StatusBar];

    /// Cycles to the next dock position (`TopBar -> BottomBar -> StatusBar -> TopBar`).
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::TopBar => Self::BottomBar,
            Self::BottomBar => Self::StatusBar,
            Self::StatusBar => Self::TopBar,
        }
    }

    /// Maps bar positions to [`TerminalBarDock`]; returns `None` for [`Self::StatusBar`].
    #[inline]
    pub const fn as_dock(self) -> Option<TerminalBarDock> {
        match self {
            Self::TopBar => Some(TerminalBarDock::Top),
            Self::BottomBar => Some(TerminalBarDock::Bottom),
            Self::StatusBar => None,
        }
    }

    /// Typed translation key under the `"telemetry"` i18n namespace.
    #[inline]
    pub const fn message_key(self) -> TelemetryKey {
        match self {
            Self::TopBar => TelemetryKey::PositionTopBar,
            Self::BottomBar => TelemetryKey::PositionBottomBar,
            Self::StatusBar => TelemetryKey::PositionStatusBar,
        }
    }

    /// Translation key under the `"telemetry"` i18n namespace.
    #[inline]
    pub const fn i18n_key(self) -> &'static str {
        self.message_key().key()
    }
}

/// Visual layout density and presentation style of the telemetry bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelemetryStyle {
    Compact,
    #[default]
    Bars,
    Detailed,
    Minimal,
}

impl TelemetryStyle {
    pub const ALL: [Self; 4] = [Self::Compact, Self::Bars, Self::Detailed, Self::Minimal];

    /// Cycles through styles (`Compact -> Bars -> Detailed -> Minimal -> Compact`).
    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Compact => Self::Bars,
            Self::Bars => Self::Detailed,
            Self::Detailed => Self::Minimal,
            Self::Minimal => Self::Compact,
        }
    }

    /// Typed translation key under the `"telemetry"` i18n namespace.
    #[inline]
    pub const fn message_key(self) -> TelemetryKey {
        match self {
            Self::Compact => TelemetryKey::StyleCompact,
            Self::Bars => TelemetryKey::StyleBars,
            Self::Detailed => TelemetryKey::StyleDetailed,
            Self::Minimal => TelemetryKey::StyleMinimal,
        }
    }

    /// Translation key under the `"telemetry"` i18n namespace.
    #[inline]
    pub const fn i18n_key(self) -> &'static str {
        self.message_key().key()
    }
}

const fn default_true() -> bool {
    true
}

const fn default_refresh_secs() -> u64 {
    2
}

/// Persisted configuration stored under `[plugins.settings."pawsh.telemetry"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetryConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub position: TelemetryPosition,
    pub style: TelemetryStyle,
    #[serde(default = "default_refresh_secs")]
    pub refresh_interval_secs: u64,
    #[serde(default = "default_true")]
    pub show_cpu: bool,
    #[serde(default = "default_true")]
    pub show_mem: bool,
    #[serde(default = "default_true")]
    pub show_net: bool,
    #[serde(default = "default_true")]
    pub show_cpu_model: bool,
    #[serde(default = "default_true")]
    pub show_load_uptime: bool,
    #[serde(default = "default_true")]
    pub remote_enabled: bool,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            position: TelemetryPosition::TopBar,
            style: TelemetryStyle::Bars,
            refresh_interval_secs: default_refresh_secs(),
            show_cpu: true,
            show_mem: true,
            show_net: true,
            show_cpu_model: true,
            show_load_uptime: true,
            remote_enabled: true,
        }
    }
}

impl TelemetryConfig {
    pub const MIN_REFRESH_SECS: u64 = 1;
    pub const MAX_REFRESH_SECS: u64 = 10;
    pub const REFRESH_PRESETS: [u64; 3] = [1, 2, 5];

    /// Clamps numeric fields into safe operating ranges.
    pub fn clamped(&self) -> Self {
        Self {
            refresh_interval_secs: self
                .refresh_interval_secs
                .clamp(Self::MIN_REFRESH_SECS, Self::MAX_REFRESH_SECS),
            ..self.clone()
        }
    }

    /// Parses a plugin-scoped TOML table into [`TelemetryConfig`], falling back to defaults.
    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        let Some(value) = raw else {
            return Self::default();
        };
        match value.clone().try_into::<Self>() {
            Ok(cfg) => cfg.clamped(),
            Err(err) => {
                tracing::warn!(?err, "invalid pawsh.telemetry config; using defaults");
                Self::default()
            }
        }
    }

    /// Serializes this configuration into a [`toml::Value`] for `HostAction::SavePluginConfig`.
    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self.clamped())
            .unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }

    /// Returns the clamped sampling interval as a [`Duration`].
    #[inline]
    pub fn refresh_duration(&self) -> Duration {
        Duration::from_secs(
            self.refresh_interval_secs
                .clamp(Self::MIN_REFRESH_SECS, Self::MAX_REFRESH_SECS),
        )
    }
}

// ---------------------------------------------------------------------------
// Low-Allocation Human-Readable Formatters
// ---------------------------------------------------------------------------

const KIB: f64 = 1024.0;
const MIB: f64 = 1024.0 * 1024.0;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const TIB: f64 = 1024.0 * 1024.0 * 1024.0 * 1024.0;

/// Appends a compact binary byte size (e.g. `"512B"`, `"12.4K"`, `"8.2G"`) into `out`.
pub fn format_bytes_into(bytes: u64, out: &mut String) {
    let b = bytes as f64;
    if bytes < 1024 {
        let _ = write!(out, "{bytes}B");
    } else if b < MIB {
        write_scaled(b / KIB, 'K', out);
    } else if b < GIB {
        write_scaled(b / MIB, 'M', out);
    } else if b < TIB {
        write_scaled(b / GIB, 'G', out);
    } else {
        write_scaled(b / TIB, 'T', out);
    }
}

/// Formats a byte count into a compact human-readable string (`"8.2G"`, `"512M"`, `"0B"`).
#[inline]
pub fn format_bytes(bytes: u64) -> String {
    let mut s = String::with_capacity(8);
    format_bytes_into(bytes, &mut s);
    s
}

/// Formats a `used/total` memory pair cleanly (e.g. `"8.2/16G"` when both share a unit, or
/// `"512M/2.0G"` when units differ).
pub fn format_mem_pair(used: u64, total: u64) -> String {
    let mut out = String::with_capacity(14);
    format_mem_pair_into(used, total, &mut out);
    out
}

/// Appends a `used/total` memory pair directly into `out`.
pub fn format_mem_pair_into(used: u64, total: u64, out: &mut String) {
    if total == 0 {
        out.push_str("--");
        return;
    }
    let total_f = total as f64;
    let used_f = used as f64;

    if total_f >= GIB && used_f >= GIB * 0.1 {
        write_number(used_f / GIB, out);
        out.push('/');
        write_scaled(total_f / GIB, 'G', out);
    } else if (MIB..GIB).contains(&total_f) {
        write_number(used_f / MIB, out);
        out.push('/');
        write_scaled(total_f / MIB, 'M', out);
    } else {
        format_bytes_into(used, out);
        out.push('/');
        format_bytes_into(total, out);
    }
}

/// Appends a network throughput rate (e.g. `"0 B/s"`, `"340 K/s"`, `"1.2 M/s"`) into `out`.
pub fn format_rate_into(bytes_per_sec: u64, out: &mut String) {
    let b = bytes_per_sec as f64;
    if bytes_per_sec < 1024 {
        let _ = write!(out, "{bytes_per_sec} B/s");
    } else if b < MIB {
        write_scaled_suffix(b / KIB, " K/s", out);
    } else if b < GIB {
        write_scaled_suffix(b / MIB, " M/s", out);
    } else {
        write_scaled_suffix(b / GIB, " G/s", out);
    }
}

/// Formats a network throughput rate (`"1.2 M/s"`, `"340 K/s"`, `"0 B/s"`).
#[inline]
pub fn format_rate(bytes_per_sec: u64) -> String {
    let mut s = String::with_capacity(10);
    format_rate_into(bytes_per_sec, &mut s);
    s
}

/// Compact network rate without `"/s"` suffix for tight inline pills (`"1.2M"`, `"340K"`, `"0B"`).
#[inline]
pub fn format_rate_compact(bytes_per_sec: u64) -> String {
    format_bytes(bytes_per_sec)
}

/// Appends a concise human-readable uptime (`"45s"`, `"12m"`, `"3h 24m"`, `"14d 6h"`) into `out`.
pub fn format_uptime_into(secs: u64, out: &mut String) {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let mins = (secs % 3_600) / 60;
    let rem_secs = secs % 60;

    if days > 0 {
        let _ = write!(out, "{days}d {hours}h");
    } else if hours > 0 {
        let _ = write!(out, "{hours}h {mins}m");
    } else if mins > 0 {
        let _ = write!(out, "{mins}m");
    } else {
        let _ = write!(out, "{rem_secs}s");
    }
}

/// Formats a duration in seconds into a concise uptime string (`"14d 6h"`, `"3h 24m"`, `"45s"`).
#[inline]
pub fn format_uptime(secs: u64) -> String {
    let mut s = String::with_capacity(10);
    format_uptime_into(secs, &mut s);
    s
}

#[inline]
fn write_number(val: f64, out: &mut String) {
    if val >= 99.95 {
        let _ = write!(out, "{val:.0}");
    } else if val >= 9.95 {
        // Show clean integer if very close to whole number (e.g. 16.0 -> "16"), else 1 decimal
        let rounded = val.round();
        if (val - rounded).abs() < 0.05 {
            let _ = write!(out, "{rounded:.0}");
        } else {
            let _ = write!(out, "{val:.1}");
        }
    } else {
        let _ = write!(out, "{val:.1}");
    }
}

#[inline]
fn write_scaled(val: f64, unit: char, out: &mut String) {
    write_number(val, out);
    out.push(unit);
}

#[inline]
fn write_scaled_suffix(val: f64, suffix: &str, out: &mut String) {
    write_number(val, out);
    out.push_str(suffix);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatters_render_expected_human_readable_strings() {
        assert_eq!(format_bytes(0), "0B");
        assert_eq!(format_bytes(512), "512B");
        assert_eq!(format_bytes(1_536), "1.5K");
        assert_eq!(format_bytes(340 * 1024), "340K");
        assert_eq!(format_bytes(1024 * 1024 * 256), "256M");
        assert_eq!(format_bytes(16 * 1024 * 1024 * 1024), "16G");

        assert_eq!(
            format_mem_pair(82 * (1024 * 1024 * 1024) / 10, 16 * 1024 * 1024 * 1024),
            "8.2/16G"
        );
        assert_eq!(format_mem_pair(0, 0), "--");

        assert_eq!(format_rate(0), "0 B/s");
        assert_eq!(format_rate(512), "512 B/s");
        assert_eq!(format_rate(340 * 1024), "340 K/s");
        assert_eq!(format_rate(12 * (1024 * 1024) / 10), "1.2 M/s");

        assert_eq!(format_uptime(45), "45s");
        assert_eq!(format_uptime(12 * 60 + 5), "12m");
        assert_eq!(format_uptime(3 * 3600 + 24 * 60), "3h 24m");
        assert_eq!(format_uptime(14 * 86_400 + 6 * 3600 + 12), "14d 6h");
    }

    #[test]
    fn compact_cpu_model_strips_noise_cleanly() {
        assert_eq!(
            compact_cpu_model("Intel(R) Core(TM) i9-13900K CPU @ 3.00GHz"),
            "Intel Core i9-13900K"
        );
        assert_eq!(
            compact_cpu_model("AMD Ryzen 9 7950X 16-Core Processor"),
            "AMD Ryzen 9 7950X 16-Core"
        );
        assert_eq!(compact_cpu_model("Apple M3 Max"), "Apple M3 Max");
    }

    #[test]
    fn telemetry_config_serde_roundtrips_and_clamps() {
        let cfg = TelemetryConfig {
            enabled: true,
            position: TelemetryPosition::BottomBar,
            style: TelemetryStyle::Detailed,
            refresh_interval_secs: 5,
            show_cpu: true,
            show_mem: false,
            show_net: true,
            show_cpu_model: true,
            show_load_uptime: false,
            remote_enabled: true,
        };
        let toml_val = cfg.to_toml();
        let parsed = TelemetryConfig::from_toml(Some(&toml_val));
        assert_eq!(parsed, cfg);

        // Out-of-range refresh interval clamps cleanly
        let extreme: toml::Value = toml::from_str(
            r#"
            position = "status_bar"
            style = "minimal"
            refresh_interval_secs = 999
            "#,
        )
        .unwrap();
        let clamped = TelemetryConfig::from_toml(Some(&extreme));
        assert_eq!(clamped.position, TelemetryPosition::StatusBar);
        assert_eq!(clamped.style, TelemetryStyle::Minimal);
        assert_eq!(
            clamped.refresh_interval_secs,
            TelemetryConfig::MAX_REFRESH_SECS
        );
        assert!(clamped.enabled);
    }

    #[test]
    fn position_and_style_cycle_cleanly() {
        let mut p = TelemetryPosition::TopBar;
        p = p.next();
        assert_eq!(p, TelemetryPosition::BottomBar);
        p = p.next();
        assert_eq!(p, TelemetryPosition::StatusBar);
        p = p.next();
        assert_eq!(p, TelemetryPosition::TopBar);

        let mut s = TelemetryStyle::Compact;
        s = s.next();
        assert_eq!(s, TelemetryStyle::Bars);
        s = s.next();
        assert_eq!(s, TelemetryStyle::Detailed);
        s = s.next();
        assert_eq!(s, TelemetryStyle::Minimal);
        s = s.next();
        assert_eq!(s, TelemetryStyle::Compact);
    }
}
