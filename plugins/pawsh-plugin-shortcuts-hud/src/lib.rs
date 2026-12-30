//! Hold-a-Key Keyboard Shortcuts Quick Reference HUD plugin (`pawsh.shortcuts_hud`) for Pawsh.
//!
//! Features:
//! - Hold a configurable modifier key (`Ctrl` on Windows/Linux, `⌘ Cmd` on macOS by default;
//!   configurable to `Ctrl`, `Alt`, `Cmd/Win`, or `Ctrl+Shift`) for a configurable delay (`600ms`
//!   default) to summon a frosted, scannable, 2-column Shortcuts Quick Reference HUD.
//! - Zero false positives: any non-modifier keypress (detected passively via
//!   `App::intercept_keystrokes` before GPUI keybindings), mouse click, extra modifier, or
//!   window focus loss immediately cancels pending hold timers.
//! - Releasing the modifier dismisses `HoldPreview` cleanly; clicking **Pin** (or toggling via
//!   `⌘/` / `Ctrl+Alt+/`) keeps the HUD open with live search filtering and clickable commands.
//! - Zero overhead when disabled: unregistering/deactivating drops the keystroke subscription
//!   and removes the plugin from `UiExtensionRegistry`'s active modifier observer index.

pub mod catalog;
pub mod config;
pub mod i18n;
pub mod overlay;
pub mod settings;
pub mod state;

pub use catalog::{
    ShortcutCategory, ShortcutEntry, build_shortcuts_catalog,
    build_shortcuts_catalog_with_overrides,
};
pub use config::{
    DEFAULT_HOLD_DELAY_MS, HOLD_DELAY_PRESETS_MS, HoldTriggerKey, MAX_HOLD_DELAY_MS,
    MIN_HOLD_DELAY_MS, ShortcutsHudConfig,
};
pub use state::{HudMessage, HudMode, ShortcutsHudShared};

use gpui_kit::{
    AnyElement, AnyWindowHandle, App, Keystroke, Modifiers, Subscription, Task, Window,
};
use parking_lot::RwLock;
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, OverlayId,
    PawshPlugin, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, SettingsSearchItem,
    SettingsTabDescriptor,
};
use pawsh_ui::{HostActionSink, IconName, ModifierCancelReason, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

pub const PLUGIN_ID: &str = "pawsh.shortcuts_hud";
pub const OVERLAY_HUD: &str = "pawsh.shortcuts_hud.overlay";
pub const TAB_SHORTCUTS_HUD: &str = "shortcuts_hud";

pub const CMD_TOGGLE_HUD: &str = "shortcuts_hud.toggle";
pub const CMD_OPEN_SETTINGS: &str = "shortcuts_hud.open_settings";

pub const ICON_SHORTCUTS_HUD: &str = "icons/pawsh-shortcuts-hud.svg";

const SVG_SHORTCUTS_HUD: &[u8] = IconName::Keyboard.svg_bytes();

const CAPABILITIES: PluginCapabilities = PluginCapabilities::OVERLAY_UI
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::CONFIG_STORAGE);

/// Constructs the paired zero-UI (`PawshPlugin`) and GPUI 0.3 (`UiPlugin`) instances for
/// `pawsh.shortcuts_hud`.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RwLock::new(ShortcutsHudShared::default()));
    (
        Box::new(ShortcutsHudPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(ShortcutsHudUiPlugin::new(shared)),
    )
}

/// Zero-UI lifecycle plugin declaring i18n bundles, custom keyboard SVG asset, and commands.
pub struct ShortcutsHudPlugin {
    shared: Arc<RwLock<ShortcutsHudShared>>,
}

impl PawshPlugin for ShortcutsHudPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Shortcuts Quick Reference HUD",
            version: env!("CARGO_PKG_VERSION"),
            description: "Hold a modifier key briefly to peek at all active Pawsh shortcuts, or pin the overlay to search and run actions.",
            author: "Pawsh",
            category: PluginCategory::Navigation,
            capabilities: CAPABILITIES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        ctx.register_svg_asset(ICON_SHORTCUTS_HUD, SVG_SHORTCUTS_HUD);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.shared.write().activate_with(ctx.raw_config());

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_HUD, PLUGIN_ID, "Show Keyboard Shortcuts")
                .with_description(
                    "Open or close the pinned Keyboard Shortcuts quick reference overlay",
                )
                .with_category("Navigation")
                .with_icon(IconName::Keyboard.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-/", "ctrl-alt-/"))
                .with_shortcut_hints("⌘/", "Ctrl+Alt+/"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_OPEN_SETTINGS, PLUGIN_ID, "Open Shortcuts HUD Settings")
                .with_description(
                    "Configure hold-to-peek trigger key, hold delay, and shortcut display options",
                )
                .with_category("Preferences")
                .with_icon(IconName::Keyboard.asset_path()),
        )?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.write().deactivate();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        self.shared.write().config = ShortcutsHudConfig::from_toml(Some(config));
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }
}

