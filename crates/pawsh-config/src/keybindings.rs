//! User-customizable keybinding overrides (`[keybindings]` in `config.toml`),
//! platform-aware chord normalization, and inter-action conflict detection.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

/// Target platform used to resolve platform-dependent modifier aliases (`cmd` vs `ctrl`,
/// `mod` / `primary`) during chord normalization and conflict detection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeybindingPlatform {
    MacOs,
    Other,
}

impl KeybindingPlatform {
    /// Returns the compile-time platform for the current target OS.
    #[inline]
    pub const fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self::Other
        }
    }

    #[inline]
    pub const fn is_macos(self) -> bool {
        matches!(self, Self::MacOs)
    }
}

/// User override for a single Core action or plugin command keybinding under `[keybindings]`.
///
/// Supports:
/// - Single chord string: `"core.new_tab" = "ctrl-t"`
/// - Multiple chord strings: `"core.close_tab" = ["ctrl-w", "ctrl-f4"]`
/// - Explicit unbind: `""`, `"none"`, `"unbound"` (case-insensitive), empty array `[]`, or JSON `null`
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum KeybindingOverride {
    /// Explicitly unbinds all default shortcut(s) for this action or command.
    Unbound,
    /// Replaces default shortcut(s) with a single key chord string (e.g. `"ctrl-shift-k"`).
    Single(String),
    /// Replaces default shortcut(s) with multiple key chord strings.
    Multiple(Vec<String>),
}

impl KeybindingOverride {
    /// Constructs an explicit unbind override.
    pub const fn unbound() -> Self {
        Self::Unbound
    }

    /// Constructs a single-chord override, normalizing unbind keywords (`""`, `"none"`, `"unbound"`)
    /// to [`Self::Unbound`].
    pub fn single(chord: impl Into<String>) -> Self {
        let raw = chord.into();
        let trimmed = raw.trim();
        if is_unbind_keyword(trimmed) {
            Self::Unbound
        } else {
            Self::Single(trimmed.to_string())
        }
    }

    /// Constructs a multi-chord override, filtering blank/unbind entries and deduplicating
    /// case-insensitively while preserving order. An empty result becomes [`Self::Unbound`].
    pub fn multiple<I, S>(chords: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut cleaned: Vec<String> = Vec::new();
        for raw in chords {
            let s = raw.into();
            let trimmed = s.trim();
            if is_unbind_keyword(trimmed) {
                continue;
            }
            if !cleaned
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(trimmed))
            {
                cleaned.push(trimmed.to_string());
            }
        }
        if cleaned.is_empty() {
            Self::Unbound
        } else {
            Self::Multiple(cleaned)
        }
    }

    /// Returns `true` when this override explicitly unbinds the target action/command.
    #[inline]
    pub const fn is_unbound(&self) -> bool {
        matches!(self, Self::Unbound)
    }

    /// Returns all active chord strings specified by this override (empty when [`Self::Unbound`]).
    pub fn chords(&self) -> Vec<&str> {
        match self {
            Self::Unbound => Vec::new(),
            Self::Single(chord) => {
                let trimmed = chord.trim();
                if is_unbind_keyword(trimmed) {
                    Vec::new()
                } else {
                    vec![trimmed]
                }
            }
            Self::Multiple(chords) => chords
                .iter()
                .map(|c| c.trim())
                .filter(|c| !is_unbind_keyword(c))
                .collect(),
        }
    }

    /// Consumes and sanitizes this override without extra allocations where possible.
    pub fn into_sanitized(self) -> Self {
        match self {
            Self::Unbound => Self::Unbound,
            Self::Single(chord) => Self::single(chord),
            Self::Multiple(chords) => Self::multiple(chords),
        }
    }

    /// Returns a trimmed, deduplicated copy (converting blank/empty overrides to [`Self::Unbound`]).
    pub fn sanitized(&self) -> Self {
        self.clone().into_sanitized()
    }
}

