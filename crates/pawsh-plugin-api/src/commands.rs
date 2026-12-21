use pawsh_config::{
    KeybindingConflict, KeybindingEntry, KeybindingOverride, KeybindingPlatform, KeybindingsConfig,
};
use pawsh_core::PluginId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Stable namespaced command identifier (e.g. `"pawsh.ssh.toggle_sidebar"`, `"pawsh.split.right"`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CommandId(pub String);

impl CommandId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for CommandId {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl From<String> for CommandId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl fmt::Display for CommandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Platform-aware keybinding specification bound dynamically by GPUI only while its plugin is active.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeybindingSpec {
    pub macos: Option<&'static str>,
    pub other: Option<&'static str>,
    pub context: Option<&'static str>,
}

impl KeybindingSpec {
    pub const fn new(macos: &'static str, other: &'static str) -> Self {
        Self {
            macos: Some(macos),
            other: Some(other),
            context: None,
        }
    }

    pub const fn with_context(mut self, context: &'static str) -> Self {
        self.context = Some(context);
        self
    }

    pub fn for_platform(&self, platform: KeybindingPlatform) -> Option<&'static str> {
        match platform {
            KeybindingPlatform::MacOs => self.macos,
            KeybindingPlatform::Other => self.other,
        }
    }

    #[inline]
    pub const fn for_current_platform(&self) -> Option<&'static str> {
        #[cfg(target_os = "macos")]
        {
            self.macos
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.other
        }
    }
}

/// Effective keybinding resolved for a command after applying user `[keybindings]` overrides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveKeybinding {
    pub command_id: CommandId,
    pub chord: String,
    pub context: Option<String>,
    /// `true` when `chord` came from a user `[keybindings]` override rather than a built-in default.
    pub is_overridden: bool,
}

/// Complete shortcut metadata for a registered command comparing built-in defaults against
/// effective shortcuts after user overrides.
///
/// Consumed by `pawsh.shortcuts_hud` and `pawsh-app` workbench keybinding synchronization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandShortcutMetadata {
    pub command_id: CommandId,
    pub owner: PluginId,
    pub title: String,
    pub description: String,
    pub category: String,
    pub icon_path: Option<String>,
    /// Built-in default GPUI chord strings on the target platform.
    pub default_chords: Vec<String>,
    /// Optional fallback human-readable hint on the target platform (used by Core actions).
    pub default_hint: Option<String>,
    /// Effective active chord strings on the target platform after applying overrides.
    pub effective_chords: Vec<String>,
    /// Optional GPUI keybinding context inherited from the command's default binding.
    pub context: Option<String>,
    /// Explicit user override configured for this command, if any.
    pub override_state: Option<KeybindingOverride>,
    /// `true` when explicitly unbound by the user (`KeybindingOverride::Unbound`).
    pub is_unbound: bool,
    /// `true` when effective bindings differ from built-in defaults (rebound or unbound).
    pub is_customized: bool,
}

impl CommandShortcutMetadata {
    /// Returns `true` when this command currently has an active shortcut (either concrete chords
    /// or an un-overridden fallback platform hint).
    #[inline]
    pub fn has_effective_shortcut(&self) -> bool {
        !self.effective_chords.is_empty() || (!self.is_unbound && self.default_hint.is_some())
    }
}

/// Command metadata registered by core or active plugins, consumed by both GPUI keybindings
/// and the Command Palette plugin (`pawsh.command_palette`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSpec {
    pub id: CommandId,
    pub owner: PluginId,
    pub title: String,
    pub description: String,
    pub category: String,
    pub icon_path: Option<String>,
    pub keybindings: Vec<KeybindingSpec>,
    pub show_in_palette: bool,
    pub shortcut_hint_macos: Option<String>,
    pub shortcut_hint_other: Option<String>,
}

