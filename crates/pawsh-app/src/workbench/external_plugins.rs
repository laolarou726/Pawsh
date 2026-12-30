//! Workbench orchestration for External Plugins (`P6.1`): Plugin Browser async network/archive
//! operations (strictly off UI thread), Install & Permission Approval Modal lifecycle, live
//! per-plugin permission toggling, declarative UI right drawer actions, and `TerminalBridge` sync.

use super::PawshWorkbench;
use super::a11y::{
    self, A11Y_NODE_PLUGIN_PERM_DIALOG, FOCUS_SCOPE_PLUGIN_PERMISSION, PluginPermissionA11yLabels,
};
#[cfg(feature = "external-plugins")]
use super::external_plugins_input::{
    check_catalog_compat, map_risk, map_runtime_kind, map_signature_status,
};
#[cfg(feature = "external-plugins")]
use super::external_ui::ActiveExternalDrawerState;
use super::external_ui::ExternalPanelAction;
use crate::core_settings::plugin_browser::{
    CatalogSignatureUi, PendingPluginPermissionModal, PluginBrowserAction,
};
use crate::i18n::ExternalPluginKey;
use gpui_kit::{Context, Window};

#[cfg(feature = "external-plugins")]
use crate::core_settings::plugin_browser::{
    CatalogPluginUi, ExternalBrowserSubTab, ExternalCapabilityUiItem, InstalledExternalPluginUi,
};
#[cfg(feature = "external-plugins")]
use crate::workbench::external_ui::{
    ExternalSessionBridgeMeta, ExternalTerminalSessionSnapshot, WorkbenchExternalTerminalBridge,
    map_declarative_panel,
};
#[cfg(feature = "external-plugins")]
use gpui_kit::BorrowAppContext;
#[cfg(feature = "external-plugins")]
use pawsh_components::Tone;
#[cfg(feature = "external-plugins")]
use pawsh_core::{Locale, PluginId, SessionNotice};
#[cfg(feature = "external-plugins")]
use pawsh_plugin_api::{CommandId, PluginState};
#[cfg(feature = "external-plugins")]
use pawsh_plugin_runtime::{
    ExternalCapabilities, ExternalCapabilityKind, ExternalPluginHost, PluginPermissionGrant,
    PluginSignatureSpec, commit_staged_plugin, fetch_plugin_index, stage_plugin_from_local_path,
    stage_plugin_from_url, uninstall_external_plugin,
};
#[cfg(feature = "external-plugins")]
use std::path::PathBuf;
#[cfg(feature = "external-plugins")]
use std::sync::Arc;

impl PawshWorkbench {
    /// Attaches Pawsh's env-isolation-safe [`WorkbenchExternalTerminalBridge`] to
    /// [`ExternalPluginHost`] and seeds initial installed plugin snapshots.
    pub(crate) fn init_external_plugins_bridge(&mut self) {
        #[cfg(feature = "external-plugins")]
        {
            self.sync_external_terminal_bridge_snapshot();
            if let Some(ext_host) = self
                .services
                .plugin_host
                .services()
                .get::<ExternalPluginHost>()
            {
                let bridge: Arc<dyn pawsh_plugin_runtime::TerminalBridge> =
                    Arc::new(WorkbenchExternalTerminalBridge {
                        workers: Arc::clone(&self.sessions.workers_map),
                        snapshot: Arc::clone(&self.sessions.external_terminal_snapshot),
                    });
                ext_host.attach_terminal_bridge(&bridge);
            }
            self.sync_external_plugins_ui();
        }
        #[cfg(not(feature = "external-plugins"))]
        {
            let _ = self;
        }
    }

    /// Synchronizes active session & resolved env-isolation metadata into the lock-safe terminal
    /// bridge snapshot (resolving `pawsh.env_isolation` rules even when `target.env_tag` is `None`).
    pub(crate) fn sync_external_terminal_bridge_snapshot(&self) {
        #[cfg(feature = "external-plugins")]
        {
            let active_sid = self.state.active_pane_and_session().map(|(_, sid)| sid);
            let mut sessions = std::collections::HashMap::with_capacity(self.state.sessions.len());
            for (sid, meta) in &self.state.sessions {
                let env_style = self.resolve_env_style_for_session(*sid, &meta.target);
                let effective_env_tag = env_style
                    .as_ref()
                    .map(|s| s.id.clone())
                    .or_else(|| meta.target.env_tag.clone());
                let protected_env_guard = env_style
                    .as_ref()
                    .is_some_and(|s| s.require_broadcast_confirm);
                sessions.insert(
                    *sid,
                    ExternalSessionBridgeMeta {
                        title: meta.title.clone(),
                        transport_id: meta.target.transport_id.clone(),
                        cwd: meta.cwd.clone(),
                        env_tag: effective_env_tag,
                        protected_env_guard,
                    },
                );
            }
            *self.sessions.external_terminal_snapshot.write() = ExternalTerminalSessionSnapshot {
                active_session_id: active_sid,
                sessions,
            };
        }
        #[cfg(not(feature = "external-plugins"))]
        {
            let _ = self;
        }
    }

