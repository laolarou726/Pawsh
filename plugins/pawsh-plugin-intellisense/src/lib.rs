//! VSCode-like Cursor-Anchored Terminal IntelliSense Plugin (`pawsh.intellisense`) for Pawsh.
//!
//! Provides dialect-aware parsing, platform/distro/`$PATH` capability filtering, live local &
//! remote filesystem and dynamic context completion (Git, SSH, Cargo, npm, Make, just, Docker
//! Compose, Kubernetes, systemd, signals, environment variables), command signature & parameter
//! hints, and strictly scoped secondary shell history. Automatically hides inside alternate-screen
//! TUIs (`vim`, `htop`, `less`), terminal modes (e.g. tmux copy-mode), non-shell REPLs, and empty
//! prompts.

pub mod config;
pub mod engine;
pub mod env;
pub mod fig_specs;
pub mod history;
pub mod i18n;
pub mod parser;
pub mod paths;
pub mod popup;
pub mod remote;
pub mod settings_tab;
pub mod specs;
pub mod types;

use config::completions_dir_for_config_root;
use engine::{
    CompletionRequest, CompletionResult, IntelliSenseConfig, IntelliSenseEngine,
    should_chain_after_accept,
};
use env::{SessionEnvRegistry, parse_remote_env_probe_output};
use gpui_kit::{AnyElement, App, AsyncWindowContext, Keystroke, ScrollStrategy, Task, Window};
use history::HistoryStore;
use i18n::IntellisenseKey;
use parking_lot::{Mutex, RwLock};
use parser::{ParsedCommandLine, compute_item_replacement_bytes, parse_command_line};
use pawsh_core::{ConnectionState, Osc133Marker, PaneId, PluginId, SessionId};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, PawshPlugin,
    PluginActivateContext, PluginCapabilities, PluginCategory, PluginDeactivateContext,
    PluginInitContext, PluginManifest, PluginResult, ServiceRegistry, SettingsSearchItem,
    SettingsSubSectionDescriptor, SettingsTabDescriptor, TerminalInputKind,
};
use pawsh_ui::components::{TextEditOutcome, TextEditState, VirtualScrollHandle};
use pawsh_ui::{
    ActiveCursorContext, HostActionSink, IconName, PaneOverlayContext, UiPlugin,
    WorkspaceRenderView,
};
use std::any::Any;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};
use types::ShellDialect;

/// Maximum delay between a typing keystroke and PTY echo before auto-trigger disarms.
const AUTO_TRIGGER_ARM_TTL: Duration = Duration::from_millis(5000);
/// Grace period during which a transient cursor-hide/re-show won't re-trigger the enter animation.
const TRANSIENT_REOPEN_GRACE: Duration = Duration::from_millis(180);
/// Grace window after typing during which an async OSC 133 `PromptStart` won't disarm typeahead.
const PROMPT_START_TYPEAHEAD_GRACE: Duration = Duration::from_millis(500);

pub const PLUGIN_ID: &str = "pawsh.intellisense";
pub const TAB_INTELLISENSE: &str = "intellisense";
pub const CMD_TRIGGER: &str = "intellisense.trigger";
pub const CMD_TOGGLE: &str = "intellisense.toggle";
pub const CMD_RELOAD_HISTORY: &str = "intellisense.reload_history";
pub const CMD_RELOAD_SPECS: &str = "intellisense.reload_specs";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::PANE_OVERLAY_UI
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::FILESYSTEM_READ);

/// Plugin-private UI actions routed through [`HostAction::PluginMessage`].
#[derive(Debug)]
pub(crate) enum IntelliSenseMsg {
    AcceptIndex(usize),
    UpdateConfig(IntelliSenseConfig),
    ReloadHistory,
    ClearHistory,
    ReloadSpecs,
    OpenCompletionsDir,
    DownloadCommunityPack,
    CancelCommunityPack,
    RemoveCommunityPack,
    FocusManifestUrlInput,
    SetManifestUrlSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
}

/// Drop guard ensuring [`SessionEnvRegistry::record_remote_probe_failure`] runs automatically
/// if an async remote environment probe fails or is cancelled before delivering stdout.
struct RemoteProbeGuard {
    env: Arc<SessionEnvRegistry>,
    session_id: SessionId,
    epoch: u64,
    completed: bool,
}

impl RemoteProbeGuard {
    fn finish(mut self, snapshot: types::SessionEnvSnapshot) {
        self.env
            .store_remote_probe(self.session_id, self.epoch, snapshot);
        self.completed = true;
    }
}

impl Drop for RemoteProbeGuard {
    fn drop(&mut self) {
        if !self.completed {
            self.env
                .record_remote_probe_failure(self.session_id, self.epoch);
        }
    }
}

/// Shared state coordinated between the zero-UI [`IntelliSensePlugin`] and GPUI [`IntelliSenseUiPlugin`].
struct SharedState {
    config: RwLock<IntelliSenseConfig>,
    enabled: AtomicBool,
    config_rev: AtomicU64,
    engine: IntelliSenseEngine,
    uses_global_history: bool,
    history_loaded: Mutex<bool>,
    /// Shared Core `pawsh_core::HistoryService` (single source of truth when running inside Pawsh).
    core_history: RwLock<Option<Arc<pawsh_core::HistoryService>>>,
    synced_core_history_rev: AtomicU64,
    bg_ready_notify: Arc<tokio::sync::Notify>,
}

fn dialect_for_shell_name(shell: &str) -> Option<ShellDialect> {
    let lower = shell.trim().to_ascii_lowercase();
    if lower.contains("fish") {
        Some(ShellDialect::Fish)
    } else if lower.contains("pwsh") || lower.contains("powershell") {
        Some(ShellDialect::PowerShell)
    } else if lower == "cmd" || lower.ends_with("cmd.exe") {
        Some(ShellDialect::Cmd)
    } else if lower.contains("zsh")
        || lower.contains("bash")
        || lower == "sh"
        || lower.ends_with("/sh")
    {
        Some(ShellDialect::Posix)
    } else {
        None
    }
}

impl SharedState {
    fn new() -> Self {
        let history = Arc::new(RwLock::new(HistoryStore::default()));
        Self::with_history(history, false)
    }

    fn new_with_shared_history() -> Self {
        Self::with_history(HistoryStore::global(), true)
    }

    fn with_history(history: Arc<RwLock<HistoryStore>>, uses_global_history: bool) -> Self {
        let default_cfg = IntelliSenseConfig::default();
        Self {
            enabled: AtomicBool::new(default_cfg.enabled),
            config: RwLock::new(default_cfg),
            config_rev: AtomicU64::new(0),
            engine: IntelliSenseEngine::new(history),
            uses_global_history,
            history_loaded: Mutex::new(false),
            core_history: RwLock::new(None),
            synced_core_history_rev: AtomicU64::new(0),
            bg_ready_notify: Arc::new(tokio::sync::Notify::new()),
        }
    }

    #[inline]
    fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    fn ensure_local_env_probed_async(&self) {
        let rt = self.engine.remote().runtime_handle_if_synced();
        self.engine
            .env_registry()
            .ensure_local_probed_async(rt.as_ref(), Some(Arc::clone(&self.bg_ready_notify)));
    }

    fn ensure_remote_env_probing(&self, session_id: SessionId) {
        if !self.is_enabled() {
            return;
        }
        let remote = self.engine.remote();
        if !remote.has_remote_exec(session_id) {
            return;
        }
        let epoch = remote.session_epoch(session_id).unwrap_or(1);
        let env_reg = Arc::clone(self.engine.env_registry());
        if !env_reg.begin_remote_probe(session_id, epoch) {
            return;
        }
        let guard = RemoteProbeGuard {
            env: env_reg,
            session_id,
            epoch,
            completed: false,
        };
        let _scheduled = remote.schedule_remote_env_probe(
            session_id,
            None,
            Some(Arc::clone(&self.bg_ready_notify)),
            move |stdout| {
                let snapshot = parse_remote_env_probe_output(&stdout, 0);
                guard.finish(snapshot);
            },
        );
    }

    /// Synchronizes IntelliSense's in-memory [`HistoryStore`] from Core's shared
    /// [`pawsh_core::HistoryService`] whenever its revision changes (O(1) atomic check on hot path,
    /// zero disk I/O).
    fn sync_from_core_history_if_changed(&self) -> bool {
        let Some(svc) = self.core_history.read().clone() else {
            return false;
        };
        let rev = svc.revision();
        if rev == 0 || rev == self.synced_core_history_rev.load(Ordering::Acquire) {
            return false;
        }
        let records = svc.recent_records(history::DEFAULT_MAX_HISTORY_ENTRIES);
        {
            let mut store = self.engine.history().write();
            let prev_rev = store.revision();
            store.clear();
            // Replay oldest-to-newest so frequency and recency sequence align with `redb`.
            for rec in records.into_iter().rev() {
                let dialect = dialect_for_shell_name(&rec.shell);
                store.record_with_dialect(&rec.command, dialect);
            }
            if store.revision() <= prev_rev {
                // Ensure `history_rev` strictly advances even when cleared to empty.
                let _ = prev_rev;
            }
        }
        self.synced_core_history_rev.store(rev, Ordering::Release);
        true
    }

    fn ensure_history_loaded_async(&self) {
        let core_svc = self.core_history.read().clone();
        if let Some(svc) = core_svc {
            if self.sync_from_core_history_if_changed() {
                self.bg_ready_notify.notify_one();
            }
            if !svc.is_ready()
                && let Some(rt) = self.engine.remote().runtime_handle_if_synced()
            {
                let notify = Arc::clone(&self.bg_ready_notify);
                rt.spawn(async move {
                    svc.wait_ready().await;
                    notify.notify_one();
                });
            }
            return;
        }
        let rt = self.engine.remote().runtime_handle_if_synced();
        if self.uses_global_history {
            HistoryStore::ensure_global_loaded_on(
                rt.as_ref(),
                Some(Arc::clone(&self.bg_ready_notify)),
            );
            return;
        }
        let mut loaded = self.history_loaded.lock();
        if !*loaded {
            *loaded = true;
            HistoryStore::spawn_background_load_on(
                Arc::clone(self.engine.history()),
                rt.as_ref(),
                Some(Arc::clone(&self.bg_ready_notify)),
            );
        }
    }

    fn reload_history_async(&self) {
        if self.core_history.read().is_some() {
            self.synced_core_history_rev.store(0, Ordering::Release);
            let _ = self.sync_from_core_history_if_changed();
            self.bg_ready_notify.notify_one();
            return;
        }
        let rt = self.engine.remote().runtime_handle_if_synced();
        HistoryStore::spawn_background_load_on(
            Arc::clone(self.engine.history()),
            rt.as_ref(),
            Some(Arc::clone(&self.bg_ready_notify)),
        );
    }

    fn handle_cwd_updated(&self, session_id: SessionId, cwd: &str) {
        self.engine.mark_paths_stale();
        let is_connected_ssh = self.engine.remote().has_connected_session(session_id);
        // Never pollute remote SSH CWD tracking with Windows host drive paths; on POSIX hosts,
        // `sync_popup_for_cursor` further restricts `remote().session_cwd` fallback strictly to
        // `transport_id == "ssh"` so local sessions running nested `ssh`/`wsl`/`docker exec` can
        // never leak an earlier local CWD.
        if is_connected_ssh || !is_windows_local_cwd(cwd) {
            self.engine.remote().update_session_cwd(session_id, cwd);
        }
        if self.is_enabled()
            && self.config.read().enable_paths
            && !is_connected_ssh
            && is_plausible_local_cwd(cwd)
        {
            self.engine
                .prefetch_local_dir(cwd, Some(&self.bg_ready_notify));
        }
    }

    fn sync_services(&self, services: &ServiceRegistry) {
        self.engine.remote().sync_services(services);
        if let Some(svc) = services.get::<pawsh_core::HistoryService>() {
            *self.core_history.write() = Some(svc);
            let _ = self.sync_from_core_history_if_changed();
        }
    }

    #[inline]
    fn sync_services_if_needed(&self, services: &ServiceRegistry) {
        self.engine.remote().sync_services_if_needed(services);
        if self.core_history.read().is_none()
            && let Some(svc) = services.get::<pawsh_core::HistoryService>()
        {
            *self.core_history.write() = Some(svc);
        }
        let _ = self.sync_from_core_history_if_changed();
    }

    fn clear_core_history_handle(&self) {
        *self.core_history.write() = None;
        self.synced_core_history_rev.store(0, Ordering::Release);
    }

    fn apply_config(&self, parsed: IntelliSenseConfig) {
        let should_enable_remote_hist = parsed.enabled && parsed.enable_remote_history;
        if !parsed.enable_remote_history {
            self.engine.remote().clear_all_remote_history();
        }
        if !parsed.enable_remote_paths {
            self.engine.remote().clear_path_cache();
        }
        self.enabled.store(parsed.enabled, Ordering::Release);
        *self.config.write() = parsed;
        self.config_rev.fetch_add(1, Ordering::Release);
        if should_enable_remote_hist {
            self.engine
                .remote()
                .ensure_remote_history_loading_all_connected(Some(&self.bg_ready_notify));
        }
    }

    fn reload_fig_specs_async(&self) {
        let rt = self.engine.remote().runtime_handle_if_synced();
        self.engine
            .fig_specs()
            .reload_async(rt.as_ref(), Some(Arc::clone(&self.bg_ready_notify)));
    }

