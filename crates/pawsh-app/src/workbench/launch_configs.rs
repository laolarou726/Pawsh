//! Named Launch Configs & Trusted Project Workspaces runtime orchestration (`P5.1`).
//!
//! Responsibilities:
//! - [`WorkbenchLaunchConfigService`]: thread-safe Core implementation of
//!   [`pawsh_plugin_api::LaunchConfigService`] registered in `ServiceRegistry` (zero Core→Plugin
//!   coupling).
//! - [`snapshot_current_layout_as_launch_config`]: captures all open tabs, nested binary split
//!   trees + ratios, live CWDs, local profiles, and non-secret SSH targets.
//! - [`PawshWorkbench`] execution engine: creates N tabs + nested split trees, applies CWDs,
//!   local profiles, `env`, SSH targets (routed cleanly via `QuickConnectProvider` with clear
//!   bilingual toast if `pawsh.ssh` is disabled), and routes `startup_commands` through
//!   `CommandExecutionInterceptor` (`pawsh.env_isolation` guard!) after verifying trust.
//! - Non-blocking `.pawsh/workspace.toml` discovery + SHA-256 trust verification & re-prompting.

use super::command_guard::CommandGuardModalRequest;
use super::input::should_delegate_key_down_to_input_handler_with_option_compose;
use super::launch_configs_modal::{
    ManageLaunchConfigsAction, ManageLaunchConfigsCallback, SaveLaunchConfigAction,
    SaveLaunchConfigCallback, SaveLaunchConfigModalState, WorkspaceTrustAction,
    WorkspaceTrustCallback, WorkspaceTrustModalState,
};
pub use super::launch_configs_service::{
    LaunchConfigsSharedState, WorkbenchLaunchConfigService, extract_non_secret_ssh_target,
    snapshot_current_layout_as_launch_config,
};
use super::state::{CoreSessionMeta, WorkspaceTab};
use super::workspace_persistence::{
    apply_cwd_to_local_target, resolve_existing_cwd_dir, unix_epoch_ms,
};
use super::{PawshWorkbench, a11y, ipc_handler};
use crate::i18n::WorkbenchKey;
use gpui_kit::{Context, KeyDownEvent, Window};
use pawsh_components::TextEditOutcome;
use pawsh_config::{
    LaunchConfig, LaunchConfigsFile, LaunchPaneSpec, LaunchSplitNode, RepoWorkspaceConfig,
    WorkspaceTrustEntry, WorkspaceTrustFile, WorkspaceTrustStatus, load_repo_workspace_config,
    resolve_launch_pane_cwd,
};
use pawsh_core::{
    LayoutNode, LocalShellConfig, PaneId, PluginId, SessionId, SessionNotice, SessionTarget, TabId,
    TerminalInputEvent, TerminalSize,
};
use pawsh_plugin_api::{
    CommandExecutionContext, CommandInterceptDecision, CommandSpec, HostEvent, LaunchConfigSummary,
};
use pawsh_ui::a11y::FocusKeyEvent;
use pawsh_ui::icons::IconName;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

/// Execution mode for opening a [`LaunchConfig`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchExecutionMode {
    /// Full execution: applies `env` overrides and queues `startup_commands` (guarded by
    /// `CommandExecutionInterceptor`). Only allowed for user-saved configs or trusted repos!
    Full,
    /// Restricted mode: strips all `env` overrides and `startup_commands`, opening only the
    /// layout, CWDs, profiles, and SSH targets.
    Restricted,
}

/// Summary of tabs and panes created while executing a [`LaunchConfig`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaunchExecutionSummary {
    pub tabs_opened: usize,
    pub panes_opened: usize,
}

/// Outcome of invoking a launch config by name (from UI or `pawsh cli launch`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchConfigInvokeOutcome {
    Opened {
        name: String,
        tabs_opened: usize,
        panes_opened: usize,
    },
    /// Repo workspace config is untrusted or its `.pawsh/workspace.toml` digest changed;
    /// Workspace Trust Modal has been opened in Pawsh and NO commands/env were executed.
    PromptingTrust { name: String, repo_root: PathBuf },
}

struct BuiltLaunchPane {
    pane_id: PaneId,
    session_id: SessionId,
    target: SessionTarget,
    startup_commands: Vec<String>,
    cwd_hint: Option<String>,
}

struct StartupCommandsDispatch<'a> {
    pane_id: PaneId,
    session_id: SessionId,
    target: &'a SessionTarget,
    cwd: Option<&'a str>,
    commands: Vec<String>,
}

impl PawshWorkbench {
    /// Returns `true` when any Launch Config or Workspace Trust blocking Z5 modal is open.
    #[inline]
    pub(super) fn has_blocking_launch_modal(&self) -> bool {
        self.overlays.workspace_trust_modal.is_some()
            || self.overlays.save_launch_config_modal.is_some()
            || self.overlays.manage_launch_configs_open
    }

    /// Returns live summaries of all user-saved and active project-workspace launch configs.
    #[must_use]
    pub fn launch_config_summaries(&self) -> Vec<LaunchConfigSummary> {
        self.services.launch_configs_state.read().summaries()
    }

    /// Returns all persisted trusted workspace entries.
    #[must_use]
    pub fn trusted_workspace_entries(&self) -> Vec<WorkspaceTrustEntry> {
        self.services
            .launch_configs_state
            .read()
            .trust_file
            .entries
            .clone()
    }

