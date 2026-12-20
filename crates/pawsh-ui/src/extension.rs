//! GPUI 0.3 UI Plugin extension traits, deferred `HostActionSink`, dynamic
//! `DispatchPluginCommand` action, read-only `WorkspaceRenderView`, and active-only
//! indexed `UiExtensionRegistry`.

use crate::motion::MotionPolicy;
use crate::theme_runtime::ResolvedTheme;
use gpui::{Action, AnyElement, App, Bounds, Keystroke, Pixels, Size, Window};
use pawsh_config::TerminalSettings;
use pawsh_core::{
    CommandBlockVisualSpan, ConnectionState, EnvironmentVisualStyle, I18nSnapshot, LayoutNode,
    PaneId, PluginId, RgbColor, RowHighlighter, SessionId, SessionTarget, SurfaceStyle, TabId,
    TerminalSize, ThemePalette, ThemeTone, WindowId,
};
use pawsh_plugin_api::{
    CommandId, CommandRegistry, HostAction, HostEvent, OverlayId, PluginCapabilities,
    PluginDescriptor, QuickConnectProvider, ServiceRegistry, SettingsTabDescriptor, StatusAlign,
    TerminalBarDock, TitlebarSlot,
};
use std::any::Any;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// Deferred action sink backed by `WeakEntity<PawshWorkbench>`.
pub type HostActionSink = Rc<dyn Fn(HostAction, &mut Window, &mut App) + 'static>;

/// Wraps a closure in a [`HostActionSink`].
pub fn host_action_sink(f: impl Fn(HostAction, &mut Window, &mut App) + 'static) -> HostActionSink {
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

/// Output returned by a sidebar or right-drawer plugin panel (includes animating flag so Core
/// defers PTY resize).
pub struct SidebarRenderOutput {
    pub element: AnyElement,
    pub is_animating: bool,
}

/// Cursor geometry & command-line snapshot for the currently focused terminal pane
/// (consumed by cursor-anchored popups such as `pawsh.intellisense`).
#[derive(Clone, Debug)]
pub struct ActiveCursorContext {
    pub pane_id: PaneId,
    pub session_id: SessionId,
    pub pane_bounds: Bounds<Pixels>,
    pub cursor_rect: Bounds<Pixels>,
    pub line_before_cursor: String,
    pub cwd: Option<Arc<str>>,
    pub in_alt_screen: bool,
}

/// Per-pane geometry & state passed into [`UiPlugin::render_pane_overlay`]
/// (consumed by `pawsh.command_blocks`, `pawsh.intellisense`, `pawsh.scp`,
/// `pawsh.env_isolation`, and subtle reconnect/notice badges).
#[derive(Clone, Debug)]
pub struct PaneOverlayContext<'a> {
    pub pane_id: PaneId,
    pub session_id: SessionId,
    pub target: &'a SessionTarget,
    pub pane_bounds: Bounds<Pixels>,
    pub cursor_rect: Bounds<Pixels>,
    pub cell_width: f32,
    pub line_height: f32,
    pub padding: f32,
    /// Sub-pixel vertical smooth-scroll offset in logical pixels (`0.0..line_height`).
    pub scroll_offset_y: f32,
    pub visible_blocks: &'a [CommandBlockVisualSpan],
    pub is_focused: bool,
    pub is_file_drag_over: bool,
    pub active_env_style: Option<&'a EnvironmentVisualStyle>,
}

/// Read-only view of workspace state passed into UI plugin render & input hooks.
pub struct WorkspaceRenderView<'a> {
    pub window_id: WindowId,
    pub theme: &'a Arc<ResolvedTheme>,
    pub motion: &'a MotionPolicy,
    pub i18n: &'a Arc<I18nSnapshot>,
    pub system_tone: ThemeTone,
    pub system_accent: Option<RgbColor>,
    pub terminal_settings: &'a TerminalSettings,
    pub tabs: &'a [TabSummary],
    pub active_tab: TabId,
    pub active_pane: Option<PaneId>,
    pub active_session: Option<&'a SessionSummary>,
    pub active_cursor: Option<&'a ActiveCursorContext>,
    pub active_env_style: Option<&'a EnvironmentVisualStyle>,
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
    pub services: &'a ServiceRegistry,
}