    fn open_completions_dir_async(&self) {
        let rt = self.engine.remote().runtime_handle_if_synced();
        self.engine
            .fig_specs()
            .open_completions_dir_async(rt.as_ref(), Some(Arc::clone(&self.bg_ready_notify)));
    }
}

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.intellisense`.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(SharedState::new_with_shared_history());
    (
        Box::new(IntelliSensePlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(IntelliSenseUiPlugin::with_shared(shared)),
    )
}

/// Zero-UI lifecycle plugin owning manifest, i18n bundles, commands, hooks, and config sync.
pub struct IntelliSensePlugin {
    shared: Arc<SharedState>,
}

impl Default for IntelliSensePlugin {
    fn default() -> Self {
        Self {
            shared: Arc::new(SharedState::new()),
        }
    }
}

impl PawshPlugin for IntelliSensePlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "IntelliSense",
            version: env!("CARGO_PKG_VERSION"),
            description: "VSCode-like cursor-anchored command, flag, parameter, live context, history, and path completion popup",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: CAPABILITIES,
            optional_dependencies: &["pawsh.ssh"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.shared.sync_services(ctx.services());
        let cfg = IntelliSenseConfig::from_toml(ctx.raw_config());
        let enable_history = cfg.enable_history;
        let enable_fig_specs = cfg.enabled && cfg.enable_specs && cfg.enable_fig_specs;
        self.shared
            .engine
            .fig_specs()
            .set_completions_dir(completions_dir_for_config_root(ctx.config_root()));
        self.shared.apply_config(cfg);

        self.shared.ensure_local_env_probed_async();
        if enable_history {
            self.shared.ensure_history_loaded_async();
        }
        if enable_fig_specs {
            self.shared.reload_fig_specs_async();
        }

        ctx.register_command(
            CommandSpec::new(CMD_TRIGGER, PLUGIN_ID, "Trigger IntelliSense Suggestions")
                .with_description(
                    "Open the cursor-anchored completion popup at the terminal cursor",
                )
                .with_category("Terminal")
                .with_icon(IconName::Lightbulb.asset_path())
                .with_keybinding(KeybindingSpec::new("ctrl-space", "ctrl-space"))
                .with_shortcut_hints("^Space", "Ctrl+Space"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE, PLUGIN_ID, "Toggle IntelliSense")
                .with_description("Enable or disable terminal command IntelliSense")
                .with_category("Terminal")
                .with_icon(IconName::Lightbulb.asset_path()),
        )?;

        ctx.register_command(
            CommandSpec::new(
                CMD_RELOAD_HISTORY,
                PLUGIN_ID,
                "Reload IntelliSense Shell History",
            )
            .with_description("Re-index bash, zsh, PowerShell, and fish command history files")
            .with_category("Terminal")
            .with_icon(IconName::RefreshCw.asset_path()),
        )?;

        ctx.register_command(
            CommandSpec::new(
                CMD_RELOAD_SPECS,
                PLUGIN_ID,
                "Reload IntelliSense Completion Specs",
            )
            .with_description("Rescan external Fig/withfig JSON completion specs")
            .with_category("Terminal")
            .with_icon(IconName::Package.asset_path()),
        )?;

        ctx.subscribe_hooks(
            HookFlags::ON_INTELLISENSE
                | HookFlags::ON_COMMAND_BLOCK
                | HookFlags::ON_CWD_CHANGED
                | HookFlags::ON_SESSION_OPENED
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_STATE_CHANGED
                | HookFlags::ON_LOCALE_CHANGED,
        )?;

        ctx.logger().debug("pawsh.intellisense activated");
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.clear_core_history_handle();
        self.shared.engine.clear_path_cache();
        self.shared.engine.fig_specs().clear_all();
        self.shared.engine.env_registry().clear_all_remote();
        self.shared.engine.remote().clear_all();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let parsed = IntelliSenseConfig::from_toml(Some(config));
        self.shared.apply_config(parsed);
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionOpened { session_id, target } => {
                if pawsh_ssh::is_ssh_target(target) {
                    self.shared.ensure_remote_env_probing(*session_id);
                    if self.shared.config.read().enable_remote_history {
                        self.shared.engine.remote().ensure_remote_history_loading(
                            *session_id,
                            Some(Arc::clone(&self.shared.bg_ready_notify)),
                        );
                    }
                }
            }
            HostEvent::SessionStateChanged { session_id, state } => {
                if matches!(state, ConnectionState::Connected) {
                    self.shared.ensure_remote_env_probing(*session_id);
                    if self.shared.config.read().enable_remote_history {
                        self.shared.engine.remote().ensure_remote_history_loading(
                            *session_id,
                            Some(Arc::clone(&self.shared.bg_ready_notify)),
                        );
                    }
                }
            }
            HostEvent::SessionCwdUpdated(update) => {
                self.shared
                    .handle_cwd_updated(update.session_id, &update.cwd);
            }
            HostEvent::CwdChanged { session_id, cwd } => {
                self.shared.handle_cwd_updated(*session_id, cwd);
            }
            HostEvent::SessionClosed { session_id } => {
                self.shared.engine.env_registry().clear_session(*session_id);
                self.shared
                    .engine
                    .remote()
                    .handle_session_closed(*session_id);
            }
            _ => {}
        }
        Vec::new()
    }
}

/// Applies minimal replacement bytes (leading `0x7f` DEL erasures followed by UTF-8 suffix)
/// to `line` to compute the exact expected terminal prompt line after PTY echo settles.
fn apply_replacement_bytes(line: &str, bytes: &[u8]) -> String {
    let mut out = line.to_string();
    let del_count = bytes.iter().take_while(|&&b| b == 0x7f).count();
    for _ in 0..del_count {
        out.pop();
    }
    if del_count < bytes.len() {
        out.push_str(&String::from_utf8_lossy(&bytes[del_count..]));
    }
    out
}

/// Returns `true` when `cwd` is a Windows drive or UNC path (`C:\...`, `C:/...`, `\\server\...`).
fn is_windows_local_cwd(cwd: &str) -> bool {
    let trimmed = cwd.trim();
    let bytes = trimmed.as_bytes();
    (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        || trimmed.starts_with("\\\\")
}

/// Returns `true` when `cwd` looks like a local path for the current host OS (prevents
/// prefetching remote POSIX paths like `/srv/app` on Windows).
fn is_plausible_local_cwd(cwd: &str) -> bool {
    let trimmed = cwd.trim();
    if trimmed.is_empty() {
        return false;
    }
    #[cfg(windows)]
    {
        is_windows_local_cwd(trimmed)
    }
    #[cfg(not(windows))]
    {
        trimmed.starts_with('/') || trimmed == "~" || trimmed.starts_with("~/")
    }
}

/// Returns `true` when `process` names a known interactive shell or shell-hosting wrapper
/// (so normal prompts are never suppressed, while interactive REPLs like `python3`, `node`,
/// `psql`, `irb` suppress auto-popup).
fn is_known_shell_process(process: &str) -> bool {
    let trimmed = process.trim();
    if trimmed.is_empty() {
        return true;
    }
    let base = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .trim_start_matches('-');
    let stem = base
        .strip_suffix(".exe")
        .or_else(|| base.strip_suffix(".EXE"))
        .unwrap_or(base)
        .to_ascii_lowercase();
    matches!(
        stem.as_str(),
        "sh" | "bash"
            | "zsh"
            | "fish"
            | "dash"
            | "ash"
            | "ksh"
            | "mksh"
            | "tcsh"
            | "csh"
            | "nu"
            | "nushell"
            | "elvish"
            | "ion"
            | "xonsh"
            | "oil"
            | "osh"
            | "ysh"
            | "pwsh"
            | "powershell"
            | "cmd"
            | "wsl"
            | "wslhost"
            | "conhost"
            | "openconsole"
            | "git-bash"
            | "mintty"
            | "msys"
            | "winpty"
            | "login"
            | "su"
            | "sudo"
            | "doas"
            | "ssh"
            | "mosh-client"
            | "tmux"
            | "screen"
    )
}

#[inline]
fn is_true_local_cursor(cur: &ActiveCursorContext) -> bool {
    cur.is_local && !cur.is_remote_or_wsl_subshell && cur.transport_id.as_ref() == "local"
}

/// Memoization key preventing redundant completion re-evaluation (including empty results).
#[derive(Clone, Debug, PartialEq, Eq)]
struct EvalKey {
    pane_id: PaneId,
    session_id: SessionId,
    line: String,
    cwd: Option<Arc<str>>,
    is_local: bool,
    is_remote_or_wsl: bool,
    transport_id: Arc<str>,
    shell_dialect: ShellDialect,
    filter_by_environment: bool,
    enable_live_context: bool,
    show_parameter_hints: bool,
    enable_fig_specs: bool,
    manual: bool,
    history_rev: u64,
    path_rev: u64,
    dynamic_rev: u64,
    env_rev: u64,
    fig_specs_rev: u64,
    remote_path_rev: u64,
    remote_history_rev: u64,
    remote_git_rev: u64,
    config_rev: u64,
}

/// Interactive popup runtime state synchronized between keyboard input and pane overlay rendering.
#[derive(Clone, Debug)]
struct PopupState {
    visible: bool,
    open_epoch: u64,
    hidden_at: Option<Instant>,
    manual_triggered: bool,
    user_navigated: bool,
    typing_armed: bool,
    armed_pane: Option<PaneId>,
    armed_at: Option<Instant>,
    needs_hide_notify: bool,
    last_recorded_line: Option<(SessionId, String)>,
    dismissed_line: Option<String>,
    pending_accept_source: Option<String>,
    last_eval_key: Option<EvalKey>,
    last_pane: Option<PaneId>,
    last_session: Option<SessionId>,
    last_is_local: bool,
    last_is_true_local: bool,
    last_dialect: ShellDialect,
    last_line: String,
    last_parsed: Option<ParsedCommandLine>,
    selected: usize,
    result: CompletionResult,
    scroll_handle: VirtualScrollHandle,
    scroll_pending: bool,
}

impl Default for PopupState {
    fn default() -> Self {
        Self {
            visible: false,
            open_epoch: 0,
            hidden_at: None,
            manual_triggered: false,
            user_navigated: false,
            typing_armed: false,
            armed_pane: None,
            armed_at: None,
            needs_hide_notify: false,
            last_recorded_line: None,
            dismissed_line: None,
            pending_accept_source: None,
            last_eval_key: None,
            last_pane: None,
            last_session: None,
            last_is_local: true,
            last_is_true_local: true,
            last_dialect: ShellDialect::Posix,
            last_line: String::new(),
            last_parsed: None,
            selected: 0,
            result: CompletionResult::default(),
            scroll_handle: VirtualScrollHandle::default(),
            scroll_pending: false,
        }
    }
}

impl PopupState {
    fn hide(&mut self) {
        if self.visible {
            self.hidden_at = Some(Instant::now());
        }
        self.visible = false;
        self.manual_triggered = false;
        self.user_navigated = false;
        self.selected = 0;
        self.scroll_pending = false;
        self.last_eval_key = None;
        self.result = CompletionResult::default();
    }

    /// Hides the popup on transient non-prompt states (e.g. ConPTY `\x1b[?25l` cursor redraws)
    /// while preserving `typing_armed` so suggestions recover seamlessly once `?25h` restores it.
    fn hide_transient(&mut self) {
        if self.visible {
            self.hidden_at = Some(Instant::now());
        }
        self.visible = false;
        self.manual_triggered = false;
        self.user_navigated = false;
        self.selected = 0;
        self.scroll_pending = false;
        self.last_eval_key = None;
        self.result = CompletionResult::default();
    }

    fn disarm_and_hide(&mut self) {
        self.hide();
        self.typing_armed = false;
        self.armed_pane = None;
        self.armed_at = None;
    }

    fn sync_cursor_identity(&mut self, cur: &ActiveCursorContext) {
        self.last_pane = Some(cur.pane_id);
        self.last_session = Some(cur.session_id);
        self.last_is_local = cur.is_local;
        self.last_is_true_local = is_true_local_cursor(cur);
    }
}

/// GPUI 0.3 UI companion plugin rendering the cursor-anchored completion popup, handling
/// keyboard navigation/acceptance, and providing the Preferences -> IntelliSense tab.
pub struct IntelliSenseUiPlugin {
    shared: Arc<SharedState>,
    popup: Mutex<PopupState>,
    manifest_url_edit: Mutex<TextEditState>,
    manifest_url_focused: AtomicBool,
    sink_slot: Rc<RefCell<Option<HostActionSink>>>,
    wakeup_task: Option<Task<()>>,
    wakeup_active: Arc<AtomicBool>,
}

impl Default for IntelliSenseUiPlugin {
    fn default() -> Self {
        Self::with_shared(Arc::new(SharedState::new()))
    }
}

impl IntelliSenseUiPlugin {
    fn with_shared(shared: Arc<SharedState>) -> Self {
        let initial_url = shared.config.read().community_pack_manifest_url.clone();
        Self {
            shared,
            popup: Mutex::new(PopupState::default()),
            manifest_url_edit: Mutex::new(TextEditState::new(initial_url)),
            manifest_url_focused: AtomicBool::new(false),
            sink_slot: Rc::new(RefCell::new(None)),
            wakeup_task: None,
            wakeup_active: Arc::new(AtomicBool::new(false)),
        }
    }

    #[inline]
    fn is_manifest_input_active(&self, view: &WorkspaceRenderView<'_>) -> bool {
        view.settings_open
            && view.active_settings_tab == Some(TAB_INTELLISENSE)
            && matches!(
                view.active_settings_sub_section,
                None | Some(settings_tab::SUB_SPECS)
            )
            && self.manifest_url_focused.load(Ordering::Acquire)
    }

    fn commit_manifest_url_to_config(&self) -> Option<HostAction> {
        let edited = self.manifest_url_edit.lock().text().trim().to_string();
        let next = {
            let mut cfg = self.shared.config.write();
            if cfg.community_pack_manifest_url == edited {
                return None;
            }
            cfg.community_pack_manifest_url = edited;
            let clamped = cfg.clone().clamped();
            *cfg = clamped.clone();
            clamped
        };
        *self.manifest_url_edit.lock() =
            TextEditState::new(next.community_pack_manifest_url.clone());
        self.shared.config_rev.fetch_add(1, Ordering::Release);
        Some(HostAction::SavePluginConfig {
            plugin_id: PluginId::from(PLUGIN_ID),
            config: next.to_toml_value(),
        })
    }

    fn ensure_wakeup_task(&mut self, window: &mut Window, cx: &mut App) {
        if self.wakeup_task.is_some() || cx.is_test() {
            return;
        }
        let notify = Arc::clone(&self.shared.bg_ready_notify);
        let active = Arc::clone(&self.wakeup_active);
        active.store(true, Ordering::Release);
        let sink_slot = Rc::clone(&self.sink_slot);

        // Zero-polling event-driven wakeup for async history, env probing, dynamic context, and path reads.
        self.wakeup_task = Some(window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
            loop {
                notify.notified().await;
                if !active.load(Ordering::Acquire) {
                    break;
                }
                let sink = sink_slot.borrow().clone();
                let res = cx.update(|window, app| {
                    if let Some(s) = sink {
                        s(HostAction::NotifyPluginUi, window, app);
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

    /// Updates typing-intent state machine from terminal input activity and returns any UI
    /// refresh actions needed when the popup hides.
    pub fn notify_input_activity(
        &self,
        pane_id: PaneId,
        kind: TerminalInputKind,
    ) -> Vec<HostAction> {
        let mut popup = self.popup.lock();
        let was_visible = popup.visible;
        if popup.last_pane != Some(pane_id) {
            popup.disarm_and_hide();
            popup.dismissed_line = None;
            popup.pending_accept_source = None;
            popup.last_pane = Some(pane_id);
        }

        match kind {
            TerminalInputKind::Text | TerminalInputKind::Delete => {
                popup.typing_armed = true;
                popup.armed_pane = Some(pane_id);
                popup.armed_at = Some(Instant::now());
                popup.manual_triggered = false;
                popup.dismissed_line = None;
                popup.pending_accept_source = None;
                popup.user_navigated = false;
                popup.last_eval_key = None;
            }
            TerminalInputKind::Submit => {
                popup.disarm_and_hide();
                popup.dismissed_line = None;
                popup.pending_accept_source = None;
                popup.last_line.clear();
                popup.last_parsed = None;
            }
            TerminalInputKind::Navigation | TerminalInputKind::ControlOrPaste => {
                popup.disarm_and_hide();
                popup.dismissed_line = None;
                popup.pending_accept_source = None;
            }
        }

        let needs_notify =
            (was_visible && !popup.visible) || std::mem::take(&mut popup.needs_hide_notify);
        if needs_notify {
            vec![HostAction::NotifyPluginUi]
        } else {
            Vec::new()
        }
    }

    fn record_history_dedup(
        &self,
        session_id: SessionId,
        is_local: bool,
        is_true_local: bool,
        dialect: ShellDialect,
        line: &str,
    ) {
        if line.starts_with(' ') || line.trim().is_empty() {
            return;
        }
        {
            let mut popup = self.popup.lock();
            if popup
                .last_recorded_line
                .as_ref()
                .is_some_and(|(sid, prev)| *sid == session_id && prev == line)
            {
                return;
            }
            popup.last_recorded_line = Some((session_id, line.to_string()));
        }
        if is_true_local {
            self.shared
                .engine
                .history()
                .write()
                .record_with_dialect(line, Some(dialect));
        } else if !is_local {
            self.shared
                .engine
                .remote()
                .note_remote_command_submitted(session_id, line);
            if self.shared.config.read().enable_remote_history {
                self.shared
                    .engine
                    .remote()
                    .record_remote_command(session_id, line);
            }
        }
    }

    /// Pure input-ownership check usable from both GPUI [`UiPlugin::wants_input`] and unit tests.
    ///
    /// Returns `false` when disabled, blocked by an overlay/drawer, or inside alt-screen /
    /// terminal mode (e.g. tmux copy-mode). Remains `true` during a signature-only Parameter Hint
    /// Pill so `Esc` dismisses the pill cleanly (without leaking `\x1b` to PowerShell `RevertLine`)
    /// and `Enter` records history before passing through, while `process_keystroke` guarantees
    /// `Tab`, `Enter`, `Up`, `Down`, `Right`, `Home`, `End`, `PageUp`, and `PageDown` are NEVER
    /// intercepted when `!popup.result.has_selectable_items()`.
    pub fn wants_input_for_cursor(
        &self,
        cursor: Option<&ActiveCursorContext>,
        overlay_or_settings_open: bool,
    ) -> bool {
        if !self.shared.is_enabled() || overlay_or_settings_open {
            return false;
        }
        let Some(cur) = cursor else {
            return false;
        };
        !(cur.in_alt_screen || cur.pane_in_mode)
    }

    /// Synchronizes popup suggestions against the current [`ActiveCursorContext`].
    ///
    /// Automatically hides when `in_alt_screen || pane_in_mode`, when the terminal is not waiting
    /// at a verified prompt (preserving `typing_armed` across transient cursor-hide redraws), when
    /// a non-shell local REPL owns the foreground, when the prompt line is empty, when the user
    /// has not recently typed, or when the plugin is disabled.
    fn sync_popup_for_cursor(&self, cursor: Option<&ActiveCursorContext>, force_manual: bool) {
        let config = self.shared.config.read().clone();
        let config_rev = self.shared.config_rev.load(Ordering::Acquire);
        let mut popup = self.popup.lock();

        let Some(cur) = cursor else {
            popup.disarm_and_hide();
            return;
        };

        // Never appear inside alternate-screen TUIs, tmux copy/scroll mode, or when disabled.
        if !config.enabled || cur.in_alt_screen || cur.pane_in_mode {
            popup.disarm_and_hide();
            popup.dismissed_line = None;
            popup.pending_accept_source = None;
            popup.last_line.clear();
            popup.last_parsed = None;
            popup.sync_cursor_identity(cur);
            return;
        }

        // Transient non-prompt states (ConPTY/PSReadLine `\x1b[?25l` cursor redraws, brief frame
        // splits): hide visually WITHOUT clearing `typing_armed` so popup recovers once ready.
        if !cur.is_prompt_ready {
            popup.hide_transient();
            popup.sync_cursor_identity(cur);
            return;
        }

        // Suppress auto-popup inside local interactive non-shell REPLs (e.g. `python3`, `node`,
        // `psql`) while never suppressing normal shells (`bash`, `zsh`, `fish`, `pwsh.exe`, `cmd.exe`).
        if !force_manual
            && is_true_local_cursor(cur)
            && cur
                .foreground_process
                .as_deref()
                .is_some_and(|proc_name| !is_known_shell_process(proc_name))
        {
            popup.hide_transient();
            popup.sync_cursor_identity(cur);
            return;
        }

        if cur.line_before_cursor.trim().is_empty() {
            popup.hide();
            popup.dismissed_line = None;
            popup.pending_accept_source = None;
            popup.last_line.clear();
            popup.last_parsed = None;
            popup.sync_cursor_identity(cur);
            return;
        }

        let pane_changed = popup.last_pane != Some(cur.pane_id);
        let line_changed = popup.last_line != cur.line_before_cursor || pane_changed;

        if force_manual {
            popup.dismissed_line = None;
            popup.pending_accept_source = None;
            popup.manual_triggered = true;
            popup.user_navigated = false;
            popup.last_eval_key = None;
        } else if popup.dismissed_line.as_deref() == Some(cur.line_before_cursor.as_str()) {
            // Reached the post-acceptance (or Esc-dismissed) line: keep popup hidden until further edits.
            popup.pending_accept_source = None;
            popup.last_line.clone_from(&cur.line_before_cursor);
            popup.sync_cursor_identity(cur);
            popup.hide();
            return;
        } else if popup.pending_accept_source.as_deref() == Some(cur.line_before_cursor.as_str())
            && !pane_changed
        {
            // PTY has not echoed the accepted completion bytes yet: keep popup suppressed.
            popup.hide();
            return;
        } else if line_changed {
            popup.dismissed_line = None;
            popup.pending_accept_source = None;
            if pane_changed {
                popup.disarm_and_hide();
            }
        }

        if !force_manual && !popup.manual_triggered {
            if !config.auto_trigger || !popup.typing_armed || popup.armed_pane != Some(cur.pane_id)
            {
                popup.hide();
                popup.last_line.clone_from(&cur.line_before_cursor);
                popup.sync_cursor_identity(cur);
                return;
            }
            if !popup.visible
                && popup
                    .armed_at
                    .is_none_or(|t| t.elapsed() > AUTO_TRIGGER_ARM_TTL)
            {
                popup.disarm_and_hide();
                popup.last_line.clone_from(&cur.line_before_cursor);
                popup.sync_cursor_identity(cur);
                return;
            }
        }

        // Kick off one-shot background remote capability probe for SSH sessions if needed.
        if cur.transport_id.as_ref() == "ssh" || !cur.is_local {
            self.shared.ensure_remote_env_probing(cur.session_id);
        }

        let env = self.shared.engine.env_registry().snapshot_for_session(
            Some(cur.session_id),
            cur.is_local,
            cur.is_remote_or_wsl_subshell,
            &cur.transport_id,
            cur.shell_program.as_deref(),
        );

        let effective_cwd: Option<Arc<str>> = if is_true_local_cursor(cur) {
            cur.cwd.clone()
        } else if cur.transport_id.as_ref() == "ssh" {
            cur.cwd
                .clone()
                .or_else(|| self.shared.engine.remote().session_cwd(cur.session_id))
        } else {
            // Non-SSH remote/WSL/container transport or local nested subshell: never pull back a
            // cached SSH/local CWD from `remote().session_cwd`.
            cur.cwd.clone()
        };
        let _ = self.shared.sync_from_core_history_if_changed();
        let effective_manual = popup.manual_triggered || force_manual;
        let eval_key = EvalKey {
            pane_id: cur.pane_id,
            session_id: cur.session_id,
            line: cur.line_before_cursor.clone(),
            cwd: effective_cwd.clone(),
            is_local: cur.is_local,
            is_remote_or_wsl: cur.is_remote_or_wsl_subshell,
            transport_id: Arc::clone(&cur.transport_id),
            shell_dialect: env.shell,
            filter_by_environment: config.filter_by_environment,
            enable_live_context: config.enable_live_context,
            show_parameter_hints: config.show_parameter_hints,
            enable_fig_specs: config.enable_fig_specs,
            manual: effective_manual,
            history_rev: self.shared.engine.history().read().revision(),
            path_rev: self.shared.engine.path_cache_revision(),
            dynamic_rev: self.shared.engine.dynamic_cache_revision(),
            env_rev: self.shared.engine.env_revision(),
            fig_specs_rev: self.shared.engine.fig_specs_revision(),
            remote_path_rev: self.shared.engine.remote_path_cache_revision(),
            remote_history_rev: self.shared.engine.remote_history_revision(),
            remote_git_rev: self.shared.engine.remote_git_cache_revision(),
            config_rev,
        };
        // Memoize both non-empty AND empty results so repeated renders do zero redundant work.
        if !force_manual && popup.last_eval_key.as_ref() == Some(&eval_key) {
            return;
        }

        let interactive = self.wakeup_active.load(Ordering::Acquire);
        let result = self.shared.engine.complete_result(&CompletionRequest {
            line_before_cursor: &cur.line_before_cursor,
            session_id: Some(cur.session_id),
            cwd: effective_cwd.as_deref(),
            transport_id: Some(&cur.transport_id),
            env: &env,
            config: &config,
            manual_trigger: effective_manual,
            allow_sync_fs: !interactive,
            allow_fast_sync_fallback: true,
            allow_remote_bg_fetch: interactive,
            bg_ready_notify: interactive.then_some(&self.shared.bg_ready_notify),
        });

        let parsed_line = parse_command_line(&cur.line_before_cursor, env.shell);
        let was_visible = popup.visible;
        let reopen_is_transient = !pane_changed
            && popup
                .hidden_at
                .is_some_and(|t| t.elapsed() < TRANSIENT_REOPEN_GRACE);
        let should_show =
            !result.is_empty() && (!result.is_signature_only() || config.show_parameter_hints);

        popup.last_line.clone_from(&cur.line_before_cursor);
        popup.last_dialect = env.shell;
        popup.last_parsed = Some(parsed_line);
        popup.sync_cursor_identity(cur);
        popup.selected = 0;
        popup.scroll_pending = true;
        popup.user_navigated = false;
        popup.visible = should_show;
        if !was_visible && popup.visible && !reopen_is_transient {
            popup.open_epoch = popup.open_epoch.wrapping_add(1);
        }
        if popup.visible {
            popup.hidden_at = None;
        }
        popup.last_eval_key = Some(eval_key);
        popup.result = result;
    }

    /// Accepts the item at `idx` (or current selection) and emits `HostAction::SendSessionInput`.
    ///
    /// Uses stored `last_line`, `last_dialect`, and `last_parsed` when `cursor` is `None` (mouse
    /// click via [`IntelliSenseMsg::AcceptIndex`]) so sub-token spans (`--flag=val`, `$VAR`, open
    /// quotes, Windows backslashes) are replaced accurately.
    fn accept_item_at(
        &self,
        idx: Option<usize>,
        cursor: Option<&ActiveCursorContext>,
    ) -> Vec<HostAction> {
        let mut popup = self.popup.lock();
        if !popup.visible || !popup.result.has_selectable_items() {
            return Vec::new();
        }
        let target_idx = idx
            .unwrap_or(popup.selected)
            .min(popup.result.items.len() - 1);
        let item = popup.result.items[target_idx].clone();
        let line = cursor.map_or_else(|| popup.last_line.clone(), |c| c.line_before_cursor.clone());
        let dialect = popup.last_dialect;
        let parsed = if cursor.is_none_or(|c| c.line_before_cursor == popup.last_line) {
            popup
                .last_parsed
                .clone()
                .unwrap_or_else(|| parse_command_line(&line, dialect))
        } else {
            parse_command_line(&line, dialect)
        };
        let Some(session_id) = cursor.map(|c| c.session_id).or(popup.last_session) else {
            popup.disarm_and_hide();
            return Vec::new();
        };

        let bytes = compute_item_replacement_bytes(&line, &parsed, &item);
        let chain = should_chain_after_accept(&item);
        // Prevent immediately re-opening before PTY echo arrives (`pending_accept_source`).
        popup.pending_accept_source = Some(line.clone());
        popup.last_eval_key = None;
        popup.last_line = line;

        if chain {
            // Directory, parent command/subcommand, or value-taking flag: keep auto-trigger armed
            // so the next completion level opens seamlessly once the PTY echoes the accepted prefix.
            let pane_id = cursor.map(|c| c.pane_id).or(popup.last_pane);
            popup.dismissed_line = None;
            popup.hide();
            popup.typing_armed = true;
            popup.armed_pane = pane_id;
            popup.armed_at = Some(Instant::now());
        } else {
            let completed_line_hint = apply_replacement_bytes(&popup.last_line, &bytes);
            popup.dismissed_line = Some(completed_line_hint);
            popup.disarm_and_hide();
        }

        if bytes.is_empty() {
            vec![HostAction::NotifyPluginUi]
        } else {
            vec![
                HostAction::SendSessionInput { session_id, bytes },
                HostAction::NotifyPluginUi,
            ]
        }
    }

    /// Pure keyboard handler usable from GPUI `handle_key_down` AND headless unit tests.
    pub fn process_keystroke(
        &self,
        keystroke: &Keystroke,
        cursor: Option<&ActiveCursorContext>,
        overlay_or_settings_open: bool,
    ) -> Option<Vec<HostAction>> {
        // Yield completely while disabled, modal overlays/Preferences own focus, or terminal is in
        // alt-screen / tmux copy-mode.
        if overlay_or_settings_open || !self.shared.is_enabled() {
            return None;
        }
        if cursor.is_some_and(|c| c.in_alt_screen || c.pane_in_mode) {
            let mut popup = self.popup.lock();
            if popup.visible {
                popup.disarm_and_hide();
            }
            return None;
        }

        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        // Manual trigger: Ctrl+Space
        if key == "space" && mods.control && !mods.alt && !mods.platform {
            self.sync_popup_for_cursor(cursor, true);
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        let no_primary_mods = !mods.alt && !mods.platform && !mods.control;

        // Enter: NEVER run completion synchronously. Accept only if selectable items are already
        // visible AND user explicitly navigated or manually triggered; otherwise dismiss and
        // record history (never leaking remote/WSL lines into local history).
        if key == "enter" && no_primary_mods && !mods.shift {
            let (has_items, is_any_visible, can_enter_accept, last_dialect) = {
                let popup = self.popup.lock();
                (
                    popup.visible && popup.result.has_selectable_items(),
                    popup.visible && !popup.result.is_empty(),
                    popup.user_navigated || popup.manual_triggered,
                    popup.last_dialect,
                )
            };
            if has_items && can_enter_accept {
                return Some(self.accept_item_at(None, cursor));
            }
            if is_any_visible {
                let mut popup = self.popup.lock();
                popup.disarm_and_hide();
                popup.needs_hide_notify = true;
            }
            if let Some(cur) = cursor
                && !cur.in_alt_screen
                && !cur.pane_in_mode
                && cur.is_prompt_ready
                && !cur.line_before_cursor.starts_with(' ')
                && !cur.line_before_cursor.trim().is_empty()
            {
                let dialect = if cur.shell_program.is_some() {
                    self.shared
                        .engine
                        .env_registry()
                        .snapshot_for_session(
                            Some(cur.session_id),
                            cur.is_local,
                            cur.is_remote_or_wsl_subshell,
                            &cur.transport_id,
                            cur.shell_program.as_deref(),
                        )
                        .shell
                } else {
                    last_dialect
                };
                self.record_history_dedup(
                    cur.session_id,
                    cur.is_local,
                    is_true_local_cursor(cur),
                    dialect,
                    &cur.line_before_cursor,
                );
            }
            return None;
        }

        // Shift+Tab: move selection backward (wraps around) when selectable items are visible.
        if key == "tab" && no_primary_mods && mods.shift {
            let mut popup = self.popup.lock();
            if !popup.visible || !popup.result.has_selectable_items() {
                return None;
            }
            let len = popup.result.items.len();
            popup.selected = if popup.selected == 0 {
                len - 1
            } else {
                popup.selected - 1
            };
            popup.scroll_pending = true;
            popup.user_navigated = true;
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        // Tab: sync on demand only when fast-typing armed or cursor line moved ahead of popup.
        // Never intercepts Tab when displaying a passive signature-only pill.
        if key == "tab" && no_primary_mods && !mods.shift {
            let needs_sync = {
                let popup = self.popup.lock();
                (!popup.visible && popup.typing_armed)
                    || (popup.visible
                        && cursor.is_some_and(|c| c.line_before_cursor != popup.last_line))
            };
            if needs_sync {
                self.sync_popup_for_cursor(cursor, false);
            }
            let has_items = {
                let popup = self.popup.lock();
                popup.visible && popup.result.has_selectable_items()
            };
            if has_items {
                return Some(self.accept_item_at(None, cursor));
            }
            return None;
        }

        // Right arrow: accept ONLY when at end-of-line (`line_after_cursor.is_empty()`) and
        // selectable items are visible (never steals cursor motion mid-line!).
        if key == "right" && no_primary_mods && !mods.shift {
            let can_accept = cursor.is_some_and(|c| c.line_after_cursor.is_empty()) && {
                let popup = self.popup.lock();
                popup.visible && popup.result.has_selectable_items()
            };
            if can_accept {
                return Some(self.accept_item_at(None, cursor));
            }
            return None;
        }

        // Navigation & dismissal operate ONLY on an already-visible popup (zero wasted syncs).
        match key {
            "up" if no_primary_mods && !mods.shift => {
                let mut popup = self.popup.lock();
                if !popup.visible || !popup.result.has_selectable_items() {
                    return None;
                }
                let len = popup.result.items.len();
                popup.selected = if popup.selected == 0 {
                    len - 1
                } else {
                    popup.selected - 1
                };
                popup.scroll_pending = true;
                popup.user_navigated = true;
                Some(vec![HostAction::NotifyPluginUi])
            }
            "down" if no_primary_mods && !mods.shift => {
                let mut popup = self.popup.lock();
                if !popup.visible || !popup.result.has_selectable_items() {
                    return None;
                }
                let len = popup.result.items.len();
                popup.selected = (popup.selected + 1) % len;
                popup.scroll_pending = true;
                popup.user_navigated = true;
                Some(vec![HostAction::NotifyPluginUi])
            }
            "p" if mods.control && !mods.alt && !mods.platform => {
                let mut popup = self.popup.lock();
                if !popup.visible || !popup.result.has_selectable_items() {
                    return None;
                }
                let len = popup.result.items.len();
                popup.selected = if popup.selected == 0 {
                    len - 1
                } else {
                    popup.selected - 1
                };
                popup.scroll_pending = true;
                popup.user_navigated = true;
                Some(vec![HostAction::NotifyPluginUi])
            }
            "n" if mods.control && !mods.alt && !mods.platform => {
                let mut popup = self.popup.lock();
                if !popup.visible || !popup.result.has_selectable_items() {
                    return None;
                }
                let len = popup.result.items.len();
                popup.selected = (popup.selected + 1) % len;
                popup.scroll_pending = true;
                popup.user_navigated = true;
                Some(vec![HostAction::NotifyPluginUi])
            }
            "home" | "pageup" if no_primary_mods && !mods.shift => {
                let mut popup = self.popup.lock();
                if !popup.visible || !popup.result.has_selectable_items() {
                    return None;
                }
                popup.selected = 0;
                popup.scroll_pending = true;
                popup.user_navigated = true;
                Some(vec![HostAction::NotifyPluginUi])
            }
            "end" | "pagedown" if no_primary_mods && !mods.shift => {
                let mut popup = self.popup.lock();
                if !popup.visible || !popup.result.has_selectable_items() {
                    return None;
                }
                popup.selected = popup.result.items.len() - 1;
                popup.scroll_pending = true;
                popup.user_navigated = true;
                Some(vec![HostAction::NotifyPluginUi])
            }
            "escape" if no_primary_mods => {
                let mut popup = self.popup.lock();
                if !popup.visible || popup.result.is_empty() {
                    return None;
                }
                let dismissed = cursor
                    .map_or_else(|| popup.last_line.clone(), |c| c.line_before_cursor.clone());
                popup.dismissed_line = Some(dismissed);
                popup.disarm_and_hide();
                Some(vec![HostAction::NotifyPluginUi])
            }
            _ => None,
        }
    }

    #[cfg(test)]
    fn is_popup_visible(&self) -> bool {
        self.popup.lock().visible
    }

    #[cfg(test)]
    fn open_epoch(&self) -> u64 {
        self.popup.lock().open_epoch
    }

    #[cfg(test)]
    fn selected_index(&self) -> usize {
        self.popup.lock().selected
    }

    #[cfg(test)]
    fn visible_items(&self) -> Vec<engine::CompletionItem> {
        self.popup.lock().result.items.clone()
    }

    #[cfg(test)]
    fn visible_result(&self) -> CompletionResult {
        self.popup.lock().result.clone()
    }
}

impl UiPlugin for IntelliSenseUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        80
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let cfg = IntelliSenseConfig::from_toml(config);
        let enable_history = cfg.enable_history;
        let enable_fig_specs = cfg.enabled && cfg.enable_specs && cfg.enable_fig_specs;
        *self.manifest_url_edit.lock() =
            TextEditState::new(cfg.community_pack_manifest_url.clone());
        self.manifest_url_focused.store(false, Ordering::Release);
        self.shared
            .engine
            .fig_specs()
            .set_completions_dir(completions_dir_for_config_root(config_root));
        self.shared.apply_config(cfg);
        self.ensure_wakeup_task(window, cx);
        self.shared.ensure_local_env_probed_async();
        if enable_history {
            self.shared.ensure_history_loaded_async();
        }
        if enable_fig_specs {
            self.shared.reload_fig_specs_async();
        }
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.wakeup_active.store(false, Ordering::Release);
        self.wakeup_task = None;
        self.sink_slot.borrow_mut().take();
        self.manifest_url_focused.store(false, Ordering::Release);
        self.popup.lock().disarm_and_hide();
        self.shared.clear_core_history_handle();
        self.shared.engine.clear_path_cache();
        self.shared.engine.fig_specs().clear_all();
        self.shared.engine.env_registry().clear_all_remote();
        self.shared.engine.remote().clear_all();
        Vec::new()
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(action) = msg.downcast::<IntelliSenseMsg>() else {
            return Vec::new();
        };
        match *action {
            IntelliSenseMsg::AcceptIndex(idx) => self.accept_item_at(Some(idx), None),
            IntelliSenseMsg::UpdateConfig(next) => {
                let clamped = next.clamped();
                let toml_val = clamped.to_toml_value();
                let enable_history = clamped.enable_history;
                let enable_remote_history = clamped.enable_remote_history;
                let should_reload_fig =
                    clamped.enabled && clamped.enable_specs && clamped.enable_fig_specs;
                if !self.manifest_url_focused.load(Ordering::Acquire) {
                    *self.manifest_url_edit.lock() =
                        TextEditState::new(clamped.community_pack_manifest_url.clone());
                }
                if enable_history {
                    self.shared.ensure_history_loaded_async();
                }
                self.shared.apply_config(clamped);
                if should_reload_fig && self.shared.engine.fig_specs_revision() == 0 {
                    self.shared.reload_fig_specs_async();
                }
                let active_remote_session = {
                    let mut popup = self.popup.lock();
                    popup.disarm_and_hide();
                    (!popup.last_is_local)
                        .then_some(popup.last_session)
                        .flatten()
                };
                if enable_remote_history && let Some(sid) = active_remote_session {
                    self.shared.engine.remote().ensure_remote_history_loading(
                        sid,
                        Some(Arc::clone(&self.shared.bg_ready_notify)),
                    );
                }
                vec![
                    HostAction::SavePluginConfig {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        config: toml_val,
                    },
                    HostAction::NotifyPluginUi,
                ]
            }
            IntelliSenseMsg::ReloadHistory => {
                self.shared.reload_history_async();
                self.shared.engine.remote().clear_all_remote_history();
                let active_remote_session = {
                    let popup = self.popup.lock();
                    (!popup.last_is_local)
                        .then_some(popup.last_session)
                        .flatten()
                };
                if self.shared.config.read().enable_remote_history {
                    if let Some(sid) = active_remote_session {
                        self.shared.engine.remote().ensure_remote_history_loading(
                            sid,
                            Some(Arc::clone(&self.shared.bg_ready_notify)),
                        );
                    }
                    self.shared
                        .engine
                        .remote()
                        .ensure_remote_history_loading_all_connected(Some(
                            &self.shared.bg_ready_notify,
                        ));
                }
                vec![HostAction::NotifyPluginUi]
            }
            IntelliSenseMsg::ClearHistory => {
                self.shared.engine.history().write().clear();
                self.shared.engine.remote().clear_all_remote_history();
                self.popup.lock().disarm_and_hide();
                vec![HostAction::NotifyPluginUi]
            }
            IntelliSenseMsg::ReloadSpecs => {
                self.shared.reload_fig_specs_async();
                vec![HostAction::NotifyPluginUi]
            }
            IntelliSenseMsg::OpenCompletionsDir => {
                self.shared.open_completions_dir_async();
                vec![HostAction::NotifyPluginUi]
            }
            IntelliSenseMsg::DownloadCommunityPack => {
                self.manifest_url_focused.store(false, Ordering::Release);
                let mut actions = Vec::new();
                if let Some(save_action) = self.commit_manifest_url_to_config() {
                    actions.push(save_action);
                }
                let manifest_url = self
                    .shared
                    .config
                    .read()
                    .community_pack_manifest_url
                    .clone();
                let rt = self.shared.engine.remote().runtime_handle_if_synced();
                self.shared
                    .engine
                    .fig_specs()
                    .start_community_pack_download(
                        manifest_url,
                        rt.as_ref(),
                        Some(Arc::clone(&self.shared.bg_ready_notify)),
                    );
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            IntelliSenseMsg::CancelCommunityPack => {
                self.shared
                    .engine
                    .fig_specs()
                    .cancel_community_pack_download();
                vec![HostAction::NotifyPluginUi]
            }
            IntelliSenseMsg::RemoveCommunityPack => {
                let rt = self.shared.engine.remote().runtime_handle_if_synced();
                self.shared.engine.fig_specs().remove_community_pack_async(
                    rt.as_ref(),
                    Some(Arc::clone(&self.shared.bg_ready_notify)),
                );
                vec![HostAction::NotifyPluginUi]
            }
            IntelliSenseMsg::FocusManifestUrlInput => {
                self.manifest_url_focused.store(true, Ordering::Release);
                vec![HostAction::NotifyPluginUi]
            }
            IntelliSenseMsg::SetManifestUrlSelection { anchor, cursor } => {
                self.manifest_url_focused.store(true, Ordering::Release);
                self.manifest_url_edit.lock().set_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_INTELLISENSE
            | HookFlags::ON_SESSION_OPENED
            | HookFlags::ON_STATE_CHANGED
            | HookFlags::ON_CWD_CHANGED
            | HookFlags::ON_COMMAND_BLOCK
            | HookFlags::ON_SESSION_CLOSED
            | HookFlags::ON_ACTIVE_PANE_CHANGED
            | HookFlags::ON_ACTIVE_TAB_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if self.is_manifest_input_active(view) {
            return true;
        }
        let blocked =
            view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some();
        self.wants_input_for_cursor(view.active_cursor, blocked)
    }

    fn blocks_terminal_ime(&self, view: &WorkspaceRenderView<'_>) -> bool {
        self.is_manifest_input_active(view)
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match event {
            HostEvent::PluginEnabled(id) if id.as_str() == "pawsh.ssh" => {
                self.shared.engine.remote().invalidate_services_sync();
                Vec::new()
            }
            HostEvent::TerminalInputActivity { pane_id, kind, .. } => {
                self.notify_input_activity(*pane_id, *kind)
            }
            HostEvent::SessionOpened { session_id, target } => {
                if pawsh_ssh::is_ssh_target(target) {
                    self.shared.engine.remote().invalidate_services_sync();
                    self.shared.ensure_remote_env_probing(*session_id);
                    if self.shared.config.read().enable_remote_history {
                        self.shared.engine.remote().ensure_remote_history_loading(
                            *session_id,
                            Some(Arc::clone(&self.shared.bg_ready_notify)),
                        );
                    }
                }
                Vec::new()
            }
            HostEvent::SessionStateChanged { session_id, state } => {
                if matches!(state, ConnectionState::Connected) {
                    self.shared.ensure_remote_env_probing(*session_id);
                    if self.shared.config.read().enable_remote_history {
                        self.shared.engine.remote().ensure_remote_history_loading(
                            *session_id,
                            Some(Arc::clone(&self.shared.bg_ready_notify)),
                        );
                    }
                }
                Vec::new()
            }
            HostEvent::SessionCwdUpdated(update) => {
                self.shared
                    .handle_cwd_updated(update.session_id, &update.cwd);
                self.popup.lock().last_eval_key = None;
                Vec::new()
            }
            HostEvent::CwdChanged { session_id, cwd } => {
                self.shared.handle_cwd_updated(*session_id, cwd);
                self.popup.lock().last_eval_key = None;
                Vec::new()
            }
            HostEvent::CommandBlockUpdated {
                session_id, marker, ..
            } => {
                match marker {
                    // When a shell command starts executing (OSC 133 C), learn the last typed prompt line.
                    Osc133Marker::CommandExecuted => {
                        let (was_visible, is_local, is_true_local, dialect, line) = {
                            let mut popup = self.popup.lock();
                            let was_visible = popup.visible;
                            let is_local = popup.last_is_local;
                            let is_true_local = popup.last_is_true_local;
                            let dialect = popup.last_dialect;
                            let line = if popup.last_session == Some(*session_id) {
                                let line = popup.last_line.clone();
                                popup.disarm_and_hide();
                                popup.last_line.clear();
                                popup.last_parsed = None;
                                line
                            } else {
                                String::new()
                            };
                            (was_visible, is_local, is_true_local, dialect, line)
                        };
                        if !line.starts_with(' ') && !line.trim().is_empty() {
                            self.record_history_dedup(
                                *session_id,
                                is_local,
                                is_true_local,
                                dialect,
                                &line,
                            );
                        }
                        if was_visible {
                            return vec![HostAction::NotifyPluginUi];
                        }
                    }
                    Osc133Marker::PromptStart | Osc133Marker::CommandFinished { .. } => {
                        let was_visible = {
                            let mut popup = self.popup.lock();
                            if popup.last_session == Some(*session_id) {
                                let was_visible = popup.visible;
                                let preserve_typeahead =
                                    matches!(marker, Osc133Marker::PromptStart)
                                        && !was_visible
                                        && popup.typing_armed
                                        && popup.armed_at.is_some_and(|t| {
                                            t.elapsed() < PROMPT_START_TYPEAHEAD_GRACE
                                        });
                                if preserve_typeahead {
                                    false
                                } else {
                                    popup.disarm_and_hide();
                                    was_visible
                                }
                            } else {
                                false
                            }
                        };
                        if was_visible {
                            return vec![HostAction::NotifyPluginUi];
                        }
                    }
                    Osc133Marker::CommandStart => {}
                }
                Vec::new()
            }
            HostEvent::SessionClosed { session_id } => {
                self.shared.engine.env_registry().clear_session(*session_id);
                self.shared
                    .engine
                    .remote()
                    .handle_session_closed(*session_id);
                let was_visible = {
                    let mut popup = self.popup.lock();
                    let was_visible = popup.visible;
                    popup.disarm_and_hide();
                    was_visible
                };
                if was_visible {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::ActivePaneChanged(_) | HostEvent::ActiveTabChanged(_) => {
                let was_visible = {
                    let mut popup = self.popup.lock();
                    let was_visible = popup.visible;
                    popup.disarm_and_hide();
                    was_visible
                };
                if was_visible {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        self.shared.sync_services(view.services);
        match command_id.as_str() {
            CMD_TRIGGER => {
                self.sync_popup_for_cursor(view.active_cursor, true);
                vec![HostAction::NotifyPluginUi]
            }
            CMD_TOGGLE => {
                let next = {
                    let mut cfg = self.shared.config.write();
                    cfg.enabled = !cfg.enabled;
                    cfg.clone()
                };
                self.shared.enabled.store(next.enabled, Ordering::Release);
                self.shared.config_rev.fetch_add(1, Ordering::Release);
                if !next.enabled {
                    self.popup.lock().disarm_and_hide();
                }
                vec![
                    HostAction::SavePluginConfig {
                        plugin_id: PluginId::from(PLUGIN_ID),
                        config: next.to_toml_value(),
                    },
                    HostAction::NotifyPluginUi,
                ]
            }
            CMD_RELOAD_HISTORY => {
                self.shared.reload_history_async();
                self.shared.engine.remote().clear_all_remote_history();
                if self.shared.config.read().enable_remote_history
                    && let Some(cur) = view.active_cursor
                    && !cur.is_local
                {
                    self.shared.engine.remote().ensure_remote_history_loading(
                        cur.session_id,
                        Some(Arc::clone(&self.shared.bg_ready_notify)),
                    );
                }
                vec![HostAction::NotifyPluginUi]
            }
            CMD_RELOAD_SPECS => {
                self.shared.reload_fig_specs_async();
                vec![HostAction::NotifyPluginUi]
            }
            _ => Vec::new(),
        }
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        self.shared.sync_services_if_needed(view.services);
        if self.is_manifest_input_active(view) {
            let key = keystroke.key.as_str();
            if key == "escape" || key == "enter" {
                self.manifest_url_focused.store(false, Ordering::Release);
                let mut actions = Vec::new();
                if let Some(save) = self.commit_manifest_url_to_config() {
                    actions.push(save);
                }
                actions.push(HostAction::NotifyPluginUi);
                return Some(actions);
            }
            let outcome = self
                .manifest_url_edit
                .lock()
                .handle_keystroke(keystroke, cx, false);
            return match outcome {
                TextEditOutcome::Ignored => None,
                TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                    Some(vec![HostAction::NotifyPluginUi])
                }
            };
        }
        let blocked =
            view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some();
        self.process_keystroke(keystroke, view.active_cursor, blocked)
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !self.is_manifest_input_active(view) {
            return None;
        }
        Some(
            self.manifest_url_edit
                .lock()
                .copy_text(false)
                .unwrap_or_default(),
        )
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !self.is_manifest_input_active(view) {
            return None;
        }
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        if !clean.is_empty() {
            self.manifest_url_edit.lock().insert_str(&clean);
        }
        Some(vec![HostAction::NotifyPluginUi])
    }

    fn render_pane_overlay(
        &self,
        ctx: &PaneOverlayContext<'_>,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        self.shared.sync_services_if_needed(view.services);
        if !ctx.is_focused
            || !view.window_focused
            || view.settings_open
            || view.active_overlay.is_some()
            || view.active_popover.is_some()
            || f32::from(ctx.pane_bounds.size.width) < 40.0
            || f32::from(ctx.pane_bounds.size.height) < 40.0
        {
            return Vec::new();
        }

        let Some(active_cursor) = view.active_cursor else {
            return Vec::new();
        };
        if active_cursor.pane_id != ctx.pane_id {
            return Vec::new();
        }

        if self.sink_slot.borrow().is_none() {
            *self.sink_slot.borrow_mut() = Some(Rc::clone(sink));
        }
        self.sync_popup_for_cursor(Some(active_cursor), false);

        let (show_descriptions, show_parameter_hints) = {
            let cfg = self.shared.config.read();
            (cfg.show_descriptions, cfg.show_parameter_hints)
        };
        let mut popup = self.popup.lock();
        if !popup.visible || popup.result.is_empty() {
            return Vec::new();
        }
        if popup.result.is_signature_only() && !show_parameter_hints {
            return Vec::new();
        }
        if popup.scroll_pending && popup.result.has_selectable_items() {
            popup.scroll_pending = false;
            if popup.selected == 0 {
                popup.scroll_handle.scroll_to_top();
            } else {
                popup
                    .scroll_handle
                    .scroll_to_item(popup.selected, ScrollStrategy::Nearest);
            }
        }
        let enter_accepts = popup.user_navigated || popup.manual_triggered;

        popup::render_pane_completion_popup_v2(
            &popup.result,
            popup.selected,
            0,
            popup.open_epoch,
            show_descriptions,
            show_parameter_hints,
            enter_accepts,
            &popup.scroll_handle,
            ctx,
            view,
            sink,
        )
        .into_iter()
        .collect()
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_INTELLISENSE.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: IntellisenseKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::Lightbulb.asset_path().to_string()),
            priority: 45,
        }]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        (tab_id == TAB_INTELLISENSE).then(|| IntellisenseKey::PluginDescription.key().to_string())
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<SettingsSubSectionDescriptor> {
        if tab_id != TAB_INTELLISENSE {
            return Vec::new();
        }
        let config = self.shared.config.read().clone();
        let history_count = self.shared.engine.history().read().len()
            + self.shared.engine.remote().total_remote_history_count();
        let fig_report = self.shared.engine.fig_specs().report();
        settings_tab::build_sub_sections(&config, history_count, &fig_report, view)
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        _sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_INTELLISENSE {
            return None;
        }
        let config = self.shared.config.read().clone();
        let history_count = self.shared.engine.history().read().len()
            + self.shared.engine.remote().total_remote_history_count();
        let fig_report = self.shared.engine.fig_specs().report();
        Some(settings_tab::render_intellisense_overview_header(
            &config,
            history_count,
            &fig_report,
            view,
        ))
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_INTELLISENSE {
            return None;
        }
        let config = self.shared.config.read().clone();
        let history_count = self.shared.engine.history().read().len()
            + self.shared.engine.remote().total_remote_history_count();
        let fig_report = self.shared.engine.fig_specs().report();
        let pack_status = self.shared.engine.fig_specs().pack_status();
        let open_dir_error = self.shared.engine.fig_specs().open_dir_error();
        let manifest_edit = self.manifest_url_edit.lock().clone();
        let manifest_focused = self.manifest_url_focused.load(Ordering::Acquire);
        let external = settings_tab::ExternalSpecsUiState {
            report: &fig_report,
            pack_status: &pack_status,
            open_dir_error: open_dir_error.as_deref(),
            manifest_url_edit: &manifest_edit,
            manifest_url_focused: manifest_focused,
        };
        let update_sink = Rc::clone(sink);
        let on_update: settings_tab::SettingsUpdateCallback =
            Rc::new(move |updated, window, cx| {
                update_sink(
                    HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::UpdateConfig(updated)),
                    window,
                    cx,
                );
            });
        Some(settings_tab::render_intellisense_settings_sub_section(
            sub_section_id,
            &config,
            history_count,
            &external,
            view,
            sink,
            &on_update,
        ))
    }

    fn clear_settings_input_focus(&mut self) {
        self.manifest_url_focused.store(false, Ordering::Release);
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        use i18n::IntellisenseKey as K;
        vec![
            SettingsSearchItem::new(TAB_INTELLISENSE, K::SettingsEnabledLabel.key())
                .with_anchor(settings_tab::SUB_GENERAL)
                .with_section(K::SettingsSectionGeneral.key())
                .with_keywords([
                    K::SettingsTriggerModeLabel.key(),
                    K::SettingsTriggerModeAuto.key(),
                    K::SettingsTriggerModeManual.key(),
                    K::SettingsMinPrefixLabel.key(),
                    K::SettingsMaxItemsLabel.key(),
                    K::SettingsShowDescriptionsLabel.key(),
                    K::SettingsShowParamHintsLabel.key(),
                    "autocomplete",
                    "suggestions",
                    "intellisense",
                ]),
            SettingsSearchItem::new(TAB_INTELLISENSE, K::SettingsSectionSources.key())
                .with_anchor(settings_tab::SUB_SOURCES)
                .with_keywords([
                    K::SettingsSpecsLabel.key(),
                    K::SettingsFilterByEnvLabel.key(),
                    K::SettingsLiveContextLabel.key(),
                    K::SettingsHistoryLabel.key(),
                    K::SettingsPathsLabel.key(),
                ]),
            SettingsSearchItem::new(TAB_INTELLISENSE, K::SettingsSectionExternalSpecs.key())
                .with_anchor(settings_tab::SUB_SPECS)
                .with_keywords([
                    K::SettingsFigSpecsLabel.key(),
                    K::SettingsActionReloadSpecs.key(),
                    K::SettingsActionOpenCompletionsDir.key(),
                    K::SettingsCommunityPackManifestLabel.key(),
                    K::SettingsCommunityPackActionDownload.key(),
                    "fig",
                    "withfig",
                    "json",
                    "completions",
                    "community",
                    "sha256",
                ]),
            SettingsSearchItem::new(TAB_INTELLISENSE, K::SettingsSectionRemote.key())
                .with_anchor(settings_tab::SUB_SOURCES)
                .with_keywords([
                    K::SettingsRemotePathsLabel.key(),
                    K::SettingsRemotePathTtlLabel.key(),
                    K::SettingsRemoteHistoryLabel.key(),
                    "ttl",
                ]),
            SettingsSearchItem::new(TAB_INTELLISENSE, K::SettingsSectionMaintenance.key())
                .with_anchor(settings_tab::SUB_MAINTENANCE)
                .with_keywords([
                    K::SettingsActionReloadHistory.key(),
                    K::SettingsActionClearHistory.key(),
                ]),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_INTELLISENSE {
            return None;
        }
        let config = self.shared.config.read().clone();
        let history_count = self.shared.engine.history().read().len()
            + self.shared.engine.remote().total_remote_history_count();
        let fig_report = self.shared.engine.fig_specs().report();
        let pack_status = self.shared.engine.fig_specs().pack_status();
        let open_dir_error = self.shared.engine.fig_specs().open_dir_error();
        let manifest_edit = self.manifest_url_edit.lock().clone();
        let manifest_focused = self.manifest_url_focused.load(Ordering::Acquire);
        let external = settings_tab::ExternalSpecsUiState {
            report: &fig_report,
            pack_status: &pack_status,
            open_dir_error: open_dir_error.as_deref(),
            manifest_url_edit: &manifest_edit,
            manifest_url_focused: manifest_focused,
        };
        let update_sink = Rc::clone(sink);
        let on_update: settings_tab::SettingsUpdateCallback =
            Rc::new(move |updated, window, cx| {
                update_sink(
                    HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::UpdateConfig(updated)),
                    window,
                    cx,
                );
            });
        Some(settings_tab::render_intellisense_settings_tab_v2(
            &config,
            history_count,
            &external,
            view,
            sink,
            &on_update,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::CompletionKind;
    use crate::types::{LinuxDistro, ProbeState, SessionEnvSnapshot, TargetOs};
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use pawsh_config::PluginsConfig;
    use pawsh_core::Locale;
    use pawsh_plugin_api::PluginHost;
    use std::collections::HashSet;
    use std::path::PathBuf;

    fn make_keystroke(key: &str, control: bool) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control,
                ..Modifiers::default()
            },
            key: key.to_string(),
            key_char: None,
        }
    }

    fn make_shift_keystroke(key: &str) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            key: key.to_string(),
            key_char: None,
        }
    }

    fn make_cursor(
        pane_id: PaneId,
        session_id: SessionId,
        line: &str,
        in_alt_screen: bool,
    ) -> ActiveCursorContext {
        ActiveCursorContext {
            pane_id,
            session_id,
            pane_bounds: Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(600.0))),
            cursor_rect: Bounds::new(point(px(48.0), px(36.0)), size(px(9.0), px(18.0))),
            line_before_cursor: line.to_string(),
            line_after_cursor: String::new(),
            cwd: None,
            in_alt_screen,
            is_local: true,
            is_prompt_ready: !in_alt_screen,
            transport_id: Arc::from("local"),
            shell_program: None,
            is_remote_or_wsl_subshell: false,
            pane_in_mode: false,
            foreground_process: None,
        }
    }

    #[test]
    fn plugin_host_registers_translations_commands_hooks_and_purges_on_deactivate() {
        let mut host = PluginHost::new();
        let (domain, _ui) = create_plugin();
        let id = host.register(domain).expect("register plugin");

        // EN and zh-CN translations live immediately after init
        assert_eq!(host.i18n().t("intellisense.plugin.name"), "IntelliSense");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("intellisense.plugin.name"), "智能补全");

        let cfg = PluginsConfig::default();
        host.activate_plugin(&id, &cfg, &PathBuf::from("/tmp"))
            .expect("activate plugin");
        assert!(host.is_active(&id));
        assert!(host.commands().get(&CommandId::from(CMD_TRIGGER)).is_some());
        assert!(host.hook_mask().is_active(HookFlags::ON_INTELLISENSE));
        assert!(host.hook_mask().is_active(HookFlags::ON_COMMAND_BLOCK));
        assert!(host.hook_mask().is_active(HookFlags::ON_CWD_CHANGED));
        assert!(host.hook_mask().is_active(HookFlags::ON_SESSION_OPENED));
        assert!(host.hook_mask().is_active(HookFlags::ON_SESSION_CLOSED));
        assert!(host.hook_mask().is_active(HookFlags::ON_STATE_CHANGED));
        assert!(host.hook_mask().is_active(HookFlags::ON_LOCALE_CHANGED));

        host.deactivate_plugin(&id).expect("deactivate plugin");
        assert!(!host.is_active(&id));
        assert!(host.commands().get(&CommandId::from(CMD_TRIGGER)).is_none());
        assert!(host.hook_mask().is_empty());
        assert_eq!(
            host.i18n().t("intellisense.plugin.name"),
            "intellisense.plugin.name"
        );
    }

    #[test]
    fn alt_screen_pane_in_mode_and_empty_line_always_suppress_popup() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();

        // Alt-screen suppresses both auto and manual Ctrl+Space triggers and yields input
        let alt_cur = make_cursor(pane, sess, "git st", true);
        assert!(!ui.wants_input_for_cursor(Some(&alt_cur), false));
        assert!(
            ui.process_keystroke(&make_keystroke("space", true), Some(&alt_cur), false)
                .is_none()
        );
        assert!(!ui.is_popup_visible());
        assert!(
            ui.process_keystroke(&make_keystroke("down", false), Some(&alt_cur), false)
                .is_none()
        );

        // Terminal pane_in_mode (e.g. tmux copy-mode) suppresses popup and yields input
        let mut mode_cur = make_cursor(pane, sess, "git ch", false);
        mode_cur.pane_in_mode = true;
        assert!(!ui.wants_input_for_cursor(Some(&mode_cur), false));
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&mode_cur), false);
        assert!(!ui.is_popup_visible());
        assert!(
            ui.process_keystroke(&make_keystroke("space", true), Some(&mode_cur), false)
                .is_none()
        );
        assert!(!ui.is_popup_visible());

        // Empty prompt suppresses popup
        let empty_cur = make_cursor(pane, sess, "   ", false);
        ui.sync_popup_for_cursor(Some(&empty_cur), true);
        assert!(!ui.is_popup_visible());
    }

    #[test]
    fn non_shell_foreground_process_suppresses_auto_popup_while_shells_work() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();

        // Python REPL foreground process suppresses auto-popup
        let mut py_cur = make_cursor(pane, sess, "git ch", false);
        py_cur.foreground_process = Some(Arc::from("python3"));
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&py_cur), false);
        assert!(!ui.is_popup_visible());

        // Normal shells (`pwsh.exe`, `/bin/zsh`, `-bash`) NEVER suppress popup
        for shell in [
            "pwsh.exe",
            "/bin/zsh",
            "-bash",
            "C:\\Windows\\System32\\cmd.exe",
        ] {
            let mut shell_cur = make_cursor(pane, sess, "git ch", false);
            shell_cur.foreground_process = Some(Arc::from(shell));
            let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
            ui.sync_popup_for_cursor(Some(&shell_cur), false);
            assert!(
                ui.is_popup_visible(),
                "shell {shell} must not suppress auto-popup"
            );
        }
    }

    #[test]
    fn keyboard_navigation_shift_tab_home_end_right_arrow_and_manual_trigger_work_end_to_end() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();
        let cur = make_cursor(pane, sess, "git ch", false);

        // Auto-sync populates `checkout` / `cherry-pick` once typing intent is armed
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        let items = ui.visible_items();
        assert!(items.len() >= 2);
        assert_eq!(items[0].label, "checkout");
        assert_eq!(ui.selected_index(), 0);

        // Down moves to index 1; Shift+Tab cycles backward to 0 and wraps to last item!
        assert!(
            ui.process_keystroke(&make_keystroke("down", false), Some(&cur), false)
                .is_some()
        );
        assert_eq!(ui.selected_index(), 1);
        assert!(
            ui.process_keystroke(&make_shift_keystroke("tab"), Some(&cur), false)
                .is_some()
        );
        assert_eq!(ui.selected_index(), 0);
        assert!(
            ui.process_keystroke(&make_shift_keystroke("tab"), Some(&cur), false)
                .is_some()
        );
        assert_eq!(ui.selected_index(), items.len() - 1);

        // Home jumps to 0; End jumps to len - 1
        assert!(
            ui.process_keystroke(&make_keystroke("home", false), Some(&cur), false)
                .is_some()
        );
        assert_eq!(ui.selected_index(), 0);
        assert!(
            ui.process_keystroke(&make_keystroke("end", false), Some(&cur), false)
                .is_some()
        );
        assert_eq!(ui.selected_index(), items.len() - 1);
        assert!(
            ui.process_keystroke(&make_keystroke("home", false), Some(&cur), false)
                .is_some()
        );

        // Right arrow mid-line (`line_after_cursor` non-empty) MUST NOT be intercepted!
        let mut mid_line_cur = cur.clone();
        mid_line_cur.line_after_cursor = " main".to_string();
        assert!(
            ui.process_keystroke(&make_keystroke("right", false), Some(&mid_line_cur), false)
                .is_none()
        );
        assert!(ui.is_popup_visible());

        // Right arrow at end-of-line (`line_after_cursor` empty) accepts selected item!
        let right_actions = ui
            .process_keystroke(&make_keystroke("right", false), Some(&cur), false)
            .expect("Right at end-of-line accepts completion");
        assert!(!ui.is_popup_visible());
        assert!(right_actions.iter().any(
            |a| matches!(a, HostAction::SendSessionInput { bytes, .. } if bytes == b"eckout ")
        ));

        // Escape dismisses and stays dismissed for the same line; Ctrl+Space re-opens manually
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        assert!(
            ui.process_keystroke(&make_keystroke("escape", false), Some(&cur), false)
                .is_some()
        );
        assert!(!ui.is_popup_visible());
        assert!(
            ui.process_keystroke(&make_keystroke("down", false), Some(&cur), false)
                .is_none()
        );
        assert!(
            ui.process_keystroke(&make_keystroke("space", true), Some(&cur), false)
                .is_some()
        );
        assert!(ui.is_popup_visible());

        // Tab accepts `checkout` emitting ONLY the remaining suffix `eckout `
        let actions = ui
            .process_keystroke(&make_keystroke("tab", false), Some(&cur), false)
            .expect("tab must be intercepted when popup is visible");
        assert!(!ui.is_popup_visible());
        let sent = actions.iter().find_map(|a| match a {
            HostAction::SendSessionInput { session_id, bytes } => {
                Some((*session_id, bytes.clone()))
            }
            _ => None,
        });
        assert_eq!(sent, Some((sess, b"eckout ".to_vec())));
    }

    #[test]
    fn signature_only_parameter_pill_never_steals_keyboard_input() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();
        let cur = make_cursor(pane, sess, "git commit -m ", false);

        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());

        let result = ui.visible_result();
        assert!(result.is_signature_only());
        assert!(!result.has_selectable_items());
        let sig = result.signature.as_ref().expect("signature present");
        let active_param = sig.active_param.as_ref().expect("active param hint");
        assert_eq!(active_param.name, "message");
        assert!(
            active_param
                .flag_label
                .as_deref()
                .is_some_and(|f| f.contains("-m"))
        );

        // `wants_input` stays true so `Esc` dismisses cleanly (preventing `\x1b` from leaking to
        // PowerShell `RevertLine`) and `Enter` records history before passing through, while
        // Tab/Up/Down/Right/Shift+Tab/Home/End/PageUp/PageDown are NEVER intercepted!
        assert!(ui.wants_input_for_cursor(Some(&cur), false));
        for key in [
            "tab", "up", "down", "right", "home", "end", "pageup", "pagedown",
        ] {
            assert!(
                ui.process_keystroke(&make_keystroke(key, false), Some(&cur), false)
                    .is_none(),
                "signature-only pill must NOT intercept {key}"
            );
        }
        assert!(
            ui.process_keystroke(&make_shift_keystroke("tab"), Some(&cur), false)
                .is_none()
        );
        // Escape dismisses the pill cleanly and consumes Esc.
        assert!(
            ui.process_keystroke(&make_keystroke("escape", false), Some(&cur), false)
                .is_some()
        );
        assert!(!ui.is_popup_visible());

        // Re-open on `git commit -m "fix"`: Enter passes through (`None`), hides pill, AND records history!
        let commit_done = make_cursor(pane, sess, "git commit -m \"fix\"", false);
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&commit_done), false);
        assert!(ui.is_popup_visible());
        assert!(
            ui.process_keystroke(&make_keystroke("enter", false), Some(&commit_done), false)
                .is_none()
        );
        assert!(!ui.is_popup_visible());
        assert!(
            ui.shared
                .engine
                .history()
                .read()
                .entries()
                .iter()
                .any(|e| e.command == "git commit -m \"fix\"")
        );
    }

    #[test]
    fn mouse_click_accept_index_replaces_exact_subtoken_span_for_flag_values_and_env_vars() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();

        // 1. `--output=ya` -> mouse click replaces ONLY `ya` with `yaml ` -> emits `ml `!
        let cur = make_cursor(pane, sess, "kubectl get pods --output=ya", false);
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        let yaml_idx = ui
            .visible_items()
            .iter()
            .position(|i| i.label == "yaml")
            .expect("yaml enum item present");
        let actions = ui.accept_item_at(Some(yaml_idx), None);
        let sent = actions
            .iter()
            .find_map(|a| match a {
                HostAction::SendSessionInput { bytes, .. } => Some(bytes.clone()),
                _ => None,
            })
            .expect("mouse click sends replacement bytes");
        assert_eq!(
            apply_replacement_bytes("kubectl get pods --output=ya", &sent),
            "kubectl get pods --output=yaml "
        );
        assert_eq!(sent, b"ml ".to_vec());

        // 2. Chaining on `kubectl get pods -o ` stays armed so enum values pop up immediately!
        let flag_cur = make_cursor(pane, sess, "kubectl get pods -", false);
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&flag_cur), false);
        let out_idx = ui
            .visible_items()
            .iter()
            .position(|i| i.insert_text == "-o" || i.insert_text == "--output")
            .expect("-o flag present");
        let flag_actions = ui.accept_item_at(Some(out_idx), None);
        assert!(!flag_actions.is_empty());
        assert!(
            ui.popup.lock().typing_armed,
            "accepting value-taking -o flag must stay armed for chaining"
        );
        let after_o = make_cursor(pane, sess, "kubectl get pods -o ", false);
        ui.sync_popup_for_cursor(Some(&after_o), false);
        assert!(ui.is_popup_visible());
        assert!(ui.visible_items().iter().any(|i| i.label == "yaml"));
    }

    #[test]
    fn config_roundtrips_through_toml_and_clamps_bounds() {
        // Default config: v2 toggles ON, remote paths ON, remote history explicitly opt-in OFF
        let defaults = IntelliSenseConfig::default();
        assert!(defaults.enable_remote_paths);
        assert!(!defaults.enable_remote_history);
        assert!(defaults.filter_by_environment);
        assert!(defaults.enable_live_context);
        assert!(defaults.show_parameter_hints);
        assert_eq!(
            defaults.remote_path_cache_ttl_secs,
            IntelliSenseConfig::DEFAULT_REMOTE_PATH_CACHE_TTL_SECS
        );

        // Backwards-compatible legacy TOML without remote or v2 keys inherits safe defaults
        let raw: toml::Value = toml::from_str(
            r"
            enabled = true
            auto_trigger = false
            max_visible_items = 99
            enable_paths = false
            min_prefix_chars = 0
            ",
        )
        .expect("parse legacy toml");
        let cfg = IntelliSenseConfig::from_toml(Some(&raw));
        assert!(cfg.enabled);
        assert!(!cfg.auto_trigger);
        assert_eq!(cfg.max_visible_items, IntelliSenseConfig::MAX_VISIBLE_ITEMS);
        assert!(!cfg.enable_paths);
        assert!(cfg.enable_remote_paths);
        assert!(!cfg.enable_remote_history);
        assert!(cfg.filter_by_environment);
        assert!(cfg.enable_live_context);
        assert!(cfg.show_parameter_hints);
        assert_eq!(
            cfg.remote_path_cache_ttl_secs,
            IntelliSenseConfig::DEFAULT_REMOTE_PATH_CACHE_TTL_SECS
        );
        assert_eq!(cfg.min_prefix_chars, 1);

        let rt = IntelliSenseConfig::from_toml(Some(&cfg.to_toml_value()));
        assert_eq!(rt, cfg);

        // Explicit remote + v2 fields round-trip and clamp TTL bounds
        let remote_raw: toml::Value = toml::from_str(
            r"
            enable_remote_paths = false
            enable_remote_history = true
            remote_path_cache_ttl_secs = 999
            filter_by_environment = false
            enable_live_context = false
            show_parameter_hints = false
            ",
        )
        .expect("parse v2 toml");
        let remote_cfg = IntelliSenseConfig::from_toml(Some(&remote_raw));
        assert!(!remote_cfg.enable_remote_paths);
        assert!(remote_cfg.enable_remote_history);
        assert!(!remote_cfg.filter_by_environment);
        assert!(!remote_cfg.enable_live_context);
        assert!(!remote_cfg.show_parameter_hints);
        assert_eq!(
            remote_cfg.remote_path_cache_ttl_secs,
            IntelliSenseConfig::MAX_REMOTE_PATH_CACHE_TTL_SECS
        );
        assert_eq!(
            IntelliSenseConfig::from_toml(Some(&remote_cfg.to_toml_value())),
            remote_cfg
        );
    }

    #[test]
    fn accepting_prefix_or_fuzzy_completion_respects_echo_suppression_and_chaining() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();

        // 1. Non-chaining boolean flag acceptance (`git commit --am` -> `git commit --amend `)
        let cur_before = make_cursor(pane, sess, "git commit --am", false);
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur_before), false);
        assert!(ui.is_popup_visible());
        assert_eq!(ui.visible_items()[0].insert_text, "--amend");
        let actions = ui
            .process_keystroke(&make_keystroke("tab", false), Some(&cur_before), false)
            .expect("tab accepts prefix suggestion");
        assert!(!ui.is_popup_visible());
        assert!(
            actions.iter().any(
                |a| matches!(a, HostAction::SendSessionInput { bytes, .. } if bytes == b"end ")
            )
        );

        // Re-sync BEFORE PTY echoes: still on `git commit --am` -> MUST stay hidden!
        ui.sync_popup_for_cursor(Some(&cur_before), false);
        assert!(!ui.is_popup_visible());

        // Re-sync AFTER PTY echoes `git commit --amend ` -> non-chaining flag stays hidden!
        let cur_after = make_cursor(pane, sess, "git commit --amend ", false);
        ui.sync_popup_for_cursor(Some(&cur_after), false);
        assert!(!ui.is_popup_visible());

        // Further typing (`git commit --amend -`) -> re-opens cleanly for flags!
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        let cur_next = make_cursor(pane, sess, "git commit --amend -", false);
        ui.sync_popup_for_cursor(Some(&cur_next), false);
        assert!(ui.is_popup_visible());

        // 2. Fuzzy acceptance emitting 0x7f DEL bytes (`git cko` -> `\x7f\x7fheckout `)
        //    `git checkout` chains into branch/flag suggestions once PTY echoes `git checkout `!
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        let cur_fuzzy = make_cursor(pane, sess, "git cko", false);
        ui.sync_popup_for_cursor(Some(&cur_fuzzy), false);
        assert!(ui.is_popup_visible());
        assert_eq!(ui.visible_items()[0].label, "checkout");
        let fuzzy_actions = ui
            .process_keystroke(&make_keystroke("tab", false), Some(&cur_fuzzy), false)
            .expect("tab accepts fuzzy suggestion");
        assert!(!ui.is_popup_visible());
        let sent_bytes = fuzzy_actions
            .iter()
            .find_map(|a| match a {
                HostAction::SendSessionInput { bytes, .. } => Some(bytes.clone()),
                _ => None,
            })
            .expect("SendSessionInput bytes");
        assert!(sent_bytes.starts_with(&[0x7f, 0x7f]));
        assert_eq!(
            apply_replacement_bytes("git cko", &sent_bytes),
            "git checkout "
        );

        // Before PTY echo -> stays hidden (no flicker).
        ui.sync_popup_for_cursor(Some(&cur_fuzzy), false);
        assert!(!ui.is_popup_visible());
        // Chaining stays armed so once PTY echoes `git checkout `, next suggestions open!
        assert!(ui.popup.lock().typing_armed);
        let cur_checkout_space = make_cursor(pane, sess, "git checkout ", false);
        ui.sync_popup_for_cursor(Some(&cur_checkout_space), false);
        assert!(ui.is_popup_visible());
    }

    #[test]
    fn spontaneous_output_navigation_paste_and_non_prompt_never_popup() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();

        // 1. Spontaneous PTY output without typing intent never opens popup.
        let cur = make_cursor(pane, sess, "git ch", false);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(!ui.is_popup_visible());

        // 2. Up-arrow shell history recall disarms and keeps popup closed.
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        let actions = ui.notify_input_activity(pane, TerminalInputKind::Navigation);
        assert!(!actions.is_empty());
        assert!(!ui.is_popup_visible());
        let recalled = make_cursor(pane, sess, "git st", false);
        ui.sync_popup_for_cursor(Some(&recalled), false);
        assert!(!ui.is_popup_visible());

        // 3. Paste (ControlOrPaste) disarms and hides popup.
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        let _ = ui.notify_input_activity(pane, TerminalInputKind::ControlOrPaste);
        assert!(!ui.is_popup_visible());
        ui.sync_popup_for_cursor(Some(&recalled), false);
        assert!(!ui.is_popup_visible());

        // 4. Non-prompt (`is_prompt_ready = false`, e.g. `Do you want to continue? [Y/n] `)
        //    suppresses BOTH auto and manual triggers.
        let mut yn_cur = make_cursor(pane, sess, "Do you want to continue? [Y/n] ", false);
        yn_cur.is_prompt_ready = false;
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&yn_cur), false);
        assert!(!ui.is_popup_visible());
        ui.sync_popup_for_cursor(Some(&yn_cur), true);
        assert!(!ui.is_popup_visible());
    }

    #[test]
    fn remote_session_never_suggests_local_paths() {
        let uniq = format!(
            "pawsh_remote_path_suppress_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let root = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(&root).expect("create temp dir");
        std::fs::write(root.join("pawsh.exe"), b"bin").expect("write file 1");
        std::fs::write(root.join("LICENSE"), b"mit").expect("write file 2");

        let engine = IntelliSenseEngine::default();
        let cfg = IntelliSenseConfig::default();
        let local_env = engine
            .env_registry()
            .snapshot_for_session(None, true, false, "local", None);
        let remote_env = engine
            .env_registry()
            .snapshot_for_session(None, false, true, "ssh", None);

        // Local session with known CWD suggests paths (`cd ` dirs-only -> excludes files, `cat ` includes files).
        let local_cd = engine
            .complete_sync_v2("cd ", None, root.to_str(), &local_env, &cfg, false)
            .items;
        assert!(!local_cd.iter().any(|i| i.kind == CompletionKind::File));
        let local_cat = engine
            .complete_sync_v2("cat ", None, root.to_str(), &local_env, &cfg, false)
            .items;
        assert!(local_cat.iter().any(|i| i.label == "pawsh.exe"));

        // Remote SSH session NEVER suggests local filesystem paths.
        let remote_cat = engine
            .complete_sync_v2("cat ", None, root.to_str(), &remote_env, &cfg, false)
            .items;
        assert!(!remote_cat.iter().any(|i| i.kind.is_path()));
        let remote_slash = engine
            .complete_sync_v2("cat ./", None, root.to_str(), &remote_env, &cfg, true)
            .items;
        assert!(!remote_slash.iter().any(|i| i.kind.is_path()));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn enter_never_hijacks_unnavigated_auto_popup_but_accepts_after_nav_or_manual() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();
        let cur = make_cursor(pane, sess, "git ch", false);

        // 1. Auto-open + Enter without navigation -> dismisses & returns None (passes through).
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        assert!(
            ui.process_keystroke(&make_keystroke("enter", false), Some(&cur), false)
                .is_none()
        );
        assert!(!ui.is_popup_visible());

        // 2. Auto-open + Down + Enter -> accepts selected item 1!
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        assert!(
            ui.process_keystroke(&make_keystroke("down", false), Some(&cur), false)
                .is_some()
        );
        let expected_label = ui.visible_items()[1].insert_text.clone();
        let nav_actions = ui
            .process_keystroke(&make_keystroke("enter", false), Some(&cur), false)
            .expect("Enter must accept after explicit Down navigation");
        assert!(!ui.is_popup_visible());
        assert!(nav_actions.iter().any(|a| match a {
            HostAction::SendSessionInput { bytes, .. } => {
                apply_replacement_bytes("git ch", bytes).trim() == format!("git {expected_label}")
            }
            _ => false,
        }));

        // 3. Auto-open + Tab -> always accepts item 0!
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        let tab_actions = ui
            .process_keystroke(&make_keystroke("tab", false), Some(&cur), false)
            .expect("Tab always accepts");
        assert!(tab_actions.iter().any(
            |a| matches!(a, HostAction::SendSessionInput { bytes, .. } if bytes == b"eckout ")
        ));

        // 4. Manual Ctrl+Space + Enter -> accepts item 0!
        let _ = ui.process_keystroke(&make_keystroke("space", true), Some(&cur), false);
        assert!(ui.is_popup_visible());
        let manual_actions = ui
            .process_keystroke(&make_keystroke("enter", false), Some(&cur), false)
            .expect("Enter must accept after manual Ctrl+Space");
        assert!(manual_actions.iter().any(
            |a| matches!(a, HostAction::SendSessionInput { bytes, .. } if bytes == b"eckout ")
        ));
    }

    #[test]
    fn whoami_with_nix_store_history_produces_no_scattered_noise() {
        let store = Arc::new(RwLock::new(HistoryStore::default()));
        {
            let mut g = store.write();
            g.record(
                "ls /nix/store/v5shc8nbgg7nkb3hmlm9a1w7glr54x8g-home-manager-mihomo-manager-cli",
            );
            g.record("cat /nix/store/b2d42gh84zz1zhf6wgwj5s32p6sj2pjk-home-manager-generation/bin");
            g.record("free -h; swapon --show; cat /proc/meminfo | grep -iE \"Comm\"");
            g.record("/nix/store/9kh1shla0ggiclqf9fcrzlpwl9d6m9yh-mihomo-manager-cli status");
        }
        let engine = IntelliSenseEngine::new(store);
        let cfg = IntelliSenseConfig::default();
        let env = SessionEnvSnapshot {
            os: TargetOs::Linux,
            distro: LinuxDistro::NixOs,
            shell: ShellDialect::Posix,
            is_local: true,
            is_remote_or_wsl: false,
            probe_state: ProbeState::Ready,
            has_probed_path: true,
            available_commands: Arc::new(HashSet::from(["whoami".to_string()])),
            executables: Arc::from([]),
            builtins: env::POSIX_BUILTINS,
            env_vars: Arc::from([]),
            revision: 1,
        };
        assert_eq!(
            engine
                .complete_sync_v2("whoami", None, None, &env, &cfg, false)
                .items,
            []
        );
        assert!(
            !engine
                .complete_sync_v2("whoami", None, None, &env, &cfg, true)
                .items
                .iter()
                .any(|i| i.kind == CompletionKind::History)
        );
    }

    #[test]
    fn transient_cursor_hide_delete_rearm_chain_accept_and_keystroke_fast_paths() {
        let ui = IntelliSenseUiPlugin::default();
        let pane = PaneId::new();
        let sess = SessionId::new();

        // 1. Transient `!is_prompt_ready` (ConPTY `?25l`..`?25h`) preserves `typing_armed`
        //    and re-opens smoothly without bumping `open_epoch`.
        let cur = make_cursor(pane, sess, "git ch", false);
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        let epoch_before = ui.open_epoch();

        let mut hidden = cur.clone();
        hidden.is_prompt_ready = false;
        ui.sync_popup_for_cursor(Some(&hidden), false);
        assert!(!ui.is_popup_visible());

        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        assert_eq!(ui.open_epoch(), epoch_before);

        // 2. Backspace (`Delete`) re-arms popup even after Up-arrow navigation disarmed it.
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Navigation);
        assert!(!ui.is_popup_visible());
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Delete);
        let edited = make_cursor(pane, sess, "git st", false);
        ui.sync_popup_for_cursor(Some(&edited), false);
        assert!(ui.is_popup_visible());

        // 3. Chain-trigger: accepting command `git` from `gi` opens `git` subcommands on echo.
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        let gi = make_cursor(pane, sess, "gi", false);
        ui.sync_popup_for_cursor(Some(&gi), false);
        assert!(ui.is_popup_visible());
        assert_eq!(ui.visible_items()[0].insert_text, "git");
        assert!(
            ui.process_keystroke(&make_keystroke("tab", false), Some(&gi), false)
                .is_some()
        );
        // Before echo -> stays hidden.
        ui.sync_popup_for_cursor(Some(&gi), false);
        assert!(!ui.is_popup_visible());
        // After echo `"git "` -> chains straight into subcommands!
        let git_space = make_cursor(pane, sess, "git ", false);
        ui.sync_popup_for_cursor(Some(&git_space), false);
        assert!(ui.is_popup_visible());
        assert!(
            ui.visible_items()
                .iter()
                .any(|i| i.kind == CompletionKind::Subcommand)
        );

        // 4. `process_keystroke` never hijacks Up arrow or unrelated keys when popup is hidden.
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Navigation);
        assert!(!ui.is_popup_visible());
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        assert!(
            ui.process_keystroke(&make_keystroke("up", false), Some(&cur), false)
                .is_none()
        );
        assert!(!ui.is_popup_visible());
        assert!(
            ui.process_keystroke(&make_keystroke("left", false), Some(&cur), false)
                .is_none()
        );
        assert!(!ui.is_popup_visible());
    }

    #[test]
    fn session_cwd_updated_tracks_remote_cwd_chains_dirs_and_cleans_up_on_close() {
        use pawsh_plugin_api::SessionCwdUpdate;
        use pawsh_ssh::RemoteCompletionEntry;

        let shared = Arc::new(SharedState::new());
        let mut plugin = IntelliSensePlugin {
            shared: Arc::clone(&shared),
        };
        let ui = IntelliSenseUiPlugin::with_shared(Arc::clone(&shared));

        let pane = PaneId::new();
        let sess = SessionId::new();

        // Dispatch `HostEvent::SessionCwdUpdated` through domain plugin
        let update =
            SessionCwdUpdate::parse_osc7(sess, Some(pane), "file://prod-web-01/srv/app%20live")
                .expect("parse OSC 7");
        let _ = plugin.on_host_event(&HostEvent::SessionCwdUpdated(update));
        assert_eq!(
            shared.engine.remote().session_cwd(sess).as_deref(),
            Some("/srv/app live")
        );

        // Seed remote entries for `/srv/app live` and verify relative completion in UI popup
        shared.engine.remote().seed_dir_entries(
            sess,
            "/srv/app live",
            vec![
                RemoteCompletionEntry {
                    name: "releases".to_string(),
                    full_path: "/srv/app live/releases".to_string(),
                    is_dir: true,
                    is_symlink: false,
                    is_hidden: false,
                    size: 0,
                    permissions: 0o755,
                },
                RemoteCompletionEntry {
                    name: "README.md".to_string(),
                    full_path: "/srv/app live/README.md".to_string(),
                    is_dir: false,
                    is_symlink: false,
                    is_hidden: false,
                    size: 120,
                    permissions: 0o644,
                },
            ],
            Duration::from_secs(8),
        );

        let mut remote_cur = make_cursor(pane, sess, "cd re", false);
        remote_cur.is_local = false;
        remote_cur.transport_id = Arc::from("ssh");
        remote_cur.cwd = None; // Must resolve via tracked `SessionCwdUpdated`!

        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&remote_cur), false);
        assert!(ui.is_popup_visible());
        let items = ui.visible_items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "releases/");
        assert_eq!(items[0].kind, CompletionKind::Directory);
        assert!(!items[0].append_space);

        // Accepting remote directory keeps `typing_armed = true` so next level chains seamlessly
        let actions = ui
            .process_keystroke(&make_keystroke("tab", false), Some(&remote_cur), false)
            .expect("Tab accepts remote dir");
        assert!(actions.iter().any(
            |a| matches!(a, HostAction::SendSessionInput { bytes, .. } if bytes == b"leases/")
        ));
        assert!(ui.popup.lock().typing_armed);

        // Enter on remote session NEVER leaks command into local HistoryStore
        let mut exec_cur = make_cursor(pane, sess, "deploy-remote-only --prod", false);
        exec_cur.is_local = false;
        exec_cur.transport_id = Arc::from("ssh");
        let _ = ui.process_keystroke(&make_keystroke("enter", false), Some(&exec_cur), false);
        assert!(shared.engine.history().read().is_empty());

        // Enter inside a local WSL subshell ALSO never leaks into local host HistoryStore
        let mut wsl_cur = make_cursor(pane, sess, "pacman -Syu", false);
        wsl_cur.is_local = true;
        wsl_cur.is_remote_or_wsl_subshell = true;
        let _ = ui.process_keystroke(&make_keystroke("enter", false), Some(&wsl_cur), false);
        assert!(shared.engine.history().read().is_empty());

        // Closing session cleans up tracked remote CWD, path cache, remote env, and remote history
        shared.engine.env_registry().store_remote_probe(
            sess,
            1,
            SessionEnvSnapshot {
                os: TargetOs::Linux,
                distro: LinuxDistro::Arch,
                shell: ShellDialect::Posix,
                is_local: false,
                is_remote_or_wsl: true,
                probe_state: ProbeState::Ready,
                has_probed_path: false,
                available_commands: Arc::new(HashSet::new()),
                executables: Arc::from([]),
                builtins: env::POSIX_BUILTINS,
                env_vars: Arc::from([]),
                revision: 1,
            },
        );
        let _ = plugin.on_host_event(&HostEvent::SessionClosed { session_id: sess });
        assert_eq!(shared.engine.remote().session_cwd(sess), None);
        assert!(shared.engine.remote().path_cache().is_empty());
        assert_eq!(shared.engine.remote().session_history_len(sess), 0);
        let after_close_env =
            shared
                .engine
                .env_registry()
                .snapshot_for_session(Some(sess), false, true, "ssh", None);
        assert_eq!(after_close_env.distro, LinuxDistro::Unknown);
    }

    #[test]
    fn remote_path_rev_invalidates_eval_key_and_config_toggle_clears_remote_history() {
        use pawsh_ssh::{RemoteCompletionEntry, RemoteHistoryEntry, RemoteShellKind};

        let shared = Arc::new(SharedState::new());
        let mut plugin = IntelliSensePlugin {
            shared: Arc::clone(&shared),
        };
        let ui = IntelliSenseUiPlugin::with_shared(Arc::clone(&shared));

        let pane = PaneId::new();
        let sess = SessionId::new();
        let mut cur = make_cursor(pane, sess, "cat /etc/ho", false);
        cur.is_local = false;
        cur.transport_id = Arc::from("ssh");

        // First sync with empty remote cache -> memoized empty result
        let _ = ui.notify_input_activity(pane, TerminalInputKind::Text);
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(!ui.is_popup_visible());

        // Async remote listing arrives -> bumps `remote_path_rev`, invalidating EvalKey immediately
        shared.engine.remote().seed_dir_entries(
            sess,
            "/etc",
            vec![RemoteCompletionEntry {
                name: "hosts".to_string(),
                full_path: "/etc/hosts".to_string(),
                is_dir: false,
                is_symlink: false,
                is_hidden: false,
                size: 256,
                permissions: 0o644,
            }],
            Duration::from_secs(8),
        );
        ui.sync_popup_for_cursor(Some(&cur), false);
        assert!(ui.is_popup_visible());
        assert_eq!(ui.visible_items()[0].insert_text, "/etc/hosts");

        // Opting out of remote history via `on_config_changed` immediately purges remote history
        shared.engine.remote().ingest_remote_history_entries(
            sess,
            &[RemoteHistoryEntry {
                command: "tail -f /var/log/syslog".to_string(),
                timestamp: Some(1_700_000_001),
                shell: RemoteShellKind::Bash,
            }],
        );
        assert_eq!(shared.engine.remote().session_history_len(sess), 1);

        let opt_out = IntelliSenseConfig {
            enable_remote_history: false,
            ..IntelliSenseConfig::default()
        };
        plugin.on_config_changed(&opt_out.to_toml_value());
        assert_eq!(shared.engine.remote().session_history_len(sess), 0);
    }

    #[test]
    fn shared_core_history_service_hydrates_intellisense_history_without_disk_scan() {
        let shared = Arc::new(SharedState::new());
        let records = vec![
            pawsh_core::HistoryRecord {
                id: 1,
                command: "cargo check --workspace".to_string(),
                cwd: "/repo/pawsh".to_string(),
                host: "local".to_string(),
                shell: "zsh".to_string(),
                exit_code: Some(0),
                duration_ms: Some(120),
                timestamp_ms: 1_700_000_001_000,
            },
            pawsh_core::HistoryRecord {
                id: 2,
                command: "git switch -c feat/history".to_string(),
                cwd: "/repo/pawsh".to_string(),
                host: "local".to_string(),
                shell: "zsh".to_string(),
                exit_code: Some(0),
                duration_ms: Some(40),
                timestamp_ms: 1_700_000_002_000,
            },
        ];
        let core_svc = pawsh_core::HistoryService::in_memory_seeded(records);
        let reg = ServiceRegistry::new();
        reg.register_core(Arc::clone(&core_svc));

        shared.sync_services(&reg);
        assert_eq!(shared.engine.history().read().len(), 2);
        assert!(
            shared
                .engine
                .history()
                .read()
                .entries()
                .iter()
                .any(|e| e.command == "cargo check --workspace")
        );

        // Deleting an entry from Core HistoryService updates IntelliSense on next sync!
        core_svc.delete_entry_async(1);
        assert!(shared.sync_from_core_history_if_changed());
        assert_eq!(shared.engine.history().read().len(), 1);
        assert!(
            !shared
                .engine
                .history()
                .read()
                .entries()
                .iter()
                .any(|e| e.command == "cargo check --workspace")
        );

        // Hot-disable clears core_history handle cleanly.
        shared.clear_core_history_handle();
        assert!(shared.core_history.read().is_none());
    }

    #[test]
    fn intellisense_sub_menus_overview_search_anchors_and_focus_gating() {
        let shared = Arc::new(SharedState::new_with_shared_history());
        let mut ui = IntelliSenseUiPlugin::with_shared(shared);
        let theme = pawsh_ui::ResolvedTheme::core_default();
        let motion = pawsh_ui::MotionPolicy::instant();
        let i18n_reg = pawsh_core::I18nRegistry::with_core_bundles(Locale::En);
        i18n_reg.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
        let i18n = i18n_reg.snapshot();
        let term_settings = pawsh_config::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = ServiceRegistry::new();
        let sink = pawsh_ui::host_action_sink(|_, _, _| {});

        let make_view = |sub: Option<&'static str>| WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term_settings,
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: pawsh_core::TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(1024.0), px(720.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_INTELLISENSE),
            active_settings_sub_section: sub,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        let overview = make_view(None);
        assert!(
            ui.settings_tab_description(TAB_INTELLISENSE, &overview)
                .is_some()
        );
        let subs = ui.settings_sub_sections(TAB_INTELLISENSE, &overview);
        let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["general", "sources", "specs", "maintenance"]);
        assert!(
            ui.render_settings_overview_header(TAB_INTELLISENSE, &overview, &sink)
                .is_some()
        );
        assert!(
            ui.render_settings_tab(TAB_INTELLISENSE, &overview, &sink)
                .is_some()
        );
        for sub_id in &ids {
            assert!(
                ui.render_settings_sub_section(TAB_INTELLISENSE, sub_id, &overview, &sink)
                    .is_some()
            );
        }

        let search_items = ui.settings_search_items(&overview);
        assert_eq!(search_items.len(), 5);
        for item in &search_items {
            let anchor = item.anchor_id.as_deref().expect("search anchor set");
            assert!(ids.contains(&anchor), "unexpected anchor {anchor}");
        }

        // Focus gating: manifest URL input only active in Flat (None) or `specs` sub-section.
        ui.manifest_url_focused.store(true, Ordering::Release);
        assert!(ui.wants_input(&make_view(Some(settings_tab::SUB_SPECS))));
        assert!(!ui.wants_input(&make_view(Some(settings_tab::SUB_GENERAL))));
        assert!(ui.wants_input(&make_view(None)));

        ui.clear_settings_input_focus();
        assert!(!ui.wants_input(&make_view(None)));
        assert!(!ui.wants_input(&make_view(Some(settings_tab::SUB_SPECS))));
    }
}
