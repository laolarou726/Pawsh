//! Environment matching rules, curated presets, glob/host matcher, and configuration schema
//! for `pawsh.env_isolation`.

use pawsh_core::{EnvironmentVisualStyle, RgbColor, SessionTarget};
use pawsh_ui::components::TextEditState;
use serde::{Deserialize, Serialize};

const fn default_true() -> bool {
    true
}

const fn default_opacity_scale() -> f32 {
    1.0
}

/// Curated accent color swatches offered in the Environment Isolation settings editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnvColorSwatch {
    pub id: &'static str,
    pub label: &'static str,
    pub titlebar_tint: RgbColor,
    pub border_color: RgbColor,
    pub tab_accent: RgbColor,
}

pub const COLOR_SWATCHES: &[EnvColorSwatch] = &[
    EnvColorSwatch {
        id: "crimson",
        label: "Crimson",
        titlebar_tint: RgbColor::from_u32(0xDC2626),
        border_color: RgbColor::from_u32(0xEF4444),
        tab_accent: RgbColor::from_u32(0xF87171),
    },
    EnvColorSwatch {
        id: "amber",
        label: "Amber",
        titlebar_tint: RgbColor::from_u32(0xD97706),
        border_color: RgbColor::from_u32(0xF59E0B),
        tab_accent: RgbColor::from_u32(0xFBBF24),
    },
    EnvColorSwatch {
        id: "emerald",
        label: "Emerald",
        titlebar_tint: RgbColor::from_u32(0x059669),
        border_color: RgbColor::from_u32(0x10B981),
        tab_accent: RgbColor::from_u32(0x34D399),
    },
    EnvColorSwatch {
        id: "sky",
        label: "Sky",
        titlebar_tint: RgbColor::from_u32(0x0284C7),
        border_color: RgbColor::from_u32(0x38BDF8),
        tab_accent: RgbColor::from_u32(0x7DD3FC),
    },
    EnvColorSwatch {
        id: "violet",
        label: "Violet",
        titlebar_tint: RgbColor::from_u32(0x7C3AED),
        border_color: RgbColor::from_u32(0x8B5CF6),
        tab_accent: RgbColor::from_u32(0xA78BFA),
    },
    EnvColorSwatch {
        id: "rose",
        label: "Rose",
        titlebar_tint: RgbColor::from_u32(0xE11D48),
        border_color: RgbColor::from_u32(0xF43F5E),
        tab_accent: RgbColor::from_u32(0xFB7185),
    },
    EnvColorSwatch {
        id: "cyan",
        label: "Cyan",
        titlebar_tint: RgbColor::from_u32(0x0891B2),
        border_color: RgbColor::from_u32(0x06B6D4),
        tab_accent: RgbColor::from_u32(0x22D3EE),
    },
];

/// Single ordered environment isolation rule combining tag aliases, host glob patterns, and visual style.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvironmentRule {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub builtin: bool,
    /// Explicit `SessionTarget.env_tag` values matched first (exact case-insensitive).
    pub tag_aliases: Vec<String>,
    /// Case-insensitive glob (`*`, `?`) or hostname/label patterns matched when `env_tag` is absent.
    pub host_patterns: Vec<String>,
    pub style: EnvironmentVisualStyle,
}

impl Default for EnvironmentRule {
    fn default() -> Self {
        Self::custom(1)
    }
}

impl EnvironmentRule {
    /// Creates a new editable custom environment rule.
    pub fn custom(seq: usize) -> Self {
        let swatch = COLOR_SWATCHES[seq % COLOR_SWATCHES.len()];
        let id = format!("custom-{seq}");
        let label = format!("ENV-{seq}");
        Self {
            id: id.clone(),
            name: format!("Custom Env {seq}"),
            enabled: true,
            builtin: false,
            tag_aliases: vec![id.clone()],
            host_patterns: vec![format!("*{id}*")],
            style: EnvironmentVisualStyle {
                id,
                label: label.clone(),
                titlebar_tint: Some(swatch.titlebar_tint),
                titlebar_tint_alpha: 0.18,
                border_color: Some(swatch.border_color),
                border_width_px: 1.5,
                watermark_text: Some(label),
                watermark_opacity: 0.04,
                tab_accent: Some(swatch.tab_accent),
                require_broadcast_confirm: false,
            },
        }
    }

