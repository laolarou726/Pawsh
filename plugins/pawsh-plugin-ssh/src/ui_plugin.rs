//! GPUI 0.3 [`UiPlugin`] implementation for `"pawsh.ssh"` contributing:
//! - `TitlebarSlot::Left` sidebar toggle button
//! - Collapsible animated `264px` SSH & Sessions sidebar
//! - `StatusAlign::Left` SSH reconnect chip for errored/disconnected SSH sessions
//! - Z5 modals: Host Editor (`pawsh.ssh.host_editor`), Host Key (`pawsh.ssh.host_key`),
//!   and Interactive Auth (`pawsh.ssh.auth`)
//! - Complete keyboard (`handle_key_down`) & clipboard paste (`handle_paste`) handling

use crate::auth_modals::{
    render_auth_modal, render_hardware_key_touch_modal, render_host_key_modal,
};
use crate::folders::{collect_all_folder_paths, folder_ancestors, render_move_to_folder_modal};
use crate::host_editor::render_host_editor_modal;
use crate::host_importer::{ImportHostsField, render_host_importer_modal};
use crate::i18n::{SshKey, localize};
use crate::key_manager::{
    CopyIdTarget, GenerateKeyRequest, KeyManagerBanner, KeyManagerBannerTone, KeyManagerField,
    KeyManagerTab, format_copy_id_outcome_banner, format_generate_success_banner,
    render_key_manager_modal, run_copy_id, run_generate_key_pair,
};
use crate::latency::{LatencyBadgeVariant, ensure_ssh_latency_monitor_task, render_latency_badge};
use crate::plugin::{
    SshPluginConfig, SshSharedState, ensure_agents_probed_async, ensure_ssh_config_watcher_task,
    ssh_capabilities,
};
use crate::quick_connect::build_quick_connect_profile;
use crate::session_banner::{
    render_legacy_compat_badge, render_legacy_crypto_banner, render_session_warning_bar,
};
use crate::settings_tab::render_ssh_settings_tab;
use crate::sidebar::{
    compute_sidebar_width, render_new_connection_menu_popover, render_ssh_sidebar,
    render_type_filter_popover, resolve_direct_connect_entry,
};
use crate::state::{
    HardwareKeyTouchPrompt, HostCredentialEdit, HostDraftField, HostProxyChoice, InputOutcome,
    SidebarFilterCache, SshInputFocus, SshUiMessage, SshUiState,
};
use crate::totp_ui::{load_totp_secret_from_keychain, render_totp_code_modal};
use crate::{
    CLI_NO_SIDEBAR, CLI_OPEN_SIDEBAR, CMD_IMPORT_HOSTS, CMD_KEY_MANAGER, CMD_NEW_HOST,
    CMD_OPEN_SIDEBAR, CMD_RECONNECT, CMD_SYNC_SSH_CONFIG, CMD_TOGGLE_SIDEBAR, OVERLAY_AUTH,
    OVERLAY_HARDWARE_TOUCH, OVERLAY_HOST_EDITOR, OVERLAY_HOST_KEY, OVERLAY_IMPORT_HOSTS,
    OVERLAY_KEY_MANAGER, OVERLAY_MOVE_TO_FOLDER, OVERLAY_NEW_CONNECTION_MENU, OVERLAY_TOTP_CODE,
    OVERLAY_TYPE_FILTER_MENU, PEER_SFTP_PLUGIN_ID, PEER_TUNNELS_PLUGIN_ID, PLUGIN_ID, TAB_SSH,
};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, Keystroke, MouseButton,
    ParentElement, Styled, Window, div,
};
use parking_lot::RwLock;
use pawsh_core::{ConnectionState, PluginId, SessionId, SplitDirection};
use pawsh_plugin_api::{
    AsyncRuntimeService, CommandId, HookFlags, HostAction, HostEvent, OverlayId, PluginActions,
    PluginCapabilities, SettingsSearchItem, SettingsTabDescriptor, StatusAlign, TerminalBarDock,
    TitlebarButtonDescriptor, TitlebarSlot,
};
use pawsh_ssh::{
    AuthResponse, CredentialKey, CredentialStore, HostKeyDecision, ProfileId,
    ProfileJumpHostResolver, ReconnectNoticeState, SSH_TRANSPORT_ID, SecretString, SshAuthMethod,
    SshConnectOptions, SshPluginEvent, SshProfile, SshTransportControl, SystemFido2Provider,
    totp_credential_key,
};
use pawsh_ui::components::{
    Button, ButtonVariant, Chip, ControlSize, DrawerContainer, DrawerDock, IconButton, StatusDot,
    Tone,
};
use pawsh_ui::motion::{MotionPolicy, PresenceController, SpringPreset};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    FormKeyDispatch, HostActionSink, ICON_TOOLBAR, IconName, SidebarRenderOutput, TabSummary,
    UiPlugin, WorkspaceRenderView, spawn_notify_refresh_task,
};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use zeroize::Zeroize;

pub(crate) const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Deferred OS credential manager task executed off the GPUI foreground thread.
#[derive(Clone, Debug)]
pub(crate) enum VaultTask {
    ProbeStatus,
    ProbeExists(CredentialKey),
    Store {
        key: CredentialKey,
        secret: SecretString,
    },
    Delete(CredentialKey),
    LoadTotpForViewer {
        profile_id: ProfileId,
        generation: u64,
        require_os_verification: bool,
    },
}

/// Deferred off-UI-thread background task for SSH Key Manager (key scan, keygen, `ssh-copy-id`).
#[derive(Clone, Debug)]
pub(crate) enum SshBgTask {
    ScanSshKeys,
    GenerateKeyPair {
        request: GenerateKeyRequest,
    },
    CopyId {
        public_key_openssh: String,
        target: CopyIdTarget,
    },
}

async fn execute_vault_task(
    shared: &Arc<RwLock<SshSharedState>>,
    store: &Arc<dyn CredentialStore>,
    task: VaultTask,
) {
    match task {
        VaultTask::ProbeStatus => {
            let status = store.probe_status().await;
            shared.write().vault_status = status;
        }
        VaultTask::ProbeExists(key) => {
            let account = key.account_key();
            if let Ok(exists) = store.has(&key).await {
                shared
                    .write()
                    .saved_credential_hints
                    .insert(account, exists);
            }
        }
        VaultTask::Store { key, secret } => {
            let account = key.account_key();
            match store.store(&key, &secret).await {
                Ok(()) => {
                    shared.write().saved_credential_hints.insert(account, true);
                }
                Err(err) => {
                    tracing::warn!(backend = store.backend_name(), %err, "failed to store SSH credential");
                    let mut st = shared.write();
                    st.saved_credential_hints.insert(account, false);
                    let err_text = err.to_string();
                    st.vault_status.detail = pawsh_ssh::SshNoticeKey::credential_save_failed(
                        store.backend_name(),
                        &err_text,
                    )
                    .format_static(pawsh_core::current_locale());
                    st.bump_ui_revision();
                }
            }
        }
        VaultTask::Delete(key) => {
            let account = key.account_key();
            match store.delete(&key).await {
                Ok(()) => {
                    shared.write().saved_credential_hints.insert(account, false);
                }
                Err(err) => {
                    tracing::warn!(backend = store.backend_name(), %err, "failed to delete SSH credential");
                }
            }
        }
        VaultTask::LoadTotpForViewer {
            profile_id,
            generation,
            require_os_verification,
        } => {
            let res = load_totp_secret_from_keychain(
                store.as_ref(),
                &profile_id,
                require_os_verification,
            )
            .await;
            let st = shared.read();
            let mut slot = st.totp_loaded_secret.write();
            let still_valid = st.active
                && st.totp_viewer_open.load(Ordering::Acquire)
                && st.totp_viewer_generation.load(Ordering::Acquire) == generation;
            if still_valid {
                *slot = Some((generation, profile_id, res));
                drop(slot);
                st.bump_ui_revision();
            }
        }
    }
}

#[cfg(test)]
pub(crate) async fn execute_totp_load_for_test(
    shared: &Arc<RwLock<SshSharedState>>,
    store: &Arc<dyn CredentialStore>,
    profile_id: ProfileId,
    generation: u64,
) {
    execute_vault_task(
        shared,
        store,
        VaultTask::LoadTotpForViewer {
            profile_id,
            generation,
            require_os_verification: false,
        },
    )
    .await;
}

fn profile_credential_key(profile: &SshProfile) -> Option<CredentialKey> {
    match &profile.auth {
        SshAuthMethod::Password | SshAuthMethod::KeyboardInteractive => Some(
            CredentialKey::password(&profile.host, profile.port, &profile.username),
        ),
        SshAuthMethod::PrivateKey { path, .. } => Some(CredentialKey::key_passphrase(path)),
        SshAuthMethod::HardwareKey { .. } => None,
        SshAuthMethod::Agent | SshAuthMethod::Auto => profile
            .identity_file
            .as_deref()
            .map(CredentialKey::key_passphrase),
    }
}

fn profile_proxy_credential_key(profile: &SshProfile) -> Option<CredentialKey> {
    let proxy = profile.proxy.as_ref()?;
    let user = proxy.username.as_deref().filter(|u| !u.trim().is_empty())?;
    Some(CredentialKey::proxy_password(&proxy.host, proxy.port, user))
}

#[cfg(target_os = "windows")]
fn sync_windows_parent_hwnd(shared: &Arc<RwLock<SshSharedState>>, window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(win32) = handle.as_raw()
    {
        shared
            .read()
            .credential_store
            .set_parent_window_handle(win32.hwnd.get());
    }
}

#[cfg(not(target_os = "windows"))]
fn sync_windows_parent_hwnd(_shared: &Arc<RwLock<SshSharedState>>, _window: &Window) {}

/// GPUI foreground-thread UI plugin companion to [`crate::SshPlugin`].
pub struct SshUiPlugin {
    shared: Arc<RwLock<SshSharedState>>,
    ui_state: SshUiState,
    sidebar_presence: PresenceController,
    filter_cache: SidebarFilterCache,
    pending_vault_tasks: Vec<VaultTask>,
    pending_bg_tasks: Vec<SshBgTask>,
    ui_refresh_task: Option<gpui_kit::Task<()>>,
    /// 1-second live TOTP countdown timer active ONLY while `OVERLAY_TOTP_CODE` or a Host Editor
    /// live TOTP preview is open (dropped immediately when closed/deactivated -> zero idle wakeups).
    totp_tick_task: Option<gpui_kit::Task<()>>,
}

impl SshUiPlugin {
    pub fn new(shared: Arc<RwLock<SshSharedState>>) -> Self {
        let initial_open = shared.read().sidebar_open;
        Self {
            shared,
            ui_state: SshUiState::new(),
            sidebar_presence: PresenceController::new(initial_open, &MotionPolicy::instant())
                .with_spring(SpringPreset::Smooth),
            filter_cache: SidebarFilterCache::new(),
            pending_vault_tasks: Vec::new(),
            pending_bg_tasks: Vec::new(),
            ui_refresh_task: None,
            totp_tick_task: None,
        }
    }

    fn needs_totp_tick(&self) -> bool {
        self.ui_state.totp_viewer.is_open()
            || (self.ui_state.host_draft.totp_enabled
                && !self.ui_state.host_draft.totp_secret_input.trim().is_empty())
    }

    fn invalidate_totp_viewer_session(&mut self) {
        {
            let st = self.shared.read();
            st.totp_viewer_open.store(false, Ordering::Release);
            st.totp_viewer_generation.fetch_add(1, Ordering::AcqRel);
            *st.totp_loaded_secret.write() = None;
            st.totp_tick_needed.store(false, Ordering::Release);
        }
        self.ui_state.totp_viewer.clear();
        self.totp_tick_task = None;
    }

    fn sync_totp_tick_task(&mut self, window: &Window, cx: &mut App) {
        let needs_tick = !cx.is_test() && self.needs_totp_tick();
        let (tick_needed_flag, tick_running_flag) = {
            let st = self.shared.read();
            st.totp_tick_needed.store(needs_tick, Ordering::Release);
            (
                Arc::clone(&st.totp_tick_needed),
                Arc::clone(&st.totp_tick_running),
            )
        };
        if !needs_tick {
            self.totp_tick_task = None;
            return;
        }
        if self.totp_tick_task.is_some() && tick_running_flag.load(Ordering::Acquire) {
            return;
        }
        let window_handle = window.window_handle();
        let shared = Arc::clone(&self.shared);
        tick_running_flag.store(true, Ordering::Release);
        self.totp_tick_task = Some(cx.spawn(async move |cx| {
            struct RunningReset(Arc<std::sync::atomic::AtomicBool>);
            impl Drop for RunningReset {
                fn drop(&mut self) {
                    self.0.store(false, Ordering::Release);
                }
            }
            let _running_guard = RunningReset(tick_running_flag);
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                if !shared.read().active || !tick_needed_flag.load(Ordering::Acquire) {
                    break;
                }
                if window_handle
                    .update(cx, |_, window, _| {
                        window.refresh();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn ensure_ui_refresh_task(&mut self, window: &mut Window, cx: &mut App) {
        if self.ui_refresh_task.is_some() {
            return;
        }
        let (notify, revision) = {
            let st = self.shared.read();
            (st.ui_notify(), st.ui_revision_handle())
        };
        let shared = Arc::clone(&self.shared);
        self.ui_refresh_task = Some(spawn_notify_refresh_task(
            notify,
            move || {
                shared
                    .read()
                    .active
                    .then(|| revision.load(Ordering::Acquire))
            },
            window,
            cx,
        ));
    }

    fn sync_ssh_config_watcher(&self) {
        ensure_ssh_config_watcher_task(&self.shared);
    }

    pub fn ui_state(&self) -> &SshUiState {
        &self.ui_state
    }

    #[cfg(test)]
    pub(crate) fn ui_state_mut_for_test(&mut self) -> &mut SshUiState {
        &mut self.ui_state
    }

    #[cfg(test)]
    pub(crate) fn handle_ssh_message_for_test(&mut self, msg: SshUiMessage) -> Vec<HostAction> {
        self.handle_ssh_message(msg)
    }

    #[cfg(test)]
    pub(crate) fn process_host_event_for_test(&mut self, ev: &HostEvent) -> Vec<HostAction> {
        self.process_host_event(ev)
    }

    #[cfg(test)]
    pub(crate) fn has_pending_totp_store_for_test(&self, profile_id: &ProfileId) -> bool {
        let expected = totp_credential_key(profile_id);
        self.pending_vault_tasks
            .iter()
            .any(|t| matches!(t, VaultTask::Store { key, .. } if key == &expected))
    }

    #[cfg(test)]
    pub(crate) fn invalidate_totp_viewer_for_test(&mut self) {
        self.invalidate_totp_viewer_session();
    }

    pub fn filter_cache(&self) -> &SidebarFilterCache {
        &self.filter_cache
    }

    fn is_session_legacy(&self, session_id: SessionId, view: &WorkspaceRenderView<'_>) -> bool {
        if self.ui_state.legacy_sessions.contains(&session_id) {
            return true;
        }
        if let Some(active) = view.active_session
            && active.id == session_id
            && active.target.transport_id == SSH_TRANSPORT_ID
            && SshProfile::from_session_target(&active.target).is_ok_and(|p| p.legacy_compatibility)
        {
            return true;
        }
        self.shared
            .read()
            .session_registry
            .get(session_id)
            .is_some_and(|live| live.profile().legacy_compatibility)
    }

    fn save_by_default(&self) -> bool {
        self.shared.read().credentials_settings.save_by_default
    }

    fn vault_label(&self) -> String {
        self.shared.read().vault_status.display_name.clone()
    }

    fn queue_vault_task(&mut self, task: VaultTask) {
        self.pending_vault_tasks.push(task);
    }

    fn queue_bg_task(&mut self, task: SshBgTask) {
        self.pending_bg_tasks.push(task);
    }

    fn flush_bg_tasks(&mut self, window: &Window, cx: &mut App) {
        if self.pending_bg_tasks.is_empty() {
            return;
        }
        let tasks = std::mem::take(&mut self.pending_bg_tasks);
        for task in tasks {
            match task {
                SshBgTask::ScanSshKeys => {
                    let runtime = Arc::clone(&self.shared.read().key_manager_runtime);
                    runtime.write().scanning = true;
                    let window_handle = window.window_handle();
                    cx.spawn(async move |cx| {
                        cx.background_executor()
                            .spawn(async move {
                                let dir = runtime.read().effective_ssh_dir();
                                let scanned = pawsh_ssh::SshKeyManager::list_ssh_dir_keys(&dir);
                                let mut rt = runtime.write();
                                rt.keys = scanned;
                                rt.scanning = false;
                            })
                            .await;
                        let _ = window_handle.update(cx, |_, window, _| {
                            window.refresh();
                        });
                    })
                    .detach();
                }
                SshBgTask::GenerateKeyPair { request } => {
                    let shared = Arc::clone(&self.shared);
                    let (runtime, store, use_system_store) = {
                        let st = shared.read();
                        (
                            Arc::clone(&st.key_manager_runtime),
                            Arc::clone(&st.credential_store),
                            st.credentials_settings.use_system_store,
                        )
                    };
                    {
                        let mut rt = runtime.write();
                        rt.generating = true;
                        rt.banner = None;
                    }
                    let window_handle = window.window_handle();
                    cx.spawn(async move |cx| {
                        let req_path = request.private_key_path.clone();
                        let cred_opt = use_system_store.then_some(store);
                        let outcome = cx
                            .background_executor()
                            .spawn(async move {
                                let res = run_generate_key_pair(request, cred_opt).await;
                                let dir = runtime.read().effective_ssh_dir();
                                let scanned = pawsh_ssh::SshKeyManager::list_ssh_dir_keys(&dir);
                                (res, scanned, runtime)
                            })
                            .await;
                        let (res, scanned, runtime) = outcome;
                        match res {
                            Ok((generated, saved_in_vault)) => {
                                if saved_in_vault {
                                    let account =
                                        CredentialKey::key_passphrase(&req_path).account_key();
                                    shared.write().saved_credential_hints.insert(account, true);
                                }
                                let mut rt = runtime.write();
                                rt.keys = scanned;
                                rt.generating = false;
                                rt.last_generated_path = Some(req_path.clone());
                                rt.banner = Some(format_generate_success_banner(
                                    &req_path,
                                    &generated.info.fingerprint_sha256,
                                    saved_in_vault,
                                ));
                            }
                            Err(err) => {
                                let mut rt = runtime.write();
                                rt.keys = scanned;
                                rt.generating = false;
                                rt.banner = Some(KeyManagerBanner {
                                    tone: KeyManagerBannerTone::Danger,
                                    message: err,
                                });
                            }
                        }
                        let _ = window_handle.update(cx, |_, window, _| {
                            window.refresh();
                        });
                    })
                    .detach();
                }
                SshBgTask::CopyId {
                    public_key_openssh,
                    target,
                } => {
                    let (
                        runtime,
                        registry,
                        tokio_handle,
                        target_profile,
                        credential_store,
                        credential_policy,
                        jump_profiles,
                    ) = {
                        let st = self.shared.read();
                        let profile = match &target {
                            CopyIdTarget::Profile { profile_id, .. } => st.find_profile(profile_id),
                            CopyIdTarget::LiveSession { .. } => None,
                        };
                        (
                            Arc::clone(&st.key_manager_runtime),
                            Arc::clone(&st.session_registry),
                            st.tokio_handle(),
                            profile,
                            Arc::clone(&st.credential_store),
                            st.credential_policy(),
                            st.all_profiles_for_jump_resolution(),
                        )
                    };
                    {
                        let mut rt = runtime.write();
                        rt.copying_id = true;
                        rt.banner = None;
                    }
                    let target_label = target.display_label();
                    let window_handle = window.window_handle();
                    cx.spawn(async move |cx| {
                        let connect_opts = SshConnectOptions {
                            credential_store,
                            credential_policy,
                            jump_resolver: Arc::new(ProfileJumpHostResolver::new(jump_profiles)),
                            fido2_provider: SystemFido2Provider::default_provider(),
                            ..SshConnectOptions::default()
                        };
                        let join = tokio_handle.spawn(async move {
                            run_copy_id(
                                &public_key_openssh,
                                &target,
                                &registry,
                                target_profile,
                                connect_opts,
                            )
                            .await
                        });
                        let res = cx
                            .background_executor()
                            .spawn(async move {
                                match join.await {
                                    Ok(inner) => inner,
                                    Err(err) => Err(format!("ssh-copy-id task failed: {err}")),
                                }
                            })
                            .await;
                        {
                            let mut rt = runtime.write();
                            rt.copying_id = false;
                            rt.banner = Some(match res {
                                Ok(outcome) => {
                                    format_copy_id_outcome_banner(outcome, &target_label)
                                }
                                Err(err) => KeyManagerBanner {
                                    tone: KeyManagerBannerTone::Danger,
                                    message: err,
                                },
                            });
                        }
                        let _ = window_handle.update(cx, |_, window, _| {
                            window.refresh();
                        });
                    })
                    .detach();
                }
            }
        }
    }

    fn flush_vault_tasks(&mut self, window: &Window, cx: &mut App) {
        if self.pending_vault_tasks.is_empty() {
            return;
        }
        // Under GPUI's deterministic `TestScheduler` (`#[gpui_kit::test]`), polling async OS
        // credential-manager futures (e.g. Linux `oo7`/`zbus`, whose `zruntime` helper thread
        // wakes the task's `Waker`) trips `TestScheduler::assert_correct_thread()`.
        if cx.is_test() {
            self.pending_vault_tasks.clear();
            return;
        }
        let tasks = std::mem::take(&mut self.pending_vault_tasks);
        let shared = Arc::clone(&self.shared);
        let store = Arc::clone(&shared.read().credential_store);
        let window_handle = window.window_handle();

        cx.spawn(async move |cx| {
            cx.background_executor()
                .spawn(async move {
                    for task in tasks {
                        execute_vault_task(&shared, &store, task).await;
                    }
                })
                .await;
            let _ = window_handle.update(cx, |_, window, _| {
                window.refresh();
            });
        })
        .detach();
    }

    fn queue_credential_edit(&mut self, edit: HostCredentialEdit) {
        let mut st = self.shared.write();
        if !st.credentials_settings.use_system_store {
            return;
        }
        match edit {
            HostCredentialEdit::Store { key, secret } => {
                st.saved_credential_hints.insert(key.account_key(), true);
                drop(st);
                self.queue_vault_task(VaultTask::Store { key, secret });
            }
            HostCredentialEdit::Delete { key } => {
                st.saved_credential_hints.insert(key.account_key(), false);
                drop(st);
                self.queue_vault_task(VaultTask::Delete(key));
            }
        }
    }

    fn resolve_draft_has_saved_credential(&self) -> bool {
        if self.ui_state.host_draft.has_saved_secret {
            return true;
        }
        if let Some(key) = self.ui_state.host_draft.active_credential_key()
            && let Some(&exists) = self
                .shared
                .read()
                .saved_credential_hints
                .get(&key.account_key())
        {
            return exists;
        }
        false
    }

    fn resolve_draft_has_saved_proxy_password(&self) -> bool {
        if self.ui_state.host_draft.has_saved_proxy_password {
            return true;
        }
        if let Some(key) = self.ui_state.host_draft.active_proxy_credential_key()
            && let Some(&exists) = self
                .shared
                .read()
                .saved_credential_hints
                .get(&key.account_key())
        {
            return exists;
        }
        false
    }

    fn resolve_draft_has_saved_totp_secret(&self) -> bool {
        if self.ui_state.host_draft.has_saved_totp_secret {
            return true;
        }
        if let Some(key) = self.ui_state.host_draft.active_totp_credential_key()
            && let Some(&exists) = self
                .shared
                .read()
                .saved_credential_hints
                .get(&key.account_key())
        {
            return exists;
        }
        false
    }

    fn persist_config_action(&self) -> HostAction {
        let cfg = self.shared.read().to_config();
        ACTIONS.save_config(cfg.to_toml_value())
    }

    fn toggle_sidebar(&mut self) -> Vec<HostAction> {
        let now_open = {
            let mut st = self.shared.write();
            st.sidebar_open = !st.sidebar_open;
            st.sidebar_open
        };
        self.sidebar_presence.set_open(now_open);
        if !now_open
            && matches!(
                self.ui_state.focused_input,
                Some(SshInputFocus::SidebarFilter)
            )
        {
            self.ui_state.focused_input = None;
        }
        vec![self.persist_config_action(), HostAction::NotifyPluginUi]
    }

    fn resolve_host_key(
        &mut self,
        session_id: SessionId,
        request_id: u64,
        decision: HostKeyDecision,
    ) -> Vec<HostAction> {
        let mut actions = vec![HostAction::SendTransportControl {
            session_id,
            control: SshTransportControl::HostKeyResponse {
                request_id,
                decision,
            }
            .into_transport_control(),
        }];

        if self.ui_state.advance_host_key_queue() {
            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_KEY)));
        } else if self.ui_state.active_auth.is_some() {
            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_AUTH)));
        } else if self.ui_state.active_hardware_touch.is_some() {
            actions.push(HostAction::OpenOverlay(OverlayId::new(
                OVERLAY_HARDWARE_TOUCH,
            )));
        } else {
            actions.push(HostAction::CloseOverlay);
        }
        actions.push(HostAction::NotifyPluginUi);
        actions
    }

