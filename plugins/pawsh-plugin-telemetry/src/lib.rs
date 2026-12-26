//! System Info Telemetry Plugin (`pawsh.telemetry`) for Pawsh.
//!
//! Displays live CPU utilization, memory capacity, network RX/TX throughput, CPU model/cores,
//! load average, and uptime for **both local terminals (`sysinfo`) and connected SSH sessions
//! (`RemoteCommandRunner` via `ServiceRegistry`, zero compile-time coupling to `pawsh-ssh`)**.
//!
//! All probing executes asynchronously off the GPUI UI thread; deactivating the plugin cleanly
//! stops background sampling with zero residual CPU or memory overhead.

pub mod bar;
pub mod collector;
pub mod i18n;
pub mod parser;
pub mod settings_tab;
pub mod types;

pub use collector::{
    ActiveSessionTarget, LocalCollector, RemoteSessionTracker, TelemetrySharedState,
    UNFOCUSED_POLL_INTERVAL,
};
pub use i18n::{
    TELEMETRY_BUNDLE_EN, TELEMETRY_BUNDLE_ZH_CN, TELEMETRY_BUNDLES, TelemetryCmdKey, TelemetryKey,
};
pub use parser::{
    CpuJiffies, DeltaBaseline, NetTotals, REMOTE_LINUX_FAST_PROBE, REMOTE_PROBE_COMMAND, RateDelta,
    RawRemoteSample, compute_rate_delta, parse_bsd_snapshot, parse_linux_proc_snapshot,
    parse_remote_probe,
};
pub use types::{
    CPU_PCT_HYSTERESIS, NET_RATE_HYSTERESIS_BYTES, TelemetryConfig, TelemetryPosition,
    TelemetrySnapshot, TelemetrySource, TelemetryStatus, TelemetryStyle, compact_cpu_model,
    format_bytes, format_bytes_into, format_mem_pair, format_mem_pair_into, format_rate,
    format_rate_compact, format_rate_into, format_uptime, format_uptime_into,
    net_rate_changed_significantly,
};

use gpui_kit::{
    AnyElement, App, AppContext, AsyncWindowContext, Entity, EntityId, IntoElement, Task, Window,
};
use parking_lot::Mutex;
use pawsh_core::{ConnectionState, Locale, PluginId, SessionId};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult, SettingsSearchItem, SettingsTabDescriptor, StatusAlign, TerminalBarDock,
};
use pawsh_ui::{HostActionSink, IconName, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Canonical plugin identifier for Pawsh's System Info Telemetry plugin.
pub const PLUGIN_ID: &str = "pawsh.telemetry";

/// Settings drawer tab slug contributed by `pawsh.telemetry`.
pub const TAB_TELEMETRY: &str = "telemetry";

pub const CMD_TOGGLE_TELEMETRY: &str = "telemetry.toggle";
pub const CMD_CYCLE_STYLE: &str = "telemetry.cycle_style";
pub const CMD_CYCLE_POSITION: &str = "telemetry.cycle_position";
pub const CMD_OPEN_SETTINGS: &str = "telemetry.open_settings";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::TERMINAL_BAR_UI
    .union(PluginCapabilities::STATUS_BAR_UI)
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::SERVICES);

const SUBSCRIBED_HOOKS: HookFlags = HookFlags::ON_SESSION_OPENED
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_STATE_CHANGED)
    .union(HookFlags::ON_ACTIVE_PANE_CHANGED)
    .union(HookFlags::ON_ACTIVE_TAB_CHANGED)
    .union(HookFlags::ON_LOCALE_CHANGED);

