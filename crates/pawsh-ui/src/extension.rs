//! GPUI 0.3 UI Plugin extension traits, deferred `HostActionSink`, dynamic
//! `DispatchPluginCommand` action, read-only `WorkspaceRenderView`, and active-only
//! indexed `UiExtensionRegistry`.

use crate::i18n::I18nUiExt;
use crate::motion::MotionPolicy;
use crate::theme_runtime::ResolvedTheme;
use gpui_kit::{
    Action, AnyElement, App, AsyncWindowContext, Bounds, Keystroke, Modifiers, Pixels,
    SharedString, Size, Task, Window,
};
use pawsh_config::{ActiveSessionsDisplay, SidePanelDock, TerminalSettings};
use pawsh_core::{
    CommandBlockVisualSpan, ConnectionState, DesktopLiveSettings, DesktopTelemetry,
    EnvironmentVisualStyle, FormatArg, FormattedMessage, I18nSnapshot, LayoutNode, MessageKey,
    PaneId, PluginId, RgbColor, RowHighlighter, SessionId, SessionTarget, SessionWatermark,
    SurfaceStyle, TabId, TerminalSize, ThemePalette, ThemeTone, WindowId,
};
use pawsh_plugin_api::{
    CommandId, CommandRegistry, HookFlags, HostAction, HostEvent, OverlayId, PanelDockRegistry,
    PluginCapabilities, PluginDescriptor, PluginState, QuickConnectProvider, ServiceRegistry,
    SettingsBadgeTone, SettingsSearchItem, SettingsSubSectionDescriptor, SettingsTabDescriptor,
    StatusAlign, TerminalBarDock, TitlebarButtonDescriptor, TitlebarSlot,
};
use std::any::Any;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// Converts a plugin API [`SettingsBadgeTone`] into the UI component [`pawsh_components::Tone`].
#[inline]
#[must_use]
pub const fn settings_badge_tone_to_tone(tone: SettingsBadgeTone) -> pawsh_components::Tone {
    match tone {
        SettingsBadgeTone::Neutral => pawsh_components::Tone::Neutral,
        SettingsBadgeTone::Accent => pawsh_components::Tone::Accent,
        SettingsBadgeTone::Success => pawsh_components::Tone::Success,
        SettingsBadgeTone::Warning => pawsh_components::Tone::Warning,
        SettingsBadgeTone::Danger => pawsh_components::Tone::Danger,
    }
}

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

/// Bundled OS visual and accessibility appearance signals passed to theme and motion providers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SystemAppearance {
    pub tone: ThemeTone,
    pub accent: Option<RgbColor>,
    pub high_contrast: pawsh_core::SystemHighContrast,
    pub reduce_motion: bool,
}

impl Default for SystemAppearance {
    #[inline]
    fn default() -> Self {
        Self {
            tone: ThemeTone::Dark,
            accent: None,
            high_contrast: pawsh_core::SystemHighContrast::inactive(),
            reduce_motion: false,
        }
    }
}

impl SystemAppearance {
    /// Creates a [`SystemAppearance`] snapshot from all OS visual/accessibility signals.
    #[inline]
    #[must_use]
    pub const fn new(
        tone: ThemeTone,
        accent: Option<RgbColor>,
        high_contrast: pawsh_core::SystemHighContrast,
        reduce_motion: bool,
    ) -> Self {
        Self {
            tone,
            accent,
            high_contrast,
            reduce_motion,
        }
    }

    /// Standard dark OS appearance with no accent override, no high-contrast, and normal motion.
    #[inline]
    #[must_use]
    pub const fn dark() -> Self {
        Self {
            tone: ThemeTone::Dark,
            accent: None,
            high_contrast: pawsh_core::SystemHighContrast::inactive(),
            reduce_motion: false,
        }
    }

    /// Standard light OS appearance with no accent override, no high-contrast, and normal motion.
    #[inline]
    #[must_use]
    pub const fn light() -> Self {
        Self {
            tone: ThemeTone::Light,
            accent: None,
            high_contrast: pawsh_core::SystemHighContrast::inactive(),
            reduce_motion: false,
        }
    }
}

/// Reason a pending hold-modifier gesture should be cancelled on the active window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModifierCancelReason {
    /// Any mouse button was pressed inside the window.
    MouseDown,
    /// The window lost OS focus (e.g. Alt+Tab / Cmd+Tab to another application).
    WindowBlur,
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
    pub focused_session_id: Option<SessionId>,
    pub has_custom_title: bool,
    pub is_plugin_view: bool,
    /// Active foreground/OSC 133 running command displayed in the session title, if any.
    pub running_command: Option<String>,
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

/// Static descriptor of an active UI plugin whose collapsible side panel supports configurable
/// Left / Right horizontal docking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockableSidePanelDescriptor {
    pub plugin_id: PluginId,
    pub default_dock: SidePanelDock,
    pub provides_own_dock_control: bool,
}

/// Rendered side panel paired with its owning plugin identity and resolved Left/Right dock
/// metadata so the workbench can frame borders and optional dock-position controls cleanly.
pub struct DockedSidePanel {
    pub plugin_id: PluginId,
    pub output: SidebarRenderOutput,
    pub default_dock: SidePanelDock,
    pub current_dock: SidePanelDock,
    pub dockable: bool,
    pub has_own_dock_control: bool,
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
    pub line_after_cursor: String,
    pub cwd: Option<Arc<str>>,
    pub in_alt_screen: bool,
    pub is_local: bool,
    pub is_prompt_ready: bool,
    pub transport_id: Arc<str>,
    pub shell_program: Option<Arc<str>>,
    pub is_remote_or_wsl_subshell: bool,
    pub pane_in_mode: bool,
    pub foreground_process: Option<Arc<str>>,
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
    /// Number of lines currently scrolled up into scrollback (`0` = live bottom).
    pub display_offset: usize,
    /// Total scrollback history lines currently retained above the viewport.
    pub history_size: usize,
    /// Visible terminal grid rows.
    pub rows: usize,
    /// Monotonic absolute line coordinate corresponding to visible row `0`.
    pub abs_top_line: u64,
    /// Continuous smooth-scroll position in lines from bottom (`>= 0.0`).
    pub scroll_pos_lines: f32,
    /// Visual right-edge width in logical pixels occupied by any active custom scrollbar/minimap
    /// rail (`0.0` in standard scrollbar mode) so top-right pane overlays avoid overlapping it.
    pub scrollbar_inset_px: f32,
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
    pub active_sessions_display: ActiveSessionsDisplay,
    pub chrome_layout: crate::window_chrome::ChromeLayoutState,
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
    /// Active macOS-style Preferences sub-section slug inside `active_settings_tab`, or `None`
    /// when viewing the first-level sub-menu overview or when in Flat layout mode.
    pub active_settings_sub_section: Option<&'a str>,
    /// Currently highlighted settings section/control anchor ID targeted by Preferences search.
    pub settings_highlight_anchor: Option<&'a str>,
    /// Whether Pawsh's opt-in Core MCP server (`pawsh mcp`) is currently enabled.
    pub mcp_server_enabled: bool,
    pub reduce_motion: bool,
    pub commands: &'a CommandRegistry,
    pub quick_connect: &'a [Arc<dyn QuickConnectProvider>],
    pub plugin_descriptors: &'a [PluginDescriptor],
    pub services: &'a ServiceRegistry,
}

impl WorkspaceRenderView<'_> {
    /// Zero-allocation compile-time typed translation returning a GPUI [`SharedString`].
    #[inline]
    pub fn msg<K: MessageKey>(&self, key: K) -> SharedString {
        I18nUiExt::msg(self.i18n.as_ref(), key)
    }

    /// Formats a compile-time typed [`FormattedMessage`] into a GPUI [`SharedString`].
    #[inline]
    pub fn fmt<K: MessageKey, const N: usize>(
        &self,
        msg: FormattedMessage<'_, K, N>,
    ) -> SharedString {
        I18nUiExt::fmt(self.i18n.as_ref(), msg)
    }

    /// Zero-allocation `'static` key lookup returning a GPUI [`SharedString`] (`new_static` on static hits).
    #[inline]
    pub fn tr(&self, key: &'static str) -> SharedString {
        self.i18n.tr(key)
    }

    /// Dynamic `&str` key lookup returning a GPUI [`SharedString`] (`new_static` on static hits).
    #[inline]
    pub fn tr_dyn(&self, key: &str) -> SharedString {
        self.i18n.tr_dyn(key)
    }

    /// Zero-allocation composite key lookup concatenating `parts` on the stack.
    #[inline]
    pub fn tr_parts(&self, parts: &[&str]) -> SharedString {
        self.i18n.tr_parts(parts)
    }

    /// Formatted string-slice lookup returning a GPUI [`SharedString`].
    #[inline]
    pub fn tr_args(&self, key: &str, args: &[(&str, &str)]) -> SharedString {
        self.i18n.tr_args(key, args)
    }

    /// Formatted typed-argument lookup returning a GPUI [`SharedString`].
    #[inline]
    pub fn tr_format(&self, key: &str, args: &[(&str, FormatArg<'_>)]) -> SharedString {
        self.i18n.tr_format(key, args)
    }

    /// Resolves a [`SettingsTabDescriptor`] label without hashing already-translated literal labels.
    #[inline]
    pub fn resolve_settings_tab_label(&self, tab: &SettingsTabDescriptor) -> SharedString {
        self.i18n.resolve_settings_tab_label(tab)
    }

    /// Resolves a [`TitlebarButtonDescriptor`] label without hashing already-translated literal labels.
    #[inline]
    pub fn resolve_titlebar_button_label(&self, button: &TitlebarButtonDescriptor) -> SharedString {
        self.i18n.resolve_titlebar_button_label(button)
    }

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

    /// Returns the active overall UI scale wrapped in [`pawsh_components::UiScale`] (`0.75..=2.0`).
    #[inline]
    #[must_use]
    pub fn scale(&self) -> pawsh_components::UiScale {
        self.theme.components.scale()
    }

    /// Returns scale-aware viewport metrics for clamping overlays, drawers, and breakpoints
    /// without manual `* scale` / `/ scale` arithmetic.
    #[inline]
    #[must_use]
    pub fn viewport_metrics(&self) -> pawsh_components::ViewportScaleMetrics {
        pawsh_components::ViewportScaleMetrics::new(self.viewport_size, self.scale())
    }

    /// Returns `true` when compact high-density UI styling is active.
    #[inline]
    #[must_use]
    pub fn is_compact(&self) -> bool {
        self.theme.components.compact
    }

    /// Returns the precomputed UI [`pawsh_components::DensityMetrics`] token table for dialogs,
    /// settings, controls, sidebars, and accessory bars.
    #[inline]
    #[must_use]
    pub fn density(&self) -> &pawsh_components::DensityMetrics {
        &self.theme.components.metrics
    }

    /// Returns the precomputed [`crate::ChromeMetrics`] token table for titlebars, tabs, status
    /// bars, and pane headers (honoring both `UiDensity::Compact` and Quake `compact_bars`).
    #[inline]
    #[must_use]
    pub const fn chrome_metrics(&self) -> &'static crate::ChromeMetrics {
        self.chrome_layout.metrics()
    }

    /// Returns `true` when a high-contrast theme palette is active.
    #[inline]
    #[must_use]
    pub fn is_high_contrast(&self) -> bool {
        self.theme.palette.high_contrast
    }

    /// Returns the effective [`MotionPolicy`] respecting OS/app `reduce_motion` overrides.
    #[inline]
    #[must_use]
    pub fn effective_motion(&self) -> MotionPolicy {
        if self.reduce_motion {
            MotionPolicy::instant()
        } else {
            *self.motion
        }
    }

    /// Returns `true` when `plugin_id` is currently active in the workspace.
    ///
    /// Uses `plugin_descriptors` as the authoritative source whenever populated (including for
    /// plugins without commands). When `plugin_descriptors` is empty (e.g. lightweight unit tests
    /// or pure Core mode with zero registered plugins), falls back to checking whether any active
    /// command in `commands` is owned by `plugin_id`.
    #[inline]
    #[must_use]
    pub fn is_plugin_active(&self, plugin_id: &str) -> bool {
        if !self.plugin_descriptors.is_empty() {
            return self
                .plugin_descriptors
                .iter()
                .any(|d| d.manifest.id.as_str() == plugin_id && d.state == PluginState::Active);
        }
        self.commands
            .all()
            .iter()
            .any(|cmd| cmd.owner.as_str() == plugin_id)
    }

    /// Resolves the effective horizontal dock edge (`Left` or `Right`) for `plugin_id`,
    /// consulting Core's lock-free [`PanelDockRegistry`] in `self.services` when registered and
    /// falling back to `default_dock`.
    #[inline]
    #[must_use]
    pub fn effective_panel_dock(
        &self,
        plugin_id: &str,
        default_dock: SidePanelDock,
    ) -> SidePanelDock {
        self.services
            .get::<PanelDockRegistry>()
            .map_or(default_dock, |reg| reg.effective(plugin_id, default_dock))
    }
}