    /// Returns the 5 curated built-in rules (`Prod`, `Staging`, `Dev`, `Testing`, `Sandbox`).
    pub fn builtin_defaults() -> Vec<Self> {
        let testing_style = EnvironmentVisualStyle {
            id: "testing".to_string(),
            label: "TESTING".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0x0284C7)),
            titlebar_tint_alpha: 0.16,
            border_color: Some(RgbColor::from_u32(0x38BDF8)),
            border_width_px: 1.25,
            watermark_text: Some("TESTING".to_string()),
            watermark_opacity: 0.04,
            tab_accent: Some(RgbColor::from_u32(0x7DD3FC)),
            require_broadcast_confirm: false,
        };
        let sandbox_style = EnvironmentVisualStyle {
            id: "sandbox".to_string(),
            label: "SANDBOX".to_string(),
            titlebar_tint: Some(RgbColor::from_u32(0x7C3AED)),
            titlebar_tint_alpha: 0.16,
            border_color: Some(RgbColor::from_u32(0x8B5CF6)),
            border_width_px: 1.25,
            watermark_text: Some("SANDBOX".to_string()),
            watermark_opacity: 0.04,
            tab_accent: Some(RgbColor::from_u32(0xA78BFA)),
            require_broadcast_confirm: false,
        };

        vec![
            Self {
                id: "prod".to_string(),
                name: "Production".to_string(),
                enabled: true,
                builtin: true,
                tag_aliases: vec![
                    "prod".to_string(),
                    "production".to_string(),
                    "prd".to_string(),
                ],
                host_patterns: vec![
                    "*.prod.*".to_string(),
                    "*.prod".to_string(),
                    "prod-*".to_string(),
                    "*-prod".to_string(),
                    "*-prod-*".to_string(),
                    "*production*".to_string(),
                ],
                style: EnvironmentVisualStyle::prod(),
            },
            Self {
                id: "staging".to_string(),
                name: "Staging".to_string(),
                enabled: true,
                builtin: true,
                tag_aliases: vec![
                    "staging".to_string(),
                    "stage".to_string(),
                    "stg".to_string(),
                ],
                host_patterns: vec![
                    "*.staging.*".to_string(),
                    "*.stg.*".to_string(),
                    "staging-*".to_string(),
                    "stg-*".to_string(),
                    "*-staging".to_string(),
                    "*-stg".to_string(),
                ],
                style: EnvironmentVisualStyle::staging(),
            },
            Self {
                id: "dev".to_string(),
                name: "Development".to_string(),
                enabled: true,
                builtin: true,
                tag_aliases: vec!["dev".to_string(), "development".to_string()],
                host_patterns: vec![
                    "*.dev.*".to_string(),
                    "dev-*".to_string(),
                    "*-dev".to_string(),
                    "*-dev-*".to_string(),
                ],
                style: EnvironmentVisualStyle::dev(),
            },
            Self {
                id: "testing".to_string(),
                name: "Testing / QA".to_string(),
                enabled: true,
                builtin: true,
                tag_aliases: vec!["testing".to_string(), "test".to_string(), "qa".to_string()],
                host_patterns: vec![
                    "*.qa.*".to_string(),
                    "*.test.*".to_string(),
                    "qa-*".to_string(),
                    "test-*".to_string(),
                    "*-qa".to_string(),
                    "*-test".to_string(),
                ],
                style: testing_style,
            },
            Self {
                id: "sandbox".to_string(),
                name: "Sandbox".to_string(),
                enabled: true,
                builtin: true,
                tag_aliases: vec!["sandbox".to_string(), "sbx".to_string(), "lab".to_string()],
                host_patterns: vec![
                    "*.sandbox.*".to_string(),
                    "*.sbx.*".to_string(),
                    "sandbox-*".to_string(),
                    "sbx-*".to_string(),
                    "lab-*".to_string(),
                ],
                style: sandbox_style,
            },
        ]
    }

    /// Applies a curated [`EnvColorSwatch`] onto this rule's style.
    pub fn apply_swatch(&mut self, swatch: EnvColorSwatch) {
        self.style.titlebar_tint = Some(swatch.titlebar_tint);
        self.style.border_color = Some(swatch.border_color);
        self.style.tab_accent = Some(swatch.tab_accent);
    }

    pub fn matches_explicit_tag(&self, tag: &str) -> bool {
        let needle = tag.trim();
        if needle.is_empty() {
            return false;
        }
        self.id.eq_ignore_ascii_case(needle)
            || self
                .tag_aliases
                .iter()
                .any(|alias| alias.trim().eq_ignore_ascii_case(needle))
    }

    pub fn matches_candidates(&self, candidates: &[String]) -> bool {
        for pattern in &self.host_patterns {
            let pat = pattern.trim();
            if pat.is_empty() {
                continue;
            }
            for cand in candidates {
                if match_pattern(pat, cand) {
                    return true;
                }
            }
        }
        false
    }
}