impl WorkspaceRenderView<'_> {
    /// Lock-free translation lookup against the frame's [`I18nSnapshot`].
    #[inline]
    pub fn t<'b>(&'b self, key: &'b str) -> Cow<'b, str> {
        self.i18n.t(key)
    }

    /// Lock-free formatted translation lookup against the frame's [`I18nSnapshot`].
    #[inline]
    pub fn t_args(&self, key: &str, args: &[(&str, &str)]) -> String {
        self.i18n.t_args(key, args)
    }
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

    /// Handle committed text input (keyboard typing and IME commits) when a plugin text input is focused.
    /// Defaults to [`Self::handle_paste`]; plugins whose paste behavior trims spaces or imports
    /// non-text payloads should override this.
    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        self.handle_paste(text, view)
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

    /// Tone-aware theme palette hook for follow-system theme providers.
    /// Defaults to [`Self::provide_theme_palette`].
    fn provide_theme_palette_for_tone(&self, _system_tone: ThemeTone) -> Option<ThemePalette> {
        self.provide_theme_palette()
    }

    /// Tone- and accent-aware theme palette hook for follow-system theme providers.
    /// Defaults to [`Self::provide_theme_palette_for_tone`].
    fn provide_theme_palette_for_appearance(
        &self,
        system_tone: ThemeTone,
        _system_accent: Option<RgbColor>,
    ) -> Option<ThemePalette> {
        self.provide_theme_palette_for_tone(system_tone)
    }

    fn decorate_surface(&self, _style: &mut SurfaceStyle) {}

    fn apply_window_surface(&self, _window: &mut Window, _is_light: bool) {}

    fn provide_motion_policy(&self) -> Option<MotionPolicy> {
        None
    }

    /// OS reduced-motion-aware motion policy provider hook.
    /// Defaults to [`Self::provide_motion_policy`].
    fn provide_motion_policy_for(&self, _os_reduce_motion: bool) -> Option<MotionPolicy> {
        self.provide_motion_policy()
    }

    // --- Wave 2 Extended Visual & Render-Pipeline Contribution Points ---

    /// Top or bottom workspace accessory bar (requires `PluginCapabilities::TERMINAL_BAR_UI`;
    /// e.g. `pawsh.telemetry`, `pawsh.broadcast`).
    fn render_terminal_bar(
        &self,
        _dock: TerminalBarDock,
        _view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        Vec::new()
    }

    /// Per-pane floating overlay layer (requires `PluginCapabilities::PANE_OVERLAY_UI`;
    /// e.g. command block gutter, IntelliSense popup, SCP drop zone, environment watermark).
    fn render_pane_overlay(
        &self,
        _ctx: &PaneOverlayContext<'_>,
        _view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        Vec::new()
    }

    /// Right-docked collapsible workspace drawer (requires `PluginCapabilities::WORKSPACE_VIEW`;
    /// e.g. session-bound SFTP panel).
    fn render_right_drawer(
        &mut self,
        _view: &WorkspaceRenderView<'_>,
        _window: &Window,
        _sink: &HostActionSink,
    ) -> Option<SidebarRenderOutput> {
        None
    }

    /// Full-tab or standalone-window workspace view (requires `PluginCapabilities::WORKSPACE_VIEW`;
    /// e.g. SSH Tunnels, standalone SFTP).
    fn render_workspace_view(
        &self,
        _view_id: &str,
        _bound_session: Option<SessionId>,
        _view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Option<AnyElement> {
        None
    }

    /// High-performance output row highlighter (requires `PluginCapabilities::ROW_HIGHLIGHTER`;
    /// queried ONLY on change / refresh, never per frame).
    fn provide_row_highlighter(&self) -> Option<Arc<dyn RowHighlighter>> {
        None
    }

    /// Visual environment isolation style resolver for a session target (requires
    /// `PluginCapabilities::ENV_ISOLATION`; Prod/Staging/Dev/custom).
    fn resolve_environment_style(&self, _target: &SessionTarget) -> Option<EnvironmentVisualStyle> {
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
    active_terminal_bars: Vec<usize>,
    active_pane_overlays: Vec<usize>,
    active_workspace_views: Vec<usize>,
    active_highlighters: Vec<usize>,
    active_env_isolation: Vec<usize>,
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

    pub fn has_terminal_bars(&self) -> bool {
        !self.active_terminal_bars.is_empty()
    }

    pub fn has_pane_overlays(&self) -> bool {
        !self.active_pane_overlays.is_empty()
    }

    pub fn has_workspace_views(&self) -> bool {
        !self.active_workspace_views.is_empty()
    }

    pub fn has_row_highlighter(&self) -> bool {
        !self.active_highlighters.is_empty()
    }

    pub fn has_env_isolation(&self) -> bool {
        !self.active_env_isolation.is_empty()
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

    pub fn handle_key_down_for_plugin(
        &mut self,
        plugin_id: &PluginId,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let &idx = self.index_by_id.get(plugin_id)?;
        if !self.slots[idx].active {
            return None;
        }
        self.slots[idx]
            .plugin
            .handle_key_down(keystroke, view, window, cx)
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

    pub fn handle_paste_for_plugin(
        &mut self,
        plugin_id: &PluginId,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let &idx = self.index_by_id.get(plugin_id)?;
        if !self.slots[idx].active {
            return None;
        }
        self.slots[idx].plugin.handle_paste(text, view)
    }

    pub fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if self.active_all.is_empty() {
            return None;
        }
        for &idx in &self.active_all {
            if let Some(actions) = self.slots[idx].plugin.handle_text_input(text, view) {
                return Some(actions);
            }
        }
        None
    }

    pub fn handle_text_input_for_plugin(
        &mut self,
        plugin_id: &PluginId,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let &idx = self.index_by_id.get(plugin_id)?;
        if !self.slots[idx].active {
            return None;
        }
        self.slots[idx].plugin.handle_text_input(text, view)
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
            out.extend(
                self.slots[idx]
                    .plugin
                    .render_titlebar_slot(slot, view, sink),
            );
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
            if let Some(el) = self.slots[idx].plugin.render_workspace_layout(
                layout,
                focused_pane,
                view,
                sink,
                render_leaf,
            ) {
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
            left.extend(self.slots[idx].plugin.render_status_segments(
                StatusAlign::Left,
                view,
                sink,
            ));
            right.extend(self.slots[idx].plugin.render_status_segments(
                StatusAlign::Right,
                view,
                sink,
            ));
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

    /// Re-queries [`UiPlugin::settings_tabs`] across active settings plugins (e.g. after live
    /// locale switching so translated tab labels update immediately).
    pub fn refresh_settings_tabs(&mut self) {
        self.cached_settings_tabs.clear();
        for &idx in &self.active_settings {
            self.cached_settings_tabs
                .extend(self.slots[idx].plugin.settings_tabs());
        }
        self.cached_settings_tabs.sort_by_key(|t| t.priority);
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

    /// Renders top or bottom terminal accessory bars from active `TERMINAL_BAR_UI` plugins.
    pub fn render_terminal_bar(
        &self,
        dock: TerminalBarDock,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if self.active_terminal_bars.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for &idx in &self.active_terminal_bars {
            out.extend(self.slots[idx].plugin.render_terminal_bar(dock, view, sink));
        }
        out
    }

    /// Renders per-pane floating overlays from active `PANE_OVERLAY_UI` plugins.
    pub fn render_pane_overlay(
        &self,
        ctx: &PaneOverlayContext<'_>,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if self.active_pane_overlays.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for &idx in &self.active_pane_overlays {
            out.extend(self.slots[idx].plugin.render_pane_overlay(ctx, view, sink));
        }
        out
    }

    /// Renders the first active right-docked workspace drawer from active `WORKSPACE_VIEW` plugins.
    pub fn render_right_drawer(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<SidebarRenderOutput> {
        if self.active_workspace_views.is_empty() {
            return None;
        }
        for &idx in &self.active_workspace_views {
            if let Some(drawer) = self.slots[idx]
                .plugin
                .render_right_drawer(view, window, sink)
            {
                return Some(drawer);
            }
        }
        None
    }

    /// Renders all active right-docked workspace drawers from active `WORKSPACE_VIEW` plugins.
    pub fn render_right_drawers(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Vec<SidebarRenderOutput> {
        if self.active_workspace_views.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for &idx in &self.active_workspace_views {
            if let Some(drawer) = self.slots[idx]
                .plugin
                .render_right_drawer(view, window, sink)
            {
                out.push(drawer);
            }
        }
        out
    }

    /// Renders a plugin-contributed workspace tab/window view across active `WORKSPACE_VIEW` plugins.
    pub fn render_workspace_view(
        &self,
        view_id: &str,
        bound_session: Option<SessionId>,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if self.active_workspace_views.is_empty() {
            return None;
        }
        for &idx in &self.active_workspace_views {
            if let Some(el) =
                self.slots[idx]
                    .plugin
                    .render_workspace_view(view_id, bound_session, view, sink)
            {
                return Some(el);
            }
        }
        None
    }

    /// Renders a workspace view owned by a specific active `plugin_id` (O(1) slot lookup).
    pub fn render_workspace_view_for_plugin(
        &self,
        plugin_id: &PluginId,
        view_id: &str,
        bound_session: Option<SessionId>,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        let &idx = self.index_by_id.get(plugin_id)?;
        let slot = &self.slots[idx];
        if !slot.active || !slot.caps.contains(PluginCapabilities::WORKSPACE_VIEW) {
            return None;
        }
        slot.plugin
            .render_workspace_view(view_id, bound_session, view, sink)
    }

    /// Resolves the active output [`RowHighlighter`] from active `ROW_HIGHLIGHTER` plugins
    /// (`None` when disabled -> zero per-frame terminal render overhead).
    pub fn provide_row_highlighter(&self) -> Option<Arc<dyn RowHighlighter>> {
        if self.active_highlighters.is_empty() {
            return None;
        }
        self.active_highlighters
            .iter()
            .find_map(|&idx| self.slots[idx].plugin.provide_row_highlighter())
    }

    /// Resolves the [`EnvironmentVisualStyle`] for `target` from active `ENV_ISOLATION` plugins.
    pub fn resolve_environment_style(
        &self,
        target: &SessionTarget,
    ) -> Option<EnvironmentVisualStyle> {
        if self.active_env_isolation.is_empty() {
            return None;
        }
        self.active_env_isolation
            .iter()
            .find_map(|&idx| self.slots[idx].plugin.resolve_environment_style(target))
    }

    /// Computes the active [`ResolvedTheme`] from active theme/surface plugins (or returns Core's
    /// zero-cost static default when neither plugin is active).
    pub fn resolve_appearance(&self) -> Arc<ResolvedTheme> {
        self.resolve_appearance_for_tone(ThemeTone::Dark)
    }

    /// Computes the active [`ResolvedTheme`] using OS `system_tone` for follow-system theme
    /// providers and Core's light/dark fallback when `pawsh.themes` is disabled.
    pub fn resolve_appearance_for_tone(&self, system_tone: ThemeTone) -> Arc<ResolvedTheme> {
        self.resolve_appearance_for(system_tone, None)
    }

    /// Computes the active [`ResolvedTheme`] using OS `system_tone` and optional `system_accent`
    /// for follow-system theme providers, falling back to Core's light/dark palette when
    /// `pawsh.themes` is disabled.
    pub fn resolve_appearance_for(
        &self,
        system_tone: ThemeTone,
        system_accent: Option<RgbColor>,
    ) -> Arc<ResolvedTheme> {
        if self.active_theme.is_empty() && self.active_surface.is_empty() && system_accent.is_none()
        {
            return ResolvedTheme::core_default_for_tone(system_tone);
        }
        let palette = self
            .active_theme
            .iter()
            .find_map(|&idx| {
                self.slots[idx]
                    .plugin
                    .provide_theme_palette_for_appearance(system_tone, system_accent)
            })
            .unwrap_or_else(|| {
                let base = match system_tone {
                    ThemeTone::Dark => ThemePalette::core_default(),
                    ThemeTone::Light => ThemePalette::core_light_default(),
                };
                match system_accent {
                    Some(accent) => base.with_accent(accent),
                    None => base,
                }
            });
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
        self.resolve_motion_policy_for(false)
    }

    /// Resolves active [`MotionPolicy`] accounting for OS `os_reduce_motion` preference
    /// (returns [`MotionPolicy::instant()`] when `pawsh.motion` is disabled).
    pub fn resolve_motion_policy_for(&self, os_reduce_motion: bool) -> MotionPolicy {
        self.active_motion
            .iter()
            .find_map(|&idx| {
                self.slots[idx]
                    .plugin
                    .provide_motion_policy_for(os_reduce_motion)
            })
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
        self.active_terminal_bars.clear();
        self.active_pane_overlays.clear();
        self.active_workspace_views.clear();
        self.active_highlighters.clear();
        self.active_env_isolation.clear();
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
            if caps.contains(PluginCapabilities::TERMINAL_BAR_UI) {
                self.active_terminal_bars.push(idx);
            }
            if caps.contains(PluginCapabilities::PANE_OVERLAY_UI) {
                self.active_pane_overlays.push(idx);
            }
            if caps.contains(PluginCapabilities::WORKSPACE_VIEW) {
                self.active_workspace_views.push(idx);
            }
            if caps.contains(PluginCapabilities::ROW_HIGHLIGHTER) {
                self.active_highlighters.push(idx);
            }
            if caps.contains(PluginCapabilities::ENV_ISOLATION) {
                self.active_env_isolation.push(idx);
            }
        }
        self.cached_settings_tabs.sort_by_key(|t| t.priority);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::HighlightSpan;

    struct DummyHighlighter(u64);

    impl RowHighlighter for DummyHighlighter {
        fn revision(&self) -> u64 {
            self.0
        }

        fn is_enabled(&self) -> bool {
            true
        }

        fn highlight_row(
            &self,
            _row_text: &str,
            _col_map: Option<&[u16]>,
            _out: &mut Vec<HighlightSpan>,
        ) {
        }
    }

    struct MockUiPlugin {
        id: &'static str,
        caps: PluginCapabilities,
        priority: i32,
        hl_rev: Option<u64>,
        env_style: Option<EnvironmentVisualStyle>,
        follow_system: bool,
    }

    impl UiPlugin for MockUiPlugin {
        fn id(&self) -> PluginId {
            PluginId::from(self.id)
        }

        fn capabilities(&self) -> PluginCapabilities {
            self.caps
        }

        fn priority(&self) -> i32 {
            self.priority
        }

        fn provide_theme_palette_for_tone(&self, system_tone: ThemeTone) -> Option<ThemePalette> {
            if !self.follow_system {
                return None;
            }
            Some(match system_tone {
                ThemeTone::Light => ThemePalette::core_light_default(),
                ThemeTone::Dark => ThemePalette::core_default(),
            })
        }

        fn provide_row_highlighter(&self) -> Option<Arc<dyn RowHighlighter>> {
            self.hl_rev
                .map(|rev| Arc::new(DummyHighlighter(rev)) as Arc<dyn RowHighlighter>)
        }

        fn resolve_environment_style(
            &self,
            target: &SessionTarget,
        ) -> Option<EnvironmentVisualStyle> {
            if target.env_tag.as_deref() == Some("prod") {
                self.env_style.clone()
            } else {
                None
            }
        }
    }

    fn activate_slot_for_test(reg: &mut UiExtensionRegistry, id: &str) {
        let pid = PluginId::from(id);
        let idx = reg.index_by_id[&pid];
        reg.slots[idx].active = true;
        reg.rebuild_indices();
    }

    fn deactivate_slot_for_test(reg: &mut UiExtensionRegistry, id: &str) {
        let pid = PluginId::from(id);
        let idx = reg.index_by_id[&pid];
        reg.slots[idx].active = false;
        reg.rebuild_indices();
    }

    #[test]
    fn registry_indexes_new_capabilities_active_only_and_priority_sorted() {
        let mut reg = UiExtensionRegistry::new();

        // Register plugins covering all new Wave 2 capabilities (initially inactive).
        reg.register(Box::new(MockUiPlugin {
            id: "test.hl_low",
            caps: PluginCapabilities::ROW_HIGHLIGHTER,
            priority: 200,
            hl_rev: Some(2),
            env_style: None,
            follow_system: false,
        }));
        reg.register(Box::new(MockUiPlugin {
            id: "test.hl_high",
            caps: PluginCapabilities::ROW_HIGHLIGHTER,
            priority: 50,
            hl_rev: Some(1),
            env_style: None,
            follow_system: false,
        }));
        reg.register(Box::new(MockUiPlugin {
            id: "test.env",
            caps: PluginCapabilities::ENV_ISOLATION | PluginCapabilities::PANE_OVERLAY_UI,
            priority: 100,
            hl_rev: None,
            env_style: EnvironmentVisualStyle::preset("prod"),
            follow_system: false,
        }));
        reg.register(Box::new(MockUiPlugin {
            id: "test.bar_and_view",
            caps: PluginCapabilities::TERMINAL_BAR_UI | PluginCapabilities::WORKSPACE_VIEW,
            priority: 100,
            hl_rev: None,
            env_style: None,
            follow_system: false,
        }));

        let prod_target =
            SessionTarget::local(&pawsh_core::LocalShellConfig::default()).with_env_tag("prod");
        let dev_target =
            SessionTarget::local(&pawsh_core::LocalShellConfig::default()).with_env_tag("dev");

        // Inactive plugins incur zero active dispatch
        assert!(!reg.has_terminal_bars());
        assert!(!reg.has_pane_overlays());
        assert!(!reg.has_workspace_views());
        assert!(!reg.has_row_highlighter());
        assert!(!reg.has_env_isolation());
        assert!(reg.provide_row_highlighter().is_none());
        assert!(reg.resolve_environment_style(&prod_target).is_none());

        // Activate low-priority highlighter first, then high-priority highlighter
        activate_slot_for_test(&mut reg, "test.hl_low");
        assert!(reg.has_row_highlighter());
        assert_eq!(reg.provide_row_highlighter().unwrap().revision(), 2);

        activate_slot_for_test(&mut reg, "test.hl_high");
        // Lower numeric priority (50) wins over 200
        assert_eq!(reg.provide_row_highlighter().unwrap().revision(), 1);

        // Activate env isolation + terminal bar / workspace view
        activate_slot_for_test(&mut reg, "test.env");
        activate_slot_for_test(&mut reg, "test.bar_and_view");
        assert!(reg.has_terminal_bars());
        assert!(reg.has_pane_overlays());
        assert!(reg.has_workspace_views());
        assert!(reg.has_env_isolation());
        assert_eq!(
            reg.resolve_environment_style(&prod_target).unwrap().label,
            "PRODUCTION"
        );
        assert!(reg.resolve_environment_style(&dev_target).is_none());

        // Deactivate restores zero-cost empty indices
        deactivate_slot_for_test(&mut reg, "test.hl_high");
        deactivate_slot_for_test(&mut reg, "test.hl_low");
        deactivate_slot_for_test(&mut reg, "test.env");
        deactivate_slot_for_test(&mut reg, "test.bar_and_view");
        assert!(!reg.has_terminal_bars());
        assert!(!reg.has_pane_overlays());
        assert!(!reg.has_workspace_views());
        assert!(!reg.has_row_highlighter());
        assert!(!reg.has_env_isolation());
        assert!(reg.provide_row_highlighter().is_none());
        assert!(reg.resolve_environment_style(&prod_target).is_none());
    }

    #[test]
    fn resolve_appearance_for_tone_falls_back_in_core_only_and_delegates_to_theme_plugin() {
        let mut reg = UiExtensionRegistry::new();

        // Core-only mode returns cached Core dark/light defaults
        let core_dark = reg.resolve_appearance_for_tone(ThemeTone::Dark);
        let core_light = reg.resolve_appearance_for_tone(ThemeTone::Light);
        assert!(Arc::ptr_eq(&core_dark, &ResolvedTheme::core_default()));
        assert!(Arc::ptr_eq(
            &core_light,
            &ResolvedTheme::core_light_default()
        ));
        assert!(!core_dark.palette.is_light);
        assert!(core_light.palette.is_light);

        // Active follow-system theme plugin receives system_tone
        reg.register(Box::new(MockUiPlugin {
            id: "test.themes",
            caps: PluginCapabilities::THEME_PROVIDER,
            priority: 100,
            hl_rev: None,
            env_style: None,
            follow_system: true,
        }));
        activate_slot_for_test(&mut reg, "test.themes");

        let themed_light = reg.resolve_appearance_for_tone(ThemeTone::Light);
        let themed_dark = reg.resolve_appearance_for_tone(ThemeTone::Dark);
        assert!(themed_light.palette.is_light);
        assert!(!themed_dark.palette.is_light);
    }

    #[test]
    fn resolve_appearance_for_passes_system_accent_to_plugins_and_core_fallback() {
        struct AccentAwareThemePlugin;

        impl UiPlugin for AccentAwareThemePlugin {
            fn id(&self) -> PluginId {
                PluginId::from("test.accent_themes")
            }

            fn capabilities(&self) -> PluginCapabilities {
                PluginCapabilities::THEME_PROVIDER
            }

            fn provide_theme_palette_for_appearance(
                &self,
                system_tone: ThemeTone,
                system_accent: Option<RgbColor>,
            ) -> Option<ThemePalette> {
                let base = match system_tone {
                    ThemeTone::Dark => ThemePalette::core_default(),
                    ThemeTone::Light => ThemePalette::core_light_default(),
                };
                Some(match system_accent {
                    Some(accent) => base.with_accent(accent),
                    None => base,
                })
            }
        }

        let accent = RgbColor::from_u32(0xFF2D55);

        // Core-only mode adapts and applies `system_accent` when provided
        let mut reg = UiExtensionRegistry::new();
        let core_accented = reg.resolve_appearance_for(ThemeTone::Dark, Some(accent));
        assert_eq!(core_accented.palette.colors.accent, accent);

        // Active theme plugin receives `(system_tone, system_accent)` via `provide_theme_palette_for_appearance`
        reg.register(Box::new(AccentAwareThemePlugin));
        activate_slot_for_test(&mut reg, "test.accent_themes");

        let bright_yellow = RgbColor::from_u32(0xFFCC00);
        let light_resolved = reg.resolve_appearance_for(ThemeTone::Light, Some(bright_yellow));
        assert!(light_resolved.palette.is_light);
        assert!(
            light_resolved.palette.colors.accent.relative_luminance()
                <= pawsh_core::LIGHT_ACCENT_LUMINANCE_CEILING
        );

        let dark_resolved = reg.resolve_appearance_for(ThemeTone::Dark, Some(accent));
        assert!(!dark_resolved.palette.is_light);
        assert_eq!(dark_resolved.palette.colors.accent, accent);
    }

    #[test]
    fn resolve_motion_policy_for_propagates_os_reduce_motion() {
        struct MotionAwarePlugin;

        impl UiPlugin for MotionAwarePlugin {
            fn id(&self) -> PluginId {
                PluginId::from("test.motion")
            }

            fn capabilities(&self) -> PluginCapabilities {
                PluginCapabilities::MOTION_EFFECTS
            }

            fn provide_motion_policy_for(&self, os_reduce_motion: bool) -> Option<MotionPolicy> {
                if os_reduce_motion {
                    Some(MotionPolicy::instant())
                } else {
                    Some(MotionPolicy::balanced())
                }
            }
        }

        let mut reg = UiExtensionRegistry::new();
        assert!(!reg.resolve_motion_policy_for(false).enabled);

        reg.register(Box::new(MotionAwarePlugin));
        activate_slot_for_test(&mut reg, "test.motion");

        let normal = reg.resolve_motion_policy_for(false);
        assert!(normal.enabled);
        assert!(normal.allows_springs());

        let reduced = reg.resolve_motion_policy_for(true);
        assert!(!reduced.enabled);
        assert!(reduced.effective_reduced_motion());
    }
}