impl Serialize for KeybindingOverride {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.sanitized() {
            Self::Unbound => serializer.serialize_str("unbound"),
            Self::Single(chord) => serializer.serialize_str(&chord),
            Self::Multiple(chords) => chords.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for KeybindingOverride {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OverrideVisitor;

        impl<'de> Visitor<'de> for OverrideVisitor {
            type Value = KeybindingOverride;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(
                    "a keybinding chord string, an array of chord strings, \"none\"/\"unbound\", or null",
                )
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(KeybindingOverride::Unbound)
            }

            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(KeybindingOverride::Unbound)
            }

            fn visit_some<D2: Deserializer<'de>>(
                self,
                deserializer: D2,
            ) -> Result<Self::Value, D2::Error> {
                KeybindingOverride::deserialize(deserializer)
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(KeybindingOverride::single(v))
            }

            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(KeybindingOverride::single(v))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element::<Option<String>>()? {
                    if let Some(s) = item {
                        items.push(s);
                    }
                }
                Ok(KeybindingOverride::multiple(items))
            }
        }

        deserializer.deserialize_any(OverrideVisitor)
    }
}

impl JsonSchema for KeybindingOverride {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("KeybindingOverride")
    }

    fn schema_id() -> Cow<'static, str> {
        Cow::Borrowed(concat!(module_path!(), "::KeybindingOverride"))
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Keybinding chord override: a single chord string (e.g. \"ctrl-t\"), an array of chords, \"none\"/\"unbound\", or null to unbind.",
            "oneOf": [
                { "type": "string" },
                {
                    "type": "array",
                    "items": { "type": "string" }
                },
                { "type": "null" }
            ]
        })
    }
}

/// Canonical, platform-normalized representation of a single-stroke or multi-stroke key chord.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NormalizedChord {
    canonical: String,
}

impl NormalizedChord {
    /// Returns the canonical normalized chord string (e.g. `"ctrl-shift-k"`, `"cmd--"`).
    #[inline]
    pub fn as_str(&self) -> &str {
        &self.canonical
    }
}

impl fmt::Display for NormalizedChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.canonical)
    }
}

/// Normalizes a user or GPUI keybinding chord string into canonical modifier order and key name
/// for `platform`.
///
/// Accepts both GPUI `-`-delimited syntax (`"ctrl-shift-k"`, `"cmd--"`, `"ctrl-alt-/"`) and
/// human-friendly `+`-delimited syntax (`"Shift+Ctrl+K"`, `"Cmd+-"`, `"Ctrl++"`), as well as
/// whitespace-separated multi-stroke sequences (`"ctrl-k ctrl-c"`).
///
/// Returns `None` for blank strings or unbind keywords (`"none"`, `"unbound"`).
pub fn normalize_chord(raw: &str, platform: KeybindingPlatform) -> Option<NormalizedChord> {
    let trimmed = raw.trim();
    if is_unbind_keyword(trimmed) {
        return None;
    }

    let mut strokes = Vec::new();
    for raw_stroke in trimmed.split_whitespace() {
        let normalized = normalize_single_stroke(raw_stroke, platform)?;
        strokes.push(normalized);
    }
    if strokes.is_empty() {
        None
    } else {
        Some(NormalizedChord {
            canonical: strokes.join(" "),
        })
    }
}

