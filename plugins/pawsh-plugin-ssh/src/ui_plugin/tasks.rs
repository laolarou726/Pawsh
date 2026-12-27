//! Background vault, key-manager, TOTP tick, and config-watcher tasks for `SshUiPlugin`.

use super::SshUiPlugin;
use crate::key_manager::CopyIdTarget;
use crate::key_manager::GenerateKeyRequest;
use crate::key_manager::KeyManagerBanner;
use crate::key_manager::KeyManagerBannerTone;
use crate::key_manager::format_copy_id_outcome_banner;
use crate::key_manager::format_generate_success_banner;
use crate::key_manager::run_copy_id;
use crate::key_manager::run_generate_key_pair;
use crate::plugin::SshSharedState;
use crate::plugin::ensure_ssh_config_watcher_task;
use crate::state::HostCredentialEdit;
use crate::totp_ui::load_totp_secret_from_keychain;
use gpui_kit::App;
use gpui_kit::Window;
use parking_lot::RwLock;
use pawsh_ssh::CredentialKey;
use pawsh_ssh::CredentialStore;
use pawsh_ssh::ProfileId;
use pawsh_ssh::ProfileJumpHostResolver;
use pawsh_ssh::SecretString;
use pawsh_ssh::SshAuthMethod;
use pawsh_ssh::SshConnectOptions;
use pawsh_ssh::SshProfile;
use pawsh_ssh::SystemFido2Provider;
use pawsh_ui::spawn_notify_refresh_task;
use std::sync::Arc;
use std::sync::atomic::Ordering;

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

pub(super) fn profile_credential_key(profile: &SshProfile) -> Option<CredentialKey> {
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

pub(super) fn profile_proxy_credential_key(profile: &SshProfile) -> Option<CredentialKey> {
    let proxy = profile.proxy.as_ref()?;
    let user = proxy.username.as_deref().filter(|u| !u.trim().is_empty())?;
    Some(CredentialKey::proxy_password(&proxy.host, proxy.port, user))
}

#[cfg(target_os = "windows")]
pub(super) fn sync_windows_parent_hwnd(shared: &Arc<RwLock<SshSharedState>>, window: &Window) {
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
pub(super) fn sync_windows_parent_hwnd(_shared: &Arc<RwLock<SshSharedState>>, _window: &Window) {}

impl SshUiPlugin {
    pub(super) fn needs_totp_tick(&self) -> bool {
        self.ui_state.totp_viewer.is_open()
            || (self.ui_state.host_draft.totp_enabled
                && !self.ui_state.host_draft.totp_secret_input.trim().is_empty())
    }

    pub(super) fn invalidate_totp_viewer_session(&mut self) {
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

    pub(super) fn sync_totp_tick_task(&mut self, window: &Window, cx: &mut App) {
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

    pub(super) fn ensure_ui_refresh_task(&mut self, window: &mut Window, cx: &mut App) {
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

    pub(super) fn sync_ssh_config_watcher(&self) {
        ensure_ssh_config_watcher_task(&self.shared);
    }

    pub(super) fn queue_vault_task(&mut self, task: VaultTask) {
        self.pending_vault_tasks.push(task);
    }

    pub(super) fn queue_bg_task(&mut self, task: SshBgTask) {
        self.pending_bg_tasks.push(task);
    }

    pub(super) fn flush_bg_tasks(&mut self, window: &Window, cx: &mut App) {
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

    pub(super) fn flush_vault_tasks(&mut self, window: &Window, cx: &mut App) {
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

    pub(super) fn queue_credential_edit(&mut self, edit: HostCredentialEdit) {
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

    pub(super) fn resolve_draft_has_saved_credential(&self) -> bool {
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

    pub(super) fn resolve_draft_has_saved_proxy_password(&self) -> bool {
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

    pub(super) fn resolve_draft_has_saved_totp_secret(&self) -> bool {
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
}