/// GPUI 0.3 UI companion plugin driving the hold-modifier detector, passive keystroke cancellation
/// observer, frosted Z5 overlay HUD, and `Shortcuts` Preferences tab.
pub struct ShortcutsHudUiPlugin {
    shared: Arc<RwLock<ShortcutsHudShared>>,
    hold_seq: Arc<AtomicU64>,
    hold_armed: Arc<AtomicBool>,
    hold_task: Option<Task<()>>,
    target_window: Arc<RwLock<Option<AnyWindowHandle>>>,
    keystroke_sub: Option<Subscription>,
}

impl ShortcutsHudUiPlugin {
    pub fn new(shared: Arc<RwLock<ShortcutsHudShared>>) -> Self {
        Self {
            shared,
            hold_seq: Arc::new(AtomicU64::new(0)),
            hold_armed: Arc::new(AtomicBool::new(false)),
            hold_task: None,
            target_window: Arc::new(RwLock::new(None)),
            keystroke_sub: None,
        }
    }

    fn overlay_matches(active_overlay: Option<&OverlayId>) -> bool {
        active_overlay.is_some_and(|id| id.as_str() == OVERLAY_HUD)
    }

    /// Cancels any pending hold timer while optionally resetting `hold_armed` (keep `hold_armed`
    /// set on in-flight keystrokes/clicks so the same held key cannot re-arm until released).
    fn cancel_pending_timer(&mut self, reset_armed: bool) {
        self.hold_seq.fetch_add(1, Ordering::AcqRel);
        self.hold_task = None;
        if reset_armed {
            self.hold_armed.store(false, Ordering::Release);
        }
    }

    fn sanitize_filter_text(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        for ch in raw.chars() {
            if matches!(ch, '\r' | '\n' | '\t') {
                out.push(' ');
            } else if !ch.is_control() {
                out.push(ch);
            }
        }
        out
    }
}