    /// Clears external declarative drawer input focus and dispatches `session_focused` off the UI
    /// thread to subscribed external plugins when the user focuses a terminal tab or pane.
    pub(crate) fn on_terminal_focus_changed_for_external(&mut self, cx: &mut Context<Self>) {
        if let Some(drawer) = self.overlays.external_drawer.as_mut() {
            drawer.clear_input_focus();
        }
        #[cfg(feature = "external-plugins")]
        {
            self.sync_external_terminal_bridge_snapshot();
            if let Some((_, sid)) = self.state.active_pane_and_session()
                && let Some(meta) = self.state.sessions.get(&sid)
                && let Some(ext_host) = self
                    .services
                    .plugin_host
                    .services()
                    .get::<ExternalPluginHost>()
                && ext_host.active_plugin_count() > 0
            {
                let ext_host_arc = Arc::clone(&ext_host);
                let title = meta.title.clone();
                let cwd = meta.cwd.clone();
                let rt_handle = self.sessions.manager.runtime().handle().clone();
                cx.spawn(async move |this, cx| {
                    let _ = rt_handle
                        .spawn_blocking(move || {
                            let _ =
                                ext_host_arc.dispatch_session_focused(sid, &title, cwd.as_deref());
                        })
                        .await;
                    let _ = this.update(cx, |wb, cx| {
                        wb.sync_external_plugins_ui();
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        #[cfg(not(feature = "external-plugins"))]
        {
            let _ = cx;
        }
    }

    /// Refreshes the Plugin Browser's installed external plugins list and any open declarative drawer.
    pub(crate) fn sync_external_plugins_ui(&mut self) {
        #[cfg(feature = "external-plugins")]
        {
            let Some(ext_host) = self
                .services
                .plugin_host
                .services()
                .get::<ExternalPluginHost>()
            else {
                self.state.plugins_ui.browser.installed.clear();
                return;
            };
            let panels = ext_host.declarative_panels();
            let installed: Vec<InstalledExternalPluginUi> = ext_host
                .descriptors()
                .into_iter()
                .map(|desc| {
                    let panel_id = panels
                        .iter()
                        .find(|p| p.owner == desc.id)
                        .map(|p| p.id.clone());
                    let mut capabilities = Vec::new();
                    for kind in ExternalCapabilityKind::ALL {
                        let flag = kind.bit();
                        if desc.requested_capabilities.contains(flag)
                            || desc.granted_capabilities.contains(flag)
                        {
                            capabilities.push(ExternalCapabilityUiItem {
                                bit: flag.bits(),
                                canonical_key: kind.canonical_name().to_string(),
                                risk: map_risk(kind.risk()),
                                granted: desc.granted_capabilities.contains(flag),
                            });
                        }
                    }
                    InstalledExternalPluginUi {
                        id: desc.id.to_string(),
                        name: desc.name,
                        version: desc.version,
                        author: desc.author,
                        description: desc.description,
                        runtime: map_runtime_kind(desc.runtime),
                        api_version: desc.api_version,
                        min_pawsh_version: desc.min_pawsh_version,
                        active: desc.state == PluginState::Active,
                        fault_reason: desc.fault_reason,
                        signature: map_signature_status(&desc.signature_status),
                        capabilities,
                        allowed_domains: desc.allowed_domains,
                        allowed_paths: desc
                            .allowed_paths
                            .into_iter()
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect(),
                        panel_id,
                    }
                })
                .collect();

            for entry in &mut self.state.plugins_ui.browser.catalog {
                entry.installed_version = installed
                    .iter()
                    .find(|p| p.id == entry.id)
                    .map(|p| p.version.clone());
            }
            self.state.plugins_ui.browser.installed = installed;

            if let Some(active) = self.overlays.external_drawer.as_mut() {
                if let Some(updated) = panels
                    .iter()
                    .find(|p| p.owner.as_str() == active.plugin_id && p.id == active.panel_id)
                {
                    active.update_panel(map_declarative_panel(updated));
                } else {
                    self.overlays.external_drawer = None;
                }
            }
        }
        #[cfg(not(feature = "external-plugins"))]
        {
            let _ = self;
        }
    }

    /// Opens the Z5 Install & Permission Approval modal and pushes its a11y focus trap.
    pub fn open_plugin_permission_modal(
        &mut self,
        pending: PendingPluginPermissionModal,
        cx: &mut Context<Self>,
    ) {
        let can_approve = pending.can_approve();
        let is_update = pending.is_update;
        self.state.plugins_ui.browser.pending_approval = Some(pending);

        let i18n = self.i18n_snapshot();
        let title = if is_update {
            i18n.msg(ExternalPluginKey::ExtPermModalTitleUpdate)
        } else {
            i18n.msg(ExternalPluginKey::ExtPermModalTitleInstall)
        };
        let approve_label = if is_update {
            i18n.msg(ExternalPluginKey::ExtPermModalApproveUpdate)
        } else {
            i18n.msg(ExternalPluginKey::ExtPermModalApproveInstall)
        };
        let list_label = i18n.msg(ExternalPluginKey::ExtPermModalRequestedCaps);
        let cancel_label = i18n.msg(ExternalPluginKey::ExtPermModalCancel);
        a11y::push_plugin_permission_modal_scope(
            &mut self.overlays.a11y,
            &PluginPermissionA11yLabels {
                title: &title,
                permissions_list_label: &list_label,
                cancel_label: &cancel_label,
                approve_label: &approve_label,
            },
            can_approve,
        );
        self.overlays
            .plugin_permission_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays
            .plugin_permission_motion
            .set_open_at(true, std::time::Instant::now());
        cx.notify();
    }

    /// Closes the Z5 Install & Permission Approval modal and restores prior a11y focus.
    pub(crate) fn close_plugin_permission_modal(
        &mut self,
        cleanup_staging: bool,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "external-plugins")]
        let discarded_staged_dir = if cleanup_staging {
            self.overlays.pending_staged_plugin.take().map(|staged| {
                let dir = staged.staged_dir.clone();
                cx.background_executor()
                    .spawn(async move {
                        staged.discard();
                    })
                    .detach();
                dir
            })
        } else {
            None
        };
        #[cfg(not(feature = "external-plugins"))]
        let discarded_staged_dir: Option<std::path::PathBuf> = None;

        if let Some(pending) = self.state.plugins_ui.browser.pending_approval.take()
            && cleanup_staging
            && !pending.staging_dir.as_os_str().is_empty()
            && discarded_staged_dir.as_deref() != Some(pending.staging_dir.as_path())
        {
            let dir = pending.staging_dir;
            cx.background_executor()
                .spawn(async move {
                    let _ = std::fs::remove_dir_all(&dir);
                })
                .detach();
        }
        a11y::pop_modal_scope_with_nodes(
            &mut self.overlays.a11y,
            FOCUS_SCOPE_PLUGIN_PERMISSION,
            A11Y_NODE_PLUGIN_PERM_DIALOG,
        );
        self.overlays
            .plugin_permission_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays
            .plugin_permission_motion
            .set_open_at(false, std::time::Instant::now());
        cx.notify();
    }

    /// Handles actions emitted by the External Plugin Browser & Permission Approval Modal.
    pub(crate) fn handle_plugin_browser_action(
        &mut self,
        action: PluginBrowserAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            PluginBrowserAction::SetMode(mode) => {
                self.state.plugins_ui.browser.mode = mode;
                self.state.plugins_ui.clear_input_focus();
                self.sync_external_plugins_ui();
            }
            PluginBrowserAction::SetSubTab(sub_tab) => {
                self.state.plugins_ui.browser.sub_tab = sub_tab;
                self.state.plugins_ui.browser.clear_input_focus();
                self.sync_external_plugins_ui();
            }
            PluginBrowserAction::FocusIndexUrl => {
                self.state.settings_search_ui.clear_input_focus();
                self.state.plugins_ui.search_focused = false;
                self.state.plugins_ui.browser.install_source_focused = false;
                self.state.plugins_ui.browser.index_url_focused = true;
            }
            PluginBrowserAction::SetIndexUrlSelection { anchor, cursor } => {
                self.state.plugins_ui.browser.index_url_focused = true;
                self.state.plugins_ui.browser.install_source_focused = false;
                self.state
                    .plugins_ui
                    .browser
                    .index_url_input
                    .set_selection(anchor, cursor);
            }
            PluginBrowserAction::ClearIndexUrl => {
                self.state.plugins_ui.browser.index_url_input.clear();
                self.state.plugins_ui.browser.index_url_focused = true;
            }
            PluginBrowserAction::FocusInstallSource => {
                self.state.settings_search_ui.clear_input_focus();
                self.state.plugins_ui.search_focused = false;
                self.state.plugins_ui.browser.index_url_focused = false;
                self.state.plugins_ui.browser.install_source_focused = true;
            }
            PluginBrowserAction::SetInstallSourceSelection { anchor, cursor } => {
                self.state.plugins_ui.browser.install_source_focused = true;
                self.state.plugins_ui.browser.index_url_focused = false;
                self.state
                    .plugins_ui
                    .browser
                    .install_source_input
                    .set_selection(anchor, cursor);
            }
            PluginBrowserAction::ClearInstallSource => {
                self.state.plugins_ui.browser.install_source_input.clear();
                self.state.plugins_ui.browser.install_source_focused = true;
            }
            PluginBrowserAction::SetInstallSource(path) => {
                self.state.settings_search_ui.clear_input_focus();
                self.state.plugins_ui.search_focused = false;
                self.state.plugins_ui.browser.index_url_focused = false;
                self.state.plugins_ui.browser.install_source_focused = true;
                self.state
                    .plugins_ui
                    .browser
                    .install_source_input
                    .set_text(path);
            }
            PluginBrowserAction::RefreshIndex => {
                self.start_refresh_plugin_index_async(cx);
                return;
            }
            PluginBrowserAction::StageFromInput => {
                let raw = self
                    .state
                    .plugins_ui
                    .browser
                    .install_source_input
                    .text()
                    .trim()
                    .to_string();
                if !raw.is_empty() {
                    self.start_stage_plugin_async(raw, None, None, None, cx);
                }
                return;
            }
            PluginBrowserAction::StageFromCatalog(plugin_id) => {
                let entry = self
                    .state
                    .plugins_ui
                    .browser
                    .catalog
                    .iter()
                    .find(|e| e.id == plugin_id)
                    .cloned();
                if let Some(entry) = entry {
                    self.start_stage_plugin_async(
                        entry.download_url,
                        (!entry.sha256.is_empty()).then_some(entry.sha256),
                        entry.index_signature,
                        Some(entry.id),
                        cx,
                    );
                }
                return;
            }
            PluginBrowserAction::ToggleInstalledCapability {
                plugin_id,
                cap_bit,
                granted,
            } => {
                self.toggle_installed_external_capability(&plugin_id, cap_bit, granted, cx);
                return;
            }
            PluginBrowserAction::UninstallPlugin(plugin_id) => {
                self.start_uninstall_external_plugin_async(&plugin_id, cx);
                return;
            }
            PluginBrowserAction::OpenDeclarativePanel {
                plugin_id,
                panel_id,
            } => {
                self.open_external_declarative_panel(&plugin_id, &panel_id, window, cx);
                return;
            }
            PluginBrowserAction::ToggleModalCapability(cap_bit) => {
                if let Some(pending) = self.state.plugins_ui.browser.pending_approval.as_mut()
                    && let Some(cap) = pending.capabilities.iter_mut().find(|c| c.bit == cap_bit)
                {
                    cap.granted = !cap.granted;
                }
            }
            PluginBrowserAction::CancelApproval => {
                self.close_plugin_permission_modal(true, cx);
                return;
            }
            PluginBrowserAction::ConfirmApproval => {
                self.confirm_pending_plugin_install_async(cx);
                return;
            }
        }
        cx.notify();
    }

    fn start_refresh_plugin_index_async(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "external-plugins")]
        {
            if self.state.plugins_ui.browser.busy_fetching_index {
                return;
            }
            let url = self
                .state
                .plugins_ui
                .browser
                .index_url_input
                .text()
                .trim()
                .to_string();
            if url.is_empty() {
                return;
            }
            self.state.plugins_ui.browser.busy_fetching_index = true;
            self.state.plugins_ui.browser.status_banner = None;
            cx.notify();

            let rt_handle = self.sessions.manager.runtime().handle().clone();
            cx.spawn(async move |this, cx| {
                let res = rt_handle
                    .spawn(async move { fetch_plugin_index(&url, false).await })
                    .await;
                let _ = this.update(cx, |wb, cx| {
                    wb.state.plugins_ui.browser.busy_fetching_index = false;
                    match res {
                        Ok(Ok(doc)) => {
                            let i18n = wb.i18n_snapshot();
                            let is_zh = i18n.locale() == Locale::ZhCn;
                            let current_ver = pawsh_plugin_runtime::CURRENT_PAWSH_VERSION;
                            let installed = &wb.state.plugins_ui.browser.installed;
                            wb.state.plugins_ui.browser.catalog = doc
                                .plugins
                                .into_iter()
                                .map(|entry| {
                                    let (compatible, incompatibility_reason) = check_catalog_compat(
                                        entry.api_version,
                                        entry.min_pawsh_version.as_deref(),
                                        current_ver,
                                        &i18n,
                                    );
                                    let installed_version = installed
                                        .iter()
                                        .find(|p| p.id == entry.id)
                                        .map(|p| p.version.clone());
                                    let description = if is_zh {
                                        entry
                                            .description_zh_cn
                                            .filter(|s| !s.trim().is_empty())
                                            .unwrap_or(entry.description)
                                    } else {
                                        entry.description
                                    };
                                    let index_signature =
                                        entry.signature.map(|sig| CatalogSignatureUi {
                                            key_id: sig.key_id,
                                            public_key_hex: sig.public_key_hex,
                                            signature: sig.signature,
                                        });
                                    CatalogPluginUi {
                                        id: entry.id,
                                        name: entry.name,
                                        version: entry.version,
                                        author: entry.author,
                                        description,
                                        runtime: map_runtime_kind(entry.runtime),
                                        api_version: entry.api_version,
                                        min_pawsh_version: entry.min_pawsh_version,
                                        download_url: entry.download_url,
                                        sha256: entry.sha256.unwrap_or_default(),
                                        has_signature: index_signature.is_some(),
                                        index_signature,
                                        requested_caps: entry.capabilities,
                                        allowed_domains: entry.allowed_domains,
                                        allowed_paths: entry.allowed_paths,
                                        installed_version,
                                        compatible,
                                        incompatibility_reason,
                                    }
                                })
                                .collect();
                            wb.state.plugins_ui.browser.status_banner = None;
                        }
                        Ok(Err(err)) => {
                            wb.state.plugins_ui.browser.status_banner =
                                Some((Tone::Danger, err.to_string()));
                        }
                        Err(err) => {
                            wb.state.plugins_ui.browser.status_banner =
                                Some((Tone::Danger, err.to_string()));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(feature = "external-plugins"))]
        {
            let _ = (self, cx);
        }
    }

    fn start_stage_plugin_async(
        &mut self,
        source: String,
        expected_sha256: Option<String>,
        expected_signature: Option<CatalogSignatureUi>,
        expected_plugin_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "external-plugins")]
        {
            if self.state.plugins_ui.browser.busy_staging {
                return;
            }
            let Some(ext_host) = self
                .services
                .plugin_host
                .services()
                .get::<ExternalPluginHost>()
            else {
                return;
            };
            let plugins_root = ext_host.root_dir().to_path_buf();
            let keyring = ext_host.trusted_keyring();
            let expected_sig_spec = expected_signature.map(|sig| PluginSignatureSpec {
                key_id: sig.key_id,
                public_key_hex: sig.public_key_hex,
                signature: sig.signature,
            });
            let i18n_for_err = self.i18n_snapshot();

            self.state.plugins_ui.browser.busy_staging = true;
            self.state.plugins_ui.browser.status_banner = None;
            cx.notify();

            let rt_handle = self.sessions.manager.runtime().handle().clone();
            cx.spawn(async move |this, cx| {
                let res = rt_handle
                    .spawn(async move {
                        let is_url =
                            source.starts_with("https://") || source.starts_with("http://");
                        let staged = if is_url {
                            stage_plugin_from_url(
                                &source,
                                expected_sha256.as_deref(),
                                expected_sig_spec.as_ref(),
                                &plugins_root,
                                &keyring,
                                false,
                            )
                            .await?
                        } else {
                            let path = PathBuf::from(&source);
                            let root_clone = plugins_root.clone();
                            let kr_clone = keyring.clone();
                            tokio::task::spawn_blocking(move || {
                                stage_plugin_from_local_path(&path, &root_clone, &kr_clone)
                            })
                            .await
                            .map_err(|err| {
                                pawsh_plugin_runtime::RuntimeError::ArchiveInvalid(err.to_string())
                            })??
                        };
                        if let Some(ref expected_id) = expected_plugin_id
                            && staged.manifest.id.as_str() != expected_id
                        {
                            let found_id = staged.manifest.id.to_string();
                            staged.discard();
                            return Err(pawsh_plugin_runtime::RuntimeError::ArchiveInvalid(
                                i18n_for_err.fmt(
                                    ExternalPluginKey::ext_plugins_err_manifest_id_mismatch(
                                        &found_id,
                                        expected_id,
                                    ),
                                ),
                            ));
                        }
                        Ok::<_, pawsh_plugin_runtime::RuntimeError>((staged, source))
                    })
                    .await;

                let _ = this.update(cx, |wb, cx| {
                    wb.state.plugins_ui.browser.busy_staging = false;
                    match res {
                        Ok(Ok((staged, source_label))) => {
                            let i18n = wb.i18n_snapshot();
                            let m = &staged.manifest;
                            let current_ver = pawsh_plugin_runtime::CURRENT_PAWSH_VERSION;
                            let (compatible, incompatibility_reason) = check_catalog_compat(
                                m.api_version,
                                m.min_pawsh_version.as_deref(),
                                current_ver,
                                &i18n,
                            );
                            let requested = m.external_capabilities;
                            let mut capabilities = Vec::new();
                            for kind in ExternalCapabilityKind::ALL {
                                let flag = kind.bit();
                                if requested.contains(flag) {
                                    capabilities.push(ExternalCapabilityUiItem {
                                        bit: flag.bits(),
                                        canonical_key: kind.canonical_name().to_string(),
                                        risk: map_risk(kind.risk()),
                                        granted: true,
                                    });
                                }
                            }
                            let pending = PendingPluginPermissionModal {
                                plugin_id: m.id.to_string(),
                                name: m.name.clone(),
                                version: m.version.clone(),
                                author: m.author.clone(),
                                description: m.description.clone(),
                                runtime: map_runtime_kind(m.runtime),
                                api_version: m.api_version,
                                min_pawsh_version: m.min_pawsh_version.clone(),
                                source_label,
                                sha256: staged.package_sha256.clone(),
                                is_update: staged.is_update,
                                compatible,
                                incompatibility_reason,
                                signature: map_signature_status(&staged.signature_status),
                                capabilities,
                                allowed_domains: m.allowed_domains.clone(),
                                allowed_paths: m
                                    .allowed_paths
                                    .iter()
                                    .map(|p| p.to_string_lossy().into_owned())
                                    .collect(),
                                staging_dir: staged.staged_dir.clone(),
                            };
                            wb.overlays.pending_staged_plugin = Some(staged);
                            wb.open_plugin_permission_modal(pending, cx);
                        }
                        Ok(Err(err)) => {
                            wb.state.plugins_ui.browser.status_banner =
                                Some((Tone::Danger, err.to_string()));
                            cx.notify();
                        }
                        Err(err) => {
                            wb.state.plugins_ui.browser.status_banner =
                                Some((Tone::Danger, err.to_string()));
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }
        #[cfg(not(feature = "external-plugins"))]
        {
            let _ = (
                self,
                source,
                expected_sha256,
                expected_signature,
                expected_plugin_id,
                cx,
            );
        }
    }

    fn confirm_pending_plugin_install_async(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "external-plugins")]
        {
            let Some(pending) = self.state.plugins_ui.browser.pending_approval.clone() else {
                return;
            };
            if !pending.can_approve() {
                return;
            }
            let Some(staged) = self.overlays.pending_staged_plugin.take() else {
                self.close_plugin_permission_modal(true, cx);
                return;
            };
            let Some(ext_host) = self
                .services
                .plugin_host
                .services()
                .get::<ExternalPluginHost>()
            else {
                staged.discard();
                self.close_plugin_permission_modal(false, cx);
                return;
            };

            let approved_caps =
                ExternalCapabilities::from_bits_truncate(pending.approved_cap_bits());
            let grant = PluginPermissionGrant {
                plugin_id: staged.manifest.id.to_string(),
                approved: true,
                granted_capabilities: approved_caps,
                approved_domains: pending.allowed_domains.clone(),
                approved_paths: pending.allowed_paths.iter().map(PathBuf::from).collect(),
                signature_status: staged.signature_status.clone(),
            };
            let plugin_id = pending.plugin_id;
            let plugins_root = ext_host.root_dir().to_path_buf();
            let config_dir = ext_host.config_dir().to_path_buf();
            let ext_host_arc = Arc::clone(&ext_host);

            self.close_plugin_permission_modal(false, cx);
            self.state.plugins_ui.browser.busy_staging = true;
            cx.notify();

            let rt_handle = self.sessions.manager.runtime().handle().clone();
            cx.spawn(async move |this, cx| {
                let res = rt_handle
                    .spawn_blocking(move || {
                        let installed_dir = commit_staged_plugin(
                            &staged,
                            &plugins_root,
                            &config_dir,
                            grant.clone(),
                        )?;
                        ext_host_arc.approve_and_load_plugin(&installed_dir, grant)?;
                        Ok::<String, pawsh_plugin_runtime::RuntimeError>(plugin_id)
                    })
                    .await;

                let _ = this.update(cx, |wb, cx| {
                    wb.state.plugins_ui.browser.busy_staging = false;
                    match res {
                        Ok(Ok(installed_id)) => {
                            let i18n = wb.i18n_snapshot();
                            wb.state.plugins_ui.browser.install_source_input.clear();
                            wb.state.plugins_ui.browser.sub_tab = ExternalBrowserSubTab::Installed;
                            wb.state.plugins_ui.browser.status_banner = Some((
                                Tone::Success,
                                i18n.fmt(ExternalPluginKey::ext_plugins_status_installed(
                                    &installed_id,
                                )),
                            ));
                            wb.sync_external_commands_now(cx);
                            wb.bump_external_plugins_shared_rev(cx);
                            wb.sync_external_plugins_ui();
                            wb.refresh_highlighter(cx);
                        }
                        Ok(Err(err)) => {
                            wb.state.plugins_ui.browser.status_banner =
                                Some((Tone::Danger, err.to_string()));
                        }
                        Err(err) => {
                            wb.state.plugins_ui.browser.status_banner =
                                Some((Tone::Danger, err.to_string()));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(feature = "external-plugins"))]
        {
            self.close_plugin_permission_modal(true, cx);
        }
    }

    fn toggle_installed_external_capability(
        &mut self,
        plugin_id: &str,
        cap_bit: u32,
        granted: bool,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "external-plugins")]
        {
            let Some(ext_host) = self
                .services
                .plugin_host
                .services()
                .get::<ExternalPluginHost>()
            else {
                return;
            };
            let ext_host_arc = Arc::clone(&ext_host);
            let cap = ExternalCapabilities::from_bits_truncate(cap_bit);
            let pid = PluginId::new(plugin_id.to_string());
            let rt_handle = self.sessions.manager.runtime().handle().clone();
            cx.spawn(async move |this, cx| {
                let res = rt_handle
                    .spawn_blocking(move || ext_host_arc.set_plugin_capability(&pid, cap, granted))
                    .await;
                let _ = this.update(cx, |wb, cx| {
                    match res {
                        Ok(Ok(())) => {
                            wb.sync_external_commands_now(cx);
                            wb.bump_external_plugins_shared_rev(cx);
                            wb.sync_external_plugins_ui();
                            wb.refresh_highlighter(cx);
                        }
                        Ok(Err(err)) => {
                            wb.surface_external_plugin_error(err.to_string(), cx);
                            return;
                        }
                        Err(err) => {
                            wb.surface_external_plugin_error(err.to_string(), cx);
                            return;
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(feature = "external-plugins"))]
        {
            let _ = (self, plugin_id, cap_bit, granted, cx);
        }
    }

    fn start_uninstall_external_plugin_async(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        #[cfg(feature = "external-plugins")]
        {
            let Some(ext_host) = self
                .services
                .plugin_host
                .services()
                .get::<ExternalPluginHost>()
            else {
                return;
            };
            let pid = PluginId::new(plugin_id.to_string());
            let Some(plugin_dir) = ext_host
                .descriptors()
                .into_iter()
                .find(|d| d.id == pid)
                .map(|d| d.dir)
            else {
                return;
            };
            let plugins_root = ext_host.root_dir().to_path_buf();
            let config_dir = ext_host.config_dir().to_path_buf();
            let ext_host_arc = Arc::clone(&ext_host);
            let rt_handle = self.sessions.manager.runtime().handle().clone();
            cx.spawn(async move |this, cx| {
                let res = rt_handle
                    .spawn_blocking(move || {
                        let _ = ext_host_arc.unload_plugin(&pid);
                        uninstall_external_plugin(&pid, &plugin_dir, &plugins_root, &config_dir)?;
                        Ok::<String, pawsh_plugin_runtime::RuntimeError>(pid.to_string())
                    })
                    .await;
                let _ = this.update(cx, |wb, cx| {
                    match res {
                        Ok(Ok(uninstalled_id)) => {
                            let i18n = wb.i18n_snapshot();
                            if wb
                                .overlays
                                .external_drawer
                                .as_ref()
                                .is_some_and(|d| d.plugin_id == uninstalled_id)
                            {
                                wb.overlays.external_drawer = None;
                            }
                            wb.state.plugins_ui.browser.status_banner = Some((
                                Tone::Success,
                                i18n.fmt(ExternalPluginKey::ext_plugins_status_uninstalled(
                                    &uninstalled_id,
                                )),
                            ));
                            wb.sync_external_commands_now(cx);
                            wb.bump_external_plugins_shared_rev(cx);
                            wb.sync_external_plugins_ui();
                            wb.refresh_highlighter(cx);
                        }
                        Ok(Err(err)) => {
                            wb.state.plugins_ui.browser.status_banner =
                                Some((Tone::Danger, err.to_string()));
                        }
                        Err(err) => {
                            wb.state.plugins_ui.browser.status_banner =
                                Some((Tone::Danger, err.to_string()));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        #[cfg(not(feature = "external-plugins"))]
        {
            let _ = (self, plugin_id, cx);
        }
    }

    fn open_external_declarative_panel(
        &mut self,
        plugin_id: &str,
        panel_id: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "external-plugins")]
        {
            self.sync_external_terminal_bridge_snapshot();
            let Some(ext_host) = self
                .services
                .plugin_host
                .services()
                .get::<ExternalPluginHost>()
            else {
                return;
            };
            let ext_host_arc = Arc::clone(&ext_host);
            let pid = PluginId::new(plugin_id.to_string());
            let panel_id_owned = panel_id.to_string();
            let rt_handle = self.sessions.manager.runtime().handle().clone();
            cx.spawn(async move |this, cx| {
                let res = rt_handle
                    .spawn_blocking(move || {
                        let refresh_err = ext_host_arc
                            .refresh_declarative_panel(&pid, &panel_id_owned)
                            .err()
                            .map(|e| e.to_string());
                        let panel = ext_host_arc
                            .declarative_panels()
                            .into_iter()
                            .find(|p| p.owner == pid && p.id == panel_id_owned);
                        (panel_id_owned, refresh_err, panel)
                    })
                    .await;
                let _ = this.update(cx, |wb, cx| match res {
                    Ok((panel_name, refresh_err, panel_opt)) => {
                        if let Some(err) = refresh_err {
                            let i18n = wb.i18n_snapshot();
                            wb.surface_external_plugin_error(
                                i18n.fmt(ExternalPluginKey::ext_plugins_err_panel_refresh_failed(
                                    &panel_name,
                                    &err,
                                )),
                                cx,
                            );
                        }
                        if let Some(panel) = panel_opt {
                            let mapped = map_declarative_panel(&panel);
                            if let Some(active) = wb.overlays.external_drawer.as_mut()
                                && active.plugin_id == mapped.plugin_id
                                && active.panel_id == mapped.id
                            {
                                active.update_panel(mapped);
                            } else {
                                wb.overlays.external_drawer =
                                    Some(ActiveExternalDrawerState::open(mapped));
                            }
                            wb.set_settings_open(false, cx);
                            cx.notify();
                        }
                    }
                    Err(err) => {
                        wb.surface_external_plugin_error(err.to_string(), cx);
                    }
                });
            })
            .detach();
        }
        #[cfg(not(feature = "external-plugins"))]
        {
            let _ = (self, plugin_id, panel_id, cx);
        }
    }

    /// Handles user interactions inside the native GPUI external declarative panel drawer.
    pub(crate) fn handle_external_panel_action(
        &mut self,
        action: ExternalPanelAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ExternalPanelAction::Close => {
                self.overlays.external_drawer = None;
            }
            ExternalPanelAction::FocusField(field_key) => {
                if let Some(drawer) = self.overlays.external_drawer.as_mut() {
                    drawer.clear_input_focus();
                    drawer.focused_field = Some(field_key);
                }
            }
            ExternalPanelAction::SetFieldSelection {
                field_key,
                anchor,
                cursor,
            } => {
                if let Some(drawer) = self.overlays.external_drawer.as_mut() {
                    drawer.focused_field = Some(field_key.clone());
                    if let Some(ed) = drawer.text_fields.get_mut(&field_key) {
                        ed.set_selection(anchor, cursor);
                    }
                }
            }
            ExternalPanelAction::ClearField(field_key) => {
                if let Some(drawer) = self.overlays.external_drawer.as_mut()
                    && let Some(ed) = drawer.text_fields.get_mut(&field_key)
                {
                    ed.clear();
                }
            }
            ExternalPanelAction::ToggleCheckbox(field_key) => {
                if let Some(drawer) = self.overlays.external_drawer.as_mut() {
                    let entry = drawer.checkbox_fields.entry(field_key).or_insert(false);
                    *entry = !*entry;
                }
            }
            ExternalPanelAction::SelectFieldOption { field_key, value } => {
                if let Some(drawer) = self.overlays.external_drawer.as_mut() {
                    drawer
                        .text_fields
                        .insert(field_key, pawsh_components::TextEditState::new(value));
                }
            }
            ExternalPanelAction::InvokeCommand {
                plugin_id,
                command,
                payload,
            } => {
                if let Some(drawer) = self.overlays.external_drawer.as_mut() {
                    drawer.clear_input_focus();
                }
                self.invoke_external_plugin_command_and_refresh(&plugin_id, &command, &payload, cx);
                return;
            }
            ExternalPanelAction::SubmitForm {
                plugin_id,
                form_id,
                command,
            } => {
                let mut map = serde_json::Map::new();
                if let Some(drawer) = self.overlays.external_drawer.as_mut() {
                    drawer.clear_input_focus();
                    let prefix = format!("{form_id}::");
                    for (k, ed) in &drawer.text_fields {
                        if let Some(name) = k.strip_prefix(&prefix) {
                            map.insert(
                                name.to_string(),
                                serde_json::Value::String(ed.text().to_string()),
                            );
                        }
                    }
                    for (k, checked) in &drawer.checkbox_fields {
                        if let Some(name) = k.strip_prefix(&prefix) {
                            map.insert(name.to_string(), serde_json::Value::Bool(*checked));
                        }
                    }
                }
                let payload = serde_json::Value::Object(map).to_string();
                self.invoke_external_plugin_command_and_refresh(&plugin_id, &command, &payload, cx);
                return;
            }
        }
        cx.notify();
    }

    fn invoke_external_plugin_command_and_refresh(
        &mut self,
        plugin_id: &str,
        command: &str,
        payload: &str,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "external-plugins")]
        {
            self.sync_external_terminal_bridge_snapshot();
            let Some(ext_host) = self
                .services
                .plugin_host
                .services()
                .get::<ExternalPluginHost>()
            else {
                return;
            };
            let ext_host_arc = Arc::clone(&ext_host);
            let cmd_id = CommandId::new(command.to_string());
            let cmd_name = command.to_string();
            let payload_owned = payload.to_string();
            let drawer_target = self
                .overlays
                .external_drawer
                .as_ref()
                .map(|d| (PluginId::new(d.plugin_id.clone()), d.panel_id.clone()));
            let _ = plugin_id;
            let rt_handle = self.sessions.manager.runtime().handle().clone();
            cx.spawn(async move |this, cx| {
                let res = rt_handle
                    .spawn_blocking(move || {
                        let cmd_err = ext_host_arc
                            .invoke_command(&cmd_id, &payload_owned)
                            .err()
                            .map(|e| e.to_string());
                        let panel_err = drawer_target.and_then(|(pid, panel_id)| {
                            ext_host_arc
                                .refresh_declarative_panel(&pid, &panel_id)
                                .err()
                                .map(|e| (panel_id, e.to_string()))
                        });
                        (cmd_name, cmd_err, panel_err)
                    })
                    .await;
                let _ = this.update(cx, |wb, cx| match res {
                    Ok((cmd_str, cmd_err, panel_err)) => {
                        let i18n = wb.i18n_snapshot();
                        if let Some(err) = cmd_err {
                            wb.surface_external_plugin_error(
                                i18n.fmt(ExternalPluginKey::ext_plugins_err_command_failed(
                                    &cmd_str, &err,
                                )),
                                cx,
                            );
                        } else if let Some((panel_name, err)) = panel_err {
                            wb.surface_external_plugin_error(
                                i18n.fmt(ExternalPluginKey::ext_plugins_err_panel_refresh_failed(
                                    &panel_name,
                                    &err,
                                )),
                                cx,
                            );
                        }
                        wb.sync_external_plugins_ui();
                        wb.refresh_highlighter(cx);
                        cx.notify();
                    }
                    Err(err) => {
                        wb.surface_external_plugin_error(err.to_string(), cx);
                    }
                });
            })
            .detach();
        }
        #[cfg(not(feature = "external-plugins"))]
        {
            let _ = (self, plugin_id, command, payload, cx);
        }
    }

    /// Dispatches an external plugin Command Palette / status-bar command strictly off the GPUI UI
    /// thread, surfaces errors via bilingual notice, and opens/updates only the owning plugin's
    /// declarative panel while preserving open form state.
    #[cfg(feature = "external-plugins")]
    pub(crate) fn invoke_external_palette_command_async(
        &mut self,
        cmd_id: CommandId,
        cx: &mut Context<Self>,
    ) {
        self.sync_external_terminal_bridge_snapshot();
        let Some(ext_host) = self
            .services
            .plugin_host
            .services()
            .get::<ExternalPluginHost>()
        else {
            return;
        };
        let ext_host_arc = Arc::clone(&ext_host);
        let owner = ext_host.owner_of_command(&cmd_id);
        let rt_handle = self.sessions.manager.runtime().handle().clone();
        cx.spawn(async move |this, cx| {
            let res = rt_handle
                .spawn_blocking(move || {
                    let cmd_err = ext_host_arc
                        .invoke_command(&cmd_id, "{}")
                        .err()
                        .map(|e| e.to_string());
                    let owned_panel = owner.as_ref().and_then(|owner_pid| {
                        ext_host_arc
                            .declarative_panels()
                            .into_iter()
                            .find(|p| p.owner == *owner_pid)
                    });
                    (cmd_id.to_string(), cmd_err, owned_panel)
                })
                .await;
            let _ = this.update(cx, |wb, cx| match res {
                Ok((cmd_str, cmd_err, owned_panel)) => {
                    if let Some(err) = cmd_err {
                        let i18n = wb.i18n_snapshot();
                        wb.surface_external_plugin_error(
                            i18n.fmt(ExternalPluginKey::ext_plugins_err_command_failed(
                                &cmd_str, &err,
                            )),
                            cx,
                        );
                    } else if let Some(panel) = owned_panel {
                        let mapped = map_declarative_panel(&panel);
                        if let Some(active) = wb.overlays.external_drawer.as_mut()
                            && active.plugin_id == mapped.plugin_id
                            && active.panel_id == mapped.id
                        {
                            active.update_panel(mapped);
                        } else {
                            wb.overlays.external_drawer =
                                Some(ActiveExternalDrawerState::open(mapped));
                        }
                    }
                    wb.sync_external_plugins_ui();
                    wb.refresh_highlighter(cx);
                    cx.notify();
                }
                Err(err) => {
                    wb.surface_external_plugin_error(err.to_string(), cx);
                }
            });
        })
        .detach();
    }

    #[cfg(feature = "external-plugins")]
    fn surface_external_plugin_error(&mut self, msg: String, cx: &mut Context<Self>) {
        self.state.plugins_ui.browser.status_banner = Some((Tone::Danger, msg.clone()));
        if let Some((_, sid)) = self.state.active_pane_and_session() {
            self.show_session_notice(sid, SessionNotice::warning(msg, 6_000), cx);
        }
        cx.notify();
    }

    /// Synchronizes external plugin commands & keybindings directly in this active window.
    #[cfg(feature = "external-plugins")]
    pub(crate) fn sync_external_commands_now(&mut self, cx: &mut Context<Self>) {
        if let Some(ext_host) = self
            .services
            .plugin_host
            .services()
            .get::<ExternalPluginHost>()
        {
            ext_host.sync_into_command_registry(self.services.plugin_host.commands_mut());
            self.resync_keybindings(cx);
        }
    }

    /// Handles live enable/disable cleanup when `"pawsh.external_runtime"` is toggled in Settings.
    #[cfg(feature = "external-plugins")]
    pub(crate) fn on_external_runtime_toggled_live(
        &mut self,
        enabled: bool,
        prev_ext_host: Option<Arc<ExternalPluginHost>>,
        cx: &mut Context<Self>,
    ) {
        if enabled {
            self.init_external_plugins_bridge();
            self.sync_external_commands_now(cx);
        } else {
            self.overlays.external_drawer = None;
            if self.state.plugins_ui.browser.pending_approval.is_some() {
                self.close_plugin_permission_modal(true, cx);
            }
            if let Some(ext_host) = prev_ext_host {
                ext_host
                    .unregister_all_from_command_registry(self.services.plugin_host.commands_mut());
            }
            self.sync_external_plugins_ui();
        }
        self.bump_external_plugins_shared_rev(cx);
    }

    #[cfg(feature = "external-plugins")]
    fn bump_external_plugins_shared_rev(&mut self, cx: &mut Context<Self>) {
        if cx.has_global::<crate::workspace_hub::AppSharedContext>() {
            cx.update_global::<crate::workspace_hub::AppSharedContext, _>(|shared, _| {
                shared.bump_external_plugins_revision();
            });
            self.services.last_seen_external_plugins_rev = cx
                .global::<crate::workspace_hub::AppSharedContext>()
                .external_plugins_revision;
        }
    }

    /// Collects current external status items for bottom strip rendering (zero alloc when none).
    pub(crate) fn collect_external_status_items_for_render(
        &self,
    ) -> Vec<super::external_ui::ExternalStatusItemUi> {
        #[cfg(feature = "external-plugins")]
        {
            self.services
                .plugin_host
                .services()
                .get::<ExternalPluginHost>()
                .map_or_default(|h| super::external_ui::collect_external_status_items(&h))
        }
        #[cfg(not(feature = "external-plugins"))]
        {
            let _ = self;
            Vec::new()
        }
    }
}