/// Persisted configuration stored under `[plugins.settings."pawsh.env_isolation"]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvIsolationConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub enable_titlebar_tint: bool,
    #[serde(default = "default_true")]
    pub enable_border_highlight: bool,
    #[serde(default = "default_true")]
    pub enable_watermark: bool,
    #[serde(default = "default_opacity_scale")]
    pub watermark_opacity_scale: f32,
    #[serde(default = "default_true")]
    pub enable_tab_accent: bool,
    #[serde(default = "default_true")]
    pub enable_pane_badge: bool,
    #[serde(default = "EnvironmentRule::builtin_defaults")]
    pub rules: Vec<EnvironmentRule>,
}

impl Default for EnvIsolationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            enable_titlebar_tint: true,
            enable_border_highlight: true,
            enable_watermark: true,
            watermark_opacity_scale: 1.0,
            enable_tab_accent: true,
            enable_pane_badge: true,
            rules: EnvironmentRule::builtin_defaults(),
        }
    }
}

impl EnvIsolationConfig {
    pub const MIN_WATERMARK_SCALE: f32 = 0.25;
    pub const MAX_WATERMARK_SCALE: f32 = 2.0;

    pub fn clamped(&self) -> Self {
        let mut next = self.clone();
        next.watermark_opacity_scale = if self.watermark_opacity_scale.is_finite() {
            self.watermark_opacity_scale
                .clamp(Self::MIN_WATERMARK_SCALE, Self::MAX_WATERMARK_SCALE)
        } else {
            1.0
        };
        for rule in &mut next.rules {
            rule.style = rule.style.clamped();
        }
        next
    }

    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
            .clamped()
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self.clamped())
            .unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }

    /// Resolves the effective [`EnvironmentVisualStyle`] for `target`, honoring:
    /// 1. Explicit per-host JSON metadata in `target.payload["environment"]` (including custom
    ///    SSH environments and per-host top-bar / border / watermark overrides).
    /// 2. Explicit `target.env_tag` matched against configured rules (respecting disabled rules!).
    /// 3. Ordered `host_patterns` matched against `target.label`, `target.transport_id`, and host
    ///    fields extracted from `target.payload`.
    /// 4. Master layer toggles (`enable_titlebar_tint`, `enable_border_highlight`,
    ///    `enable_watermark`, `watermark_opacity_scale`, `enable_tab_accent`).
    pub fn resolve_target(&self, target: &SessionTarget) -> Option<EnvironmentVisualStyle> {
        if !self.enabled {
            return None;
        }

        // Pass 1: per-host `target.payload["environment"]` metadata (e.g. `SshProfile.environment`).
        if let Some(env_obj) = target
            .payload
            .get("environment")
            .and_then(|v| v.as_object())
        {
            if env_obj.get("enabled").and_then(serde_json::Value::as_bool) == Some(false) {
                return None;
            }
            if let Some(style) =
                self.resolve_payload_environment(env_obj, target.env_tag.as_deref())
            {
                return Some(self.apply_layer_toggles(&style));
            }
            // If an explicit matching rule was disabled by the user, do not fall back to preset.
            return None;
        }

        // Pass 2: explicit `target.env_tag`
        if let Some(tag) = target
            .env_tag
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(rule) = self.rules.iter().find(|r| r.matches_explicit_tag(tag)) {
                return rule.enabled.then(|| self.apply_layer_toggles(&rule.style));
            }
            if let Some(preset) = EnvironmentVisualStyle::preset(tag) {
                return Some(self.apply_layer_toggles(&preset));
            }
        }

        // Pass 3: ordered host / label / payload pattern rules
        let candidates = extract_target_candidates(target);
        for rule in &self.rules {
            if rule.enabled && rule.matches_candidates(&candidates) {
                return Some(self.apply_layer_toggles(&rule.style));
            }
        }

        None
    }

    fn resolve_payload_environment(
        &self,
        env_obj: &serde_json::Map<String, serde_json::Value>,
        fallback_tag: Option<&str>,
    ) -> Option<EnvironmentVisualStyle> {
        let preset_slug = parse_payload_preset_slug(env_obj.get("preset")).or_else(|| {
            fallback_tag
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })?;

        // Check if a configured rule matches this environment tag/preset slug.
        let mut style = if let Some(rule) = self
            .rules
            .iter()
            .find(|r| r.matches_explicit_tag(&preset_slug))
        {
            if !rule.enabled {
                return None;
            }
            rule.style.clone()
        } else if let Some(preset) = EnvironmentVisualStyle::preset(&preset_slug) {
            preset
        } else {
            let label = env_obj
                .get("label")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&preset_slug)
                .to_ascii_uppercase();
            EnvironmentVisualStyle {
                id: preset_slug.to_ascii_lowercase(),
                label: label.clone(),
                watermark_text: Some(label),
                ..EnvironmentVisualStyle::dev()
            }
        };

        // Apply per-host explicit overrides from SSH Host Editor (`SshEnvironmentTag`).
        if let Some(label) = env_obj
            .get("label")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            style.label = label.to_string();
        }

        let explicit_top = env_obj
            .get("top_bar_color")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|hex| pawsh_core::parse_hex_color(hex).ok());
        if let Some(rgb) = explicit_top {
            style.titlebar_tint = Some(rgb);
            style.tab_accent = Some(rgb);
        }

        let explicit_border = env_obj
            .get("border_accent_color")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|hex| pawsh_core::parse_hex_color(hex).ok());
        if let Some(rgb) = explicit_border {
            style.border_color = Some(rgb);
        } else if let Some(rgb) = explicit_top {
            style.border_color = Some(rgb);
        }

        if let Some(wm_val) = env_obj.get("watermark_text") {
            match wm_val.as_str() {
                Some(s) => {
                    let trimmed = s.trim();
                    style.watermark_text = (!trimmed.is_empty()).then(|| trimmed.to_string());
                }
                None if wm_val.is_null() => {
                    style.watermark_text = None;
                }
                _ => {}
            }
        }

        if let Some(pct) = env_obj
            .get("watermark_opacity_pct")
            .and_then(serde_json::Value::as_u64)
        {
            style.watermark_opacity = (pct.min(35) as f32) / 100.0;
        }

        Some(style.clamped())
    }

    fn apply_layer_toggles(&self, raw: &EnvironmentVisualStyle) -> EnvironmentVisualStyle {
        let mut style = raw.clamped();
        if !self.enable_titlebar_tint {
            style.titlebar_tint = None;
            style.titlebar_tint_alpha = 0.0;
        }
        if !self.enable_border_highlight {
            style.border_color = None;
            style.border_width_px = 0.0;
        }
        if self.enable_watermark {
            style.watermark_opacity *= self.watermark_opacity_scale;
        } else {
            style.watermark_text = None;
            style.watermark_opacity = 0.0;
        }
        if !self.enable_tab_accent {
            style.tab_accent = None;
        }
        style.clamped()
    }
}