fn spawn_notify_revision_task<F, R>(
    notify: Arc<tokio::sync::Notify>,
    mut poll_revision: F,
    mut on_refresh: R,
    window: &mut Window,
    cx: &mut App,
) -> Task<()>
where
    F: FnMut() -> Option<u64> + 'static,
    R: FnMut(&mut Window, &mut App) + 'static,
{
    // Under GPUI's deterministic `TestScheduler` (`#[gpui_kit::test]`), waking a foreground
    // `window.spawn` task's `Waker` from an external OS or Tokio thread trips
    // `TestScheduler::assert_correct_thread()`. Tests drive renders explicitly, so skip
    // attaching an external `Notify` waiter when running under `TestScheduler`.
    if cx.is_test() {
        return Task::ready(());
    }
    window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
        let Some(mut last_rev) = poll_revision() else {
            return;
        };
        loop {
            let mut fut = std::pin::pin!(notify.notified());
            fut.as_mut().enable();
            let Some(cur_rev) = poll_revision() else {
                break;
            };
            if cur_rev != last_rev {
                last_rev = cur_rev;
                if cx.update(|window, app| on_refresh(window, app)).is_err() {
                    break;
                }
                continue;
            }
            fut.await;
        }
    })
}

/// Spawns an event-driven GPUI window refresh task driven by a [`tokio::sync::Notify`] and a
/// revision polling closure (0% idle CPU, zero periodic polling, race-free against both
/// `notify_one` and `notify_waiters`).
///
/// `poll_revision` should return `Some(current_revision)` while the plugin remains active, or
/// `None` to terminate the task cleanly. The window refreshes only when the revision advances.
/// Under GPUI `TestScheduler` (`cx.is_test()`), returns an immediately completed task so
/// external OS/Tokio producer threads cannot trip `TestScheduler::assert_correct_thread()`.
pub fn spawn_notify_refresh_task<F>(
    notify: Arc<tokio::sync::Notify>,
    poll_revision: F,
    window: &mut Window,
    cx: &mut App,
) -> Task<()>
where
    F: FnMut() -> Option<u64> + 'static,
{
    spawn_notify_revision_task(
        notify,
        poll_revision,
        |window, _app| window.refresh(),
        window,
        cx,
    )
}

/// Variant of [`spawn_notify_refresh_task`] that refreshes **all** open GPUI windows
/// (`app.refresh_windows()`) whenever the revision advances (for plugins that also render
/// standalone OS windows such as `PluginWindowView` alongside the main workbench).
///
/// Under GPUI `TestScheduler` (`cx.is_test()`), returns an immediately completed task so
/// external OS/Tokio producer threads cannot trip `TestScheduler::assert_correct_thread()`.
pub fn spawn_notify_all_windows_refresh_task<F>(
    notify: Arc<tokio::sync::Notify>,
    poll_revision: F,
    window: &mut Window,
    cx: &mut App,
) -> Task<()>
where
    F: FnMut() -> Option<u64> + 'static,
{
    spawn_notify_revision_task(
        notify,
        poll_revision,
        |_window, app| app.refresh_windows(),
        window,
        cx,
    )
}