impl CommandSpec {
    pub fn new(
        id: impl Into<CommandId>,
        owner: impl Into<PluginId>,
        title: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            owner: owner.into(),
            title: title.into(),
            description: String::new(),
            category: "General".to_string(),
            icon_path: None,
            keybindings: Vec::new(),
            show_in_palette: true,
            shortcut_hint_macos: None,
            shortcut_hint_other: None,
        }
    }

    pub fn with_description(mut self, desc: impl Into<String>) -> Self {
        self.description = desc.into();
        self
    }

    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = category.into();
        self
    }

    pub fn with_icon(mut self, icon_path: impl Into<String>) -> Self {
        self.icon_path = Some(icon_path.into());
        self
    }

    pub fn with_keybinding(mut self, binding: KeybindingSpec) -> Self {
        self.keybindings.push(binding);
        self
    }

    pub fn with_shortcut_hints(
        mut self,
        macos: impl Into<String>,
        other: impl Into<String>,
    ) -> Self {
        self.shortcut_hint_macos = Some(macos.into());
        self.shortcut_hint_other = Some(other.into());
        self
    }

    pub fn shortcut_hint(&self) -> Option<&str> {
        self.shortcut_hint_for_platform(KeybindingPlatform::current())
    }

    pub fn shortcut_hint_for_platform(&self, platform: KeybindingPlatform) -> Option<&str> {
        match platform {
            KeybindingPlatform::MacOs => self.shortcut_hint_macos.as_deref(),
            KeybindingPlatform::Other => self.shortcut_hint_other.as_deref(),
        }
    }

    /// Returns all built-in default chords on the current platform.
    pub fn default_chords(&self) -> Vec<&'static str> {
        self.default_chords_for_platform(KeybindingPlatform::current())
    }

    /// Returns all built-in default chords on `platform`.
    pub fn default_chords_for_platform(&self, platform: KeybindingPlatform) -> Vec<&'static str> {
        self.keybindings
            .iter()
            .filter_map(|kb| kb.for_platform(platform))
            .collect()
    }
}

/// Active-only registry of all commands contributed by Core and enabled plugins.
#[derive(Clone, Debug, Default)]
pub struct CommandRegistry {
    commands: Vec<CommandSpec>,
}