    /// Synchronizes dynamic launch-config commands into `CommandRegistry` using the active locale
    /// (`en` / `zh-CN`) and repo-scoped command IDs so Command Palette immediately surfaces
    /// localized launch entries without user/repo name shadowing.
    pub(super) fn sync_launch_config_commands(&mut self) {
        let summaries = self.launch_config_summaries();
        let i18n = self.i18n_snapshot();
        let owner = PluginId::from("pawsh.core.launch_configs");
        let cmds = self.services.plugin_host.commands_mut();
        cmds.unregister_plugin(&owner);
        for item in summaries {
            let cmd_id = item.launch_command_id();
            let title = match item
                .repo_root
                .as_deref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .filter(|s| !s.trim().is_empty())
            {
                Some(folder) => {
                    i18n.fmt(WorkbenchKey::launch_palette_repo_title(&item.name, folder))
                }
                None => i18n.fmt(WorkbenchKey::launch_palette_title(&item.name)),
            };
            let counts = i18n.fmt(WorkbenchKey::launch_tabs_panes_summary(
                item.tab_count,
                item.pane_count,
            ));
            let desc = if item.description.trim().is_empty() {
                counts
            } else {
                i18n.fmt(WorkbenchKey::launch_palette_desc_with_summary(
                    &item.description,
                    &counts,
                ))
            };
            cmds.register(
                CommandSpec::new(cmd_id, owner.clone(), title)
                    .with_description(desc)
                    .with_category("Workspace")
                    .with_icon(IconName::Play.asset_path()),
            );
        }
    }

    /// Collects live pane CWDs from mounted `TerminalPaneView`s for accurate layout snapshotting.
    fn collect_live_pane_cwds(&self, cx: &Context<Self>) -> HashMap<PaneId, String> {
        let mut out = HashMap::new();
        for (&pane_id, pane) in &self.sessions.pane_views {
            let pane_ref = pane.read(cx);
            if let Some(osc) = pane_ref.snapshot().cwd.as_deref()
                && !osc.trim().is_empty()
            {
                out.insert(pane_id, osc.to_string());
            } else if let Some(os_cwd) = pane_ref.cached_working_directory()
                && !os_cwd.trim().is_empty()
            {
                out.insert(pane_id, os_cwd.to_string());
            }
        }
        out
    }