fn normalize_single_stroke(raw_stroke: &str, platform: KeybindingPlatform) -> Option<String> {
    let trimmed = raw_stroke.trim();
    if trimmed.is_empty() {
        return None;
    }

    let tokens = split_chord_tokens(trimmed);
    if tokens.is_empty() {
        return None;
    }

    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut cmd = false;
    let mut fn_mod = false;
    let mut key: Option<String> = None;

    let last_idx = tokens.len() - 1;
    for (idx, token) in tokens.iter().enumerate() {
        let lower = token.to_ascii_lowercase();
        let is_last = idx == last_idx;

        if !is_last {
            match lower.as_str() {
                "ctrl" | "control" | "^" => {
                    ctrl = true;
                    continue;
                }
                "alt" | "opt" | "option" => {
                    alt = true;
                    continue;
                }
                "shift" => {
                    shift = true;
                    continue;
                }
                "cmd" | "command" | "super" | "meta" | "win" | "platform" | "secondary" => {
                    cmd = true;
                    continue;
                }
                "primary" | "mod" => {
                    if platform.is_macos() {
                        cmd = true;
                    } else {
                        ctrl = true;
                    }
                    continue;
                }
                "fn" | "function" => {
                    fn_mod = true;
                    continue;
                }
                _ => {}
            }
        }

        let canonical_key = normalize_key_token(&lower);
        if !canonical_key.is_empty() {
            key = Some(canonical_key);
        }
    }

    let key_part = key?;
    let mut parts: Vec<&str> = Vec::with_capacity(6);
    if ctrl {
        parts.push("ctrl");
    }
    if alt {
        parts.push("alt");
    }
    if shift {
        parts.push("shift");
    }
    if cmd {
        parts.push("cmd");
    }
    if fn_mod {
        parts.push("fn");
    }
    parts.push(&key_part);
    Some(parts.join("-"))
}

fn split_chord_tokens(stroke: &str) -> Vec<&str> {
    // Decide delimiter: prefer `+` when stroke uses `+` as a modifier separator (e.g. `Ctrl+Shift+K`,
    // `Ctrl++`, `Ctrl+-`), otherwise parse GPUI `-`-delimited format (`cmd-shift-k`, `cmd--`, `-`).
    let uses_plus_delim = stroke.len() > 1
        && stroke.contains('+')
        && !stroke.ends_with("-+")
        && (!stroke.contains('-') || stroke.ends_with("+-"));

    if uses_plus_delim {
        let (prefix, trailing_plus) = if stroke == "+" {
            ("", true)
        } else if let Some(prefix) = stroke.strip_suffix("++") {
            (prefix, true)
        } else {
            (stroke, false)
        };
        let mut out: Vec<&str> = prefix.split('+').filter(|p| !p.is_empty()).collect();
        if trailing_plus {
            out.push("+");
        }
        return out;
    }

    let (prefix, trailing_minus) = if stroke == "-" {
        ("", true)
    } else if let Some(prefix) = stroke.strip_suffix("--") {
        (prefix, true)
    } else {
        (stroke, false)
    };
    let mut out: Vec<&str> = prefix.split('-').filter(|p| !p.is_empty()).collect();
    if trailing_minus {
        out.push("-");
    }
    out
}

fn normalize_key_token(lower: &str) -> String {
    match lower {
        "return" => "enter".to_string(),
        "esc" => "escape".to_string(),
        "del" => "delete".to_string(),
        "ins" => "insert".to_string(),
        "pgup" => "pageup".to_string(),
        "pgdn" => "pagedown".to_string(),
        "arrowup" => "up".to_string(),
        "arrowdown" => "down".to_string(),
        "arrowleft" => "left".to_string(),
        "arrowright" => "right".to_string(),
        "spacebar" => "space".to_string(),
        "plus" => "+".to_string(),
        "minus" => "-".to_string(),
        "backquote" | "grave" => "`".to_string(),
        "cmd" | "command" | "super" | "meta" | "win" | "platform" | "secondary" => {
            "cmd".to_string()
        }
        "ctrl" | "control" => "ctrl".to_string(),
        "alt" | "opt" | "option" => "alt".to_string(),
        other => other.to_string(),
    }
}

#[inline]
fn is_unbind_keyword(trimmed: &str) -> bool {
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("unbound")
}

/// Concrete keybinding entry fed into [`detect_keybinding_conflicts`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeybindingEntry {
    pub action_id: String,
    pub chord: String,
    pub context: Option<String>,
}

impl KeybindingEntry {
    pub fn new(action_id: impl Into<String>, chord: impl Into<String>) -> Self {
        Self {
            action_id: action_id.into(),
            chord: chord.into(),
            context: None,
        }
    }

