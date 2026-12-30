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
#[cfg(test)]
mod p55_regression_tests;
#[cfg(test)]
mod p55_tests;
pub mod payload;
pub mod personal_scopes;
pub mod providers;
pub mod settings;
pub mod state;
pub mod team;
pub mod team_audit;
pub mod team_crypto;
pub mod team_manifest;
pub mod team_ops;
pub mod team_security_ui;
pub mod team_ui;
pub mod vault;

pub use config::{
    AUTO_SYNC_DEBOUNCE_PRESETS, CloudSyncConfig, DEFAULT_AUTO_SYNC_DEBOUNCE_SECS,
    MAX_AUTO_SYNC_DEBOUNCE_SECS, MIN_AUTO_SYNC_DEBOUNCE_SECS, ProviderKind, ProviderSecrets,
    SyncScopes, TeamMemberRole, TeamSyncCategories, TeamVaultConfig, TeamVaultRole, WebDavAuthMode,
    is_valid_vault_id, sanitize_vault_id,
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
    open_encrypted_credentials_bytes, save_encrypted_credentials, seal_encrypted_credentials_bytes,
};
pub use history::{
    DEFAULT_MAX_SNAPSHOTS, RecordSnapshotParams, RevisionHistoryStore, RevisionSnapshotEntry,
    RollbackResult, SnapshotItemSummary, SnapshotReason, history_file_path_for,
};
pub use payload::{SyncPayload, export_payload, merge_payload_into_config, write_custom_themes};
pub use personal_scopes::{
    HostsScopePayload, KeybindingsScopePayload, LaunchConfigsScopePayload, PersonalScopeId,
    PersonalScopeStatusMap, RunbooksScopePayload, SCOPE_HOSTS, SCOPE_KEYBINDINGS,
    SCOPE_LAUNCH_CONFIGS, SCOPE_RUNBOOKS, ScopeSyncStatus, export_hosts_scope,
    export_keybindings_scope, export_launch_configs_scope, export_runbooks_scope,
    import_runbooks_scope, merge_hosts_into_config, merge_keybindings_into_config,
    merge_launch_configs_on_disk,
};
pub use state::{
    CloudSyncCoordinator, CloudSyncInputFocus, CloudSyncMessage, SavedSecretHints,
    SnapshotInspectionView, SyncNotice, SyncOp, SyncStatus, TeamCategoryKind, TeamVaultEditorState,
};
pub use team::{
    TeamPullOutcome, TeamPullRequest, TeamPullVerifyContext, TeamPushOutcome, TeamPushRequest,
    TeamPushSigningContext, TeamSyncError, TeamSyncedItemRecord, TeamVaultPayload,
    execute_team_pull, execute_team_push, export_team_payload, team_namespace,
};
pub use team_audit::{
    AuditChainReport, AuditSignatureStatus, MAX_TEAM_AUDIT_ENTRIES, NewAuditEvent, TeamAuditAction,
    TeamAuditEntry, TeamAuditError, TeamAuditFilter, TeamAuditFilterCategory, TeamAuditStore,
    team_audit_file_path,
};
pub use team_crypto::{
    GeneratedSigningKey, KeyRevocationOutcome, KeyRotationOutcome, MemberManifestBody,
    MemberPublicKey, RevokedKeyRecord, SignedMemberManifest, SignedTeamPushEnvelope,
    SignedTeamPushMetadata, TeamCryptoError, TeamMemberRecord, TrustedManifestState,
    VerifiedTeamPush, bootstrap_team_owner_manifest, generate_and_store_signing_key,
    revoke_member_keys, rotate_own_signing_key, sign_team_push_envelope,
    signing_key_credential_key, team_manifest_cache_path, upsert_member_and_sign_manifest,
    verify_manifest_chain, verify_manifest_transition, verify_signed_team_push,
};
pub use vault::{
    DecryptedVaultBundle, EncryptedVaultBundle, SCOPE_HISTORY, VAULT_HISTORY_SCHEMA_VERSION,
    VaultBundleInput, VaultBundleSealMeta, VaultContributorScopeData, VaultCredentialItem,
    VaultCredentialKind, VaultSshKeyPair, export_contributor_scopes,
    export_ssh_credentials_in_memory, export_ssh_key_pairs, import_contributor_scopes,
    import_ssh_credentials_in_memory, import_ssh_key_pairs, open_vault_bundle, seal_vault_bundle,
};

use gpui_kit::{AnyElement, App, AsyncWindowContext, Keystroke, Task, Window};
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, LocalVaultKeyProvider, OverlayId,
    PawshPlugin, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, SettingsSearchItem,
    SettingsTabDescriptor,
};
use pawsh_ui::{HostActionSink, IconName, TextEditOutcome, UiPlugin, WorkspaceRenderView};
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
pub const OVERLAY_TEAM_SECURITY: &str = "pawsh.cloud_sync.team_security";

pub const CMD_PUSH: &str = "cloud_sync.push";
pub const CMD_PULL: &str = "cloud_sync.pull";
pub const CMD_OPEN_SETTINGS: &str = "cloud_sync.open_settings";
pub const CMD_OPEN_HISTORY: &str = "cloud_sync.open_history";
pub const CMD_OPEN_CONFLICT_DIFF: &str = "cloud_sync.open_conflict_diff";

pub const ICON_CLOUD_SYNC_PATH: &str = "icons/pawsh-cloud-sync.svg";

