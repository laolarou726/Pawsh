//! GPUI 0.3 UI Plugin extension traits, deferred `HostActionSink`, dynamic
//! `DispatchPluginCommand` action, read-only `WorkspaceRenderView`, and active-only
//! indexed `UiExtensionRegistry`.

use crate::motion::MotionPolicy;
use crate::theme_runtime::ResolvedTheme;
use gpui::{Action, AnyElement, App, Keystroke, Pixels, Size, Window};
use pawsh_config::TerminalSettings;
use pawsh_core::{
    ConnectionState, LayoutNode, PaneId, PluginId, SessionId, SessionTarget, SurfaceStyle, TabId,
    TerminalSize, ThemePalette,
};
use pawsh_plugin_api::{
    CommandId, CommandRegistry, HostAction, HostEvent, OverlayId, PluginCapabilities,
    PluginDescriptor, QuickConnectProvider, SettingsTabDescriptor, StatusAlign, TitlebarSlot,
};
use std::any::Any;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// Deferred action sink backed by `WeakEntity<PawshWorkbench>`.
pub type HostActionSink = Rc<dyn Fn(HostAction, &mut Window, &mut App) + 'static>;

/// Wraps a closure in a [`HostActionSink`].
pub fn host_action_sink(
    f: impl Fn(HostAction, &mut Window, &mut App) + 'static,
) -> HostActionSink {
    Rc::new(f)
}

/// Dynamic GPUI 0.3 action routing any plugin-registered keybinding cleanly (`no_json` avoids `schemars`).
#[derive(Clone, Debug, PartialEq, Eq, Action)]
#[action(namespace = pawsh, no_json)]
pub struct DispatchPluginCommand {
    pub command_id: String,
}

/// Lightweight tab view-model passed to titlebar/tab-badge plugin hooks (zero grid clones).
#[derive(Clone, Debug)]
pub struct TabSummary {
    pub id: TabId,
    pub title: String,
    pub transport_id: String,
    pub icon_path: Option<String>,
    pub color_tag: Option<String>,
    pub connection_state: ConnectionState,
    pub pane_count: usize,
    pub is_active: bool,
}

/// Lightweight session metadata for the active pane (status bar, pane headers, plugins).
#[derive(Clone, Debug)]
pub struct SessionSummary {
    pub id: SessionId,
    pub target: SessionTarget,
    pub title: String,
    pub detail_text: Option<String>,
    pub connection_state: ConnectionState,
    pub size: TerminalSize,
}

/// Lightweight entry describing an open pane/session across workspace tabs (used by sidebar plugins).
#[derive(Clone, Debug)]
pub struct ActiveSessionSummary {
    pub tab_id: TabId,
    pub pane_id: PaneId,
    pub session_id: SessionId,
    pub transport_id: String,
    pub icon_path: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub connection_state: ConnectionState,
    pub is_active: bool,
}

/// Output returned by a sidebar plugin panel (includes animating flag so Core defers PTY resize).
pub struct SidebarRenderOutput {
    pub element: AnyElement,
    pub is_animating: bool,
}

/// Read-only view of workspace state passed into UI plugin render & input hooks.
pub struct WorkspaceRenderView<'a> {
    pub theme: &'a Arc<ResolvedTheme>,
    pub motion: &'a MotionPolicy,
    pub terminal_settings: &'a TerminalSettings,
    pub tabs: &'a [TabSummary],
    pub active_tab: TabId,
    pub active_pane: Option<PaneId>,
    pub active_session: Option<&'a SessionSummary>,
    pub all_sessions: &'a [ActiveSessionSummary],
    pub zoomed_pane: Option<PaneId>,
    pub font_zoom_percent: Option<u16>,
    pub window_focused: bool,
    pub viewport_size: Size<Pixels>,
    pub active_overlay: Option<&'a OverlayId>,
    pub active_popover: Option<&'a OverlayId>,
    pub settings_open: bool,
    /// Active Preferences tab slug (`"terminal"`, `"plugins"`, `"themes"`, `"colors"`, `"acrylic"`, ...).
    pub active_settings_tab: Option<&'a str>,
    pub reduce_motion: bool,
    pub commands: &'a CommandRegistry,
    pub quick_connect: &'a [Arc<dyn QuickConnectProvider>],
    pub plugin_descriptors: &'a [PluginDescriptor],
}