    fn resolve_auth(
        &mut self,
        session_id: SessionId,
        request_id: u64,
        response: AuthResponse,
    ) -> Vec<HostAction> {
        let mut actions = vec![HostAction::SendTransportControl {
            session_id,
            control: SshTransportControl::AuthResponse {
                request_id,
                response,
            }
            .into_transport_control(),
        }];

        let save_default = self.save_by_default();
        if self.ui_state.advance_auth_queue(save_default) {
            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_AUTH)));
        } else if self.ui_state.active_host_key.is_some() {
            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_KEY)));
        } else if self.ui_state.active_hardware_touch.is_some() {
            actions.push(HostAction::OpenOverlay(OverlayId::new(
                OVERLAY_HARDWARE_TOUCH,
            )));
        } else {
            actions.push(HostAction::CloseOverlay);
        }
        actions.push(HostAction::NotifyPluginUi);
        actions
    }

    fn save_host_profile(
        &mut self,
        profile: SshProfile,
        credential_edit: Option<HostCredentialEdit>,
        proxy_credential_edit: Option<HostCredentialEdit>,
        totp_credential_edit: Option<HostCredentialEdit>,
        original_ssh_alias: Option<&str>,
        original_ssh_file: Option<&Path>,
    ) -> Vec<HostAction> {
        self.shared.write().upsert_profile_with_sync(
            profile,
            original_ssh_alias,
            original_ssh_file,
        );
        if let Some(edit) = credential_edit {
            self.queue_credential_edit(edit);
        }
        if let Some(edit) = proxy_credential_edit {
            self.queue_credential_edit(edit);
        }
        if let Some(edit) = totp_credential_edit {
            self.queue_credential_edit(edit);
        }
        vec![
            HostAction::CloseOverlay,
            self.persist_config_action(),
            HostAction::NotifyAppearanceChanged,
            HostAction::NotifyPluginUi,
        ]
    }

    fn apply_input_outcome(&mut self, outcome: InputOutcome) -> Vec<HostAction> {
        match outcome {
            InputOutcome::Repaint => vec![HostAction::NotifyPluginUi],
            InputOutcome::SaveHostDraft(payload) => {
                let crate::state::HostDraftSavePayload {
                    profile,
                    credential_edit,
                    proxy_credential_edit,
                    totp_credential_edit,
                    original_ssh_alias,
                    original_ssh_file,
                } = *payload;
                self.save_host_profile(
                    profile,
                    credential_edit,
                    proxy_credential_edit,
                    totp_credential_edit,
                    original_ssh_alias.as_deref(),
                    original_ssh_file.as_deref(),
                )
            }
            InputOutcome::CloseTotpViewer => {
                self.invalidate_totp_viewer_session();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            InputOutcome::CancelHostEditor
            | InputOutcome::CloseKeyManager
            | InputOutcome::CloseHostImporter
            | InputOutcome::CloseMoveToFolder => {
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            InputOutcome::ConnectQuickTarget(raw) => {
                if let Some(profile) = build_quick_connect_profile(&raw) {
                    vec![
                        HostAction::OpenTab(profile.to_session_target()),
                        HostAction::NotifyPluginUi,
                    ]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            InputOutcome::SubmitAuth {
                session_id,
                request_id,
                secret,
                remember,
            } => {
                let response = if remember {
                    AuthResponse::SubmitAndSave(secret)
                } else {
                    AuthResponse::Submit(secret)
                };
                self.resolve_auth(session_id, request_id, response)
            }
            InputOutcome::CancelAuth {
                session_id,
                request_id,
            } => self.resolve_auth(session_id, request_id, AuthResponse::Cancel),
            InputOutcome::RejectHostKey {
                session_id,
                request_id,
            } => self.resolve_host_key(session_id, request_id, HostKeyDecision::Reject),
            InputOutcome::SubmitGenerateKeyPair => {
                self.handle_ssh_message(SshUiMessage::SubmitGenerateKeyPair)
            }
            InputOutcome::PreviewImport => self.handle_ssh_message(SshUiMessage::PreviewImport),
            InputOutcome::ConfirmMoveToFolder => {
                self.handle_ssh_message(SshUiMessage::ConfirmMoveToFolder)
            }
            InputOutcome::StepMoveFolderSuggestion(delta) => {
                let folders = {
                    let st = self.shared.read();
                    collect_all_folder_paths(&st.saved_profiles)
                };
                let total = folders.len() + 1; // index 0 = Root, 1..=len = existing folders
                let next_idx = match self.ui_state.move_to_folder.selected_index {
                    None => {
                        if delta < 0 {
                            total.saturating_sub(1)
                        } else {
                            0
                        }
                    }
                    Some(cur) => {
                        if delta < 0 {
                            if cur == 0 {
                                total.saturating_sub(1)
                            } else {
                                cur - 1
                            }
                        } else {
                            (cur + 1) % total
                        }
                    }
                };
                self.ui_state.move_to_folder.selected_index = Some(next_idx);
                self.ui_state.move_to_folder.path_input = if next_idx == 0 {
                    String::new()
                } else {
                    folders.get(next_idx - 1).cloned().unwrap_or_default()
                };
                self.ui_state.clear_selection(SshInputFocus::MoveFolderPath);
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    fn handle_ssh_message(&mut self, msg: SshUiMessage) -> Vec<HostAction> {
        match msg {
            SshUiMessage::ToggleSidebar => self.toggle_sidebar(),
            SshUiMessage::ToggleNewConnectionMenu => {
                vec![HostAction::TogglePopover(OverlayId::new(
                    OVERLAY_NEW_CONNECTION_MENU,
                ))]
            }
            SshUiMessage::ToggleTypeFilterMenu => {
                vec![HostAction::TogglePopover(OverlayId::new(
                    OVERLAY_TYPE_FILTER_MENU,
                ))]
            }
            SshUiMessage::InvokeConnectionAction(command_id) => {
                vec![
                    HostAction::ClosePopover,
                    HostAction::InvokeCommand(command_id),
                ]
            }
            SshUiMessage::ConnectProfile(profile) => {
                vec![HostAction::OpenTab(profile.to_session_target())]
            }
            SshUiMessage::ConnectProfileInSplit(profile) => {
                vec![HostAction::SplitActive {
                    direction: SplitDirection::Vertical,
                    target: Some(profile.to_session_target()),
                }]
            }
            SshUiMessage::ConnectSessionTarget(target) => {
                vec![HostAction::OpenTab(target)]
            }
            SshUiMessage::ConnectSessionTargetInSplit(target) => {
                vec![HostAction::SplitActive {
                    direction: SplitDirection::Vertical,
                    target: Some(target),
                }]
            }
            SshUiMessage::ConnectQuickTarget(raw) => {
                if let Some(profile) = build_quick_connect_profile(&raw) {
                    vec![HostAction::OpenTab(profile.to_session_target())]
                } else {
                    Vec::new()
                }
            }
            SshUiMessage::SetSidebarTypeFilter(filter) => {
                self.ui_state.sidebar_type_filter = filter;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleSidebarSection(section_id) => {
                if !self.ui_state.collapsed_sections.remove(&section_id) {
                    self.ui_state.collapsed_sections.insert(section_id);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::OpenNewHostModal => {
                let sync_default = self.shared.read().should_sync_new_hosts();
                self.ui_state.open_new_host_with_sync(sync_default);
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_EDITOR)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::OpenEditHostModal(profile) => {
                let sync_enabled = self.shared.read().ssh_config_sync.enabled;
                self.ui_state
                    .open_edit_host_with_sync(&profile, sync_enabled);
                if let Some(key) = profile_credential_key(&profile) {
                    let cached = self
                        .shared
                        .read()
                        .saved_credential_hints
                        .get(&key.account_key())
                        .copied()
                        .unwrap_or(false);
                    self.ui_state.host_draft.has_saved_secret = cached;
                    if self.shared.read().credentials_settings.use_system_store {
                        self.queue_vault_task(VaultTask::ProbeExists(key));
                    }
                }
                if let Some(proxy_key) = profile_proxy_credential_key(&profile) {
                    let cached = self
                        .shared
                        .read()
                        .saved_credential_hints
                        .get(&proxy_key.account_key())
                        .copied()
                        .unwrap_or(false);
                    self.ui_state.host_draft.has_saved_proxy_password = cached;
                    if self.shared.read().credentials_settings.use_system_store {
                        self.queue_vault_task(VaultTask::ProbeExists(proxy_key));
                    }
                }
                if let Some(totp_key) = self.ui_state.host_draft.active_totp_credential_key() {
                    let cached = self
                        .shared
                        .read()
                        .saved_credential_hints
                        .get(&totp_key.account_key())
                        .copied()
                        .unwrap_or(false);
                    self.ui_state.host_draft.has_saved_totp_secret = cached;
                    if self.shared.read().credentials_settings.use_system_store {
                        self.queue_vault_task(VaultTask::ProbeExists(totp_key));
                    }
                }
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_EDITOR)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::DeleteProfile(profile_id) => {
                let (deleted, maybe_orphan_key, maybe_totp_key) = {
                    let mut st = self.shared.write();
                    let deleted_target = st
                        .saved_profiles
                        .iter()
                        .find(|p| p.id == profile_id)
                        .map(|p| (p.host.clone(), p.port, p.username.clone(), p.totp.is_some()));
                    let deleted = st.delete_profile_with_sync(&profile_id);
                    let orphan_key = if deleted
                        && st.credentials_settings.use_system_store
                        && let Some((host, port, username, _)) = deleted_target.as_ref()
                        && !st.has_other_profile_sharing_password(
                            &profile_id,
                            host,
                            *port,
                            username,
                        ) {
                        let key = CredentialKey::password(host, *port, username);
                        st.saved_credential_hints.insert(key.account_key(), false);
                        Some(key)
                    } else {
                        None
                    };
                    let totp_key = if deleted
                        && st.credentials_settings.use_system_store
                        && deleted_target
                            .as_ref()
                            .is_some_and(|(_, _, _, has_totp)| *has_totp)
                    {
                        let key = totp_credential_key(&profile_id);
                        st.saved_credential_hints.insert(key.account_key(), false);
                        Some(key)
                    } else {
                        None
                    };
                    (deleted, orphan_key, totp_key)
                };
                if let Some(key) = maybe_orphan_key {
                    self.queue_vault_task(VaultTask::Delete(key));
                }
                if let Some(key) = maybe_totp_key {
                    self.queue_vault_task(VaultTask::Delete(key));
                }
                let editing_deleted = self
                    .ui_state
                    .host_draft
                    .editing_profile_id
                    .as_ref()
                    .is_some_and(|id| id == &profile_id);
                let mut actions = Vec::new();
                if editing_deleted {
                    self.ui_state.close_host_editor();
                    actions.push(HostAction::CloseOverlay);
                }
                if deleted {
                    actions.push(self.persist_config_action());
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            SshUiMessage::SaveHostDraft(profile) => {
                let prev_alias = profile.ssh_config_alias.clone();
                let prev_file = profile.ssh_config_file.clone();
                self.ui_state.close_host_editor();
                self.save_host_profile(
                    *profile,
                    None,
                    None,
                    None,
                    prev_alias.as_deref(),
                    prev_file.as_deref(),
                )
            }
            SshUiMessage::SubmitHostEditor => match self.ui_state.host_draft.validate_and_build() {
                Ok(profile) => {
                    let credential_edit =
                        self.ui_state.host_draft.pending_credential_action(&profile);
                    let proxy_credential_edit = self
                        .ui_state
                        .host_draft
                        .pending_proxy_credential_action(&profile);
                    let totp_credential_edit = self
                        .ui_state
                        .host_draft
                        .pending_totp_credential_action(&profile);
                    let original_ssh_alias = self.ui_state.host_draft.original_ssh_alias.clone();
                    let original_ssh_file = self.ui_state.host_draft.ssh_config_file.clone();
                    self.ui_state.close_host_editor();
                    self.save_host_profile(
                        profile,
                        credential_edit,
                        proxy_credential_edit,
                        totp_credential_edit,
                        original_ssh_alias.as_deref(),
                        original_ssh_file.as_deref(),
                    )
                }
                Err(err) => {
                    self.ui_state.host_draft.validation_error = Some(err);
                    vec![HostAction::NotifyPluginUi]
                }
            },
            SshUiMessage::CancelHostEditor => {
                self.ui_state.close_host_editor();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SshUiMessage::SubmitHostKeyDecision {
                session_id,
                request_id,
                decision,
            } => self.resolve_host_key(session_id, request_id, decision),
            SshUiMessage::SubmitAuthResponse {
                session_id,
                request_id,
                secret,
            } => self.resolve_auth(session_id, request_id, AuthResponse::Submit(secret)),
            SshUiMessage::SubmitActiveAuthPrompt {
                session_id,
                request_id,
            } => {
                let remember = self
                    .ui_state
                    .active_auth
                    .as_ref()
                    .is_some_and(|p| p.can_save && self.ui_state.auth_remember_credential);
                let secret = std::mem::take(&mut self.ui_state.auth_input);
                self.ui_state.auth_input.zeroize();
                self.ui_state.clear_selection(SshInputFocus::AuthSecret);
                let response = if remember {
                    AuthResponse::SubmitAndSave(secret)
                } else {
                    AuthResponse::Submit(secret)
                };
                self.resolve_auth(session_id, request_id, response)
            }
            SshUiMessage::CancelAuthPrompt {
                session_id,
                request_id,
            } => self.resolve_auth(session_id, request_id, AuthResponse::Cancel),
            SshUiMessage::UpdateSidebarFilter(q) => {
                self.ui_state.sidebar_filter = q;
                self.ui_state.clear_selection(SshInputFocus::SidebarFilter);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleAuthVisibility => {
                self.ui_state.auth_secret_visible = !self.ui_state.auth_secret_visible;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleAuthRemember => {
                if self
                    .ui_state
                    .active_auth
                    .as_ref()
                    .is_some_and(|p| p.can_save)
                {
                    self.ui_state.auth_remember_credential =
                        !self.ui_state.auth_remember_credential;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleProfileFavorite(profile_id) => {
                if self.shared.write().toggle_favorite(&profile_id) {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            SshUiMessage::ReloadSshConfig | SshUiMessage::SyncSshConfigNow => {
                let saved_changed = self.shared.write().reconcile_from_ssh_config();
                if saved_changed {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            SshUiMessage::ToggleHostDraftSyncSshConfig => {
                self.ui_state.host_draft.sync_with_ssh_config =
                    !self.ui_state.host_draft.sync_with_ssh_config;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::PushAllSavedToSshConfig => {
                let saved_changed = self.shared.write().push_all_saved_to_ssh_config();
                if saved_changed {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            SshUiMessage::SetSshConfigSyncEnabled(enabled) => {
                let mut st = self.shared.write();
                st.ssh_config_sync.enabled = enabled;
                let _ = st.reconcile_from_ssh_config();
                drop(st);
                self.sync_ssh_config_watcher();
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetSshConfigAutoWatch(auto_watch) => {
                self.shared.write().ssh_config_sync.auto_watch = auto_watch;
                self.sync_ssh_config_watcher();
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetSshConfigSyncNewHosts(sync_new_hosts) => {
                self.shared.write().ssh_config_sync.sync_new_hosts = sync_new_hosts;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::DismissSshSyncError => {
                self.shared.write().ssh_config_sync_status.last_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::FocusInput(focus) => {
                self.ui_state.focused_input = focus;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetInputSelection {
                focus,
                anchor,
                cursor,
            } => {
                self.ui_state.set_input_selection(focus, anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftAuth(choice) => {
                self.ui_state.host_draft.auth = choice;
                self.ui_state.host_draft.secret_input.zeroize();
                self.ui_state.host_draft.secret_input.shrink_to_fit();
                self.ui_state
                    .clear_selection(SshInputFocus::HostDraft(HostDraftField::Secret));
                self.ui_state.host_draft.secret_visible = false;
                self.ui_state.host_draft.clear_saved_secret = false;
                self.ui_state.host_draft.validation_error = None;
                if let Some(key) = self.ui_state.host_draft.active_credential_key() {
                    let cached = self
                        .shared
                        .read()
                        .saved_credential_hints
                        .get(&key.account_key())
                        .copied()
                        .unwrap_or(false);
                    self.ui_state.host_draft.has_saved_secret = cached;
                    if self.shared.read().credentials_settings.use_system_store {
                        self.queue_vault_task(VaultTask::ProbeExists(key));
                    }
                } else {
                    self.ui_state.host_draft.has_saved_secret = false;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftFavorite => {
                self.ui_state.host_draft.favorite = !self.ui_state.host_draft.favorite;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftSecretVisibility => {
                self.ui_state.host_draft.secret_visible = !self.ui_state.host_draft.secret_visible;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftClearSavedSecret => {
                self.ui_state.host_draft.clear_saved_secret =
                    !self.ui_state.host_draft.clear_saved_secret;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftColorTag(tag) => {
                self.ui_state.host_draft.color_tag = tag;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftValidationError(err) => {
                self.ui_state.host_draft.validation_error = Some(err);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetUseSystemCredentialStore(enabled) => {
                self.shared.write().credentials_settings.use_system_store = enabled;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetSaveCredentialsByDefault(enabled) => {
                self.shared.write().credentials_settings.save_by_default = enabled;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetRequireOsVerification(enabled) => {
                self.shared
                    .write()
                    .credentials_settings
                    .require_os_verification = enabled;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::RefreshVaultStatus => {
                self.queue_vault_task(VaultTask::ProbeStatus);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftAgent(choice) => {
                self.ui_state.host_draft.agent_choice = choice;
                self.ui_state.host_draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftRemoteShellIntegration(mode) => {
                self.ui_state.host_draft.remote_shell_integration = mode;
                self.ui_state.host_draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftHardwareResident => {
                self.ui_state.host_draft.hardware_key_resident =
                    !self.ui_state.host_draft.hardware_key_resident;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftProxy(choice) => {
                self.ui_state.host_draft.proxy_choice = choice;
                self.ui_state.host_draft.proxy_password.zeroize();
                self.ui_state.host_draft.proxy_password.shrink_to_fit();
                self.ui_state
                    .clear_selection(SshInputFocus::HostDraft(HostDraftField::ProxyPassword));
                self.ui_state
                    .clear_selection(SshInputFocus::HostDraft(HostDraftField::ProxyPort));
                self.ui_state.host_draft.proxy_password_visible = false;
                self.ui_state.host_draft.clear_saved_proxy_password = false;
                self.ui_state.host_draft.validation_error = None;
                match choice {
                    HostProxyChoice::HttpConnect => {
                        let p = self.ui_state.host_draft.proxy_port.trim();
                        if p.is_empty() || p == "1080" {
                            self.ui_state.host_draft.proxy_port = "8080".to_string();
                        }
                    }
                    HostProxyChoice::Socks5 => {
                        let p = self.ui_state.host_draft.proxy_port.trim();
                        if p.is_empty() || p == "8080" {
                            self.ui_state.host_draft.proxy_port = "1080".to_string();
                        }
                    }
                    HostProxyChoice::None => {}
                }
                if let Some(key) = self.ui_state.host_draft.active_proxy_credential_key() {
                    let cached = self
                        .shared
                        .read()
                        .saved_credential_hints
                        .get(&key.account_key())
                        .copied()
                        .unwrap_or(false);
                    self.ui_state.host_draft.has_saved_proxy_password = cached;
                    if self.shared.read().credentials_settings.use_system_store {
                        self.queue_vault_task(VaultTask::ProbeExists(key));
                    }
                } else {
                    self.ui_state.host_draft.has_saved_proxy_password = false;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftProxyPasswordVisibility => {
                self.ui_state.host_draft.proxy_password_visible =
                    !self.ui_state.host_draft.proxy_password_visible;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftClearSavedProxyPassword => {
                self.ui_state.host_draft.clear_saved_proxy_password =
                    !self.ui_state.host_draft.clear_saved_proxy_password;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::RefreshDiscoveredAgents => {
                ensure_agents_probed_async(&self.shared, None, true);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::DismissHardwareTouch => {
                let cancelled_sid = self
                    .ui_state
                    .active_hardware_touch
                    .take()
                    .map(|p| p.session_id);
                let mut actions = Vec::new();
                if let Some(session_id) = cancelled_sid {
                    actions.push(HostAction::SendTransportControl {
                        session_id,
                        control: SshTransportControl::CancelHardwareTouch.into_transport_control(),
                    });
                }
                if self.ui_state.active_host_key.is_none() && self.ui_state.active_auth.is_none() {
                    actions.push(HostAction::CloseOverlay);
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            SshUiMessage::SetHostDraftEnvironment(choice) => {
                self.ui_state.host_draft.env_choice = choice;
                self.ui_state.host_draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::AppearanceAction {
                action,
                global_terminal,
            } => {
                match &action {
                    pawsh_ui::AppearanceEditorAction::FocusField(field) => {
                        let draft_field = match field {
                            pawsh_ui::AppearanceDraftField::FontFamily => {
                                HostDraftField::AppearanceFontFamily
                            }
                            pawsh_ui::AppearanceDraftField::BackgroundImage => {
                                HostDraftField::AppearanceBackgroundImage
                            }
                        };
                        self.ui_state.focused_input = Some(SshInputFocus::HostDraft(draft_field));
                    }
                    pawsh_ui::AppearanceEditorAction::SetFieldSelection {
                        field,
                        anchor,
                        cursor,
                    } => {
                        let draft_field = match field {
                            pawsh_ui::AppearanceDraftField::FontFamily => {
                                HostDraftField::AppearanceFontFamily
                            }
                            pawsh_ui::AppearanceDraftField::BackgroundImage => {
                                HostDraftField::AppearanceBackgroundImage
                            }
                        };
                        self.ui_state.set_input_selection(
                            SshInputFocus::HostDraft(draft_field),
                            *anchor,
                            *cursor,
                        );
                    }
                    _ => {
                        let _ = self
                            .ui_state
                            .host_draft
                            .appearance
                            .apply_action(&action, &global_terminal);
                        self.ui_state.clear_selection(SshInputFocus::HostDraft(
                            HostDraftField::AppearanceFontFamily,
                        ));
                        self.ui_state.clear_selection(SshInputFocus::HostDraft(
                            HostDraftField::AppearanceBackgroundImage,
                        ));
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftBackgroundImage(path) => {
                self.ui_state
                    .host_draft
                    .appearance
                    .background_image
                    .set_text(path);
                self.ui_state.clear_selection(SshInputFocus::HostDraft(
                    HostDraftField::AppearanceBackgroundImage,
                ));
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetReconnectEnabled(enabled) => {
                self.shared.write().reconnect_policy.enabled = enabled;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetReconnectOnWake(enabled) => {
                self.shared.write().reconnect_policy.reconnect_on_wake = enabled;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetReconnectOnNetworkChange(enabled) => {
                self.shared
                    .write()
                    .reconnect_policy
                    .reconnect_on_network_change = enabled;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetReconnectMaxAttempts(max_attempts) => {
                self.shared.write().reconnect_policy.max_attempts = max_attempts;
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::TriggerReconnectNow(session_id) => {
                vec![HostAction::SendTransportControl {
                    session_id,
                    control: SshTransportControl::ReconnectNow.into_transport_control(),
                }]
            }
            SshUiMessage::CancelSessionReconnect(session_id) => {
                vec![HostAction::SendTransportControl {
                    session_id,
                    control: SshTransportControl::CancelReconnect.into_transport_control(),
                }]
            }
            SshUiMessage::DismissReconnectNotice(session_id) => {
                self.ui_state.reconnect_notices.remove(&session_id);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::DismissSessionWarnings(session_id) => {
                self.ui_state.session_warnings.remove(&session_id);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::OpenSftpForSession { session_id, title } => {
                vec![HostAction::OpenPluginTab {
                    plugin_id: PluginId::from(PEER_SFTP_PLUGIN_ID),
                    view_id: "sftp".to_string(),
                    title,
                    icon_path: Some(IconName::FolderSync.asset_path().to_string()),
                    bound_session: session_id,
                }]
            }
            SshUiMessage::OpenTunnelsView { session_id } => {
                let lbl = localize(SshKey::SidebarQuickTunnels);
                let title = format!("SSH {lbl}");
                vec![HostAction::OpenPluginTab {
                    plugin_id: PluginId::from(PEER_TUNNELS_PLUGIN_ID),
                    view_id: "tunnels".to_string(),
                    title,
                    icon_path: Some(IconName::Route.asset_path().to_string()),
                    bound_session: session_id,
                }]
            }
            // P1.4 OpenSSH Parity toggles
            SshUiMessage::ToggleHostDraftForwardAgent => {
                self.ui_state.host_draft.forward_agent = !self.ui_state.host_draft.forward_agent;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftForwardX11 => {
                self.ui_state.host_draft.forward_x11 = !self.ui_state.host_draft.forward_x11;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftForwardX11Trusted => {
                self.ui_state.host_draft.forward_x11_trusted =
                    !self.ui_state.host_draft.forward_x11_trusted;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftGssapiAuth => {
                self.ui_state.host_draft.gssapi_authentication =
                    !self.ui_state.host_draft.gssapi_authentication;
                if !self.ui_state.host_draft.gssapi_authentication {
                    self.ui_state.host_draft.gssapi_delegate_credentials = false;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftGssapiDelegate => {
                self.ui_state.host_draft.gssapi_delegate_credentials =
                    !self.ui_state.host_draft.gssapi_delegate_credentials;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftLegacyCompatibility => {
                self.ui_state.host_draft.legacy_compatibility =
                    !self.ui_state.host_draft.legacy_compatibility;
                vec![HostAction::NotifyPluginUi]
            }
            // P4.5 Per-host TOTP config & live code viewer
            SshUiMessage::ToggleHostDraftTotpEnabled => {
                self.ui_state.host_draft.totp_enabled = !self.ui_state.host_draft.totp_enabled;
                self.ui_state.host_draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftTotpSecretVisibility => {
                self.ui_state.host_draft.totp_secret_visible =
                    !self.ui_state.host_draft.totp_secret_visible;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleHostDraftClearSavedTotpSecret => {
                self.ui_state.host_draft.clear_saved_totp_secret =
                    !self.ui_state.host_draft.clear_saved_totp_secret;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftTotpDigits(digits) => {
                self.ui_state.host_draft.totp_digits = if digits == 8 { 8 } else { 6 };
                self.ui_state.host_draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetHostDraftTotpAlgorithm(alg) => {
                self.ui_state.host_draft.totp_algorithm = alg;
                self.ui_state.host_draft.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::OpenTotpViewer(profile) => {
                let cfg = profile.totp.clone().unwrap_or_default();
                let (require_verify, generation) = {
                    let st = self.shared.read();
                    let next_gen = st.totp_viewer_generation.fetch_add(1, Ordering::AcqRel) + 1;
                    st.totp_viewer_open.store(true, Ordering::Release);
                    *st.totp_loaded_secret.write() = None;
                    (st.credentials_settings.require_os_verification, next_gen)
                };
                self.ui_state.totp_viewer.begin_open(
                    profile.id.clone(),
                    profile.display_name(),
                    profile.display_address(),
                    cfg,
                );
                self.queue_vault_task(VaultTask::LoadTotpForViewer {
                    profile_id: profile.id.clone(),
                    generation,
                    require_os_verification: require_verify,
                });
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_TOTP_CODE)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::CloseTotpViewer => {
                self.invalidate_totp_viewer_session();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SshUiMessage::MarkTotpCodeCopied(counter) => {
                self.ui_state.totp_viewer.copied_counter = Some(counter);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SyncTotpTick => Vec::new(),
            // P1.4 Built-in SSH Key Manager
            SshUiMessage::OpenKeyManager => {
                let save_default = self.save_by_default();
                self.ui_state.key_manager.prepare_open(save_default);
                self.ui_state.key_manager.active_tab = KeyManagerTab::Keys;
                self.queue_bg_task(SshBgTask::ScanSshKeys);
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_KEY_MANAGER)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::CloseKeyManager => {
                self.ui_state.close_key_manager();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetKeyManagerTab(tab) => {
                self.ui_state.key_manager.active_tab = tab;
                self.ui_state.key_manager.validation_error = None;
                if tab == KeyManagerTab::Generate {
                    self.ui_state.focused_input =
                        Some(SshInputFocus::KeyManager(KeyManagerField::Filename));
                } else if matches!(
                    self.ui_state.focused_input,
                    Some(SshInputFocus::KeyManager(_))
                ) {
                    self.ui_state.focused_input = None;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::RefreshKeyManagerKeys => {
                self.queue_bg_task(SshBgTask::ScanSshKeys);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SelectKeyManagerKey(path) => {
                self.ui_state.key_manager.selected_key_path = Some(path);
                self.ui_state.key_manager.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleKeyManagerShowMd5 => {
                self.ui_state.key_manager.show_md5 = !self.ui_state.key_manager.show_md5;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::CopyKeyPublicKey(public_key) => {
                let msg = localize(SshKey::KeymgrCopiedPublicKey);
                self.shared.read().key_manager_runtime.write().banner = Some(KeyManagerBanner {
                    tone: KeyManagerBannerTone::Success,
                    message: msg,
                });
                vec![
                    HostAction::WriteClipboard(public_key),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::StartCopyIdForKey(path) => {
                self.ui_state.key_manager.selected_key_path = Some(path);
                self.ui_state.key_manager.active_tab = KeyManagerTab::CopyId;
                self.ui_state.key_manager.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetKeyGenAlgorithm(spec) => {
                self.ui_state.key_manager.set_algorithm(spec);
                self.ui_state
                    .clear_selection(SshInputFocus::KeyManager(KeyManagerField::Filename));
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleKeyGenPassphraseVisibility => {
                self.ui_state.key_manager.passphrase_visible =
                    !self.ui_state.key_manager.passphrase_visible;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleKeyGenSavePassphrase => {
                self.ui_state.key_manager.save_passphrase_to_vault =
                    !self.ui_state.key_manager.save_passphrase_to_vault;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleKeyGenOverwriteConfirmed => {
                self.ui_state.key_manager.overwrite_confirmed =
                    !self.ui_state.key_manager.overwrite_confirmed;
                self.ui_state.key_manager.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SubmitGenerateKeyPair => {
                let ssh_dir = self
                    .shared
                    .read()
                    .key_manager_runtime
                    .read()
                    .effective_ssh_dir();
                match self.ui_state.key_manager.validate_generate(&ssh_dir) {
                    Ok(request) => {
                        self.ui_state.key_manager.selected_key_path =
                            Some(request.private_key_path.clone());
                        self.ui_state.key_manager.zeroize_secrets();
                        self.ui_state.clear_selection(SshInputFocus::KeyManager(
                            KeyManagerField::Passphrase,
                        ));
                        self.ui_state.clear_selection(SshInputFocus::KeyManager(
                            KeyManagerField::ConfirmPassphrase,
                        ));
                        self.ui_state.key_manager.validation_error = None;
                        self.queue_bg_task(SshBgTask::GenerateKeyPair { request });
                        vec![HostAction::NotifyPluginUi]
                    }
                    Err(err) => {
                        self.ui_state.key_manager.validation_error = Some(err);
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            SshUiMessage::SelectCopyIdTarget(target) => {
                self.ui_state.key_manager.selected_target = Some(target);
                self.ui_state.key_manager.validation_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SubmitCopyId => {
                let keys = self.shared.read().key_manager_runtime.read().keys.clone();
                match self.ui_state.key_manager.validate_copy_id(&keys) {
                    Ok((key_info, target)) => {
                        self.ui_state.key_manager.validation_error = None;
                        self.queue_bg_task(SshBgTask::CopyId {
                            public_key_openssh: key_info.public_key.openssh_public_key.clone(),
                            target,
                        });
                        vec![HostAction::NotifyPluginUi]
                    }
                    Err(err) => {
                        self.ui_state.key_manager.validation_error = Some(err);
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            SshUiMessage::DismissKeyManagerBanner => {
                self.shared.read().key_manager_runtime.write().banner = None;
                vec![HostAction::NotifyPluginUi]
            }
            // P1.4 Competitor Host Importers
            SshUiMessage::OpenHostImporter => {
                let existing = self.shared.read().saved_profiles.clone();
                self.ui_state
                    .host_importer
                    .refresh_duplicate_flags(&existing);
                self.ui_state.host_importer.error = None;
                self.ui_state.host_importer.banner = None;
                let active_field = self.ui_state.host_importer.active_field();
                self.ui_state.focused_input = Some(SshInputFocus::ImportHosts(active_field));
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_IMPORT_HOSTS)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::CloseHostImporter => {
                self.ui_state.close_host_importer();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetImportFormat(choice) => {
                self.ui_state.host_importer.format_choice = choice;
                self.ui_state.host_importer.error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetImportInputMode(mode) => {
                self.ui_state.host_importer.input_mode = mode;
                self.ui_state.host_importer.error = None;
                let active_field = self.ui_state.host_importer.active_field();
                self.ui_state.focused_input = Some(SshInputFocus::ImportHosts(active_field));
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetImportPasteContent(content) => {
                let normalized = content.replace("\r\n", "\n").replace('\r', "\n");
                self.ui_state.host_importer.paste_content = normalized;
                self.ui_state.host_importer.error = None;
                self.ui_state
                    .clear_selection(SshInputFocus::ImportHosts(ImportHostsField::PasteContent));
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ClearImportPasteContent => {
                self.ui_state.host_importer.paste_content.clear();
                self.ui_state.host_importer.clear_preview();
                self.ui_state
                    .clear_selection(SshInputFocus::ImportHosts(ImportHostsField::PasteContent));
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::PreviewImport => {
                let existing = self.shared.read().saved_profiles.clone();
                let _ = self.ui_state.host_importer.run_preview(&existing);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::PreviewWindowsPuttyRegistry => {
                let existing = self.shared.read().saved_profiles.clone();
                let _ = self
                    .ui_state
                    .host_importer
                    .run_windows_putty_registry_preview(&existing);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleImportHostSelected(idx) => {
                self.ui_state.host_importer.toggle_host_selected(idx);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SelectAllImportHosts(selected) => {
                self.ui_state.host_importer.set_all_selected(selected);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetImportDuplicatePolicy(policy) => {
                self.ui_state.host_importer.duplicate_policy = policy;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::CommitHostImport => {
                let changed_any = {
                    let mut st = self.shared.write();
                    match self.ui_state.host_importer.commit_import(&mut st) {
                        Ok(summary) => summary.changed_any(),
                        Err(_) => false,
                    }
                };
                if changed_any {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            SshUiMessage::DismissImportBanner => {
                self.ui_state.host_importer.banner = None;
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetLatencyEnabled(enabled) => {
                {
                    let mut st = self.shared.write();
                    st.latency_settings.enabled = enabled;
                    if !enabled {
                        st.latency_tracker.clear();
                    }
                    st.bump_ui_revision();
                }
                ensure_ssh_latency_monitor_task(&self.shared);
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::SetLatencyIntervalSecs(secs) => {
                {
                    let mut st = self.shared.write();
                    st.latency_settings.interval_secs = secs;
                    st.latency_settings.normalize();
                    st.latency_wake.notify_waiters();
                }
                ensure_ssh_latency_monitor_task(&self.shared);
                vec![self.persist_config_action(), HostAction::NotifyPluginUi]
            }
            SshUiMessage::ProbeLatencyNow => {
                self.shared.read().latency_wake.notify_waiters();
                ensure_ssh_latency_monitor_task(&self.shared);
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::ToggleFolderCollapsed(folder_path) => {
                if !self.ui_state.collapsed_folders.remove(&folder_path) {
                    self.ui_state.collapsed_folders.insert(folder_path);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SshUiMessage::MoveProfileToFolder { profile_id, folder } => {
                let changed = self
                    .shared
                    .write()
                    .move_profile_to_folder(&profile_id, folder.as_deref());
                if let Some(ref dest) = folder {
                    for ancestor in folder_ancestors(dest) {
                        self.ui_state.collapsed_folders.remove(&ancestor);
                    }
                }
                if changed {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            SshUiMessage::OpenMoveToFolderModal(profile) => {
                self.ui_state.open_move_to_folder(&profile);
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_MOVE_TO_FOLDER)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SshUiMessage::SelectMoveToFolderTarget(target) => {
                self.ui_state.move_to_folder.path_input = target.unwrap_or_default();
                self.ui_state.move_to_folder.selected_index = None;
                self.ui_state.clear_selection(SshInputFocus::MoveFolderPath);
                self.handle_ssh_message(SshUiMessage::ConfirmMoveToFolder)
            }
            SshUiMessage::ConfirmMoveToFolder => {
                let target_folder = self.ui_state.move_to_folder.resolved_target_folder();
                let profile_id = self.ui_state.move_to_folder.profile_id.clone();
                self.ui_state.close_move_to_folder();
                let mut actions = vec![HostAction::CloseOverlay];
                if let Some(pid) = profile_id {
                    let changed = self
                        .shared
                        .write()
                        .move_profile_to_folder(&pid, target_folder.as_deref());
                    if let Some(ref dest) = target_folder {
                        for ancestor in folder_ancestors(dest) {
                            self.ui_state.collapsed_folders.remove(&ancestor);
                        }
                    }
                    if changed {
                        actions.push(self.persist_config_action());
                    }
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            SshUiMessage::CloseMoveToFolder => {
                self.ui_state.close_move_to_folder();
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
        }
    }

    pub(crate) fn process_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionTransportEvent(transport_event) => {
                let Some(ssh_event) = SshPluginEvent::from_plugin_event(transport_event) else {
                    return Vec::new();
                };
                match ssh_event {
                    SshPluginEvent::HostKeyChallenge(prompt) => {
                        if self.ui_state.enqueue_host_key(prompt) {
                            vec![
                                HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_KEY)),
                                HostAction::NotifyPluginUi,
                            ]
                        } else {
                            Vec::new()
                        }
                    }
                    SshPluginEvent::AuthChallenge(prompt) => {
                        let save_default = self.save_by_default();
                        if self.ui_state.enqueue_auth(prompt, save_default) {
                            vec![
                                HostAction::OpenOverlay(OverlayId::new(OVERLAY_AUTH)),
                                HostAction::NotifyPluginUi,
                            ]
                        } else {
                            Vec::new()
                        }
                    }
                    SshPluginEvent::HardwareKeyTouchRequired {
                        session_id,
                        host,
                        key_type,
                        application,
                        fingerprint,
                    } => {
                        self.ui_state.set_hardware_touch(HardwareKeyTouchPrompt {
                            session_id,
                            host,
                            key_type,
                            application,
                            fingerprint,
                        });
                        if self.ui_state.active_host_key.is_none()
                            && self.ui_state.active_auth.is_none()
                        {
                            vec![
                                HostAction::OpenOverlay(OverlayId::new(OVERLAY_HARDWARE_TOUCH)),
                                HostAction::NotifyPluginUi,
                            ]
                        } else {
                            vec![HostAction::NotifyPluginUi]
                        }
                    }
                    SshPluginEvent::HardwareKeyTouchCleared { session_id } => {
                        let matched = self
                            .ui_state
                            .active_hardware_touch
                            .as_ref()
                            .is_some_and(|p| p.session_id == session_id);
                        if !matched {
                            return Vec::new();
                        }
                        self.ui_state.active_hardware_touch = None;
                        if self.ui_state.active_host_key.is_none()
                            && self.ui_state.active_auth.is_none()
                        {
                            vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
                        } else {
                            vec![HostAction::NotifyPluginUi]
                        }
                    }
                    SshPluginEvent::ReconnectNotice(notice) => {
                        self.ui_state
                            .reconnect_notices
                            .insert(notice.session_id, notice);
                        vec![HostAction::NotifyPluginUi]
                    }
                    SshPluginEvent::SessionWarning(warning) => {
                        self.ui_state.push_session_warning(warning);
                        vec![HostAction::NotifyPluginUi]
                    }
                    SshPluginEvent::PromptExpired {
                        session_id,
                        request_id,
                    } => {
                        let save_default = self.save_by_default();
                        if !self.ui_state.dismiss_expired_prompt(
                            session_id,
                            request_id,
                            save_default,
                        ) {
                            return Vec::new();
                        }
                        let mut actions = Vec::new();
                        if self.ui_state.active_host_key.is_some() {
                            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_KEY)));
                        } else if self.ui_state.active_auth.is_some() {
                            actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_AUTH)));
                        } else if self.ui_state.active_hardware_touch.is_some() {
                            actions.push(HostAction::OpenOverlay(OverlayId::new(
                                OVERLAY_HARDWARE_TOUCH,
                            )));
                        } else {
                            actions.push(HostAction::CloseOverlay);
                        }
                        actions.push(HostAction::NotifyPluginUi);
                        actions
                    }
                }
            }
            HostEvent::SessionClosed { session_id } => {
                let had_legacy = self.ui_state.legacy_sessions.remove(session_id);
                let had_latency = self.shared.write().latency_tracker.remove(*session_id);
                let had_notice = had_legacy
                    || had_latency
                    || self.ui_state.reconnect_notices.contains_key(session_id)
                    || self.ui_state.session_warnings.contains_key(session_id);
                let save_default = self.save_by_default();
                let (hk_changed, auth_changed, touch_cleared) = self
                    .ui_state
                    .purge_session_prompts(*session_id, save_default);
                if !hk_changed && !auth_changed && !touch_cleared {
                    return if had_notice {
                        vec![HostAction::NotifyPluginUi]
                    } else {
                        Vec::new()
                    };
                }
                let mut actions = Vec::new();
                if self.ui_state.active_host_key.is_some() {
                    actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_KEY)));
                } else if self.ui_state.active_auth.is_some() {
                    actions.push(HostAction::OpenOverlay(OverlayId::new(OVERLAY_AUTH)));
                } else if self.ui_state.active_hardware_touch.is_some() {
                    actions.push(HostAction::OpenOverlay(OverlayId::new(
                        OVERLAY_HARDWARE_TOUCH,
                    )));
                } else {
                    actions.push(HostAction::CloseOverlay);
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            HostEvent::SessionStateChanged { session_id, state } => {
                match state {
                    ConnectionState::Connected => {
                        self.shared.read().latency_wake.notify_waiters();
                        ensure_ssh_latency_monitor_task(&self.shared);
                    }
                    ConnectionState::Disconnected { .. }
                    | ConnectionState::Failed { .. }
                    | ConnectionState::Reconnecting { .. } => {
                        let removed = self.shared.write().latency_tracker.remove(*session_id);
                        if let ConnectionState::Failed { error } = state
                            && self
                                .ui_state
                                .active_auth
                                .as_ref()
                                .is_some_and(|p| p.session_id == *session_id)
                        {
                            self.ui_state.auth_error = Some(error.clone());
                            return vec![HostAction::NotifyPluginUi];
                        }
                        if removed {
                            return vec![HostAction::NotifyPluginUi];
                        }
                    }
                    ConnectionState::Connecting | ConnectionState::Authenticating => {}
                }
                Vec::new()
            }
            HostEvent::SessionOpened { session_id, target } => {
                let mut changed = false;
                if target.transport_id == SSH_TRANSPORT_ID
                    && SshProfile::from_session_target(target).is_ok_and(|p| p.legacy_compatibility)
                {
                    changed |= self.ui_state.legacy_sessions.insert(*session_id);
                }
                if matches!(
                    self.ui_state.focused_input,
                    Some(SshInputFocus::SidebarFilter)
                ) {
                    self.ui_state.focused_input = None;
                    changed = true;
                }
                if changed {
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::ActivePaneChanged(_) | HostEvent::ActiveTabChanged(_) => {
                // Release non-modal sidebar filter focus when the user focuses or opens a
                // terminal pane so terminal keyboard input and copy/paste are never hijacked.
                if matches!(
                    self.ui_state.focused_input,
                    Some(SshInputFocus::SidebarFilter)
                ) {
                    self.ui_state.focused_input = None;
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            HostEvent::CliFlag { flag, .. } => match flag.as_str() {
                CLI_OPEN_SIDEBAR => {
                    self.shared.write().sidebar_open = true;
                    self.sidebar_presence.set_immediate(true);
                    vec![HostAction::NotifyPluginUi]
                }
                CLI_NO_SIDEBAR => {
                    self.shared.write().sidebar_open = false;
                    self.sidebar_presence.set_immediate(false);
                    vec![HostAction::NotifyPluginUi]
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    fn perform_deactivate(&mut self) -> Vec<HostAction> {
        let mut actions = Vec::new();
        let had_modal = self.ui_state.active_host_key.is_some()
            || self.ui_state.active_auth.is_some()
            || self.ui_state.active_hardware_touch.is_some()
            || self.ui_state.totp_viewer.is_open()
            || self.ui_state.move_to_folder.profile_id.is_some()
            || matches!(
                self.ui_state.focused_input,
                Some(
                    SshInputFocus::HostDraft(_)
                        | SshInputFocus::KeyManager(_)
                        | SshInputFocus::ImportHosts(_)
                        | SshInputFocus::MoveFolderPath
                )
            );

        // Cancel any pending SSH prompts cleanly so background russh handshakes don't stall.
        if let Some(hk) = self.ui_state.active_host_key.take() {
            actions.push(HostAction::SendTransportControl {
                session_id: hk.session_id,
                control: SshTransportControl::HostKeyResponse {
                    request_id: hk.request_id,
                    decision: HostKeyDecision::Reject,
                }
                .into_transport_control(),
            });
        }
        while let Some(hk) = self.ui_state.queued_host_keys.pop_front() {
            actions.push(HostAction::SendTransportControl {
                session_id: hk.session_id,
                control: SshTransportControl::HostKeyResponse {
                    request_id: hk.request_id,
                    decision: HostKeyDecision::Reject,
                }
                .into_transport_control(),
            });
        }

        if let Some(auth) = self.ui_state.active_auth.take() {
            actions.push(HostAction::SendTransportControl {
                session_id: auth.session_id,
                control: SshTransportControl::AuthResponse {
                    request_id: auth.request_id,
                    response: AuthResponse::Cancel,
                }
                .into_transport_control(),
            });
        }
        while let Some(auth) = self.ui_state.queued_auths.pop_front() {
            actions.push(HostAction::SendTransportControl {
                session_id: auth.session_id,
                control: SshTransportControl::AuthResponse {
                    request_id: auth.request_id,
                    response: AuthResponse::Cancel,
                }
                .into_transport_control(),
            });
        }

        if had_modal {
            actions.push(HostAction::CloseOverlay);
        }

        self.ui_refresh_task = None;
        self.invalidate_totp_viewer_session();
        self.shared.read().notify_watcher();
        self.shared.read().latency_wake.notify_waiters();
        self.ui_state.reset_all();
        self.pending_vault_tasks.clear();
        self.pending_bg_tasks.clear();
        self.filter_cache.clear();
        self.sidebar_presence.set_immediate(false);
        actions
    }
}

impl UiPlugin for SshUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        ssh_capabilities()
    }

    fn priority(&self) -> i32 {
        10
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let open = {
            let mut st = self.shared.write();
            if !st.active
                && let Some(raw) = config
            {
                st.apply_config(SshPluginConfig::from_toml_value(Some(raw)));
            }
            st.sidebar_open
        };
        sync_windows_parent_hwnd(&self.shared, window);
        self.sidebar_presence.set_immediate(open);
        self.filter_cache.clear();
        self.queue_vault_task(VaultTask::ProbeStatus);
        self.flush_vault_tasks(window, cx);
        self.ensure_ui_refresh_task(window, cx);
        self.sync_ssh_config_watcher();
        ensure_ssh_latency_monitor_task(&self.shared);
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.perform_deactivate()
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_TRANSPORT_INTERACTION
            | HookFlags::ON_SESSION_CLOSED
            | HookFlags::ON_STATE_CHANGED
            | HookFlags::ON_ACTIVE_PANE_CHANGED
            | HookFlags::ON_ACTIVE_TAB_CHANGED
            | HookFlags::ON_SESSION_OPENED
            | HookFlags::ON_LOCALE_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if matches!(
            view.active_overlay.map(OverlayId::as_str),
            Some(
                OVERLAY_HOST_KEY
                    | OVERLAY_AUTH
                    | OVERLAY_HOST_EDITOR
                    | OVERLAY_KEY_MANAGER
                    | OVERLAY_IMPORT_HOSTS
                    | OVERLAY_TOTP_CODE
                    | OVERLAY_MOVE_TO_FOLDER
            )
        ) {
            return true;
        }
        view.active_overlay.is_none()
            && !view.settings_open
            && view.active_popover.is_none()
            && self.sidebar_presence.is_visible()
            && self.ui_state.focused_input == Some(SshInputFocus::SidebarFilter)
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(ssh_msg) = msg.downcast::<SshUiMessage>() else {
            return Vec::new();
        };
        sync_windows_parent_hwnd(&self.shared, window);
        let actions = self.handle_ssh_message(*ssh_msg);
        self.ensure_ui_refresh_task(window, cx);
        self.sync_totp_tick_task(window, cx);
        self.flush_vault_tasks(window, cx);
        self.flush_bg_tasks(window, cx);
        actions
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        sync_windows_parent_hwnd(&self.shared, window);
        let actions = self.process_host_event(event);
        self.flush_vault_tasks(window, cx);
        actions
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        sync_windows_parent_hwnd(&self.shared, window);
        if let Some(async_svc) = view.services.get::<AsyncRuntimeService>() {
            self.shared
                .write()
                .set_runtime_handle(async_svc.handle().clone());
        }
        let actions = match command_id.as_str() {
            CMD_TOGGLE_SIDEBAR => self.toggle_sidebar(),
            CMD_OPEN_SIDEBAR => {
                let opened = {
                    let mut st = self.shared.write();
                    if st.sidebar_open {
                        false
                    } else {
                        st.sidebar_open = true;
                        true
                    }
                };
                if opened {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            CMD_NEW_HOST => {
                let sync_default = self.shared.read().should_sync_new_hosts();
                self.ui_state.open_new_host_with_sync(sync_default);
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_EDITOR)),
                    HostAction::NotifyPluginUi,
                ]
            }
            CMD_SYNC_SSH_CONFIG => {
                let saved_changed = self.shared.write().reconcile_from_ssh_config();
                if saved_changed {
                    vec![self.persist_config_action(), HostAction::NotifyPluginUi]
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            CMD_KEY_MANAGER => self.handle_ssh_message(SshUiMessage::OpenKeyManager),
            CMD_IMPORT_HOSTS => self.handle_ssh_message(SshUiMessage::OpenHostImporter),
            CMD_RECONNECT => {
                if let Some(session) = view.active_session
                    && session.target.transport_id == SSH_TRANSPORT_ID
                {
                    vec![HostAction::ReconnectSession(session.id)]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        };
        self.flush_vault_tasks(window, cx);
        self.flush_bg_tasks(window, cx);
        actions
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let active_overlay = view.active_overlay.map(OverlayId::as_str);
        let sidebar_visible = self.sidebar_presence.is_visible()
            && !view.settings_open
            && view.active_popover.is_none();
        if active_overlay.is_none()
            && sidebar_visible
            && self.ui_state.focused_input == Some(SshInputFocus::SidebarFilter)
            && FormKeyDispatch::is_submit_key(keystroke)
            && let Some(entry) = resolve_direct_connect_entry(
                &self.ui_state.sidebar_filter,
                self.ui_state.sidebar_type_filter.as_deref(),
                view,
            )
        {
            return Some(vec![
                HostAction::OpenTab(entry.target),
                HostAction::NotifyPluginUi,
            ]);
        }
        let outcome = self.ui_state.handle_key_down_with_cx(
            keystroke,
            active_overlay,
            sidebar_visible,
            cx,
        )?;
        sync_windows_parent_hwnd(&self.shared, window);
        let actions = self.apply_input_outcome(outcome);
        self.sync_totp_tick_task(window, cx);
        self.flush_vault_tasks(window, cx);
        self.flush_bg_tasks(window, cx);
        Some(actions)
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let active_overlay = view.active_overlay.map(OverlayId::as_str);
        let sidebar_visible = self.sidebar_presence.is_visible()
            && !view.settings_open
            && view.active_popover.is_none();
        if self
            .ui_state
            .handle_paste(text, active_overlay, sidebar_visible)
        {
            let mut actions = Vec::with_capacity(2);
            let wants_tick = self.needs_totp_tick();
            let is_running = self.shared.read().totp_tick_running.load(Ordering::Acquire);
            if wants_tick != is_running {
                actions.push(ACTIONS.message(SshUiMessage::SyncTotpTick));
            }
            actions.push(HostAction::NotifyPluginUi);
            Some(actions)
        } else {
            None
        }
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let active_overlay = view.active_overlay.map(OverlayId::as_str);
        let sidebar_visible = self.sidebar_presence.is_visible()
            && !view.settings_open
            && view.active_popover.is_none();
        if self
            .ui_state
            .handle_text_input(text, active_overlay, sidebar_visible)
        {
            let mut actions = Vec::with_capacity(2);
            let wants_tick = self.needs_totp_tick();
            let is_running = self.shared.read().totp_tick_running.load(Ordering::Acquire);
            if wants_tick != is_running {
                actions.push(ACTIONS.message(SshUiMessage::SyncTotpTick));
            }
            actions.push(HostAction::NotifyPluginUi);
            Some(actions)
        } else {
            None
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        let active_overlay = view.active_overlay.map(OverlayId::as_str);
        let sidebar_visible = self.sidebar_presence.is_visible()
            && !view.settings_open
            && view.active_popover.is_none();
        self.ui_state
            .copy_focused_selection(active_overlay, sidebar_visible)
    }

    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        vec![TitlebarButtonDescriptor {
            id: "pawsh.ssh.sidebar".to_string(),
            owner: self.id(),
            slot: TitlebarSlot::Left,
            label: SshKey::TitlebarSidebarLabel.key().to_string(),
            icon_path: Some(IconName::Sidebar.asset_path().to_string()),
        }]
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if slot != TitlebarSlot::Left {
            return Vec::new();
        }
        // If another overlay replaced `OVERLAY_TOTP_CODE` or `OVERLAY_HOST_EDITOR` externally
        // without dispatching `CloseTotpViewer`, immediately stop the 1s tick task and wipe any
        // transient TOTP secret bytes from RAM.
        let active_ov = view.active_overlay.map(OverlayId::as_str);
        if active_ov != Some(OVERLAY_TOTP_CODE) && active_ov != Some(OVERLAY_HOST_EDITOR) {
            let st = self.shared.read();
            if st.totp_tick_needed.load(Ordering::Acquire) {
                st.totp_tick_needed.store(false, Ordering::Release);
            }
            if st.totp_viewer_open.swap(false, Ordering::AcqRel) {
                st.totp_viewer_generation.fetch_add(1, Ordering::AcqRel);
                *st.totp_loaded_secret.write() = None;
            }
        } else if active_ov != Some(OVERLAY_TOTP_CODE) {
            let st = self.shared.read();
            if st.totp_viewer_open.swap(false, Ordering::AcqRel) {
                st.totp_viewer_generation.fetch_add(1, Ordering::AcqRel);
                *st.totp_loaded_secret.write() = None;
            }
        }
        let ct = &view.theme.components;
        let motion = view.effective_motion();
        let sidebar_open = self.shared.read().sidebar_open;
        let btn_box = view.chrome_metrics().titlebar_btn_box;
        let toggle_sink = Rc::clone(sink);

        let button = div()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                IconButton::new("ssh-titlebar-toggle-sidebar", IconName::Sidebar, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(btn_box)
                    .icon_size(ICON_TOOLBAR)
                    .active(sidebar_open)
                    .tooltip_with_shortcut(
                        view.msg(SshKey::TooltipToggleSidebar),
                        if cfg!(target_os = "macos") {
                            "⌘B"
                        } else {
                            "Ctrl+Shift+B"
                        },
                    )
                    .motion(motion)
                    .on_click(move |window, cx| {
                        toggle_sink(ACTIONS.message(SshUiMessage::ToggleSidebar), window, cx);
                    }),
            )
            .into_any_element();

        vec![button]
    }

    fn render_tab_badge(
        &self,
        tab: &TabSummary,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<AnyElement> {
        if !self.shared.read().active || tab.transport_id != SSH_TRANSPORT_ID {
            return None;
        }
        let session_id = tab.focused_session_id?;
        let legacy_badge = self
            .is_session_legacy(session_id, view)
            .then(|| render_legacy_compat_badge(view));
        let latency_badge = (tab.connection_state == ConnectionState::Connected)
            .then(|| {
                let st = self.shared.read();
                st.latency_settings
                    .enabled
                    .then(|| st.latency_tracker.get(session_id).cloned())
                    .flatten()
            })
            .flatten()
            .map(|sample| {
                render_latency_badge(
                    ("ssh-tab-rtt", tab.id.as_u64()),
                    &sample,
                    LatencyBadgeVariant::Tab,
                    view,
                    view.effective_motion(),
                    None,
                )
            });
        match (legacy_badge, latency_badge) {
            (None, None) => None,
            (Some(badge), None) | (None, Some(badge)) => Some(badge),
            (Some(legacy), Some(latency)) => Some(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(4.0))
                    .flex_shrink_0()
                    .child(legacy)
                    .child(latency)
                    .into_any_element(),
            ),
        }
    }

    fn render_sidebar(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<SidebarRenderOutput> {
        let target_open = self.shared.read().sidebar_open;
        self.sidebar_presence.sync_policy(view.motion);
        if self.sidebar_presence.target_open() != target_open {
            self.sidebar_presence.set_open(target_open);
        }

        let _ = self
            .sidebar_presence
            .tick(window, view.motion, view.reduce_motion);
        if !self.sidebar_presence.is_visible() {
            return None;
        }

        let shared = self.shared.read();
        let target_width = compute_sidebar_width(shared.sidebar_width, view.viewport_metrics());
        self.filter_cache.ensure_fresh(
            &self.ui_state.sidebar_filter,
            shared.profiles_version,
            &shared.saved_profiles,
            &shared.imported_profiles,
        );

        let latency_snapshot = if shared.latency_settings.enabled {
            shared.latency_tracker.snapshot()
        } else {
            crate::latency::LatencyUiSnapshot::default()
        };

        let panel = render_ssh_sidebar(
            target_width,
            &shared.saved_profiles,
            &shared.imported_profiles,
            &self.filter_cache,
            &self.ui_state,
            &latency_snapshot,
            shared.ssh_config_sync.enabled,
            shared.ssh_config_sync_status.last_error.as_deref(),
            view,
            sink,
        );

        let is_animating = self.sidebar_presence.is_animating();
        let progress = self.sidebar_presence.clamped_value();
        let motion = view.effective_motion();
        let mut drawer_theme = view.theme.components;
        drawer_theme.surface = view.theme.sidebar_bg;
        let element = DrawerContainer::new(DrawerDock::Left, target_width, progress, &drawer_theme)
            .motion(motion)
            .child(panel)
            .into_any_element();

        Some(SidebarRenderOutput {
            element,
            is_animating,
        })
    }

    fn render_status_segments(
        &self,
        align: StatusAlign,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if align != StatusAlign::Left {
            return Vec::new();
        }
        let Some(session) = view.active_session else {
            return Vec::new();
        };
        if session.target.transport_id != SSH_TRANSPORT_ID {
            return Vec::new();
        }

        let theme = view.theme;
        let ct = &theme.components;
        let seg_h = view.chrome_metrics().status_segment_h;
        let motion = view.effective_motion();
        let session_id = session.id;
        let mut segments: Vec<AnyElement> = Vec::new();
        let mut actively_reconnecting = false;

        let is_active = self.shared.read().active;
        if is_active && self.is_session_legacy(session_id, view) {
            segments.push(render_legacy_compat_badge(view));
        }

        if is_active && session.connection_state == ConnectionState::Connected {
            let maybe_sample = {
                let st = self.shared.read();
                st.latency_settings
                    .enabled
                    .then(|| st.latency_tracker.get(session_id).cloned())
                    .flatten()
            };
            if let Some(sample) = maybe_sample {
                segments.push(render_latency_badge(
                    "ssh-statusbar-rtt",
                    &sample,
                    LatencyBadgeVariant::StatusBar,
                    view,
                    motion,
                    Some(Rc::clone(sink)),
                ));
            }
        }

        if let Some(notice) = self.ui_state.reconnect_notices.get(&session_id) {
            match &notice.state {
                ReconnectNoticeState::Reconnecting { attempt, .. } => {
                    actively_reconnecting = true;
                    let now_sink = Rc::clone(sink);
                    let cancel_sink = Rc::clone(sink);
                    let label = view.fmt(SshKey::status_reconnecting_attempt(*attempt));

                    segments.push(
                        div()
                            .id("ssh-statusbar-reconnecting-pill")
                            .h(ui_rem(seg_h))
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(ui_rem(4.0))
                            .child(
                                div()
                                    .h(ui_rem(seg_h))
                                    .px(ui_rem(7.0))
                                    .rounded(ui_rem(ct.radius_sm))
                                    .bg(theme.warning_tint())
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(ui_rem(5.0))
                                    .whitespace_nowrap()
                                    .text_size(ui_rem(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.warning)
                                    .child(
                                        StatusDot::from_tone(Tone::Warning, ct)
                                            .size(6.0)
                                            .pulsing("ssh-statusbar-reconnecting-dot", true)
                                            .motion(motion),
                                    )
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(
                                        Button::new(
                                            "ssh-statusbar-reconnect-now",
                                            view.msg(SshKey::StatusReconnectNow),
                                            ct,
                                        )
                                        .variant(ButtonVariant::Subtle)
                                        .size(ControlSize::Xs)
                                        .motion(motion)
                                        .on_click(
                                            move |window, cx| {
                                                cx.stop_propagation();
                                                now_sink(
                                                    ACTIONS.message(
                                                        SshUiMessage::TriggerReconnectNow(
                                                            session_id,
                                                        ),
                                                    ),
                                                    window,
                                                    cx,
                                                );
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(
                                        Button::new(
                                            "ssh-statusbar-reconnect-cancel",
                                            view.msg(SshKey::StatusCancel),
                                            ct,
                                        )
                                        .variant(ButtonVariant::Ghost)
                                        .size(ControlSize::Xs)
                                        .motion(motion)
                                        .on_click(
                                            move |window, cx| {
                                                cx.stop_propagation();
                                                cancel_sink(
                                                    ACTIONS.message(
                                                        SshUiMessage::CancelSessionReconnect(
                                                            session_id,
                                                        ),
                                                    ),
                                                    window,
                                                    cx,
                                                );
                                            },
                                        ),
                                    ),
                            )
                            .into_any_element(),
                    );
                }
                ReconnectNoticeState::Reconnected { .. } => {
                    let dismiss_sink = Rc::clone(sink);
                    segments.push(
                        Chip::new(
                            "ssh-statusbar-reconnected-pill",
                            view.msg(SshKey::StatusReconnected),
                            ct,
                        )
                        .tone(Tone::Success)
                        .active(true)
                        .size(ControlSize::Xs)
                        .icon(IconName::Check)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            dismiss_sink(
                                ACTIONS.message(SshUiMessage::DismissReconnectNotice(session_id)),
                                window,
                                cx,
                            );
                        })
                        .into_any_element(),
                    );
                }
                ReconnectNoticeState::Cancelled => {
                    let dismiss_sink = Rc::clone(sink);
                    segments.push(
                        Chip::new(
                            "ssh-statusbar-reconnect-cancelled-pill",
                            view.msg(SshKey::StatusReconnectCancelled),
                            ct,
                        )
                        .tone(Tone::Neutral)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            dismiss_sink(
                                ACTIONS.message(SshUiMessage::DismissReconnectNotice(session_id)),
                                window,
                                cx,
                            );
                        })
                        .into_any_element(),
                    );
                }
                ReconnectNoticeState::GaveUp { .. } => {
                    let dismiss_sink = Rc::clone(sink);
                    segments.push(
                        Chip::new(
                            "ssh-statusbar-reconnect-failed-pill",
                            view.msg(SshKey::StatusReconnectFailed),
                            ct,
                        )
                        .tone(Tone::Danger)
                        .active(true)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            dismiss_sink(
                                ACTIONS.message(SshUiMessage::DismissReconnectNotice(session_id)),
                                window,
                                cx,
                            );
                        })
                        .into_any_element(),
                    );
                }
            }
        }

        let show_reconnect = !actively_reconnecting
            && matches!(
                session.connection_state,
                ConnectionState::Disconnected { .. } | ConnectionState::Failed { .. }
            );
        if show_reconnect {
            let reconnect_sink = Rc::clone(sink);
            segments.push(
                Button::new(
                    "ssh-statusbar-reconnect",
                    view.msg(SshKey::StatusReconnect),
                    ct,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Xs)
                .icon(IconName::RefreshCw)
                .motion(motion)
                .on_click(move |window, cx| {
                    reconnect_sink(HostAction::ReconnectSession(session_id), window, cx);
                })
                .into_any_element(),
            );
        }

        if let Ok(active_profile) = SshProfile::from_session_target(&session.target)
            && active_profile.totp.as_ref().is_some_and(|t| t.enabled)
        {
            let totp_sink = Rc::clone(sink);
            let p_arc = Arc::new(active_profile);
            segments.push(
                Button::new("ssh-statusbar-totp", "TOTP", ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::ShieldCheck)
                    .tooltip(view.msg(SshKey::TooltipOpenTotp))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        totp_sink(
                            ACTIONS.message(SshUiMessage::OpenTotpViewer(Arc::clone(&p_arc))),
                            window,
                            cx,
                        );
                    })
                    .into_any_element(),
            );
        }

        segments
    }

    fn render_terminal_bar(
        &self,
        dock: TerminalBarDock,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if dock != TerminalBarDock::Top || !self.shared.read().active {
            return Vec::new();
        }
        let Some(session) = view.active_session else {
            return Vec::new();
        };
        if session.target.transport_id != SSH_TRANSPORT_ID {
            return Vec::new();
        }
        let mut bars = Vec::new();
        if self.is_session_legacy(session.id, view) {
            let host_label = SshProfile::from_session_target(&session.target)
                .map_or_else(|_| session.title.clone(), |p| p.display_name());
            bars.push(render_legacy_crypto_banner(session.id, &host_label, view));
        }
        if let Some(warnings) = self.ui_state.session_warnings.get(&session.id)
            && let Some(bar) = render_session_warning_bar(session.id, warnings, view, sink)
        {
            bars.push(bar);
        }
        bars
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_SSH.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: SshKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::Server.asset_path().to_string()),
            priority: 40,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        let mut items = vec![
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsSecVault.key()).with_keywords([
                "keychain",
                "credential manager",
                "secret service",
                "dpapi",
            ]),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsUseSystemStoreTitle.key())
                .with_section(SshKey::SettingsSecPolicy.key()),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsSaveByDefaultTitle.key())
                .with_section(SshKey::SettingsSecPolicy.key()),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsVerifyWindowsTitle.key())
                .with_section(SshKey::SettingsSecPolicy.key())
                .with_description(SshKey::SettingsVerifyWindowsDesc.key())
                .with_keywords([
                    SshKey::SettingsVerifyOtherTitle.key(),
                    "windows hello",
                    "touch id",
                    "biometric",
                ]),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsSyncEnableTitle.key())
                .with_section(SshKey::SettingsSecSync.key())
                .with_description(SshKey::SettingsSyncEnableDesc.key())
                .with_keywords([
                    SshKey::SettingsSyncWatchTitle.key(),
                    SshKey::SettingsSyncNewHostsTitle.key(),
                    SshKey::SettingsSyncNow.key(),
                    SshKey::SettingsSyncPushAll.key(),
                    "~/.ssh/config",
                    "openssh",
                ]),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsAgentsHeading.key())
                .with_section(SshKey::SettingsSecAgents.key())
                .with_keywords([
                    "ssh-agent",
                    "1password",
                    "pageant",
                    "openssh",
                    "ssh_auth_sock",
                    "fido2",
                    "yubikey",
                ]),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsReconnectEnableTitle.key())
                .with_section(SshKey::SettingsSecReconnect.key())
                .with_keywords([
                    SshKey::SettingsReconnectWakeTitle.key(),
                    SshKey::SettingsReconnectNetTitle.key(),
                    SshKey::SettingsReconnectAttemptsTitle.key(),
                    SshKey::SettingsReconnectUnlimited.key(),
                    "reconnect",
                    "keepalive",
                ]),
            SettingsSearchItem::new(TAB_SSH, SshKey::SettingsLatencyEnableTitle.key())
                .with_section(SshKey::SettingsSecLatency.key())
                .with_keywords([
                    SshKey::SettingsLatencyIntervalTitle.key(),
                    "latency",
                    "ping",
                    "rtt",
                    "ms",
                ]),
        ];
        if let Some(st) = self.shared.try_read() {
            items.push(
                SettingsSearchItem::new(TAB_SSH, st.vault_status.display_name.clone())
                    .with_section(SshKey::SettingsSecVault.key()),
            );
            for agent in &st.discovered_agents {
                items.push(
                    SettingsSearchItem::new(TAB_SSH, agent.display_name.clone())
                        .with_section(SshKey::SettingsSecAgents.key())
                        .with_keyword(agent.endpoint.display_path()),
                );
            }
            if let Some(ref p) = st.ssh_config_sync_status.config_path {
                items.push(
                    SettingsSearchItem::new(TAB_SSH, p.display().to_string())
                        .with_section(SshKey::SettingsSecSync.key()),
                );
            }
        }
        items
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_SSH {
            return None;
        }
        let handle_override = view
            .services
            .get::<AsyncRuntimeService>()
            .map(|svc| svc.handle().clone());
        ensure_agents_probed_async(&self.shared, handle_override, false);
        let (
            settings,
            vault_status,
            discovered_agents,
            reconnect_policy,
            latency_settings,
            sync_settings,
            sync_status,
        ) = {
            let st = self.shared.read();
            (
                st.credentials_settings,
                st.vault_status.clone(),
                st.discovered_agents.clone(),
                st.reconnect_policy,
                st.latency_settings,
                st.ssh_config_sync.clone(),
                st.ssh_config_sync_status.clone(),
            )
        };
        Some(render_ssh_settings_tab(
            settings,
            &vault_status,
            &discovered_agents,
            &reconnect_policy,
            latency_settings,
            &sync_settings,
            &sync_status,
            view,
            sink,
        ))
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        let vault_label = self.vault_label();
        match overlay_id.as_str() {
            OVERLAY_HOST_EDITOR => {
                let has_saved = self.resolve_draft_has_saved_credential();
                let has_saved_proxy = self.resolve_draft_has_saved_proxy_password();
                let has_saved_totp = self.resolve_draft_has_saved_totp_secret();
                let (sync_enabled, default_cfg_path) = {
                    let st = self.shared.read();
                    (st.ssh_config_sync.enabled, st.effective_ssh_config_path())
                };
                Some(render_host_editor_modal(
                    &self.ui_state,
                    &vault_label,
                    has_saved,
                    has_saved_proxy,
                    has_saved_totp,
                    sync_enabled,
                    default_cfg_path.as_deref(),
                    view,
                    sink,
                ))
            }
            OVERLAY_HOST_KEY => {
                self.ui_state.active_host_key.as_ref().map(|prompt| {
                    render_host_key_modal(prompt, self.ui_state.prompt_seq, view, sink)
                })
            }
            OVERLAY_AUTH => {
                self.ui_state.active_auth.as_ref().map(|prompt| {
                    render_auth_modal(prompt, &self.ui_state, &vault_label, view, sink)
                })
            }
            OVERLAY_HARDWARE_TOUCH => self.ui_state.active_hardware_touch.as_ref().map(|prompt| {
                render_hardware_key_touch_modal(prompt, self.ui_state.prompt_seq, view, sink)
            }),
            OVERLAY_TOTP_CODE => {
                if !self.ui_state.totp_viewer.is_open() {
                    return None;
                }
                let mut viewer = self.ui_state.totp_viewer.clone();
                if viewer.loading {
                    let st = self.shared.read();
                    let current_gen = st.totp_viewer_generation.load(Ordering::Acquire);
                    let loaded = st.totp_loaded_secret.read().clone();
                    if let Some((loaded_gen, pid, res)) = loaded
                        && loaded_gen == current_gen
                    {
                        viewer.apply_loaded_secret(&pid, res);
                    }
                }
                Some(render_totp_code_modal(&viewer, view, sink))
            }
            OVERLAY_KEY_MANAGER => {
                let (runtime, saved, imported, live_sessions, use_system_vault) = {
                    let st = self.shared.read();
                    (
                        st.key_manager_runtime.read().clone(),
                        st.saved_profiles.clone(),
                        st.imported_profiles.clone(),
                        st.session_registry.list(),
                        st.credentials_settings.use_system_store,
                    )
                };
                Some(render_key_manager_modal(
                    &self.ui_state,
                    &runtime,
                    &saved,
                    &imported,
                    &live_sessions,
                    &vault_label,
                    use_system_vault,
                    view,
                    sink,
                ))
            }
            OVERLAY_IMPORT_HOSTS => Some(render_host_importer_modal(&self.ui_state, view, sink)),
            OVERLAY_MOVE_TO_FOLDER => {
                let saved = self.shared.read().saved_profiles.clone();
                Some(render_move_to_folder_modal(
                    &self.ui_state,
                    &saved,
                    view,
                    sink,
                ))
            }
            OVERLAY_NEW_CONNECTION_MENU => {
                let stored_w = self.shared.read().sidebar_width;
                let eff_w = compute_sidebar_width(stored_w, view.viewport_metrics());
                Some(render_new_connection_menu_popover(eff_w, view, sink))
            }
            OVERLAY_TYPE_FILTER_MENU => {
                let (stored_w, ssh_count) = {
                    let st = self.shared.read();
                    (
                        st.sidebar_width,
                        st.saved_profiles.len() + st.imported_profiles.len(),
                    )
                };
                let eff_w = compute_sidebar_width(stored_w, view.viewport_metrics());
                Some(render_type_filter_popover(
                    eff_w,
                    ssh_count,
                    &self.ui_state,
                    view,
                    sink,
                ))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_ssh::{AuthPrompt, AuthPromptKind, HostKeyPrompt, HostKeyStatus, SshProfile};
    use pawsh_ui::I18nUiExt;
    use std::time::Duration;

    #[test]
    fn transport_interaction_events_queue_modals_and_emit_transport_controls() {
        let (_, mut ui) = crate::create_plugin_pair();
        let sid_a = SessionId::new();
        let sid_b = SessionId::new();

        // 1. Incoming HostKeyChallenge opens OVERLAY_HOST_KEY
        let hk_prompt = HostKeyPrompt {
            request_id: 10,
            session_id: sid_a,
            host: "prod.example.com".into(),
            port: 22,
            key_type: "ssh-ed25519".into(),
            fingerprint_sha256: "SHA256:abc".into(),
            status: HostKeyStatus::Unknown,
        };
        let ev = HostEvent::SessionTransportEvent(
            SshPluginEvent::HostKeyChallenge(hk_prompt).into_plugin_event(sid_a),
        );
        let actions = ui.process_host_event(&ev);
        assert!(matches!(
            actions.first(),
            Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_HOST_KEY
        ));

        // 2. Concurrent second host-key prompt queues without overwriting the active one
        let hk_prompt_b = HostKeyPrompt {
            request_id: 11,
            session_id: sid_b,
            host: "staging.example.com".into(),
            port: 2222,
            key_type: "ssh-ed25519".into(),
            fingerprint_sha256: "SHA256:def".into(),
            status: HostKeyStatus::Mismatch {
                expected_fingerprint: "SHA256:old".into(),
            },
        };
        let ev_b = HostEvent::SessionTransportEvent(
            SshPluginEvent::HostKeyChallenge(hk_prompt_b).into_plugin_event(sid_b),
        );
        assert!(ui.process_host_event(&ev_b).is_empty());
        assert_eq!(
            ui.ui_state().active_host_key.as_ref().unwrap().request_id,
            10
        );

        // 3. Submitting decision emits SendTransportControl and advances queue to request 11
        let actions = ui.handle_ssh_message(SshUiMessage::SubmitHostKeyDecision {
            session_id: sid_a,
            request_id: 10,
            decision: HostKeyDecision::AcceptAndSave,
        });
        assert!(matches!(
            actions.first(),
            Some(HostAction::SendTransportControl { session_id, control })
                if *session_id == sid_a
                    && SshTransportControl::from_transport_control(control)
                        == Some(SshTransportControl::HostKeyResponse {
                            request_id: 10,
                            decision: HostKeyDecision::AcceptAndSave,
                        })
        ));
        assert!(matches!(
            actions.get(1),
            Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_HOST_KEY
        ));
        assert_eq!(
            ui.ui_state().active_host_key.as_ref().unwrap().request_id,
            11
        );

        // 4. Closing session B purges its pending prompt and closes the overlay
        let actions = ui.process_host_event(&HostEvent::SessionClosed { session_id: sid_b });
        assert!(matches!(actions.first(), Some(HostAction::CloseOverlay)));
        assert!(ui.ui_state().active_host_key.is_none());

        // 5. AuthChallenge -> SubmitAuthResponse -> SendTransportControl(AuthResponse::Submit)
        let auth_ev = HostEvent::SessionTransportEvent(
            SshPluginEvent::AuthChallenge(AuthPrompt {
                request_id: 99,
                session_id: sid_a,
                host: "prod.example.com".into(),
                port: 22,
                username: "deploy".into(),
                kind: AuthPromptKind::Password,
                can_save: true,
                status_hint: None,
            })
            .into_plugin_event(sid_a),
        );
        let actions = ui.process_host_event(&auth_ev);
        assert!(matches!(
            actions.first(),
            Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_AUTH
        ));

        let actions = ui.handle_ssh_message(SshUiMessage::SubmitAuthResponse {
            session_id: sid_a,
            request_id: 99,
            secret: "hunter2".into(),
        });
        assert!(matches!(
            actions.first(),
            Some(HostAction::SendTransportControl { session_id, control })
                if *session_id == sid_a
                    && SshTransportControl::from_transport_control(control)
                        == Some(SshTransportControl::AuthResponse {
                            request_id: 99,
                            response: AuthResponse::Submit("hunter2".into()),
                        })
        ));
        assert!(matches!(actions.get(1), Some(HostAction::CloseOverlay)));
    }

    #[test]
    fn ui_messages_manage_saved_hosts_and_cli_sidebar_flags() {
        let (domain, mut ui) = crate::create_plugin_pair();
        let shared = Arc::clone(domain.shared_state());

        // CLI flag `--no-sidebar` hides sidebar immediately; `--open-sidebar` restores it
        ui.process_host_event(&HostEvent::CliFlag {
            flag: CLI_NO_SIDEBAR.to_string(),
            value: None,
        });
        assert!(!shared.read().sidebar_open);
        assert!(!ui.sidebar_presence.is_visible());

        ui.process_host_event(&HostEvent::CliFlag {
            flag: CLI_OPEN_SIDEBAR.to_string(),
            value: None,
        });
        assert!(shared.read().sidebar_open);
        assert!(ui.sidebar_presence.is_visible());

        // Saving a host draft upserts profile and emits SavePluginConfig
        let profile = SshProfile::new("web-01", "10.0.0.10", "ops");
        let pid = profile.id.clone();
        let actions = ui.handle_ssh_message(SshUiMessage::SaveHostDraft(Box::new(profile)));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(shared.read().saved_profiles.len(), 1);

        // Toggling favorite updates Arc<SshProfile> and persists
        let actions = ui.handle_ssh_message(SshUiMessage::ToggleProfileFavorite(pid.clone()));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(shared.read().saved_profiles[0].favorite);

        // Deleting removes profile and persists
        let actions = ui.handle_ssh_message(SshUiMessage::DeleteProfile(pid));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(shared.read().saved_profiles, []);
    }

    #[test]
    fn credential_vault_ui_messages_settings_tab_and_orphan_cleanup() {
        let store = Arc::new(pawsh_ssh::InMemoryCredentialStore::new());
        let (domain, mut ui) = crate::create_plugin_with_credential_store(
            Arc::clone(&store) as Arc<dyn CredentialStore>
        );
        let shared = Arc::clone(domain.shared_state());

        // Settings tab registered cleanly as "ssh" using its i18n key label.
        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].id, TAB_SSH);
        assert_eq!(tabs[0].label, SshKey::SettingsTabLabel.key());
        let reg = pawsh_core::I18nRegistry::new();
        reg.register_bundles(&PluginId::from(PLUGIN_ID), crate::i18n::BUNDLES);
        assert_eq!(
            reg.snapshot().resolve_settings_tab_label(&tabs[0]).as_ref(),
            "SSH"
        );
        // Subscribed events filter excludes high-frequency terminal output / bell / cwd hooks.
        let hooks = ui.subscribed_events();
        assert!(hooks.contains(HookFlags::ON_TRANSPORT_INTERACTION));
        assert!(hooks.contains(HookFlags::ON_SESSION_CLOSED));
        assert!(hooks.contains(HookFlags::ON_ACTIVE_PANE_CHANGED));
        assert!(!hooks.contains(HookFlags::ON_LINE_OUTPUT));
        assert!(!hooks.contains(HookFlags::ON_CWD_CHANGED));

        // Toggle credential settings.
        ui.handle_ssh_message(SshUiMessage::SetSaveCredentialsByDefault(false));
        ui.handle_ssh_message(SshUiMessage::SetRequireOsVerification(false));
        assert!(!shared.read().credentials_settings.save_by_default);
        assert!(!shared.read().credentials_settings.require_os_verification);
        ui.handle_ssh_message(SshUiMessage::SetSaveCredentialsByDefault(true));

        // Save host via SubmitHostEditor queues VaultTask::Store and never puts secret in config.toml.
        ui.ui_state.open_new_host();
        ui.ui_state.host_draft.name = "vault-a".into();
        ui.ui_state.host_draft.hostname = "10.20.30.40".into();
        ui.ui_state.host_draft.port = "22".into();
        ui.ui_state.host_draft.username = "ops".into();
        ui.ui_state.host_draft.auth = crate::HostAuthChoice::Password;
        ui.ui_state.host_draft.secret_input = "top-secret-pw".into();

        let actions = ui.handle_ssh_message(SshUiMessage::SubmitHostEditor);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(ui.ui_state.host_draft.secret_input, "");
        let cfg_toml = toml::to_string(&shared.read().to_config()).unwrap();
        assert!(!cfg_toml.contains("top-secret-pw"));
        assert!(
            ui.pending_vault_tasks
                .iter()
                .any(|t| matches!(t, VaultTask::Store { .. }))
        );
        ui.pending_vault_tasks.clear();

        // Add sibling profile sharing the exact same (host, port, username).
        let p1_id = shared.read().saved_profiles[0].id.clone();
        let mut p2 = SshProfile::new("vault-b", "10.20.30.40", "ops");
        p2.port = 22;
        p2.auth = SshAuthMethod::Password;
        let p2_id = p2.id.clone();
        shared.write().upsert_saved_profile(p2);

        // Deleting p1 must NOT queue VaultTask::Delete because p2 shares the password key.
        ui.handle_ssh_message(SshUiMessage::DeleteProfile(p1_id));
        assert!(
            !ui.pending_vault_tasks
                .iter()
                .any(|t| matches!(t, VaultTask::Delete(_)))
        );

        // Deleting p2 (the last profile) MUST queue VaultTask::Delete.
        ui.handle_ssh_message(SshUiMessage::DeleteProfile(p2_id));
        assert!(
            ui.pending_vault_tasks
                .iter()
                .any(|t| matches!(t, VaultTask::Delete(_)))
        );

        // Auth modal ToggleAuthRemember flips between SubmitAndSave and Submit.
        let sid = SessionId::new();
        ui.process_host_event(&HostEvent::SessionTransportEvent(
            SshPluginEvent::AuthChallenge(AuthPrompt {
                request_id: 7,
                session_id: sid,
                host: "10.20.30.40".into(),
                port: 22,
                username: "ops".into(),
                kind: AuthPromptKind::Password,
                can_save: true,
                status_hint: None,
            })
            .into_plugin_event(sid),
        ));
        assert!(ui.ui_state.auth_remember_credential);
        ui.ui_state.auth_input = "pw1".into();
        ui.handle_ssh_message(SshUiMessage::ToggleAuthRemember);
        assert!(!ui.ui_state.auth_remember_credential);
        let actions = ui.handle_ssh_message(SshUiMessage::SubmitActiveAuthPrompt {
            session_id: sid,
            request_id: 7,
        });
        assert!(matches!(
            actions.first(),
            Some(HostAction::SendTransportControl { control, .. })
                if SshTransportControl::from_transport_control(control)
                    == Some(SshTransportControl::AuthResponse {
                        request_id: 7,
                        response: AuthResponse::Submit("pw1".into()),
                    })
        ));
        assert_eq!(ui.ui_state.auth_input, "");

        // Re-enqueue with save_by_default = true and submit -> SubmitAndSave.
        ui.process_host_event(&HostEvent::SessionTransportEvent(
            SshPluginEvent::AuthChallenge(AuthPrompt {
                request_id: 8,
                session_id: sid,
                host: "10.20.30.40".into(),
                port: 22,
                username: "ops".into(),
                kind: AuthPromptKind::Password,
                can_save: true,
                status_hint: None,
            })
            .into_plugin_event(sid),
        ));
        ui.ui_state.auth_input = "pw2".into();
        let actions = ui.handle_ssh_message(SshUiMessage::SubmitActiveAuthPrompt {
            session_id: sid,
            request_id: 8,
        });
        assert!(matches!(
            actions.first(),
            Some(HostAction::SendTransportControl { control, .. })
                if SshTransportControl::from_transport_control(control)
                    == Some(SshTransportControl::AuthResponse {
                        request_id: 8,
                        response: AuthResponse::SubmitAndSave("pw2".into()),
                    })
        ));

        // 2FA KBI prompt with can_save=false hides remember and ignores ToggleAuthRemember.
        ui.process_host_event(&HostEvent::SessionTransportEvent(
            SshPluginEvent::AuthChallenge(AuthPrompt {
                request_id: 9,
                session_id: sid,
                host: "10.20.30.40".into(),
                port: 22,
                username: "ops".into(),
                kind: AuthPromptKind::KeyboardInteractive {
                    instruction: "2FA".into(),
                    prompt: "Code: ".into(),
                    echo: false,
                },
                can_save: false,
                status_hint: None,
            })
            .into_plugin_event(sid),
        ));
        assert!(!ui.ui_state.auth_remember_credential);
        ui.handle_ssh_message(SshUiMessage::ToggleAuthRemember);
        assert!(!ui.ui_state.auth_remember_credential);
    }

    #[test]
    fn hardware_key_touch_and_reconnect_notice_lifecycle() {
        let (_, mut ui) = crate::create_plugin_pair();
        let sid = SessionId::new();

        // 1. HardwareKeyTouchRequired opens OVERLAY_HARDWARE_TOUCH
        let touch_req = HostEvent::SessionTransportEvent(
            SshPluginEvent::HardwareKeyTouchRequired {
                session_id: sid,
                host: "prod.example.com".into(),
                key_type: "sk-ssh-ed25519@openssh.com".into(),
                application: "ssh:".into(),
                fingerprint: "SHA256:yubikey".into(),
            }
            .into_plugin_event(sid),
        );
        let actions = ui.process_host_event(&touch_req);
        assert!(matches!(
            actions.first(),
            Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_HARDWARE_TOUCH
        ));
        assert_eq!(
            ui.ui_state()
                .active_hardware_touch
                .as_ref()
                .map(|p| p.fingerprint.as_str()),
            Some("SHA256:yubikey")
        );

        // 2. HardwareKeyTouchCleared closes the overlay
        let touch_clear = HostEvent::SessionTransportEvent(
            SshPluginEvent::HardwareKeyTouchCleared { session_id: sid }.into_plugin_event(sid),
        );
        let actions = ui.process_host_event(&touch_clear);
        assert!(matches!(actions.first(), Some(HostAction::CloseOverlay)));
        assert!(ui.ui_state().active_hardware_touch.is_none());

        // 3. ReconnectNotice stores notice; Now & Cancel emit SshTransportControl
        let notice = pawsh_ssh::ReconnectNotice {
            session_id: sid,
            host: "prod.example.com".into(),
            state: ReconnectNoticeState::Reconnecting {
                attempt: 2,
                next_retry_ms: 1_000,
                reason: "network changed".into(),
            },
        };
        let notice_ev = HostEvent::SessionTransportEvent(
            SshPluginEvent::ReconnectNotice(notice.clone()).into_plugin_event(sid),
        );
        let actions = ui.process_host_event(&notice_ev);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert_eq!(ui.ui_state().reconnect_notices.get(&sid), Some(&notice));

        let now_actions = ui.handle_ssh_message(SshUiMessage::TriggerReconnectNow(sid));
        assert!(matches!(
            now_actions.first(),
            Some(HostAction::SendTransportControl { session_id, control })
                if *session_id == sid
                    && SshTransportControl::from_transport_control(control)
                        == Some(SshTransportControl::ReconnectNow)
        ));

        let cancel_actions = ui.handle_ssh_message(SshUiMessage::CancelSessionReconnect(sid));
        assert!(matches!(
            cancel_actions.first(),
            Some(HostAction::SendTransportControl { session_id, control })
                if *session_id == sid
                    && SshTransportControl::from_transport_control(control)
                        == Some(SshTransportControl::CancelReconnect)
        ));

        // 4. SessionClosed clears notice cleanly
        let close_actions = ui.process_host_event(&HostEvent::SessionClosed { session_id: sid });
        assert!(
            close_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert!(!ui.ui_state().reconnect_notices.contains_key(&sid));
    }

    #[test]
    fn reconnect_policy_proxy_vault_and_peer_plugin_tabs() {
        let store = Arc::new(pawsh_ssh::InMemoryCredentialStore::new());
        let (domain, mut ui) = crate::create_plugin_with_credential_store(
            Arc::clone(&store) as Arc<dyn CredentialStore>
        );
        let shared = Arc::clone(domain.shared_state());

        // 1. Reconnect policy settings update shared state and persist config
        let actions = ui.handle_ssh_message(SshUiMessage::SetReconnectEnabled(false));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(!shared.read().reconnect_policy.enabled);

        ui.handle_ssh_message(SshUiMessage::SetReconnectEnabled(true));
        ui.handle_ssh_message(SshUiMessage::SetReconnectOnWake(false));
        ui.handle_ssh_message(SshUiMessage::SetReconnectOnNetworkChange(false));
        ui.handle_ssh_message(SshUiMessage::SetReconnectMaxAttempts(20));
        {
            let st = shared.read();
            assert!(st.reconnect_policy.enabled);
            assert!(!st.reconnect_policy.reconnect_on_wake);
            assert!(!st.reconnect_policy.reconnect_on_network_change);
            assert_eq!(st.reconnect_policy.max_attempts, 20);
        }

        // 2. Host editor saves proxy password to VaultTask::Store (never TOML) + environment tag
        ui.ui_state.open_new_host();
        ui.ui_state.host_draft.name = "corp-prod".into();
        ui.ui_state.host_draft.hostname = "10.99.0.1".into();
        ui.ui_state.host_draft.username = "deploy".into();
        ui.handle_ssh_message(SshUiMessage::SetHostDraftProxy(HostProxyChoice::Socks5));
        assert_eq!(ui.ui_state.host_draft.proxy_port, "1080");
        ui.ui_state.host_draft.proxy_host = "proxy.corp.local".into();
        ui.ui_state.host_draft.proxy_username = "puser".into();
        ui.ui_state.host_draft.proxy_password = "super-proxy-secret".into();
        ui.handle_ssh_message(SshUiMessage::SetHostDraftEnvironment(
            crate::HostEnvironmentChoice::Production,
        ));

        let actions = ui.handle_ssh_message(SshUiMessage::SubmitHostEditor);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(ui.ui_state.host_draft.proxy_password, "");

        let expected_proxy_key = CredentialKey::proxy_password("proxy.corp.local", 1080, "puser");
        assert!(ui.pending_vault_tasks.iter().any(|t| matches!(
            t,
            VaultTask::Store { key, .. } if key == &expected_proxy_key
        )));

        let cfg_toml = toml::to_string(&shared.read().to_config()).unwrap();
        assert!(!cfg_toml.contains("super-proxy-secret"));
        let saved = Arc::clone(&shared.read().saved_profiles[0]);
        assert_eq!(saved.to_session_target().env_tag.as_deref(), Some("prod"));

        // Opening edit modal probes proxy credential key too
        ui.pending_vault_tasks.clear();
        ui.handle_ssh_message(SshUiMessage::OpenEditHostModal(saved));
        assert!(ui.pending_vault_tasks.iter().any(|t| matches!(
            t,
            VaultTask::ProbeExists(key) if key == &expected_proxy_key
        )));

        // 3. Quick SFTP and Tunnels buttons emit exact peer OpenPluginTab actions
        let sid = SessionId::new();
        let sftp_actions = ui.handle_ssh_message(SshUiMessage::OpenSftpForSession {
            session_id: Some(sid),
            title: "SFTP: corp-prod".into(),
        });
        assert!(matches!(
            sftp_actions.first(),
            Some(HostAction::OpenPluginTab {
                plugin_id,
                view_id,
                bound_session,
                ..
            }) if plugin_id.as_str() == PEER_SFTP_PLUGIN_ID
                && view_id == "sftp"
                && *bound_session == Some(sid)
        ));

        let tunnels_actions = ui.handle_ssh_message(SshUiMessage::OpenTunnelsView {
            session_id: Some(sid),
        });
        assert!(matches!(
            tunnels_actions.first(),
            Some(HostAction::OpenPluginTab {
                plugin_id,
                view_id,
                bound_session,
                ..
            }) if plugin_id.as_str() == PEER_TUNNELS_PLUGIN_ID
                && view_id == "tunnels"
                && *bound_session == Some(sid)
        ));
    }

    #[test]
    fn sidebar_presence_controller_preserves_animating_flag_and_retargets_smoothly() {
        let (_, mut ui) = crate::create_plugin_pair();
        let balanced = MotionPolicy::balanced();
        ui.sidebar_presence.sync_policy(&balanced);
        ui.sidebar_presence.set_immediate(false);
        assert!(!ui.sidebar_presence.is_visible());
        assert!(!ui.sidebar_presence.is_animating());

        let t0 = std::time::Instant::now();
        ui.sidebar_presence.set_open_at(true, t0);
        assert!(ui.sidebar_presence.is_visible());
        assert!(ui.sidebar_presence.is_animating());

        // Advance partway through opening: progress moves smoothly, still animating (SIGWINCH deferred).
        ui.sidebar_presence
            .advance_to(t0 + Duration::from_millis(60));
        let mid = ui.sidebar_presence.clamped_value();
        assert!(mid > 0.05 && mid < 0.99, "unexpected mid progress {mid}");
        assert!(ui.sidebar_presence.is_animating());

        // Rapid reverse mid-flight stays visible and continues animating smoothly back to 0.
        ui.sidebar_presence
            .set_open_at(false, t0 + Duration::from_millis(60));
        assert!(ui.sidebar_presence.is_animating());
        assert!(ui.sidebar_presence.is_visible());

        // Advance to settle closed across realistic 16ms frame ticks.
        let mut cursor = t0 + Duration::from_millis(60);
        for _ in 0..80 {
            cursor += Duration::from_millis(16);
            ui.sidebar_presence.advance_to(cursor);
            if !ui.sidebar_presence.is_animating() {
                break;
            }
        }
        assert!(!ui.sidebar_presence.is_animating());
        assert!(!ui.sidebar_presence.is_visible());
    }

    #[test]
    fn sidebar_filter_focus_clears_on_terminal_pane_focus_and_session_open() {
        let (_, mut ui) = crate::create_plugin_pair();
        ui.ui_state.focused_input = Some(SshInputFocus::SidebarFilter);

        let pane_actions =
            ui.process_host_event(&HostEvent::ActivePaneChanged(pawsh_core::PaneId::new()));
        assert_eq!(ui.ui_state.focused_input, None);
        assert!(
            pane_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );

        ui.ui_state.focused_input = Some(SshInputFocus::SidebarFilter);
        let tab_actions =
            ui.process_host_event(&HostEvent::ActiveTabChanged(pawsh_core::TabId::new()));
        assert_eq!(ui.ui_state.focused_input, None);
        assert!(
            tab_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );

        ui.ui_state.focused_input = Some(SshInputFocus::SidebarFilter);
        let open_actions = ui.process_host_event(&HostEvent::SessionOpened {
            session_id: SessionId::new(),
            target: pawsh_core::SessionTarget::local(&pawsh_core::LocalShellConfig::default()),
        });
        assert_eq!(ui.ui_state.focused_input, None);
        assert!(
            open_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );

        // Modal inputs (e.g. AuthSecret) MUST NOT be blurred when SessionOpened fires.
        ui.ui_state.focused_input = Some(SshInputFocus::AuthSecret);
        let _ = ui.process_host_event(&HostEvent::SessionOpened {
            session_id: SessionId::new(),
            target: pawsh_core::SessionTarget::local(&pawsh_core::LocalShellConfig::default()),
        });
        assert_eq!(ui.ui_state.focused_input, Some(SshInputFocus::AuthSecret));
    }

    #[test]
    fn openssh_parity_editor_toggles_and_key_manager_and_importer_ui_messages() {
        let dir = std::env::temp_dir().join(format!(
            "pawsh-ui-p14-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let store = Arc::new(pawsh_ssh::InMemoryCredentialStore::new());
        let (domain, mut ui) = crate::create_plugin_with_credential_store(
            Arc::clone(&store) as Arc<dyn CredentialStore>
        );
        let shared = Arc::clone(domain.shared_state());
        {
            let mut st = shared.write();
            st.ssh_config_path_override = Some(dir.join("ssh_config"));
            st.ssh_config_sync.enabled = false;
            st.key_manager_runtime.write().ssh_dir_override = Some(dir.clone());
        }

        // 1. OpenSSH parity toggles & SubmitHostEditor persist all fields into SshSharedState.
        ui.ui_state.open_new_host();
        ui.ui_state.host_draft.name = "bastion-ssm".into();
        ui.ui_state.host_draft.hostname = "i-0deadbeef".into();
        ui.ui_state.host_draft.username = "ec2-user".into();
        ui.ui_state.host_draft.proxy_command = "aws ssm start-session --target %h".into();
        ui.ui_state.host_draft.certificate_files = "~/.ssh/id_ed25519-cert.pub".into();
        ui.ui_state.host_draft.set_env = "COLORTERM=truecolor".into();
        ui.ui_state.host_draft.send_env = "LANG LC_*".into();
        ui.handle_ssh_message(SshUiMessage::ToggleHostDraftForwardAgent);
        ui.handle_ssh_message(SshUiMessage::ToggleHostDraftForwardX11);
        ui.handle_ssh_message(SshUiMessage::ToggleHostDraftForwardX11Trusted);
        ui.handle_ssh_message(SshUiMessage::ToggleHostDraftGssapiAuth);
        ui.handle_ssh_message(SshUiMessage::ToggleHostDraftGssapiDelegate);

        let save_actions = ui.handle_ssh_message(SshUiMessage::SubmitHostEditor);
        assert!(
            save_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        {
            let st = shared.read();
            assert_eq!(st.saved_profiles.len(), 1);
            let p = &st.saved_profiles[0];
            assert_eq!(
                p.proxy_command.as_deref(),
                Some("aws ssm start-session --target %h")
            );
            assert_eq!(
                p.certificate_files,
                vec![std::path::PathBuf::from("~/.ssh/id_ed25519-cert.pub")]
            );
            assert!(p.forward_agent);
            assert!(p.forward_x11);
            assert!(p.forward_x11_trusted);
            assert_eq!(p.set_env, vec![("COLORTERM".into(), "truecolor".into())]);
            assert_eq!(p.send_env, vec!["LANG".to_string(), "LC_*".to_string()]);
            assert!(p.gssapi_authentication);
            assert!(p.gssapi_delegate_credentials);
        }

        // 2. Key Manager UI flow: open -> scan -> copy public key -> generate -> copy-id queueing.
        let open_km = ui.handle_ssh_message(SshUiMessage::OpenKeyManager);
        assert!(matches!(
            open_km.first(),
            Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_KEY_MANAGER
        ));
        assert!(
            ui.pending_bg_tasks
                .iter()
                .any(|t| matches!(t, SshBgTask::ScanSshKeys))
        );
        ui.pending_bg_tasks.clear();

        // Generate a real Ed25519 key in temp dir & scan it into runtime.
        let key_path = dir.join("id_ed25519");
        let generated = pawsh_ssh::SshKeyManager::generate_and_save(
            pawsh_ssh::KeyAlgorithmSpec::Ed25519,
            &key_path,
            "test@pawsh",
            None,
            true,
        )
        .unwrap();
        shared.read().key_manager_runtime.write().scan_now();
        assert_eq!(shared.read().key_manager_runtime.read().keys.len(), 1);

        // Copy Public Key emits HostAction::WriteClipboard with exact OpenSSH key line.
        let copy_actions = ui.handle_ssh_message(SshUiMessage::CopyKeyPublicKey(
            generated.public_key_openssh.clone(),
        ));
        assert!(matches!(
            copy_actions.first(),
            Some(HostAction::WriteClipboard(text)) if text == &generated.public_key_openssh
        ));

        // SubmitGenerateKeyPair validates, zeroizes passphrase, and queues GenerateKeyPair task.
        ui.handle_ssh_message(SshUiMessage::SetKeyManagerTab(KeyManagerTab::Generate));
        ui.ui_state.key_manager.filename = "id_work_ed25519".into();
        ui.ui_state.key_manager.passphrase = "pass123".into();
        ui.ui_state.key_manager.confirm_passphrase = "pass123".into();
        ui.handle_ssh_message(SshUiMessage::SubmitGenerateKeyPair);
        assert_eq!(ui.ui_state.key_manager.passphrase, "");
        assert!(
            ui.pending_bg_tasks
                .iter()
                .any(|t| matches!(t, SshBgTask::GenerateKeyPair { .. }))
        );
        ui.pending_bg_tasks.clear();

        // StartCopyIdForKey + SelectCopyIdTarget + SubmitCopyId queues CopyId background task.
        ui.handle_ssh_message(SshUiMessage::StartCopyIdForKey(key_path));
        assert_eq!(ui.ui_state.key_manager.active_tab, KeyManagerTab::CopyId);
        let prof_id = shared.read().saved_profiles[0].id.clone();
        ui.handle_ssh_message(SshUiMessage::SelectCopyIdTarget(CopyIdTarget::Profile {
            profile_id: prof_id,
            label: "bastion-ssm".into(),
            address: "ec2-user@i-0deadbeef".into(),
            is_imported: false,
        }));
        ui.handle_ssh_message(SshUiMessage::SubmitCopyId);
        assert!(
            ui.pending_bg_tasks
                .iter()
                .any(|t| matches!(t, SshBgTask::CopyId { .. }))
        );
        ui.pending_bg_tasks.clear();

        // 3. Competitor Host Importer UI messages: open -> paste -> preview -> commit -> SavePluginConfig.
        let open_imp = ui.handle_ssh_message(SshUiMessage::OpenHostImporter);
        assert!(matches!(
            open_imp.first(),
            Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_IMPORT_HOSTS
        ));
        ui.handle_ssh_message(SshUiMessage::SetImportInputMode(
            crate::ImportInputMode::Paste,
        ));
        ui.handle_ssh_message(SshUiMessage::SetImportPasteContent(
            "Label,Hostname,Port,Username,Groups\nweb-eu,10.80.0.10,2222,deploy,EU\n".into(),
        ));
        ui.handle_ssh_message(SshUiMessage::PreviewImport);
        assert_eq!(ui.ui_state.host_importer.preview_entries.len(), 1);
        assert_eq!(
            ui.ui_state.host_importer.detected_format,
            Some(pawsh_ssh::ImportSourceFormat::TermiusCsv)
        );
        let commit_actions = ui.handle_ssh_message(SshUiMessage::CommitHostImport);
        assert!(
            commit_actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(shared.read().saved_profiles.len(), 2);
        assert!(
            shared
                .read()
                .saved_profiles
                .iter()
                .any(|p| p.name == "web-eu" && p.port == 2222)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    struct MockConnectionProvider {
        id: &'static str,
        meta: pawsh_plugin_api::ConnectionProviderMeta,
        actions: Vec<pawsh_plugin_api::ConnectionCreateAction>,
        entries: Vec<pawsh_plugin_api::QuickConnectEntry>,
        direct_prefix: &'static str,
    }

    impl pawsh_plugin_api::QuickConnectProvider for MockConnectionProvider {
        fn provider_id(&self) -> &'static str {
            self.id
        }

        fn parse_direct_target(&self, query: &str) -> Option<pawsh_plugin_api::QuickConnectEntry> {
            let trimmed = query.trim();
            if trimmed.to_ascii_lowercase().starts_with(self.direct_prefix) {
                let mut target = pawsh_core::SessionTarget::local_default();
                target.transport_id = self.id.to_string();
                target.label = trimmed.to_string();
                Some(pawsh_plugin_api::QuickConnectEntry {
                    id: format!("{}:direct:{trimmed}", self.id),
                    provider_id: self.id.to_string(),
                    title: format!("Connect {trimmed}"),
                    subtitle: trimmed.to_string(),
                    badge: Some(self.meta.short_name.clone()),
                    icon_path: self.meta.icon_path.clone(),
                    color_tag: None,
                    favorite: false,
                    is_direct: true,
                    target,
                    edit_command: None,
                    delete_command: None,
                })
            } else {
                None
            }
        }

        fn search_entries(&self, query: &str) -> Vec<pawsh_plugin_api::QuickConnectEntry> {
            let q = query.trim().to_ascii_lowercase();
            self.entries
                .iter()
                .filter(|e| {
                    q.is_empty()
                        || e.title.to_ascii_lowercase().contains(&q)
                        || e.subtitle.to_ascii_lowercase().contains(&q)
                })
                .cloned()
                .collect()
        }

        fn provider_meta(&self) -> pawsh_plugin_api::ConnectionProviderMeta {
            self.meta.clone()
        }

        fn create_actions(&self) -> Vec<pawsh_plugin_api::ConnectionCreateAction> {
            self.actions.clone()
        }
    }

    fn make_mock_telnet_provider(
        with_entry: bool,
    ) -> Arc<dyn pawsh_plugin_api::QuickConnectProvider> {
        let mut target = pawsh_core::SessionTarget::local_default();
        target.transport_id = "telnet".to_string();
        target.label = "Core Switch".to_string();
        let entries = if with_entry {
            vec![pawsh_plugin_api::QuickConnectEntry {
                id: "telnet:host:sw1".to_string(),
                provider_id: "telnet".to_string(),
                title: "Core Switch".to_string(),
                subtitle: "10.0.0.1:23".to_string(),
                badge: Some("Telnet".to_string()),
                icon_path: Some("icons/terminal.svg".to_string()),
                color_tag: Some("#3B82F6".to_string()),
                favorite: true,
                is_direct: false,
                target,
                edit_command: None,
                delete_command: None,
            }]
        } else {
            Vec::new()
        };
        Arc::new(MockConnectionProvider {
            id: "telnet",
            meta: pawsh_plugin_api::ConnectionProviderMeta {
                provider_id: "telnet".to_string(),
                display_name: "Telnet / Raw TCP".to_string(),
                short_name: "Telnet/TCP".to_string(),
                icon_path: Some("icons/terminal.svg".to_string()),
                transport_schemes: vec!["telnet".to_string(), "tcp".to_string()],
                primary_create_command: Some(CommandId::new("pawsh.telnet.connect")),
                refresh_command: None,
                priority: 20,
                show_when_empty_in_filter: true,
            },
            actions: vec![
                pawsh_plugin_api::ConnectionCreateAction {
                    id: "pawsh.telnet.connect".to_string(),
                    label: "Telnet Connection".to_string(),
                    description: Some("RFC 854 interactive session".to_string()),
                    icon_path: Some("icons/terminal.svg".to_string()),
                    command_id: CommandId::new("pawsh.telnet.connect"),
                    shortcut_hint: None,
                    priority: 20,
                },
                pawsh_plugin_api::ConnectionCreateAction {
                    id: "pawsh.telnet.connect_raw_tcp".to_string(),
                    label: "Raw TCP Socket".to_string(),
                    description: Some("Direct TCP stream".to_string()),
                    icon_path: Some("icons/terminal.svg".to_string()),
                    command_id: CommandId::new("pawsh.telnet.connect_raw_tcp"),
                    shortcut_hint: None,
                    priority: 21,
                },
            ],
            entries,
            direct_prefix: "telnet://",
        })
    }

    fn make_mock_serial_provider() -> Arc<dyn pawsh_plugin_api::QuickConnectProvider> {
        let mut target = pawsh_core::SessionTarget::local_default();
        target.transport_id = "serial".to_string();
        target.label = "COM3".to_string();
        Arc::new(MockConnectionProvider {
            id: "serial",
            meta: pawsh_plugin_api::ConnectionProviderMeta {
                provider_id: "serial".to_string(),
                display_name: "Serial Ports".to_string(),
                short_name: "Serial".to_string(),
                icon_path: Some("icons/sliders.svg".to_string()),
                transport_schemes: vec!["serial".to_string()],
                primary_create_command: Some(CommandId::new("pawsh.serial.open_panel")),
                refresh_command: Some(CommandId::new("pawsh.serial.refresh_ports")),
                priority: 30,
                show_when_empty_in_filter: true,
            },
            actions: vec![pawsh_plugin_api::ConnectionCreateAction {
                id: "pawsh.serial.open_panel".to_string(),
                label: "Serial Port".to_string(),
                description: Some("COM / tty UART".to_string()),
                icon_path: Some("icons/sliders.svg".to_string()),
                command_id: CommandId::new("pawsh.serial.open_panel"),
                shortcut_hint: None,
                priority: 30,
            }],
            entries: vec![pawsh_plugin_api::QuickConnectEntry {
                id: "serial:port:COM3".to_string(),
                provider_id: "serial".to_string(),
                title: "COM3".to_string(),
                subtitle: "115200 8N1".to_string(),
                badge: Some("Serial Port".to_string()),
                icon_path: Some("icons/sliders.svg".to_string()),
                color_tag: None,
                favorite: false,
                is_direct: false,
                target,
                edit_command: None,
                delete_command: None,
            }],
            direct_prefix: "serial://",
        })
    }

    #[test]
    fn new_connection_submenu_and_multi_protocol_sidebar_messages_work_cleanly() {
        let (_, mut ui) = crate::create_plugin_pair();

        // 1. Toggle submenu & type-filter popovers
        let toggle = ui.handle_ssh_message(SshUiMessage::ToggleNewConnectionMenu);
        assert!(matches!(
            toggle.as_slice(),
            [HostAction::TogglePopover(id)] if id.as_str() == OVERLAY_NEW_CONNECTION_MENU
        ));
        let toggle_filter = ui.handle_ssh_message(SshUiMessage::ToggleTypeFilterMenu);
        assert!(matches!(
            toggle_filter.as_slice(),
            [HostAction::TogglePopover(id)] if id.as_str() == OVERLAY_TYPE_FILTER_MENU
        ));

        // 2. Invoke connection action closes popover then invokes target plugin command
        let invoke = ui.handle_ssh_message(SshUiMessage::InvokeConnectionAction(CommandId::new(
            "pawsh.serial.open_panel",
        )));
        assert!(matches!(
            invoke.as_slice(),
            [HostAction::ClosePopover, HostAction::InvokeCommand(cmd)]
                if cmd.as_str() == "pawsh.serial.open_panel"
        ));

        // 3. Connect generic non-SSH SessionTarget in tab & vertical split
        let mut target = pawsh_core::SessionTarget::local_default();
        target.transport_id = "telnet".to_string();
        target.label = "Core Switch".to_string();
        let open_tab = ui.handle_ssh_message(SshUiMessage::ConnectSessionTarget(target.clone()));
        assert!(matches!(
            open_tab.as_slice(),
            [HostAction::OpenTab(t)] if t.transport_id == "telnet"
        ));
        let split = ui.handle_ssh_message(SshUiMessage::ConnectSessionTargetInSplit(target));
        assert!(matches!(
            split.as_slice(),
            [HostAction::SplitActive {
                direction: SplitDirection::Vertical,
                target: Some(t),
            }] if t.transport_id == "telnet"
        ));

        // 4. Connection type filter & section collapse toggles + reset_all cleanup
        let filter_set =
            ui.handle_ssh_message(SshUiMessage::SetSidebarTypeFilter(Some("telnet".into())));
        assert_eq!(ui.ui_state.sidebar_type_filter.as_deref(), Some("telnet"));
        assert!(matches!(
            filter_set.as_slice(),
            [HostAction::NotifyPluginUi]
        ));

        let collapse_on =
            ui.handle_ssh_message(SshUiMessage::ToggleSidebarSection("provider:telnet".into()));
        assert!(ui.ui_state.collapsed_sections.contains("provider:telnet"));
        assert!(matches!(
            collapse_on.as_slice(),
            [HostAction::NotifyPluginUi]
        ));

        let _ = ui.handle_ssh_message(SshUiMessage::ToggleSidebarSection("provider:telnet".into()));
        assert!(!ui.ui_state.collapsed_sections.contains("provider:telnet"));

        ui.ui_state
            .collapsed_sections
            .insert("provider:serial".into());
        ui.ui_state.reset_all();
        assert_eq!(ui.ui_state.sidebar_type_filter, None);
        assert_eq!(
            ui.ui_state.collapsed_sections,
            std::collections::HashSet::new()
        );
    }

    #[test]
    fn submenu_actions_and_direct_targets_follow_enabled_providers_and_type_filter() {
        let (domain, _) = crate::create_plugin_pair();
        domain.shared_state().write().active = true;
        let ssh_provider: Arc<dyn pawsh_plugin_api::QuickConnectProvider> = Arc::new(
            crate::SshQuickConnectProvider::new(Arc::clone(domain.shared_state())),
        );
        let telnet_provider = make_mock_telnet_provider(true);
        let serial_provider = make_mock_serial_provider();

        // All three enabled: SSH + Telnet/Raw TCP + Serial appear in priority order
        let all_providers = vec![
            Arc::clone(&serial_provider),
            Arc::clone(&telnet_provider),
            Arc::clone(&ssh_provider),
        ];

        let actions = crate::sidebar::collect_connection_create_actions_from(&all_providers);
        let action_ids: Vec<&str> = actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(
            action_ids,
            vec![
                CMD_NEW_HOST,
                "pawsh.telnet.connect",
                "pawsh.telnet.connect_raw_tcp",
                "pawsh.serial.open_panel",
            ]
        );

        // Direct target resolution gives explicit protocols priority over SSH fallback
        let telnet_direct = crate::sidebar::collect_direct_connect_entries_from(
            "telnet://10.0.0.5",
            None,
            &all_providers,
            |t| format!("Connect to {t}"),
        );
        assert_eq!(telnet_direct.len(), 1);
        assert_eq!(telnet_direct[0].target.transport_id, "telnet");

        let serial_direct = crate::sidebar::collect_direct_connect_entries_from(
            "serial://COM4",
            None,
            &all_providers,
            |t| format!("Connect to {t}"),
        );
        assert_eq!(serial_direct.len(), 1);
        assert_eq!(serial_direct[0].target.transport_id, "serial");

        let ssh_direct = crate::sidebar::collect_direct_connect_entries_from(
            "ubuntu@10.0.1.42",
            None,
            &all_providers,
            |t| format!("Connect to {t}"),
        );
        assert_eq!(ssh_direct.len(), 1);
        assert_eq!(ssh_direct[0].target.transport_id, "ssh");

        // Active type filter restricts direct resolution strictly to that type
        assert_eq!(
            crate::sidebar::collect_direct_connect_entries_from(
                "telnet://10.0.0.5",
                Some("serial"),
                &all_providers,
                |t| format!("Connect to {t}"),
            ),
            Vec::new()
        );

        // Disabling Telnet removes Telnet & Raw TCP from submenu dynamically
        let ssh_and_serial = vec![Arc::clone(&ssh_provider), Arc::clone(&serial_provider)];
        let filtered_ids: Vec<String> =
            crate::sidebar::collect_connection_create_actions_from(&ssh_and_serial)
                .into_iter()
                .map(|a| a.id)
                .collect();
        assert_eq!(
            filtered_ids,
            vec![
                CMD_NEW_HOST.to_string(),
                "pawsh.serial.open_panel".to_string()
            ]
        );
    }

    #[test]
    fn nested_folder_move_drag_drop_keyboard_modal_and_config_migration() {
        let (plugin, mut ui) = crate::create_plugin_pair();
        let shared = Arc::clone(plugin.shared_state());

        // Legacy flat `group` + slash/backslash paths normalize seamlessly on config load
        let mut legacy = SshProfile::new("web-1", "10.0.0.10", "ubuntu");
        legacy.group = Some("Prod".to_string());
        let mut messy = SshProfile::new("db-1", "10.0.0.20", "postgres");
        messy.group = Some("\\Prod\\\\EU/DB/".to_string());

        let cfg = SshPluginConfig {
            hosts: vec![legacy.clone(), messy],
            ..SshPluginConfig::default()
        };
        let toml_val = cfg.to_toml_value();
        let reloaded = SshPluginConfig::from_toml_value(Some(&toml_val));
        assert_eq!(reloaded.hosts[0].group.as_deref(), Some("Prod"));
        assert_eq!(reloaded.hosts[1].group.as_deref(), Some("Prod/EU/DB"));

        shared.write().apply_config(reloaded);

        // Collapse folder, then drag-and-drop move host into nested subfolder -> auto-expands ancestors
        ui.handle_ssh_message(SshUiMessage::ToggleFolderCollapsed("Prod".to_string()));
        ui.handle_ssh_message(SshUiMessage::ToggleFolderCollapsed("Prod/EU".to_string()));
        assert!(ui.ui_state().collapsed_folders.contains("Prod"));
        assert!(ui.ui_state().collapsed_folders.contains("Prod/EU"));

        let actions = ui.handle_ssh_message(SshUiMessage::MoveProfileToFolder {
            profile_id: legacy.id.clone(),
            folder: Some("Prod/EU/Web".to_string()),
        });
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(!ui.ui_state().collapsed_folders.contains("Prod"));
        assert!(!ui.ui_state().collapsed_folders.contains("Prod/EU"));
        assert_eq!(
            shared
                .read()
                .find_profile(&legacy.id)
                .unwrap()
                .group
                .as_deref(),
            Some("Prod/EU/Web")
        );

        // Keyboard-accessible "Move to folder…" modal flow: open -> ArrowDown -> Enter -> Root/folder
        let p_arc = shared.read().saved_profiles[0].clone();
        let open_actions = ui.handle_ssh_message(SshUiMessage::OpenMoveToFolderModal(p_arc));
        assert!(open_actions.iter().any(|a| matches!(
            a,
            HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_MOVE_TO_FOLDER
        )));
        assert_eq!(
            ui.ui_state().focused_input,
            Some(SshInputFocus::MoveFolderPath)
        );

        // Step selection down -> selects index 0 ("Root / No folder") and clears path_input
        let down = Keystroke::parse("down").unwrap();
        let step_outcome = ui
            .ui_state_mut_for_test()
            .handle_key_down(&down, Some(OVERLAY_MOVE_TO_FOLDER), true)
            .unwrap();
        let _ = ui.apply_input_outcome(step_outcome);
        assert_eq!(ui.ui_state().move_to_folder.selected_index, Some(0));
        assert_eq!(ui.ui_state().move_to_folder.path_input, "");

        // Confirm via Enter moves host back to root (group = None) and closes overlay
        let enter = Keystroke::parse("enter").unwrap();
        let enter_outcome = ui
            .ui_state_mut_for_test()
            .handle_key_down(&enter, Some(OVERLAY_MOVE_TO_FOLDER), true)
            .unwrap();
        let confirm_actions = ui.apply_input_outcome(enter_outcome);
        assert!(
            confirm_actions
                .iter()
                .any(|a| matches!(a, HostAction::CloseOverlay))
        );
        assert_eq!(shared.read().find_profile(&legacy.id).unwrap().group, None);
    }

    #[test]
    fn latency_settings_toggle_and_session_lifecycle_cleanup() {
        let (plugin, mut ui) = crate::create_plugin_pair();
        let shared = Arc::clone(plugin.shared_state());
        let sid = SessionId::new();
        let pid = ProfileId::new();

        shared
            .write()
            .latency_tracker
            .record_success(sid, pid.clone(), Duration::from_millis(24));
        assert_eq!(
            shared
                .read()
                .latency_tracker
                .get(sid)
                .map(|s| s.last_rtt_ms),
            Some(24)
        );

        // Changing interval clamps and persists
        let actions = ui.handle_ssh_message(SshUiMessage::SetLatencyIntervalSecs(30));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(shared.read().latency_settings.interval_secs, 30);

        // Disabling latency clears active samples immediately
        let _ = ui.handle_ssh_message(SshUiMessage::SetLatencyEnabled(false));
        assert!(!shared.read().latency_settings.enabled);
        assert!(shared.read().latency_tracker.is_empty());

        // Re-enabling + disconnect/close removes stale sample cleanly
        let _ = ui.handle_ssh_message(SshUiMessage::SetLatencyEnabled(true));
        shared
            .write()
            .latency_tracker
            .record_success(sid, pid, Duration::from_millis(148));
        let _ = ui.process_host_event(&HostEvent::SessionStateChanged {
            session_id: sid,
            state: ConnectionState::Disconnected { reason: None },
        });
        assert!(shared.read().latency_tracker.get(sid).is_none());
    }

    #[test]
    fn deactivate_closes_move_to_folder_modal_even_when_input_unfocused() {
        let (plugin, mut ui) = crate::create_plugin_pair();
        let shared = Arc::clone(plugin.shared_state());
        let profile = SshProfile::new("prod-web", "10.0.0.10", "ubuntu");
        let cfg = SshPluginConfig {
            hosts: vec![profile],
            ..SshPluginConfig::default()
        };
        shared.write().apply_config(cfg);

        let p_arc = shared.read().saved_profiles[0].clone();
        let open_actions = ui.handle_ssh_message(SshUiMessage::OpenMoveToFolderModal(p_arc));
        assert!(open_actions.iter().any(|a| matches!(
            a,
            HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_MOVE_TO_FOLDER
        )));
        assert!(ui.ui_state().move_to_folder.profile_id.is_some());

        // Simulate clicking outside the text input so `focused_input` is cleared while the modal is open.
        let _ = ui.handle_ssh_message(SshUiMessage::FocusInput(None));
        assert_eq!(ui.ui_state().focused_input, None);

        let deactivate_actions = ui.perform_deactivate();
        assert!(
            deactivate_actions
                .iter()
                .any(|a| matches!(a, HostAction::CloseOverlay)),
            "hot-disable must emit CloseOverlay when Move-to-Folder modal is open even if unfocused"
        );
        assert!(ui.ui_state().move_to_folder.profile_id.is_none());
    }
}
