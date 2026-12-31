//! Optional, toggleable built-in **History Side-Panel** plugin (`pawsh.history`) for Pawsh.
//!
//! Features:
//! - Unified local & remote session command history consuming Layer-0 `HistoryService` from
//!   `ServiceRegistry` (shared source of truth with Ctrl+R, ghost text, OSC 133, and Cloud Sync).
//! - Dockable on **Left** OR **Right** side of the workspace live with one click, persisted in
//!   `config.toml`.
//! - Live scope filtering (**All**, **Local**, **Remote**, **This Host**, **This CWD**, **Failed**),
//!   date range filtering (**All**, **Today**, **7d**, **30d**), and instant multi-token fuzzy search.
//! - On-demand read-only bounded remote SSH shell history import (`~/.zsh_history`,
//!   `~/.bash_history`, `fish_history`, `$HISTFILE`) off the UI thread with strict 10s timeout,
//!   2 MiB cap, mandatory P1.5 secret redaction, and idempotent merging into `HistoryService`.
//! - Safe **Insert** (`Enter`, no auto-execute), env-isolation-guarded **Run** (`Alt+Enter`,
//!   `HostAction::ExecuteGuardedCommand`), **Copy**, and **Delete**.

pub mod i18n;
pub mod panel;
pub mod remote_fetch;
pub mod settings_tab;
pub mod state;

#[cfg(test)]
mod tests;

pub use i18n::{HISTORY_PANEL_BUNDLES, HistoryPanelCmdKey, HistoryPanelKey};
pub use remote_fetch::{
    MAX_REMOTE_FETCH_BYTES, REMOTE_FETCH_TIMEOUT, RemoteFetchError, RemoteFetchOutcome,
    RemoteFetchParsed, build_remote_history_fetch_command, fetch_and_merge_remote_history,
    parse_and_redact_remote_output, truncate_remote_payload_tail,
};
pub use state::{
    ActiveSessionContext, DEFAULT_MAX_VISIBLE_ROWS, DEFAULT_PANEL_WIDTH_PX, HistoryPanelConfig,
    HistoryPanelCoordinator, HistoryPanelMessage, HistoryPanelUiState, HistoryScopeFilter,
    MAX_PANEL_WIDTH_PX, MAX_VISIBLE_ROWS, MIN_PANEL_WIDTH_PX, MIN_VISIBLE_ROWS, PendingBgEvent,
    TrackedSessionMeta, build_guarded_run_action, build_insert_action, host_label_for_target,
    is_local_history_record, is_remote_history_record, query_history_panel_records,
    sanitize_command_for_panel_insert,
};

use gpui_kit::{AnyElement, App, AsyncWindowContext, Keystroke, ScrollStrategy, Task, Window};
use pawsh_config::SidePanelDock;
use pawsh_core::{
    HistoryMatch, NoticeLevel, PluginId, SessionId, SessionNotice, global_i18n, unix_epoch_ms,
};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, PawshPlugin,
    PluginActions, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, SettingsSearchItem,
    SettingsTabDescriptor, TitlebarButtonDescriptor, TitlebarSlot,
};
use pawsh_ui::components::VirtualScrollHandle;
use pawsh_ui::motion::{MotionPolicy, PresenceController};
use pawsh_ui::{
    HostActionSink, IconName, SidebarRenderOutput, TextEditOutcome, UiPlugin, WorkspaceRenderView,
};
use std::any::Any;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub const PLUGIN_ID: &str = "pawsh.history";
/// Canonical static default side-panel edge for `pawsh.history`.
///
/// Core's `ui.plugin_panel_docks` (`PanelDockRegistry`) is the single source of truth for
/// user overrides so **Reset Defaults** always restores `pawsh.history` cleanly to `Right`.
pub const DEFAULT_PANEL_DOCK: SidePanelDock = SidePanelDock::Right;
pub const TAB_HISTORY_PANEL: &str = "history_panel";
pub const TITLEBAR_BTN_TOGGLE: &str = "pawsh.history.toggle";

pub const CMD_TOGGLE_PANEL: &str = "pawsh.history.toggle_panel";
pub const CMD_FETCH_REMOTE: &str = "pawsh.history.fetch_remote";
pub const CMD_DOCK_LEFT: &str = "pawsh.history.dock_left";
pub const CMD_DOCK_RIGHT: &str = "pawsh.history.dock_right";
pub const CMD_TOGGLE_DOCK: &str = "pawsh.history.toggle_dock";
pub const CMD_OPEN_SETTINGS: &str = "pawsh.history.open_settings";

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

const CAPABILITIES: PluginCapabilities = PluginCapabilities::COMMANDS
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::TITLEBAR_UI)
    .union(PluginCapabilities::WORKSPACE_VIEW)
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE);

const SUBSCRIBED_HOOKS: HookFlags = HookFlags::ON_SESSION_OPENED
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_TITLE_CHANGED)
    .union(HookFlags::ON_CWD_CHANGED)
    .union(HookFlags::ON_COMMAND_FINISHED)
    .union(HookFlags::ON_ACTIVE_TAB_CHANGED)
    .union(HookFlags::ON_ACTIVE_PANE_CHANGED)
    .union(HookFlags::ON_LOCALE_CHANGED);