/// Parses `SshEnvironmentTag.preset` serialized as either a snake_case string
/// (`"production"`, `"staging"`, `"development"`, `"testing"`, `"sandbox"`) or an
/// externally-tagged custom variant (`{ "custom": "Canary" }`).
fn parse_payload_preset_slug(val: Option<&serde_json::Value>) -> Option<String> {
    let v = val?;
    if let Some(s) = v.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        return Some(match trimmed.to_ascii_lowercase().as_str() {
            "production" | "prod" | "prd" => "prod".to_string(),
            "staging" | "stage" | "stg" => "staging".to_string(),
            "development" | "dev" => "dev".to_string(),
            "testing" | "test" | "qa" => "testing".to_string(),
            "sandbox" | "sbx" | "lab" => "sandbox".to_string(),
            other => other.to_string(),
        });
    }
    if let Some(obj) = v.as_object()
        && let Some(custom) = obj.get("custom").and_then(|c| c.as_str())
    {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// Extracts searchable strings (`label`, `subtitle`, `transport_id`, and host/URI fields in
/// `payload`) from a [`SessionTarget`].
pub fn extract_target_candidates(target: &SessionTarget) -> Vec<String> {
    let mut out = Vec::with_capacity(8);
    if !target.label.trim().is_empty() {
        out.push(target.label.trim().to_string());
    }
    if let Some(sub) = target
        .subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.push(sub.to_string());
        // Also expose the hostname portion of `user@host[:port]` subtitles cleanly
        if let Some((_, host_part)) = sub.split_once('@') {
            let host = host_part.split(':').next().unwrap_or(host_part).trim();
            if !host.is_empty() {
                out.push(host.to_string());
            }
        }
    }
    if !target.transport_id.trim().is_empty() {
        out.push(target.transport_id.trim().to_string());
    }
    collect_payload_strings(&target.payload, &mut out);
    out
}