    pub fn with_context(mut self, context: impl Into<String>) -> Self {
        let trimmed = context.into().trim().to_string();
        self.context = (!trimmed.is_empty()).then_some(trimmed);
        self
    }
}

/// Overlapping keybinding conflict between two distinct Core actions or plugin commands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeybindingConflict {
    /// Canonical normalized chord shared by both bindings (e.g. `"ctrl-shift-k"`).
    pub normalized_chord: String,
    /// Shared context if both bindings share the same context, or `None` when global/overlapping.
    pub context: Option<String>,
    pub first_action_id: String,
    pub first_chord: String,
    pub second_action_id: String,
    pub second_chord: String,
}

/// Detects all inter-action keybinding conflicts among `entries` under `platform`.
///
/// Two entries conflict when they normalize to the same [`NormalizedChord`], target distinct
/// `action_id`s, and have overlapping contexts (identical context or at least one global `None`).
pub fn detect_keybinding_conflicts(
    entries: &[KeybindingEntry],
    platform: KeybindingPlatform,
) -> Vec<KeybindingConflict> {
    let mut by_chord: BTreeMap<String, Vec<&KeybindingEntry>> = BTreeMap::new();
    for entry in entries {
        if let Some(norm) = normalize_chord(&entry.chord, platform) {
            by_chord
                .entry(norm.as_str().to_string())
                .or_default()
                .push(entry);
        }
    }

    let mut conflicts = Vec::new();
    for (normalized_chord, group) in by_chord {
        for i in 0..group.len() {
            for j in (i + 1)..group.len() {
                let a = group[i];
                let b = group[j];
                if a.action_id == b.action_id {
                    continue;
                }
                if !contexts_overlap(a.context.as_deref(), b.context.as_deref()) {
                    continue;
                }
                let (first, second) = if a.action_id <= b.action_id {
                    (a, b)
                } else {
                    (b, a)
                };
                let shared_context = match (&first.context, &second.context) {
                    (Some(c1), Some(c2)) if c1 == c2 => Some(c1.clone()),
                    _ => None,
                };
                let conflict = KeybindingConflict {
                    normalized_chord: normalized_chord.clone(),
                    context: shared_context,
                    first_action_id: first.action_id.clone(),
                    first_chord: first.chord.clone(),
                    second_action_id: second.action_id.clone(),
                    second_chord: second.chord.clone(),
                };
                if !conflicts.iter().any(|existing: &KeybindingConflict| {
                    existing.normalized_chord == conflict.normalized_chord
                        && existing.first_action_id == conflict.first_action_id
                        && existing.second_action_id == conflict.second_action_id
                        && existing.context == conflict.context
                }) {
                    conflicts.push(conflict);
                }
            }
        }
    }

    conflicts.sort_by(|a, b| {
        a.normalized_chord
            .cmp(&b.normalized_chord)
            .then_with(|| a.first_action_id.cmp(&b.first_action_id))
            .then_with(|| a.second_action_id.cmp(&b.second_action_id))
    });
    conflicts
}

#[inline]
fn contexts_overlap(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (None, _) | (_, None) => true,
        (Some(ca), Some(cb)) => ca.eq_ignore_ascii_case(cb),
    }
}

/// User keybinding override map persisted under `[keybindings]` in `config.toml`.
///
/// Keys are stable Core action IDs (e.g. `"core.new_tab"`, `"core.copy_selection"`) or
/// plugin `CommandId` strings (e.g. `"command_palette.open"`, `"split.right"`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct KeybindingsConfig {
    pub bindings: BTreeMap<String, KeybindingOverride>,
}