impl UiPlugin for ShortcutsHudUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        46
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::empty()
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        Self::overlay_matches(view.active_overlay)
    }

    fn observes_modifiers(&self) -> bool {
        true
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.shared.write().activate_with(config);
        self.cancel_pending_timer(true);
        *self.target_window.write() = Some(window.window_handle());

        // Passive keystroke interceptor running BEFORE GPUI keybindings and `on_key_down`:
        // cancels any pending hold timer immediately on ANY non-modifier keystroke (e.g.
        // `Ctrl+C`, `Cmd+T`, `Alt+1`, typing) without ever stopping event propagation.
        let hold_seq = Arc::clone(&self.hold_seq);
        let target_window = Arc::clone(&self.target_window);
        self.keystroke_sub = Some(cx.intercept_keystrokes(move |event, window, _cx| {
            let matches_window = target_window
                .read()
                .is_none_or(|handle| handle == window.window_handle());
            if matches_window && !event.keystroke.is_modifier_key() {
                hold_seq.fetch_add(1, Ordering::AcqRel);
            }
        }));

        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        let was_open = self.shared.read().mode.is_open();
        self.cancel_pending_timer(true);
        self.keystroke_sub = None;
        *self.target_window.write() = None;
        self.shared.write().deactivate();
        if was_open {
            vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
        } else {
            Vec::new()
        }
    }

    fn handle_modifiers_changed(
        &mut self,
        modifiers: Modifiers,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        sink: &HostActionSink,
        cx: &mut App,
    ) -> Vec<HostAction> {
        *self.target_window.write() = Some(window.window_handle());

        let hud_is_active_overlay = Self::overlay_matches(view.active_overlay);
        let (enabled, trigger, delay_ms, mode) = {
            let mut st = self.shared.write();
            // Self-heal if another overlay/action externally dismissed our overlay.
            if !hud_is_active_overlay && st.mode.is_open() {
                st.close();
            }
            (
                st.config.enabled,
                st.config.trigger_key,
                st.config.hold_delay_ms,
                st.mode,
            )
        };

        let trigger_matches = trigger.matches(modifiers);

        // 1. HoldPreview active: releasing the trigger (or adding any extra modifier) dismisses it.
        if mode == HudMode::HoldPreview {
            if !trigger_matches {
                self.cancel_pending_timer(true);
                self.shared.write().close();
                if hud_is_active_overlay {
                    return vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi];
                }
                return vec![HostAction::NotifyPluginUi];
            }
            return Vec::new();
        }

        // 2. Pinned mode stays open independently of modifier state.
        if mode == HudMode::Pinned {
            if !trigger_matches {
                self.cancel_pending_timer(true);
            }
            return Vec::new();
        }

        // 3. Closed state: release disarms and cancels any running timer.
        if !trigger_matches {
            self.cancel_pending_timer(true);
            return Vec::new();
        }

        // 4. Trigger is held alone: suppress if disabled, unfocused, another modal/popover/settings
        //    is open, or this hold gesture was already armed (avoid resetting timer on CapsLock).
        if !enabled
            || !window.is_window_active()
            || view.active_overlay.is_some()
            || view.active_popover.is_some()
            || view.settings_open
        {
            return Vec::new();
        }

        if self
            .hold_armed
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Vec::new();
        }

        let seq = self.hold_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let hold_seq = Arc::clone(&self.hold_seq);
        let shared = Arc::clone(&self.shared);
        let sink = Rc::clone(sink);

        self.hold_task = Some(window.spawn(cx, async move |cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay_ms))
                .await;
            if hold_seq.load(Ordering::Acquire) != seq {
                return;
            }
            let _ = cx.update(|window, cx| {
                if hold_seq.load(Ordering::Acquire) != seq {
                    return;
                }
                let should_fire = {
                    let st = shared.read();
                    st.config.enabled
                        && st.mode == HudMode::Closed
                        && window.is_window_active()
                        && trigger.matches(window.modifiers())
                };
                if should_fire {
                    sink(
                        HostAction::plugin_message(PLUGIN_ID, HudMessage::HoldTimerFired(seq)),
                        window,
                        cx,
                    );
                }
            });
        }));

        Vec::new()
    }

    fn handle_modifier_gesture_cancel(
        &mut self,
        reason: ModifierCancelReason,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match reason {
            ModifierCancelReason::MouseDown => {
                // Cancel pending hold timer (e.g. `Ctrl+Click` hyperlink) without disarming while
                // the key stays physically down; leaves already-open HUD untouched (scrim handles
                // outside clicks).
                self.cancel_pending_timer(false);
                Vec::new()
            }
            ModifierCancelReason::WindowBlur => {
                // Window lost OS focus (e.g. `Alt+Tab` / `Cmd+Tab`): always cancel pending timer
                // and dismiss transient `HoldPreview` immediately.
                self.cancel_pending_timer(true);
                let mut st = self.shared.write();
                if st.mode == HudMode::HoldPreview {
                    st.close();
                    return vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
        }
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_TOGGLE_HUD => {
                self.cancel_pending_timer(true);
                let mut st = self.shared.write();
                if Self::overlay_matches(view.active_overlay) {
                    st.close();
                    vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
                } else {
                    st.open_pinned();
                    vec![
                        HostAction::OpenOverlay(OverlayId::new(OVERLAY_HUD)),
                        HostAction::NotifyPluginUi,
                    ]
                }
            }
            CMD_OPEN_SETTINGS => {
                self.cancel_pending_timer(true);
                let mut st = self.shared.write();
                let was_open = Self::overlay_matches(view.active_overlay) || st.mode.is_open();
                st.close();
                let mut actions = Vec::new();
                if was_open {
                    actions.push(HostAction::CloseOverlay);
                }
                actions.push(HostAction::OpenSettingsTab(TAB_SHORTCUTS_HUD.to_string()));
                actions
            }
            _ => Vec::new(),
        }
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(msg) = msg.downcast::<HudMessage>() else {
            return Vec::new();
        };

        match *msg {
            HudMessage::HoldTimerFired(seq) => {
                if self.hold_seq.load(Ordering::Acquire) != seq || !window.is_window_active() {
                    return Vec::new();
                }
                let mut st = self.shared.write();
                if !st.config.enabled
                    || st.mode != HudMode::Closed
                    || !st.config.trigger_key.matches(window.modifiers())
                {
                    return Vec::new();
                }
                st.open_hold_preview();
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_HUD)),
                    HostAction::NotifyPluginUi,
                ]
            }
            HudMessage::PinHud => {
                self.cancel_pending_timer(true);
                self.shared.write().pin_from_preview();
                vec![HostAction::NotifyPluginUi]
            }
            HudMessage::CloseHud => {
                self.cancel_pending_timer(true);
                self.shared.write().close();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            HudMessage::InvokeCommand(cmd_id) => {
                self.cancel_pending_timer(true);
                self.shared.write().close();
                vec![
                    HostAction::CloseOverlay,
                    HostAction::InvokeCommand(cmd_id),
                    HostAction::NotifyPluginUi,
                ]
            }
            HudMessage::OpenSettings => {
                self.cancel_pending_timer(true);
                self.shared.write().close();
                vec![
                    HostAction::CloseOverlay,
                    HostAction::OpenSettingsTab(TAB_SHORTCUTS_HUD.to_string()),
                ]
            }
            HudMessage::OpenKeybindingsEditor => {
                self.cancel_pending_timer(true);
                self.shared.write().close();
                vec![
                    HostAction::CloseOverlay,
                    HostAction::OpenSettingsTab("keybindings".to_string()),
                ]
            }
            HudMessage::FocusFilter => {
                self.shared.write().filter_focused = true;
                vec![HostAction::NotifyPluginUi]
            }
            HudMessage::SetFilterSelection { anchor, cursor } => {
                let mut st = self.shared.write();
                st.filter_focused = true;
                st.filter.set_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            HudMessage::ClearFilter => {
                let mut st = self.shared.write();
                st.filter.clear();
                st.filter_focused = true;
                vec![HostAction::NotifyPluginUi]
            }
            HudMessage::SetEnabled(enabled) => {
                let mut st = self.shared.write();
                st.config.enabled = enabled;
                let was_preview = !enabled && st.mode == HudMode::HoldPreview;
                if was_preview {
                    st.close();
                }
                let mut actions =
                    HostAction::save_plugin_config_and_notify(PLUGIN_ID, st.config.to_toml());
                drop(st);
                if !enabled {
                    self.cancel_pending_timer(true);
                }
                if was_preview {
                    actions.insert(0, HostAction::CloseOverlay);
                }
                actions
            }
            HudMessage::SetTriggerKey(trigger_key) => {
                self.cancel_pending_timer(true);
                let mut st = self.shared.write();
                st.config.trigger_key = trigger_key;
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, st.config.to_toml())
            }
            HudMessage::SetHoldDelayMs(ms) => {
                self.cancel_pending_timer(true);
                let mut st = self.shared.write();
                st.config.hold_delay_ms = ms;
                st.config = st.config.clamped();
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, st.config.to_toml())
            }
            HudMessage::SetShowUnbound(show) => {
                let mut st = self.shared.write();
                st.config.show_unbound_commands = show;
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, st.config.to_toml())
            }
            HudMessage::PreviewHud => {
                self.cancel_pending_timer(true);
                self.shared.write().open_pinned();
                vec![
                    HostAction::CloseSettings,
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_HUD)),
                    HostAction::NotifyPluginUi,
                ]
            }
            HudMessage::ResetDefaults => {
                self.cancel_pending_timer(true);
                let mut st = self.shared.write();
                st.config = ShortcutsHudConfig::default();
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, st.config.to_toml())
            }
        }
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if !Self::overlay_matches(view.active_overlay) {
            return None;
        }

        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        if key == "escape" {
            self.cancel_pending_timer(true);
            self.shared.write().close();
            return Some(vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]);
        }

        let mode = self.shared.read().mode;
        if mode != HudMode::Pinned {
            // In `HoldPreview`, let non-Escape keys pass through cleanly while modifier release
            // dismisses the overlay.
            return None;
        }

        // In `Pinned` mode, route editing/selection/clipboard keystrokes to the search filter.
        let handled = {
            let mut st = self.shared.write();
            let outcome = st.filter.handle_keystroke(keystroke, cx, false);
            if outcome.is_handled() {
                st.filter_focused = true;
            }
            outcome.is_handled()
        };
        if handled {
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        // Let global Cmd/Ctrl shortcuts (e.g. `Cmd+/` toggle or `Cmd+K`) pass through cleanly.
        if mods.platform || mods.control {
            return None;
        }

        // Fallback single-line text insertion (e.g. Space when `key_char` is `None`).
        let text_to_insert: Option<&str> = if let Some(ch) = keystroke.key_char.as_deref() {
            if !ch.is_empty() && !ch.chars().all(char::is_control) {
                Some(ch)
            } else {
                None
            }
        } else if key == "space" {
            Some(" ")
        } else if key.chars().count() == 1 && !mods.alt {
            Some(key)
        } else {
            None
        };

        if let Some(text) = text_to_insert {
            let mut st = self.shared.write();
            st.filter.insert_str(text);
            st.filter_focused = true;
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        // Swallow stray keys while the Pinned modal is active so nothing leaks into the terminal.
        Some(Vec::new())
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !Self::overlay_matches(view.active_overlay) {
            return None;
        }
        let st = self.shared.read();
        if st.mode != HudMode::Pinned {
            return None;
        }
        Some(st.filter.copy_text(false).unwrap_or_default())
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !Self::overlay_matches(view.active_overlay) {
            return None;
        }
        let mut st = self.shared.write();
        if st.mode != HudMode::Pinned {
            return None;
        }
        let cleaned = Self::sanitize_filter_text(text);
        if cleaned.is_empty() {
            return Some(Vec::new());
        }
        st.filter.insert_str(&cleaned);
        st.filter_focused = true;
        Some(vec![HostAction::NotifyPluginUi])
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        self.handle_paste(text, view)
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if overlay_id.as_str() != OVERLAY_HUD {
            return None;
        }
        let st = self.shared.read();
        Some(overlay::render_shortcuts_hud_overlay(&st, view, sink))
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_SHORTCUTS_HUD.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: i18n::ShortcutsHudKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::Keyboard.asset_path().to_string()),
            priority: 46,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        use i18n::ShortcutsHudKey as K;
        vec![
            SettingsSearchItem::new(TAB_SHORTCUTS_HUD, K::SettingsEnabledTitle.key())
                .with_section(K::SettingsSectionHold.key())
                .with_keywords([
                    K::SettingsTriggerTitle.key(),
                    K::SettingsDelayTitle.key(),
                    K::TriggerCtrl.key(),
                    K::TriggerAlt.key(),
                    K::TriggerCmd.key(),
                    K::TriggerWin.key(),
                    K::TriggerSuper.key(),
                    K::TriggerCtrlShift.key(),
                    "cheatsheet",
                    "overlay",
                    "hud",
                ]),
            SettingsSearchItem::new(TAB_SHORTCUTS_HUD, K::SettingsShowUnboundTitle.key())
                .with_section(K::SettingsSectionDisplay.key())
                .with_keyword(K::SettingsPreviewBtn.key()),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_SHORTCUTS_HUD {
            return None;
        }
        let st = self.shared.read();
        Some(settings::render_settings_tab(&st, view, sink))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{IntoElement, ParentElement, Render, Styled, div, px, size};
    use pawsh_config::TerminalSettings;
    use pawsh_core::{I18nRegistry, TabId, ThemeTone, WindowId};
    use pawsh_plugin_api::{CommandRegistry, PluginHost, PluginsConfig, ServiceRegistry};
    use pawsh_ui::{MotionPolicy, ResolvedTheme, host_action_sink};
    use std::cell::RefCell;
    use std::path::PathBuf;

    struct EmptyView;
    impl Render for EmptyView {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            div()
        }
    }

    struct TestViewFixture {
        theme: Arc<ResolvedTheme>,
        motion: MotionPolicy,
        i18n: Arc<pawsh_core::I18nSnapshot>,
        terminal_settings: TerminalSettings,
        commands: CommandRegistry,
        services: ServiceRegistry,
        active_tab: TabId,
    }

    impl TestViewFixture {
        fn new() -> Self {
            Self {
                theme: ResolvedTheme::core_default(),
                motion: MotionPolicy::instant(),
                i18n: I18nRegistry::new().snapshot(),
                terminal_settings: TerminalSettings::default(),
                commands: CommandRegistry::new(),
                services: ServiceRegistry::new(),
                active_tab: TabId::new(),
            }
        }

        fn view<'a>(&'a self, active_overlay: Option<&'a OverlayId>) -> WorkspaceRenderView<'a> {
            WorkspaceRenderView {
                window_id: WindowId::new(),
                theme: &self.theme,
                motion: &self.motion,
                i18n: &self.i18n,
                system_tone: ThemeTone::Dark,
                system_accent: None,
                terminal_settings: &self.terminal_settings,
                active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
                chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                tabs: &[],
                active_tab: self.active_tab,
                active_pane: None,
                active_session: None,
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: size(px(1200.0), px(800.0)),
                active_overlay,
                active_popover: None,
                settings_open: false,
                active_settings_tab: None,
                active_settings_sub_section: None,
                settings_highlight_anchor: None,
                mcp_server_enabled: false,
                reduce_motion: false,
                commands: &self.commands,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &self.services,
            }
        }
    }

    #[test]
    fn plugin_manifest_capabilities_commands_and_clean_deactivate() {
        let mut host = PluginHost::new();
        let (plugin, ui) = create_plugin();
        assert_eq!(plugin.manifest().capabilities, ui.capabilities());
        assert!(ui.observes_modifiers());
        assert_eq!(ui.subscribed_events(), HookFlags::empty());

        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].label, "shortcuts_hud.settings.tab_label");

        let fixture = TestViewFixture::new();
        assert!(!ui.wants_input(&fixture.view(None)));
        let hud_overlay = OverlayId::new(OVERLAY_HUD);
        assert!(ui.wants_input(&fixture.view(Some(&hud_overlay))));

        host.register(plugin).expect("register shortcuts_hud");
        host.activate_configured(&PluginsConfig::default(), &PathBuf::from("/tmp/pawsh-hud"));
        assert!(host.is_active(&PluginId::from(PLUGIN_ID)));

        let cmd = host
            .commands()
            .get(&CommandId::from(CMD_TOGGLE_HUD))
            .expect("shortcuts_hud.toggle registered");
        assert_eq!(cmd.keybindings.len(), 1);
        assert_eq!(cmd.keybindings[0].macos, Some("cmd-/"));
        assert_eq!(cmd.keybindings[0].other, Some("ctrl-alt-/"));

        host.deactivate_plugin(&PluginId::from(PLUGIN_ID))
            .expect("deactivate shortcuts_hud");
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_HUD))
                .is_none()
        );
    }

    #[gpui_kit::test]
    fn hold_trigger_opens_hud_pin_persists_across_release_and_cancels_on_keystroke_or_blur(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let shared = Arc::new(RwLock::new(ShortcutsHudShared::default()));
        {
            let mut st = shared.write();
            st.config.trigger_key = HoldTriggerKey::Ctrl;
            st.config.hold_delay_ms = 500;
        }
        let ui = Rc::new(RefCell::new(ShortcutsHudUiPlugin::new(Arc::clone(&shared))));
        let fixture = TestViewFixture::new();
        let opened_count = Rc::new(RefCell::new(0usize));

        let win = cx.open_window(size(px(800.0), px(600.0)), |_, _| EmptyView);
        win.update(cx, |_, window, _| {
            window.activate_window();
        })
        .unwrap();
        cx.run_until_parked();

        let ui_for_sink = Rc::clone(&ui);
        let opened_for_sink = Rc::clone(&opened_count);
        let sink: HostActionSink = host_action_sink(move |action, window, cx| {
            if let HostAction::PluginMessage { payload, .. } = action {
                let emitted = ui_for_sink.borrow_mut().handle_message(payload, window, cx);
                for act in emitted {
                    if matches!(act, HostAction::OpenOverlay(ref id) if id.as_str() == OVERLAY_HUD)
                    {
                        *opened_for_sink.borrow_mut() += 1;
                    }
                }
            }
        });

        let ctrl_only = Modifiers {
            control: true,
            ..Modifiers::default()
        };

        // Activate plugin on this window.
        let cfg_toml = shared.read().config.to_toml();
        win.update(cx, |_, window, cx| {
            let _ = ui.borrow_mut().on_activate(
                Some(&cfg_toml),
                &PathBuf::from("/tmp/pawsh-hud-test"),
                window,
                cx,
            );
        })
        .unwrap();

        // 1. Pressing `Ctrl` + pressing non-modifier `c` (`Ctrl+C`) MUST cancel the hold timer.
        win.update(cx, |_, window, cx| {
            window.set_modifiers(ctrl_only);
            let view = fixture.view(None);
            let _ = ui
                .borrow_mut()
                .handle_modifiers_changed(ctrl_only, &view, window, &sink, cx);
        })
        .unwrap();
        cx.dispatch_keystroke(
            win.into(),
            Keystroke {
                modifiers: ctrl_only,
                key: "c".to_string(),
                key_char: None,
            },
        );
        cx.background_executor
            .advance_clock(Duration::from_millis(700));
        cx.run_until_parked();
        assert_eq!(
            *opened_count.borrow(),
            0,
            "Ctrl+C must never open Shortcuts HUD"
        );
        assert_eq!(shared.read().mode, HudMode::Closed);

        // Release Ctrl cleanly to disarm.
        win.update(cx, |_, window, cx| {
            window.set_modifiers(Modifiers::default());
            let view = fixture.view(None);
            let _ = ui.borrow_mut().handle_modifiers_changed(
                Modifiers::default(),
                &view,
                window,
                &sink,
                cx,
            );
        })
        .unwrap();

        // 2. Pressing `Ctrl` + MouseDown (`Ctrl+Click`) MUST cancel the hold timer.
        win.update(cx, |_, window, cx| {
            window.set_modifiers(ctrl_only);
            let view = fixture.view(None);
            let _ = ui
                .borrow_mut()
                .handle_modifiers_changed(ctrl_only, &view, window, &sink, cx);
            let _ = ui.borrow_mut().handle_modifier_gesture_cancel(
                ModifierCancelReason::MouseDown,
                window,
                cx,
            );
        })
        .unwrap();
        cx.background_executor
            .advance_clock(Duration::from_millis(700));
        cx.run_until_parked();
        assert_eq!(
            *opened_count.borrow(),
            0,
            "Ctrl+Click must never open Shortcuts HUD"
        );

        // Release Ctrl cleanly.
        win.update(cx, |_, window, cx| {
            window.set_modifiers(Modifiers::default());
            let view = fixture.view(None);
            let _ = ui.borrow_mut().handle_modifiers_changed(
                Modifiers::default(),
                &view,
                window,
                &sink,
                cx,
            );
        })
        .unwrap();

        // 3. Holding `Ctrl` undisturbed for >= 500ms MUST open HUD in `HoldPreview`.
        win.update(cx, |_, window, cx| {
            window.set_modifiers(ctrl_only);
            let view = fixture.view(None);
            let _ = ui
                .borrow_mut()
                .handle_modifiers_changed(ctrl_only, &view, window, &sink, cx);
        })
        .unwrap();
        cx.background_executor
            .advance_clock(Duration::from_millis(550));
        cx.run_until_parked();
        assert_eq!(*opened_count.borrow(), 1);
        assert_eq!(shared.read().mode, HudMode::HoldPreview);

        // 4. Releasing `Ctrl` while in `HoldPreview` MUST close HUD.
        let hud_overlay = OverlayId::new(OVERLAY_HUD);
        let closed_on_release = win
            .update(cx, |_, window, cx| {
                window.set_modifiers(Modifiers::default());
                let view = fixture.view(Some(&hud_overlay));
                let actions = ui.borrow_mut().handle_modifiers_changed(
                    Modifiers::default(),
                    &view,
                    window,
                    &sink,
                    cx,
                );
                actions
                    .iter()
                    .any(|a| matches!(a, HostAction::CloseOverlay))
            })
            .unwrap();
        assert!(closed_on_release);
        assert_eq!(shared.read().mode, HudMode::Closed);

        // 5. Hold again -> WindowBlur dismisses HoldPreview cleanly.
        win.update(cx, |_, window, cx| {
            window.set_modifiers(ctrl_only);
            let view = fixture.view(None);
            let _ = ui
                .borrow_mut()
                .handle_modifiers_changed(ctrl_only, &view, window, &sink, cx);
        })
        .unwrap();
        cx.background_executor
            .advance_clock(Duration::from_millis(550));
        cx.run_until_parked();
        assert_eq!(shared.read().mode, HudMode::HoldPreview);

        let closed_on_blur = win
            .update(cx, |_, window, cx| {
                let actions = ui.borrow_mut().handle_modifier_gesture_cancel(
                    ModifierCancelReason::WindowBlur,
                    window,
                    cx,
                );
                actions
                    .iter()
                    .any(|a| matches!(a, HostAction::CloseOverlay))
            })
            .unwrap();
        assert!(closed_on_blur);
        assert_eq!(shared.read().mode, HudMode::Closed);

        // 6. Hold again -> Pin -> release `Ctrl` -> HUD MUST stay open in `Pinned` mode!
        win.update(cx, |_, window, cx| {
            window.set_modifiers(ctrl_only);
            let view = fixture.view(None);
            let _ = ui
                .borrow_mut()
                .handle_modifiers_changed(ctrl_only, &view, window, &sink, cx);
        })
        .unwrap();
        cx.background_executor
            .advance_clock(Duration::from_millis(550));
        cx.run_until_parked();
        assert_eq!(shared.read().mode, HudMode::HoldPreview);

        let stayed_open = win
            .update(cx, |_, window, cx| {
                let _ = ui
                    .borrow_mut()
                    .handle_message(Box::new(HudMessage::PinHud), window, cx);
                assert_eq!(shared.read().mode, HudMode::Pinned);
                window.set_modifiers(Modifiers::default());
                let view = fixture.view(Some(&hud_overlay));
                let actions = ui.borrow_mut().handle_modifiers_changed(
                    Modifiers::default(),
                    &view,
                    window,
                    &sink,
                    cx,
                );
                !actions
                    .iter()
                    .any(|a| matches!(a, HostAction::CloseOverlay))
            })
            .unwrap();
        assert!(
            stayed_open,
            "Pinned HUD must stay open after releasing Ctrl"
        );
        assert_eq!(shared.read().mode, HudMode::Pinned);

        // 7. Deactivate cleans up subscription & closes active overlay.
        let deactivated_close = win
            .update(cx, |_, window, cx| {
                let actions = ui.borrow_mut().on_deactivate(window, cx);
                actions
                    .iter()
                    .any(|a| matches!(a, HostAction::CloseOverlay))
            })
            .unwrap();
        assert!(deactivated_close);
        assert_eq!(shared.read().mode, HudMode::Closed);
    }

    #[gpui_kit::test]
    fn overlay_and_settings_render_cleanly_with_zero_frames_on_instant_motion(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        struct HudRenderHarness {
            ui: ShortcutsHudUiPlugin,
            fixture: TestViewFixture,
            render_settings: bool,
        }

        impl Render for HudRenderHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut gpui_kit::Context<Self>,
            ) -> impl IntoElement {
                let hud_id = OverlayId::new(OVERLAY_HUD);
                let view = self.fixture.view(Some(&hud_id));
                let sink = host_action_sink(|_, _, _| {});
                let content = if self.render_settings {
                    self.ui
                        .render_settings_tab(TAB_SHORTCUTS_HUD, &view, &sink)
                        .expect("settings tab renders")
                } else {
                    self.ui
                        .render_overlay(&hud_id, &view, &sink)
                        .expect("overlay renders")
                };
                div().size_full().relative().child(content)
            }
        }

        let shared = Arc::new(RwLock::new(ShortcutsHudShared::default()));
        shared.write().open_hold_preview();

        let mut fixture = TestViewFixture::new();
        fixture.commands.register(
            CommandSpec::new("core.new_tab", "pawsh.core", "New Tab")
                .with_category("Terminal")
                .with_shortcut_hints("⌘T", "Ctrl+Shift+T"),
        );
        fixture.commands.register(
            CommandSpec::new(CMD_TOGGLE_HUD, PLUGIN_ID, "Show Keyboard Shortcuts")
                .with_category("Navigation")
                .with_keybinding(KeybindingSpec::new("cmd-/", "ctrl-alt-/"))
                .with_shortcut_hints("⌘/", "Ctrl+Alt+/"),
        );

        let shared_ref = Arc::clone(&shared);
        let win = cx.open_window(size(px(960.0), px(720.0)), move |_, _| HudRenderHarness {
            ui: ShortcutsHudUiPlugin::new(shared_ref),
            fixture,
            render_settings: false,
        });
        cx.run_until_parked();

        // MotionPolicy::instant() must schedule zero animation frames.
        let hold_frames = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(hold_frames, 0);

        // Switch to Pinned mode with search query and verify render.
        win.update(cx, |v, _, cx| {
            let mut st = v.ui.shared.write();
            st.open_pinned();
            st.filter.insert_str("tab");
            cx.notify();
        })
        .unwrap();
        cx.run_until_parked();

        // Switch to Settings tab render and verify clean layout.
        win.update(cx, |v, _, cx| {
            v.render_settings = true;
            cx.notify();
        })
        .unwrap();
        cx.run_until_parked();
    }
}
