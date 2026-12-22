//! Zero-Knowledge Encrypted Settings, Credential Vault, Conflict Merge, Revision History, and
//! Shared Team Vaults plugin (`pawsh.cloud_sync`) for Pawsh.
//!
//! Encrypts user-selected Pawsh settings (`[terminal]`, `[ui]`, appearance plugins + custom
//! `themes/*.toml`, plugin configurations), opt-in SSH credentials & key pairs, registered
//! `SyncContributor` plugin scopes (`snippets`, `triggers`, ...), and isolated Shared Team Vaults
//! (`team/<vault_id>`) client-side with **Argon2id + domain-separated HKDF-SHA256 + AES-256-GCM /
//! ChaCha20-Poly1305** before syncing to user-owned third-party storage (**GitHub Gist**,
//! **WebDAV**, **S3-Compatible**, or **Local / Cloud-Synced Folder**).

pub mod config;
pub mod conflict;
pub mod conflict_ui;
pub mod crypto;
pub mod history;
pub mod history_ui;
pub mod i18n;
pub mod payload;
pub mod providers;
pub mod settings;
pub mod state;
pub mod team;
pub mod team_ui;
pub mod vault;

pub use config::{
    CloudSyncConfig, ProviderKind, ProviderSecrets, SyncScopes, TeamSyncCategories,
    TeamVaultConfig, TeamVaultRole, WebDavAuthMode, is_valid_vault_id, sanitize_vault_id,
};
pub use conflict::{
    ConflictCategory, ConflictMeta, ConflictSession, DiffSideKind, FieldChoice, FieldConflict,
    SyncDocumentSnapshot,
};
pub use crypto::{
    CryptoError, EncryptedEnvelope, EnvelopeMetadata, KdfParams, KdfProfile, PERSONAL_NAMESPACE,
    PERSONAL_VAULT_ID, VaultAadContext, VaultCipher, VaultEncryptedEnvelope, decrypt_envelope,
    decrypt_vault_envelope, decrypt_vault_envelope_checked, derive_scope_dek,
    derive_vault_master_kek, encrypt_envelope, encrypt_vault_envelope, load_encrypted_credentials,
    save_encrypted_credentials,
};
pub use history::{
    DEFAULT_MAX_SNAPSHOTS, RecordSnapshotParams, RevisionHistoryStore, RevisionSnapshotEntry,
    RollbackResult, SnapshotItemSummary, SnapshotReason, history_file_path_for,
};
pub use payload::{SyncPayload, export_payload, merge_payload_into_config, write_custom_themes};
pub use state::{
    CloudSyncCoordinator, CloudSyncInputFocus, CloudSyncMessage, SnapshotInspectionView, SyncOp,
    SyncStatus, TeamCategoryKind, TeamVaultEditorState,
};
pub use team::{
    TeamPullOutcome, TeamPushOutcome, TeamSyncError, TeamSyncedItemRecord, TeamVaultPayload,
    execute_team_pull, execute_team_push, export_team_payload, team_namespace,
};
pub use vault::{
    DecryptedVaultBundle, EncryptedVaultBundle, VaultBundleInput, VaultBundleSealMeta,
    VaultContributorScopeData, VaultCredentialItem, VaultCredentialKind, VaultSshKeyPair,
    export_contributor_scopes, export_ssh_credentials_in_memory, export_ssh_key_pairs,
    import_contributor_scopes, import_ssh_credentials_in_memory, import_ssh_key_pairs,
    open_vault_bundle, seal_vault_bundle,
};

use gpui::{AnyElement, App, AsyncWindowContext, Keystroke, Task, Window};
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, OverlayId, PawshPlugin,
    PluginActivateContext, PluginCapabilities, PluginCategory, PluginDeactivateContext,
    PluginInitContext, PluginManifest, PluginResult, SettingsTabDescriptor,
};
use pawsh_ui::{HostActionSink, TextEditOutcome, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use zeroize::Zeroizing;

pub const PLUGIN_ID: &str = "pawsh.cloud_sync";
pub const TAB_CLOUD_SYNC: &str = "cloud_sync";

pub const OVERLAY_CONFLICT_DIFF: &str = "pawsh.cloud_sync.conflict_diff";
pub const OVERLAY_REVISION_HISTORY: &str = "pawsh.cloud_sync.revision_history";
pub const OVERLAY_TEAM_VAULT_EDITOR: &str = "pawsh.cloud_sync.team_vault_editor";

pub const CMD_PUSH: &str = "cloud_sync.push";
pub const CMD_PULL: &str = "cloud_sync.pull";
pub const CMD_OPEN_SETTINGS: &str = "cloud_sync.open_settings";
pub const CMD_OPEN_HISTORY: &str = "cloud_sync.open_history";
pub const CMD_OPEN_CONFLICT_DIFF: &str = "cloud_sync.open_conflict_diff";

pub const ICON_CLOUD_SYNC_PATH: &str = "icons/pawsh-cloud-sync.svg";

const ICON_CLOUD_SYNC_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z"/><path d="M12 13v4"/><path d="m10 15 2-2 2 2"/></svg>"#;

const CAPABILITIES: PluginCapabilities = PluginCapabilities::SETTINGS_UI
    .union(PluginCapabilities::OVERLAY_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::NETWORK_IO)
    .union(PluginCapabilities::FILESYSTEM_READ)
    .union(PluginCapabilities::SERVICES);

/// Constructs paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.cloud_sync` sharing a synchronized [`CloudSyncCoordinator`].
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let coordinator = Arc::new(CloudSyncCoordinator::default());
    (
        Box::new(CloudSyncPlugin {
            coordinator: Arc::clone(&coordinator),
        }),
        Box::new(CloudSyncUiPlugin::new(coordinator)),
    )
}