/// Plugin-private UI mutation messages dispatched through `HostAction::PluginMessage`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TelemetryUiMsg {
    SetEnabled(bool),
    SetPosition(TelemetryPosition),
    SetStyle(TelemetryStyle),
    CycleStyle,
    CyclePosition,
    SetRefreshSecs(u64),
    SetShowCpu(bool),
    SetShowMem(bool),
    SetShowNet(bool),
    SetShowCpuModel(bool),
    SetShowLoadUptime(bool),
    SetRemoteEnabled(bool),
}

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.telemetry` sharing thread-safe collector state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(TelemetrySharedState::new());
    (
        Box::new(TelemetryPlugin::with_shared(Arc::clone(&shared))),
        Box::new(TelemetryUiPlugin::with_shared(shared)),
    )
}

/// Zero-UI lifecycle plugin owning manifest, commands, i18n bundles, hooks, and background collector.
pub struct TelemetryPlugin {
    shared: Arc<TelemetrySharedState>,
}

impl Default for TelemetryPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetryPlugin {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(TelemetrySharedState::new()),
        }
    }

    pub fn with_shared(shared: Arc<TelemetrySharedState>) -> Self {
        Self { shared }
    }

    pub fn shared(&self) -> &Arc<TelemetrySharedState> {
        &self.shared
    }
}

impl PawshPlugin for TelemetryPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "System Info Telemetry",
            version: env!("CARGO_PKG_VERSION"),
            description: "Real-time CPU, memory, network RX/TX, CPU model, load & uptime bar for local and SSH sessions",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: CAPABILITIES,
            optional_dependencies: &["pawsh.ssh", "pawsh.status_bar"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(TELEMETRY_BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = TelemetryConfig::from_toml(ctx.raw_config());
        self.shared.set_config(&cfg);
        self.shared.sync_services(ctx.services());

        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_TELEMETRY,
                PLUGIN_ID,
                TelemetryKey::CmdToggle.resolve(Locale::En),
            )
            .with_description(TelemetryKey::CmdToggleDesc.resolve(Locale::En))
            .with_category("View")
            .with_icon(IconName::Activity.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_CYCLE_STYLE,
                PLUGIN_ID,
                TelemetryKey::CmdCycleStyle.resolve(Locale::En),
            )
            .with_description(TelemetryKey::CmdCycleStyleDesc.resolve(Locale::En))
            .with_category("View")
            .with_icon(IconName::Sliders.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_CYCLE_POSITION,
                PLUGIN_ID,
                TelemetryKey::CmdCyclePosition.resolve(Locale::En),
            )
            .with_description(TelemetryKey::CmdCyclePositionDesc.resolve(Locale::En))
            .with_category("View")
            .with_icon(IconName::PanelTop.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_SETTINGS,
                PLUGIN_ID,
                TelemetryKey::CmdOpenSettings.resolve(Locale::En),
            )
            .with_description(TelemetryKey::CmdOpenSettingsDesc.resolve(Locale::En))
            .with_category("Settings")
            .with_icon(IconName::Settings.asset_path()),
        )?;

        ctx.subscribe_hooks(SUBSCRIBED_HOOKS)?;

        self.shared.start();
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.stop();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        self.shared
            .set_config(&TelemetryConfig::from_toml(Some(config)));
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionClosed { session_id } => {
                self.shared.remove_session(*session_id);
            }
            HostEvent::SessionStateChanged {
                session_id,
                state: ConnectionState::Connected,
            } => {
                self.shared.notify_session_connected(*session_id);
            }
            _ => {}
        }
        Vec::new()
    }

    fn shutdown(&mut self) -> PluginResult<()> {
        self.shared.stop();
        Ok(())
    }
}

/// GPUI 0.3 UI companion plugin rendering telemetry in Top Bar, Bottom Bar, Status Bar, and
/// Preferences drawer via isolated leaf entities (zero full-workbench refreshes on sample ticks).
pub struct TelemetryUiPlugin {
    shared: Arc<TelemetrySharedState>,
    ui_refresh_task: Option<Task<()>>,
    bar_presence: Arc<Mutex<bar::TelemetryBarPresence>>,
    top_bar_ctx: Rc<RefCell<Option<bar::TelemetryLeafCtx>>>,
    bottom_bar_ctx: Rc<RefCell<Option<bar::TelemetryLeafCtx>>>,
    status_ctx: Rc<RefCell<Option<bar::TelemetryLeafCtx>>>,
    settings_ctx: Rc<RefCell<Option<bar::TelemetryLeafCtx>>>,
    top_bar_entity: Option<Entity<bar::TelemetryBarLeafView>>,
    bottom_bar_entity: Option<Entity<bar::TelemetryBarLeafView>>,
    status_entity: Option<Entity<bar::TelemetryStatusLeafView>>,
    settings_live_entity: Option<Entity<settings_tab::TelemetrySettingsLiveLeafView>>,
    settings_tab_visible: Arc<AtomicBool>,
    services_dirty: AtomicBool,
    target_dirty: AtomicBool,
}

impl Default for TelemetryUiPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetryUiPlugin {
    pub fn new() -> Self {
        Self::with_shared(Arc::new(TelemetrySharedState::new()))
    }

    pub fn with_shared(shared: Arc<TelemetrySharedState>) -> Self {
        Self {
            shared,
            ui_refresh_task: None,
            bar_presence: Arc::new(Mutex::new(bar::TelemetryBarPresence::new())),
            top_bar_ctx: Rc::new(RefCell::new(None)),
            bottom_bar_ctx: Rc::new(RefCell::new(None)),
            status_ctx: Rc::new(RefCell::new(None)),
            settings_ctx: Rc::new(RefCell::new(None)),
            top_bar_entity: None,
            bottom_bar_entity: None,
            status_entity: None,
            settings_live_entity: None,
            settings_tab_visible: Arc::new(AtomicBool::new(false)),
            services_dirty: AtomicBool::new(true),
            target_dirty: AtomicBool::new(true),
        }
    }

    pub fn shared(&self) -> &Arc<TelemetrySharedState> {
        &self.shared
    }

    /// Pure config mutation + persistence helper (callable directly in headless unit tests).
    pub fn apply_message(&self, msg: &TelemetryUiMsg) -> Vec<HostAction> {
        let next = self.shared.update_config(|cfg| match *msg {
            TelemetryUiMsg::SetEnabled(v) => cfg.enabled = v,
            TelemetryUiMsg::SetPosition(p) => cfg.position = p,
            TelemetryUiMsg::SetStyle(s) => cfg.style = s,
            TelemetryUiMsg::CycleStyle => cfg.style = cfg.style.next(),
            TelemetryUiMsg::CyclePosition => cfg.position = cfg.position.next(),
            TelemetryUiMsg::SetRefreshSecs(secs) => cfg.refresh_interval_secs = secs,
            TelemetryUiMsg::SetShowCpu(v) => cfg.show_cpu = v,
            TelemetryUiMsg::SetShowMem(v) => cfg.show_mem = v,
            TelemetryUiMsg::SetShowNet(v) => cfg.show_net = v,
            TelemetryUiMsg::SetShowCpuModel(v) => cfg.show_cpu_model = v,
            TelemetryUiMsg::SetShowLoadUptime(v) => cfg.show_load_uptime = v,
            TelemetryUiMsg::SetRemoteEnabled(v) => cfg.remote_enabled = v,
        });
        save_and_notify_actions(&next)
    }

    /// Pure command dispatcher (callable directly in headless unit tests).
    pub fn dispatch_command(&self, command_id: &CommandId) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_TOGGLE_TELEMETRY => {
                let next_enabled = !self.shared.config().enabled;
                self.apply_message(&TelemetryUiMsg::SetEnabled(next_enabled))
            }
            CMD_CYCLE_STYLE => self.apply_message(&TelemetryUiMsg::CycleStyle),
            CMD_CYCLE_POSITION => self.apply_message(&TelemetryUiMsg::CyclePosition),
            CMD_OPEN_SETTINGS => vec![HostAction::OpenSettingsTab(TAB_TELEMETRY.to_string())],
            _ => Vec::new(),
        }
    }

    /// Synchronizes services, active session target, window focus, and settings visibility with
    /// minimal lock-free checks so steady-state render hooks incur zero write contention.
    #[inline]
    fn sync_from_view_if_dirty(&self, view: &WorkspaceRenderView<'_>) {
        self.shared.set_window_focused(view.window_focused);
        self.settings_tab_visible.store(
            view.settings_open && view.active_settings_tab == Some(TAB_TELEMETRY),
            Ordering::Release,
        );
        if self.services_dirty.swap(false, Ordering::AcqRel) {
            self.shared.sync_services(view.services);
        }
        if self.target_dirty.swap(false, Ordering::AcqRel) {
            let active_target = view.active_session.map(|sess| ActiveSessionTarget {
                session_id: sess.id,
                is_local: sess.target.is_local(),
                host_label: sess.target.display_label(),
                connected: matches!(sess.connection_state, ConnectionState::Connected),
            });
            self.shared.set_active_target(active_target);
        }
    }
}

/// Spawns a leaf-entity-scoped notify watcher so quantized telemetry sample updates ONLY repaint
/// the active telemetry leaf view (`cx.notify(leaf_entity_id)`) without calling `window.refresh()`
/// or re-rendering `PawshWorkbench`, tabs, terminal panes, minimap, or overlays.
#[allow(
    clippy::too_many_arguments,
    reason = "watcher threads shared collector state, leaf entity IDs, visibility flag, and GPUI window/cx"
)]
fn spawn_leaf_notify_task(
    shared: Arc<TelemetrySharedState>,
    top_bar_id: EntityId,
    bottom_bar_id: EntityId,
    status_id: EntityId,
    settings_live_id: EntityId,
    settings_visible: Arc<AtomicBool>,
    window: &mut Window,
    cx: &mut App,
) -> Task<()> {
    if cx.is_test() {
        return Task::ready(());
    }
    let notify = shared.ui_notify();
    window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
        if !shared.is_running() {
            return;
        }
        let mut last_rev = shared.sample_revision();
        loop {
            let mut notified = std::pin::pin!(notify.notified());
            notified.as_mut().enable();
            if !shared.is_running() {
                break;
            }
            let rev = shared.sample_revision();
            if rev == last_rev {
                notified.await;
                if !shared.is_running() {
                    break;
                }
                let next_rev = shared.sample_revision();
                if next_rev == last_rev {
                    continue;
                }
                last_rev = next_rev;
            } else {
                last_rev = rev;
            }

            let pos = shared.config().position;
            let notify_settings = settings_visible.load(Ordering::Acquire);
            if cx
                .update(|_window, cx| {
                    match pos {
                        TelemetryPosition::TopBar => cx.notify(top_bar_id),
                        TelemetryPosition::BottomBar => cx.notify(bottom_bar_id),
                        TelemetryPosition::StatusBar => cx.notify(status_id),
                    }
                    if notify_settings {
                        cx.notify(settings_live_id);
                    }
                })
                .is_err()
            {
                break;
            }
        }
    })
}

fn save_and_notify_actions(cfg: &TelemetryConfig) -> Vec<HostAction> {
    vec![
        HostAction::SavePluginConfig {
            plugin_id: PluginId::from(PLUGIN_ID),
            config: cfg.to_toml(),
        },
        HostAction::NotifyPluginUi,
    ]
}

impl UiPlugin for TelemetryUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        40
    }

    fn subscribed_events(&self) -> HookFlags {
        SUBSCRIBED_HOOKS
    }

    fn wants_input(&self, _view: &WorkspaceRenderView<'_>) -> bool {
        false
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.services_dirty.store(true, Ordering::Release);
        self.target_dirty.store(true, Ordering::Release);
        self.shared.set_window_visible(true);
        self.shared.set_config(&TelemetryConfig::from_toml(config));
        self.shared.start();

        let top_bar_entity = cx.new(|cx| {
            bar::TelemetryBarLeafView::new(
                TerminalBarDock::Top,
                Arc::clone(&self.shared),
                Arc::clone(&self.bar_presence),
                Rc::clone(&self.top_bar_ctx),
                Some(window),
                cx,
            )
        });
        let bottom_bar_entity = cx.new(|cx| {
            bar::TelemetryBarLeafView::new(
                TerminalBarDock::Bottom,
                Arc::clone(&self.shared),
                Arc::clone(&self.bar_presence),
                Rc::clone(&self.bottom_bar_ctx),
                None,
                cx,
            )
        });
        let status_entity = cx.new(|_| {
            bar::TelemetryStatusLeafView::new(Arc::clone(&self.shared), Rc::clone(&self.status_ctx))
        });
        let settings_live_entity = cx.new(|_| {
            settings_tab::TelemetrySettingsLiveLeafView::new(
                Arc::clone(&self.shared),
                Rc::clone(&self.settings_ctx),
            )
        });

        // Event-driven leaf-entity repaint trigger: sleeps with zero timers until a quantized
        // display change or config update notifies `ui_notify`, then notifies ONLY the active
        // telemetry leaf view instead of `window.refresh()`.
        self.ui_refresh_task = Some(spawn_leaf_notify_task(
            Arc::clone(&self.shared),
            top_bar_entity.entity_id(),
            bottom_bar_entity.entity_id(),
            status_entity.entity_id(),
            settings_live_entity.entity_id(),
            Arc::clone(&self.settings_tab_visible),
            window,
            cx,
        ));

        self.top_bar_entity = Some(top_bar_entity);
        self.bottom_bar_entity = Some(bottom_bar_entity);
        self.status_entity = Some(status_entity);
        self.settings_live_entity = Some(settings_live_entity);

        vec![HostAction::NotifyPluginUi]
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.ui_refresh_task = None;
        self.top_bar_entity = None;
        self.bottom_bar_entity = None;
        self.status_entity = None;
        self.settings_live_entity = None;
        *self.top_bar_ctx.borrow_mut() = None;
        *self.bottom_bar_ctx.borrow_mut() = None;
        *self.status_ctx.borrow_mut() = None;
        *self.settings_ctx.borrow_mut() = None;
        self.settings_tab_visible.store(false, Ordering::Release);
        self.bar_presence.lock().reset();
        self.shared.stop();
        vec![HostAction::NotifyPluginUi]
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if let Ok(typed) = msg.downcast::<TelemetryUiMsg>() {
            return self.apply_message(&typed);
        }
        Vec::new()
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match event {
            HostEvent::PluginEnabled(_) | HostEvent::PluginDisabled(_) => {
                self.services_dirty.store(true, Ordering::Release);
            }
            HostEvent::SessionOpened { .. }
            | HostEvent::ActivePaneChanged(_)
            | HostEvent::ActiveTabChanged(_) => {
                self.target_dirty.store(true, Ordering::Release);
            }
            HostEvent::SessionClosed { session_id } => {
                self.shared.remove_session(*session_id);
                self.target_dirty.store(true, Ordering::Release);
            }
            HostEvent::SessionStateChanged { session_id, state } => {
                if matches!(state, ConnectionState::Connected) {
                    self.shared.notify_session_connected(*session_id);
                }
                self.target_dirty.store(true, Ordering::Release);
            }
            HostEvent::LocaleChanged(_) => {
                return vec![HostAction::NotifyPluginUi];
            }
            _ => {}
        }
        Vec::new()
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        _view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        self.dispatch_command(command_id)
    }

    fn render_terminal_bar(
        &self,
        dock: TerminalBarDock,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        self.sync_from_view_if_dirty(view);
        let cfg = self.shared.config();
        let should_show = cfg.enabled && cfg.position.as_dock() == Some(dock);
        if !should_show && !self.bar_presence.lock().is_dock_visible(dock) {
            return Vec::new();
        }
        let (ctx_slot, entity) = match dock {
            TerminalBarDock::Top => (&self.top_bar_ctx, self.top_bar_entity.as_ref()),
            TerminalBarDock::Bottom => (&self.bottom_bar_ctx, self.bottom_bar_entity.as_ref()),
        };
        if let Some(leaf) = entity {
            let next_ctx = bar::TelemetryLeafCtx::from_view(view, sink, should_show);
            let next_key = next_ctx.render_key();
            let same_context = ctx_slot
                .borrow()
                .as_ref()
                .is_some_and(|prev| prev.render_key() == next_key);
            *ctx_slot.borrow_mut() = Some(next_ctx);
            let el = if same_context {
                // Steady-state workbench repaints (typing, hover, scroll) reuse the bar's GPU
                // scene verbatim via GPUI's `.cached(...)` boundary; telemetry sample changes still
                // bust this view directly via `cx.notify(leaf_entity_id)`.
                leaf.clone()
                    .cached(bar::telemetry_bar_cached_style(view.density()))
                    .into_any_element()
            } else {
                // Theme / locale / density / motion / visibility changed: render uncached once so
                // the updated styling takes effect on the same frame with zero lag.
                leaf.clone().into_any_element()
            };
            return vec![el];
        }
        let snapshot = self.shared.current_snapshot();
        bar::render_telemetry_bar_with_presence(
            dock,
            should_show,
            &self.bar_presence,
            &cfg,
            &snapshot,
            view,
            sink,
        )
        .into_iter()
        .collect()
    }

    fn render_status_segments(
        &self,
        align: StatusAlign,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if align != StatusAlign::Right {
            return Vec::new();
        }
        self.sync_from_view_if_dirty(view);
        let cfg = self.shared.config();
        if !cfg.enabled || cfg.position != TelemetryPosition::StatusBar {
            return Vec::new();
        }
        if let Some(leaf) = self.status_entity.as_ref() {
            *self.status_ctx.borrow_mut() =
                Some(bar::TelemetryLeafCtx::from_view(view, sink, true));
            return vec![leaf.clone().into_any_element()];
        }
        let snapshot = self.shared.current_snapshot();
        bar::render_status_bar_segments(&cfg, &snapshot, view, sink)
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_TELEMETRY.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: TelemetryKey::TabTitle.key().to_string(),
            icon_path: Some(IconName::Activity.asset_path().to_string()),
            priority: 45,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        vec![
            SettingsSearchItem::new(TAB_TELEMETRY, TelemetryKey::ToggleEnabledTitle.key())
                .with_section(TelemetryKey::SectionDisplay.key())
                .with_keywords([
                    TelemetryKey::FieldPosition.key(),
                    TelemetryKey::FieldStyle.key(),
                    TelemetryKey::StyleCompact.key(),
                    TelemetryKey::StyleBars.key(),
                    TelemetryKey::StyleDetailed.key(),
                    TelemetryKey::StyleMinimal.key(),
                    "telemetry",
                    "status monitor",
                ]),
            SettingsSearchItem::new(TAB_TELEMETRY, TelemetryKey::SectionMetrics.key())
                .with_keywords([
                    TelemetryKey::ToggleCpuTitle.key(),
                    TelemetryKey::ToggleMemTitle.key(),
                    TelemetryKey::ToggleNetTitle.key(),
                    TelemetryKey::ToggleCpuModelTitle.key(),
                    TelemetryKey::ToggleLoadUptimeTitle.key(),
                    "cpu",
                    "memory",
                    "ram",
                    "network",
                    "uptime",
                ]),
            SettingsSearchItem::new(TAB_TELEMETRY, TelemetryKey::FieldInterval.key())
                .with_section(TelemetryKey::SectionSampling.key())
                .with_keywords([
                    TelemetryKey::ToggleRemoteTitle.key(),
                    TelemetryKey::ToggleRemoteDesc.key(),
                ]),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_TELEMETRY {
            return None;
        }
        self.sync_from_view_if_dirty(view);
        self.settings_tab_visible.store(true, Ordering::Release);
        let cfg = self.shared.config();
        let snapshot = self.shared.current_snapshot();
        let live_slot = self.settings_live_entity.as_ref().map(|leaf| {
            *self.settings_ctx.borrow_mut() =
                Some(bar::TelemetryLeafCtx::from_view(view, sink, true));
            leaf.clone().into_any_element()
        });
        Some(settings_tab::render_settings_tab_with_live_slot(
            &cfg, &snapshot, view, sink, live_slot,
        ))
    }
}

/// Ensures closed sessions clean up cleanly even when invoked directly.
pub fn cleanup_session(shared: &TelemetrySharedState, session_id: SessionId) {
    shared.remove_session(session_id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;
    use pawsh_plugin_api::PluginHost;
    use std::path::PathBuf;

    #[test]
    fn plugin_host_lifecycle_registers_i18n_commands_hooks_and_stops_on_deactivate() {
        let shared = Arc::new(TelemetrySharedState::new());
        let domain = TelemetryPlugin::with_shared(Arc::clone(&shared));
        let ui = TelemetryUiPlugin::with_shared(Arc::clone(&shared));

        let mut host = PluginHost::new();
        let id = host.register(Box::new(domain)).expect("register telemetry");
        assert_eq!(ui.id(), id);

        // Translations registered on init
        assert_eq!(host.i18n().t("telemetry.tab.title"), "Telemetry");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("telemetry.tab.title"), "系统监控");

        // Activate starts collector & registers all 4 commands
        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.is_active(&id));
        assert!(shared.is_running());
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_TELEMETRY))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_CYCLE_STYLE))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_CYCLE_POSITION))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_SETTINGS))
                .is_some()
        );
        assert!(host.hook_mask().is_active(HookFlags::ON_SESSION_CLOSED));

        // UI command dispatch cycles style & position and emits SavePluginConfig
        let actions = ui.dispatch_command(&CommandId::from(CMD_CYCLE_STYLE));
        assert_eq!(shared.config().style, TelemetryStyle::Detailed);
        assert!(matches!(actions[0], HostAction::SavePluginConfig { .. }));

        let actions2 = ui.dispatch_command(&CommandId::from(CMD_CYCLE_POSITION));
        assert_eq!(shared.config().position, TelemetryPosition::BottomBar);
        assert!(matches!(actions2[0], HostAction::SavePluginConfig { .. }));

        let actions3 = ui.dispatch_command(&CommandId::from(CMD_TOGGLE_TELEMETRY));
        assert!(!shared.config().enabled);
        assert!(matches!(actions3[0], HostAction::SavePluginConfig { .. }));

        // Deactivate purges commands, hooks, i18n, and stops collector cleanly
        host.deactivate_plugin(&id).expect("deactivate telemetry");
        assert!(!host.is_active(&id));
        assert!(!shared.is_running());
        assert_eq!(host.commands().all(), []);
        assert!(host.hook_mask().is_empty());
        assert_eq!(host.i18n().t("telemetry.tab.title"), "telemetry.tab.title");
    }

    #[test]
    fn create_plugin_returns_linked_domain_and_ui_pair() {
        let (domain, ui) = create_plugin();
        assert_eq!(domain.manifest().id, PluginId::from(PLUGIN_ID));
        assert_eq!(ui.id(), PluginId::from(PLUGIN_ID));
        assert_eq!(domain.manifest().capabilities, ui.capabilities());
        assert!(!ui.provides_bottom_bar_shell());
    }
}