impl KeybindingsConfig {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.bindings.len()
    }

    /// Returns the explicit user override for `action_id`, if configured.
    #[inline]
    pub fn get(&self, action_id: &str) -> Option<&KeybindingOverride> {
        self.bindings.get(action_id)
    }

    /// Sets or replaces the override for `action_id`.
    pub fn set(&mut self, action_id: impl Into<String>, value: KeybindingOverride) {
        let key = action_id.into().trim().to_string();
        if !key.is_empty() {
            self.bindings.insert(key, value.into_sanitized());
        }
    }

    /// Binds `action_id` to a single chord string (or unbinds if `chord` is blank/`"none"`/`"unbound"`).
    pub fn bind(&mut self, action_id: impl Into<String>, chord: impl Into<String>) {
        self.set(action_id, KeybindingOverride::single(chord));
    }

    /// Binds `action_id` to multiple chord strings.
    pub fn bind_many<I, S>(&mut self, action_id: impl Into<String>, chords: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.set(action_id, KeybindingOverride::multiple(chords));
    }

    /// Explicitly unbinds `action_id` so its default shortcut(s) are suppressed.
    pub fn unbind(&mut self, action_id: impl Into<String>) {
        self.set(action_id, KeybindingOverride::Unbound);
    }

    /// Removes any user override for `action_id`, reverting it to built-in default(s).
    /// Returns `true` if an override existed and was removed.
    pub fn reset(&mut self, action_id: &str) -> bool {
        self.bindings.remove(action_id).is_some()
    }

    /// Resolves effective chord strings for `action_id` given its built-in `default_chords`.
    pub fn resolve_chords(&self, action_id: &str, default_chords: &[&str]) -> Vec<String> {
        match self.bindings.get(action_id) {
            Some(ov) => ov.chords().into_iter().map(ToString::to_string).collect(),
            None => default_chords
                .iter()
                .map(|c| c.trim())
                .filter(|c| !c.is_empty())
                .map(ToString::to_string)
                .collect(),
        }
    }

    /// Returns a sanitized copy with trimmed keys and sanitized override values.
    pub fn sanitized(&self) -> Self {
        let mut out = BTreeMap::new();
        for (k, v) in &self.bindings {
            let trimmed = k.trim();
            if !trimmed.is_empty() {
                out.insert(trimmed.to_string(), v.sanitized());
            }
        }
        Self { bindings: out }
    }

    /// Detects conflicts solely among the user's explicit overrides under `platform`.
    pub fn detect_override_conflicts(
        &self,
        platform: KeybindingPlatform,
    ) -> Vec<KeybindingConflict> {
        let entries: Vec<KeybindingEntry> = self
            .bindings
            .iter()
            .flat_map(|(action_id, ov)| {
                ov.chords()
                    .into_iter()
                    .map(|chord| KeybindingEntry::new(action_id.as_str(), chord))
            })
            .collect();
        detect_keybinding_conflicts(&entries, platform)
    }

    /// Combines built-in `defaults` with this user override map and detects all resulting conflicts.
    ///
    /// For any action present in `self.bindings`, its default chords are replaced (or removed if
    /// [`KeybindingOverride::Unbound`]) while preserving the first default entry's context if any.
    pub fn detect_conflicts_with_defaults(
        &self,
        defaults: &[KeybindingEntry],
        platform: KeybindingPlatform,
    ) -> Vec<KeybindingConflict> {
        let mut default_contexts: BTreeMap<&str, Option<&str>> = BTreeMap::new();
        let mut effective = Vec::with_capacity(defaults.len() + self.bindings.len());

        for entry in defaults {
            default_contexts
                .entry(entry.action_id.as_str())
                .or_insert(entry.context.as_deref());
            if !self.bindings.contains_key(&entry.action_id) {
                effective.push(entry.clone());
            }
        }

        for (action_id, ov) in &self.bindings {
            let inherited_ctx = default_contexts.get(action_id.as_str()).copied().flatten();
            for chord in ov.chords() {
                let mut item = KeybindingEntry::new(action_id.as_str(), chord);
                if let Some(ctx) = inherited_ctx {
                    item = item.with_context(ctx);
                }
                effective.push(item);
            }
        }

        detect_keybinding_conflicts(&effective, platform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppConfig;

    #[test]
    fn keybinding_override_serde_roundtrip_toml_and_json() {
        let raw_toml = r#"
[keybindings]
"core.new_tab" = "ctrl-t"
"core.close_tab" = ["ctrl-w", "ctrl-f4"]
"core.quit" = "unbound"
"core.clear_scrollback" = ""
"core.select_all" = "NONE"
"split.right" = []
"#;
        let cfg: AppConfig = toml::from_str(raw_toml).unwrap();
        assert_eq!(
            cfg.keybindings.get("core.new_tab"),
            Some(&KeybindingOverride::Single("ctrl-t".to_string()))
        );
        assert_eq!(
            cfg.keybindings.get("core.close_tab"),
            Some(&KeybindingOverride::Multiple(vec![
                "ctrl-w".to_string(),
                "ctrl-f4".to_string()
            ]))
        );
        assert_eq!(
            cfg.keybindings.get("core.quit"),
            Some(&KeybindingOverride::Unbound)
        );
        assert_eq!(
            cfg.keybindings.get("core.clear_scrollback"),
            Some(&KeybindingOverride::Unbound)
        );
        assert_eq!(
            cfg.keybindings.get("core.select_all"),
            Some(&KeybindingOverride::Unbound)
        );
        assert_eq!(
            cfg.keybindings.get("split.right"),
            Some(&KeybindingOverride::Unbound)
        );

        let encoded = toml::to_string_pretty(&cfg).unwrap();
        let reloaded: AppConfig = toml::from_str(&encoded).unwrap();
        assert_eq!(reloaded.keybindings, cfg.keybindings);

        // JSON `null` also deserializes cleanly to `KeybindingOverride::Unbound`.
        let json_cfg: KeybindingsConfig = serde_json::from_str(
            r#"{"core.quit": null, "core.new_tab": "cmd-t", "split.down": ["cmd-shift-d", "cmd-alt-d"]}"#,
        )
        .unwrap();
        assert_eq!(
            json_cfg.get("core.quit"),
            Some(&KeybindingOverride::Unbound)
        );
        assert_eq!(
            json_cfg.get("core.new_tab"),
            Some(&KeybindingOverride::Single("cmd-t".to_string()))
        );
        assert_eq!(
            json_cfg.get("split.down"),
            Some(&KeybindingOverride::Multiple(vec![
                "cmd-shift-d".to_string(),
                "cmd-alt-d".to_string()
            ]))
        );
    }

    #[test]
    fn chord_normalization_canonicalizes_modifiers_aliases_and_platforms() {
        assert_eq!(
            normalize_chord("Shift+Ctrl+K", KeybindingPlatform::Other)
                .unwrap()
                .as_str(),
            "ctrl-shift-k"
        );
        assert_eq!(
            normalize_chord("control-SHIFT-k", KeybindingPlatform::Other)
                .unwrap()
                .as_str(),
            "ctrl-shift-k"
        );
        assert_eq!(
            normalize_chord("opt-cmd-Return", KeybindingPlatform::MacOs)
                .unwrap()
                .as_str(),
            "alt-cmd-enter"
        );
        assert_eq!(
            normalize_chord("primary-t", KeybindingPlatform::MacOs)
                .unwrap()
                .as_str(),
            "cmd-t"
        );
        assert_eq!(
            normalize_chord("primary-t", KeybindingPlatform::Other)
                .unwrap()
                .as_str(),
            "ctrl-t"
        );
        assert_eq!(
            normalize_chord("cmd--", KeybindingPlatform::MacOs)
                .unwrap()
                .as_str(),
            "cmd--"
        );
        assert_eq!(
            normalize_chord("Ctrl++", KeybindingPlatform::Other)
                .unwrap()
                .as_str(),
            "ctrl-+"
        );
        assert_eq!(
            normalize_chord("Ctrl+-", KeybindingPlatform::Other)
                .unwrap()
                .as_str(),
            "ctrl--"
        );
        assert_eq!(
            normalize_chord("ctrl-k   SHIFT-ctrl-c", KeybindingPlatform::Other)
                .unwrap()
                .as_str(),
            "ctrl-k ctrl-shift-c"
        );
        assert!(normalize_chord("", KeybindingPlatform::Other).is_none());
        assert!(normalize_chord("none", KeybindingPlatform::Other).is_none());
        assert!(normalize_chord("unbound", KeybindingPlatform::MacOs).is_none());
    }

    #[test]
    fn conflict_detection_finds_overlaps_respects_unbinds_and_contexts() {
        let defaults = vec![
            KeybindingEntry::new("core.new_tab", "ctrl-shift-t"),
            KeybindingEntry::new("command_palette.open", "ctrl-shift-p"),
            KeybindingEntry::new("search.open", "ctrl-shift-f"),
            KeybindingEntry::new("vi.next_match", "n").with_context("ViMode"),
            KeybindingEntry::new("hints.select", "n").with_context("HintsOverlay"),
        ];

        // Distinct non-global contexts ("ViMode" vs "HintsOverlay") do NOT conflict.
        let empty = KeybindingsConfig::new();
        assert_eq!(
            empty.detect_conflicts_with_defaults(&defaults, KeybindingPlatform::Other),
            Vec::new()
        );

        // User rebinds `search.open` to `Shift+Ctrl+P` -> conflicts with `command_palette.open`.
        let mut cfg = KeybindingsConfig::new();
        cfg.bind("search.open", "Shift+Ctrl+P");
        let conflicts = cfg.detect_conflicts_with_defaults(&defaults, KeybindingPlatform::Other);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].normalized_chord, "ctrl-shift-p");
        assert_eq!(conflicts[0].first_action_id, "command_palette.open");
        assert_eq!(conflicts[0].second_action_id, "search.open");

        // Explicitly unbinding `command_palette.open` clears the conflict.
        cfg.unbind("command_palette.open");
        assert_eq!(
            cfg.detect_conflicts_with_defaults(&defaults, KeybindingPlatform::Other),
            Vec::new()
        );
        assert_eq!(
            cfg.resolve_chords("command_palette.open", &["ctrl-shift-p"]),
            Vec::<String>::new()
        );
        assert_eq!(
            cfg.resolve_chords("core.new_tab", &["ctrl-shift-t"]),
            vec!["ctrl-shift-t".to_string()]
        );
    }

    #[test]
    fn platform_aware_conflict_detection_handles_primary_global_vs_scoped_and_self_dups() {
        let mut overrides = KeybindingsConfig::new();
        overrides.bind("action.a", "primary-k");
        overrides.bind("action.b", "cmd-k");
        // Same action bound to two equivalent chords must not self-conflict.
        overrides.bind_many("action.c", ["ctrl-j", "Control+J"]);

        let mac_conflicts = overrides.detect_override_conflicts(KeybindingPlatform::MacOs);
        assert_eq!(mac_conflicts.len(), 1);
        assert_eq!(mac_conflicts[0].normalized_chord, "cmd-k");
        assert_eq!(mac_conflicts[0].first_action_id, "action.a");
        assert_eq!(mac_conflicts[0].second_action_id, "action.b");

        // On non-macOS, `primary-k` normalizes to `ctrl-k`, which does NOT collide with `cmd-k`.
        assert_eq!(
            overrides.detect_override_conflicts(KeybindingPlatform::Other),
            Vec::new()
        );

        // Global binding (`context = None`) conflicts with context-scoped binding on the same chord.
        let entries = vec![
            KeybindingEntry::new("global.cmd", "ctrl-f"),
            KeybindingEntry::new("scoped.cmd", "ctrl-f").with_context("Terminal"),
        ];
        let scoped_conflicts = detect_keybinding_conflicts(&entries, KeybindingPlatform::Other);
        assert_eq!(scoped_conflicts.len(), 1);
        assert_eq!(scoped_conflicts[0].context, None);
    }
}