impl CommandRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, spec: CommandSpec) {
        if let Some(existing) = self.commands.iter_mut().find(|c| c.id == spec.id) {
            *existing = spec;
        } else {
            self.commands.push(spec);
        }
    }

    pub fn unregister_plugin(&mut self, plugin_id: &PluginId) {
        self.commands.retain(|c| &c.owner != plugin_id);
    }

    pub fn unregister_prefix(&mut self, prefix: &str) {
        self.commands.retain(|c| !c.id.as_str().starts_with(prefix));
    }

    pub fn get(&self, id: &CommandId) -> Option<&CommandSpec> {
        self.commands.iter().find(|c| &c.id == id)
    }

    pub fn owner_of(&self, id: &CommandId) -> Option<&PluginId> {
        self.get(id).map(|c| &c.owner)
    }

    pub fn all(&self) -> &[CommandSpec] {
        &self.commands
    }

    pub fn palette_commands(&self) -> Vec<&CommandSpec> {
        self.commands.iter().filter(|c| c.show_in_palette).collect()
    }

    /// Case-insensitive substring search over title, description, category, and id.
    pub fn search(&self, query: &str) -> Vec<&CommandSpec> {
        let q = query
            .trim()
            .trim_start_matches('>')
            .trim()
            .to_ascii_lowercase();
        self.commands
            .iter()
            .filter(|c| c.show_in_palette)
            .filter(|c| {
                q.is_empty()
                    || c.title.to_ascii_lowercase().contains(&q)
                    || c.description.to_ascii_lowercase().contains(&q)
                    || c.category.to_ascii_lowercase().contains(&q)
                    || c.id.as_str().to_ascii_lowercase().contains(&q)
            })
            .collect()
    }

    /// Yields `(command_id, chord, optional_context)` for every active platform keybinding.
    pub fn active_keybindings(&self) -> Vec<(&CommandId, &'static str, Option<&'static str>)> {
        let mut out = Vec::new();
        for cmd in &self.commands {
            for kb in &cmd.keybindings {
                if let Some(chord) = kb.for_current_platform() {
                    out.push((&cmd.id, chord, kb.context));
                }
            }
        }
        out
    }

    /// Yields effective keybindings for the current platform after applying user `[keybindings]`
    /// overrides (rebinds and explicit unbinds).
    pub fn effective_keybindings(&self, overrides: &KeybindingsConfig) -> Vec<EffectiveKeybinding> {
        self.effective_keybindings_for_platform(overrides, KeybindingPlatform::current())
    }

    /// Platform-parameterized version of [`Self::effective_keybindings`].
    pub fn effective_keybindings_for_platform(
        &self,
        overrides: &KeybindingsConfig,
        platform: KeybindingPlatform,
    ) -> Vec<EffectiveKeybinding> {
        let mut out = Vec::new();
        for cmd in &self.commands {
            let inherited_context = cmd
                .keybindings
                .iter()
                .find_map(|kb| kb.context)
                .map(ToString::to_string);

            if let Some(ov) = overrides.get(cmd.id.as_str()) {
                for chord in ov.chords() {
                    out.push(EffectiveKeybinding {
                        command_id: cmd.id.clone(),
                        chord: chord.to_string(),
                        context: inherited_context.clone(),
                        is_overridden: true,
                    });
                }
            } else {
                for kb in &cmd.keybindings {
                    if let Some(chord) = kb.for_platform(platform) {
                        out.push(EffectiveKeybinding {
                            command_id: cmd.id.clone(),
                            chord: chord.to_string(),
                            context: kb.context.map(ToString::to_string),
                            is_overridden: false,
                        });
                    }
                }
            }
        }
        out
    }

    /// Returns rich shortcut metadata (default vs effective chords, override state, unbind flags)
    /// for every active command on the current platform.
    pub fn shortcut_metadata(&self, overrides: &KeybindingsConfig) -> Vec<CommandShortcutMetadata> {
        self.shortcut_metadata_for_platform(overrides, KeybindingPlatform::current())
    }

    /// Returns shortcut metadata for a single registered command on the current platform.
    pub fn shortcut_metadata_for(
        &self,
        id: &CommandId,
        overrides: &KeybindingsConfig,
    ) -> Option<CommandShortcutMetadata> {
        self.shortcut_metadata_for_platform(overrides, KeybindingPlatform::current())
            .into_iter()
            .find(|m| &m.command_id == id)
    }

    /// Platform-parameterized version of [`Self::shortcut_metadata`].
    pub fn shortcut_metadata_for_platform(
        &self,
        overrides: &KeybindingsConfig,
        platform: KeybindingPlatform,
    ) -> Vec<CommandShortcutMetadata> {
        self.commands
            .iter()
            .map(|cmd| {
                let default_chords: Vec<String> = cmd
                    .default_chords_for_platform(platform)
                    .into_iter()
                    .map(ToString::to_string)
                    .collect();
                let default_hint = cmd
                    .shortcut_hint_for_platform(platform)
                    .map(ToString::to_string);
                let context = cmd
                    .keybindings
                    .iter()
                    .find_map(|kb| kb.context)
                    .map(ToString::to_string);
                let override_state = overrides.get(cmd.id.as_str()).cloned();
                let is_unbound = override_state
                    .as_ref()
                    .is_some_and(KeybindingOverride::is_unbound);
                let effective_chords: Vec<String> = match &override_state {
                    Some(ov) => ov.chords().into_iter().map(ToString::to_string).collect(),
                    None => default_chords.clone(),
                };
                let is_customized =
                    override_state.is_some() && (is_unbound || effective_chords != default_chords);

                CommandShortcutMetadata {
                    command_id: cmd.id.clone(),
                    owner: cmd.owner.clone(),
                    title: cmd.title.clone(),
                    description: cmd.description.clone(),
                    category: cmd.category.clone(),
                    icon_path: cmd.icon_path.clone(),
                    default_chords,
                    default_hint,
                    effective_chords,
                    context,
                    override_state,
                    is_unbound,
                    is_customized,
                }
            })
            .collect()
    }

    /// Detects overlapping keybinding conflicts across all registered commands plus any
    /// `extra_core_defaults` (such as Core workbench actions bound outside `CommandSpec`),
    /// after applying user `overrides` under `platform`.
    pub fn detect_keybinding_conflicts(
        &self,
        overrides: &KeybindingsConfig,
        extra_core_defaults: &[KeybindingEntry],
        platform: KeybindingPlatform,
    ) -> Vec<KeybindingConflict> {
        let mut defaults = Vec::with_capacity(extra_core_defaults.len() + self.commands.len());
        defaults.extend(extra_core_defaults.iter().cloned());

        let mut seen_core: BTreeMap<&str, bool> = BTreeMap::new();
        for entry in extra_core_defaults {
            seen_core.insert(entry.action_id.as_str(), true);
        }

        for cmd in &self.commands {
            if seen_core.contains_key(cmd.id.as_str()) {
                continue;
            }
            for kb in &cmd.keybindings {
                if let Some(chord) = kb.for_platform(platform) {
                    let mut entry = KeybindingEntry::new(cmd.id.as_str(), chord);
                    if let Some(ctx) = kb.context {
                        entry = entry.with_context(ctx);
                    }
                    defaults.push(entry);
                }
            }
        }

        overrides.detect_conflicts_with_defaults(&defaults, platform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_keybindings_and_shortcut_metadata_reflect_overrides_and_unbinds() {
        let mut reg = CommandRegistry::new();
        reg.register(
            CommandSpec::new("command_palette.open", "pawsh.command_palette", "Palette")
                .with_keybinding(KeybindingSpec::new("cmd-k", "ctrl-shift-k"))
                .with_shortcut_hints("⌘K", "Ctrl+Shift+K"),
        );
        reg.register(
            CommandSpec::new("search.open", "pawsh.search", "Find")
                .with_keybinding(
                    KeybindingSpec::new("cmd-f", "ctrl-shift-f").with_context("Terminal"),
                )
                .with_shortcut_hints("⌘F", "Ctrl+Shift+F"),
        );
        reg.register(
            CommandSpec::new("core.new_tab", "pawsh.core", "New Tab")
                .with_shortcut_hints("⌘T", "Ctrl+Shift+T"),
        );

        let mut overrides = KeybindingsConfig::new();
        overrides.bind("command_palette.open", "ctrl-p");
        overrides.unbind("search.open");
        overrides.bind_many("core.new_tab", ["ctrl-t", "alt-t"]);

        let eff = reg.effective_keybindings_for_platform(&overrides, KeybindingPlatform::Other);
        assert_eq!(eff.len(), 3);
        assert_eq!(eff[0].command_id.as_str(), "command_palette.open");
        assert_eq!(eff[0].chord, "ctrl-p");
        assert!(eff[0].is_overridden);
        assert_eq!(eff[1].command_id.as_str(), "core.new_tab");
        assert_eq!(eff[1].chord, "ctrl-t");
        assert_eq!(eff[2].chord, "alt-t");

        let meta = reg.shortcut_metadata_for_platform(&overrides, KeybindingPlatform::Other);
        let palette = meta
            .iter()
            .find(|m| m.command_id.as_str() == "command_palette.open")
            .unwrap();
        assert_eq!(palette.default_chords, vec!["ctrl-shift-k"]);
        assert_eq!(palette.effective_chords, vec!["ctrl-p"]);
        assert!(palette.is_customized);
        assert!(!palette.is_unbound);

        let search = meta
            .iter()
            .find(|m| m.command_id.as_str() == "search.open")
            .unwrap();
        assert_eq!(search.default_chords, vec!["ctrl-shift-f"]);
        assert_eq!(search.effective_chords, Vec::<String>::new());
        assert_eq!(search.context.as_deref(), Some("Terminal"));
        assert!(search.is_unbound);
        assert!(search.is_customized);
    }

    #[test]
    fn registry_conflict_detection_merges_core_defaults_and_plugin_commands() {
        let mut reg = CommandRegistry::new();
        reg.register(
            CommandSpec::new("split.right", "pawsh.split_panes", "Split Right")
                .with_keybinding(KeybindingSpec::new("cmd-d", "ctrl-shift-d")),
        );

        let core_defaults = vec![KeybindingEntry::new("core.new_tab", "ctrl-shift-t")];
        let mut overrides = KeybindingsConfig::new();
        overrides.bind("split.right", "Shift+Ctrl+T");

        let conflicts =
            reg.detect_keybinding_conflicts(&overrides, &core_defaults, KeybindingPlatform::Other);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].normalized_chord, "ctrl-shift-t");
        assert_eq!(conflicts[0].first_action_id, "core.new_tab");
        assert_eq!(conflicts[0].second_action_id, "split.right");
    }
}