fn collect_payload_strings(value: &serde_json::Value, out: &mut Vec<String>) {
    let Some(obj) = value.as_object() else {
        return;
    };
    for key in [
        "host",
        "hostname",
        "address",
        "uri",
        "name",
        "jump_host",
        "env_tag",
    ] {
        if let Some(val) = obj.get(key).and_then(|v| v.as_str()) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
        }
    }
    if let Some(nested) = obj.get("profile").or_else(|| obj.get("target")) {
        collect_payload_strings(nested, out);
    }
}

/// Case-insensitive wildcard glob matcher (`*` matches 0+ chars, `?` matches 1 char).
///
/// Patterns without `*` or `?` match either the full string or a separator-delimited token
/// (or substring inside a hostname/label) cleanly.
pub fn match_pattern(pattern: &str, text: &str) -> bool {
    let pat = pattern.trim().to_ascii_lowercase();
    let txt = text.trim().to_ascii_lowercase();
    if pat.is_empty() || txt.is_empty() {
        return false;
    }
    if !pat.contains('*') && !pat.contains('?') {
        return txt == pat
            || txt
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|tok| tok == pat);
    }
    glob_match_bytes(pat.as_bytes(), txt.as_bytes())
}

/// Iterative O(N*M) worst-case / O(N) typical zero-allocation wildcard matcher (`*`, `?`).
fn glob_match_bytes(pat: &[u8], txt: &[u8]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < txt.len() {
        if pi < pat.len() && (pat[pi] == b'?' || pat[pi] == txt[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == b'*' {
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

    while pi < pat.len() && pat[pi] == b'*' {
        pi += 1;
    }
    pi == pat.len()
}

/// Parses a comma-separated list of aliases or patterns into trimmed non-empty strings.
pub fn parse_csv_list(raw: &str) -> Vec<String> {
    raw.split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

/// Editable text field focus target inside the Environment Isolation settings tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditField {
    Name,
    BadgeLabel,
    TagAliases,
    HostPatterns,
}

/// Active inline rule editor state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleEditorState {
    pub rule_id: String,
    pub focused_field: EditField,
    pub name_edit: TextEditState,
    pub badge_edit: TextEditState,
    pub tags_edit: TextEditState,
    pub patterns_edit: TextEditState,
}

impl RuleEditorState {
    pub fn from_rule(rule: &EnvironmentRule) -> Self {
        Self {
            rule_id: rule.id.clone(),
            focused_field: EditField::Name,
            name_edit: TextEditState::new(rule.name.clone()),
            badge_edit: TextEditState::new(rule.style.label.clone()),
            tags_edit: TextEditState::new(rule.tag_aliases.join(", ")),
            patterns_edit: TextEditState::new(rule.host_patterns.join(", ")),
        }
    }

    pub fn edit_for(&self, field: EditField) -> &TextEditState {
        match field {
            EditField::Name => &self.name_edit,
            EditField::BadgeLabel => &self.badge_edit,
            EditField::TagAliases => &self.tags_edit,
            EditField::HostPatterns => &self.patterns_edit,
        }
    }

    pub fn edit_for_mut(&mut self, field: EditField) -> &mut TextEditState {
        match field {
            EditField::Name => &mut self.name_edit,
            EditField::BadgeLabel => &mut self.badge_edit,
            EditField::TagAliases => &mut self.tags_edit,
            EditField::HostPatterns => &mut self.patterns_edit,
        }
    }

    pub fn active_edit(&self) -> &TextEditState {
        self.edit_for(self.focused_field)
    }

    pub fn active_edit_mut(&mut self) -> &mut TextEditState {
        self.edit_for_mut(self.focused_field)
    }

    pub fn apply_to_rule(&self, rule: &mut EnvironmentRule) {
        let trimmed_name = self.name_edit.text().trim();
        if !trimmed_name.is_empty() {
            rule.name = trimmed_name.to_string();
        }
        let trimmed_badge = self.badge_edit.text().trim();
        if !trimmed_badge.is_empty() {
            let upper = trimmed_badge.to_ascii_uppercase();
            rule.style.label.clone_from(&upper);
            rule.style.watermark_text = Some(upper);
        }
        rule.tag_aliases = parse_csv_list(self.tags_edit.text());
        rule.host_patterns = parse_csv_list(self.patterns_edit.text());
    }
}

/// Plugin-private UI messages routed through [`pawsh_plugin_api::HostAction::PluginMessage`].
#[derive(Clone, Debug, PartialEq)]
pub enum EnvIsolationMessage {
    SetEnabled(bool),
    SetTitlebarTint(bool),
    SetBorderHighlight(bool),
    SetWatermark(bool),
    SetWatermarkScale(f32),
    SetTabAccent(bool),
    SetPaneBadge(bool),
    ToggleRuleEnabled(String),
    ToggleRuleBroadcastGuard(String),
    ApplyRuleSwatch {
        rule_id: String,
        swatch_id: &'static str,
    },
    StartEditRule(String),
    FocusEditField(EditField),
    SetFieldSelection {
        field: EditField,
        anchor: Option<usize>,
        cursor: usize,
    },
    FinishEditRule,
    AddCustomRule,
    DeleteRule(String),
    ResetPresets,
}

/// Shared state between `EnvIsolationPlugin` and `EnvIsolationUiPlugin`.
#[derive(Clone, Debug, Default)]
pub struct EnvIsolationState {
    pub active: bool,
    pub config: EnvIsolationConfig,
    pub editor: Option<RuleEditorState>,
}

impl EnvIsolationState {
    pub fn activate_with(&mut self, raw_config: Option<&toml::Value>) {
        self.config = EnvIsolationConfig::from_toml(raw_config);
        self.active = true;
    }

    pub fn deactivate(&mut self) {
        self.active = false;
        self.editor = None;
    }

    pub fn next_custom_seq(&self) -> usize {
        let mut n = 1usize;
        while self
            .config
            .rules
            .iter()
            .any(|r| r.id == format!("custom-{n}"))
        {
            n += 1;
        }
        n
    }
}

#[cfg(test)]
mod payload_and_disable_tests {
    use super::*;
    use pawsh_core::RgbColor;

    #[test]
    fn disabling_builtin_rule_suppresses_matching_env_tag() {
        let mut cfg = EnvIsolationConfig::default();
        if let Some(prod) = cfg.rules.iter_mut().find(|r| r.id == "prod") {
            prod.enabled = false;
        }
        let mut target = SessionTarget::local_default();
        target.env_tag = Some("prod".to_string());
        assert!(cfg.resolve_target(&target).is_none());
    }

    #[test]
    fn payload_environment_resolves_custom_ssh_env_and_per_host_overrides() {
        let cfg = EnvIsolationConfig::default();
        let mut target = SessionTarget::local_default();
        target.env_tag = Some("Canary".to_string());
        target.payload = serde_json::json!({
            "host": "canary-eu.example.com",
            "environment": {
                "preset": { "custom": "Canary" },
                "label": "CANARY EU",
                "top_bar_color": "#0EA5E9",
                "border_accent_color": "#38BDF8",
                "watermark_text": "CANARY-EU",
                "watermark_opacity_pct": 8,
                "enabled": true
            }
        });

        let style = cfg.resolve_target(&target).expect("custom SSH payload env");
        assert_eq!(style.id, "canary");
        assert_eq!(style.label, "CANARY EU");
        assert_eq!(style.titlebar_tint, Some(RgbColor::new(0x0E, 0xA5, 0xE9)));
        assert_eq!(style.border_color, Some(RgbColor::new(0x38, 0xBD, 0xF8)));
        assert_eq!(style.watermark_text.as_deref(), Some("CANARY-EU"));
        assert!((style.watermark_opacity - 0.08).abs() < 1e-4);

        // Per-host `enabled: false` disables isolation for that host cleanly.
        target.payload["environment"]["enabled"] = serde_json::Value::Bool(false);
        assert!(cfg.resolve_target(&target).is_none());

        // Master toggle disables even payload-tagged hosts.
        target.payload["environment"]["enabled"] = serde_json::Value::Bool(true);
        let off_cfg = EnvIsolationConfig {
            enabled: false,
            ..Default::default()
        };
        assert!(off_cfg.resolve_target(&target).is_none());
    }
}
