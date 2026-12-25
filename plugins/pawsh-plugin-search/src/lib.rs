//! High-performance incremental Console Search plugin (`pawsh.search`) for Pawsh.
//!
//! Renders a compact floating per-pane search bar (`PANE_OVERLAY_UI`), runs SIMD-accelerated
//! scrollback searches asynchronously on `"pawsh-io"` via `TerminalSessionInspector` with
//! per-keystroke atomic cancellation, publishes viewport match snapshots into
//! `SearchOverlayStore` (shared lock-freely with `TerminalCanvas` and `pawsh.minimap`), and
//! frees 100% of search cache memory immediately on close (`Esc`).

pub mod config;
pub mod i18n;
pub mod overlay;
pub mod settings;
pub mod state;

pub use config::SearchPluginConfig;
pub use state::{
    PaneSearchSession, SearchCoordinator, SearchMessage, format_match_counter, nearest_match_index,
    step_match_index,
};

use gpui_kit::{AnyElement, App, AsyncWindowContext, Keystroke, Task, Window};
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, PawshPlugin,
    PluginActivateContext, PluginCapabilities, PluginCategory, PluginDeactivateContext,
    PluginInitContext, PluginManifest, PluginResult, SettingsSearchItem, SettingsTabDescriptor,
};
use pawsh_ui::{
    HostActionSink, IconName, PaneOverlayContext, TextEditOutcome, UiPlugin, WorkspaceRenderView,
};
use std::any::Any;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

pub const PLUGIN_ID: &str = "pawsh.search";
pub const TAB_SEARCH: &str = "search";

pub const CMD_OPEN: &str = "search.open";
pub const CMD_NEXT: &str = "search.next";
pub const CMD_PREV: &str = "search.prev";
pub const CMD_CLOSE: &str = "search.close";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::PANE_OVERLAY_UI
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::SERVICES);

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.search` sharing a single synchronized [`SearchCoordinator`].
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let coordinator = Arc::new(SearchCoordinator::default());
    (
        Box::new(SearchPlugin {
            coordinator: Arc::clone(&coordinator),
        }),
        Box::new(SearchUiPlugin::new(coordinator)),
    )
}

/// Zero-UI domain plugin registering commands, keybindings, hooks, and translations for `pawsh.search`.
pub struct SearchPlugin {
    coordinator: Arc<SearchCoordinator>,
}

impl PawshPlugin for SearchPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Console Search",
            version: env!("CARGO_PKG_VERSION"),
            description: "High-performance SIMD console scrollback search with viewport highlights, regex, whole-word, and match navigation.",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: CAPABILITIES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = SearchPluginConfig::from_toml(ctx.raw_config());
        {
            let mut st = self.coordinator.inner.write();
            st.active = true;
            st.config = cfg;
        }
        self.coordinator.sync_services(ctx.services());

        ctx.subscribe_hooks(HookFlags::ON_SESSION_CLOSED | HookFlags::ON_LOCALE_CHANGED)?;

        ctx.register_command(
            CommandSpec::new(CMD_OPEN, PLUGIN_ID, "Find in Terminal")
                .with_description("Open or focus the high-performance console search bar")
                .with_category("Terminal")
                .with_icon(IconName::Search.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-f", "ctrl-shift-f"))
                .with_shortcut_hints("⌘F", "^⇧F"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_NEXT, PLUGIN_ID, "Find Next Match")
                .with_description("Jump to the next console search match")
                .with_category("Terminal")
                .with_icon(IconName::ChevronDown.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-g", "f3"))
                .with_shortcut_hints("⌘G", "F3"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_PREV, PLUGIN_ID, "Find Previous Match")
                .with_description("Jump to the previous console search match")
                .with_category("Terminal")
                .with_icon(IconName::ChevronUp.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-shift-g", "shift-f3"))
                .with_shortcut_hints("⌘⇧G", "⇧F3"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_CLOSE, PLUGIN_ID, "Close Console Search")
                .with_description(
                    "Close the active console search bar and free cached search pages",
                )
                .with_category("Terminal")
                .with_icon(IconName::Close.asset_path()),
        )?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.coordinator.inner.write().active = false;
        let _ = self.coordinator.close_all();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        self.coordinator.inner.write().config = SearchPluginConfig::from_toml(Some(config));
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionClosed { session_id } => {
                self.coordinator.close_for_session(*session_id)
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.search`.
pub struct SearchUiPlugin {
    coordinator: Arc<SearchCoordinator>,
    sink_slot: Rc<RefCell<Option<HostActionSink>>>,
    wakeup_task: Option<Task<()>>,
}

