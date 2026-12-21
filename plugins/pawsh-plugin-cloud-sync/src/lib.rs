//! Zero-Knowledge Encrypted Settings Cloud Sync plugin (`pawsh.cloud_sync`) for Pawsh.
//!
//! Encrypts user-selected Pawsh settings (`[terminal]`, `[ui]`, appearance plugins + custom
//! `themes/*.toml`, and plugin configurations) client-side with **Argon2id + HKDF-SHA256 +
//! AES-256-GCM** before syncing to user-owned third-party storage (**GitHub Gist**, **WebDAV**,
//! **S3-Compatible**, or **Local / Cloud-Synced Folder**).

pub mod config;
pub mod crypto;
pub mod i18n;
pub mod payload;
pub mod providers;
pub mod settings;
pub mod state;

pub use config::{CloudSyncConfig, ProviderKind, ProviderSecrets, SyncScopes, WebDavAuthMode};
pub use crypto::{
    CryptoError, EncryptedEnvelope, EnvelopeMetadata, KdfParams, decrypt_envelope,
    encrypt_envelope, load_encrypted_credentials, save_encrypted_credentials,
};
pub use payload::{SyncPayload, export_payload, merge_payload_into_config, write_custom_themes};
pub use state::{CloudSyncCoordinator, CloudSyncInputFocus, CloudSyncMessage, SyncOp, SyncStatus};

use gpui::{AnyElement, App, AsyncWindowContext, Keystroke, Task, Window};
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult, SettingsTabDescriptor,
};
use pawsh_ui::{HostActionSink, TextEditOutcome, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

pub const PLUGIN_ID: &str = "pawsh.cloud_sync";
pub const TAB_CLOUD_SYNC: &str = "cloud_sync";

pub const CMD_PUSH: &str = "cloud_sync.push";
pub const CMD_PULL: &str = "cloud_sync.pull";
pub const CMD_OPEN_SETTINGS: &str = "cloud_sync.open_settings";

pub const ICON_CLOUD_SYNC_PATH: &str = "icons/pawsh-cloud-sync.svg";

const ICON_CLOUD_SYNC_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z"/><path d="M12 13v4"/><path d="m10 15 2-2 2 2"/></svg>"#;

const CAPABILITIES: PluginCapabilities = PluginCapabilities::SETTINGS_UI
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
            description: "Zero-knowledge client-side encrypted settings sync (Argon2id + AES-256-GCM) via GitHub Gist, WebDAV, S3, or sync folders.",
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
                    "Encrypt and upload Pawsh settings to the configured cloud sync provider",
                )
                .with_category("Tools")
                .with_icon(ICON_CLOUD_SYNC_PATH),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_PULL, PLUGIN_ID, "Cloud Sync: Pull Settings Now")
                .with_description(
                    "Download, decrypt, and live-apply Pawsh settings from the cloud sync provider",
                )
                .with_category("Tools")
                .with_icon(ICON_CLOUD_SYNC_PATH),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_OPEN_SETTINGS, PLUGIN_ID, "Open Cloud Sync Settings")
                .with_description(
                    "Configure zero-knowledge encrypted settings sync providers and passphrase",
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
        // Avoid stomping actively typed input buffers; only refresh when no input is focused.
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

    /// Drains queued background [`crate::state::PendingSyncAction`]s ONLY when `sink_slot` is
    /// attached, leaving them queued if no sink exists yet so `ApplySyncedConfig`/`SavePluginConfig`
    /// actions are never silently dropped.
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

        // Zero-polling event-driven wakeup from background Tokio crypto/HTTP tasks.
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
                        // Preserve pending actions until a sink attaches or a foreground
                        // `UiPlugin`/`PawshPlugin` handler drains them directly.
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
                if matches!(st.status, SyncStatus::Conflict { .. }) {
                    st.status = if st.is_unlocked() {
                        SyncStatus::Ready(String::new())
                    } else {
                        SyncStatus::Locked
                    };
                }
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    fn flush_focused_edit(&self, focus: CloudSyncInputFocus) -> Vec<HostAction> {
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
        if !Self::is_settings_tab_active(view) {
            return None;
        }
        self.coordinator.sync_services(view.services);
        self.ensure_wakeup_task(window, cx);

        let focused = self.coordinator.inner.read().inputs.focused?;

        if keystroke.key == "escape"
            && !keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.platform
        {
            self.coordinator.inner.write().inputs.focused = None;
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        if keystroke.key == "enter"
            && !keystroke.modifiers.control
            && !keystroke.modifiers.alt
            && !keystroke.modifiers.platform
            && focused == CloudSyncInputFocus::Passphrase
        {
            return Some(self.coordinator.unlock_vault());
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
        if !Self::is_settings_tab_active(view) {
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
        if !Self::is_settings_tab_active(view) {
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

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_CLOUD_SYNC.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: pawsh_core::t("cloud_sync.tab.label").into_owned(),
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

        let snap = {
            let st = self.coordinator.inner.read();
            settings::SettingsRenderSnapshot {
                config: st.config.clone(),
                inputs: st.inputs.clone(),
                status: st.status.clone(),
                unlocked: st.is_unlocked(),
                has_vault_on_disk: st.has_encrypted_vault_on_disk(),
                has_ram_secrets: !st.secrets.is_empty(),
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
        assert!(host.hook_mask().is_active(HookFlags::ON_CONFIG_SAVED));
        assert!(
            host.svg_assets()
                .iter()
                .any(|(path, _)| *path == ICON_CLOUD_SYNC_PATH)
        );

        host.deactivate_plugin(&id).unwrap();
        assert!(host.commands().get(&CommandId::new(CMD_PUSH)).is_none());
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

        // Before Preferences -> Cloud Sync renders, `sink_slot` is `None`:
        // `take_pending_for_sink` MUST return `None` without draining or discarding actions.
        assert!(CloudSyncUiPlugin::take_pending_for_sink(&coordinator, &ui.sink_slot).is_none());
        assert_eq!(coordinator.pending_actions.lock().len(), 2);

        // Consume the initial notify permit from `push_async_actions`, then verify `attach_sink`
        // issues a fresh wakeup notification so `wakeup_task` immediately drains the queue.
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

        // Still queued while `sink_slot` is `None`.
        assert!(CloudSyncUiPlugin::take_pending_for_sink(&coordinator, &ui.sink_slot).is_none());
        assert_eq!(coordinator.pending_actions.lock().len(), 1);

        // A foreground host event handler flushes queued actions directly without needing a sink.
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
}