/// Complete GPUI 0.3 UI plugin trait covering all visual & interactive extension points.
///
/// Every method defaults to a zero-cost no-op, and [`UiExtensionRegistry`] ONLY indexes
/// active plugins declaring the matching [`PluginCapabilities`] bits.
pub trait UiPlugin: 'static {
    fn id(&self) -> PluginId;

    /// Capability bits declared by this UI plugin (must match its paired [`pawsh_plugin_api::PawshPlugin`]).
    fn capabilities(&self) -> PluginCapabilities;

    /// Activation priority (lower renders earlier in titlebar/status/settings slots).
    fn priority(&self) -> i32 {
        100
    }

    /// Called on the GPUI thread when activated at startup or toggled ON live.
    fn on_activate(
        &mut self,
        _config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        Vec::new()
    }

    /// Called on the GPUI thread when toggled OFF live (drop caches, cancel timers, emit cleanup actions).
    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        Vec::new()
    }

    /// Handle plugin-private messages dispatched via [`HostAction::PluginMessage`].
    fn handle_message(
        &mut self,
        _msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        Vec::new()
    }

    /// Handle non-hot-path [`HostEvent`]s on the GPUI thread (e.g. `SessionTransportEvent`, `CliFlag`).
    fn handle_event(
        &mut self,
        _event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        Vec::new()
    }

    /// Execute a command owned by this plugin (from keybinding, titlebar button, or command palette).
    fn handle_command(
        &mut self,
        _command_id: &CommandId,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        Vec::new()
    }

    /// Intercept keyboard events when this plugin owns text input focus or an active overlay.
    /// Returning `Some(actions)` consumes the keystroke; `None` allows fallthrough to the terminal.
    fn handle_key_down(
        &mut self,
        _keystroke: &Keystroke,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        None
    }

    /// Intercept clipboard paste when a plugin text input is currently focused.
    fn handle_paste(
        &mut self,
        _text: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        None
    }

    // --- 9 Visual Contribution Points ---

    /// 1. Titlebar slot controls (`TitlebarSlot::Left`, `TitlebarSlot::Right`).
    fn render_titlebar_slot(
        &self,
        _slot: TitlebarSlot,
        _view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        Vec::new()
    }

    /// 2. Optional badge rendered inside each tab pill (e.g. split pane count).
    fn render_tab_badge(
        &self,
        _tab: &TabSummary,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<AnyElement> {
        None
    }

    /// 3. Collapsible workspace sidebar panel.
    fn render_sidebar(
        &mut self,
        _view: &WorkspaceRenderView<'_>,
        _window: &Window,
        _sink: &HostActionSink,
    ) -> Option<SidebarRenderOutput> {
        None
    }

    /// 4. Workspace pane layout strategy (e.g. recursive split panes).
    fn render_workspace_layout(
        &self,
        _layout: &LayoutNode,
        _focused_pane: PaneId,
        _view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
        _render_leaf: &mut dyn FnMut(PaneId, SessionId, bool) -> AnyElement,
    ) -> Option<AnyElement> {
        None
    }

    /// 5. Bottom status bar container receiving pre-collected left/right status segments.
    ///
    /// Override [`Self::provides_bottom_bar_shell`] to return `true` when providing the bottom bar shell.
    fn provides_bottom_bar_shell(&self) -> bool {
        false
    }

    fn render_bottom_bar(
        &self,
        _view: &WorkspaceRenderView<'_>,
        _left_segments: Vec<AnyElement>,
        _right_segments: Vec<AnyElement>,
        _sink: &HostActionSink,
    ) -> Option<AnyElement> {
        None
    }

    /// 6. Status bar segments (injected into `pawsh.status_bar` only when a bottom bar is active).
    fn render_status_segments(
        &self,
        _align: StatusAlign,
        _view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        Vec::new()
    }

    /// 7. Floating Z4 popovers & Z4/Z5 modals (invoked only when `active_overlay` / `active_popover` matches).
    fn render_overlay(
        &self,
        _overlay_id: &OverlayId,
        _view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Option<AnyElement> {
        None
    }

    /// 8. Tabs contributed to Core's Preferences slide-over drawer.
    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        Vec::new()
    }

    fn render_settings_tab(
        &self,
        _tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Option<AnyElement> {
        None
    }

    /// 9. Appearance, Surface & Motion providers (queried ONLY on change, never per cell/frame!).
    fn provide_theme_palette(&self) -> Option<ThemePalette> {
        None
    }

    fn decorate_surface(&self, _style: &mut SurfaceStyle) {}

    fn apply_window_surface(&self, _window: &mut Window, _is_light: bool) {}

    fn provide_motion_policy(&self) -> Option<MotionPolicy> {
        None
    }
}

struct UiPluginSlot {
    id: PluginId,
    caps: PluginCapabilities,
    priority: i32,
    active: bool,
    plugin: Box<dyn UiPlugin>,
}

/// Active-only indexed registry of GPUI [`UiPlugin`]s.
///
/// Rebuilds dense slot indices ONLY on plugin activation/deactivation so disabled plugins
/// incur zero iteration or dispatch overhead during rendering and input handling.
#[derive(Default)]
pub struct UiExtensionRegistry {
    slots: Vec<UiPluginSlot>,
    index_by_id: HashMap<PluginId, usize>,

    // Active-only pre-sorted index lists (empty when all plugins are disabled -> 1ns branch check)
    active_all: Vec<usize>,
    active_titlebar: Vec<usize>,
    active_sidebar: Vec<usize>,
    active_layout: Vec<usize>,
    active_bottom_bar: Vec<usize>,
    active_status_segments: Vec<usize>,
    active_overlays: Vec<usize>,
    active_settings: Vec<usize>,
    active_theme: Vec<usize>,
    active_surface: Vec<usize>,
    active_motion: Vec<usize>,
    cached_settings_tabs: Vec<SettingsTabDescriptor>,
}

impl UiExtensionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, plugin: Box<dyn UiPlugin>) {
        let id = plugin.id();
        let caps = plugin.capabilities();
        let priority = plugin.priority();
        if self.index_by_id.contains_key(&id) {
            return;
        }
        let idx = self.slots.len();
        self.index_by_id.insert(id.clone(), idx);
        self.slots.push(UiPluginSlot {
            id,
            caps,
            priority,
            active: false,
            plugin,
        });
    }

    pub fn activate(
        &mut self,
        id: &PluginId,
        config: Option<&toml::Value>,
        config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Some(&idx) = self.index_by_id.get(id) else {
            return Vec::new();
        };
        if self.slots[idx].active {
            return Vec::new();
        }
        let actions = self.slots[idx]
            .plugin
            .on_activate(config, config_root, window, cx);
        self.slots[idx].active = true;
        self.rebuild_indices();
        actions
    }

    pub fn deactivate(
        &mut self,
        id: &PluginId,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Some(&idx) = self.index_by_id.get(id) else {
            return Vec::new();
        };
        if !self.slots[idx].active {
            return Vec::new();
        }
        let actions = self.slots[idx].plugin.on_deactivate(window, cx);
        self.slots[idx].active = false;
        self.rebuild_indices();
        actions
    }

    pub fn is_active(&self, id: &PluginId) -> bool {
        self.index_by_id
            .get(id)
            .is_some_and(|&idx| self.slots[idx].active)
    }

    pub fn active_plugin_ids(&self) -> Vec<&PluginId> {
        self.active_all
            .iter()
            .map(|&idx| &self.slots[idx].id)
            .collect()
    }

    pub fn has_surface_decorator(&self) -> bool {
        !self.active_surface.is_empty()
    }

    pub fn has_bottom_bar(&self) -> bool {
        !self.active_bottom_bar.is_empty()
    }

    pub fn handle_message(
        &mut self,
        id: &PluginId,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Some(&idx) = self.index_by_id.get(id) else {
            return Vec::new();
        };
        if !self.slots[idx].active {
            return Vec::new();
        }
        self.slots[idx].plugin.handle_message(msg, window, cx)
    }

    pub fn handle_event(
        &mut self,
        event: &HostEvent,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        if self.active_all.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for &idx in &self.active_all {
            out.extend(self.slots[idx].plugin.handle_event(event, window, cx));
        }
        out
    }

    pub fn handle_command(
        &mut self,
        owner: &PluginId,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Some(&idx) = self.index_by_id.get(owner) else {
            return Vec::new();
        };
        if !self.slots[idx].active {
            return Vec::new();
        }
        self.slots[idx]
            .plugin
            .handle_command(command_id, view, window, cx)
    }

    pub fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if self.active_all.is_empty() {
            return None;
        }
        for &idx in &self.active_all {
            if let Some(actions) = self.slots[idx]
                .plugin
                .handle_key_down(keystroke, view, window, cx)
            {
                return Some(actions);
            }
        }
        None
    }

    pub fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if self.active_all.is_empty() {
            return None;
        }
        for &idx in &self.active_all {
            if let Some(actions) = self.slots[idx].plugin.handle_paste(text, view) {
                return Some(actions);
            }
        }
        None
    }

    pub fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if self.active_titlebar.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for &idx in &self.active_titlebar {
            out.extend(self.slots[idx].plugin.render_titlebar_slot(slot, view, sink));
        }
        out
    }

    pub fn render_tab_badges(
        &self,
        tab: &TabSummary,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<AnyElement> {
        if self.active_titlebar.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for &idx in &self.active_titlebar {
            if let Some(el) = self.slots[idx].plugin.render_tab_badge(tab, view) {
                out.push(el);
            }
        }
        out
    }

    pub fn render_sidebars(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Vec<SidebarRenderOutput> {
        if self.active_sidebar.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for &idx in &self.active_sidebar {
            if let Some(sb) = self.slots[idx].plugin.render_sidebar(view, window, sink) {
                out.push(sb);
            }
        }
        out
    }

    pub fn render_workspace_layout(
        &self,
        layout: &LayoutNode,
        focused_pane: PaneId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
        render_leaf: &mut dyn FnMut(PaneId, SessionId, bool) -> AnyElement,
    ) -> Option<AnyElement> {
        for &idx in &self.active_layout {
            if let Some(el) = self.slots[idx]
                .plugin
                .render_workspace_layout(layout, focused_pane, view, sink, render_leaf)
            {
                return Some(el);
            }
        }
        None
    }

    pub fn render_bottom_bar(
        &self,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if self.active_bottom_bar.is_empty() {
            return None;
        }
        let mut left = Vec::new();
        let mut right = Vec::new();
        for &idx in &self.active_status_segments {
            left.extend(
                self.slots[idx]
                    .plugin
                    .render_status_segments(StatusAlign::Left, view, sink),
            );
            right.extend(
                self.slots[idx]
                    .plugin
                    .render_status_segments(StatusAlign::Right, view, sink),
            );
        }
        for &idx in &self.active_bottom_bar {
            if let Some(el) = self.slots[idx]
                .plugin
                .render_bottom_bar(view, left, right, sink)
            {
                return Some(el);
            }
            left = Vec::new();
            right = Vec::new();
        }
        None
    }

    pub fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if self.active_overlays.is_empty() {
            return None;
        }
        for &idx in &self.active_overlays {
            if let Some(el) = self.slots[idx]
                .plugin
                .render_overlay(overlay_id, view, sink)
            {
                return Some(el);
            }
        }
        None
    }

    pub fn settings_tabs(&self) -> &[SettingsTabDescriptor] {
        &self.cached_settings_tabs
    }

    pub fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        for &idx in &self.active_settings {
            if let Some(el) = self.slots[idx]
                .plugin
                .render_settings_tab(tab_id, view, sink)
            {
                return Some(el);
            }
        }
        None
    }

    /// Computes the active [`ResolvedTheme`] from active theme/surface plugins (or returns Core's
    /// zero-cost static default when neither plugin is active).
    pub fn resolve_appearance(&self) -> Arc<ResolvedTheme> {
        if self.active_theme.is_empty() && self.active_surface.is_empty() {
            return ResolvedTheme::core_default();
        }
        let palette = self
            .active_theme
            .iter()
            .find_map(|&idx| self.slots[idx].plugin.provide_theme_palette())
            .unwrap_or_else(ThemePalette::core_default);
        let mut surface = SurfaceStyle::core_opaque();
        for &idx in &self.active_surface {
            self.slots[idx].plugin.decorate_surface(&mut surface);
        }
        Arc::new(ResolvedTheme::resolve(&palette, &surface))
    }

    /// Applies OS window backdrop via active surface decorator plugins, or resets to Core opaque.
    pub fn apply_window_surface(&self, window: &mut Window, is_light: bool) {
        if self.active_surface.is_empty() {
            crate::window_chrome::apply_opaque_surface(window);
            return;
        }
        for &idx in &self.active_surface {
            self.slots[idx]
                .plugin
                .apply_window_surface(window, is_light);
        }
    }

    /// Resolves active [`MotionPolicy`] (returns [`MotionPolicy::instant()`] when `pawsh.motion` is disabled).
    pub fn resolve_motion_policy(&self) -> MotionPolicy {
        self.active_motion
            .iter()
            .find_map(|&idx| self.slots[idx].plugin.provide_motion_policy())
            .unwrap_or_else(MotionPolicy::instant)
    }

    fn rebuild_indices(&mut self) {
        self.active_all.clear();
        self.active_titlebar.clear();
        self.active_sidebar.clear();
        self.active_layout.clear();
        self.active_bottom_bar.clear();
        self.active_status_segments.clear();
        self.active_overlays.clear();
        self.active_settings.clear();
        self.active_theme.clear();
        self.active_surface.clear();
        self.active_motion.clear();
        self.cached_settings_tabs.clear();

        let mut active_sorted: Vec<(i32, usize)> = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.active)
            .map(|(i, s)| (s.priority, i))
            .collect();
        active_sorted.sort_by_key(|&(prio, idx)| (prio, idx));

        for (_, idx) in active_sorted {
            let caps = self.slots[idx].caps;
            self.active_all.push(idx);
            if caps.contains(PluginCapabilities::TITLEBAR_UI) {
                self.active_titlebar.push(idx);
            }
            if caps.contains(PluginCapabilities::SIDEBAR_UI) {
                self.active_sidebar.push(idx);
            }
            if caps.contains(PluginCapabilities::WORKSPACE_LAYOUT) {
                self.active_layout.push(idx);
            }
            if caps.contains(PluginCapabilities::STATUS_BAR_UI) {
                if self.slots[idx].plugin.provides_bottom_bar_shell() {
                    self.active_bottom_bar.push(idx);
                }
                self.active_status_segments.push(idx);
            }
            if caps.contains(PluginCapabilities::OVERLAY_UI) {
                self.active_overlays.push(idx);
            }
            if caps.contains(PluginCapabilities::SETTINGS_UI) {
                self.active_settings.push(idx);
                self.cached_settings_tabs
                    .extend(self.slots[idx].plugin.settings_tabs());
            }
            if caps.contains(PluginCapabilities::THEME_PROVIDER) {
                self.active_theme.push(idx);
            }
            if caps.contains(PluginCapabilities::SURFACE_EFFECTS) {
                self.active_surface.push(idx);
            }
            if caps.contains(PluginCapabilities::MOTION_EFFECTS) {
                self.active_motion.push(idx);
            }
        }
        self.cached_settings_tabs.sort_by_key(|t| t.priority);
    }
}
