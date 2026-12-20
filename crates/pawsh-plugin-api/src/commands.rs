use pawsh_core::PluginId;
use serde::{Deserialize, Serialize};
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
        #[cfg(target_os = "macos")]
        {
            self.shortcut_hint_macos.as_deref()
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.shortcut_hint_other.as_deref()
        }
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
}