/// Event-driven GPUI window refresh task for plugins without an explicit revision counter:
/// refreshes the window whenever `notify` fires while `is_active()` returns `true`.
///
/// Under GPUI `TestScheduler` (`cx.is_test()`), returns an immediately completed task so
/// external OS/Tokio producer threads cannot trip `TestScheduler::assert_correct_thread()`.
pub fn spawn_notify_window_refresh<F>(
    notify: Arc<tokio::sync::Notify>,
    is_active: F,
    window: &mut Window,
    cx: &mut App,
) -> Task<()>
where
    F: Fn() -> bool + 'static,
{
    if cx.is_test() {
        return Task::ready(());
    }
    window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
        loop {
            notify.notified().await;
            if !is_active() {
                break;
            }
            if cx.update(|window, _cx| window.refresh()).is_err() {
                break;
            }
        }
    })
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

    /// Declares the exact [`HookFlags`] subset of [`HostEvent`]s this UI plugin handles.
    ///
    /// Defaults to [`HookFlags::all()`] for backwards compatibility; plugins overriding this to
    /// `HookFlags::empty()` or their exact interest bits avoid virtual `handle_event` dispatch
    /// overhead on unrelated events.
    fn subscribed_events(&self) -> HookFlags {
        HookFlags::all()
    }

    /// Fast pre-check queried before [`Self::handle_key_down`], [`Self::handle_text_input`],
    /// [`Self::handle_copy`], and [`Self::handle_paste`].
    ///
    /// Defaults to `true` for backwards compatibility; plugins whose modals/inputs are closed
    /// can return `false` to skip keyboard & clipboard dispatch on every terminal keystroke.
    fn wants_input(&self, _view: &WorkspaceRenderView<'_>) -> bool {
        true
    }

    /// Returns `true` when this plugin currently owns exclusive keyboard/IME focus (e.g., an open
    /// plugin modal, drawer dialog, or focused plugin input) so the host workbench must NOT fall
    /// back to anchoring OS IME candidate windows on the background terminal cursor.
    ///
    /// Defaults to [`Self::wants_input`]; non-blocking terminal-assist plugins (such as inline
    /// IntelliSense completions or background stream cancellation listeners) should override this
    /// to return `false` while the user is actively typing in the terminal.
    fn blocks_terminal_ime(&self, view: &WorkspaceRenderView<'_>) -> bool {
        self.wants_input(view)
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

    /// Intercept clipboard copy (`Cmd+C` / `Ctrl+Shift+C`) when a plugin text input is focused.
    ///
    /// - Return `Some(text)` with non-empty text to copy it to the clipboard and stop terminal fallback.
    /// - Return `Some(String::new())` when a plugin input is focused and owns the shortcut but has no
    ///   copyable selection (e.g. collapsed caret or masked secret field), preventing terminal copy.
    /// - Return `None` when no plugin text input is focused so terminal copy runs normally.
    fn handle_copy(&self, _view: &WorkspaceRenderView<'_>) -> Option<String> {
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

    /// Override to return `true` when subscribing to raw window modifier changes and gesture
    /// cancellation signals (requires `PluginCapabilities::OVERLAY_UI`; e.g. `pawsh.shortcuts_hud`).
    fn observes_modifiers(&self) -> bool {
        false
    }

    /// Called when keyboard modifiers (`Ctrl`/`Alt`/`Shift`/`Super`) change on the focused window.
    fn handle_modifiers_changed(
        &mut self,
        _modifiers: Modifiers,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _sink: &HostActionSink,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        Vec::new()
    }

    /// Called when a pending or active hold-modifier gesture should be cancelled (pointer press
    /// or window focus loss).
    fn handle_modifier_gesture_cancel(
        &mut self,
        _reason: ModifierCancelReason,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        Vec::new()
    }

    // --- 9 Visual Contribution Points ---

    /// 1. User-toggleable titlebar toolbar buttons contributed by this plugin.
    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        Vec::new()
    }

    /// Titlebar slot controls (`TitlebarSlot::Left`, `TitlebarSlot::Right`).
    fn render_titlebar_slot(
        &self,
        _slot: TitlebarSlot,
        _view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        Vec::new()
    }

    /// Filtered variant of [`Self::render_titlebar_slot`] respecting `hidden_buttons`.
    ///
    /// Default behavior hides the entire slot output when this plugin declares **exactly one**
    /// button in `slot` and that button's ID appears in `hidden_buttons`. Plugins that render
    /// multiple buttons or run non-visual sync side effects inside `render_titlebar_slot` should
    /// override this method.
    fn render_titlebar_slot_filtered(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        hidden_buttons: &[String],
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if !hidden_buttons.is_empty() {
            let mut slot_buttons = self
                .titlebar_buttons()
                .into_iter()
                .filter(|b| b.slot == slot);
            if let Some(only) = slot_buttons.next()
                && slot_buttons.next().is_none()
                && hidden_buttons.iter().any(|h| h == &only.id)
            {
                return Vec::new();
            }
        }
        self.render_titlebar_slot(slot, view, sink)
    }

    /// 2. Optional badge rendered inside each tab pill (e.g. split pane count).
    fn render_tab_badge(
        &self,
        _tab: &TabSummary,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<AnyElement> {
        None
    }

    /// Override to return `true` when replacing Core's minimal titlebar tab strip
    /// (requires `PluginCapabilities::TITLEBAR_UI`; e.g. `pawsh.tabs`).
    fn provides_tab_strip(&self) -> bool {
        false
    }

    /// Renders an enhanced titlebar tab strip receiving pre-collected per-tab badges from other
    /// active titlebar plugins (indexed parallel to `view.tabs`).
    fn render_tab_strip(
        &mut self,
        _view: &WorkspaceRenderView<'_>,
        _tab_badges: &mut [Vec<AnyElement>],
        _window: &Window,
        _sink: &HostActionSink,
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

    /// Optional subtitle/description rendered beneath the tab title in Core's pinned Preferences
    /// page header (i18n key or already-localized literal text).
    fn settings_tab_description(
        &self,
        _tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        None
    }

    /// Optional macOS-style secondary sub-menu topics for `tab_id`.
    ///
    /// Returning a non-empty list enables Sub-Menu drill-down layout for `tab_id` when
    /// Preferences is in Sub-Menu mode; returning an empty `Vec` keeps the tab flat.
    fn settings_sub_sections(
        &self,
        _tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSubSectionDescriptor> {
        Vec::new()
    }

    /// Optional compact first-level overview header (status summary card / quick actions)
    /// rendered above the sub-menu rows when `tab_id` is showing its Sub-Menu overview.
    fn render_settings_overview_header(
        &self,
        _tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Option<AnyElement> {
        None
    }

    /// Renders a specific drilled-in sub-section of `tab_id` in Sub-Menu mode.
    ///
    /// Defaults to [`Self::render_settings_tab`] so plugins that only implement flat settings
    /// tabs require zero boilerplate.
    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        _sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        self.render_settings_tab(tab_id, view, sink)
    }

    /// Clears any focused settings text/secret input owned by this plugin (called by Core on
    /// tab switches, sub-section exit, layout mode changes, or closing Preferences).
    fn clear_settings_input_focus(&mut self) {}

    fn render_settings_tab(
        &self,
        _tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Option<AnyElement> {
        None
    }

    /// Structured searchable entries contributed by this plugin's settings tab(s) for the
    /// Preferences global search bar. Must be pure read-only (no I/O, no lazy hydration).
    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        Vec::new()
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

    /// Full system-appearance-aware theme palette hook including OS high-contrast state.
    /// Defaults to [`Self::provide_theme_palette_for_appearance`].
    fn provide_theme_palette_for_system(
        &self,
        system_tone: ThemeTone,
        system_accent: Option<RgbColor>,
        _system_high_contrast: pawsh_core::SystemHighContrast,
    ) -> Option<ThemePalette> {
        self.provide_theme_palette_for_appearance(system_tone, system_accent)
    }

    /// Unified [`SystemAppearance`]-aware theme palette hook replacing the telescoping legacy
    /// `provide_theme_palette*` variants. Defaults to [`Self::provide_theme_palette_for_system`].
    fn provide_theme_palette_for_system_appearance(
        &self,
        appearance: SystemAppearance,
    ) -> Option<ThemePalette> {
        self.provide_theme_palette_for_system(
            appearance.tone,
            appearance.accent,
            appearance.high_contrast,
        )
    }

    fn decorate_surface(&self, _style: &mut SurfaceStyle) {}

    fn apply_window_surface(&self, _window: &mut Window, _is_light: bool) {}

    /// Hardware-tier-aware window surface backdrop hook. Defaults to [`Self::apply_window_surface`].
    fn apply_window_surface_with_tier(
        &self,
        window: &mut Window,
        is_light: bool,
        _tier: pawsh_components::BackdropQualityTier,
    ) {
        self.apply_window_surface(window, is_light);
    }

    fn provide_motion_policy(&self) -> Option<MotionPolicy> {
        None
    }

    /// OS reduced-motion-aware motion policy provider hook.
    /// Defaults to [`Self::provide_motion_policy`].
    fn provide_motion_policy_for(&self, _os_reduce_motion: bool) -> Option<MotionPolicy> {
        self.provide_motion_policy()
    }

    /// Unified [`SystemAppearance`]-aware motion policy provider hook.
    /// Defaults to [`Self::provide_motion_policy_for`].
    fn provide_motion_policy_for_appearance(
        &self,
        appearance: SystemAppearance,
    ) -> Option<MotionPolicy> {
        self.provide_motion_policy_for(appearance.reduce_motion)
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

    /// Override to return `true` when supplying a custom terminal pane scrollbar or minimap
    /// (requires `PluginCapabilities::PANE_OVERLAY_UI`; e.g. `pawsh.minimap`).
    fn provides_pane_scrollbar(&self) -> bool {
        false
    }

    /// Additional right-edge inset in logical pixels reserved for the custom pane scrollbar or
    /// minimap (`0.0` when using Core's standard overlay scrollbar or floating overlay mode).
    fn pane_scrollbar_inset_px(&self) -> f32 {
        0.0
    }

    /// Visual right-edge width in logical pixels occupied by the custom pane scrollbar or minimap
    /// rail so top-right pane overlays (e.g. `pawsh.search`) stay clear of it even in overlay mode.
    /// Defaults to [`Self::pane_scrollbar_inset_px`].
    fn pane_scrollbar_visual_width_px(&self) -> f32 {
        self.pane_scrollbar_inset_px()
    }

    /// Renders a custom per-pane scrollbar or minimap rail; returning `None` falls back to Core's
    /// standard scrollbar.
    fn render_pane_scrollbar(
        &mut self,
        _ctx: &PaneOverlayContext<'_>,
        _view: &WorkspaceRenderView<'_>,
        _window: &Window,
        _sink: &HostActionSink,
    ) -> Option<AnyElement> {
        None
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

    /// Default horizontal workspace dock edge (`Left` or `Right`) when this plugin contributes a
    /// collapsible side panel, or `None` when it does not render a collapsible side panel (e.g.
    /// full-tab-only `WORKSPACE_VIEW` plugins).
    ///
    /// Smart defaults:
    /// - `PluginCapabilities::SIDEBAR_UI` plugins default to `Some(SidePanelDock::Left)`.
    /// - `PluginCapabilities::WORKSPACE_VIEW` drawer plugins default to `Some(SidePanelDock::Right)`.
    fn default_panel_dock(&self) -> Option<SidePanelDock> {
        let caps = self.capabilities();
        if caps.contains(PluginCapabilities::SIDEBAR_UI) {
            Some(SidePanelDock::Left)
        } else if caps.contains(PluginCapabilities::WORKSPACE_VIEW) {
            Some(SidePanelDock::Right)
        } else {
            None
        }
    }

    /// Returns `true` when users may dock this plugin's side panel on either the Left or Right
    /// workspace edge (defaults to `self.default_panel_dock().is_some()`).
    fn supports_panel_dock_switch(&self) -> bool {
        self.default_panel_dock().is_some()
    }

    /// Returns `true` when this plugin already renders its own in-header Left/Right dock toggle
    /// button so Core's workbench wrapper skips rendering a duplicate dock bar (default `false`).
    fn provides_own_panel_dock_control(&self) -> bool {
        false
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

    /// Session-aware visual environment isolation style resolver (requires
    /// `PluginCapabilities::ENV_ISOLATION`). Defaults to [`Self::resolve_environment_style`].
    fn resolve_environment_style_for_session(
        &self,
        _session_id: SessionId,
        target: &SessionTarget,
    ) -> Option<EnvironmentVisualStyle> {
        self.resolve_environment_style(target)
    }

    /// Per-session visual watermark override resolver (queried only on pane creation or
    /// `HostAction::RefreshSessionVisuals`, never per frame).
    fn resolve_session_watermark(
        &self,
        _tab_id: TabId,
        _session_id: SessionId,
    ) -> Option<SessionWatermark> {
        None
    }

    /// Override to return `true` when providing protocol-specific live settings controls inside
    /// a graphical desktop pane's live settings drawer (e.g. `pawsh.vnc`, `pawsh.rdp`).
    fn provides_desktop_controls(&self) -> bool {
        false
    }

    /// Renders optional protocol-specific live controls injected into a graphical desktop pane's
    /// live settings drawer (queried ONLY when the drawer is open — zero hot-path overhead).
    fn render_desktop_session_controls(
        &self,
        _session_id: SessionId,
        _target: &SessionTarget,
        _live_settings: &DesktopLiveSettings,
        _telemetry: &DesktopTelemetry,
        _view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Option<AnyElement> {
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
    active_event_mask: HookFlags,
    active_event_slots: Vec<(usize, HookFlags)>,
    active_titlebar: Vec<usize>,
    active_tab_strip: Vec<usize>,
    active_sidebar: Vec<usize>,
    active_layout: Vec<usize>,
    active_bottom_bar: Vec<usize>,
    active_status_segments: Vec<usize>,
    active_overlays: Vec<usize>,
    active_modifier_observers: Vec<usize>,
    active_settings: Vec<usize>,
    active_theme: Vec<usize>,
    active_surface: Vec<usize>,
    active_motion: Vec<usize>,
    active_terminal_bars: Vec<usize>,
    active_pane_overlays: Vec<usize>,
    active_workspace_views: Vec<usize>,
    active_highlighters: Vec<usize>,
    active_env_isolation: Vec<usize>,
    active_desktop_controls: Vec<usize>,
    cached_settings_tabs: Vec<SettingsTabDescriptor>,
    cached_titlebar_buttons: Vec<TitlebarButtonDescriptor>,
    cached_dockable_side_panels: Vec<DockableSidePanelDescriptor>,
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

    /// Registers multiple UI plugins in a single call.
    pub fn register_batch(&mut self, plugins: impl IntoIterator<Item = Box<dyn UiPlugin>>) {
        for plugin in plugins {
            self.register(plugin);
        }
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
        tracing::debug!(plugin = %id, "UI plugin activated");
        actions
    }

    /// Activates multiple UI plugins and rebuilds all active dispatch indices **once** at the end
    /// (avoiding O(P²) startup index rebuilds).
    pub fn activate_batch<'a>(
        &mut self,
        entries: impl IntoIterator<Item = (&'a PluginId, Option<&'a toml::Value>)>,
        config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let mut actions = Vec::new();
        let mut activated_count = 0usize;
        for (id, config) in entries {
            let Some(&idx) = self.index_by_id.get(id) else {
                continue;
            };
            if self.slots[idx].active {
                continue;
            }
            actions.extend(
                self.slots[idx]
                    .plugin
                    .on_activate(config, config_root, window, cx),
            );
            self.slots[idx].active = true;
            activated_count += 1;
        }
        if activated_count > 0 {
            self.rebuild_indices();
            tracing::info!(activated_count, "UI plugins activated");
        }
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
        tracing::debug!(plugin = %id, "UI plugin deactivated");
        actions
    }

    /// Deactivates multiple UI plugins and rebuilds active indices **once** at the end.
    pub fn deactivate_batch<'a>(
        &mut self,
        ids: impl IntoIterator<Item = &'a PluginId>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let mut actions = Vec::new();
        let mut changed = false;
        for id in ids {
            let Some(&idx) = self.index_by_id.get(id) else {
                continue;
            };
            if !self.slots[idx].active {
                continue;
            }
            actions.extend(self.slots[idx].plugin.on_deactivate(window, cx));
            self.slots[idx].active = false;
            changed = true;
        }
        if changed {
            self.rebuild_indices();
        }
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

    pub fn has_tab_strip(&self) -> bool {
        !self.active_tab_strip.is_empty()
    }

    /// Returns `true` when at least one active overlay plugin observes keyboard modifier changes
    /// (`false` -> zero GPUI modifier/capture listeners attached on root workbench).
    pub fn has_modifier_observers(&self) -> bool {
        !self.active_modifier_observers.is_empty()
    }

    /// Dispatches a window modifier-state change to active modifier-observing UI plugins.
    pub fn dispatch_modifiers_changed(
        &mut self,
        modifiers: Modifiers,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        sink: &HostActionSink,
        cx: &mut App,
    ) -> Vec<HostAction> {
        if self.active_modifier_observers.is_empty() {
            return Vec::new();
        }
        let mut actions = Vec::new();
        for i in 0..self.active_modifier_observers.len() {
            let idx = self.active_modifier_observers[i];
            actions.extend(
                self.slots[idx]
                    .plugin
                    .handle_modifiers_changed(modifiers, view, window, sink, cx),
            );
        }
        actions
    }

    /// Cancels pending or transient hold-modifier gestures across active modifier-observing plugins.
    pub fn dispatch_modifier_gesture_cancel(
        &mut self,
        reason: ModifierCancelReason,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        if self.active_modifier_observers.is_empty() {
            return Vec::new();
        }
        let mut actions = Vec::new();
        for i in 0..self.active_modifier_observers.len() {
            let idx = self.active_modifier_observers[i];
            actions.extend(
                self.slots[idx]
                    .plugin
                    .handle_modifier_gesture_cancel(reason, window, cx),
            );
        }
        actions
    }

    /// Returns `true` if any active `PANE_OVERLAY_UI` plugin currently supplies a custom pane
    /// scrollbar or minimap (queried dynamically so live `Standard <-> Minimap` mode toggles take
    /// effect immediately without reactivating the plugin).
    pub fn has_pane_scrollbar(&self) -> bool {
        self.active_pane_overlays
            .iter()
            .any(|&idx| self.slots[idx].plugin.provides_pane_scrollbar())
    }

    /// Returns the reserved right-edge inset (in logical pixels) requested by active custom pane
    /// scrollbar/minimap providers (`0.0` when disabled, in standard mode, or in overlay mode).
    pub fn pane_scrollbar_inset_px(&self) -> f32 {
        if self.active_pane_overlays.is_empty() {
            return 0.0;
        }
        self.active_pane_overlays.iter().fold(0.0_f32, |acc, &idx| {
            if !self.slots[idx].plugin.provides_pane_scrollbar() {
                return acc;
            }
            let inset = self.slots[idx].plugin.pane_scrollbar_inset_px();
            if inset.is_finite() && inset > 0.0 {
                acc.max(inset)
            } else {
                acc
            }
        })
    }

    /// Returns the visual right-edge width (in logical pixels) occupied by any active custom pane
    /// scrollbar/minimap rail, regardless of whether column-wrap space is reserved (`0.0` in
    /// standard scrollbar mode). Used by top-right pane overlays (e.g. `pawsh.search`) to stay
    /// clear of the minimap rail.
    pub fn pane_scrollbar_visual_width_px(&self) -> f32 {
        if self.active_pane_overlays.is_empty() {
            return 0.0;
        }
        self.active_pane_overlays.iter().fold(0.0_f32, |acc, &idx| {
            if !self.slots[idx].plugin.provides_pane_scrollbar() {
                return acc;
            }
            let width = self.slots[idx].plugin.pane_scrollbar_visual_width_px();
            if width.is_finite() && width > 0.0 {
                acc.max(width)
            } else {
                acc
            }
        })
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
        if let Some(flag) = ui_event_hook_flag(event) {
            if !self.active_event_mask.contains(flag) {
                return Vec::new();
            }
            let mut out = Vec::new();
            for i in 0..self.active_event_slots.len() {
                let (idx, mask) = self.active_event_slots[i];
                if mask.contains(flag) {
                    out.extend(self.slots[idx].plugin.handle_event(event, window, cx));
                }
            }
            return out;
        }
        let mut out = Vec::new();
        for i in 0..self.active_all.len() {
            let idx = self.active_all[i];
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
            if !self.slots[idx].plugin.wants_input(view) {
                continue;
            }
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

    pub fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if self.active_all.is_empty() {
            return None;
        }
        for &idx in &self.active_all {
            if !self.slots[idx].plugin.wants_input(view) {
                continue;
            }
            if let Some(copied) = self.slots[idx].plugin.handle_copy(view) {
                return Some(copied);
            }
        }
        None
    }

    pub fn handle_copy_for_plugin(
        &self,
        plugin_id: &PluginId,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        let &idx = self.index_by_id.get(plugin_id)?;
        if !self.slots[idx].active {
            return None;
        }
        self.slots[idx].plugin.handle_copy(view)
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
            if !self.slots[idx].plugin.wants_input(view) {
                continue;
            }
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
            if !self.slots[idx].plugin.wants_input(view) {
                continue;
            }
            if let Some(actions) = self.slots[idx].plugin.handle_text_input(text, view) {
                return Some(actions);
            }
        }
        None
    }

    /// Returns `true` if any active UI plugin currently blocks terminal IME anchoring
    /// (see [`UiPlugin::blocks_terminal_ime`]).
    #[must_use]
    pub fn any_plugin_blocks_terminal_ime(&self, view: &WorkspaceRenderView<'_>) -> bool {
        self.active_all
            .iter()
            .any(|&idx| self.slots[idx].plugin.blocks_terminal_ime(view))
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

    /// Returns cached user-toggleable titlebar button descriptors contributed by active plugins,
    /// ordered by plugin `(priority, registration_index)` matching titlebar render order.
    pub fn titlebar_buttons(&self) -> &[TitlebarButtonDescriptor] {
        &self.cached_titlebar_buttons
    }

    pub fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        self.render_titlebar_slot_filtered(slot, view, &[], sink)
    }

    pub fn render_titlebar_slot_filtered(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        hidden_buttons: &[String],
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if self.active_titlebar.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for &idx in &self.active_titlebar {
            out.extend(self.slots[idx].plugin.render_titlebar_slot_filtered(
                slot,
                view,
                hidden_buttons,
                sink,
            ));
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

    /// Renders an enhanced plugin-owned tab strip (pre-collecting tab badges from other active
    /// titlebar plugins). Returns `None` in ~1ns when no tab-strip plugin is active.
    pub fn render_tab_strip(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if self.active_tab_strip.is_empty() {
            return None;
        }
        let mut tab_badges: Vec<Vec<AnyElement>> = if view.active_sessions_display.shows_top_tabs()
        {
            view.tabs
                .iter()
                .map(|tab| self.render_tab_badges(tab, view))
                .collect()
        } else {
            Vec::new()
        };
        for i in 0..self.active_tab_strip.len() {
            let idx = self.active_tab_strip[i];
            if let Some(el) =
                self.slots[idx]
                    .plugin
                    .render_tab_strip(view, &mut tab_badges, window, sink)
            {
                return Some(el);
            }
        }
        None
    }

    /// Returns cached descriptors for all active UI plugins whose collapsible side panels support
    /// configurable Left/Right docking, ordered by `(priority, registration_index)`.
    pub fn dockable_side_panels(&self) -> &[DockableSidePanelDescriptor] {
        &self.cached_dockable_side_panels
    }

    /// Collects active collapsible panels from BOTH `render_sidebar(...)` (default `Left`) and
    /// `render_right_drawer(...)` (default `Right`), routing each rendered panel into the Left or
    /// Right bucket according to `view.effective_panel_dock(plugin_id, default_dock)`.
    ///
    /// Hot-disabled plugins are never visited and emit nothing on either side.
    pub fn render_docked_side_panels_detailed(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> (Vec<DockedSidePanel>, Vec<DockedSidePanel>) {
        if self.active_sidebar.is_empty() && self.active_workspace_views.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let mut left = Vec::new();
        let mut right = Vec::new();
        for i in 0..self.active_all.len() {
            let idx = self.active_all[i];
            let caps = self.slots[idx].caps;
            let plugin_id = self.slots[idx].id.clone();

            if caps.contains(PluginCapabilities::SIDEBAR_UI)
                && let Some(output) = self.slots[idx].plugin.render_sidebar(view, window, sink)
            {
                let default_dock = self.slots[idx]
                    .plugin
                    .default_panel_dock()
                    .unwrap_or(SidePanelDock::Left);
                let dockable = self.slots[idx].plugin.supports_panel_dock_switch();
                let has_own_dock_control = self.slots[idx].plugin.provides_own_panel_dock_control();
                let current_dock = if dockable {
                    view.effective_panel_dock(plugin_id.as_str(), default_dock)
                } else {
                    default_dock
                };
                let panel = DockedSidePanel {
                    plugin_id: plugin_id.clone(),
                    output,
                    default_dock,
                    current_dock,
                    dockable,
                    has_own_dock_control,
                };
                if current_dock.is_left() {
                    left.push(panel);
                } else {
                    right.push(panel);
                }
            }

            if caps.contains(PluginCapabilities::WORKSPACE_VIEW)
                && let Some(output) = self.slots[idx]
                    .plugin
                    .render_right_drawer(view, window, sink)
            {
                let default_dock = self.slots[idx]
                    .plugin
                    .default_panel_dock()
                    .unwrap_or(SidePanelDock::Right);
                let dockable = self.slots[idx].plugin.supports_panel_dock_switch();
                let has_own_dock_control = self.slots[idx].plugin.provides_own_panel_dock_control();
                let current_dock = if dockable {
                    view.effective_panel_dock(plugin_id.as_str(), default_dock)
                } else {
                    default_dock
                };
                let panel = DockedSidePanel {
                    plugin_id,
                    output,
                    default_dock,
                    current_dock,
                    dockable,
                    has_own_dock_control,
                };
                if current_dock.is_left() {
                    left.push(panel);
                } else {
                    right.push(panel);
                }
            }
        }
        (left, right)
    }

    /// Collects active collapsible panels from BOTH `render_sidebar(...)` and
    /// `render_right_drawer(...)`, routed into `(left_panels, right_panels)` according to
    /// `view.effective_panel_dock(plugin_id, default_dock)`.
    pub fn render_docked_side_panels(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> (Vec<SidebarRenderOutput>, Vec<SidebarRenderOutput>) {
        let (left, right) = self.render_docked_side_panels_detailed(view, window, sink);
        (
            left.into_iter().map(|p| p.output).collect(),
            right.into_iter().map(|p| p.output).collect(),
        )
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

    /// Returns `true` when at least one active UI plugin provides split-pane workspace layouts
    /// (e.g. `pawsh.split_panes` is enabled and active).
    #[inline]
    pub fn has_workspace_layout(&self) -> bool {
        !self.active_layout.is_empty()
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
        if self.active_bottom_bar.is_empty() || !view.chrome_layout.show_status_bar {
            return None;
        }
        let mut left = Vec::new();
        let mut right = Vec::new();
        if !view.chrome_layout.hide_status_plugins {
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
        self.cached_titlebar_buttons.clear();
        for &idx in &self.active_settings {
            self.cached_settings_tabs
                .extend(self.slots[idx].plugin.settings_tabs());
        }
        self.cached_settings_tabs.sort_by_key(|t| t.priority);
        self.rebuild_dockable_side_panels();
    }

    fn rebuild_dockable_side_panels(&mut self) {
        self.cached_dockable_side_panels.clear();
        for &idx in &self.active_all {
            let plugin = &self.slots[idx].plugin;
            if plugin.supports_panel_dock_switch()
                && let Some(default_dock) = plugin.default_panel_dock()
            {
                self.cached_dockable_side_panels
                    .push(DockableSidePanelDescriptor {
                        plugin_id: self.slots[idx].id.clone(),
                        default_dock,
                        provides_own_dock_control: plugin.provides_own_panel_dock_control(),
                    });
            }
        }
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

    /// Resolves an optional subtitle/description for a plugin settings tab across active
    /// `SETTINGS_UI` plugins.
    pub fn settings_tab_description(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        for &idx in &self.active_settings {
            if let Some(desc) = self.slots[idx]
                .plugin
                .settings_tab_description(tab_id, view)
            {
                return Some(desc);
            }
        }
        None
    }

    /// Resolves macOS-style secondary sub-menu topics for a plugin settings tab across active
    /// `SETTINGS_UI` plugins (returns empty `Vec` for flat tabs).
    pub fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSubSectionDescriptor> {
        for &idx in &self.active_settings {
            let subs = self.slots[idx].plugin.settings_sub_sections(tab_id, view);
            if !subs.is_empty() {
                return subs;
            }
        }
        Vec::new()
    }

    /// Renders an optional compact first-level overview header above a plugin tab's sub-menu list.
    pub fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        for &idx in &self.active_settings {
            if let Some(el) = self.slots[idx]
                .plugin
                .render_settings_overview_header(tab_id, view, sink)
            {
                return Some(el);
            }
        }
        None
    }

    /// Renders a specific drilled-in sub-section for a plugin settings tab across active
    /// `SETTINGS_UI` plugins.
    pub fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        for &idx in &self.active_settings {
            if let Some(el) = self.slots[idx].plugin.render_settings_sub_section(
                tab_id,
                sub_section_id,
                view,
                sink,
            ) {
                return Some(el);
            }
        }
        None
    }

    /// Clears any focused settings text/secret inputs across all active `SETTINGS_UI` plugins.
    pub fn clear_all_settings_input_focus(&mut self) {
        for i in 0..self.active_settings.len() {
            let idx = self.active_settings[i];
            self.slots[idx].plugin.clear_settings_input_focus();
        }
    }

    /// Collects structured searchable setting entries from all active settings plugins.
    pub fn settings_search_items(&self, view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        let mut out = Vec::new();
        for &idx in &self.active_settings {
            out.extend(self.slots[idx].plugin.settings_search_items(view));
        }
        out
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

    /// Renders a custom per-pane scrollbar or minimap rail from active `PANE_OVERLAY_UI`
    /// scrollbar providers. Returns `None` in ~1ns when disabled or using Core's standard scrollbar.
    pub fn render_pane_scrollbar(
        &mut self,
        ctx: &PaneOverlayContext<'_>,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if self.active_pane_overlays.is_empty() {
            return None;
        }
        for i in 0..self.active_pane_overlays.len() {
            let idx = self.active_pane_overlays[i];
            if !self.slots[idx].plugin.provides_pane_scrollbar() {
                continue;
            }
            if let Some(el) = self.slots[idx]
                .plugin
                .render_pane_scrollbar(ctx, view, window, sink)
            {
                return Some(el);
            }
        }
        None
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

    /// Resolves the session-scoped [`EnvironmentVisualStyle`] for `(session_id, target)` from
    /// active `ENV_ISOLATION` plugins.
    pub fn resolve_environment_style_for_session(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
    ) -> Option<EnvironmentVisualStyle> {
        if self.active_env_isolation.is_empty() {
            return None;
        }
        self.active_env_isolation.iter().find_map(|&idx| {
            self.slots[idx]
                .plugin
                .resolve_environment_style_for_session(session_id, target)
        })
    }

    /// Resolves a per-session [`SessionWatermark`] override across active UI plugins
    /// (queried only on pane creation or `HostAction::RefreshSessionVisuals`, never per frame).
    pub fn resolve_session_watermark(
        &self,
        tab_id: TabId,
        session_id: SessionId,
    ) -> Option<SessionWatermark> {
        if self.active_all.is_empty() {
            return None;
        }
        self.active_all.iter().find_map(|&idx| {
            self.slots[idx]
                .plugin
                .resolve_session_watermark(tab_id, session_id)
        })
    }

    /// Renders protocol-specific live controls contributed for a graphical remote desktop session's
    /// open live settings drawer (returns empty `Vec` in ~1ns when none are registered).
    pub fn render_desktop_session_controls(
        &self,
        session_id: SessionId,
        target: &SessionTarget,
        live_settings: &DesktopLiveSettings,
        telemetry: &DesktopTelemetry,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if self.active_desktop_controls.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for &idx in &self.active_desktop_controls {
            if let Some(el) = self.slots[idx].plugin.render_desktop_session_controls(
                session_id,
                target,
                live_settings,
                telemetry,
                view,
                sink,
            ) {
                out.push(el);
            }
        }
        out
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
        self.resolve_appearance_for_system(
            system_tone,
            system_accent,
            pawsh_core::SystemHighContrast::inactive(),
        )
    }

    /// Computes the active [`ResolvedTheme`] honoring OS `system_tone`, optional `system_accent`,
    /// and OS `system_high_contrast` state.
    pub fn resolve_appearance_for_system(
        &self,
        system_tone: ThemeTone,
        system_accent: Option<RgbColor>,
        system_high_contrast: pawsh_core::SystemHighContrast,
    ) -> Arc<ResolvedTheme> {
        self.resolve_appearance_for_system_appearance(SystemAppearance::new(
            system_tone,
            system_accent,
            system_high_contrast,
            false,
        ))
    }

    /// Computes the active [`ResolvedTheme`] from a unified [`SystemAppearance`] snapshot.
    pub fn resolve_appearance_for_system_appearance(
        &self,
        appearance: SystemAppearance,
    ) -> Arc<ResolvedTheme> {
        let effective_tone = if appearance.high_contrast.active {
            appearance.high_contrast.effective_tone(appearance.tone)
        } else {
            appearance.tone
        };
        if self.active_theme.is_empty()
            && self.active_surface.is_empty()
            && (appearance.high_contrast.active || appearance.accent.is_none())
        {
            return ResolvedTheme::core_default_for(
                effective_tone,
                appearance.high_contrast.active,
            );
        }
        let palette = self
            .active_theme
            .iter()
            .find_map(|&idx| {
                self.slots[idx]
                    .plugin
                    .provide_theme_palette_for_system_appearance(appearance)
            })
            .unwrap_or_else(|| {
                let base =
                    ThemePalette::core_default_for(effective_tone, appearance.high_contrast.active);
                if base.high_contrast {
                    base
                } else {
                    match appearance.accent {
                        Some(accent) => base.with_accent(accent),
                        None => base,
                    }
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
        self.apply_window_surface_with_tier(
            window,
            is_light,
            pawsh_components::BackdropQualityTier::Full,
        );
    }

    /// Applies hardware-tier-aware OS window backdrop via active surface decorator plugins,
    /// or resets to Core opaque when none are active or `tier == BackdropQualityTier::Flat`.
    pub fn apply_window_surface_with_tier(
        &self,
        window: &mut Window,
        is_light: bool,
        tier: pawsh_components::BackdropQualityTier,
    ) {
        if self.active_surface.is_empty() {
            crate::window_chrome::apply_opaque_surface(window);
            return;
        }
        for &idx in &self.active_surface {
            self.slots[idx]
                .plugin
                .apply_window_surface_with_tier(window, is_light, tier);
        }
    }

    /// Resolves active [`MotionPolicy`] (returns [`MotionPolicy::instant()`] when `pawsh.motion` is disabled).
    pub fn resolve_motion_policy(&self) -> MotionPolicy {
        self.resolve_motion_policy_for(false)
    }

    /// Resolves active [`MotionPolicy`] accounting for OS `os_reduce_motion` preference
    /// (returns [`MotionPolicy::instant()`] when `pawsh.motion` is disabled).
    pub fn resolve_motion_policy_for(&self, os_reduce_motion: bool) -> MotionPolicy {
        self.resolve_motion_policy_for_appearance(SystemAppearance {
            reduce_motion: os_reduce_motion,
            ..SystemAppearance::default()
        })
    }

    /// Resolves active [`MotionPolicy`] from a unified [`SystemAppearance`] snapshot.
    pub fn resolve_motion_policy_for_appearance(
        &self,
        appearance: SystemAppearance,
    ) -> MotionPolicy {
        self.active_motion
            .iter()
            .find_map(|&idx| {
                self.slots[idx]
                    .plugin
                    .provide_motion_policy_for_appearance(appearance)
            })
            .unwrap_or_else(MotionPolicy::instant)
    }

    fn rebuild_indices(&mut self) {
        self.active_all.clear();
        self.active_event_mask = HookFlags::empty();
        self.active_event_slots.clear();
        self.active_titlebar.clear();
        self.active_tab_strip.clear();
        self.active_sidebar.clear();
        self.active_layout.clear();
        self.active_bottom_bar.clear();
        self.active_status_segments.clear();
        self.active_overlays.clear();
        self.active_modifier_observers.clear();
        self.active_settings.clear();
        self.active_theme.clear();
        self.active_surface.clear();
        self.active_motion.clear();
        self.active_terminal_bars.clear();
        self.active_pane_overlays.clear();
        self.active_workspace_views.clear();
        self.active_highlighters.clear();
        self.active_env_isolation.clear();
        self.active_desktop_controls.clear();
        self.cached_settings_tabs.clear();
        self.cached_titlebar_buttons.clear();
        self.cached_dockable_side_panels.clear();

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
            let ev_hooks = self.slots[idx].plugin.subscribed_events();
            if !ev_hooks.is_empty() {
                self.active_event_mask |= ev_hooks;
                self.active_event_slots.push((idx, ev_hooks));
            }
            if caps.contains(PluginCapabilities::TITLEBAR_UI) {
                self.active_titlebar.push(idx);
                self.cached_titlebar_buttons
                    .extend(self.slots[idx].plugin.titlebar_buttons());
                if self.slots[idx].plugin.provides_tab_strip() {
                    self.active_tab_strip.push(idx);
                }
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
                if self.slots[idx].plugin.observes_modifiers() {
                    self.active_modifier_observers.push(idx);
                }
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
            if self.slots[idx].plugin.provides_desktop_controls() {
                self.active_desktop_controls.push(idx);
            }
            if caps.contains(PluginCapabilities::ROW_HIGHLIGHTER) {
                self.active_highlighters.push(idx);
            }
            if caps.contains(PluginCapabilities::ENV_ISOLATION) {
                self.active_env_isolation.push(idx);
            }
            if self.slots[idx].plugin.supports_panel_dock_switch()
                && let Some(default_dock) = self.slots[idx].plugin.default_panel_dock()
            {
                self.cached_dockable_side_panels
                    .push(DockableSidePanelDescriptor {
                        plugin_id: self.slots[idx].id.clone(),
                        default_dock,
                        provides_own_dock_control: self.slots[idx]
                            .plugin
                            .provides_own_panel_dock_control(),
                    });
            }
        }
        self.cached_settings_tabs.sort_by_key(|t| t.priority);
    }
}

/// Maps a [`HostEvent`] variant to its corresponding [`HookFlags`] subscription bit for
/// `O(1)` bitmask-gated UI event dispatch.
#[inline]
const fn ui_event_hook_flag(event: &HostEvent) -> Option<HookFlags> {
    match event {
        HostEvent::SessionOpened { .. } => Some(HookFlags::ON_SESSION_OPENED),
        HostEvent::SessionClosed { .. } => Some(HookFlags::ON_SESSION_CLOSED),
        HostEvent::SessionStateChanged { .. } => Some(HookFlags::ON_STATE_CHANGED),
        HostEvent::SessionTitleChanged { .. } => Some(HookFlags::ON_TITLE_CHANGED),
        HostEvent::SessionResized { .. } => Some(HookFlags::ON_RESIZE),
        HostEvent::SessionBell { .. } => Some(HookFlags::ON_BELL),
        HostEvent::SessionTransportEvent(_) => Some(HookFlags::ON_TRANSPORT_INTERACTION),
        HostEvent::ActiveTabChanged(_) => Some(HookFlags::ON_ACTIVE_TAB_CHANGED),
        HostEvent::ActivePaneChanged(_) => Some(HookFlags::ON_ACTIVE_PANE_CHANGED),
        HostEvent::TabOpened { .. } | HostEvent::TabClosed { .. } => {
            Some(HookFlags::ON_TAB_LIFECYCLE)
        }
        HostEvent::SessionBackgroundActivity { .. } => Some(HookFlags::ON_OUTPUT_BURST),
        HostEvent::CommandFinished { .. } => Some(HookFlags::ON_COMMAND_FINISHED),
        HostEvent::AppearanceChanged => Some(HookFlags::ON_APPEARANCE_CHANGED),
        HostEvent::TerminalConfigChanged => Some(HookFlags::ON_TERMINAL_CONFIG),
        HostEvent::LocaleChanged(_) => Some(HookFlags::ON_LOCALE_CHANGED),
        HostEvent::SystemAppearanceChanged { .. }
        | HostEvent::SystemAccentChanged { .. }
        | HostEvent::SystemHighContrastChanged { .. } => {
            Some(HookFlags::ON_SYSTEM_APPEARANCE_CHANGED)
        }
        HostEvent::CwdChanged { .. } | HostEvent::SessionCwdUpdated(_) => {
            Some(HookFlags::ON_CWD_CHANGED)
        }
        HostEvent::CommandBlockUpdated { .. } | HostEvent::SessionRunningCommandChanged { .. } => {
            Some(HookFlags::ON_COMMAND_BLOCK)
        }
        HostEvent::ExternalFilesHover { .. } | HostEvent::ExternalFilesDropped { .. } => {
            Some(HookFlags::ON_FILE_DROP)
        }
        HostEvent::SystemWake | HostEvent::NetworkChanged { .. } => {
            Some(HookFlags::ON_SYSTEM_POWER_NET)
        }
        HostEvent::TerminalInputActivity { .. } => Some(HookFlags::ON_INTELLISENSE),
        HostEvent::ConfigSaved { .. } => Some(HookFlags::ON_CONFIG_SAVED),
        HostEvent::TerminalProgressChanged { .. } => Some(HookFlags::ON_TERMINAL_PROGRESS),
        HostEvent::TerminalNotification { .. } => Some(HookFlags::ON_TERMINAL_NOTIFICATION),
        HostEvent::TerminalLineOutput(_) => Some(HookFlags::ON_LINE_OUTPUT),
        HostEvent::ConfigReloadedExternally { .. } | HostEvent::ThemesChangedExternally { .. } => {
            Some(HookFlags::ON_CONFIG_RELOADED)
        }
        HostEvent::PluginEnabled(_) | HostEvent::PluginDisabled(_) | HostEvent::CliFlag { .. } => {
            None
        }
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
    fn resolve_environment_style_for_session_isolates_identical_targets() {
        struct SessionScopedEnvPlugin {
            override_session: SessionId,
        }
        impl UiPlugin for SessionScopedEnvPlugin {
            fn id(&self) -> PluginId {
                PluginId::from("test.session_env")
            }
            fn capabilities(&self) -> PluginCapabilities {
                PluginCapabilities::ENV_ISOLATION
            }
            fn resolve_environment_style_for_session(
                &self,
                session_id: SessionId,
                _target: &SessionTarget,
            ) -> Option<EnvironmentVisualStyle> {
                (session_id == self.override_session).then(EnvironmentVisualStyle::prod)
            }
        }

        let sid_a = SessionId::new();
        let sid_b = SessionId::new();
        let shared_target = SessionTarget::local(&pawsh_core::LocalShellConfig::default());

        let mut reg = UiExtensionRegistry::new();
        reg.register(Box::new(SessionScopedEnvPlugin {
            override_session: sid_a,
        }));
        activate_slot_for_test(&mut reg, "test.session_env");

        assert_eq!(
            reg.resolve_environment_style_for_session(sid_a, &shared_target)
                .map(|s| s.id),
            Some("prod".to_string())
        );
        assert!(
            reg.resolve_environment_style_for_session(sid_b, &shared_target)
                .is_none()
        );
        assert!(reg.resolve_environment_style(&shared_target).is_none());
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
    fn resolve_appearance_for_system_applies_high_contrast_core_fallback_and_plugin() {
        let reg = UiExtensionRegistry::new();
        let hc_dark = reg.resolve_appearance_for_system(
            ThemeTone::Light,
            Some(RgbColor::from_u32(0xFF0000)),
            pawsh_core::SystemHighContrast::active_with_tone(Some(ThemeTone::Dark)),
        );
        assert!(hc_dark.palette.high_contrast);
        assert!(!hc_dark.palette.is_light);
        assert_eq!(hc_dark.palette.id, "pawsh-core-hc-dark");

        let hc_light = reg.resolve_appearance_for_system(
            ThemeTone::Dark,
            None,
            pawsh_core::SystemHighContrast::active_with_tone(Some(ThemeTone::Light)),
        );
        assert!(hc_light.palette.high_contrast);
        assert!(hc_light.palette.is_light);
        assert_eq!(hc_light.palette.id, "pawsh-core-hc-light");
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

    #[test]
    fn registry_handle_copy_and_workspace_effective_motion() {
        struct CopyPlugin {
            id: &'static str,
            copied: Option<&'static str>,
        }

        impl UiPlugin for CopyPlugin {
            fn id(&self) -> PluginId {
                PluginId::from(self.id)
            }

            fn capabilities(&self) -> PluginCapabilities {
                PluginCapabilities::OVERLAY_UI
            }

            fn handle_copy(&self, _view: &WorkspaceRenderView<'_>) -> Option<String> {
                self.copied.map(str::to_string)
            }
        }

        let mut reg = UiExtensionRegistry::new();
        reg.register(Box::new(CopyPlugin {
            id: "test.copy_none",
            copied: None,
        }));
        reg.register(Box::new(CopyPlugin {
            id: "test.copy_some",
            copied: Some("selected-host"),
        }));
        activate_slot_for_test(&mut reg, "test.copy_none");
        activate_slot_for_test(&mut reg, "test.copy_some");

        let theme = ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
        let terminal_settings = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let motion = MotionPolicy::ultra();

        let make_view = |reduce_motion: bool| WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
            active_sessions_display: ActiveSessionsDisplay::default(),
            chrome_layout: crate::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        let normal_view = make_view(false);
        assert!(normal_view.effective_motion().enabled);
        assert_eq!(
            reg.handle_copy(&normal_view).as_deref(),
            Some("selected-host")
        );
        assert_eq!(
            reg.handle_copy_for_plugin(&PluginId::from("test.copy_some"), &normal_view)
                .as_deref(),
            Some("selected-host")
        );
        assert_eq!(
            reg.handle_copy_for_plugin(&PluginId::from("test.copy_none"), &normal_view),
            None
        );

        let reduced_view = make_view(true);
        assert!(!reduced_view.effective_motion().enabled);
    }

    #[test]
    fn registry_indexes_tab_strip_watermark_and_pane_scrollbar() {
        struct TabsAndScrollbarPlugin;

        impl UiPlugin for TabsAndScrollbarPlugin {
            fn id(&self) -> PluginId {
                PluginId::from("test.tabs_and_minimap")
            }

            fn capabilities(&self) -> PluginCapabilities {
                PluginCapabilities::TITLEBAR_UI | PluginCapabilities::PANE_OVERLAY_UI
            }

            fn provides_tab_strip(&self) -> bool {
                true
            }

            fn provides_pane_scrollbar(&self) -> bool {
                true
            }

            fn pane_scrollbar_inset_px(&self) -> f32 {
                84.0
            }

            fn resolve_session_watermark(
                &self,
                _tab_id: TabId,
                _session_id: SessionId,
            ) -> Option<SessionWatermark> {
                Some(SessionWatermark {
                    enabled: true,
                    text: "PROD".to_string(),
                    color: None,
                    opacity: 0.08,
                    font_scale: 1.2,
                })
            }
        }

        let mut reg = UiExtensionRegistry::new();
        let tab_id = TabId::new();
        let session_id = SessionId::new();
        assert!(!reg.has_tab_strip());
        assert!(!reg.has_pane_scrollbar());
        assert_eq!(reg.pane_scrollbar_inset_px(), 0.0);
        assert!(reg.resolve_session_watermark(tab_id, session_id).is_none());

        reg.register(Box::new(TabsAndScrollbarPlugin));
        activate_slot_for_test(&mut reg, "test.tabs_and_minimap");

        assert!(reg.has_tab_strip());
        assert!(reg.has_pane_scrollbar());
        assert_eq!(reg.pane_scrollbar_inset_px(), 84.0);
        let wm = reg
            .resolve_session_watermark(tab_id, session_id)
            .expect("session watermark should resolve");
        assert!(wm.is_visible());
        assert_eq!(wm.text, "PROD");
    }

    #[test]
    fn pane_scrollbar_toggles_live_between_standard_and_minimap() {
        use std::sync::atomic::{AtomicBool, Ordering};

        struct LiveToggleScrollbarPlugin {
            minimap_enabled: Arc<AtomicBool>,
            reserve_space: Arc<AtomicBool>,
        }

        impl UiPlugin for LiveToggleScrollbarPlugin {
            fn id(&self) -> PluginId {
                PluginId::from("test.live_minimap")
            }

            fn capabilities(&self) -> PluginCapabilities {
                PluginCapabilities::PANE_OVERLAY_UI
            }

            fn provides_pane_scrollbar(&self) -> bool {
                self.minimap_enabled.load(Ordering::Relaxed)
            }

            fn pane_scrollbar_inset_px(&self) -> f32 {
                if self.minimap_enabled.load(Ordering::Relaxed)
                    && self.reserve_space.load(Ordering::Relaxed)
                {
                    76.0
                } else {
                    0.0
                }
            }

            fn pane_scrollbar_visual_width_px(&self) -> f32 {
                if self.minimap_enabled.load(Ordering::Relaxed) {
                    76.0
                } else {
                    0.0
                }
            }
        }

        let minimap_enabled = Arc::new(AtomicBool::new(false));
        let reserve_space = Arc::new(AtomicBool::new(true));
        let mut reg = UiExtensionRegistry::new();
        reg.register(Box::new(LiveToggleScrollbarPlugin {
            minimap_enabled: Arc::clone(&minimap_enabled),
            reserve_space: Arc::clone(&reserve_space),
        }));
        activate_slot_for_test(&mut reg, "test.live_minimap");

        // Starts in Standard mode -> no custom scrollbar, 0 inset, 0 visual width.
        assert!(!reg.has_pane_scrollbar());
        assert_eq!(reg.pane_scrollbar_inset_px(), 0.0);
        assert_eq!(reg.pane_scrollbar_visual_width_px(), 0.0);

        // Live toggle to Minimap (reserve_space = true) WITHOUT reactivating plugin.
        minimap_enabled.store(true, Ordering::Relaxed);
        assert!(reg.has_pane_scrollbar());
        assert_eq!(reg.pane_scrollbar_inset_px(), 76.0);
        assert_eq!(reg.pane_scrollbar_visual_width_px(), 76.0);

        // Live toggle to floating overlay mode (reserve_space = false): column inset is 0,
        // visual rail width remains 76 so overlays stay clear of the minimap.
        reserve_space.store(false, Ordering::Relaxed);
        assert!(reg.has_pane_scrollbar());
        assert_eq!(reg.pane_scrollbar_inset_px(), 0.0);
        assert_eq!(reg.pane_scrollbar_visual_width_px(), 76.0);

        // Live toggle back to Standard -> custom scrollbar disabled & Core scrollbar restored.
        minimap_enabled.store(false, Ordering::Relaxed);
        assert!(!reg.has_pane_scrollbar());
        assert_eq!(reg.pane_scrollbar_inset_px(), 0.0);
        assert_eq!(reg.pane_scrollbar_visual_width_px(), 0.0);
    }

    #[test]
    fn registry_indexes_modifier_observers_only_when_active() {
        struct ModifierObserverPlugin;

        impl UiPlugin for ModifierObserverPlugin {
            fn id(&self) -> PluginId {
                PluginId::from("test.modifier_observer")
            }

            fn capabilities(&self) -> PluginCapabilities {
                PluginCapabilities::OVERLAY_UI
            }

            fn observes_modifiers(&self) -> bool {
                true
            }
        }

        let mut reg = UiExtensionRegistry::new();
        assert!(!reg.has_modifier_observers());

        reg.register(Box::new(ModifierObserverPlugin));
        assert!(!reg.has_modifier_observers());

        activate_slot_for_test(&mut reg, "test.modifier_observer");
        assert!(reg.has_modifier_observers());
    }

    #[test]
    fn registry_gates_input_on_wants_input_and_tracks_event_subscriptions() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        struct GatedPlugin {
            id: &'static str,
            wants: Arc<AtomicBool>,
            paste_calls: Arc<AtomicUsize>,
            events: HookFlags,
        }

        impl UiPlugin for GatedPlugin {
            fn id(&self) -> PluginId {
                PluginId::from(self.id)
            }

            fn capabilities(&self) -> PluginCapabilities {
                PluginCapabilities::OVERLAY_UI
            }

            fn subscribed_events(&self) -> HookFlags {
                self.events
            }

            fn wants_input(&self, _view: &WorkspaceRenderView<'_>) -> bool {
                self.wants.load(Ordering::Relaxed)
            }

            fn handle_paste(
                &mut self,
                _text: &str,
                _view: &WorkspaceRenderView<'_>,
            ) -> Option<Vec<HostAction>> {
                self.paste_calls.fetch_add(1, Ordering::Relaxed);
                Some(Vec::new())
            }
        }

        let wants = Arc::new(AtomicBool::new(false));
        let paste_calls = Arc::new(AtomicUsize::new(0));
        let mut reg = UiExtensionRegistry::new();
        reg.register_batch(vec![Box::new(GatedPlugin {
            id: "test.gated",
            wants: Arc::clone(&wants),
            paste_calls: Arc::clone(&paste_calls),
            events: HookFlags::ON_LOCALE_CHANGED,
        }) as Box<dyn UiPlugin>]);
        activate_slot_for_test(&mut reg, "test.gated");

        assert!(reg.active_event_mask.contains(HookFlags::ON_LOCALE_CHANGED));
        assert!(!reg.active_event_mask.contains(HookFlags::ON_BELL));

        let theme = ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
        let terminal_settings = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let motion = MotionPolicy::instant();
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
            active_sessions_display: ActiveSessionsDisplay::default(),
            chrome_layout: crate::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(gpui_kit::px(800.0), gpui_kit::px(600.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        // Zero-alloc WorkspaceRenderView i18n bridge methods
        assert_eq!(
            view.msg(pawsh_core::CoreKey::Preferences).as_str(),
            "Preferences"
        );
        assert_eq!(view.tr("core.common.save").as_str(), "Save");

        // `wants_input == false` skips `handle_paste` completely
        assert!(reg.handle_paste("hello", &view).is_none());
        assert_eq!(paste_calls.load(Ordering::Relaxed), 0);

        // `wants_input == true` delivers `handle_paste`
        wants.store(true, Ordering::Relaxed);
        assert!(reg.handle_paste("hello", &view).is_some());
        assert_eq!(paste_calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn workspace_render_view_is_plugin_active_respects_descriptors_and_command_fallback() {
        use pawsh_plugin_api::{CommandSpec, PluginCategory, PluginManifest};

        let theme = ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_core_bundles(pawsh_core::Locale::En).snapshot();
        let terminal_settings = TerminalSettings::default();
        let mut commands = CommandRegistry::new();
        commands.register(CommandSpec::new(
            "split.horizontal",
            "pawsh.split_panes",
            "Split Horizontal",
        ));
        let services = ServiceRegistry::new();
        let motion = MotionPolicy::instant();

        let make_desc = |id: &'static str, state: PluginState| PluginDescriptor {
            manifest: PluginManifest {
                id: PluginId::from(id),
                name: id,
                version: "1.0.0",
                description: id,
                author: "test",
                category: PluginCategory::Utility,
                capabilities: PluginCapabilities::empty(),
                enabled_by_default: true,
                optional_dependencies: &[],
            },
            state,
            enabled: state == PluginState::Active,
            fault_reason: None,
        };

        let descriptors = vec![
            make_desc("pawsh.sftp", PluginState::Active),
            make_desc("pawsh.ssh_tunnels", PluginState::Inactive),
            make_desc("pawsh.broken", PluginState::Faulted),
        ];

        // 1. Authoritative descriptor mode: active -> true; inactive / faulted / unlisted -> false.
        let view_with_descs = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
            active_sessions_display: ActiveSessionsDisplay::default(),
            chrome_layout: crate::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(gpui_kit::px(800.0), gpui_kit::px(600.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &descriptors,
            services: &services,
        };
        assert!(view_with_descs.is_plugin_active("pawsh.sftp"));
        assert!(!view_with_descs.is_plugin_active("pawsh.ssh_tunnels"));
        assert!(!view_with_descs.is_plugin_active("pawsh.broken"));
        assert!(!view_with_descs.is_plugin_active("pawsh.split_panes"));

        // 2. Fallback mode when `plugin_descriptors` is empty: checks active command owners.
        let view_fallback = WorkspaceRenderView {
            plugin_descriptors: &[],
            ..view_with_descs
        };
        assert!(view_fallback.is_plugin_active("pawsh.split_panes"));
        assert!(!view_fallback.is_plugin_active("pawsh.ssh_tunnels"));
        assert!(!view_fallback.is_plugin_active("pawsh.sftp"));
    }

    #[test]
    fn system_appearance_unified_hooks_and_workspace_viewport_metrics() {
        struct UnifiedAppearancePlugin;

        impl UiPlugin for UnifiedAppearancePlugin {
            fn id(&self) -> PluginId {
                PluginId::from("test.unified_appearance")
            }

            fn capabilities(&self) -> PluginCapabilities {
                PluginCapabilities::THEME_PROVIDER | PluginCapabilities::MOTION_EFFECTS
            }

            fn provide_theme_palette_for_system_appearance(
                &self,
                appearance: SystemAppearance,
            ) -> Option<ThemePalette> {
                let base = ThemePalette::core_default_for(
                    appearance.high_contrast.effective_tone(appearance.tone),
                    appearance.high_contrast.active,
                );
                Some(match appearance.accent {
                    Some(accent) if !base.high_contrast => base.with_accent(accent),
                    _ => base,
                })
            }

            fn provide_motion_policy_for_appearance(
                &self,
                appearance: SystemAppearance,
            ) -> Option<MotionPolicy> {
                Some(if appearance.reduce_motion {
                    MotionPolicy::instant()
                } else {
                    MotionPolicy::ultra()
                })
            }
        }

        let mut reg = UiExtensionRegistry::new();
        reg.register(Box::new(UnifiedAppearancePlugin));
        activate_slot_for_test(&mut reg, "test.unified_appearance");

        let accent = RgbColor::from_u32(0x10B981);
        let appearance = SystemAppearance::new(
            ThemeTone::Light,
            Some(accent),
            pawsh_core::SystemHighContrast::inactive(),
            true,
        );
        let resolved = reg.resolve_appearance_for_system_appearance(appearance);
        assert!(resolved.palette.is_light);
        assert_eq!(resolved.palette.colors.accent, accent);
        let motion = reg.resolve_motion_policy_for_appearance(appearance);
        assert!(!motion.enabled);

        let normal_motion = reg.resolve_motion_policy_for_appearance(SystemAppearance::dark());
        assert!(normal_motion.allows_springs());

        // WorkspaceRenderView scale + viewport_metrics
        let scaled_theme = Arc::new(resolved.with_ui_scale(1.5));
        let i18n = Arc::new(pawsh_core::I18nRegistry::new().snapshot());
        let term = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &scaled_theme,
            motion: &normal_motion,
            i18n: &i18n,
            system_tone: ThemeTone::Light,
            system_accent: Some(accent),
            terminal_settings: &term,
            active_sessions_display: ActiveSessionsDisplay::default(),
            chrome_layout: crate::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(gpui_kit::px(900.0), gpui_kit::px(600.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };
        assert_eq!(view.scale(), pawsh_components::UiScale::new(1.5));
        assert_eq!(
            view.density(),
            &pawsh_components::DensityMetrics::COMFORTABLE
        );
        assert_eq!(view.chrome_metrics(), &crate::ChromeMetrics::COMFORTABLE);
        let metrics = view.viewport_metrics();
        assert!((metrics.design_width() - 600.0).abs() < 0.05);
        assert!((metrics.design_height() - 400.0).abs() < 0.05);
        assert!(metrics.is_at_least_design_width(600.0));
        assert!(!metrics.is_at_least_design_width(640.0));

        // Quake compact_bars compacts chrome_metrics independently of theme density()
        let quake_view = WorkspaceRenderView {
            chrome_layout: crate::ChromeLayoutState {
                quake_active: true,
                compact_bars: true,
                ..crate::ChromeLayoutState::default()
            },
            ..view
        };
        assert_eq!(
            quake_view.density(),
            &pawsh_components::DensityMetrics::COMFORTABLE
        );
        assert_eq!(quake_view.chrome_metrics(), &crate::ChromeMetrics::COMPACT);
    }

    #[gpui_kit::test]
    fn titlebar_buttons_cache_order_deactivation_and_filtered_rendering(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::IntoElement as _;

        struct SingleBtnPlugin {
            id: &'static str,
            btn_id: &'static str,
            prio: i32,
            slot: TitlebarSlot,
        }

        impl UiPlugin for SingleBtnPlugin {
            fn id(&self) -> PluginId {
                PluginId::from(self.id)
            }

            fn capabilities(&self) -> PluginCapabilities {
                PluginCapabilities::TITLEBAR_UI
            }

            fn priority(&self) -> i32 {
                self.prio
            }

            fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
                vec![TitlebarButtonDescriptor {
                    id: self.btn_id.to_string(),
                    owner: self.id(),
                    slot: self.slot,
                    label: self.btn_id.to_string(),
                    icon_path: None,
                }]
            }

            fn render_titlebar_slot(
                &self,
                slot: TitlebarSlot,
                _view: &WorkspaceRenderView<'_>,
                _sink: &HostActionSink,
            ) -> Vec<AnyElement> {
                if slot == self.slot {
                    vec![gpui_kit::div().into_any_element()]
                } else {
                    Vec::new()
                }
            }
        }

        let mut reg = UiExtensionRegistry::new();
        reg.register(Box::new(SingleBtnPlugin {
            id: "test.b",
            btn_id: "test.b.btn",
            prio: 50,
            slot: TitlebarSlot::Right,
        }));
        reg.register(Box::new(SingleBtnPlugin {
            id: "test.a",
            btn_id: "test.a.btn",
            prio: 10,
            slot: TitlebarSlot::Right,
        }));
        reg.register(Box::new(SingleBtnPlugin {
            id: "test.left",
            btn_id: "test.left.btn",
            prio: 20,
            slot: TitlebarSlot::Left,
        }));
        assert_eq!(reg.titlebar_buttons(), &[]);

        activate_slot_for_test(&mut reg, "test.b");
        activate_slot_for_test(&mut reg, "test.a");
        activate_slot_for_test(&mut reg, "test.left");

        let ids: Vec<&str> = reg
            .titlebar_buttons()
            .iter()
            .map(|b| b.id.as_str())
            .collect();
        assert_eq!(ids, vec!["test.a.btn", "test.left.btn", "test.b.btn"]);

        let theme = Arc::new(ResolvedTheme::resolve(
            &ThemePalette::core_default(),
            &SurfaceStyle::core_opaque(),
        ));
        let motion = MotionPolicy::instant();
        let i18n = Arc::new(pawsh_core::I18nRegistry::new().snapshot());
        let term = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term,
            active_sessions_display: ActiveSessionsDisplay::default(),
            chrome_layout: crate::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(gpui_kit::px(900.0), gpui_kit::px(600.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };
        let sink = host_action_sink(|_, _, _| {});

        assert_eq!(
            reg.render_titlebar_slot(TitlebarSlot::Right, &view, &sink)
                .len(),
            2
        );
        let hidden = vec!["test.a.btn".to_string()];
        assert_eq!(
            reg.render_titlebar_slot_filtered(TitlebarSlot::Right, &view, &hidden, &sink)
                .len(),
            1
        );
        assert_eq!(
            reg.render_titlebar_slot_filtered(TitlebarSlot::Left, &view, &hidden, &sink)
                .len(),
            1
        );

        let win = cx.add_window(|_, _| gpui_kit::EmptyView);
        gpui_kit::AppContext::update_window(cx, win.into(), |_, window, cx| {
            let _ = reg.deactivate(&PluginId::from("test.b"), window, cx);
        })
        .unwrap();
        let remaining: Vec<&str> = reg
            .titlebar_buttons()
            .iter()
            .map(|b| b.id.as_str())
            .collect();
        assert_eq!(remaining, vec!["test.a.btn", "test.left.btn"]);
    }

    #[gpui_kit::test]
    fn render_docked_side_panels_routes_left_right_overrides_and_purges_disabled_plugins(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{IntoElement as _, div};
        use pawsh_plugin_api::PanelDockRegistry;

        enum TestDefaultDock {
            Auto,
            Explicit(Option<SidePanelDock>),
        }

        struct MockPanelPlugin {
            id: &'static str,
            caps: PluginCapabilities,
            priority: i32,
            emits_sidebar: bool,
            emits_right_drawer: bool,
            custom_default_dock: TestDefaultDock,
        }

        impl UiPlugin for MockPanelPlugin {
            fn id(&self) -> PluginId {
                PluginId::from(self.id)
            }

            fn capabilities(&self) -> PluginCapabilities {
                self.caps
            }

            fn priority(&self) -> i32 {
                self.priority
            }

            fn default_panel_dock(&self) -> Option<SidePanelDock> {
                match self.custom_default_dock {
                    TestDefaultDock::Explicit(opt) => opt,
                    TestDefaultDock::Auto => {
                        if self.caps.contains(PluginCapabilities::SIDEBAR_UI) {
                            Some(SidePanelDock::Left)
                        } else if self.caps.contains(PluginCapabilities::WORKSPACE_VIEW) {
                            Some(SidePanelDock::Right)
                        } else {
                            None
                        }
                    }
                }
            }

            fn render_sidebar(
                &mut self,
                _view: &WorkspaceRenderView<'_>,
                _window: &Window,
                _sink: &HostActionSink,
            ) -> Option<SidebarRenderOutput> {
                self.emits_sidebar.then(|| SidebarRenderOutput {
                    element: div().into_any_element(),
                    is_animating: false,
                })
            }

            fn render_right_drawer(
                &mut self,
                _view: &WorkspaceRenderView<'_>,
                _window: &Window,
                _sink: &HostActionSink,
            ) -> Option<SidebarRenderOutput> {
                self.emits_right_drawer.then(|| SidebarRenderOutput {
                    element: div().into_any_element(),
                    is_animating: false,
                })
            }
        }

        let mut reg = UiExtensionRegistry::new();
        reg.register(Box::new(MockPanelPlugin {
            id: "pawsh.ssh",
            caps: PluginCapabilities::SIDEBAR_UI,
            priority: 10,
            emits_sidebar: true,
            emits_right_drawer: false,
            custom_default_dock: TestDefaultDock::Auto,
        }));
        reg.register(Box::new(MockPanelPlugin {
            id: "pawsh.containers",
            caps: PluginCapabilities::SIDEBAR_UI,
            priority: 20,
            emits_sidebar: true,
            emits_right_drawer: false,
            custom_default_dock: TestDefaultDock::Auto,
        }));
        reg.register(Box::new(MockPanelPlugin {
            id: "pawsh.history",
            caps: PluginCapabilities::WORKSPACE_VIEW,
            priority: 30,
            emits_sidebar: false,
            emits_right_drawer: true,
            custom_default_dock: TestDefaultDock::Explicit(Some(SidePanelDock::Right)),
        }));
        reg.register(Box::new(MockPanelPlugin {
            id: "pawsh.sftp",
            caps: PluginCapabilities::WORKSPACE_VIEW,
            priority: 40,
            emits_sidebar: false,
            emits_right_drawer: true,
            custom_default_dock: TestDefaultDock::Auto,
        }));
        // Tab-only WORKSPACE_VIEW plugin (like pawsh.ssh_tunnels) must NOT appear in dockable list.
        reg.register(Box::new(MockPanelPlugin {
            id: "pawsh.ssh_tunnels",
            caps: PluginCapabilities::WORKSPACE_VIEW,
            priority: 50,
            emits_sidebar: false,
            emits_right_drawer: false,
            custom_default_dock: TestDefaultDock::Explicit(None),
        }));

        for id in [
            "pawsh.ssh",
            "pawsh.containers",
            "pawsh.history",
            "pawsh.sftp",
            "pawsh.ssh_tunnels",
        ] {
            activate_slot_for_test(&mut reg, id);
        }

        let dockables: Vec<(&str, SidePanelDock)> = reg
            .dockable_side_panels()
            .iter()
            .map(|d| (d.plugin_id.as_str(), d.default_dock))
            .collect();
        assert_eq!(
            dockables,
            vec![
                ("pawsh.ssh", SidePanelDock::Left),
                ("pawsh.containers", SidePanelDock::Left),
                ("pawsh.history", SidePanelDock::Right),
                ("pawsh.sftp", SidePanelDock::Right),
            ]
        );

        let theme = Arc::new(ResolvedTheme::resolve(
            &ThemePalette::core_default(),
            &SurfaceStyle::core_opaque(),
        ));
        let motion = MotionPolicy::instant();
        let i18n = Arc::new(pawsh_core::I18nRegistry::new().snapshot());
        let term = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let dock_reg = Arc::new(PanelDockRegistry::new());
        services.register_core(Arc::clone(&dock_reg));
        let sink = host_action_sink(|_, _, _| {});
        let win = cx.add_window(|_, _| gpui_kit::EmptyView);

        let build_view = || WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term,
            active_sessions_display: ActiveSessionsDisplay::default(),
            chrome_layout: crate::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        gpui_kit::AppContext::update_window(cx, win.into(), |_, window, cx| {
            // 1. Default positions: ssh + containers on Left, history + sftp on Right.
            let view = build_view();
            let (left, right) = reg.render_docked_side_panels_detailed(&view, window, &sink);
            assert_eq!(
                left.iter()
                    .map(|p| p.plugin_id.as_str())
                    .collect::<Vec<_>>(),
                vec!["pawsh.ssh", "pawsh.containers"]
            );
            assert_eq!(
                right
                    .iter()
                    .map(|p| p.plugin_id.as_str())
                    .collect::<Vec<_>>(),
                vec!["pawsh.history", "pawsh.sftp"]
            );

            // 2. Override ssh -> Right and history -> Left.
            dock_reg.set("pawsh.ssh", SidePanelDock::Right);
            dock_reg.set("pawsh.history", SidePanelDock::Left);
            let (left2, right2) = reg.render_docked_side_panels_detailed(&view, window, &sink);
            assert_eq!(
                left2
                    .iter()
                    .map(|p| p.plugin_id.as_str())
                    .collect::<Vec<_>>(),
                vec!["pawsh.containers", "pawsh.history"]
            );
            assert_eq!(
                right2
                    .iter()
                    .map(|p| p.plugin_id.as_str())
                    .collect::<Vec<_>>(),
                vec!["pawsh.ssh", "pawsh.sftp"]
            );

            // Convenience wrapper returns matching counts.
            let (left_out, right_out) = reg.render_docked_side_panels(&view, window, &sink);
            assert_eq!(left_out.len(), 2);
            assert_eq!(right_out.len(), 2);

            // 3. Hot-disable `pawsh.history` and `pawsh.ssh` -> immediately vanish from BOTH sides!
            let _ = reg.deactivate(&PluginId::from("pawsh.history"), window, cx);
            let _ = reg.deactivate(&PluginId::from("pawsh.ssh"), window, cx);
            let (left3, right3) = reg.render_docked_side_panels_detailed(&view, window, &sink);
            assert_eq!(
                left3
                    .iter()
                    .map(|p| p.plugin_id.as_str())
                    .collect::<Vec<_>>(),
                vec!["pawsh.containers"]
            );
            assert_eq!(
                right3
                    .iter()
                    .map(|p| p.plugin_id.as_str())
                    .collect::<Vec<_>>(),
                vec!["pawsh.sftp"]
            );
            assert_eq!(
                reg.dockable_side_panels()
                    .iter()
                    .map(|d| d.plugin_id.as_str())
                    .collect::<Vec<_>>(),
                vec!["pawsh.containers", "pawsh.sftp"]
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn registry_forwards_settings_sub_menus_overview_header_and_focus_clear(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{IntoElement as _, div};
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        struct SubMenuSettingsPlugin {
            id: &'static str,
            tab_id: &'static str,
            has_sub_menus: bool,
            focus_cleared: Arc<AtomicUsize>,
            rendered_sub: Arc<AtomicBool>,
            rendered_flat: Arc<AtomicBool>,
            rendered_header: Arc<AtomicBool>,
        }

        impl UiPlugin for SubMenuSettingsPlugin {
            fn id(&self) -> PluginId {
                PluginId::from(self.id)
            }

            fn capabilities(&self) -> PluginCapabilities {
                PluginCapabilities::SETTINGS_UI
            }

            fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
                vec![SettingsTabDescriptor {
                    id: self.tab_id.to_string(),
                    owner: self.id(),
                    label: self.tab_id.to_string(),
                    icon_path: None,
                    priority: 50,
                }]
            }

            fn settings_tab_description(
                &self,
                tab_id: &str,
                _view: &WorkspaceRenderView<'_>,
            ) -> Option<String> {
                (tab_id == self.tab_id && self.has_sub_menus)
                    .then(|| "Plugin tab subtitle".to_string())
            }

            fn settings_sub_sections(
                &self,
                tab_id: &str,
                _view: &WorkspaceRenderView<'_>,
            ) -> Vec<SettingsSubSectionDescriptor> {
                if tab_id == self.tab_id && self.has_sub_menus {
                    vec![
                        SettingsSubSectionDescriptor::new("provider", "Provider", "Endpoint & key")
                            .with_icon_path("icons/key.svg")
                            .with_badge("Stored", SettingsBadgeTone::Success)
                            .with_keywords(["openai", "api"]),
                    ]
                } else {
                    Vec::new()
                }
            }

            fn render_settings_overview_header(
                &self,
                tab_id: &str,
                _view: &WorkspaceRenderView<'_>,
                _sink: &HostActionSink,
            ) -> Option<AnyElement> {
                if tab_id == self.tab_id && self.has_sub_menus {
                    self.rendered_header.store(true, Ordering::Relaxed);
                    Some(div().into_any_element())
                } else {
                    None
                }
            }

            fn render_settings_sub_section(
                &self,
                tab_id: &str,
                sub_section_id: &str,
                view: &WorkspaceRenderView<'_>,
                sink: &HostActionSink,
            ) -> Option<AnyElement> {
                if !self.has_sub_menus {
                    return self.render_settings_tab(tab_id, view, sink);
                }
                if tab_id == self.tab_id && sub_section_id == "provider" {
                    self.rendered_sub.store(true, Ordering::Relaxed);
                    Some(div().into_any_element())
                } else {
                    None
                }
            }

            fn render_settings_tab(
                &self,
                tab_id: &str,
                _view: &WorkspaceRenderView<'_>,
                _sink: &HostActionSink,
            ) -> Option<AnyElement> {
                if tab_id == self.tab_id {
                    self.rendered_flat.store(true, Ordering::Relaxed);
                    Some(div().into_any_element())
                } else {
                    None
                }
            }

            fn clear_settings_input_focus(&mut self) {
                self.focus_cleared.fetch_add(1, Ordering::Relaxed);
            }
        }

        // Verify semantic badge tone mapping.
        assert_eq!(
            settings_badge_tone_to_tone(SettingsBadgeTone::Neutral),
            pawsh_components::Tone::Neutral
        );
        assert_eq!(
            settings_badge_tone_to_tone(SettingsBadgeTone::Accent),
            pawsh_components::Tone::Accent
        );
        assert_eq!(
            settings_badge_tone_to_tone(SettingsBadgeTone::Success),
            pawsh_components::Tone::Success
        );
        assert_eq!(
            settings_badge_tone_to_tone(SettingsBadgeTone::Warning),
            pawsh_components::Tone::Warning
        );
        assert_eq!(
            settings_badge_tone_to_tone(SettingsBadgeTone::Danger),
            pawsh_components::Tone::Danger
        );

        let sub_cleared = Arc::new(AtomicUsize::new(0));
        let sub_rendered = Arc::new(AtomicBool::new(false));
        let sub_flat = Arc::new(AtomicBool::new(false));
        let sub_header = Arc::new(AtomicBool::new(false));

        let flat_cleared = Arc::new(AtomicUsize::new(0));
        let flat_rendered = Arc::new(AtomicBool::new(false));
        let flat_sub_flag = Arc::new(AtomicBool::new(false));
        let flat_header = Arc::new(AtomicBool::new(false));

        let mut reg = UiExtensionRegistry::new();
        reg.register(Box::new(SubMenuSettingsPlugin {
            id: "test.submenu_settings",
            tab_id: "ai_sample",
            has_sub_menus: true,
            focus_cleared: Arc::clone(&sub_cleared),
            rendered_sub: Arc::clone(&sub_rendered),
            rendered_flat: Arc::clone(&sub_flat),
            rendered_header: Arc::clone(&sub_header),
        }));
        reg.register(Box::new(SubMenuSettingsPlugin {
            id: "test.flat_settings",
            tab_id: "flat_sample",
            has_sub_menus: false,
            focus_cleared: Arc::clone(&flat_cleared),
            rendered_sub: Arc::clone(&flat_sub_flag),
            rendered_flat: Arc::clone(&flat_rendered),
            rendered_header: Arc::clone(&flat_header),
        }));

        let theme = ResolvedTheme::core_default();
        let motion = MotionPolicy::instant();
        let i18n = Arc::new(pawsh_core::I18nRegistry::new().snapshot());
        let term = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let sink = host_action_sink(|_, _, _| {});
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term,
            active_sessions_display: ActiveSessionsDisplay::default(),
            chrome_layout: crate::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some("ai_sample"),
            active_settings_sub_section: Some("provider"),
            settings_highlight_anchor: Some("mcp_server"),
            mcp_server_enabled: true,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        // Inactive plugins are never dispatched.
        assert!(reg.settings_tab_description("ai_sample", &view).is_none());
        assert_eq!(reg.settings_sub_sections("ai_sample", &view), Vec::new());
        assert!(
            reg.render_settings_overview_header("ai_sample", &view, &sink)
                .is_none()
        );
        assert!(
            reg.render_settings_sub_section("ai_sample", "provider", &view, &sink)
                .is_none()
        );
        reg.clear_all_settings_input_focus();
        assert_eq!(sub_cleared.load(Ordering::Relaxed), 0);

        activate_slot_for_test(&mut reg, "test.submenu_settings");
        activate_slot_for_test(&mut reg, "test.flat_settings");

        // Sub-menu plugin forwards description, sub-sections, overview header, and drilled sub-section.
        assert_eq!(
            reg.settings_tab_description("ai_sample", &view).as_deref(),
            Some("Plugin tab subtitle")
        );
        let subs = reg.settings_sub_sections("ai_sample", &view);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].id, "provider");
        assert_eq!(subs[0].badge_tone, SettingsBadgeTone::Success);
        assert!(
            reg.render_settings_overview_header("ai_sample", &view, &sink)
                .is_some()
        );
        assert!(sub_header.load(Ordering::Relaxed));
        assert!(
            reg.render_settings_sub_section("ai_sample", "provider", &view, &sink)
                .is_some()
        );
        assert!(sub_rendered.load(Ordering::Relaxed));
        assert!(!sub_flat.load(Ordering::Relaxed));

        // Flat plugin falls back to render_settings_tab via default render_settings_sub_section.
        assert!(reg.settings_tab_description("flat_sample", &view).is_none());
        assert_eq!(reg.settings_sub_sections("flat_sample", &view), Vec::new());
        assert!(
            reg.render_settings_overview_header("flat_sample", &view, &sink)
                .is_none()
        );
        assert!(
            reg.render_settings_sub_section("flat_sample", "any", &view, &sink)
                .is_some()
        );
        assert!(flat_rendered.load(Ordering::Relaxed));

        // Focus clearing notifies every active settings plugin once.
        reg.clear_all_settings_input_focus();
        assert_eq!(sub_cleared.load(Ordering::Relaxed), 1);
        assert_eq!(flat_cleared.load(Ordering::Relaxed), 1);

        let _ = cx;
    }
}