    /// Opens the "Save Current Layout as Launch Config…" Z5 modal populated from open tabs/splits.
    pub fn open_save_launch_config_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_manage_launch_configs_modal(cx);
        if self.overlays.save_launch_config_modal.is_some() {
            self.close_save_launch_config_modal(cx);
        }
        let live_cwds = self.collect_live_pane_cwds(cx);
        let default_name = self
            .active_local_working_dir(cx)
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "workspace".to_string());
        let captured =
            snapshot_current_layout_as_launch_config(&self.state, &live_cwds, default_name, "");
        let existing_names: Vec<String> = self
            .services
            .launch_configs_state
            .read()
            .user_file
            .configs
            .iter()
            .map(|c| c.name.clone())
            .collect();
        self.overlays.save_launch_config_modal =
            Some(SaveLaunchConfigModalState::new(captured, existing_names));
        let i18n = self.i18n_snapshot();
        a11y::push_save_launch_config_modal_scope(
            &mut self.overlays.a11y,
            &a11y::SaveLaunchConfigA11yLabels {
                title: i18n.msg(WorkbenchKey::LaunchSaveTitle).as_ref(),
                name_label: i18n.msg(WorkbenchKey::LaunchSaveNameLabel).as_ref(),
                desc_label: i18n.msg(WorkbenchKey::LaunchSaveDescLabel).as_ref(),
                cancel_label: i18n.msg(WorkbenchKey::LaunchSaveCancel).as_ref(),
                submit_label: i18n.msg(WorkbenchKey::LaunchSaveSubmit).as_ref(),
            },
        );
        let now = std::time::Instant::now();
        self.overlays
            .save_launch_config_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays
            .save_launch_config_motion
            .set_open_at(true, now);
        self.ensure_workbench_focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_save_launch_config_modal(&mut self, cx: &mut Context<Self>) {
        if self.overlays.save_launch_config_modal.is_none() {
            return;
        }
        self.overlays.save_launch_config_modal = None;
        a11y::pop_modal_scope_with_nodes(
            &mut self.overlays.a11y,
            a11y::FOCUS_SCOPE_SAVE_LAUNCH_CONFIG,
            a11y::A11Y_NODE_SAVE_LAUNCH_DIALOG,
        );
        self.overlays
            .save_launch_config_motion
            .set_open_at(false, std::time::Instant::now());
        cx.notify();
    }

    pub(super) fn make_save_launch_config_callback(
        cx: &mut Context<Self>,
    ) -> SaveLaunchConfigCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let _ = weak.update(cx, |wb, cx| {
                wb.handle_save_launch_config_action(action, window, cx);
            });
        })
    }

    pub(super) fn handle_save_launch_config_action(
        &mut self,
        action: SaveLaunchConfigAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            SaveLaunchConfigAction::FocusField(field) => {
                if let Some(modal) = self.overlays.save_launch_config_modal.as_mut() {
                    let clamped = field.min(1);
                    modal.focus_field = clamped;
                    let node = if clamped == 0 {
                        a11y::A11Y_NODE_SAVE_LAUNCH_NAME
                    } else {
                        a11y::A11Y_NODE_SAVE_LAUNCH_DESC
                    };
                    a11y::focus_a11y_node(&mut self.overlays.a11y, node);
                    cx.notify();
                }
            }
            SaveLaunchConfigAction::SetSelection {
                field,
                anchor,
                cursor,
            } => {
                if let Some(modal) = self.overlays.save_launch_config_modal.as_mut() {
                    let clamped = field.min(1);
                    modal.focus_field = clamped;
                    modal.active_edit_mut().set_selection(anchor, cursor);
                    let node = if clamped == 0 {
                        a11y::A11Y_NODE_SAVE_LAUNCH_NAME
                    } else {
                        a11y::A11Y_NODE_SAVE_LAUNCH_DESC
                    };
                    a11y::focus_a11y_node(&mut self.overlays.a11y, node);
                    cx.notify();
                }
            }
            SaveLaunchConfigAction::Cancel => {
                self.close_save_launch_config_modal(cx);
            }
            SaveLaunchConfigAction::Save => {
                self.submit_save_launch_config(window, cx);
            }
        }
    }

    fn submit_save_launch_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let empty_err = self
            .i18n_snapshot()
            .msg(WorkbenchKey::LaunchSaveEmptyError)
            .into_owned();
        let Some(modal) = self.overlays.save_launch_config_modal.as_mut() else {
            return;
        };
        let name = modal.name_input.text().trim().to_string();
        if name.is_empty() {
            modal.error = Some(empty_err);
            cx.notify();
            return;
        }
        let mut cfg = modal.captured_layout.clone();
        cfg.name.clone_from(&name);
        cfg.description = modal.desc_input.text().trim().to_string();
        if let Err(err) = cfg.validate() {
            modal.error = Some(err.to_string());
            cx.notify();
            return;
        }

        let updated_file = {
            let mut guard = self.services.launch_configs_state.write();
            if let Err(err) = guard.user_file.upsert(&cfg) {
                modal.error = Some(err.to_string());
                cx.notify();
                return;
            }
            guard.bump();
            guard.user_file.clone()
        };

        self.close_save_launch_config_modal(cx);
        self.sync_launch_config_commands();
        self.persist_launch_configs_async(updated_file, cx);
        self.notify_launch_configs_changed(window, cx);

        let notice_sid = self
            .state
            .active_pane_and_session()
            .map_or_else(SessionId::new, |(_, sid)| sid);
        let msg = self
            .i18n_snapshot()
            .fmt(WorkbenchKey::launch_save_success_toast(&name));
        self.show_session_notice(notice_sid, SessionNotice::info(msg, 4_000), cx);
        cx.notify();
    }

    pub(super) fn handle_save_launch_config_committed_text(
        &mut self,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(modal) = self.overlays.save_launch_config_modal.as_mut()
            && modal.focus_field < 2
            && modal.active_edit_mut().insert_single_line(text)
        {
            modal.error = None;
            cx.notify();
        }
    }

    pub(super) fn handle_save_launch_config_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let no_cmd_mods = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
        if ks.key == "escape" && no_cmd_mods {
            self.close_save_launch_config_modal(cx);
            cx.stop_propagation();
            return;
        }
        if ks.key == "tab" && no_cmd_mods {
            let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                shift: ks.modifiers.shift,
            });
            let focused_node = self.overlays.a11y.focus_manager().focused();
            if let Some(modal) = self.overlays.save_launch_config_modal.as_mut() {
                modal.focus_field = match focused_node {
                    Some(a11y::A11Y_NODE_SAVE_LAUNCH_NAME) => 0,
                    Some(a11y::A11Y_NODE_SAVE_LAUNCH_DESC) => 1,
                    _ => 2,
                };
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if ks.key == "enter" && no_cmd_mods {
            if self.overlays.a11y.focus_manager().focused()
                == Some(a11y::A11Y_NODE_SAVE_LAUNCH_CANCEL)
            {
                self.close_save_launch_config_modal(cx);
            } else {
                self.submit_save_launch_config(window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if ks.key == "space"
            && no_cmd_mods
            && !ks.modifiers.shift
            && self
                .overlays
                .save_launch_config_modal
                .as_ref()
                .is_some_and(|m| m.focus_field >= 2)
        {
            match self.overlays.a11y.focus_manager().focused() {
                Some(a11y::A11Y_NODE_SAVE_LAUNCH_CANCEL) => {
                    self.close_save_launch_config_modal(cx);
                }
                Some(a11y::A11Y_NODE_SAVE_LAUNCH_SUBMIT) => {
                    self.submit_save_launch_config(window, cx);
                }
                _ => {}
            }
            cx.stop_propagation();
            return;
        }
        if self
            .overlays
            .save_launch_config_modal
            .as_ref()
            .is_some_and(|m| m.focus_field >= 2)
        {
            cx.stop_propagation();
            return;
        }
        if should_delegate_key_down_to_input_handler_with_option_compose(
            event,
            cfg!(target_os = "macos"),
        ) {
            return;
        }
        if let Some(modal) = self.overlays.save_launch_config_modal.as_mut() {
            match modal.active_edit_mut().handle_keystroke(ks, cx, false) {
                TextEditOutcome::TextChanged => {
                    modal.error = None;
                    cx.notify();
                }
                TextEditOutcome::SelectionChanged => {
                    cx.notify();
                }
                TextEditOutcome::Ignored => {}
            }
        }
        cx.stop_propagation();
    }

    /// Opens the "Manage Launch Configs & Trusted Workspaces" Z5 modal.
    pub fn open_manage_launch_configs_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.manage_launch_configs_open {
            self.close_manage_launch_configs_modal(cx);
        }
        self.overlays.manage_launch_configs_open = true;
        let i18n = self.i18n_snapshot();
        a11y::push_manage_launch_configs_modal_scope(
            &mut self.overlays.a11y,
            i18n.msg(WorkbenchKey::LaunchManageTitle).as_ref(),
            i18n.msg(WorkbenchKey::LaunchSaveCurrentBtn).as_ref(),
            i18n.msg(WorkbenchKey::LaunchManageCloseBtn).as_ref(),
        );
        self.overlays
            .manage_launch_configs_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays
            .manage_launch_configs_motion
            .set_open_at(true, std::time::Instant::now());
        self.ensure_workbench_focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_manage_launch_configs_modal(&mut self, cx: &mut Context<Self>) {
        if !self.overlays.manage_launch_configs_open {
            return;
        }
        self.overlays.manage_launch_configs_open = false;
        a11y::pop_modal_scope_with_nodes(
            &mut self.overlays.a11y,
            a11y::FOCUS_SCOPE_MANAGE_LAUNCH_CONFIGS,
            a11y::A11Y_NODE_MANAGE_LAUNCH_DIALOG,
        );
        self.overlays
            .manage_launch_configs_motion
            .set_open_at(false, std::time::Instant::now());
        cx.notify();
    }

    pub(super) fn make_manage_launch_configs_callback(
        cx: &mut Context<Self>,
    ) -> ManageLaunchConfigsCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let _ = weak.update(cx, |wb, cx| {
                wb.handle_manage_launch_configs_action(action, window, cx);
            });
        })
    }

    pub(super) fn handle_manage_launch_configs_action(
        &mut self,
        action: ManageLaunchConfigsAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ManageLaunchConfigsAction::LaunchConfig { name, repo_root } => {
                self.close_manage_launch_configs_modal(cx);
                self.launch_config_by_ref_async(&name, repo_root, window, cx);
            }
            ManageLaunchConfigsAction::DeleteUserConfig(name) => {
                self.delete_user_launch_config(&name, window, cx);
            }
            ManageLaunchConfigsAction::RevokeWorkspaceTrust(repo) => {
                self.revoke_workspace_trust(&repo, window, cx);
            }
            ManageLaunchConfigsAction::OpenSaveCurrent => {
                self.open_save_launch_config_modal(window, cx);
            }
            ManageLaunchConfigsAction::Close => {
                self.close_manage_launch_configs_modal(cx);
            }
        }
    }

    pub(super) fn handle_manage_launch_configs_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let no_cmd_mods = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
        if ks.key == "escape" && no_cmd_mods {
            self.close_manage_launch_configs_modal(cx);
            cx.stop_propagation();
            return;
        }
        if ks.key == "tab" && no_cmd_mods {
            let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                shift: ks.modifiers.shift,
            });
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if ks.key == "enter" && no_cmd_mods {
            match self.overlays.a11y.focus_manager().focused() {
                Some(a11y::A11Y_NODE_MANAGE_LAUNCH_SAVE) => {
                    self.open_save_launch_config_modal(window, cx);
                }
                Some(a11y::A11Y_NODE_MANAGE_LAUNCH_CLOSE) => {
                    self.close_manage_launch_configs_modal(cx);
                }
                _ => {}
            }
        }
        cx.stop_propagation();
    }

    /// Deletes a user-saved launch config and persists `launch_configs.toml` off the UI thread.
    pub fn delete_user_launch_config(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let updated = {
            let mut guard = self.services.launch_configs_state.write();
            if !guard.user_file.remove(name) {
                return;
            }
            guard.bump();
            guard.user_file.clone()
        };
        self.sync_launch_config_commands();
        self.persist_launch_configs_async(updated, cx);
        self.notify_launch_configs_changed(window, cx);

        let notice_sid = self
            .state
            .active_pane_and_session()
            .map_or_else(SessionId::new, |(_, sid)| sid);
        let msg = self
            .i18n_snapshot()
            .fmt(WorkbenchKey::launch_deleted_toast(name));
        self.show_session_notice(notice_sid, SessionNotice::info(msg, 3_500), cx);
        cx.notify();
    }

    /// Revokes persisted workspace trust for `repo_root` off the UI thread (`0o600`).
    pub fn revoke_workspace_trust(
        &mut self,
        repo_root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let updated = {
            let mut guard = self.services.launch_configs_state.write();
            if !guard.trust_file.revoke_trust(repo_root) {
                return;
            }
            guard.bump();
            guard.trust_file.clone()
        };
        self.persist_workspace_trust_async(updated, cx);
        self.notify_launch_configs_changed(window, cx);
        let notice_sid = self
            .state
            .active_pane_and_session()
            .map_or_else(SessionId::new, |(_, sid)| sid);
        let repo_str = repo_root.display().to_string();
        let msg = self
            .i18n_snapshot()
            .fmt(WorkbenchKey::launch_trust_revoked_toast(&repo_str));
        self.show_session_notice(notice_sid, SessionNotice::info(msg, 4_000), cx);
        cx.notify();
    }

    /// Opens the blocking VS Code–style Workspace Trust Z5 modal for `repo_workspace`.
    pub fn open_workspace_trust_modal(
        &mut self,
        repo_workspace: RepoWorkspaceConfig,
        requested_config_name: Option<String>,
        trust_status: WorkspaceTrustStatus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.workspace_trust_modal.is_some() {
            self.close_workspace_trust_modal(cx);
        }
        self.overlays.workspace_trust_modal = Some(WorkspaceTrustModalState {
            repo_workspace,
            requested_config_name,
            trust_status,
        });
        let i18n = self.i18n_snapshot();
        a11y::push_workspace_trust_modal_scope(
            &mut self.overlays.a11y,
            &a11y::WorkspaceTrustA11yLabels {
                title: i18n.msg(WorkbenchKey::WorkspaceTrustTitle).as_ref(),
                cancel_label: i18n.msg(WorkbenchKey::WorkspaceTrustCancelBtn).as_ref(),
                restricted_label: i18n.msg(WorkbenchKey::WorkspaceTrustRestrictedBtn).as_ref(),
                approve_label: i18n.msg(WorkbenchKey::WorkspaceTrustApproveBtn).as_ref(),
            },
        );
        self.overlays
            .workspace_trust_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays
            .workspace_trust_motion
            .set_open_at(true, std::time::Instant::now());
        self.ensure_workbench_focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_workspace_trust_modal(&mut self, cx: &mut Context<Self>) {
        if self.overlays.workspace_trust_modal.is_none() {
            return;
        }
        self.overlays.workspace_trust_modal = None;
        a11y::pop_modal_scope_with_nodes(
            &mut self.overlays.a11y,
            a11y::FOCUS_SCOPE_WORKSPACE_TRUST,
            a11y::A11Y_NODE_WORKSPACE_TRUST_DIALOG,
        );
        self.overlays
            .workspace_trust_motion
            .set_open_at(false, std::time::Instant::now());
        cx.notify();
    }

    pub(super) fn make_workspace_trust_callback(cx: &mut Context<Self>) -> WorkspaceTrustCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let _ = weak.update(cx, |wb, cx| {
                wb.handle_workspace_trust_action(action, window, cx);
            });
        })
    }

    pub(super) fn handle_workspace_trust_action(
        &mut self,
        action: WorkspaceTrustAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(modal) = self.overlays.workspace_trust_modal.clone() else {
            return;
        };
        self.close_workspace_trust_modal(cx);

        match action {
            WorkspaceTrustAction::Cancel => {}
            WorkspaceTrustAction::OpenRestricted => {
                if let Some(cfg) = modal.target_config().cloned() {
                    let repo_root = modal.repo_workspace.repo_root;
                    let _ = self.execute_launch_config_spec(
                        &cfg,
                        Some(&repo_root),
                        LaunchExecutionMode::Restricted,
                        window,
                        cx,
                    );
                    let notice_sid = self
                        .state
                        .active_pane_and_session()
                        .map_or_else(SessionId::new, |(_, sid)| sid);
                    let msg = self
                        .i18n_snapshot()
                        .fmt(WorkbenchKey::launch_restricted_toast(&cfg.name));
                    self.show_session_notice(notice_sid, SessionNotice::info(msg, 4_500), cx);
                }
            }
            WorkspaceTrustAction::TrustAndOpen => {
                let updated_trust = {
                    let mut guard = self.services.launch_configs_state.write();
                    guard.trust_file.grant_trust(
                        &modal.repo_workspace.repo_root,
                        &modal.repo_workspace.sha256_hex,
                        unix_epoch_ms(),
                    );
                    guard.record_repo_workspace(modal.repo_workspace.clone());
                    guard.trust_file.clone()
                };
                self.sync_launch_config_commands();
                self.persist_workspace_trust_async(updated_trust, cx);
                self.notify_launch_configs_changed(window, cx);

                if let Some(cfg) = modal.target_config().cloned() {
                    let repo_root = modal.repo_workspace.repo_root;
                    let summary = self.execute_launch_config_spec(
                        &cfg,
                        Some(&repo_root),
                        LaunchExecutionMode::Full,
                        window,
                        cx,
                    );
                    let notice_sid = self
                        .state
                        .active_pane_and_session()
                        .map_or_else(SessionId::new, |(_, sid)| sid);
                    let msg = self.i18n_snapshot().fmt(WorkbenchKey::launch_opened_toast(
                        &cfg.name,
                        summary.tabs_opened,
                        summary.panes_opened,
                    ));
                    self.show_session_notice(notice_sid, SessionNotice::info(msg, 4_000), cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn handle_workspace_trust_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let no_cmd_mods = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
        if ks.key == "escape" && no_cmd_mods {
            self.handle_workspace_trust_action(WorkspaceTrustAction::Cancel, window, cx);
            cx.stop_propagation();
            return;
        }
        if ks.key == "tab" && no_cmd_mods {
            let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                shift: ks.modifiers.shift,
            });
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if (ks.key == "enter" || (ks.key == "space" && !ks.modifiers.shift)) && no_cmd_mods {
            match self.overlays.a11y.focus_manager().focused() {
                Some(a11y::A11Y_NODE_WORKSPACE_TRUST_CANCEL) => {
                    self.handle_workspace_trust_action(WorkspaceTrustAction::Cancel, window, cx);
                }
                Some(a11y::A11Y_NODE_WORKSPACE_TRUST_RESTRICTED) => {
                    self.handle_workspace_trust_action(
                        WorkspaceTrustAction::OpenRestricted,
                        window,
                        cx,
                    );
                }
                Some(a11y::A11Y_NODE_WORKSPACE_TRUST_APPROVE) => {
                    self.handle_workspace_trust_action(
                        WorkspaceTrustAction::TrustAndOpen,
                        window,
                        cx,
                    );
                }
                _ => {}
            }
        }
        cx.stop_propagation();
    }

    /// Probes `<dir>/.pawsh/workspace.toml` off the UI thread (`background_executor`).
    /// When present and untrusted (or SHA-256 modified since prior trust), prompts the user via
    /// the blocking Workspace Trust Modal without executing anything!
    pub(super) fn probe_repo_workspace_async(
        dir: PathBuf,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if cx.is_test() {
            return;
        }
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let probe_res = cx
                .background_executor()
                .spawn(async move { load_repo_workspace_config(&dir) })
                .await;

            let _ = win_handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |wb, cx| match probe_res {
                    Ok(Some(repo_ws)) => {
                        let status = {
                            let mut guard = wb.services.launch_configs_state.write();
                            let st = guard
                                .trust_file
                                .check_trust(&repo_ws.repo_root, &repo_ws.sha256_hex);
                            guard.record_repo_workspace(repo_ws.clone());
                            st
                        };
                        wb.sync_launch_config_commands();
                        if !status.is_trusted() {
                            wb.open_workspace_trust_modal(repo_ws, None, status, window, cx);
                        }
                        cx.notify();
                    }
                    Ok(None) => {}
                    Err(err) => {
                        tracing::warn!(%err, "failed to load .pawsh/workspace.toml");
                        let notice_sid = wb
                            .state
                            .active_pane_and_session()
                            .map_or_else(SessionId::new, |(_, sid)| sid);
                        let err_str = err.to_string();
                        let msg = wb
                            .i18n_snapshot()
                            .fmt(WorkbenchKey::launch_workspace_error_toast(&err_str));
                        wb.show_session_notice(notice_sid, SessionNotice::warning(msg, 6_000), cx);
                    }
                });
            });
        })
        .detach();
    }

    pub(super) fn show_launch_warning_toast(&mut self, msg: String, cx: &mut Context<Self>) {
        let notice_sid = self
            .state
            .active_pane_and_session()
            .map_or_else(SessionId::new, |(_, sid)| sid);
        self.show_session_notice(notice_sid, SessionNotice::warning(msg, 6_000), cx);
    }

    #[must_use]
    pub(super) fn has_user_launch_config(&self, name: &str) -> bool {
        self.services
            .launch_configs_state
            .read()
            .user_file
            .find(name)
            .is_some()
    }

    #[must_use]
    pub(super) fn find_active_repo_root_for_config(&self, name: &str) -> Option<PathBuf> {
        self.services
            .launch_configs_state
            .read()
            .active_repo_workspaces
            .iter()
            .find(|r| r.find_config(name).is_some())
            .map(|r| r.repo_root.clone())
    }

    /// Launches a user-saved configuration directly from in-memory state (zero disk I/O).
    pub(super) fn launch_user_config_by_name(
        &mut self,
        raw_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<LaunchConfigInvokeOutcome> {
        let name = raw_name.trim();
        let cfg = self
            .services
            .launch_configs_state
            .read()
            .user_file
            .find(name)
            .cloned()?;
        let summary =
            self.execute_launch_config_spec(&cfg, None, LaunchExecutionMode::Full, window, cx);
        let notice_sid = self
            .state
            .active_pane_and_session()
            .map_or_else(SessionId::new, |(_, sid)| sid);
        let msg = self.i18n_snapshot().fmt(WorkbenchKey::launch_opened_toast(
            &cfg.name,
            summary.tabs_opened,
            summary.panes_opened,
        ));
        self.show_session_notice(notice_sid, SessionNotice::info(msg, 4_000), cx);
        Some(LaunchConfigInvokeOutcome::Opened {
            name: cfg.name,
            tabs_opened: summary.tabs_opened,
            panes_opened: summary.panes_opened,
        })
    }

    /// Resolves and launches a user or repo-scoped launch configuration without blocking the GPUI
    /// UI thread. Repository `.pawsh/workspace.toml` files are always re-read and SHA-256 verified
    /// on `background_executor()`, and all failures surface as bilingual warning notices.
    pub fn launch_config_by_ref_async(
        &mut self,
        raw_name: &str,
        explicit_repo: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = raw_name.trim().to_string();
        if name.is_empty() {
            return;
        }
        if explicit_repo.is_none() && self.launch_user_config_by_name(&name, window, cx).is_some() {
            return;
        }
        let target_repo = explicit_repo.or_else(|| self.find_active_repo_root_for_config(&name));
        let Some(repo_dir) = target_repo else {
            let msg = self
                .i18n_snapshot()
                .fmt(WorkbenchKey::launch_not_found_toast(&name));
            self.show_launch_warning_toast(msg, cx);
            return;
        };

        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { load_repo_workspace_config(&repo_dir) })
                .await;
            let _ = win_handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |wb, cx| match loaded {
                    Ok(Some(repo_ws)) => {
                        if let Err(err) =
                            wb.invoke_repo_workspace_config(repo_ws, &name, window, cx)
                        {
                            let msg = wb
                                .i18n_snapshot()
                                .fmt(WorkbenchKey::launch_workspace_error_toast(&err));
                            wb.show_launch_warning_toast(msg, cx);
                        }
                    }
                    Ok(None) => {
                        let msg = wb
                            .i18n_snapshot()
                            .fmt(WorkbenchKey::launch_not_found_toast(&name));
                        wb.show_launch_warning_toast(msg, cx);
                    }
                    Err(err) => {
                        tracing::warn!(%err, "failed to load .pawsh/workspace.toml for launch config");
                        let err_str = err.to_string();
                        let msg = wb
                            .i18n_snapshot()
                            .fmt(WorkbenchKey::launch_workspace_error_toast(&err_str));
                        wb.show_launch_warning_toast(msg, cx);
                    }
                });
            });
        })
        .detach();
    }

    pub(super) fn invoke_repo_workspace_config(
        &mut self,
        repo_ws: RepoWorkspaceConfig,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<LaunchConfigInvokeOutcome, String> {
        let Some(cfg) = repo_ws.find_config(name).cloned() else {
            return Err(format!(
                "launch config '{name}' not found in '{}'",
                repo_ws.file_path.display()
            ));
        };
        let status = {
            let mut guard = self.services.launch_configs_state.write();
            let st = guard
                .trust_file
                .check_trust(&repo_ws.repo_root, &repo_ws.sha256_hex);
            guard.record_repo_workspace(repo_ws.clone());
            st
        };
        self.sync_launch_config_commands();

        if !status.is_trusted() {
            let repo_root = repo_ws.repo_root.clone();
            self.open_workspace_trust_modal(repo_ws, Some(cfg.name.clone()), status, window, cx);
            return Ok(LaunchConfigInvokeOutcome::PromptingTrust {
                name: cfg.name,
                repo_root,
            });
        }

        let summary = self.execute_launch_config_spec(
            &cfg,
            Some(&repo_ws.repo_root),
            LaunchExecutionMode::Full,
            window,
            cx,
        );
        let notice_sid = self
            .state
            .active_pane_and_session()
            .map_or_else(SessionId::new, |(_, sid)| sid);
        let msg = self.i18n_snapshot().fmt(WorkbenchKey::launch_opened_toast(
            &cfg.name,
            summary.tabs_opened,
            summary.panes_opened,
        ));
        self.show_session_notice(notice_sid, SessionNotice::info(msg, 4_000), cx);
        Ok(LaunchConfigInvokeOutcome::Opened {
            name: cfg.name,
            tabs_opened: summary.tabs_opened,
            panes_opened: summary.panes_opened,
        })
    }

    /// Executes `config`, opening N tabs and reconstructing every nested binary split tree,
    /// CWD, profile, `env`, SSH target, and guarded startup command.
    pub fn execute_launch_config_spec(
        &mut self,
        config: &LaunchConfig,
        repo_root: Option<&Path>,
        mode: LaunchExecutionMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LaunchExecutionSummary {
        let effective = match mode {
            LaunchExecutionMode::Full => config.sanitized(),
            LaunchExecutionMode::Restricted => config.sanitized().without_commands_and_env(),
        };
        let mut summary = LaunchExecutionSummary::default();
        let initial_size = TerminalSize::default();
        let home_dir = dirs::home_dir();
        let mut first_new_tab: Option<TabId> = None;

        for tab_spec in &effective.tabs {
            let mut panes: Vec<BuiltLaunchPane> = Vec::new();
            let Some(layout) = self.build_launch_layout_node(
                &tab_spec.layout,
                repo_root,
                home_dir.as_deref(),
                mode,
                &mut panes,
                cx,
            ) else {
                continue;
            };
            if panes.is_empty() {
                continue;
            }
            let focused_pane = panes[0].pane_id;
            let fallback_title = panes[0].target.display_label();
            let custom_title = tab_spec
                .title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let title = custom_title.clone().unwrap_or(fallback_title);

            let tab_id = TabId::new();
            let tab = WorkspaceTab {
                id: tab_id,
                title,
                custom_title,
                custom_color: None,
                layout,
                focused_pane,
                plugin_view: None,
            };

            self.state.tabs.push(tab);
            self.state.set_active_tab(tab_id);
            if first_new_tab.is_none() {
                first_new_tab = Some(tab_id);
            }
            summary.tabs_opened += 1;

            for built in panes {
                let mut meta =
                    CoreSessionMeta::new(built.session_id, built.target.clone(), initial_size);
                if let Some(ref cwd) = built.cwd_hint {
                    meta.cwd = Some(cwd.clone());
                }
                self.state.sessions.insert(built.session_id, meta);
                let is_focused = built.pane_id == focused_pane;
                self.create_and_start_pane(
                    built.pane_id,
                    built.session_id,
                    &built.target,
                    initial_size,
                    is_focused,
                    true,
                    window,
                    cx,
                );
                summary.panes_opened += 1;

                if mode == LaunchExecutionMode::Full && !built.startup_commands.is_empty() {
                    self.dispatch_launch_startup_commands(
                        StartupCommandsDispatch {
                            pane_id: built.pane_id,
                            session_id: built.session_id,
                            target: &built.target,
                            cwd: built.cwd_hint.as_deref(),
                            commands: built.startup_commands,
                        },
                        window,
                        cx,
                    );
                }
            }
        }

        if let Some(tab_id) = first_new_tab {
            self.select_tab_by_id(tab_id, window, cx);
            self.schedule_workspace_state_save(window, cx);
        }
        cx.notify();
        summary
    }

    fn build_launch_layout_node(
        &mut self,
        node: &LaunchSplitNode,
        repo_root: Option<&Path>,
        home_dir: Option<&Path>,
        mode: LaunchExecutionMode,
        out_panes: &mut Vec<BuiltLaunchPane>,
        cx: &mut Context<Self>,
    ) -> Option<LayoutNode> {
        match node {
            LaunchSplitNode::Pane(spec) => {
                let (target, cwd_hint) =
                    self.resolve_launch_pane_target(spec, repo_root, home_dir, mode, cx)?;
                let pane_id = PaneId::new();
                let session_id = SessionId::new();
                let startup_commands = if mode == LaunchExecutionMode::Full {
                    spec.startup_commands.clone()
                } else {
                    Vec::new()
                };
                out_panes.push(BuiltLaunchPane {
                    pane_id,
                    session_id,
                    target,
                    startup_commands,
                    cwd_hint,
                });
                Some(LayoutNode::Leaf {
                    pane_id,
                    session_id,
                })
            }
            LaunchSplitNode::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                let left =
                    self.build_launch_layout_node(first, repo_root, home_dir, mode, out_panes, cx);
                let right =
                    self.build_launch_layout_node(second, repo_root, home_dir, mode, out_panes, cx);
                match (left, right) {
                    (Some(l), Some(r)) => Some(LayoutNode::Split {
                        direction: *direction,
                        ratio: ratio.clamp(LayoutNode::MIN_RATIO, LayoutNode::MAX_RATIO),
                        first: Box::new(l),
                        second: Box::new(r),
                    }),
                    (Some(only), None) | (None, Some(only)) => Some(only),
                    (None, None) => None,
                }
            }
        }
    }

    fn resolve_launch_pane_target(
        &mut self,
        spec: &LaunchPaneSpec,
        repo_root: Option<&Path>,
        home_dir: Option<&Path>,
        mode: LaunchExecutionMode,
        cx: &mut Context<Self>,
    ) -> Option<(SessionTarget, Option<String>)> {
        // 1. SSH target routed cleanly via decoupled `QuickConnectProvider` ("ssh").
        if let Some(ssh_query) = spec
            .ssh_target
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if self
                .services
                .plugin_host
                .transport_provider("ssh")
                .is_none()
            {
                let notice_sid = self
                    .state
                    .active_pane_and_session()
                    .map_or_else(SessionId::new, |(_, sid)| sid);
                let msg = self
                    .i18n_snapshot()
                    .fmt(WorkbenchKey::launch_ssh_disabled_toast(ssh_query));
                self.show_session_notice(notice_sid, SessionNotice::warning(msg, 5_000), cx);
                return None;
            }
            let ssh_provider = self
                .services
                .plugin_host
                .quick_connect_providers()
                .iter()
                .find(|p| p.provider_id().eq_ignore_ascii_case("ssh"))
                .cloned();
            if let Some(provider) = ssh_provider {
                let saved = provider.search_entries(ssh_query);
                let exact = saved
                    .iter()
                    .find(|e| {
                        e.id.eq_ignore_ascii_case(ssh_query)
                            || e.title.eq_ignore_ascii_case(ssh_query)
                            || e.subtitle.eq_ignore_ascii_case(ssh_query)
                    })
                    .or_else(|| saved.first())
                    .cloned();
                if let Some(entry) = exact {
                    return Some((entry.target, None));
                }
                if let Some(direct) = provider.parse_direct_target(ssh_query) {
                    return Some((direct.target, None));
                }
            }
            let notice_sid = self
                .state
                .active_pane_and_session()
                .map_or_else(SessionId::new, |(_, sid)| sid);
            let msg = self
                .i18n_snapshot()
                .fmt(WorkbenchKey::launch_ssh_not_found_toast(ssh_query));
            self.show_session_notice(notice_sid, SessionNotice::warning(msg, 5_000), cx);
            return None;
        }

        // 2. Local shell target (profile + CWD + env overrides in Full mode).
        let mut target = spec
            .profile
            .as_deref()
            .and_then(|prof| self.resolve_local_profile_target(prof))
            .unwrap_or_else(|| self.state.default_local_target());

        let resolved_cwd = spec
            .cwd
            .as_deref()
            .and_then(|raw| resolve_launch_pane_cwd(raw, repo_root, home_dir))
            .or_else(|| repo_root.map(Path::to_path_buf));

        let cwd_hint = if let Some(ref dir) = resolved_cwd {
            if let Some(existing) = resolve_existing_cwd_dir(dir) {
                target = apply_cwd_to_local_target(&target, &existing, true);
                Some(existing.to_string_lossy().into_owned())
            } else {
                Some(dir.to_string_lossy().into_owned())
            }
        } else {
            None
        };

        if mode == LaunchExecutionMode::Full && !spec.env.is_empty() && target.is_local() {
            let mut local_cfg: LocalShellConfig = target.as_local_config().unwrap_or_default();
            for (k, v) in &spec.env {
                local_cfg.env.insert(k.clone(), v.clone());
            }
            let mut updated = SessionTarget::local(&local_cfg);
            updated.label.clone_from(&target.label);
            updated.subtitle.clone_from(&target.subtitle);
            updated.icon_path.clone_from(&target.icon_path);
            updated.color_tag.clone_from(&target.color_tag);
            updated.env_tag.clone_from(&target.env_tag);
            updated.set_profile_id(target.profile_id());
            if let Some(ov) = target.appearance_overrides() {
                updated.set_appearance_overrides(Some(&ov));
            }
            target = updated;
        }

        Some((target, cwd_hint))
    }

    /// Evaluates every startup command against `CommandExecutionInterceptor` (`pawsh.env_isolation`)
    /// before scheduling it into the newly opened terminal session. Risky or blocked commands are
    /// routed through the dangerous-command confirmation modal and NEVER executed silently.
    fn dispatch_launch_startup_commands(
        &mut self,
        req: StartupCommandsDispatch<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let StartupCommandsDispatch {
            pane_id,
            session_id,
            target,
            cwd,
            commands,
        } = req;
        let mut allowed_cmds: Vec<String> = Vec::new();
        for cmd in commands {
            let env_style = self.resolve_env_style_for_session(session_id, target);
            let env_tag = env_style
                .as_ref()
                .map(|s| s.id.clone())
                .or_else(|| target.env_tag.clone());
            let ctx = CommandExecutionContext {
                session_id,
                pane_id: Some(pane_id),
                command: cmd.clone(),
                cwd: cwd.map(ToString::to_string),
                transport_id: target.transport_id.clone(),
                session_label: target.display_label(),
                env_tag,
                from_paste: false,
            };
            let decision = self.services.plugin_host.evaluate_command_intercept(&ctx);
            match decision {
                CommandInterceptDecision::Allow => {
                    allowed_cmds.push(cmd);
                }
                CommandInterceptDecision::Confirm { .. }
                | CommandInterceptDecision::Block { .. } => {
                    if self.overlays.command_guard_pending.is_some() {
                        let msg = self
                            .i18n_snapshot()
                            .fmt(WorkbenchKey::launch_startup_guard_busy_toast(&cmd));
                        self.show_session_notice(
                            session_id,
                            SessionNotice::warning(msg, 6_000),
                            cx,
                        );
                        break;
                    }
                    let cmd_bytes = ipc_handler::format_send_text_bytes(&cmd, true);
                    self.open_command_guard_modal_req(
                        CommandGuardModalRequest {
                            session_id,
                            pane_id,
                            command: cmd,
                            env_style: env_style.as_ref(),
                            fallback_env_tag: target.env_tag.clone(),
                            decision,
                            pending_enter_event: TerminalInputEvent::RawBytes(cmd_bytes),
                            command_already_on_prompt: false,
                        },
                        window,
                        cx,
                    );
                    // Stop queueing subsequent commands for this pane once a guarded command halts execution.
                    break;
                }
            }
        }

        if allowed_cmds.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            for (idx, cmd) in allowed_cmds.into_iter().enumerate() {
                let wait_ms = if idx == 0 { 260 } else { 140 };
                cx.background_executor()
                    .timer(Duration::from_millis(wait_ms))
                    .await;
                let bytes = ipc_handler::format_send_text_bytes(&cmd, true);
                let still_alive = this
                    .update(cx, |wb, _cx| {
                        if wb.sessions.manager.get(session_id).is_some() {
                            wb.sessions.manager.write_bytes(session_id, bytes);
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if !still_alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn persist_launch_configs_async(&mut self, file: LaunchConfigsFile, cx: &mut Context<Self>) {
        let store = self.state.config_store.clone();
        self.services.launch_configs_save_task = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { store.save_launch_configs(&file) })
                .await;
            if let Err(err) = res {
                tracing::warn!(%err, "failed to save launch_configs.toml");
                let err_str = err.to_string();
                let _ = this.update(cx, |wb, cx| {
                    let msg = wb
                        .i18n_snapshot()
                        .fmt(WorkbenchKey::launch_persist_error_toast(&err_str));
                    wb.show_launch_warning_toast(msg, cx);
                });
            }
        }));
    }

    fn persist_workspace_trust_async(&mut self, file: WorkspaceTrustFile, cx: &mut Context<Self>) {
        let store = self.state.config_store.clone();
        self.services.workspace_trust_save_task = Some(cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { store.save_workspace_trust(&file) })
                .await;
            if let Err(err) = res {
                tracing::warn!(%err, "failed to save workspace_trust.json");
                let err_str = err.to_string();
                let _ = this.update(cx, |wb, cx| {
                    let msg = wb
                        .i18n_snapshot()
                        .fmt(WorkbenchKey::launch_trust_persist_error_toast(&err_str));
                    wb.show_launch_warning_toast(msg, cx);
                });
            }
        }));
    }

    /// Notifies interested plugins (such as `pawsh.quick_launch`) that launch configs changed so
    /// OS Jump Lists / Dock menus refresh promptly.
    pub(super) fn notify_launch_configs_changed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let revision = self.services.launch_configs_state.read().revision;
        let mut follow = VecDeque::new();
        self.broadcast_host_event(
            &HostEvent::ConfigSaved { revision },
            &mut follow,
            window,
            cx,
        );
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
    }
}