const ICON_CLOUD_SYNC_SVG: &[u8] = IconName::CloudSync.svg_bytes();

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

/// Decoupled [`LocalVaultKeyProvider`] registered in [`pawsh_plugin_api::ServiceRegistry`]
/// while `pawsh.cloud_sync` is active so peer plugins can encrypt local files using the unlocked
/// vault without any compile-time dependency on `pawsh-plugin-cloud-sync`.
struct CloudSyncVaultKeyProvider {
    coordinator: Arc<CloudSyncCoordinator>,
}

impl LocalVaultKeyProvider for CloudSyncVaultKeyProvider {
    fn is_vault_unlocked(&self) -> bool {
        let st = self.coordinator.inner.read();
        st.active && st.is_unlocked()
    }

    fn vault_unlock_epoch(&self) -> u64 {
        self.coordinator.inner.read().vault_epoch
    }

    fn derive_local_key(&self, domain: &str, salt: &[u8]) -> Option<Zeroizing<[u8; 32]>> {
        let pass = {
            let st = self.coordinator.inner.read();
            if !st.active {
                return None;
            }
            st.passphrase.clone()?
        };
        crypto::derive_local_domain_key(&pass, salt, domain).ok()
    }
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
        let (cfg, parse_err) = match CloudSyncConfig::try_from_toml(ctx.raw_config()) {
            Ok(c) => (c, None),
            Err(err) => {
                tracing::error!(%err, "corrupted pawsh.cloud_sync config detected on activate");
                (CloudSyncConfig::default(), Some(err))
            }
        };
        {
            let mut st = self.coordinator.inner.write();
            st.active = true;
            st.config_root = ctx.config_root().to_path_buf();
            st.inputs.sync_from_config(&cfg);
            st.config = cfg;
            if let Some(err) = parse_err {
                st.set_raw_error(err);
            } else if !st.is_unlocked() {
                st.status = SyncStatus::Locked;
            }
        }
        self.coordinator.sync_services(ctx.services());
        state::refresh_disk_vault_flag_async(&self.coordinator);

        let vault_key_provider: Arc<dyn LocalVaultKeyProvider> =
            Arc::new(CloudSyncVaultKeyProvider {
                coordinator: Arc::clone(&self.coordinator),
            });
        ctx.register_service::<Arc<dyn LocalVaultKeyProvider>>(Arc::new(vault_key_provider))?;

        ctx.subscribe_hooks(HookFlags::ON_CONFIG_SAVED | HookFlags::ON_LOCALE_CHANGED)?;