/// Zero-UI lifecycle plugin registering commands, hooks, translations, and SVG icon.
pub struct CloudSyncPlugin {
    coordinator: Arc<CloudSyncCoordinator>,
}

impl PawshPlugin for CloudSyncPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Encrypted Cloud Sync",
            version: env!("CARGO_PKG_VERSION"),
            description: "Zero-knowledge client-side encrypted settings, credential vault, conflict merge, revision history, and team vault sync (Argon2id + HKDF-SHA256 + AEAD).",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: CAPABILITIES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        ctx.register_svg_asset(ICON_CLOUD_SYNC_PATH, ICON_CLOUD_SYNC_SVG);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = CloudSyncConfig::from_toml(ctx.raw_config());
        {
            let mut st = self.coordinator.inner.write();
            st.active = true;
            st.config_root = ctx.config_root().to_path_buf();
            st.inputs.sync_from_config(&cfg);
            st.config = cfg;
            if !st.is_unlocked() {
                st.status = SyncStatus::Locked;
            }
        }
        self.coordinator.sync_services(ctx.services());

        ctx.subscribe_hooks(HookFlags::ON_CONFIG_SAVED | HookFlags::ON_LOCALE_CHANGED)?;

        ctx.register_command(
            CommandSpec::new(CMD_PUSH, PLUGIN_ID, "Cloud Sync: Push Settings Now")
                .with_description(
                    "Encrypt and upload Pawsh settings and opted-in vault scopes to the configured cloud sync provider",
                )
                .with_category("Tools")
                .with_icon(ICON_CLOUD_SYNC_PATH),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_PULL, PLUGIN_ID, "Cloud Sync: Pull Settings Now")
                .with_description(
                    "Download, decrypt, and live-apply Pawsh settings and vault scopes from the cloud sync provider",
                )
                .with_category("Tools")
                .with_icon(ICON_CLOUD_SYNC_PATH),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_OPEN_SETTINGS, PLUGIN_ID, "Open Cloud Sync Settings")
                .with_description(
                    "Configure zero-knowledge encrypted settings sync, credential vault, revision history, and team vaults",
                )
                .with_category("Tools")
                .with_icon(ICON_CLOUD_SYNC_PATH),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_HISTORY,
                PLUGIN_ID,
                "Cloud Sync: Revision History & Rollback",
            )
            .with_description(
                "Inspect bounded encrypted revision snapshots and perform one-click safe rollback",
            )
            .with_category("Tools")
            .with_icon(ICON_CLOUD_SYNC_PATH),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_CONFLICT_DIFF,
                PLUGIN_ID,
                "Cloud Sync: Resolve Sync Conflicts",
            )
            .with_description(
                "Open the interactive side-by-side field-level conflict resolution diff modal",
            )
            .with_category("Tools")
            .with_icon(ICON_CLOUD_SYNC_PATH),
        )?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        let mut st = self.coordinator.inner.write();
        st.active = false;
        st.lock();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let cfg = CloudSyncConfig::from_toml(Some(config));
        let mut st = self.coordinator.inner.write();
        st.config = cfg.clone();
        if st.inputs.focused.is_none() {
            st.inputs.sync_from_config(&cfg);
        }
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        let mut actions = self.coordinator.drain_pending_actions();
        match event {
            HostEvent::ConfigSaved { .. } => {
                self.coordinator.schedule_auto_sync();
            }
            HostEvent::LocaleChanged(_) => actions.push(HostAction::NotifyPluginUi),
            _ => {}
        }
        actions
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.cloud_sync`.
pub struct CloudSyncUiPlugin {
    coordinator: Arc<CloudSyncCoordinator>,
    sink_slot: Rc<RefCell<Option<HostActionSink>>>,
    wakeup_task: Option<Task<()>>,
}

impl CloudSyncUiPlugin {
    pub fn new(coordinator: Arc<CloudSyncCoordinator>) -> Self {
        Self {
            coordinator,
            sink_slot: Rc::new(RefCell::new(None)),
            wakeup_task: None,
        }
    }

    fn save_config_action(cfg: &CloudSyncConfig) -> HostAction {
        HostAction::SavePluginConfig {
            plugin_id: PluginId::from(PLUGIN_ID),
            config: cfg.to_toml(),
        }
    }

    fn take_pending_for_sink(
        coordinator: &CloudSyncCoordinator,
        sink_slot: &Rc<RefCell<Option<HostActionSink>>>,
    ) -> Option<(HostActionSink, Vec<HostAction>)> {
        let sink = sink_slot.borrow().clone()?;
        let actions = coordinator.drain_pending_actions();
        Some((sink, actions))
    }

    fn attach_sink(&self, sink: &HostActionSink) {
        *self.sink_slot.borrow_mut() = Some(Rc::clone(sink));
        if !self.coordinator.pending_actions.lock().is_empty() {
            self.coordinator.result_notify.notify_one();
        }
    }

    fn ensure_wakeup_task(&mut self, window: &mut Window, cx: &mut App) {
        if self.wakeup_task.is_some() {
            return;
        }
        let coordinator = Arc::clone(&self.coordinator);
        let notify = Arc::clone(&coordinator.result_notify);
        let sink_slot = Rc::clone(&self.sink_slot);

        self.wakeup_task = Some(window.spawn(cx, async move |cx: &mut AsyncWindowContext| {
            loop {
                notify.notified().await;
                if !coordinator.inner.read().active {
                    break;
                }
                let res = cx.update(|window, app| {
                    if let Some((sink, actions)) =
                        Self::take_pending_for_sink(&coordinator, &sink_slot)
                    {
                        for action in actions {
                            sink(action, window, app);
                        }
                    } else if !coordinator.pending_actions.lock().is_empty() {
                        app.refresh_windows();
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        }));
    }

    fn is_settings_tab_active(view: &WorkspaceRenderView<'_>) -> bool {
        view.settings_open && view.active_settings_tab == Some(TAB_CLOUD_SYNC)
    }

    fn is_our_overlay_active(view: &WorkspaceRenderView<'_>) -> bool {
        view.active_overlay.is_some_and(|id| {
            matches!(
                id.as_str(),
                OVERLAY_CONFLICT_DIFF | OVERLAY_REVISION_HISTORY | OVERLAY_TEAM_VAULT_EDITOR
            )
        })
    }

    fn process_message(&self, msg: CloudSyncMessage) -> Vec<HostAction> {
        match msg {
            CloudSyncMessage::FocusInput(focus) => {
                self.coordinator.inner.write().inputs.focused = focus;
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::SetSelection {
                focus,
                anchor,
                cursor,
            } => {
                let mut st = self.coordinator.inner.write();
                st.inputs.focused = Some(focus);
                st.inputs.field_mut(focus).set_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleReveal(focus) => {
                self.coordinator.inner.write().inputs.toggle_reveal(focus);
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::SetProvider(provider) => {
                let mut st = self.coordinator.inner.write();
                st.config.provider = provider;
                st.inputs.focused = None;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::SetWebDavAuthMode(mode) => {
                let mut st = self.coordinator.inner.write();
                st.config.webdav_auth_mode = mode;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleWebDavAllowHttp => {
                let mut st = self.coordinator.inner.write();
                st.config.webdav_allow_insecure_http = !st.config.webdav_allow_insecure_http;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleS3ForcePathStyle => {
                let mut st = self.coordinator.inner.write();
                st.config.s3_force_path_style = !st.config.s3_force_path_style;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleS3AllowHttp => {
                let mut st = self.coordinator.inner.write();
                st.config.s3_allow_insecure_http = !st.config.s3_allow_insecure_http;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleScopeCore => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.core_terminal = !st.config.scopes.core_terminal;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleScopeAppearance => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.appearance = !st.config.scopes.appearance;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleScopePlugins => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.plugins = !st.config.scopes.plugins;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleScopeEncryptedVault => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.encrypted_vault = !st.config.scopes.encrypted_vault;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleVaultSshCredentials => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.vault_ssh_credentials = !st.config.scopes.vault_ssh_credentials;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleVaultSshKeys => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.vault_ssh_keys = !st.config.scopes.vault_ssh_keys;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleVaultPluginScopes => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.vault_plugin_scopes = !st.config.scopes.vault_plugin_scopes;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleContributorScope(scope_id) => {
                let mut st = self.coordinator.inner.write();
                if let Some(pos) = st
                    .config
                    .disabled_contributor_scopes
                    .iter()
                    .position(|s| s == &scope_id)
                {
                    st.config.disabled_contributor_scopes.remove(pos);
                } else {
                    st.config.disabled_contributor_scopes.push(scope_id);
                }
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::SetVaultCipher(cipher) => {
                let mut st = self.coordinator.inner.write();
                st.config.vault_cipher = cipher;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::SetVaultKdfProfile(profile) => {
                let mut st = self.coordinator.inner.write();
                st.config.vault_kdf_profile = profile;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleAutoSync => {
                let mut st = self.coordinator.inner.write();
                st.config.auto_sync = !st.config.auto_sync;
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleRememberCreds => {
                let (save, vault_path, remove) = {
                    let mut st = self.coordinator.inner.write();
                    st.config.remember_encrypted_credentials =
                        !st.config.remember_encrypted_credentials;
                    (
                        Self::save_config_action(&st.config),
                        st.credentials_vault_path(),
                        !st.config.remember_encrypted_credentials,
                    )
                };
                if remove {
                    let _ = std::fs::remove_file(&vault_path);
                }
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::UnlockVault => self.coordinator.unlock_vault(),
            CloudSyncMessage::LockVault => {
                self.coordinator.inner.write().lock();
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::SaveCredentials => {
                self.coordinator.save_encrypted_credentials_async()
            }
            CloudSyncMessage::TestConnection => self.coordinator.test_connection(),
            CloudSyncMessage::PushNow { force } => self.coordinator.push_now(force),
            CloudSyncMessage::PullNow => self.coordinator.pull_now(),
            CloudSyncMessage::DismissConflict => {
                let mut st = self.coordinator.inner.write();
                if let Some(ref mut c) = st.active_conflict {
                    c.wipe_secrets();
                }
                st.active_conflict = None;
                if matches!(st.status, SyncStatus::Conflict { .. }) {
                    st.status = if st.is_unlocked() {
                        SyncStatus::Ready(String::new())
                    } else {
                        SyncStatus::Locked
                    };
                }
                vec![HostAction::NotifyPluginUi]
            }
            // --- Conflict Diff Modal ---
            CloudSyncMessage::OpenConflictDiff => {
                vec![
                    HostAction::OpenOverlay(OverlayId::from(OVERLAY_CONFLICT_DIFF)),
                    HostAction::NotifyPluginUi,
                ]
            }
            CloudSyncMessage::CloseConflictDiff => {
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ConflictSetChoice {
                conflict_id,
                choice,
            } => {
                if let Some(ref mut session) = self.coordinator.inner.write().active_conflict {
                    session.set_choice(&conflict_id, choice);
                }
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ConflictAcceptAllLocal => {
                if let Some(ref mut session) = self.coordinator.inner.write().active_conflict {
                    session.accept_all_local();
                }
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ConflictAcceptAllRemote => {
                if let Some(ref mut session) = self.coordinator.inner.write().active_conflict {
                    session.accept_all_remote();
                }
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ConflictToggleReveal(conflict_id) => {
                if let Some(ref mut session) = self.coordinator.inner.write().active_conflict {
                    session.toggle_reveal(&conflict_id);
                }
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ConflictSetFilter(cat) => {
                if let Some(ref mut session) = self.coordinator.inner.write().active_conflict {
                    session.set_filter(cat);
                }
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ConflictApplyMerged => self.coordinator.apply_conflict_resolution(),
            // --- Revision History & Safe Rollback Modal ---
            CloudSyncMessage::OpenRevisionHistory { vault_id } => {
                let ns = if vault_id == PERSONAL_VAULT_ID {
                    PERSONAL_NAMESPACE.to_string()
                } else {
                    format!("team/{vault_id}")
                };
                {
                    let mut st = self.coordinator.inner.write();
                    st.active_history_vault_id.clone_from(&vault_id);
                    st.inspected_snapshot = None;
                    st.pending_rollback_id = None;
                }
                self.coordinator
                    .ensure_history_store_async(vault_id, ns);
                vec![
                    HostAction::OpenOverlay(OverlayId::from(OVERLAY_REVISION_HISTORY)),
                    HostAction::NotifyPluginUi,
                ]
            }
            CloudSyncMessage::CloseRevisionHistory => {
                let mut st = self.coordinator.inner.write();
                st.inspected_snapshot = None;
                st.pending_rollback_id = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::CreateManualSnapshot => self.coordinator.create_manual_snapshot(),
            CloudSyncMessage::InspectSnapshot(snapshot_id) => {
                self.coordinator.inspect_snapshot(snapshot_id)
            }
            CloudSyncMessage::RequestRollback(snapshot_id) => {
                self.coordinator.inner.write().pending_rollback_id = Some(snapshot_id);
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::CancelRollbackRequest => {
                self.coordinator.inner.write().pending_rollback_id = None;
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ConfirmRollback(snapshot_id) => {
                self.coordinator.confirm_rollback(snapshot_id)
            }
            // --- Shared Team Vaults ---
            CloudSyncMessage::OpenNewTeamVaultEditor => {
                {
                    let mut st = self.coordinator.inner.write();
                    st.inputs.team_name.clear();
                    st.inputs.team_vault_id.clear();
                    st.inputs.team_passphrase.clear();
                    st.inputs.team_folder_override.clear();
                    st.inputs.team_gist_override.clear();
                    st.inputs.focused = Some(CloudSyncInputFocus::TeamName);
                    st.team_editor = Some(TeamVaultEditorState {
                        cipher: st.config.vault_cipher,
                        ..TeamVaultEditorState::default()
                    });
                }
                vec![
                    HostAction::OpenOverlay(OverlayId::from(OVERLAY_TEAM_VAULT_EDITOR)),
                    HostAction::NotifyPluginUi,
                ]
            }
            CloudSyncMessage::OpenEditTeamVaultEditor(vault_id) => {
                {
                    let mut st = self.coordinator.inner.write();
                    if let Some(tv) = st.config.find_team_vault(&vault_id).cloned() {
                        st.inputs.team_name.set_text(tv.name);
                        st.inputs.team_vault_id.set_text(tv.vault_id.clone());
                        st.inputs.team_passphrase.clear();
                        st.inputs
                            .team_folder_override
                            .set_text(tv.folder_override.unwrap_or_default());
                        st.inputs
                            .team_gist_override
                            .set_text(tv.gist_id_override.unwrap_or_default());
                        st.inputs.focused = Some(CloudSyncInputFocus::TeamName);
                        st.team_editor = Some(TeamVaultEditorState {
                            editing_vault_id: Some(tv.vault_id),
                            role: tv.role,
                            categories: tv.categories,
                            cipher: tv.cipher,
                            validation_error: None,
                        });
                    }
                }
                vec![
                    HostAction::OpenOverlay(OverlayId::from(OVERLAY_TEAM_VAULT_EDITOR)),
                    HostAction::NotifyPluginUi,
                ]
            }
            CloudSyncMessage::CloseTeamVaultEditor => {
                {
                    let mut st = self.coordinator.inner.write();
                    st.inputs.team_passphrase.clear();
                    st.inputs.focused = None;
                    st.team_editor = None;
                }
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::TeamEditorSetRole(role) => {
                if let Some(ref mut ed) = self.coordinator.inner.write().team_editor {
                    ed.role = role;
                }
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::TeamEditorToggleCategory(cat) => {
                if let Some(ref mut ed) = self.coordinator.inner.write().team_editor {
                    match cat {
                        TeamCategoryKind::SharedHosts => {
                            ed.categories.shared_hosts = !ed.categories.shared_hosts;
                        }
                        TeamCategoryKind::EnvironmentTags => {
                            ed.categories.environment_tags = !ed.categories.environment_tags;
                        }
                        TeamCategoryKind::SshTunnels => {
                            ed.categories.ssh_tunnels = !ed.categories.ssh_tunnels;
                        }
                        TeamCategoryKind::Snippets => {
                            ed.categories.snippets = !ed.categories.snippets;
                        }
                        TeamCategoryKind::SharedCredentials => {
                            ed.categories.shared_credentials = !ed.categories.shared_credentials;
                        }
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::TeamEditorSetCipher(cipher) => {
                if let Some(ref mut ed) = self.coordinator.inner.write().team_editor {
                    ed.cipher = cipher;
                }
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::TeamEditorSave => self.coordinator.save_team_editor(),
            CloudSyncMessage::TeamSelectUnlock(vault_id) => {
                let mut st = self.coordinator.inner.write();
                st.active_team_unlock_id = vault_id;
                st.inputs.team_unlock_passphrase.clear();
                st.inputs.focused = Some(CloudSyncInputFocus::TeamUnlockPassphrase);
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::TeamUnlock(vault_id) => {
                let mut st = self.coordinator.inner.write();
                let pass = st.inputs.team_unlock_passphrase.text().to_string();
                if let Err(err) = crypto::validate_passphrase(&pass) {
                    st.team_statuses.insert(vault_id, err.to_string());
                    st.status = SyncStatus::Error(err.to_string());
                    return vec![HostAction::NotifyPluginUi];
                }
                st.team_passphrases
                    .insert(vault_id.clone(), Zeroizing::new(pass.clone()));
                st.secrets.team_passphrases.insert(vault_id.clone(), pass);
                st.inputs.team_unlock_passphrase.clear();
                st.active_team_unlock_id = None;
                st.team_statuses
                    .insert(vault_id, "Team vault unlocked in memory".to_string());
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::TeamLock(vault_id) => {
                let mut st = self.coordinator.inner.write();
                st.team_passphrases.remove(&vault_id);
                st.secrets.team_passphrases.remove(&vault_id);
                st.team_statuses
                    .insert(vault_id, "Team vault locked".to_string());
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::TeamSwitchRole { vault_id, role } => {
                let mut st = self.coordinator.inner.write();
                if let Some(tv) = st.config.find_team_vault_mut(&vault_id) {
                    tv.role = role;
                }
                if let Some(items) = st.team_synced_items.get_mut(&vault_id) {
                    let ro = role == TeamVaultRole::ReadOnly;
                    for item in items {
                        item.read_only = ro;
                    }
                }
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::TeamPull(vault_id) => self.coordinator.team_pull(vault_id),
            CloudSyncMessage::TeamPush { vault_id, force } => {
                self.coordinator.team_push(vault_id, force)
            }
            CloudSyncMessage::TeamRemove(vault_id) => {
                let mut st = self.coordinator.inner.write();
                st.config.team_vaults.retain(|t| t.vault_id != vault_id);
                st.team_passphrases.remove(&vault_id);
                st.secrets.team_passphrases.remove(&vault_id);
                st.team_statuses.remove(&vault_id);
                st.team_synced_items.remove(&vault_id);
                st.history_stores.remove(&vault_id);
                if st.active_team_unlock_id.as_deref() == Some(vault_id.as_str()) {
                    st.active_team_unlock_id = None;
                }
                let save = Self::save_config_action(&st.config);
                vec![save, HostAction::NotifyPluginUi]
            }
        }
    }

    fn flush_focused_edit(&self, focus: CloudSyncInputFocus) -> Vec<HostAction> {
        if focus.is_team_editor_field() || focus == CloudSyncInputFocus::TeamUnlockPassphrase {
            return vec![HostAction::NotifyPluginUi];
        }
        let mut st = self.coordinator.inner.write();
        let mut cfg = st.config.clone();
        let mut sec = st.secrets.clone();
        let cfg_changed = st.inputs.flush_to_state(&mut cfg, &mut sec);
        st.secrets = sec;
        if cfg_changed && !focus.is_secret() {
            st.config = cfg;
            vec![
                Self::save_config_action(&st.config),
                HostAction::NotifyPluginUi,
            ]
        } else {
            vec![HostAction::NotifyPluginUi]
        }
    }
}

impl UiPlugin for CloudSyncUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        68
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_LOCALE_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if Self::is_our_overlay_active(view) {
            return true;
        }
        Self::is_settings_tab_active(view)
            && self.coordinator.inner.read().inputs.focused.is_some()
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        {
            let mut st = self.coordinator.inner.write();
            if !st.active {
                let cfg = CloudSyncConfig::from_toml(config);
                st.config_root = config_root.to_path_buf();
                st.inputs.sync_from_config(&cfg);
                st.config = cfg;
                st.active = true;
            }
        }
        self.ensure_wakeup_task(window, cx);
        self.coordinator.drain_pending_actions()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.wakeup_task = None;
        *self.sink_slot.borrow_mut() = None;
        self.coordinator.pending_actions.lock().clear();
        {
            let mut st = self.coordinator.inner.write();
            st.active = false;
            st.lock();
        }
        self.coordinator.result_notify.notify_waiters();
        Vec::new()
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.ensure_wakeup_task(window, cx);
        let mut actions = self.coordinator.drain_pending_actions();
        if matches!(event, HostEvent::LocaleChanged(_)) {
            actions.push(HostAction::NotifyPluginUi);
        }
        actions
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
        let mut actions = self.coordinator.drain_pending_actions();
        let emitted = match command_id.as_str() {
            CMD_PUSH => self.coordinator.push_now(false),
            CMD_PULL => self.coordinator.pull_now(),
            CMD_OPEN_SETTINGS => vec![HostAction::OpenSettingsTab(TAB_CLOUD_SYNC.to_string())],
            CMD_OPEN_HISTORY => self.process_message(CloudSyncMessage::OpenRevisionHistory {
                vault_id: PERSONAL_VAULT_ID.to_string(),
            }),
            CMD_OPEN_CONFLICT_DIFF => self.process_message(CloudSyncMessage::OpenConflictDiff),
            _ => Vec::new(),
        };
        actions.extend(emitted);
        actions
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.ensure_wakeup_task(window, cx);
        let mut actions = self.coordinator.drain_pending_actions();
        if let Ok(action) = msg.downcast::<CloudSyncMessage>() {
            actions.extend(self.process_message(*action));
        }
        actions
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let our_overlay = Self::is_our_overlay_active(view);
        if !our_overlay && !Self::is_settings_tab_active(view) {
            return None;
        }
        self.coordinator.sync_services(view.services);
        self.ensure_wakeup_task(window, cx);

        if keystroke.key == "escape"
            && !keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.platform
        {
            if our_overlay {
                let mut st = self.coordinator.inner.write();
                st.inputs.focused = None;
                st.team_editor = None;
                st.pending_rollback_id = None;
                return Some(vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]);
            }
            if self.coordinator.inner.read().inputs.focused.is_some() {
                self.coordinator.inner.write().inputs.focused = None;
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            return None;
        }

        let focused = self.coordinator.inner.read().inputs.focused?;

        if keystroke.key == "enter"
            && !keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.platform
        {
            if focused == CloudSyncInputFocus::Passphrase {
                return Some(self.coordinator.unlock_vault());
            }
            if focused == CloudSyncInputFocus::TeamUnlockPassphrase
                && let Some(vid) = self.coordinator.inner.read().active_team_unlock_id.clone()
            {
                return Some(self.process_message(CloudSyncMessage::TeamUnlock(vid)));
            }
            if focused.is_team_editor_field() {
                return Some(self.coordinator.save_team_editor());
            }
        }

        let outcome = {
            let mut st = self.coordinator.inner.write();
            let masked = st.inputs.is_masked(focused);
            st.inputs
                .field_mut(focused)
                .handle_keystroke(keystroke, cx, masked)
        };

        match outcome {
            TextEditOutcome::TextChanged => Some(self.flush_focused_edit(focused)),
            TextEditOutcome::SelectionChanged => Some(vec![HostAction::NotifyPluginUi]),
            TextEditOutcome::Ignored => None,
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !Self::is_our_overlay_active(view) && !Self::is_settings_tab_active(view) {
            return None;
        }
        let st = self.coordinator.inner.read();
        let focused = st.inputs.focused?;
        let masked = st.inputs.is_masked(focused);
        Some(
            st.inputs
                .field_ref(focused)
                .copy_text(masked)
                .unwrap_or_default(),
        )
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !Self::is_our_overlay_active(view) && !Self::is_settings_tab_active(view) {
            return None;
        }
        let focused = {
            let mut st = self.coordinator.inner.write();
            let focused = st.inputs.focused?;
            st.inputs.field_mut(focused).insert_single_line(text);
            focused
        };
        Some(self.flush_focused_edit(focused))
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        self.coordinator.sync_services(view.services);
        self.attach_sink(sink);

        match overlay_id.as_str() {
            OVERLAY_CONFLICT_DIFF => {
                let session = self.coordinator.inner.read().active_conflict.clone();
                Some(conflict_ui::render_conflict_diff_modal(
                    session.as_ref(),
                    view,
                    sink,
                ))
            }
            OVERLAY_REVISION_HISTORY => {
                let (vid, ns, needs_load) = {
                    let st = self.coordinator.inner.read();
                    let vid = st.active_history_vault_id.clone();
                    let ns = if vid == PERSONAL_VAULT_ID {
                        PERSONAL_NAMESPACE.to_string()
                    } else {
                        format!("team/{vid}")
                    };
                    let needs_load = !st.history_stores.contains_key(&vid);
                    (vid, ns, needs_load)
                };
                if needs_load {
                    self.coordinator
                        .ensure_history_store_async(vid.clone(), ns.clone());
                }
                let snap = {
                    let st = self.coordinator.inner.read();
                    let (label, unlocked) = if vid == PERSONAL_VAULT_ID {
                        ("Personal Vault".to_string(), st.is_unlocked())
                    } else {
                        let name = st
                            .config
                            .find_team_vault(&vid)
                            .map_or_else(|| vid.clone(), |t| t.name.clone());
                        (name, st.team_passphrases.contains_key(&vid))
                    };
                    let store = st.history_stores.get(&vid).cloned().unwrap_or_else(|| {
                        RevisionHistoryStore::new(&vid, &ns, st.config.max_history_snapshots)
                    });
                    history_ui::RevisionHistoryRenderSnapshot {
                        vault_label: label,
                        store,
                        unlocked,
                        busy: st.is_busy(),
                        inspected: st.inspected_snapshot.clone(),
                        pending_rollback_id: st.pending_rollback_id.clone(),
                    }
                };
                Some(history_ui::render_revision_history_modal(&snap, view, sink))
            }
            OVERLAY_TEAM_VAULT_EDITOR => {
                let (editor, inputs) = {
                    let st = self.coordinator.inner.read();
                    (st.team_editor.clone(), st.inputs.clone())
                };
                Some(team_ui::render_team_vault_editor_modal(
                    editor.as_ref(),
                    &inputs,
                    view,
                    sink,
                ))
            }
            _ => None,
        }
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_CLOUD_SYNC.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: i18n::CloudSyncKey::TabLabel.key().to_string(),
            icon_path: Some(ICON_CLOUD_SYNC_PATH.to_string()),
            priority: 68,
        }]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_CLOUD_SYNC {
            return None;
        }
        self.coordinator.sync_services(view.services);
        self.attach_sink(sink);
        // Lazily hydrate personal history store off the UI thread once the user opens the tab.
        if !self
            .coordinator
            .inner
            .read()
            .history_stores
            .contains_key(PERSONAL_VAULT_ID)
        {
            self.coordinator.ensure_history_store_async(
                PERSONAL_VAULT_ID.to_string(),
                PERSONAL_NAMESPACE.to_string(),
            );
        }

        let snap = {
            let st = self.coordinator.inner.read();
            let team_unlocked_ids: BTreeSet<String> = st.team_passphrases.keys().cloned().collect();
            settings::SettingsRenderSnapshot {
                config: st.config.clone(),
                inputs: st.inputs.clone(),
                status: st.status.clone(),
                unlocked: st.is_unlocked(),
                has_vault_on_disk: st.has_encrypted_vault_on_disk(),
                has_ram_secrets: !st.secrets.is_empty(),
                has_active_conflict: st.active_conflict.is_some(),
                personal_history_count: st.personal_history_count(),
                discovered_contributors: st.discovered_contributors(),
                team_unlocked_ids,
                team_statuses: st.team_statuses.clone(),
                team_synced_items: st.team_synced_items.clone(),
                active_team_unlock_id: st.active_team_unlock_id.clone(),
            }
        };
        Some(settings::render_settings_tab(&snap, view, sink))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_plugin_api::{PluginHost, PluginsConfig};

    #[test]
    fn cloud_sync_plugin_lifecycle_registers_commands_hooks_svg_and_clears_secrets_on_deactivate() {
        let mut host = PluginHost::new();
        let (domain, ui) = create_plugin();
        assert_eq!(domain.manifest().capabilities, ui.capabilities());
        assert!(
            domain
                .manifest()
                .capabilities
                .contains(PluginCapabilities::OVERLAY_UI)
        );

        let id = host.register(domain).unwrap();
        let cfg = PluginsConfig::default();
        host.activate_plugin(&id, &cfg, Path::new(".")).unwrap();

        assert!(host.commands().get(&CommandId::new(CMD_PUSH)).is_some());
        assert!(host.commands().get(&CommandId::new(CMD_PULL)).is_some());
        assert!(
            host.commands()
                .get(&CommandId::new(CMD_OPEN_SETTINGS))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::new(CMD_OPEN_HISTORY))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::new(CMD_OPEN_CONFLICT_DIFF))
                .is_some()
        );
        assert!(host.hook_mask().is_active(HookFlags::ON_CONFIG_SAVED));
        assert!(
            host.svg_assets()
                .iter()
                .any(|(path, _)| *path == ICON_CLOUD_SYNC_PATH)
        );

        host.deactivate_plugin(&id).unwrap();
        assert!(host.commands().get(&CommandId::new(CMD_PUSH)).is_none());
        assert!(
            host.commands()
                .get(&CommandId::new(CMD_OPEN_HISTORY))
                .is_none()
        );
        assert!(!host.hook_mask().is_active(HookFlags::ON_CONFIG_SAVED));
    }

    #[tokio::test]
    async fn pending_actions_survive_missing_sink_and_flush_when_sink_attaches() {
        use crate::state::PendingSyncAction;
        use pawsh_ui::host_action_sink;

        let coordinator = Arc::new(CloudSyncCoordinator::default());
        let ui = CloudSyncUiPlugin::new(Arc::clone(&coordinator));

        let mut synced = toml::Table::new();
        synced.insert("font_size".to_string(), toml::Value::Float(15.0));
        let cfg_val = CloudSyncConfig::default().to_toml();

        coordinator.push_async_actions(vec![
            PendingSyncAction::ApplySyncedConfig {
                config: synced.clone(),
                reload_custom_themes: true,
            },
            PendingSyncAction::SavePluginConfig(cfg_val),
        ]);

        assert!(CloudSyncUiPlugin::take_pending_for_sink(&coordinator, &ui.sink_slot).is_none());
        assert_eq!(coordinator.pending_actions.lock().len(), 2);

        coordinator.result_notify.notified().await;
        let waiter_notify = Arc::clone(&coordinator.result_notify);
        let waiter = tokio::spawn(async move {
            waiter_notify.notified().await;
        });
        tokio::task::yield_now().await;

        let sink = host_action_sink(|_, _, _| {});
        ui.attach_sink(&sink);
        tokio::time::timeout(std::time::Duration::from_secs(1), waiter)
            .await
            .expect("attach_sink must wake result_notify when actions are queued")
            .unwrap();

        let (_, actions) = CloudSyncUiPlugin::take_pending_for_sink(&coordinator, &ui.sink_slot)
            .expect("attached sink must drain queued actions");
        assert_eq!(actions.len(), 2);
        assert!(matches!(
            &actions[0],
            HostAction::ApplySyncedConfig {
                config,
                reload_custom_themes: true
            } if config == &synced
        ));
        assert!(matches!(
            &actions[1],
            HostAction::SavePluginConfig { plugin_id, .. } if plugin_id.as_str() == PLUGIN_ID
        ));
        assert!(coordinator.pending_actions.lock().is_empty());
    }

    #[test]
    fn pending_actions_survive_missing_sink_and_flush_via_event_handler() {
        use crate::state::PendingSyncAction;
        use pawsh_core::Locale;

        let coordinator = Arc::new(CloudSyncCoordinator::default());
        let mut domain = CloudSyncPlugin {
            coordinator: Arc::clone(&coordinator),
        };
        let ui = CloudSyncUiPlugin::new(Arc::clone(&coordinator));

        coordinator.push_async_actions(vec![PendingSyncAction::ApplySyncedConfig {
            config: toml::Table::new(),
            reload_custom_themes: false,
        }]);

        assert!(CloudSyncUiPlugin::take_pending_for_sink(&coordinator, &ui.sink_slot).is_none());
        assert_eq!(coordinator.pending_actions.lock().len(), 1);

        let flushed = domain.on_host_event(&HostEvent::LocaleChanged(Locale::En));
        assert!(
            flushed
                .iter()
                .any(|a| matches!(a, HostAction::ApplySyncedConfig { .. }))
        );
        assert!(
            flushed
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert!(coordinator.pending_actions.lock().is_empty());
    }

    #[test]
    fn ui_plugin_messages_manage_team_vaults_roles_and_vault_scopes_cleanly() {
        let coordinator = Arc::new(CloudSyncCoordinator::default());
        let ui = CloudSyncUiPlugin::new(Arc::clone(&coordinator));

        // Encrypted Vault is strictly opt-in (false by default)!
        assert!(!coordinator.inner.read().config.scopes.encrypted_vault);
        assert!(!coordinator.inner.read().config.scopes.vault_ssh_keys);

        let acts = ui.process_message(CloudSyncMessage::ToggleScopeEncryptedVault);
        assert!(
            acts.iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(coordinator.inner.read().config.scopes.encrypted_vault);

        // Create a ReadOnly team vault via editor flow
        ui.process_message(CloudSyncMessage::OpenNewTeamVaultEditor);
        {
            let mut st = coordinator.inner.write();
            st.inputs.team_name.set_text("Platform SRE".to_string());
            st.inputs.team_vault_id.set_text("platform-sre".to_string());
            st.inputs
                .team_passphrase
                .set_text("sre-shared-passphrase-2026".to_string());
        }
        let save_acts = ui.process_message(CloudSyncMessage::TeamEditorSave);
        assert!(
            save_acts
                .iter()
                .any(|a| matches!(a, HostAction::CloseOverlay))
        );
        assert!(
            coordinator
                .inner
                .read()
                .config
                .find_team_vault("platform-sre")
                .is_some()
        );
        assert!(
            coordinator
                .inner
                .read()
                .team_passphrases
                .contains_key("platform-sre")
        );
        assert_eq!(
            coordinator
                .inner
                .read()
                .config
                .find_team_vault("platform-sre")
                .unwrap()
                .role,
            TeamVaultRole::ReadOnly
        );

        // ReadOnly push via UI message MUST be blocked immediately!
        ui.process_message(CloudSyncMessage::TeamPush {
            vault_id: "platform-sre".to_string(),
            force: false,
        });
        assert!(matches!(
            &coordinator.inner.read().status,
            SyncStatus::Error(msg) if msg.contains("Read-Only")
        ));

        // Switch role to ReadWrite, then lock -> wipes team passphrase from RAM!
        ui.process_message(CloudSyncMessage::TeamSwitchRole {
            vault_id: "platform-sre".to_string(),
            role: TeamVaultRole::ReadWrite,
        });
        assert_eq!(
            coordinator
                .inner
                .read()
                .config
                .find_team_vault("platform-sre")
                .unwrap()
                .role,
            TeamVaultRole::ReadWrite
        );
        ui.process_message(CloudSyncMessage::TeamLock("platform-sre".to_string()));
        assert!(
            !coordinator
                .inner
                .read()
                .team_passphrases
                .contains_key("platform-sre")
        );

        // Remove team vault cleanly
        ui.process_message(CloudSyncMessage::TeamRemove("platform-sre".to_string()));
        assert!(
            coordinator
                .inner
                .read()
                .config
                .find_team_vault("platform-sre")
                .is_none()
        );
    }

    #[test]
    fn startup_defers_history_disk_load_and_config_saved_skips_when_locked_or_unconfigured() {
        let mut host = PluginHost::new();
        let coordinator = Arc::new(CloudSyncCoordinator::default());
        let domain = CloudSyncPlugin {
            coordinator: Arc::clone(&coordinator),
        };
        let id = host.register(Box::new(domain)).unwrap();
        let cfg = PluginsConfig::default();
        let tmp_dir =
            std::env::temp_dir().join(format!("pawsh-cs-lazy-{}", uuid::Uuid::new_v4()));

        // Seed an on-disk history file before activation.
        let seeded = RevisionHistoryStore::new(PERSONAL_VAULT_ID, PERSONAL_NAMESPACE, 8);
        seeded
            .save_to_disk(&history_file_path_for(&tmp_dir, PERSONAL_VAULT_ID))
            .expect("seed history file");

        host.activate_plugin(&id, &cfg, &tmp_dir).unwrap();
        // Startup must NOT synchronously read history_stores from disk.
        assert!(coordinator.inner.read().history_stores.is_empty());

        // Locked or unconfigured ConfigSaved must skip auto-sync scheduling completely.
        coordinator.schedule_auto_sync();
        assert_eq!(coordinator.auto_sync_schedule_count(), 0);
        {
            let mut st = coordinator.inner.write();
            st.config.auto_sync = true;
            st.passphrase = Some(Zeroizing::new("passphrase-valid-123".to_string()));
            // Provider is still unconfigured (GitHubGist with empty PAT).
        }
        coordinator.schedule_auto_sync();
        assert_eq!(coordinator.auto_sync_schedule_count(), 0);

        // Opening revision history lazily loads the store on demand.
        let ui = CloudSyncUiPlugin::new(Arc::clone(&coordinator));
        ui.process_message(CloudSyncMessage::OpenRevisionHistory {
            vault_id: PERSONAL_VAULT_ID.to_string(),
        });
        assert!(
            coordinator
                .inner
                .read()
                .history_stores
                .contains_key(PERSONAL_VAULT_ID)
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
