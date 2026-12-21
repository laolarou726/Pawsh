//! Shared state and plugin-private UI messages for `pawsh.shortcuts_hud`.

use crate::config::{HoldTriggerKey, ShortcutsHudConfig};
use pawsh_plugin_api::CommandId;
use pawsh_ui::components::TextEditState;

/// Presentation lifecycle state of the Shortcuts Quick Reference HUD overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HudMode {
    /// Overlay is closed.
    #[default]
    Closed,
    /// Overlay was opened by holding the trigger key; releasing the key dismisses it immediately.
    HoldPreview,
    /// Overlay is pinned open (via Pin button, Preview button, or `shortcuts_hud.toggle` shortcut)
    /// with live search filtering and clickable commands.
    Pinned,
}

impl HudMode {
    #[inline]
    pub const fn is_open(self) -> bool {
        !matches!(self, Self::Closed)
    }
}

/// Plugin-private messages dispatched via `HostAction::plugin_message(PLUGIN_ID, msg)`.
#[derive(Clone, Debug)]
pub enum HudMessage {
    /// One-shot hold timer elapsed with generation sequence `seq`.
    HoldTimerFired(u64),
    /// Promote an active `HoldPreview` into interactive `Pinned` mode.
    PinHud,
    /// Dismiss the Shortcuts HUD overlay.
    CloseHud,
    /// Close the HUD and invoke the selected active command.
    InvokeCommand(CommandId),
    /// Close the HUD and jump to the `Shortcuts` Preferences tab.
    OpenSettings,
    /// Close the HUD and jump to Core's interactive `Keybindings` editor tab.
    OpenKeybindingsEditor,
    /// Focus the Pinned-mode search filter input.
    FocusFilter,
    /// Update search filter caret / selection offsets from mouse interaction.
    SetFilterSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    /// Clear the Pinned-mode search query.
    ClearFilter,
    /// Settings mutations (persisted via `HostAction::SavePluginConfig`).
    SetEnabled(bool),
    SetTriggerKey(HoldTriggerKey),
    SetHoldDelayMs(u64),
    SetShowUnbound(bool),
    /// Open the Shortcuts HUD in `Pinned` mode directly from Preferences for live testing.
    PreviewHud,
    /// Restore all Shortcuts HUD settings to defaults.
    ResetDefaults,
}

/// Thread-safe state shared between [`crate::ShortcutsHudPlugin`] and [`crate::ShortcutsHudUiPlugin`].
#[derive(Clone, Debug, Default)]
pub struct ShortcutsHudShared {
    pub config: ShortcutsHudConfig,
    pub mode: HudMode,
    /// Last non-closed mode rendered so host `PresenceSlot` exit animations fade cleanly
    /// without blanking the card contents mid-exit.
    pub last_rendered_mode: HudMode,
    pub filter: TextEditState,
    pub filter_focused: bool,
}

impl ShortcutsHudShared {
    pub fn activate_with(&mut self, raw_config: Option<&toml::Value>) {
        self.config = ShortcutsHudConfig::from_toml(raw_config);
        self.mode = HudMode::Closed;
        self.last_rendered_mode = HudMode::Closed;
        self.filter.clear();
        self.filter_focused = false;
    }

    pub fn deactivate(&mut self) {
        self.mode = HudMode::Closed;
        self.last_rendered_mode = HudMode::Closed;
        self.filter.clear();
        self.filter_focused = false;
    }

    pub fn open_hold_preview(&mut self) {
        self.mode = HudMode::HoldPreview;
        self.last_rendered_mode = HudMode::HoldPreview;
        self.filter.clear();
        self.filter_focused = false;
    }

    pub fn open_pinned(&mut self) {
        self.mode = HudMode::Pinned;
        self.last_rendered_mode = HudMode::Pinned;
        self.filter.clear();
        self.filter_focused = true;
    }

    pub fn pin_from_preview(&mut self) {
        self.mode = HudMode::Pinned;
        self.last_rendered_mode = HudMode::Pinned;
        self.filter_focused = true;
    }

    /// Marks the HUD closed while retaining `last_rendered_mode` and `filter` text until the next
    /// open so host `PresenceSlot` exit animations never flash blank.
    pub fn close(&mut self) {
        self.mode = HudMode::Closed;
        self.filter_focused = false;
    }

    /// Returns the mode to paint inside `render_overlay` (falls back to `last_rendered_mode`
    /// while the host runs an exit fade animation).
    #[inline]
    pub const fn display_mode(&self) -> HudMode {
        match self.mode {
            HudMode::Closed => match self.last_rendered_mode {
                HudMode::Closed => HudMode::HoldPreview,
                other => other,
            },
            other => other,
        }
    }
}