        ctx.register_command(
            CommandSpec::new(CMD_PUSH, PLUGIN_ID, "Cloud Sync: Push Settings Now")
                .with_description(
                    "Encrypt and upload Pawsh settings and opted-in vault scopes to the configured cloud sync provider",
                )
                .with_category("Tools")
                .with_icon(IconName::Upload.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_PULL, PLUGIN_ID, "Cloud Sync: Pull Settings Now")
                .with_description(
                    "Download, decrypt, and live-apply Pawsh settings and vault scopes from the cloud sync provider",
                )
                .with_category("Tools")
                .with_icon(IconName::Download.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_OPEN_SETTINGS, PLUGIN_ID, "Open Cloud Sync Settings")
                .with_description(
                    "Configure zero-knowledge encrypted settings sync, credential vault, revision history, and team vaults",
                )
                .with_category("Tools")
                .with_icon(IconName::CloudSync.asset_path()),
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
            .with_icon(IconName::History.asset_path()),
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
            .with_icon(IconName::AlertTriangle.asset_path()),
        )?;

        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.coordinator.deactivate_and_lock();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let mut cancel_timer = false;
        {
            let mut st = self.coordinator.inner.write();
            match CloudSyncConfig::try_from_toml(Some(config)) {
                Ok(cfg) => {
                    cancel_timer = !cfg.auto_sync;
                    st.config = cfg.clone();
                    if st.inputs.focused.is_none() {
                        st.inputs.sync_from_config(&cfg);
                    }
                }
                Err(err) => {
                    tracing::error!(%err, "ignoring corrupted pawsh.cloud_sync config reload");
                    st.set_raw_error(err);
                }
            }
        }
        if cancel_timer {
            self.coordinator.cancel_auto_sync();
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
        if self.wakeup_task.is_some() || cx.is_test() {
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

    fn focused_settings_field_is_active(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if !Self::is_settings_tab_active(view) {
            return false;
        }
        let Some(focused) = self.coordinator.inner.read().inputs.focused else {
            return false;
        };
        let Some(field_sub) = focused.settings_sub_section() else {
            return false;
        };
        match view.active_settings_sub_section {
            Some(active_sub) => active_sub == field_sub,
            None => true,
        }
    }

    fn capture_settings_snapshot(&self) -> settings::SettingsRenderSnapshot {
        let st = self.coordinator.inner.read();
        let team_unlocked_ids: BTreeSet<String> = st.team_passphrases.keys().cloned().collect();
        settings::SettingsRenderSnapshot {
            config: st.config.clone(),
            inputs: st.inputs.clone(),
            status: st.status.clone(),
            status_notice: st.status_notice.clone(),
            unlocked: st.is_unlocked(),
            has_vault_on_disk: st.has_encrypted_vault_on_disk_cached(),
            has_sealed_session_secrets: st.sealed_session_secrets.is_some(),
            has_ram_secrets: !st.secrets.is_empty(),
            secrets_dirty: st.has_unsaved_secrets_cached(),
            saved_secret_hints: st.saved_secret_hints.clone(),
            has_active_conflict: st.active_conflict.is_some(),
            personal_history_count: st.personal_history_count(),
            discovered_contributors: st.discovered_contributors(),
            personal_scope_statuses: st.personal_scope_statuses.clone(),
            team_unlocked_ids,
            team_statuses: st.team_statuses.clone(),
            team_synced_items: st.team_synced_items.clone(),
            active_team_unlock_id: st.active_team_unlock_id.clone(),
        }
    }

    fn is_our_overlay_active(view: &WorkspaceRenderView<'_>) -> bool {
        view.active_overlay.is_some_and(|id| {
            matches!(
                id.as_str(),
                OVERLAY_CONFLICT_DIFF
                    | OVERLAY_REVISION_HISTORY
                    | OVERLAY_TEAM_VAULT_EDITOR
                    | OVERLAY_TEAM_SECURITY
            )
        })
    }

    fn process_message(&self, msg: CloudSyncMessage) -> Vec<HostAction> {
        match msg {
            CloudSyncMessage::FocusInput(focus) => {
                self.coordinator.inner.write().inputs.focused = focus;
                vec![HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::SetInputText { focus, text } => {
                {
                    let mut st = self.coordinator.inner.write();
                    st.inputs.focused = Some(focus);
                    st.inputs.field_mut(focus).set_text(text);
                }
                self.flush_focused_edit(focus)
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
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::SetWebDavAuthMode(mode) => {
                let mut st = self.coordinator.inner.write();
                st.config.webdav_auth_mode = mode;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleWebDavAllowHttp => {
                let mut st = self.coordinator.inner.write();
                st.config.webdav_allow_insecure_http = !st.config.webdav_allow_insecure_http;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleS3ForcePathStyle => {
                let mut st = self.coordinator.inner.write();
                st.config.s3_force_path_style = !st.config.s3_force_path_style;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleS3AllowHttp => {
                let mut st = self.coordinator.inner.write();
                st.config.s3_allow_insecure_http = !st.config.s3_allow_insecure_http;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleScopeCore => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.core_terminal = !st.config.scopes.core_terminal;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleScopeAppearance => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.appearance = !st.config.scopes.appearance;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleScopePlugins => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.plugins = !st.config.scopes.plugins;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleScopeHosts => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.hosts = !st.config.scopes.hosts;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleScopeKeybindings => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.keybindings = !st.config.scopes.keybindings;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleScopeLaunchConfigs => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.launch_configs = !st.config.scopes.launch_configs;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleScopeRunbooks => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.runbooks = !st.config.scopes.runbooks;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleScopeHistory => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.history = !st.config.scopes.history;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleScopeEncryptedVault => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.encrypted_vault = !st.config.scopes.encrypted_vault;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleVaultSshCredentials => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.vault_ssh_credentials = !st.config.scopes.vault_ssh_credentials;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleVaultSshKeys => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.vault_ssh_keys = !st.config.scopes.vault_ssh_keys;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleVaultPluginScopes => {
                let mut st = self.coordinator.inner.write();
                st.config.scopes.vault_plugin_scopes = !st.config.scopes.vault_plugin_scopes;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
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
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::SetVaultCipher(cipher) => {
                let mut st = self.coordinator.inner.write();
                st.config.vault_cipher = cipher;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::SetVaultKdfProfile(profile) => {
                let mut st = self.coordinator.inner.write();
                st.config.vault_kdf_profile = profile;
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleAutoSync => {
                let (save, turned_off) = {
                    let mut st = self.coordinator.inner.write();
                    st.config.auto_sync = !st.config.auto_sync;
                    (
                        HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml()),
                        !st.config.auto_sync,
                    )
                };
                if turned_off {
                    self.coordinator.cancel_auto_sync();
                }
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::SetAutoSyncDebounceSecs(secs) => {
                let mut st = self.coordinator.inner.write();
                st.config.auto_sync_debounce_secs =
                    secs.clamp(MIN_AUTO_SYNC_DEBOUNCE_SECS, MAX_AUTO_SYNC_DEBOUNCE_SECS);
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::ToggleRememberCreds => {
                let (save, vault_path, has_root, enabled_now, should_save_now) = {
                    let mut st = self.coordinator.inner.write();
                    st.config.remember_encrypted_credentials =
                        !st.config.remember_encrypted_credentials;
                    let enabled = st.config.remember_encrypted_credentials;
                    let path = st.credentials_vault_path();
                    let has_root = !st.config_root.as_os_str().is_empty();
                    if !enabled {
                        if !st.is_unlocked() {
                            // Toggling off while locked gives a clean reset escape hatch.
                            st.sealed_session_secrets = None;
                            st.saved_secret_hints = SavedSecretHints::default();
                        }
                        st.persisted_secrets_gen = 0;
                    }
                    let should_save =
                        enabled && st.is_unlocked() && has_root && !st.secrets.is_empty();
                    (
                        HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml()),
                        path,
                        has_root,
                        enabled,
                        should_save,
                    )
                };
                if !enabled_now {
                    let rt = {
                        let mut st = self.coordinator.inner.write();
                        st.has_disk_credentials_vault = false;
                        if st.is_unlocked() {
                            st.set_ready_notice(
                                SyncNotice::CredentialsMemoryOnly,
                                "Credentials kept in memory for this session only",
                            );
                        }
                        st.runtime.clone()
                    };
                    if has_root {
                        state::spawn_remove_file_if_present(rt, vault_path);
                    }
                    return vec![save, HostAction::NotifyPluginUi];
                }
                let mut actions = vec![save];
                if should_save_now {
                    actions.extend(self.coordinator.save_encrypted_credentials_async());
                } else {
                    actions.push(HostAction::NotifyPluginUi);
                }
                actions
            }
            CloudSyncMessage::UnlockVault => self.coordinator.unlock_vault(),
            CloudSyncMessage::LockVault => self.coordinator.lock_vault(),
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
                    st.status_notice = None;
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
                self.coordinator.ensure_history_store_async(vault_id, ns);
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
                let should_persist = {
                    let mut st = self.coordinator.inner.write();
                    let pass = st.inputs.team_unlock_passphrase.text().to_string();
                    if let Err(err) = crypto::validate_passphrase(&pass) {
                        st.team_statuses.insert(vault_id, err.to_string());
                        st.set_error_notice(SyncNotice::WeakPassphrase, err.to_string());
                        return vec![HostAction::NotifyPluginUi];
                    }
                    st.team_passphrases
                        .insert(vault_id.clone(), Zeroizing::new(pass.clone()));
                    st.secrets.team_passphrases.insert(vault_id.clone(), pass);
                    st.mark_secrets_dirty();
                    st.inputs.team_unlock_passphrase.zeroize_and_clear();
                    st.active_team_unlock_id = None;
                    st.team_statuses
                        .insert(vault_id, "Team vault unlocked in memory".to_string());
                    st.is_unlocked() && st.config.remember_encrypted_credentials
                };
                if should_persist {
                    self.coordinator.persist_credentials_quietly();
                }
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
                    // Cryptographic role enforcement: NEVER allow a verified Viewer to flip to ReadWrite!
                    if tv.verified_role.is_some_and(|r| !r.can_push())
                        && role == TeamVaultRole::ReadWrite
                    {
                        tv.role = TeamVaultRole::ReadOnly;
                        let msg =
                            "Verified Viewer role is read-only and cannot switch to Read-Write"
                                .to_string();
                        st.team_statuses.insert(vault_id, msg.clone());
                        st.set_raw_error(msg);
                        return vec![HostAction::NotifyPluginUi];
                    }
                    tv.role = role;
                }
                if let Some(items) = st.team_synced_items.get_mut(&vault_id) {
                    let ro = role == TeamVaultRole::ReadOnly;
                    for item in items {
                        item.read_only = ro;
                    }
                }
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::TeamPull(vault_id) => self.coordinator.team_pull(vault_id),
            CloudSyncMessage::TeamPush { vault_id, force } => {
                self.coordinator.team_push(vault_id, force)
            }
            CloudSyncMessage::TeamRemove(vault_id) => {
                let (save, should_persist) = {
                    let mut st = self.coordinator.inner.write();
                    st.config.team_vaults.retain(|t| t.vault_id != vault_id);
                    let removed_pass = st.team_passphrases.remove(&vault_id).is_some()
                        | st.secrets.team_passphrases.remove(&vault_id).is_some();
                    if removed_pass {
                        st.mark_secrets_dirty();
                    }
                    st.team_statuses.remove(&vault_id);
                    st.team_synced_items.remove(&vault_id);
                    st.team_manifests.remove(&vault_id);
                    st.team_audit_stores.remove(&vault_id);
                    st.team_security_loaded.remove(&vault_id);
                    st.team_security_loading.remove(&vault_id);
                    st.history_stores.remove(&vault_id);
                    if st.active_team_unlock_id.as_deref() == Some(vault_id.as_str()) {
                        st.active_team_unlock_id = None;
                    }
                    if st.active_team_security_vault_id.as_deref() == Some(vault_id.as_str()) {
                        st.active_team_security_vault_id = None;
                    }
                    let persist = removed_pass
                        && st.is_unlocked()
                        && st.config.remember_encrypted_credentials;
                    (
                        HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml()),
                        persist,
                    )
                };
                if should_persist {
                    self.coordinator.persist_credentials_quietly();
                }
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::OpenTeamSecurity(vault_id) => {
                {
                    let mut st = self.coordinator.inner.write();
                    st.active_team_security_vault_id = Some(vault_id.clone());
                    st.inputs.team_audit_search.clear();
                    st.inputs.focused = Some(CloudSyncInputFocus::TeamAuditSearch);
                    st.team_audit_filter = TeamAuditFilter::default();
                }
                self.coordinator.ensure_team_security_loaded_async(vault_id);
                vec![
                    HostAction::OpenOverlay(OverlayId::from(OVERLAY_TEAM_SECURITY)),
                    HostAction::NotifyPluginUi,
                ]
            }
            CloudSyncMessage::CloseTeamSecurity => {
                {
                    let mut st = self.coordinator.inner.write();
                    st.active_team_security_vault_id = None;
                    if st.inputs.focused == Some(CloudSyncInputFocus::TeamAuditSearch) {
                        st.inputs.focused = None;
                    }
                }
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::TeamBootstrapIdentity(vault_id) => {
                self.coordinator.team_bootstrap_identity(vault_id)
            }
            CloudSyncMessage::TeamRotateSigningKey {
                vault_id,
                revoke_old_immediately,
            } => self
                .coordinator
                .team_rotate_signing_key(vault_id, revoke_old_immediately),
            CloudSyncMessage::TeamRevokeKey {
                vault_id,
                member_id,
                key_id,
                reason,
            } => self
                .coordinator
                .team_revoke_key(vault_id, member_id, key_id, reason),
            CloudSyncMessage::TeamAcknowledgeKeyRotation(vault_id) => {
                let mut st = self.coordinator.inner.write();
                let manifest_enc_epoch = st
                    .team_manifests
                    .get(&vault_id)
                    .map(|m| m.current.body.encryption_key_epoch);
                if let Some(tv) = st.config.find_team_vault_mut(&vault_id) {
                    tv.encryption_key_rotation_required = false;
                    if let Some(ep) = manifest_enc_epoch {
                        tv.acknowledged_encryption_key_epoch = ep;
                    }
                }
                let save = HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml());
                vec![save, HostAction::NotifyPluginUi]
            }
            CloudSyncMessage::TeamAuditSetFilter(category) => {
                self.coordinator.inner.write().team_audit_filter.category = category;
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    fn flush_focused_edit(&self, focus: CloudSyncInputFocus) -> Vec<HostAction> {
        if focus == CloudSyncInputFocus::TeamAuditSearch {
            let mut st = self.coordinator.inner.write();
            st.team_audit_filter.query = st.inputs.team_audit_search.text().to_string();
            return vec![HostAction::NotifyPluginUi];
        }
        if focus.is_team_editor_field() || focus == CloudSyncInputFocus::TeamUnlockPassphrase {
            return vec![HostAction::NotifyPluginUi];
        }
        let mut st = self.coordinator.inner.write();
        let mut cfg = st.config.clone();
        let mut sec = st.secrets.clone();
        let cfg_changed = st.inputs.flush_to_state(&mut cfg, &mut sec);
        if sec != st.secrets {
            st.secrets = sec;
            st.mark_secrets_dirty();
        }
        if cfg_changed && !focus.is_secret() {
            st.config = cfg;
            vec![
                HostAction::save_plugin_config(PLUGIN_ID, st.config.to_toml()),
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
        if !self.coordinator.inner.read().active {
            return false;
        }
        if Self::is_our_overlay_active(view) {
            return true;
        }
        self.focused_settings_field_is_active(view)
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
        state::refresh_disk_vault_flag_async(&self.coordinator);
        self.coordinator.drain_pending_actions()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.wakeup_task = None;
        *self.sink_slot.borrow_mut() = None;
        self.coordinator.pending_actions.lock().clear();
        self.coordinator.deactivate_and_lock();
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
        if !self.coordinator.inner.read().active {
            return Vec::new();
        }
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
        if !self.coordinator.inner.read().active {
            return Vec::new();
        }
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
        if !self.coordinator.inner.read().active {
            return None;
        }
        let our_overlay = Self::is_our_overlay_active(view);
        if !our_overlay && !self.focused_settings_field_is_active(view) {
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
                st.inspected_snapshot = None;
                st.active_team_security_vault_id = None;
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
        if !self.coordinator.inner.read().active
            || (!Self::is_our_overlay_active(view) && !self.focused_settings_field_is_active(view))
        {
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
        if !self.coordinator.inner.read().active
            || (!Self::is_our_overlay_active(view) && !self.focused_settings_field_is_active(view))
        {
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
        if !self.coordinator.inner.read().active {
            return None;
        }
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
            OVERLAY_TEAM_SECURITY => {
                let (vid, needs_load) = {
                    let st = self.coordinator.inner.read();
                    let vid = st.active_team_security_vault_id.clone();
                    let needs = vid.as_ref().is_some_and(|v| {
                        !st.team_security_loaded.contains(v)
                            && !st.team_security_loading.contains(v)
                    });
                    (vid, needs)
                };
                if needs_load && let Some(ref v) = vid {
                    self.coordinator
                        .ensure_team_security_loaded_async(v.clone());
                }
                let st = self.coordinator.inner.read();
                let team = vid
                    .as_deref()
                    .and_then(|v| st.config.find_team_vault(v))
                    .cloned();
                let manifest = vid
                    .as_deref()
                    .and_then(|v| st.team_manifests.get(v))
                    .cloned();
                let audit_store = vid
                    .as_deref()
                    .and_then(|v| st.team_audit_stores.get(v))
                    .cloned()
                    .unwrap_or_else(|| {
                        TeamAuditStore::new(
                            vid.as_deref().unwrap_or("team"),
                            MAX_TEAM_AUDIT_ENTRIES,
                        )
                    });
                let filter = st.team_audit_filter.clone();
                let inputs = st.inputs.clone();
                let busy = st.is_busy();
                drop(st);

                let snap = team
                    .as_ref()
                    .map(|t| team_security_ui::TeamSecurityRenderSnapshot {
                        team: t,
                        manifest: manifest.as_ref(),
                        audit_store: &audit_store,
                        audit_filter: &filter,
                        inputs: &inputs,
                        busy,
                    });
                Some(team_security_ui::render_team_security_modal(
                    snap.as_ref(),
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
            icon_path: Some(IconName::CloudSync.asset_path().to_string()),
            priority: 68,
        }]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        (tab_id == TAB_CLOUD_SYNC).then(|| i18n::CloudSyncKey::TabDescription.key().to_string())
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<pawsh_plugin_api::SettingsSubSectionDescriptor> {
        if tab_id != TAB_CLOUD_SYNC || !self.coordinator.inner.read().active {
            return Vec::new();
        }
        let snap = self.capture_settings_snapshot();
        settings::build_settings_sub_sections(&snap, view)
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_CLOUD_SYNC || !self.coordinator.inner.read().active {
            return None;
        }
        self.coordinator.sync_services(view.services);
        self.attach_sink(sink);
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
        let snap = self.capture_settings_snapshot();
        Some(settings::render_settings_overview_header(&snap, view, sink))
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_CLOUD_SYNC || !self.coordinator.inner.read().active {
            return None;
        }
        self.coordinator.sync_services(view.services);
        self.attach_sink(sink);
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
        let snap = self.capture_settings_snapshot();
        settings::render_settings_sub_section(sub_section_id, &snap, view, sink)
    }

    fn clear_settings_input_focus(&mut self) {
        let mut st = self.coordinator.inner.write();
        if st
            .inputs
            .focused
            .is_some_and(CloudSyncInputFocus::is_settings_field)
        {
            st.inputs.focused = None;
        }
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        use i18n::CloudSyncKey as K;
        use settings::{SUB_ENCRYPTION, SUB_HISTORY_TEAMS, SUB_PROVIDER, SUB_SCOPES};
        vec![
            SettingsSearchItem::new(TAB_CLOUD_SYNC, K::SectionProvider.key())
                .with_anchor(SUB_PROVIDER)
                .with_keywords([
                    K::ProviderGithubGist.key(),
                    K::ProviderWebDav.key(),
                    K::ProviderS3.key(),
                    K::ProviderFolder.key(),
                    K::FieldGithubPat.key(),
                    K::FieldGistId.key(),
                    K::FieldWebDavUrl.key(),
                    K::FieldS3Endpoint.key(),
                    K::FieldS3Bucket.key(),
                    K::FieldS3Region.key(),
                    K::ToggleS3PathStyle.key(),
                    K::ToggleAllowHttp.key(),
                    K::FieldFolderPath.key(),
                    "gist",
                    "webdav",
                    "s3",
                    "backup",
                ]),
            SettingsSearchItem::new(TAB_CLOUD_SYNC, K::SectionEncryption.key())
                .with_anchor(SUB_ENCRYPTION)
                .with_keywords([
                    K::FieldPassphrase.key(),
                    K::FieldCipher.key(),
                    K::FieldKdfProfile.key(),
                    K::ToggleRememberCreds.key(),
                    "argon2",
                    "aes",
                    "e2ee",
                    "encrypt",
                ]),
            SettingsSearchItem::new(TAB_CLOUD_SYNC, K::SectionScopes.key())
                .with_anchor(SUB_SCOPES)
                .with_keywords([
                    K::ScopeCore.key(),
                    K::ScopeAppearance.key(),
                    K::ScopePlugins.key(),
                    K::ScopeHosts.key(),
                    K::ScopeKeybindings.key(),
                    K::ScopeLaunchConfigs.key(),
                    K::ScopeRunbooks.key(),
                    K::ScopeHistory.key(),
                    K::ToggleAutoSync.key(),
                    K::FieldAutoSyncInterval.key(),
                    "hosts",
                    "keybindings",
                    "launch configs",
                    "runbooks",
                    "command history",
                    "debounce",
                ]),
            SettingsSearchItem::new(TAB_CLOUD_SYNC, K::SectionVault.key())
                .with_anchor(SUB_SCOPES)
                .with_keywords([
                    K::ScopeEncryptedVault.key(),
                    K::ScopeVaultSshCreds.key(),
                    K::ScopeVaultSshKeys.key(),
                    K::ScopeVaultPluginScopes.key(),
                ]),
            SettingsSearchItem::new(TAB_CLOUD_SYNC, K::SectionHistory.key())
                .with_anchor(SUB_HISTORY_TEAMS)
                .with_keywords([K::ActionOpenHistory.key(), K::ActionCreateCheckpoint.key()]),
            SettingsSearchItem::new(TAB_CLOUD_SYNC, K::SectionTeamVaults.key())
                .with_anchor(SUB_HISTORY_TEAMS)
                .with_keywords([
                    K::TeamSecurityAuditBtn.key(),
                    K::TeamSigningSection.key(),
                    K::TeamAuditSection.key(),
                    "team",
                    "shared vault",
                    "ed25519",
                    "audit",
                    "revoke",
                ]),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_CLOUD_SYNC || !self.coordinator.inner.read().active {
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

        let snap = self.capture_settings_snapshot();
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
        let tmp_dir = std::env::temp_dir().join(format!("pawsh-cs-lazy-{}", uuid::Uuid::new_v4()));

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

    #[test]
    fn toggle_remember_creds_auto_saves_and_lock_unlock_works_via_ui_messages() {
        let root = std::env::temp_dir().join(format!("pawsh-ui-rem-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();

        let coordinator = Arc::new(CloudSyncCoordinator::default());
        let ui = CloudSyncUiPlugin::new(Arc::clone(&coordinator));
        {
            let mut st = coordinator.inner.write();
            st.active = true;
            st.config_root = root.clone();
            st.config.provider = ProviderKind::S3;
            st.config.s3_endpoint = "http://10.0.0.100:9001".to_string();
            st.config.s3_bucket = "backup-desktop".to_string();
            st.config.s3_access_key_id = "AKIA12345".to_string();
            st.config.s3_allow_insecure_http = true;
            st.config.remember_encrypted_credentials = false;
            let cfg_clone = st.config.clone();
            st.inputs.sync_from_config(&cfg_clone);
            st.inputs.passphrase.set_text("ui-passphrase-2026");
        }

        // Unlock, type S3 secret, toggle Remember ON -> must immediately persist credentials.enc!
        ui.process_message(CloudSyncMessage::UnlockVault);
        {
            let mut st = coordinator.inner.write();
            st.inputs.s3_secret_key.set_text("s3-ui-secret-key");
            st.inputs.focused = Some(CloudSyncInputFocus::S3SecretKey);
        }
        ui.flush_focused_edit(CloudSyncInputFocus::S3SecretKey);
        ui.process_message(CloudSyncMessage::ToggleRememberCreds);
        assert!(
            coordinator
                .inner
                .read()
                .config
                .remember_encrypted_credentials
        );
        assert!(coordinator.inner.read().has_encrypted_vault_on_disk());

        // Toggle Remember OFF while unlocked -> deletes credentials.enc, but Lock -> Unlock still restores!
        ui.process_message(CloudSyncMessage::ToggleRememberCreds);
        assert!(
            !coordinator
                .inner
                .read()
                .config
                .remember_encrypted_credentials
        );
        assert!(!coordinator.inner.read().has_encrypted_vault_on_disk());
        assert_eq!(
            coordinator.inner.read().status_notice,
            Some(SyncNotice::CredentialsMemoryOnly)
        );

        ui.process_message(CloudSyncMessage::LockVault);
        assert!(!coordinator.inner.read().is_unlocked());
        assert!(!coordinator.inner.read().has_encrypted_vault_on_disk());
        assert!(coordinator.inner.read().sealed_session_secrets.is_some());

        coordinator
            .inner
            .write()
            .inputs
            .passphrase
            .set_text("ui-passphrase-2026");
        ui.process_message(CloudSyncMessage::UnlockVault);
        assert!(coordinator.inner.read().is_unlocked());
        assert_eq!(
            coordinator.inner.read().secrets.s3_secret_access_key,
            "s3-ui-secret-key"
        );
        providers::build_provider(
            &coordinator.inner.read().config,
            &coordinator.inner.read().secrets,
        )
        .expect("S3 provider must build after lock/unlock");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn async_runtime_lock_and_unlock_roundtrip_restores_all_provider_credentials() {
        let root = std::env::temp_dir().join(format!("pawsh-async-lock-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();

        let coordinator = Arc::new(CloudSyncCoordinator::default());
        let ui = CloudSyncUiPlugin::new(Arc::clone(&coordinator));
        {
            let mut st = coordinator.inner.write();
            st.active = true;
            st.config_root = root.clone();
            st.runtime = Some(tokio::runtime::Handle::current());
            st.config.provider = ProviderKind::S3;
            st.config.s3_endpoint = "https://r2.example.com".to_string();
            st.config.s3_bucket = "pawsh".to_string();
            st.config.s3_access_key_id = "AKIAASYNC".to_string();
            st.config.webdav_url = "https://dav.example.com".to_string();
            st.config.webdav_username = "bob".to_string();
            st.config.remember_encrypted_credentials = true;
            let cfg_clone = st.config.clone();
            st.inputs.sync_from_config(&cfg_clone);
            st.inputs.passphrase.set_text("async-vault-pass-99");
        }

        ui.process_message(CloudSyncMessage::UnlockVault);
        {
            let mut st = coordinator.inner.write();
            st.inputs.s3_secret_key.set_text("async-s3-secret");
            st.inputs.webdav_password.set_text("async-dav-pass");
            st.inputs.github_pat.set_text("ghp_async_pat");
            st.mark_secrets_dirty();
        }

        // Trigger async lock_vault and await completion notification.
        ui.process_message(CloudSyncMessage::LockVault);
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                let notified = coordinator.result_notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if !coordinator.inner.read().is_busy() && !coordinator.inner.read().is_unlocked() {
                    break;
                }
                notified.await;
            }
        })
        .await
        .expect("async lock_vault must complete cleanly");

        assert!(!coordinator.inner.read().is_unlocked());
        assert!(coordinator.inner.read().secrets.is_empty());
        assert!(coordinator.inner.read().has_encrypted_vault_on_disk());

        // Trigger async unlock_vault and await restoration.
        coordinator
            .inner
            .write()
            .inputs
            .passphrase
            .set_text("async-vault-pass-99");
        ui.process_message(CloudSyncMessage::UnlockVault);
        tokio::time::timeout(std::time::Duration::from_secs(30), async {
            loop {
                let notified = coordinator.result_notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if !coordinator.inner.read().is_busy() && coordinator.inner.read().is_unlocked() {
                    break;
                }
                notified.await;
            }
        })
        .await
        .expect("async unlock_vault must complete cleanly");

        let st = coordinator.inner.read();
        assert!(st.is_unlocked());
        assert_eq!(st.secrets.s3_secret_access_key, "async-s3-secret");
        assert_eq!(st.secrets.webdav_password, "async-dav-pass");
        assert_eq!(st.secrets.github_pat, "ghp_async_pat");
        providers::build_provider(&st.config, &st.secrets)
            .expect("S3 provider must build after async lock/unlock");

        drop(st);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cloud_sync_registers_decoupled_local_vault_key_provider_and_purges_on_deactivate() {
        use pawsh_plugin_api::{PluginHost, PluginsConfig};

        let mut host = PluginHost::new();
        let (domain, _ui) = create_plugin();
        let id = host.register(domain).expect("register cloud_sync");
        let mut cfg = PluginsConfig::default();
        cfg.set_enabled(PLUGIN_ID, true);
        let tmp =
            std::env::temp_dir().join(format!("pawsh-cloud-sync-vault-svc-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        host.activate_configured(&cfg, &tmp);

        let provider = host
            .services()
            .get::<Arc<dyn LocalVaultKeyProvider>>()
            .expect("LocalVaultKeyProvider registered on activate");
        assert!(!provider.is_vault_unlocked());
        assert!(
            provider
                .derive_local_key("pawsh.ai.chat.v1", &[7u8; 16])
                .is_none()
        );

        host.deactivate_plugin(&id).expect("deactivate cloud_sync");
        assert!(
            host.services()
                .get::<Arc<dyn LocalVaultKeyProvider>>()
                .is_none(),
            "LocalVaultKeyProvider must purge on deactivate"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn set_input_text_updates_folder_path_and_team_override_and_persists() {
        let coordinator = Arc::new(CloudSyncCoordinator::default());
        let ui = CloudSyncUiPlugin::new(Arc::clone(&coordinator));

        // 1. Personal local sync folder path persists immediately into config
        let actions = ui.process_message(CloudSyncMessage::SetInputText {
            focus: CloudSyncInputFocus::FolderPath,
            text: "/Users/alice/Dropbox/PawshSync".to_string(),
        });
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. })),
            "picking folder path must persist plugin config"
        );
        {
            let st = coordinator.inner.read();
            assert_eq!(st.inputs.focused, Some(CloudSyncInputFocus::FolderPath));
            assert_eq!(
                st.inputs.folder_path.text(),
                "/Users/alice/Dropbox/PawshSync"
            );
            assert_eq!(st.config.folder_path, "/Users/alice/Dropbox/PawshSync");
        }

        // 2. Team folder override updates modal input cleanly
        let actions = ui.process_message(CloudSyncMessage::SetInputText {
            focus: CloudSyncInputFocus::TeamFolderOverride,
            text: "/shared/team-vault".to_string(),
        });
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        let st = coordinator.inner.read();
        assert_eq!(
            st.inputs.focused,
            Some(CloudSyncInputFocus::TeamFolderOverride)
        );
        assert_eq!(st.inputs.team_folder_override.text(), "/shared/team-vault");
    }

    #[test]
    fn cloud_sync_settings_sub_menus_overview_search_anchors_and_focus_gating() {
        use gpui_kit::{px, size};
        use pawsh_config::TerminalSettings;
        use pawsh_core::{I18nRegistry, TabId, ThemeTone, WindowId};
        use pawsh_plugin_api::{ActiveSessionsDisplay, CommandRegistry, ServiceRegistry};
        use pawsh_ui::{ChromeLayoutState, MotionPolicy, ResolvedTheme, host_action_sink};

        let coordinator = Arc::new(CloudSyncCoordinator::default());
        coordinator.inner.write().active = true;
        let mut ui = CloudSyncUiPlugin::new(Arc::clone(&coordinator));

        let theme = Arc::new(ResolvedTheme::core_default());
        let motion = MotionPolicy::instant();
        let i18n = I18nRegistry::new().snapshot();
        let term_cfg = TerminalSettings::default();
        let commands = CommandRegistry::new();
        let services = ServiceRegistry::new();
        let sink = host_action_sink(|_, _, _| {});

        let mut view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term_cfg,
            active_sessions_display: ActiveSessionsDisplay::default(),
            chrome_layout: ChromeLayoutState::default(),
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
            viewport_size: size(px(1100.0), px(760.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_CLOUD_SYNC),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        assert!(ui.settings_tab_description(TAB_CLOUD_SYNC, &view).is_some());
        let subs = ui.settings_sub_sections(TAB_CLOUD_SYNC, &view);
        let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["encryption", "provider", "scopes", "history_teams"]
        );

        assert!(
            ui.render_settings_overview_header(TAB_CLOUD_SYNC, &view, &sink)
                .is_some()
        );
        for id in &ids {
            assert!(
                ui.render_settings_sub_section(TAB_CLOUD_SYNC, id, &view, &sink)
                    .is_some()
            );
        }
        assert!(
            ui.render_settings_sub_section(TAB_CLOUD_SYNC, "unknown", &view, &sink)
                .is_none()
        );
        assert!(
            ui.render_settings_tab(TAB_CLOUD_SYNC, &view, &sink)
                .is_some()
        );

        for item in ui.settings_search_items(&view) {
            let anchor = item
                .anchor_id
                .as_deref()
                .expect("cloud sync search item must specify anchor");
            assert!(ids.contains(&anchor), "unknown anchor `{anchor}`");
        }

        coordinator.inner.write().inputs.focused = Some(CloudSyncInputFocus::Passphrase);
        view.active_settings_sub_section = Some("encryption");
        assert!(ui.wants_input(&view));
        view.active_settings_sub_section = Some("provider");
        assert!(!ui.wants_input(&view));

        ui.clear_settings_input_focus();
        assert_eq!(coordinator.inner.read().inputs.focused, None);
        view.active_settings_sub_section = None;
        assert!(!ui.wants_input(&view));

        // Modal inputs must remain intact when clearing settings focus.
        coordinator.inner.write().inputs.focused = Some(CloudSyncInputFocus::TeamName);
        ui.clear_settings_input_focus();
        assert_eq!(
            coordinator.inner.read().inputs.focused,
            Some(CloudSyncInputFocus::TeamName)
        );
    }
}