/// Constructs paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for `pawsh.history`.
///
/// Performs **zero** disk, network, or background task I/O on construction.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let coordinator = Arc::new(HistoryPanelCoordinator::new());
    (
        Box::new(HistorySidePanelPlugin {
            coordinator: Arc::clone(&coordinator),
        }),
        Box::new(HistorySidePanelUiPlugin::new(coordinator)),
    )
}

/// Zero-UI lifecycle plugin for `pawsh.history`.
pub struct HistorySidePanelPlugin {
    coordinator: Arc<HistoryPanelCoordinator>,
}

impl PawshPlugin for HistorySidePanelPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "History Side Panel",
            version: env!("CARGO_PKG_VERSION"),
            description: "Dockable local & remote command history side panel with scoped fuzzy search and on-demand SSH shell history import",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: CAPABILITIES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(HISTORY_PANEL_BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = HistoryPanelConfig::from_toml(ctx.raw_config());
        *self.coordinator.active.write() = true;
        *self.coordinator.config.write() = cfg.clone();
        {
            let mut ui = self.coordinator.ui.write();
            ui.scope = cfg.default_scope;
            ui.inline_error = None;
            ui.fetching_remote_host = None;
        }
        self.coordinator.sync_services(ctx.services());
        ctx.subscribe_hooks(SUBSCRIBED_HOOKS)?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_PANEL, PLUGIN_ID, "Toggle History Side Panel")
                .with_description(
                    "Show or hide the dockable local & remote command history side panel",
                )
                .with_category("Terminal")
                .with_icon(IconName::History.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-h", "ctrl-alt-h"))
                .with_shortcut_hints("⌘⌥H", "Ctrl+Alt+H"),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_FETCH_REMOTE, PLUGIN_ID, "Fetch Remote Session History")
                .with_description(
                    "Import bounded shell history from the active SSH session with secret redaction",
                )
                .with_category("Terminal")
                .with_icon(IconName::Download.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_DOCK_LEFT, PLUGIN_ID, "Move History Panel to Left Side")
                .with_description("Dock the History side panel on the left edge of the workspace")
                .with_category("View")
                .with_icon(IconName::PanelLeft.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_DOCK_RIGHT,
                PLUGIN_ID,
                "Move History Panel to Right Side",
            )
            .with_description("Dock the History side panel on the right edge of the workspace")
            .with_category("View")
            .with_icon(IconName::PanelRight.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_DOCK,
                PLUGIN_ID,
                "Toggle History Panel Left / Right Position",
            )
            .with_description("Switch the History side panel between the left and right edges")
            .with_category("View")
            .with_icon(IconName::ArrowLeftRight.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_OPEN_SETTINGS, PLUGIN_ID, "History Side Panel Settings")
                .with_description(
                    "Configure dock position, scope filters, visible row cap, and remote history import",
                )
                .with_category("Preferences")
                .with_icon(IconName::Clock.asset_path()),
        )?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        *self.coordinator.active.write() = false;
        self.coordinator
            .fetch_generation
            .fetch_add(1, Ordering::AcqRel);
        let mut ui = self.coordinator.ui.write();
        ui.panel_open = false;
        ui.search.clear();
        ui.search_focused = false;
        ui.fetching_remote_host = None;
        ui.inline_error = None;
        ui.tracked_sessions.clear();
        drop(ui);
        self.coordinator.pending_events.lock().clear();
        self.coordinator.result_notify.notify_waiters();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let cfg = HistoryPanelConfig::from_toml(Some(config));
        *self.coordinator.config.write() = cfg;
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        let mut ui = self.coordinator.ui.write();
        match event {
            HostEvent::SessionOpened { session_id, target } => {
                ui.tracked_sessions.insert(
                    *session_id,
                    TrackedSessionMeta::from_target(*session_id, target.clone()),
                );
                Vec::new()
            }
            HostEvent::SessionClosed { session_id } => {
                ui.tracked_sessions.remove(session_id);
                if ui.panel_open {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::SessionTitleChanged { session_id, title } => {
                if let Some(meta) = ui.tracked_sessions.get_mut(session_id) {
                    meta.title.clone_from(title);
                }
                Vec::new()
            }
            HostEvent::CwdChanged { session_id, cwd } => {
                if let Some(meta) = ui.tracked_sessions.get_mut(session_id) {
                    meta.cwd = (!cwd.trim().is_empty()).then(|| cwd.clone());
                }
                if ui.panel_open {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::SessionCwdUpdated(upd) => {
                if let Some(meta) = ui.tracked_sessions.get_mut(&upd.session_id) {
                    meta.cwd = (!upd.cwd.trim().is_empty()).then(|| upd.cwd.clone());
                }
                if ui.panel_open {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::CommandFinished {
                session_id, cwd, ..
            } => {
                if let Some(meta) = ui.tracked_sessions.get_mut(session_id)
                    && let Some(c) = cwd
                    && !c.trim().is_empty()
                {
                    meta.cwd = Some(c.clone());
                }
                if ui.panel_open {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::ActivePaneChanged(_) | HostEvent::ActiveTabChanged(_) => {
                let was_focused = ui.search_focused;
                ui.search_focused = false;
                ui.search.collapse_selection();
                if ui.panel_open || was_focused {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::LocaleChanged(_) => {
                if ui.panel_open {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HistoryResultsCacheKey {
    history_rev: u64,
    query: String,
    scope: HistoryScopeFilter,
    date_filter: pawsh_core::HistoryDateFilter,
    max_visible_rows: usize,
    active_is_remote: bool,
    active_host: Option<String>,
    active_cwd: Option<String>,
    date_bucket_10s: i64,
}

/// Outcome of delivering pending background History panel events on the GPUI UI thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryWakeupOutcome {
    Progressed,
    AwaitingSink,
    Closed,
}

/// Event-driven wakeup loop shared by [`HistorySidePanelUiPlugin::ensure_wakeup_tasks`] and tests.
///
/// Guarantees zero main-thread spin loops if background events arrive while `sink_slot` is `None`
/// (e.g. immediately after disabling and re-enabling `pawsh.history`).
pub(crate) async fn run_history_wakeup_loop<FHasSink, FDispatch>(
    coordinator: Arc<HistoryPanelCoordinator>,
    mut has_sink: FHasSink,
    mut dispatch: FDispatch,
) where
    FHasSink: FnMut() -> bool,
    FDispatch: FnMut() -> HistoryWakeupOutcome,
{
    let notify = Arc::clone(&coordinator.result_notify);
    let mut deferred_without_sink = false;
    loop {
        if !*coordinator.active.read() {
            break;
        }
        let notified = notify.notified();
        tokio::pin!(notified);
        let had_stored_permit = notified.as_mut().enable();

        if deferred_without_sink && !has_sink() {
            notified.await;
            if had_stored_permit {
                if !*coordinator.active.read() {
                    break;
                }
                if !has_sink() {
                    let fresh = notify.notified();
                    tokio::pin!(fresh);
                    fresh.as_mut().enable();
                    if !has_sink() {
                        fresh.await;
                    }
                }
            }
            deferred_without_sink = false;
            continue;
        }
        deferred_without_sink = false;

        if coordinator.has_pending_events() {
            if had_stored_permit {
                notified.await;
            }
        } else {
            notified.await;
        }

        if !*coordinator.active.read() {
            break;
        }
        if !coordinator.has_pending_events() {
            continue;
        }
        match dispatch() {
            HistoryWakeupOutcome::Progressed => {}
            HistoryWakeupOutcome::AwaitingSink => {
                deferred_without_sink = true;
            }
            HistoryWakeupOutcome::Closed => break,
        }
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.history`.
pub struct HistorySidePanelUiPlugin {
    coordinator: Arc<HistoryPanelCoordinator>,
    drawer_presence: PresenceController,
    scroll_handle: VirtualScrollHandle,
    results_cache: RefCell<Option<(HistoryResultsCacheKey, Rc<[HistoryMatch]>)>>,
    sink_slot: Rc<RefCell<Option<HostActionSink>>>,
    wakeup_task: Option<Task<()>>,
    history_watch_task: Option<Task<()>>,
    history_watch_alive: Arc<AtomicBool>,
}

impl HistorySidePanelUiPlugin {
    pub fn new(coordinator: Arc<HistoryPanelCoordinator>) -> Self {
        Self {
            coordinator,
            drawer_presence: PresenceController::new(false, &MotionPolicy::instant()),
            scroll_handle: VirtualScrollHandle::new(),
            results_cache: RefCell::new(None),
            sink_slot: Rc::new(RefCell::new(None)),
            wakeup_task: None,
            history_watch_task: None,
            history_watch_alive: Arc::new(AtomicBool::new(false)),
        }
    }

    fn attach_sink(&self, sink: &HostActionSink) {
        *self.sink_slot.borrow_mut() = Some(Rc::clone(sink));
        if self.coordinator.has_pending_events() {
            self.coordinator.result_notify.notify_one();
        }
    }

    fn ensure_wakeup_tasks(&mut self, window: &mut Window, cx: &mut App) {
        if cx.is_test() {
            return;
        }
        if self.wakeup_task.is_none() {
            let coordinator = Arc::clone(&self.coordinator);
            let sink_slot = Rc::clone(&self.sink_slot);

            self.wakeup_task = Some(window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
                let coord_dispatch = Arc::clone(&coordinator);
                let sink_check = Rc::clone(&sink_slot);
                let sink_dispatch = Rc::clone(&sink_slot);
                run_history_wakeup_loop(
                    coordinator,
                    move || sink_check.borrow().is_some(),
                    move || {
                        let mut outcome = HistoryWakeupOutcome::Progressed;
                        let res = cx.update(|window, app| {
                            let sink = sink_dispatch.borrow().clone();
                            if let Some(sink) = sink {
                                for event in coord_dispatch.drain_pending_events() {
                                    sink(event.into_host_action(), window, app);
                                }
                            } else {
                                let _ = coord_dispatch.drain_notify_only_events();
                                if coord_dispatch.has_pending_events() {
                                    outcome = HistoryWakeupOutcome::AwaitingSink;
                                }
                            }
                            window.refresh();
                        });
                        if res.is_err() {
                            HistoryWakeupOutcome::Closed
                        } else {
                            outcome
                        }
                    },
                )
                .await;
            }));
        }

        if (!self.history_watch_alive.load(Ordering::Acquire) || self.history_watch_task.is_none())
            && let Some(svc) = self.coordinator.history_service.read().clone()
        {
            let coordinator = Arc::clone(&self.coordinator);
            let notify = svc.change_notify();
            let sink_slot = Rc::clone(&self.sink_slot);
            let alive = Arc::new(AtomicBool::new(true));
            self.history_watch_alive = Arc::clone(&alive);

            self.history_watch_task =
                Some(window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
                    let mut last_rev = svc.revision();
                    loop {
                        let notified = notify.notified();
                        tokio::pin!(notified);
                        notified.as_mut().enable();
                        if !*coordinator.active.read() {
                            break;
                        }
                        let cur_rev = svc.revision();
                        if cur_rev != last_rev {
                            last_rev = cur_rev;
                            if coordinator.ui.read().panel_open {
                                let res = cx.update(|window, app| {
                                    if let Some(sink) = sink_slot.borrow().clone() {
                                        sink(HostAction::NotifyPluginUi, window, app);
                                    }
                                    window.refresh();
                                });
                                if res.is_err() {
                                    break;
                                }
                            }
                            continue;
                        }
                        notified.await;
                    }
                    alive.store(false, Ordering::Release);
                }));
        }
    }

    fn resolve_results(
        &self,
        view: &WorkspaceRenderView<'_>,
        active_ctx: &ActiveSessionContext,
    ) -> Rc<[HistoryMatch]> {
        let Some(svc) = self
            .coordinator
            .history_service
            .read()
            .clone()
            .or_else(|| view.services.get::<pawsh_core::HistoryService>())
        else {
            return Rc::from([]);
        };
        let cfg = self.coordinator.config.read().clone();
        let ui = self.coordinator.ui.read();
        let now_ms = i64::try_from(unix_epoch_ms()).unwrap_or(i64::MAX);
        let date_bucket_10s = if ui.date_filter == pawsh_core::HistoryDateFilter::All {
            0
        } else {
            now_ms / 10_000
        };
        let key = HistoryResultsCacheKey {
            history_rev: svc.revision(),
            query: ui.search.text().to_string(),
            scope: ui.scope,
            date_filter: ui.date_filter,
            max_visible_rows: cfg.max_visible_rows,
            active_is_remote: active_ctx.is_remote,
            active_host: active_ctx.host_label.clone(),
            active_cwd: active_ctx.cwd.clone(),
            date_bucket_10s,
        };
        if let Some((cached_key, cached_res)) = self.results_cache.borrow().as_ref()
            && *cached_key == key
        {
            return Rc::clone(cached_res);
        }
        let records = svc.recent_records(usize::MAX);
        let matches: Rc<[HistoryMatch]> = Rc::from(query_history_panel_records(
            &records,
            ui.search.text(),
            ui.scope,
            ui.date_filter,
            active_ctx,
            now_ms,
            cfg.max_visible_rows,
        ));
        *self.results_cache.borrow_mut() = Some((key, Rc::clone(&matches)));
        matches
    }

    fn start_remote_fetch(&self, session_id: SessionId, host_label: String) -> Vec<HostAction> {
        let cfg = self.coordinator.config.read().clone();
        let i18n = global_i18n().snapshot();
        if !cfg.allow_remote_fetch {
            let msg = i18n.msg(HistoryPanelKey::ToastRemoteDisabled).into_owned();
            return vec![HostAction::ShowNotice {
                session_id: Some(session_id),
                notice: SessionNotice::warning(msg, 3_500),
            }];
        }

        let Some(runner) = self.coordinator.remote_runner.read().clone() else {
            let msg = i18n
                .msg(HistoryPanelKey::ToastRemoteUnavailable)
                .into_owned();
            self.coordinator.ui.write().inline_error = Some(msg.clone());
            return vec![
                HostAction::ShowNotice {
                    session_id: Some(session_id),
                    notice: SessionNotice::warning(msg, 4_000),
                },
                HostAction::NotifyPluginUi,
            ];
        };
        if !runner.supports_session(session_id) {
            let msg = i18n
                .msg(HistoryPanelKey::ToastRemoteUnavailable)
                .into_owned();
            self.coordinator.ui.write().inline_error = Some(msg.clone());
            return vec![
                HostAction::ShowNotice {
                    session_id: Some(session_id),
                    notice: SessionNotice::warning(msg, 4_000),
                },
                HostAction::NotifyPluginUi,
            ];
        }

        let Some(history_svc) = self.coordinator.history_service.read().clone() else {
            return Vec::new();
        };
        let Some(runtime) = self.coordinator.async_runtime.read().clone() else {
            return Vec::new();
        };

        {
            let mut ui = self.coordinator.ui.write();
            if ui.fetching_remote_host.is_some() {
                return Vec::new();
            }
            ui.fetching_remote_host = Some(host_label.clone());
            ui.inline_error = None;
        }

        let fetch_gen = self
            .coordinator
            .fetch_generation
            .fetch_add(1, Ordering::AcqRel)
            .saturating_add(1);
        let coordinator = Arc::clone(&self.coordinator);
        let policy = self.coordinator.effective_privacy_policy();
        let now_ms = i64::try_from(unix_epoch_ms()).unwrap_or(i64::MAX);

        runtime.spawn(async move {
            let result = fetch_and_merge_remote_history(
                runner,
                history_svc,
                session_id,
                host_label.clone(),
                policy,
                now_ms,
            )
            .await;

            if !*coordinator.active.read()
                || coordinator.fetch_generation.load(Ordering::Acquire) != fetch_gen
            {
                return;
            }

            let i18n = global_i18n().snapshot();
            let notice = match result {
                Ok(outcome) => {
                    coordinator.ui.write().fetching_remote_host = None;
                    if outcome.inserted > 0 {
                        let msg = if outcome.deduplicated > 0 {
                            i18n.fmt(HistoryPanelKey::toast_remote_fetched_dedup(
                                outcome.inserted,
                                outcome.deduplicated,
                                &outcome.host,
                            ))
                        } else {
                            i18n.fmt(HistoryPanelKey::toast_remote_fetched(
                                outcome.inserted,
                                &outcome.host,
                            ))
                        };
                        SessionNotice::success(msg, 4_000)
                    } else if outcome.scanned > 0 {
                        let msg = i18n.fmt(HistoryPanelKey::toast_remote_up_to_date(&outcome.host));
                        SessionNotice::info(msg, 3_200)
                    } else {
                        let msg = i18n.fmt(HistoryPanelKey::toast_remote_empty(&outcome.host));
                        SessionNotice::info(msg, 3_200)
                    }
                }
                Err(err) => {
                    let err_text = err.to_string();
                    tracing::warn!(
                        host = %host_label,
                        error = %err_text,
                        "remote shell history import failed"
                    );
                    let msg =
                        i18n.fmt(HistoryPanelKey::toast_remote_failed(&host_label, &err_text));
                    let mut ui = coordinator.ui.write();
                    ui.fetching_remote_host = None;
                    ui.inline_error = Some(msg.clone());
                    SessionNotice {
                        level: NoticeLevel::Error,
                        message: msg,
                        transient_ms: 5_500,
                    }
                }
            };

            coordinator.enqueue_events([
                PendingBgEvent::ShowNotice {
                    session_id: Some(session_id),
                    notice,
                },
                PendingBgEvent::NotifyUi,
            ]);
        });

        vec![HostAction::NotifyPluginUi]
    }

    fn delete_entry(&self, id: u64) -> Vec<HostAction> {
        let Some(svc) = self.coordinator.history_service.read().clone() else {
            return Vec::new();
        };
        if svc.is_in_memory() {
            if let Err(err) = svc.delete_entry_in_memory(id) {
                let err_str = err.to_string();
                let msg = global_i18n()
                    .snapshot()
                    .fmt(HistoryPanelKey::toast_delete_failed(&err_str));
                return vec![
                    HostAction::ShowNotice {
                        session_id: None,
                        notice: SessionNotice {
                            level: NoticeLevel::Error,
                            message: msg,
                            transient_ms: 4_000,
                        },
                    },
                    HostAction::NotifyPluginUi,
                ];
            }
            return vec![HostAction::NotifyPluginUi];
        }

        let rt_opt = self.coordinator.async_runtime.read().clone();
        if let Some(rt) = rt_opt {
            let coordinator = Arc::clone(&self.coordinator);
            rt.spawn(async move {
                match svc.delete_entry(id).await {
                    Ok(_) => {
                        coordinator.enqueue_event(PendingBgEvent::NotifyUi);
                    }
                    Err(err) => {
                        let err_str = err.to_string();
                        tracing::warn!(id, error = %err_str, "failed to delete history entry");
                        let msg = global_i18n()
                            .snapshot()
                            .fmt(HistoryPanelKey::toast_delete_failed(&err_str));
                        coordinator.enqueue_events([
                            PendingBgEvent::ShowNotice {
                                session_id: None,
                                notice: SessionNotice {
                                    level: NoticeLevel::Error,
                                    message: msg,
                                    transient_ms: 4_000,
                                },
                            },
                            PendingBgEvent::NotifyUi,
                        ]);
                    }
                }
            });
        } else {
            svc.delete_entry_async(id);
        }
        vec![HostAction::NotifyPluginUi]
    }

    fn dispatch_message(&mut self, msg: HistoryPanelMessage) -> Vec<HostAction> {
        match msg {
            HistoryPanelMessage::TogglePanel => {
                let mut ui = self.coordinator.ui.write();
                ui.panel_open = !ui.panel_open;
                if ui.panel_open {
                    ui.search_focused = true;
                } else {
                    ui.search_focused = false;
                    ui.search.collapse_selection();
                }
                vec![HostAction::NotifyPluginUi]
            }
            HistoryPanelMessage::OpenPanel => {
                let mut ui = self.coordinator.ui.write();
                ui.panel_open = true;
                ui.search_focused = true;
                vec![HostAction::NotifyPluginUi]
            }
            HistoryPanelMessage::ClosePanel => {
                let mut ui = self.coordinator.ui.write();
                ui.panel_open = false;
                ui.search_focused = false;
                ui.search.collapse_selection();
                vec![HostAction::NotifyPluginUi]
            }
            HistoryPanelMessage::ToggleDockSide => {
                vec![
                    HostAction::TogglePluginPanelDock(PluginId::from(PLUGIN_ID)),
                    HostAction::NotifyPluginUi,
                ]
            }
            HistoryPanelMessage::SetDockSide(dock) => {
                vec![
                    HostAction::SetPluginPanelDock {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        dock,
                    },
                    HostAction::NotifyPluginUi,
                ]
            }
            HistoryPanelMessage::FocusSearch(focused) => {
                let mut ui = self.coordinator.ui.write();
                ui.search_focused = focused;
                if !focused {
                    ui.search.collapse_selection();
                }
                vec![HostAction::NotifyPluginUi]
            }
            HistoryPanelMessage::SetSearchSelection { anchor, cursor } => {
                let mut ui = self.coordinator.ui.write();
                ui.search_focused = true;
                ui.search.set_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            HistoryPanelMessage::ClearSearch => {
                let mut ui = self.coordinator.ui.write();
                ui.search.clear();
                ui.selected_index = 0;
                self.scroll_handle.scroll_to_top();
                vec![HostAction::NotifyPluginUi]
            }
            HistoryPanelMessage::SetScope(scope) => {
                let mut ui = self.coordinator.ui.write();
                ui.scope = scope;
                ui.selected_index = 0;
                self.scroll_handle.scroll_to_top();
                vec![HostAction::NotifyPluginUi]
            }
            HistoryPanelMessage::SetDateFilter(date) => {
                let mut ui = self.coordinator.ui.write();
                ui.date_filter = date;
                ui.selected_index = 0;
                self.scroll_handle.scroll_to_top();
                vec![HostAction::NotifyPluginUi]
            }
            HistoryPanelMessage::SelectIndex(idx) => {
                self.coordinator.ui.write().selected_index = idx;
                vec![HostAction::NotifyPluginUi]
            }
            HistoryPanelMessage::InsertCommand {
                session_id,
                command,
            } => {
                {
                    let mut ui = self.coordinator.ui.write();
                    ui.search_focused = false;
                    ui.search.collapse_selection();
                }
                let mut actions: Vec<HostAction> = build_insert_action(session_id, &command)
                    .into_iter()
                    .collect();
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            HistoryPanelMessage::RunCommand {
                session_id,
                command,
            } => {
                {
                    let mut ui = self.coordinator.ui.write();
                    ui.search_focused = false;
                    ui.search.collapse_selection();
                }
                let mut actions: Vec<HostAction> = build_guarded_run_action(session_id, &command)
                    .into_iter()
                    .collect();
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            HistoryPanelMessage::CopyCommand(cmd) => {
                if cmd.is_empty() {
                    return Vec::new();
                }
                let toast = global_i18n()
                    .snapshot()
                    .msg(HistoryPanelKey::ToastCopied)
                    .into_owned();
                vec![
                    HostAction::WriteClipboard(cmd),
                    HostAction::ShowNotice {
                        session_id: None,
                        notice: SessionNotice::info(toast, 2_000),
                    },
                ]
            }
            HistoryPanelMessage::DeleteEntry(id) => self.delete_entry(id),
            HistoryPanelMessage::FetchRemoteHistory {
                session_id,
                host_label,
            } => self.start_remote_fetch(session_id, host_label),
            HistoryPanelMessage::DismissInlineError => {
                self.coordinator.ui.write().inline_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            HistoryPanelMessage::SetDefaultDock(dock) => {
                // Route all dock-position overrides solely through Core's `ui.plugin_panel_docks`
                // so Panel Positions, header toggle, and Reset Defaults share one source of truth.
                vec![
                    HostAction::SetPluginPanelDock {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        dock,
                    },
                    HostAction::NotifyPluginUi,
                ]
            }
            HistoryPanelMessage::SetDefaultScope(scope) => {
                let toml_val = {
                    let mut cfg = self.coordinator.config.write();
                    cfg.default_scope = scope;
                    cfg.to_toml()
                };
                self.coordinator.ui.write().scope = scope;
                ACTIONS.save_config_and_notify(toml_val)
            }
            HistoryPanelMessage::SetMaxVisibleRows(cap) => {
                let toml_val = {
                    let mut cfg = self.coordinator.config.write();
                    cfg.max_visible_rows = cap.clamp(MIN_VISIBLE_ROWS, MAX_VISIBLE_ROWS);
                    cfg.to_toml()
                };
                ACTIONS.save_config_and_notify(toml_val)
            }
            HistoryPanelMessage::SetAllowRemoteFetch(enabled) => {
                let toml_val = {
                    let mut cfg = self.coordinator.config.write();
                    cfg.allow_remote_fetch = enabled;
                    cfg.to_toml()
                };
                ACTIONS.save_config_and_notify(toml_val)
            }
            HistoryPanelMessage::SetPanelWidth(width) => {
                let toml_val = {
                    let mut cfg = self.coordinator.config.write();
                    cfg.panel_width_px = width.clamp(MIN_PANEL_WIDTH_PX, MAX_PANEL_WIDTH_PX);
                    cfg.to_toml()
                };
                ACTIONS.save_config_and_notify(toml_val)
            }
        }
    }
}

impl UiPlugin for HistorySidePanelUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        86
    }

    fn default_panel_dock(&self) -> Option<SidePanelDock> {
        Some(DEFAULT_PANEL_DOCK)
    }

    fn supports_panel_dock_switch(&self) -> bool {
        true
    }

    fn provides_own_panel_dock_control(&self) -> bool {
        true
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_LOCALE_CHANGED
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let cfg = HistoryPanelConfig::from_toml(config);
        *self.coordinator.config.write() = cfg;
        self.drawer_presence = PresenceController::new(false, &MotionPolicy::instant());
        self.ensure_wakeup_tasks(window, cx);
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.wakeup_task = None;
        self.history_watch_task = None;
        self.history_watch_alive.store(false, Ordering::Release);
        *self.sink_slot.borrow_mut() = None;
        let mut ui = self.coordinator.ui.write();
        ui.panel_open = false;
        ui.search_focused = false;
        ui.search.clear();
        ui.inline_error = None;
        ui.fetching_remote_host = None;
        self.drawer_presence = PresenceController::new(false, &MotionPolicy::instant());
        vec![HostAction::NotifyPluginUi]
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.ensure_wakeup_tasks(window, cx);
        if let Ok(panel_msg) = msg.downcast::<HistoryPanelMessage>() {
            return self.dispatch_message(*panel_msg);
        }
        Vec::new()
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.coordinator.sync_services(view.services);
        self.ensure_wakeup_tasks(window, cx);
        match command_id.as_str() {
            CMD_TOGGLE_PANEL => self.dispatch_message(HistoryPanelMessage::TogglePanel),
            CMD_DOCK_LEFT => {
                self.dispatch_message(HistoryPanelMessage::SetDockSide(SidePanelDock::Left))
            }
            CMD_DOCK_RIGHT => {
                self.dispatch_message(HistoryPanelMessage::SetDockSide(SidePanelDock::Right))
            }
            CMD_TOGGLE_DOCK => self.dispatch_message(HistoryPanelMessage::ToggleDockSide),
            CMD_OPEN_SETTINGS => vec![HostAction::open_settings_tab(TAB_HISTORY_PANEL)],
            CMD_FETCH_REMOTE => {
                let allow_remote = self.coordinator.config.read().allow_remote_fetch;
                let tracked = self.coordinator.ui.read().tracked_sessions.clone();
                let active_ctx = ActiveSessionContext::resolve(view, &tracked, allow_remote);
                if let (Some(sid), Some(host)) = (active_ctx.session_id, active_ctx.host_label)
                    && active_ctx.is_remote
                {
                    self.start_remote_fetch(sid, host)
                } else {
                    let msg = global_i18n()
                        .snapshot()
                        .msg(HistoryPanelKey::ToastRemoteUnavailable)
                        .into_owned();
                    vec![HostAction::ShowNotice {
                        session_id: active_ctx.session_id,
                        notice: SessionNotice::warning(msg, 3_800),
                    }]
                }
            }
            _ => Vec::new(),
        }
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return false;
        }
        let ui = self.coordinator.ui.read();
        ui.panel_open && ui.search_focused
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if !self.wants_input(view) {
            return None;
        }
        let mods = &keystroke.modifiers;
        let no_cmd = !mods.control && !mods.alt && !mods.platform;

        if keystroke.key == "escape" && no_cmd {
            let mut ui = self.coordinator.ui.write();
            if ui.search.is_empty() {
                ui.search_focused = false;
                ui.search.collapse_selection();
            } else {
                ui.search.clear();
                ui.selected_index = 0;
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        let allow_remote = self.coordinator.config.read().allow_remote_fetch;
        let tracked = self.coordinator.ui.read().tracked_sessions.clone();
        let active_ctx = ActiveSessionContext::resolve(view, &tracked, allow_remote);
        let results = self.resolve_results(view, &active_ctx);

        // List navigation: Up/Down or Ctrl+P/Ctrl+N
        if (keystroke.key == "up" && no_cmd)
            || (keystroke.key.eq_ignore_ascii_case("p")
                && mods.control
                && !mods.alt
                && !mods.platform)
        {
            let mut ui = self.coordinator.ui.write();
            if !results.is_empty() {
                ui.selected_index = if ui.selected_index == 0 {
                    results.len() - 1
                } else {
                    ui.selected_index - 1
                };
                self.scroll_handle
                    .scroll_to_item(ui.selected_index, ScrollStrategy::Nearest);
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if (keystroke.key == "down" && no_cmd)
            || (keystroke.key.eq_ignore_ascii_case("n")
                && mods.control
                && !mods.alt
                && !mods.platform)
        {
            let mut ui = self.coordinator.ui.write();
            if !results.is_empty() {
                ui.selected_index = (ui.selected_index + 1) % results.len();
                self.scroll_handle
                    .scroll_to_item(ui.selected_index, ScrollStrategy::Nearest);
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        // Alt+Enter -> Guarded Run (`HostAction::ExecuteGuardedCommand`)
        if keystroke.key == "enter" && mods.alt && !mods.control && !mods.platform {
            let selected = {
                let mut ui = self.coordinator.ui.write();
                ui.search_focused = false;
                ui.search.collapse_selection();
                ui.selected_index
            };
            let mut actions = Vec::new();
            if let Some(sid) = active_ctx.session_id
                && let Some(item) = results.get(selected)
                && let Some(act) = build_guarded_run_action(sid, &item.record.command)
            {
                actions.push(act);
            }
            actions.push(HostAction::NotifyPluginUi);
            return Some(actions);
        }

        // Enter -> Safe Insert without executing (`HostAction::InsertTerminalCommand`)
        if keystroke.key == "enter" && no_cmd {
            let selected = {
                let mut ui = self.coordinator.ui.write();
                ui.search_focused = false;
                ui.search.collapse_selection();
                ui.selected_index
            };
            let mut actions = Vec::new();
            if let Some(sid) = active_ctx.session_id
                && let Some(item) = results.get(selected)
                && let Some(act) = build_insert_action(sid, &item.record.command)
            {
                actions.push(act);
            }
            actions.push(HostAction::NotifyPluginUi);
            return Some(actions);
        }

        let outcome = self
            .coordinator
            .ui
            .write()
            .search
            .handle_keystroke(keystroke, cx, false);
        match outcome {
            TextEditOutcome::TextChanged => {
                self.coordinator.ui.write().selected_index = 0;
                Some(vec![HostAction::NotifyPluginUi])
            }
            TextEditOutcome::SelectionChanged => Some(vec![HostAction::NotifyPluginUi]),
            TextEditOutcome::Ignored => None,
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !self.wants_input(view) {
            return None;
        }
        let ui = self.coordinator.ui.read();
        if let Some(sel) = ui.search.selected_text()
            && !sel.is_empty()
        {
            return Some(sel.to_string());
        }
        let selected = ui.selected_index;
        let tracked = ui.tracked_sessions.clone();
        drop(ui);
        let allow_remote = self.coordinator.config.read().allow_remote_fetch;
        let active_ctx = ActiveSessionContext::resolve(view, &tracked, allow_remote);
        let results = self.resolve_results(view, &active_ctx);
        results.get(selected).map(|m| m.record.command.clone())
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !self.wants_input(view) {
            return None;
        }
        let clean = text.replace(['\r', '\n'], " ");
        let mut ui = self.coordinator.ui.write();
        ui.search.insert_single_line(&clean);
        ui.selected_index = 0;
        Some(vec![HostAction::NotifyPluginUi])
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !self.wants_input(view) {
            return None;
        }
        let mut ui = self.coordinator.ui.write();
        ui.search.insert_single_line(text);
        ui.selected_index = 0;
        Some(vec![HostAction::NotifyPluginUi])
    }

    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        vec![TitlebarButtonDescriptor {
            id: TITLEBAR_BTN_TOGGLE.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            slot: TitlebarSlot::Right,
            label: HistoryPanelKey::TooltipTogglePanel.key().to_string(),
            icon_path: Some(IconName::History.asset_path().to_string()),
        }]
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if slot != TitlebarSlot::Right {
            return Vec::new();
        }
        self.attach_sink(sink);
        let open = self.coordinator.ui.read().panel_open;
        vec![panel::render_titlebar_toggle(open, view, sink)]
    }

    fn render_right_drawer(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<SidebarRenderOutput> {
        self.attach_sink(sink);
        self.coordinator.sync_services(view.services);
        let desired_open = self.coordinator.ui.read().panel_open;
        let motion = view.effective_motion();
        self.drawer_presence.sync_policy(&motion);
        self.drawer_presence.set_open(desired_open);
        let progress = self.drawer_presence.tick(window, &motion, true);
        if !self.drawer_presence.phase().is_mounted() || progress <= 0.001 {
            return None;
        }

        let config = self.coordinator.config.read().clone();
        let tracked = self.coordinator.ui.read().tracked_sessions.clone();
        let active_ctx = ActiveSessionContext::resolve(view, &tracked, config.allow_remote_fetch);
        let results = self.resolve_results(view, &active_ctx);
        {
            let mut ui = self.coordinator.ui.write();
            if results.is_empty() {
                ui.selected_index = 0;
            } else if ui.selected_index >= results.len() {
                ui.selected_index = results.len() - 1;
            }
        }
        let ui = self.coordinator.ui.read();
        let props = panel::HistoryPanelRenderProps {
            config: &config,
            ui: &ui,
            scroll_handle: &self.scroll_handle,
            active_ctx: &active_ctx,
            results: Rc::clone(&results),
            progress,
        };
        let element = panel::render_history_panel(&props, view, sink);
        Some(SidebarRenderOutput {
            element,
            is_animating: self.drawer_presence.is_animating(),
        })
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_HISTORY_PANEL.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: HistoryPanelKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::Clock.asset_path().to_string()),
            priority: 48,
        }]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_HISTORY_PANEL {
            return None;
        }
        let cfg = self.coordinator.config.read().clone();
        Some(settings_tab::render_settings_tab(&cfg, view, sink))
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        settings_tab::build_settings_search_items()
    }
}