impl SearchUiPlugin {
    pub fn new(coordinator: Arc<SearchCoordinator>) -> Self {
        Self {
            coordinator,
            sink_slot: Rc::new(RefCell::new(None)),
            wakeup_task: None,
        }
    }

    fn save_config_action(config: SearchPluginConfig) -> HostAction {
        HostAction::SavePluginConfig {
            plugin_id: PluginId::from(PLUGIN_ID),
            config: config.to_toml(),
        }
    }

    fn ensure_wakeup_task(&mut self, window: &mut Window, cx: &mut App) {
        if self.wakeup_task.is_some() || cx.is_test() {
            return;
        }
        let coordinator = Arc::clone(&self.coordinator);
        let notify = Arc::clone(&coordinator.result_notify);
        let sink_slot = Rc::clone(&self.sink_slot);

        // Zero-polling event-driven wakeup: sleeps until a background search finishes.
        self.wakeup_task = Some(window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
            loop {
                notify.notified().await;
                if !coordinator.inner.read().active {
                    break;
                }
                let actions = coordinator.drain_pending_actions();
                if actions.is_empty() {
                    continue;
                }
                let sink = sink_slot.borrow().clone();
                let res = cx.update(|window, app| {
                    if let Some(s) = sink {
                        for action in actions {
                            s(action, window, app);
                        }
                    } else {
                        app.refresh_windows();
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        }));
    }

    fn process_message(&self, msg: SearchMessage) -> Vec<HostAction> {
        match msg {
            SearchMessage::FocusInput(session_id) => {
                if let Some(sess) = self.coordinator.inner.write().sessions.get_mut(&session_id) {
                    sess.input_focused = true;
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            SearchMessage::SetInputSelection {
                session_id,
                anchor,
                cursor,
            } => {
                if let Some(sess) = self.coordinator.inner.write().sessions.get_mut(&session_id) {
                    sess.input_focused = true;
                    sess.input.set_selection(anchor, cursor);
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            SearchMessage::ClearQuery(session_id) => {
                let changed = {
                    let mut st = self.coordinator.inner.write();
                    st.sessions.get_mut(&session_id).is_some_and(|sess| {
                        sess.input_focused = true;
                        let had = !sess.input.is_empty();
                        sess.input.clear();
                        had
                    })
                };
                if changed {
                    self.coordinator.schedule_search(session_id, false);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SearchMessage::ToggleCase(session_id) => {
                if let Some(sess) = self.coordinator.inner.write().sessions.get_mut(&session_id) {
                    sess.case_sensitive = !sess.case_sensitive;
                }
                self.coordinator.schedule_search(session_id, true);
                vec![HostAction::NotifyPluginUi]
            }
            SearchMessage::ToggleWholeWord(session_id) => {
                if let Some(sess) = self.coordinator.inner.write().sessions.get_mut(&session_id) {
                    sess.whole_word = !sess.whole_word;
                }
                self.coordinator.schedule_search(session_id, true);
                vec![HostAction::NotifyPluginUi]
            }
            SearchMessage::ToggleRegex(session_id) => {
                if let Some(sess) = self.coordinator.inner.write().sessions.get_mut(&session_id) {
                    sess.use_regex = !sess.use_regex;
                }
                self.coordinator.schedule_search(session_id, true);
                vec![HostAction::NotifyPluginUi]
            }
            SearchMessage::NextMatch(session_id) => self.coordinator.step_match(session_id, true),
            SearchMessage::PrevMatch(session_id) => self.coordinator.step_match(session_id, false),
            SearchMessage::Close(session_id) => self.coordinator.close_for_session(session_id),
            SearchMessage::SetConfig(cfg) => {
                self.coordinator.inner.write().config = cfg;
                vec![Self::save_config_action(cfg), HostAction::NotifyPluginUi]
            }
            SearchMessage::ResetDefaults => {
                let cfg = SearchPluginConfig::default();
                self.coordinator.inner.write().config = cfg;
                vec![Self::save_config_action(cfg), HostAction::NotifyPluginUi]
            }
        }
    }
}

impl UiPlugin for SearchUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        35
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_SESSION_CLOSED
            | HookFlags::ON_ACTIVE_PANE_CHANGED
            | HookFlags::ON_ACTIVE_TAB_CHANGED
            | HookFlags::ON_LOCALE_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return false;
        }
        let Some(sid) = view.active_session.map(|s| s.id) else {
            return false;
        };
        let st = self.coordinator.inner.read();
        st.sessions
            .get(&sid)
            .is_some_and(|sess| sess.open && sess.input_focused)
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        {
            let mut st = self.coordinator.inner.write();
            if !st.active {
                st.config = SearchPluginConfig::from_toml(config);
                st.active = true;
            }
        }
        self.ensure_wakeup_task(window, cx);
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.wakeup_task = None;
        *self.sink_slot.borrow_mut() = None;
        self.coordinator.inner.write().active = false;
        self.coordinator.result_notify.notify_waiters();
        self.coordinator.close_all()
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match event {
            HostEvent::SessionClosed { session_id } => {
                self.coordinator.close_for_session(*session_id)
            }
            HostEvent::ActivePaneChanged(_) | HostEvent::ActiveTabChanged(_) => {
                // Clicking back into a terminal pane blurs the search input while keeping
                // highlights visible so the user can interact/copy in the terminal seamlessly.
                let mut changed = false;
                for sess in self.coordinator.inner.write().sessions.values_mut() {
                    if sess.input_focused {
                        sess.input_focused = false;
                        changed = true;
                    }
                }
                if changed {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.coordinator.sync_services(view.services);
        self.ensure_wakeup_task(window, cx);

        let Some(active_session) = view.active_session else {
            return Vec::new();
        };
        let sid = active_session.id;

        match command_id.as_str() {
            CMD_OPEN => self.coordinator.open_for_session(sid),
            CMD_NEXT => self.coordinator.step_match(sid, true),
            CMD_PREV => self.coordinator.step_match(sid, false),
            CMD_CLOSE => self.coordinator.close_for_session(sid),
            _ => Vec::new(),
        }
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.ensure_wakeup_task(window, cx);
        let Ok(action) = msg.downcast::<SearchMessage>() else {
            return Vec::new();
        };
        self.process_message(*action)
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        let sid = view.active_session?.id;
        self.coordinator.sync_services(view.services);
        self.ensure_wakeup_task(window, cx);

        let (is_open, is_focused) = {
            let st = self.coordinator.inner.read();
            let sess = st.sessions.get(&sid)?;
            (sess.open, sess.input_focused)
        };
        if !is_open {
            return None;
        }

        // Pressing Escape while search is focused closes the search bar and frees its cache.
        if keystroke.key == "escape"
            && !keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.platform
            && is_focused
        {
            return Some(self.coordinator.close_for_session(sid));
        }

        if !is_focused {
            return None;
        }

        // Standard Alt+C / Alt+W / Alt+R search option toggles while search input is focused.
        if keystroke.modifiers.alt && !keystroke.modifiers.control && !keystroke.modifiers.platform
        {
            match keystroke.key.as_str() {
                "c" => return Some(self.process_message(SearchMessage::ToggleCase(sid))),
                "w" => return Some(self.process_message(SearchMessage::ToggleWholeWord(sid))),
                "r" => return Some(self.process_message(SearchMessage::ToggleRegex(sid))),
                _ => {}
            }
        }

        // Enter / Shift+Enter navigates matches directly.
        if keystroke.key == "enter"
            && !keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.platform
        {
            let forward = !keystroke.modifiers.shift;
            return Some(self.coordinator.step_match(sid, forward));
        }

        let outcome = {
            let mut st = self.coordinator.inner.write();
            let sess = st.sessions.get_mut(&sid)?;
            sess.input.handle_keystroke(keystroke, cx, false)
        };

        match outcome {
            TextEditOutcome::TextChanged => {
                self.coordinator.schedule_search(sid, true);
                Some(vec![HostAction::NotifyPluginUi])
            }
            TextEditOutcome::SelectionChanged => Some(vec![HostAction::NotifyPluginUi]),
            TextEditOutcome::Ignored => None,
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        let sid = view.active_session?.id;
        let st = self.coordinator.inner.read();
        let sess = st.sessions.get(&sid)?;
        if !sess.open || !sess.input_focused {
            return None;
        }
        Some(sess.input.copy_text(false).unwrap_or_default())
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        let sid = view.active_session?.id;
        self.coordinator.sync_services(view.services);
        let changed = {
            let mut st = self.coordinator.inner.write();
            let sess = st.sessions.get_mut(&sid)?;
            if !sess.open || !sess.input_focused {
                return None;
            }
            sess.input.insert_single_line(text)
        };
        if changed {
            self.coordinator.schedule_search(sid, true);
        }
        Some(vec![HostAction::NotifyPluginUi])
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        self.handle_paste(text, view)
    }

    fn render_pane_overlay(
        &self,
        ctx: &PaneOverlayContext<'_>,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        self.coordinator.sync_services(view.services);
        *self.sink_slot.borrow_mut() = Some(Rc::clone(sink));

        let session_opt = {
            let mut st = self.coordinator.inner.write();
            if !st.active {
                None
            } else if let Some(sess) = st.sessions.get_mut(&ctx.session_id)
                && sess.open
            {
                sess.last_viewport_abs_top = ctx.abs_top_line;
                Some(sess.clone())
            } else {
                None
            }
        };

        let Some(session) = session_opt else {
            return Vec::new();
        };

        // Leave generous breathing room on the right edge so the floating search bar never
        // covers a scrollbar or minimap rail (in either reserve-space or overlay minimap mode).
        vec![overlay::render_search_bar(
            ctx.session_id,
            &session,
            ctx.scrollbar_inset_px,
            view,
            sink,
        )]
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_SEARCH.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: i18n::SearchKey::TabLabel.key().to_string(),
            icon_path: Some(IconName::Search.asset_path().to_string()),
            priority: 64,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        use i18n::SearchKey as K;
        vec![
            SettingsSearchItem::new(TAB_SEARCH, K::SettingsDefaultsSection.key()).with_keywords([
                K::SettingsCaseDefault.key(),
                K::SettingsWordDefault.key(),
                K::SettingsRegexDefault.key(),
                "find",
                "regex",
                "case sensitive",
                "whole word",
            ]),
            SettingsSearchItem::new(TAB_SEARCH, K::SettingsBehaviorSection.key()).with_keywords([
                K::SettingsWrapAround.key(),
                K::SettingsAutoJump.key(),
            ]),
            SettingsSearchItem::new(TAB_SEARCH, K::SettingsShortcutsSection.key()).with_keywords(
                [
                    K::SettingsShortcutOpen.key(),
                    K::SettingsShortcutNext.key(),
                    K::SettingsShortcutPrev.key(),
                    K::SettingsShortcutClose.key(),
                ],
            ),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_SEARCH {
            return None;
        }
        let cfg = self.coordinator.inner.read().config;
        Some(settings::render_settings_tab(cfg, view, sink))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_plugin_api::PluginHost;
    use std::path::Path;

    #[test]
    fn plugin_lifecycle_registers_commands_keybindings_and_translations() {
        let mut host = PluginHost::new();
        let (domain, ui) = create_plugin();
        assert_eq!(domain.manifest().capabilities, ui.capabilities());

        let id = host.register(domain).unwrap();
        let cfg = pawsh_plugin_api::PluginsConfig::default();
        host.activate_plugin(&id, &cfg, Path::new(".")).unwrap();

        assert!(host.commands().get(&CommandId::new(CMD_OPEN)).is_some());
        assert!(host.commands().get(&CommandId::new(CMD_NEXT)).is_some());
        assert!(host.commands().get(&CommandId::new(CMD_PREV)).is_some());
        assert!(host.commands().get(&CommandId::new(CMD_CLOSE)).is_some());
        assert_eq!(host.commands().active_keybindings().len(), 3);

        host.deactivate_plugin(&id).unwrap();
        assert!(host.commands().get(&CommandId::new(CMD_OPEN)).is_none());
    }
}
