//! SFTP File Browser & Transfer Queue plugin (`pawsh.sftp`) for Pawsh.
//!
//! Supports **both** modes seamlessly:
//! - **Bound to an existing SSH session**: right-docked browser drawer (`render_right_drawer`) or
//!   bound workspace tab (`OpenPluginTab { bound_session: Some(sid) }`) sharing the live SSH
//!   session handle (`SftpClient::from_live_session`) with zero re-auth and automatic reconnect
//!   recovery (`reopen_channel` on `LiveSshSession::subscribe_epoch`).
//! - **Individual / Standalone**: independent dual-pane workspace tab or standalone OS window
//!   (`HostAction::OpenPluginWindow`) connecting via `SftpClient::connect_standalone`.

pub mod archive_ui;
pub mod bookmarks;
pub mod compare;
pub mod conflict;
pub mod history;
pub mod i18n;
pub mod icons;
pub mod local_fs;
mod marquee;
pub mod modals;
pub mod preview;
pub mod selection;
pub mod settings_tab;
pub mod state;
mod transfer_ops;
pub mod transfers;
pub mod view;

pub use archive_ui::SftpOperationDialog;
pub use bookmarks::HostBookmark;
pub use compare::FolderCompareModalState;
pub use conflict::{
    ConflictBroker, ConflictPromptId, ConflictPromptSnapshot, ConflictResolution,
    conflict_policy_i18n_key, conflict_policy_key, next_conflict_policy,
};
pub use history::{
    MAX_TRANSFER_HISTORY_ENTRIES, NewTransferHistoryRecord, TransferHistoryEntry,
    TransferHistoryStatus, TransferHistoryStore, default_history_path,
};
pub use i18n::{
    SFTP_BUNDLE_EN, SFTP_BUNDLE_ZH_CN, SFTP_BUNDLES, SFTP_CMD_BUNDLE_EN, SFTP_CMD_BUNDLE_ZH_CN,
    SftpCmdKey, SftpKey,
};
pub use icons::{
    FileIconCategory, classify_file_icon, icon_for_local_entry, icon_for_path,
    icon_for_remote_entry,
};
pub use local_fs::{
    LocalParentTarget, can_navigate_local_up, drive_chip_label, drives_to_local_entries,
    enumerate_windows_drives, is_windows_drive_root_str, normalize_local_path,
    normalize_local_path_buf, normalize_local_path_input, path_matches_drive, resolve_local_parent,
    resolve_local_parent_for_platform, windows_drive_letter_str, windows_drives_from_bitmask,
};
pub use pawsh_ssh::{
    ArchiveFormat, CompareEntry, CompareMethod, CompareStatus, FolderCompareOptions,
    FolderCompareReport, PlannedSyncAction, SftpBinding, SftpDirEntry, SftpFileKind, SftpMetadata,
    SyncDirection, TransferConflictPolicy,
};
pub use preview::{
    MAX_PREVIEW_IMAGE_BYTES, MAX_PREVIEW_TEXT_BYTES, PreviewContentKind, PreviewFileHint,
    RemotePreviewState, classify_preview_extension, is_probably_binary, launch_external_editor,
    parse_editor_command,
};
pub use selection::{
    ContentRect, MarqueeSelectionMode, SelectionModifiers, SftpPaneFocus, UniformListLayout,
    apply_click_selection, apply_right_click_selection, apply_select_all,
    compute_marquee_selection, is_selectable_local_entry, is_selectable_remote_entry,
    prune_selection,
};
pub use state::{
    ActiveRemoteEditSnapshot, DragOutState, InputEditOp, LocalEntry, RemoteDragPayload,
    RemoteEditId, RemoteEditSyncStatus, RemoteSearchState, SearchPatternMode, SftpActiveInput,
    SftpConfig, SftpConnectionState, SftpContextMenuState, SftpInstanceKey, SftpInstanceSnapshot,
    SftpSharedState, SftpUiMsg, SortColumn,
};
pub use transfers::{
    DEFAULT_MAX_AUTO_RESUME_RETRIES, DEFAULT_MAX_PARALLEL_TRANSFERS, MAX_MAX_PARALLEL_TRANSFERS,
    MIN_MAX_PARALLEL_TRANSFERS, TotalQueueProgress, TransferConcurrencyGate, TransferDirection,
    TransferId, TransferItem, TransferQueue, TransferSlotGuard, TransferStatus,
    compute_total_queue_progress, estimate_eta_ms, format_mtime, format_permissions_octal,
    format_permissions_rwx, normalize_remote_path, parse_octal_mode, parse_quick_connect_target,
    remote_breadcrumbs, remote_parent_path,
};
pub use view::TransferPanelView;

use gpui_kit::{
    AnyElement, App, InteractiveElement, IntoElement, Keystroke, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Task, Window, div,
};
use pawsh_core::{ConnectionState, Osc133Marker, PluginId, SessionId};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, PawshPlugin,
    PluginActions, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, SettingsSearchItem,
    SettingsTabDescriptor, TitlebarButtonDescriptor, TitlebarSlot,
};
use pawsh_ui::components::{Badge, ButtonVariant, IconButton, TooltipView};
use pawsh_ui::motion::{MotionPolicy, PresenceController};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    ControlSize, FormKeyDispatch, HostActionSink, ICON_TOOLBAR, IconName, SidebarRenderOutput,
    TextEditOutcome, Tone, UiPlugin, WorkspaceRenderView, is_escape_key, render_icon,
};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// Canonical plugin identifier for Pawsh's SFTP plugin.
pub const PLUGIN_ID: &str = "pawsh.sftp";
pub(crate) const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Workspace view identifier handled by `UiPlugin::render_workspace_view`.
pub const VIEW_ID_SFTP: &str = "sftp";

/// Preferences tab identifier handled by `UiPlugin::render_settings_tab`.
pub const TAB_SFTP: &str = "sftp";

pub const CMD_TOGGLE_DRAWER: &str = "sftp.toggle_drawer";
pub const CMD_OPEN_TAB: &str = "sftp.open_tab";
pub const CMD_OPEN_WINDOW: &str = "sftp.open_window";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::WORKSPACE_VIEW
    .union(PluginCapabilities::TITLEBAR_UI)
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::SERVICES)
    .union(PluginCapabilities::FILESYSTEM_READ)
    .union(PluginCapabilities::NETWORK_IO);

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.sftp` sharing synchronized browser and transfer-queue state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(SftpSharedState::new());
    (
        Box::new(SftpPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(SftpUiPlugin {
            drawer_presence: PresenceController::new(
                shared.is_drawer_open(),
                &MotionPolicy::instant(),
            ),
            shared,
            ui_refresh_task: None,
            render_cache: RefCell::new(HashMap::new()),
        }),
    )
}

/// Zero-UI lifecycle plugin owning manifest, commands, i18n bundles, and session hooks.
pub struct SftpPlugin {
    shared: Arc<SftpSharedState>,
}

impl SftpPlugin {
    pub fn with_shared(shared: Arc<SftpSharedState>) -> Self {
        Self { shared }
    }

    pub fn shared(&self) -> &Arc<SftpSharedState> {
        &self.shared
    }
}

impl PawshPlugin for SftpPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "SFTP File Transfer",
            version: env!("CARGO_PKG_VERSION"),
            description: "Dual-pane SFTP file manager and transfer queue supporting both live SSH session binding and standalone tabs/windows.",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: CAPABILITIES,
            optional_dependencies: &["pawsh.ssh"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(SFTP_BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.shared.activate(ctx.raw_config(), Some(ctx.services()));
        ctx.subscribe_hooks(
            HookFlags::ON_SESSION_OPENED
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_STATE_CHANGED
                | HookFlags::ON_ACTIVE_TAB_CHANGED
                | HookFlags::ON_ACTIVE_PANE_CHANGED
                | HookFlags::ON_CWD_CHANGED
                | HookFlags::ON_COMMAND_FINISHED
                | HookFlags::ON_COMMAND_BLOCK
                | HookFlags::ON_LOCALE_CHANGED,
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_DRAWER, PLUGIN_ID, "Toggle SFTP Drawer (Bound)")
                .with_description(
                    "Show or hide the right-docked SFTP browser bound to the active SSH session",
                )
                .with_category("SFTP")
                .with_icon(IconName::FolderSync.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-shift-e", "ctrl-alt-e"))
                .with_shortcut_hints("⌘⇧E", "Ctrl+Alt+E"),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_OPEN_TAB, PLUGIN_ID, "Open SFTP Tab")
                .with_description("Open a dual-pane SFTP file manager tab (bound or standalone)")
                .with_category("SFTP")
                .with_icon(IconName::FolderSync.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_OPEN_WINDOW, PLUGIN_ID, "Open Standalone SFTP Window")
                .with_description("Open an independent SFTP file transfer window")
                .with_category("SFTP")
                .with_icon(IconName::ExternalLink.asset_path()),
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.deactivate();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        self.shared.set_config(SftpConfig::from_toml(Some(config)));
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionClosed { session_id } => {
                self.shared.handle_session_closed(*session_id);
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::SessionStateChanged { session_id, state } => {
                if matches!(state, ConnectionState::Connected) {
                    self.shared.handle_session_connected(*session_id);
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::SessionCwdUpdated(update) => {
                let changed = self
                    .shared
                    .handle_session_cwd_updated(update.session_id, &update.cwd);
                self.shared.wake_bound_sync_for_session(update.session_id);
                if changed {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::CwdChanged { session_id, cwd } => {
                let changed = self.shared.handle_session_cwd_updated(*session_id, cwd);
                self.shared.wake_bound_sync_for_session(*session_id);
                if changed {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::CommandFinished {
                session_id, cwd, ..
            } => {
                let mut changed = false;
                if let Some(c) = cwd.as_deref() {
                    changed = self.shared.handle_session_cwd_updated(*session_id, c);
                }
                self.shared.wake_bound_sync_for_session(*session_id);
                if changed {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::CommandBlockUpdated {
                session_id, marker, ..
            } => {
                if matches!(
                    marker,
                    Osc133Marker::CommandFinished { .. } | Osc133Marker::PromptStart
                ) {
                    self.shared.wake_bound_sync_for_session(*session_id);
                }
                Vec::new()
            }
            HostEvent::SessionOpened { .. }
            | HostEvent::ActiveTabChanged(_)
            | HostEvent::ActivePaneChanged(_)
            | HostEvent::LocaleChanged(_) => {
                self.shared.wake_all_bound_syncs();
                self.shared.bump_revision();
                vec![HostAction::NotifyPluginUi]
            }
            _ => Vec::new(),
        }
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.sftp`.
pub struct SftpUiPlugin {
    shared: Arc<SftpSharedState>,
    drawer_presence: PresenceController,
    ui_refresh_task: Option<Task<()>>,
    /// Per-instance revision-keyed cache holding `Arc<SftpInstanceSnapshot>` + pre-filtered,
    /// pre-sorted visible indices so 60–120Hz scroll frames perform zero cloning or sorting.
    render_cache: RefCell<HashMap<SftpInstanceKey, (u64, view::SftpCachedRenderSnap)>>,
}

impl SftpUiPlugin {
    pub fn with_shared(shared: Arc<SftpSharedState>) -> Self {
        let initially_open = shared.is_drawer_open();
        Self {
            shared,
            drawer_presence: PresenceController::new(initially_open, &MotionPolicy::instant()),
            ui_refresh_task: None,
            render_cache: RefCell::new(HashMap::new()),
        }
    }

    fn cached_snapshot(&self, key: SftpInstanceKey) -> view::SftpCachedRenderSnap {
        let rev = self.shared.revision();
        if let Some((cached_rev, cached)) = self.render_cache.borrow().get(&key)
            && *cached_rev == rev
        {
            return cached.clone();
        }
        // Capture `(snap_rev, snap)` atomically under `instances.read()` so a stale pre-mutation
        // snapshot can never be cached under a post-mutation revision bumped by a background task.
        let (snap_rev, snap) = self.shared.snapshot_instance_with_revision(key);
        let entry = view::SftpCachedRenderSnap::from_arc(Arc::new(snap));
        self.render_cache
            .borrow_mut()
            .insert(key, (snap_rev, entry.clone()));
        entry
    }

    pub fn shared(&self) -> &Arc<SftpSharedState> {
        &self.shared
    }

    #[cfg(test)]
    pub(crate) fn drawer_presence_mut(&mut self) -> &mut PresenceController {
        &mut self.drawer_presence
    }

    /// Pure message handler callable both from GPUI `handle_message` and headless unit tests.
    pub fn process_message(&self, msg: SftpUiMsg) -> Vec<HostAction> {
        match msg {
            SftpUiMsg::ToggleDrawer => {
                let next = !self.shared.is_drawer_open();
                self.shared.set_drawer_open(next);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SetDrawerOpen(open) => {
                self.shared.set_drawer_open(open);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ToggleQueueExpanded => {
                self.shared.toggle_queue_expanded();
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ToggleFollowActiveSsh(key) => {
                let cfg = self.shared.toggle_follow_active_ssh(key);
                ACTIONS.save_config_and_notify(cfg.to_toml())
            }
            SftpUiMsg::ToggleFollowTerminalCwd(key) => {
                let cfg = self.shared.toggle_follow_terminal_cwd(key);
                ACTIONS.save_config_and_notify(cfg.to_toml())
            }
            SftpUiMsg::ToggleShowHidden(key) => {
                let cfg = self.shared.toggle_show_hidden(key);
                ACTIONS.save_config_and_notify(cfg.to_toml())
            }
            SftpUiMsg::CycleConflictPolicy(key) => {
                let cfg = self.shared.cycle_conflict_policy(key);
                ACTIONS.save_config_and_notify(cfg.to_toml())
            }
            SftpUiMsg::SetSort(key, col) => {
                let cfg = self.shared.set_sort(key, col);
                ACTIONS.save_config_and_notify(cfg.to_toml())
            }
            SftpUiMsg::FocusInput {
                key,
                input,
                initial,
            } => {
                self.shared.focus_input(key, &input, initial);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SetInputSelection {
                key,
                anchor,
                cursor,
            } => {
                self.shared.set_input_selection(key, anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SetInputText { key, text } => {
                self.shared.set_input_text(key, text);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::CancelInput(key) => {
                self.shared.cancel_input(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SubmitInput(key) => {
                let mut actions = Vec::new();
                if let Some(cfg) = self.shared.submit_input(key) {
                    actions.push(ACTIONS.save_config(cfg.to_toml()));
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            SftpUiMsg::AttachBoundSession { key, session_id } => {
                self.shared.spawn_attach_bound(key, session_id);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ConnectStandaloneProfile { key, profile } => {
                self.shared.spawn_connect_standalone(key, *profile);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ConnectQuickTarget { key, raw } => {
                self.shared.connect_quick_target(key, &raw);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::Disconnect(key) => {
                self.shared.disconnect_instance(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::RefreshRemote(key) => {
                self.shared.spawn_refresh_remote(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::NavigateRemote { key, path } | SftpUiMsg::JumpToBookmark { key, path } => {
                self.shared.spawn_navigate_remote(key, &path);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::RemoteUp(key) => {
                let snap = self.shared.ensure_instance(key);
                let parent = remote_parent_path(&snap.remote_dir);
                self.shared.spawn_navigate_remote(key, &parent);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::RemoteHome(key) => {
                let snap = self.shared.ensure_instance(key);
                self.shared.spawn_navigate_remote(key, &snap.remote_home);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SelectRemote { key, path } => {
                self.shared.select_remote(key, path);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ClickRemoteRow {
                key,
                path,
                modifiers,
            } => {
                self.shared.click_remote_row(key, &path, modifiers);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SelectAllRemote(key) => {
                self.shared.select_all_remote(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ClearRemoteSelection(key) => {
                self.shared.clear_remote_selection(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SetRemoteSelection {
                key,
                paths,
                primary,
                anchor,
            } => {
                self.shared
                    .set_remote_selection(key, paths, primary, anchor);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::RefreshLocal(key) => {
                self.shared.spawn_refresh_local(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::NavigateLocal { key, path } => {
                self.shared.navigate_local(key, path);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::LocalUp(key) => {
                self.shared.navigate_local_up(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::LocalDrivesRoot(key) => {
                self.shared.navigate_local_drives(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::LocalHome(key) => {
                let home = self.shared.config().initial_local_dir();
                self.shared.navigate_local(key, home);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SelectLocal { key, path } => {
                self.shared.select_local(key, path);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ClickLocalRow {
                key,
                path,
                modifiers,
            } => {
                self.shared.click_local_row(key, &path, modifiers);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SelectAllLocal(key) => {
                self.shared.select_all_local(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ClearLocalSelection(key) => {
                self.shared.clear_local_selection(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SetLocalSelection {
                key,
                paths,
                primary,
                anchor,
            } => {
                self.shared.set_local_selection(key, paths, primary, anchor);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::OpenRemoteContextMenu {
                key,
                target_path,
                anchor_x,
                anchor_y,
            } => {
                self.shared
                    .open_remote_context_menu(key, target_path, anchor_x, anchor_y);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::OpenLocalContextMenu {
                key,
                target_path,
                anchor_x,
                anchor_y,
            } => {
                self.shared
                    .open_local_context_menu(key, target_path, anchor_x, anchor_y);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::CloseContextMenu(key) => {
                self.shared.close_context_menu(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::FocusBrowserPane { key, pane } => {
                self.shared.focus_browser_pane(key, pane);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ClearBrowserFocus(key) => {
                self.shared.clear_browser_focus(key);
                Vec::new()
            }
            SftpUiMsg::UploadSelected(key) => {
                let snap = self.shared.ensure_instance(key);
                for local_path in snap.selected_local_paths() {
                    self.shared.spawn_upload(key, local_path);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::UploadPath { key, local_path } => {
                self.shared.spawn_upload(key, local_path);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::DownloadSelected(key) => {
                let snap = self.shared.ensure_instance(key);
                let entries: Vec<SftpDirEntry> = snap
                    .selected_remote_entries()
                    .into_iter()
                    .cloned()
                    .collect();
                for entry in entries {
                    self.shared.spawn_download(key, entry);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::DownloadEntry { key, entry } => {
                self.shared.spawn_download(key, entry);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::DownloadEntryToDir {
                key,
                entry,
                target_dir,
            } => {
                self.shared.spawn_download_to_dir(key, entry, target_dir);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::DropRemoteToLocalDir {
                source_key,
                entries,
                target_dir,
            } => {
                self.shared
                    .drop_remote_to_local_dir(source_key, entries, &target_dir);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::StartDragOut(payload) => {
                self.shared.start_drag_out(payload);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::CancelDragOut(key) => {
                self.shared.cancel_drag_out(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::RequestDelete { key, entry } => {
                self.shared.request_delete(key, entry);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::RequestDeleteSelected(key) => {
                self.shared.request_delete_selected(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::CancelDelete(key) => {
                self.shared.cancel_delete(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ConfirmDelete(key) => {
                let snap = self.shared.ensure_instance(key);
                if !snap.pending_delete.is_empty() {
                    self.shared.spawn_delete_batch(key, snap.pending_delete);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::CancelTransfer(id) => {
                self.shared.transfers.cancel(id);
                self.shared.transfer_gate.wake_waiters();
                self.shared.bump_revision();
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ResumeTransfer(id) => {
                self.shared.spawn_resume_transfer(id);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ClearFinishedTransfers => {
                self.shared.transfers.clear_finished();
                self.shared.bump_revision();
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ToggleConflictApplyToAll(conflict_id) => {
                self.shared.conflicts.toggle_apply_to_all(conflict_id);
                self.shared.bump_revision();
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ResolveConflict {
                conflict_id,
                policy,
            } => {
                self.shared
                    .conflicts
                    .resolve(conflict_id, ConflictResolution::Apply(policy));
                self.shared.bump_revision();
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::CancelConflict(conflict_id) => {
                self.shared
                    .conflicts
                    .resolve(conflict_id, ConflictResolution::Cancel);
                self.shared.bump_revision();
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::EditRemoteExternal { key, entry } => {
                self.shared.spawn_edit_remote_external(key, entry);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SyncRemoteEdit {
                key,
                edit_id,
                force_overwrite,
            } => {
                self.shared
                    .spawn_sync_remote_edit(key, edit_id, force_overwrite);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::CloseRemoteEdit { key, edit_id } => {
                self.shared.close_remote_edit(key, edit_id);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::PreviewRemoteFile { key, entry } => {
                self.shared.spawn_preview_remote_file(key, entry);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::TogglePreviewEditMode(key) => {
                self.shared.mutate_preview(key, |p| {
                    p.toggle_editing();
                    true
                });
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::RevertPreview(key) => {
                self.shared.mutate_preview(key, |p| {
                    p.revert_changes();
                    true
                });
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SavePreviewToRemote(key) => {
                self.shared.spawn_save_preview(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ClosePreview(key) => {
                self.shared.close_preview(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ToggleRemoteSearch(key) => {
                self.shared.toggle_remote_search(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::CycleRemoteSearchMode(key) => {
                self.shared.cycle_remote_search_mode(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ToggleRemoteSearchCase(key) => {
                self.shared.toggle_remote_search_case(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ToggleRemoteSearchHidden(key) => {
                self.shared.toggle_remote_search_hidden(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::RunRemoteSearch(key) => {
                self.shared.spawn_remote_search(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::CancelRemoteSearch(key) => {
                self.shared.cancel_remote_search(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::JumpToSearchMatch { key, matched } => {
                self.shared.jump_to_search_match(key, matched);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::TogglePinCurrentDir(key) => {
                let mut actions = Vec::new();
                if let Some(cfg) = self.shared.toggle_pin_current_dir(key) {
                    actions.push(ACTIONS.save_config(cfg.to_toml()));
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            SftpUiMsg::AddBookmark { key, label, path } => {
                let mut actions = Vec::new();
                if let Some(cfg) = self.shared.add_bookmark(key, &label, &path) {
                    actions.push(ACTIONS.save_config(cfg.to_toml()));
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            SftpUiMsg::RemoveBookmark { key, bookmark_id } => {
                let mut actions = Vec::new();
                if let Some(cfg) = self.shared.remove_bookmark(key, &bookmark_id) {
                    actions.push(ACTIONS.save_config(cfg.to_toml()));
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            SftpUiMsg::RenameBookmark {
                key,
                bookmark_id,
                new_label,
            } => {
                let mut actions = Vec::new();
                if let Some(cfg) = self.shared.rename_bookmark(key, &bookmark_id, &new_label) {
                    actions.push(ACTIONS.save_config(cfg.to_toml()));
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            SftpUiMsg::ClearBanner(key) => {
                self.shared.clear_banner(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::OpenStandaloneTab => vec![HostAction::OpenPluginTab {
                plugin_id: PluginId::from(PLUGIN_ID),
                view_id: VIEW_ID_SFTP.to_string(),
                title: pawsh_core::global_i18n().msg(SftpKey::Title).into_owned(),
                icon_path: Some(IconName::FolderSync.asset_path().to_string()),
                bound_session: None,
            }],
            SftpUiMsg::OpenStandaloneWindow => vec![HostAction::OpenPluginWindow {
                plugin_id: PluginId::from(PLUGIN_ID),
                view_id: VIEW_ID_SFTP.to_string(),
                title: pawsh_core::global_i18n().msg(SftpKey::Title).into_owned(),
                bound_session: None,
                width: 1080.0,
                height: 700.0,
            }],
            SftpUiMsg::OpenBoundTab(session_opt) => {
                let sid = session_opt.or_else(|| self.shared.last_active_ssh_session());
                let title = sid
                    .and_then(|id| self.shared.session_registry().get(id))
                    .map_or_else(
                        || pawsh_core::global_i18n().msg(SftpKey::Title).into_owned(),
                        |l| format!("SFTP · {}", l.profile().display_name()),
                    );
                vec![HostAction::OpenPluginTab {
                    plugin_id: PluginId::from(PLUGIN_ID),
                    view_id: VIEW_ID_SFTP.to_string(),
                    title,
                    icon_path: Some(IconName::FolderSync.asset_path().to_string()),
                    bound_session: sid,
                }]
            }
            SftpUiMsg::DockBoundSession(session_opt) => {
                self.shared.set_drawer_open(true);
                if let Some(sid) = session_opt.or_else(|| self.shared.last_active_ssh_session()) {
                    self.shared
                        .spawn_attach_bound(SftpInstanceKey::BoundDrawer, sid);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SetRequestTimeoutSecs(secs) => {
                let cfg = self.shared.set_request_timeout_secs(secs);
                ACTIONS.save_config_and_notify(cfg.to_toml())
            }
            SftpUiMsg::SetMaxParallelTransfers(count) => {
                let cfg = self.shared.set_max_parallel_transfers(count);
                ACTIONS.save_config_and_notify(cfg.to_toml())
            }
            SftpUiMsg::SetConflictPolicy(policy) => {
                let cfg = self.shared.set_conflict_policy(policy);
                ACTIONS.save_config_and_notify(cfg.to_toml())
            }
            SftpUiMsg::SetAutoUploadEditedFiles(enabled) => {
                let cfg = self.shared.set_auto_upload_edited_files(enabled);
                ACTIONS.save_config_and_notify(cfg.to_toml())
            }
            SftpUiMsg::SetShowHiddenGlobal(show) => {
                let cfg = self.shared.set_show_hidden_global(show);
                ACTIONS.save_config_and_notify(cfg.to_toml())
            }
            SftpUiMsg::SetFollowActiveSshGlobal(follow) => {
                let cfg = self.shared.set_follow_active_ssh_global(follow);
                ACTIONS.save_config_and_notify(cfg.to_toml())
            }
            SftpUiMsg::SetFollowTerminalCwdGlobal(follow) => {
                let cfg = self.shared.set_follow_terminal_cwd_global(follow);
                ACTIONS.save_config_and_notify(cfg.to_toml())
            }
            SftpUiMsg::ResetSettingsDefaults => {
                let cfg = self.shared.reset_settings_to_defaults();
                ACTIONS.save_config_and_notify(cfg.to_toml())
            }
            SftpUiMsg::SetQueueTabHistory(show_history) => {
                self.shared.set_queue_tab_history(show_history);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ClearTransferHistory => {
                let handle = self.shared.tokio_handle();
                self.shared.transfer_history.clear(Some(&handle));
                self.shared.bump_revision();
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::RetryTransferHistory { key, entry_id } => {
                self.shared.retry_transfer_history_entry(key, entry_id);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::OpenFolderCompare(key) => {
                self.shared.open_folder_compare(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::CloseFolderCompare(key) => {
                self.shared.close_folder_compare(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::RunFolderCompare(key) => {
                compare::spawn_folder_compare(&self.shared, key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::CancelFolderCompare(key) => {
                self.shared.cancel_folder_compare(key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SetCompareDirection { key, direction } => {
                self.shared.mutate_compare(key, |cmp| {
                    cmp.direction = direction;
                    if let Some(ref mut rep) = cmp.report {
                        rep.recompute_plan_for_direction(direction);
                    }
                    true
                });
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ToggleCompareHash(key) => {
                let toggled = self.shared.mutate_compare(key, |cmp| {
                    cmp.use_hash = !cmp.use_hash;
                    true
                });
                if toggled {
                    compare::spawn_folder_compare(&self.shared, key);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ToggleCompareHidden(key) => {
                let toggled = self.shared.mutate_compare(key, |cmp| {
                    cmp.include_hidden = !cmp.include_hidden;
                    true
                });
                if toggled {
                    compare::spawn_folder_compare(&self.shared, key);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ToggleCompareEntry { key, relative_path } => {
                self.shared.mutate_compare(key, |cmp| {
                    cmp.report
                        .as_mut()
                        .is_some_and(|r| r.toggle_entry_selected(&relative_path))
                });
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ResolveCompareEntry {
                key,
                relative_path,
                action,
            } => {
                self.shared.mutate_compare(key, |cmp| {
                    cmp.report
                        .as_mut()
                        .is_some_and(|r| r.set_entry_action(&relative_path, action))
                });
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::CompareSelectAll { key, selected } => {
                self.shared.mutate_compare(key, |cmp| {
                    if let Some(ref mut rep) = cmp.report {
                        rep.select_all_executable(selected);
                        true
                    } else {
                        false
                    }
                });
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::ExecuteFolderCompare(key) => {
                compare::spawn_execute_compare_sync(&self.shared, key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::OpenSymlinkDialog(key) => {
                let snap = self.shared.ensure_instance(key);
                let target_hint = snap.selected_remote_entry().map(|e| e.path.clone());
                self.shared.open_operation_dialog(
                    key,
                    SftpOperationDialog::new_symlink(snap.remote_dir, target_hint.as_deref()),
                );
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::OpenChownDialog { key, entry } => {
                self.shared
                    .open_operation_dialog(key, SftpOperationDialog::new_chown(&entry));
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::OpenCopyDialog { key, entry } => {
                self.shared
                    .open_operation_dialog(key, SftpOperationDialog::new_copy_remote(&entry));
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::OpenArchiveDialog { key, entry } => {
                let snap = self.shared.ensure_instance(key);
                self.shared.open_operation_dialog(
                    key,
                    SftpOperationDialog::new_compress(snap.remote_dir, &entry),
                );
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::OpenExtractDialog { key, entry } => {
                let snap = self.shared.ensure_instance(key);
                if let Some(dialog) = SftpOperationDialog::new_extract(snap.remote_dir, &entry) {
                    self.shared.open_operation_dialog(key, dialog);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SetArchiveDialogFormat { key, format } => {
                self.shared.mutate_operation_dialog(key, |dlg| {
                    dlg.set_archive_format(format);
                    true
                });
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SetOperationDialogSelection {
                key,
                field,
                anchor,
                cursor,
            } => {
                self.shared.mutate_operation_dialog(key, |dlg| {
                    dlg.set_selection(field, anchor, cursor);
                    true
                });
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::SubmitOperationDialog(key) => {
                archive_ui::spawn_submit_operation_dialog(&self.shared, key);
                vec![HostAction::NotifyPluginUi]
            }
            SftpUiMsg::CloseOperationDialog(key) => {
                self.shared.close_operation_dialog(key);
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    /// Pure command handler usable without a live GPUI window.
    pub fn dispatch_command(
        &self,
        command_id: &CommandId,
        active_session: Option<SessionId>,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_TOGGLE_DRAWER => self.process_message(SftpUiMsg::ToggleDrawer),
            CMD_OPEN_TAB => self.process_message(SftpUiMsg::OpenBoundTab(active_session)),
            CMD_OPEN_WINDOW => self.process_message(SftpUiMsg::OpenStandaloneWindow),
            _ => Vec::new(),
        }
    }

    /// Pure keyboard handler usable from both GPUI `handle_key_down` and headless unit tests.
    pub fn process_key_down(&self, keystroke: &Keystroke) -> Option<Vec<HostAction>> {
        // 1. Handle active Conflict Modal shortcut (`Escape` cancels).
        if let Some(prompt) = self.shared.conflicts.front_prompt() {
            if keystroke.key.as_str() == "escape" {
                self.shared
                    .conflicts
                    .resolve(prompt.id, ConflictResolution::Cancel);
                self.shared.bump_revision();
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            return Some(Vec::new());
        }

        // 1b. Handle active Operation Dialog (Symlink / Chown / Copy / Archive / Extract).
        if let Some(op_key) = self.shared.open_operation_dialog_instance() {
            if is_escape_key(keystroke) {
                self.shared.close_operation_dialog(op_key);
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            if FormKeyDispatch::is_submit_key(keystroke) {
                archive_ui::spawn_submit_operation_dialog(&self.shared, op_key);
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            if keystroke.key.as_str() == "tab" {
                self.shared.mutate_operation_dialog(op_key, |dlg| {
                    dlg.cycle_focus(keystroke.modifiers.shift);
                    true
                });
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            if keystroke.key.as_str() == "backspace" {
                self.shared.mutate_operation_dialog(op_key, |dlg| {
                    dlg.backspace();
                    true
                });
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            if keystroke.key.as_str() == "u"
                && (keystroke.modifiers.control || keystroke.modifiers.platform)
            {
                self.shared.mutate_operation_dialog(op_key, |dlg| {
                    dlg.clear_active();
                    true
                });
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            if keystroke.modifiers.control || keystroke.modifiers.platform {
                return None;
            }
            if !keystroke.modifiers.alt
                && let Some(ref ch) = keystroke.key_char
                && !ch.is_empty()
                && !ch.chars().all(char::is_control)
            {
                self.shared.mutate_operation_dialog(op_key, |dlg| {
                    dlg.insert_text(ch);
                    true
                });
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            return Some(Vec::new());
        }

        // 1c. Handle active Folder Compare & Sync modal (`Escape` closes).
        if let Some(cmp_key) = self.shared.open_compare_instance() {
            if is_escape_key(keystroke) {
                self.shared.close_folder_compare(cmp_key);
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            return Some(Vec::new());
        }

        // 1d. Handle active Delete Confirmation modal (`Escape` cancels, `Enter` confirms).
        if let Some(del_key) = self.shared.open_delete_confirm_instance() {
            return Some(self.process_delete_confirm_key_down(del_key, keystroke));
        }

        // 2. Handle active built-in Preview / Quick-Edit Modal keyboard events.
        if let Some(preview_key) = self.shared.open_preview_instance() {
            return self.process_preview_key_down(preview_key, keystroke);
        }

        // 3. Handle open Right-Click Context Menu (`Escape` closes).
        if let Some(ctx_key) = self.shared.open_context_menu_instance() {
            return Some(self.process_context_menu_key_down(ctx_key, keystroke));
        }

        // 4. Handle focused inline SFTP text inputs.
        if let Some((key, _input)) = self.shared.focused_input() {
            return self.process_focused_input_key_down(key, keystroke);
        }

        // 5. Handle file-browser keyboard shortcuts (`Ctrl/Cmd+A`, `Escape`, `Delete`).
        let browser_key = self.shared.focused_browser_instance()?;
        self.process_browser_key_down(browser_key, keystroke)
    }

    fn process_delete_confirm_key_down(
        &self,
        del_key: SftpInstanceKey,
        keystroke: &Keystroke,
    ) -> Vec<HostAction> {
        if is_escape_key(keystroke) {
            self.shared.cancel_delete(del_key);
            return vec![HostAction::NotifyPluginUi];
        }
        if FormKeyDispatch::is_submit_key(keystroke) {
            let snap = self.shared.ensure_instance(del_key);
            if !snap.pending_delete.is_empty() {
                self.shared.spawn_delete_batch(del_key, snap.pending_delete);
            }
            return vec![HostAction::NotifyPluginUi];
        }
        Vec::new()
    }

    fn process_preview_key_down(
        &self,
        preview_key: SftpInstanceKey,
        keystroke: &Keystroke,
    ) -> Option<Vec<HostAction>> {
        let mods = &keystroke.modifiers;
        match keystroke.key.as_str() {
            "escape" => {
                self.shared.close_preview(preview_key);
                Some(vec![HostAction::NotifyPluginUi])
            }
            "s" if mods.control || mods.platform => {
                self.shared.spawn_save_preview(preview_key);
                Some(vec![HostAction::NotifyPluginUi])
            }
            "enter" if !mods.control && !mods.platform => {
                if self
                    .shared
                    .mutate_preview(preview_key, |p| p.insert_text("\n"))
                {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                Some(Vec::new())
            }
            "tab" if !mods.control && !mods.platform => {
                if self
                    .shared
                    .mutate_preview(preview_key, |p| p.insert_text("  "))
                {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                Some(Vec::new())
            }
            "backspace" if !mods.control && !mods.platform => {
                if self
                    .shared
                    .mutate_preview(preview_key, RemotePreviewState::backspace)
                {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                Some(Vec::new())
            }
            "delete" if !mods.control && !mods.platform => {
                if self
                    .shared
                    .mutate_preview(preview_key, RemotePreviewState::delete_forward)
                {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                Some(Vec::new())
            }
            "left" if !mods.control && !mods.platform => {
                if self
                    .shared
                    .mutate_preview(preview_key, RemotePreviewState::move_left)
                {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                Some(Vec::new())
            }
            "right" if !mods.control && !mods.platform => {
                if self
                    .shared
                    .mutate_preview(preview_key, RemotePreviewState::move_right)
                {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                Some(Vec::new())
            }
            "home" if !mods.control && !mods.platform => {
                if self
                    .shared
                    .mutate_preview(preview_key, RemotePreviewState::move_home)
                {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                Some(Vec::new())
            }
            "end" if !mods.control && !mods.platform => {
                if self
                    .shared
                    .mutate_preview(preview_key, RemotePreviewState::move_end)
                {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                Some(Vec::new())
            }
            _ if mods.control || mods.platform => {
                // Allow clipboard paste/copy shortcuts through to `handle_paste`/`handle_copy`.
                None
            }
            _ => {
                if !mods.alt
                    && let Some(ref ch) = keystroke.key_char
                    && !ch.is_empty()
                    && !ch.chars().all(char::is_control)
                    && self
                        .shared
                        .mutate_preview(preview_key, |p| p.insert_text(ch))
                {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                Some(Vec::new())
            }
        }
    }

    fn process_context_menu_key_down(
        &self,
        ctx_key: SftpInstanceKey,
        keystroke: &Keystroke,
    ) -> Vec<HostAction> {
        if is_escape_key(keystroke) {
            self.shared.close_context_menu(ctx_key);
            return vec![HostAction::NotifyPluginUi];
        }
        Vec::new()
    }

    fn process_focused_input_key_down(
        &self,
        key: SftpInstanceKey,
        keystroke: &Keystroke,
    ) -> Option<Vec<HostAction>> {
        if FormKeyDispatch::is_submit_key(keystroke) {
            let mut actions = Vec::new();
            if let Some(cfg) = self.shared.submit_input(key) {
                actions.push(ACTIONS.save_config(cfg.to_toml()));
            }
            actions.push(HostAction::NotifyPluginUi);
            return Some(actions);
        }
        if is_escape_key(keystroke) {
            self.shared.cancel_input(key);
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        match keystroke.key.as_str() {
            "backspace" => {
                self.shared.edit_focused_input(InputEditOp::Backspace);
                Some(vec![HostAction::NotifyPluginUi])
            }
            "u" if keystroke.modifiers.control || keystroke.modifiers.platform => {
                self.shared.edit_focused_input(InputEditOp::Clear);
                Some(vec![HostAction::NotifyPluginUi])
            }
            _ if keystroke.modifiers.control || keystroke.modifiers.platform => {
                // Allow host/window shortcuts such as Ctrl+V / Cmd+V (`PasteClipboard` -> `handle_paste`)
                // and window-close shortcuts to dispatch normally without being swallowed.
                None
            }
            _ => {
                if !keystroke.modifiers.alt
                    && let Some(ref ch) = keystroke.key_char
                    && !ch.is_empty()
                    && !ch.chars().all(char::is_control)
                {
                    self.shared
                        .edit_focused_input(InputEditOp::Insert(ch.clone()));
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                // Consume non-shortcut keystrokes while an SFTP text input has focus.
                Some(Vec::new())
            }
        }
    }

    /// Processes file-browser selection & deletion keyboard shortcuts for `key`.
    fn process_browser_key_down(
        &self,
        key: SftpInstanceKey,
        keystroke: &Keystroke,
    ) -> Option<Vec<HostAction>> {
        let mods = &keystroke.modifiers;
        let snap = self.shared.ensure_instance(key);
        let active_pane = if key.is_drawer() {
            SftpPaneFocus::Remote
        } else {
            snap.active_pane
        };

        // Ctrl+A / Cmd+A: select all selectable rows in the active pane.
        if keystroke.key.eq_ignore_ascii_case("a")
            && (mods.control || mods.platform)
            && !mods.alt
            && !mods.shift
        {
            match active_pane {
                SftpPaneFocus::Remote => {
                    if snap.connection.is_connected() {
                        self.shared.select_all_remote(key);
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                }
                SftpPaneFocus::Local => {
                    if !snap.local_showing_drives {
                        self.shared.select_all_local(key);
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                }
            }
            return None;
        }

        // Escape: clear selection in the active pane (falls through if nothing selected).
        if is_escape_key(keystroke) {
            match active_pane {
                SftpPaneFocus::Remote if snap.selected_remote_count() > 0 => {
                    self.shared.clear_remote_selection(key);
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                SftpPaneFocus::Local if snap.selected_local_count() > 0 => {
                    self.shared.clear_local_selection(key);
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                _ => {
                    if key.is_drawer() {
                        self.shared.clear_browser_focus(key);
                    }
                    return None;
                }
            }
        }

        // Delete (or Cmd+Backspace on macOS): open delete confirmation for selected remote entries.
        let is_delete_shortcut = (keystroke.key == "delete"
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.shift)
            || (cfg!(target_os = "macos")
                && keystroke.key == "backspace"
                && mods.platform
                && !mods.control
                && !mods.alt);

        if is_delete_shortcut
            && active_pane == SftpPaneFocus::Remote
            && snap.connection.is_connected()
            && snap.selected_remote_count() > 0
        {
            self.shared.request_delete_selected(key);
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        None
    }
}

fn is_sftp_tab_active(view: &WorkspaceRenderView<'_>, expected_session: SessionId) -> bool {
    view.tabs.iter().any(|tab| {
        tab.is_active
            && tab.transport_id == PLUGIN_ID
            && tab
                .focused_session_id
                .is_none_or(|sid| sid == expected_session)
    })
}

impl SftpUiPlugin {
    fn is_instance_context_active(
        &self,
        key: SftpInstanceKey,
        view: &WorkspaceRenderView<'_>,
    ) -> bool {
        match key {
            SftpInstanceKey::BoundDrawer => self.shared.is_drawer_open(),
            SftpInstanceKey::BoundTab(sid) => is_sftp_tab_active(view, sid),
            SftpInstanceKey::Standalone => {
                view.tabs.is_empty()
                    || view.tabs.iter().any(|tab| {
                        tab.is_active
                            && tab.transport_id == PLUGIN_ID
                            && tab.focused_session_id.is_none()
                    })
            }
        }
    }

    fn active_delete_confirm_instance(
        &self,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<SftpInstanceKey> {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        self.shared
            .find_open_delete_confirm_instance(|key| self.is_instance_context_active(key, view))
    }

    fn active_context_menu_instance(
        &self,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<SftpInstanceKey> {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        self.shared
            .find_open_context_menu_instance(|key| self.is_instance_context_active(key, view))
    }

    fn has_active_modal(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if !self.shared.has_open_modal() {
            return false;
        }
        self.shared.open_compare_instance().is_some()
            || self.shared.open_operation_dialog_instance().is_some()
            || self.active_delete_confirm_instance(view).is_some()
    }

    fn has_active_browser_context(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return false;
        }
        let Some(key) = self.shared.focused_browser_instance() else {
            return false;
        };
        self.is_instance_context_active(key, view)
    }

    fn has_active_context_menu(&self, view: &WorkspaceRenderView<'_>) -> bool {
        self.active_context_menu_instance(view).is_some()
    }

    fn has_active_input_context(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return false;
        }
        let Some((key, _)) = self.shared.focused_input() else {
            return false;
        };
        match key {
            SftpInstanceKey::BoundDrawer => self.shared.is_drawer_open(),
            SftpInstanceKey::BoundTab(sid) => is_sftp_tab_active(view, sid),
            SftpInstanceKey::Standalone => true,
        }
    }

    fn ensure_input_context_active(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return false;
        }
        let Some((key, _)) = self.shared.focused_input() else {
            return false;
        };
        match key {
            SftpInstanceKey::BoundDrawer => {
                if !self.shared.is_drawer_open() {
                    self.shared.cancel_input(key);
                    return false;
                }
                true
            }
            SftpInstanceKey::BoundTab(sid) => {
                if !is_sftp_tab_active(view, sid) {
                    self.shared.cancel_input(key);
                    return false;
                }
                true
            }
            SftpInstanceKey::Standalone => true,
        }
    }
}

impl UiPlugin for SftpUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        45
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        if !self.shared.is_active() {
            self.shared.activate(config, None);
        }

        // Event-driven GPUI refresh driven by `SftpSharedState::notify_handle()` (0% idle CPU,
        // zero periodic polling, TestScheduler-safe under `#[gpui_kit::test]`). Refreshes ALL open
        // windows so standalone SFTP OS windows (`PluginWindowView`) repaint live alongside the
        // workbench.
        let shared = Arc::clone(&self.shared);
        let notify = shared.notify_handle();
        self.ui_refresh_task = Some(pawsh_ui::extension::spawn_notify_all_windows_refresh_task(
            notify,
            move || shared.is_active().then(|| shared.revision()),
            window,
            cx,
        ));

        vec![HostAction::NotifyPluginUi]
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.ui_refresh_task = None;
        self.drawer_presence.set_immediate(false);
        self.shared.deactivate();
        vec![HostAction::NotifyPluginUi]
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_SESSION_OPENED
            | HookFlags::ON_SESSION_CLOSED
            | HookFlags::ON_STATE_CHANGED
            | HookFlags::ON_ACTIVE_TAB_CHANGED
            | HookFlags::ON_ACTIVE_PANE_CHANGED
            | HookFlags::ON_CWD_CHANGED
            | HookFlags::ON_COMMAND_FINISHED
            | HookFlags::ON_COMMAND_BLOCK
            | HookFlags::ON_LOCALE_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if !self.shared.is_active()
            || view.settings_open
            || view.active_overlay.is_some()
            || view.active_popover.is_some()
        {
            return false;
        }
        self.shared.conflicts.has_pending()
            || self.has_active_modal(view)
            || self.shared.has_open_preview()
            || (self.shared.has_open_context_menu() && self.has_active_context_menu(view))
            || (self.shared.has_focused_input() && self.has_active_input_context(view))
            || (self.shared.has_focused_browser() && self.has_active_browser_context(view))
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match event {
            HostEvent::SessionClosed { session_id } => {
                self.shared.handle_session_closed(*session_id);
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::SessionStateChanged { session_id, state } => {
                if matches!(state, ConnectionState::Connected) {
                    self.shared.handle_session_connected(*session_id);
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::ActiveTabChanged(_) => {
                if let Some((key @ SftpInstanceKey::BoundTab(_), _)) = self.shared.focused_input() {
                    self.shared.cancel_input(key);
                }
                if let Some(key) = self.shared.focused_browser_instance()
                    && !matches!(key, SftpInstanceKey::Standalone)
                {
                    self.shared.clear_browser_focus(key);
                }
                self.shared.close_non_standalone_context_menus();
                self.shared.cancel_bound_tab_pending_deletes();
                self.shared.wake_all_bound_syncs();
                self.shared.bump_revision();
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::ActivePaneChanged(_) => {
                if let Some((key, _)) = self.shared.focused_input()
                    && !matches!(key, SftpInstanceKey::Standalone)
                {
                    self.shared.cancel_input(key);
                }
                if let Some(key) = self.shared.focused_browser_instance()
                    && !matches!(key, SftpInstanceKey::Standalone)
                {
                    self.shared.clear_browser_focus(key);
                }
                self.shared.close_non_standalone_context_menus();
                self.shared.wake_all_bound_syncs();
                self.shared.bump_revision();
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::SessionCwdUpdated(update) => {
                let changed = self
                    .shared
                    .handle_session_cwd_updated(update.session_id, &update.cwd);
                self.shared.wake_bound_sync_for_session(update.session_id);
                if changed {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::CwdChanged { session_id, cwd } => {
                let changed = self.shared.handle_session_cwd_updated(*session_id, cwd);
                self.shared.wake_bound_sync_for_session(*session_id);
                if changed {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::CommandFinished {
                session_id, cwd, ..
            } => {
                let mut changed = false;
                if let Some(c) = cwd.as_deref() {
                    changed = self.shared.handle_session_cwd_updated(*session_id, c);
                }
                self.shared.wake_bound_sync_for_session(*session_id);
                if changed {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::CommandBlockUpdated {
                session_id, marker, ..
            } => {
                if matches!(
                    marker,
                    Osc133Marker::CommandFinished { .. } | Osc133Marker::PromptStart
                ) {
                    self.shared.wake_bound_sync_for_session(*session_id);
                }
                Vec::new()
            }
            HostEvent::SessionOpened { .. } | HostEvent::LocaleChanged(_) => {
                self.shared.bump_revision();
                vec![HostAction::NotifyPluginUi]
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
        let active_sid = view
            .active_session
            .map(|s| s.id)
            .filter(|sid| self.shared.session_registry().get(*sid).is_some());
        self.dispatch_command(command_id, active_sid)
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(action) = msg.downcast::<SftpUiMsg>() else {
            return Vec::new();
        };
        self.process_message(*action)
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if !view.settings_open && view.active_overlay.is_none() && view.active_popover.is_none() {
            if let Some(op_key) = self.shared.open_operation_dialog_instance() {
                if !is_escape_key(keystroke)
                    && !FormKeyDispatch::is_submit_key(keystroke)
                    && keystroke.key != "tab"
                    && !(keystroke.key == "u"
                        && (keystroke.modifiers.control || keystroke.modifiers.platform))
                {
                    let mut outcome = TextEditOutcome::Ignored;
                    self.shared.mutate_operation_dialog(op_key, |dlg| {
                        outcome = dlg.handle_keystroke(keystroke, cx);
                        !matches!(outcome, TextEditOutcome::Ignored)
                    });
                    if !matches!(outcome, TextEditOutcome::Ignored) {
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                }
                return self.process_key_down(keystroke);
            }
            if self.shared.conflicts.front_prompt().is_some()
                || self.shared.open_compare_instance().is_some()
            {
                return self.process_key_down(keystroke);
            }
            if let Some(del_key) = self.active_delete_confirm_instance(view) {
                return Some(self.process_delete_confirm_key_down(del_key, keystroke));
            }
            if let Some(preview_key) = self.shared.open_preview_instance() {
                return self.process_preview_key_down(preview_key, keystroke);
            }
            if let Some(ctx_key) = self.active_context_menu_instance(view) {
                return Some(self.process_context_menu_key_down(ctx_key, keystroke));
            }
        }
        if self.ensure_input_context_active(view) {
            let (key, _input) = self.shared.focused_input()?;
            if FormKeyDispatch::is_submit_key(keystroke) {
                let mut actions = Vec::new();
                if let Some(cfg) = self.shared.submit_input(key) {
                    actions.push(ACTIONS.save_config(cfg.to_toml()));
                }
                actions.push(HostAction::NotifyPluginUi);
                return Some(actions);
            }
            if is_escape_key(keystroke) {
                self.shared.cancel_input(key);
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            if keystroke.key == "u" && (keystroke.modifiers.control || keystroke.modifiers.platform)
            {
                self.shared.edit_focused_input(InputEditOp::Clear);
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            match self.shared.handle_focused_keystroke(keystroke, cx) {
                TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                TextEditOutcome::Ignored => {}
            }
            return self.process_focused_input_key_down(key, keystroke);
        }
        if self.has_active_browser_context(view)
            && let Some(browser_key) = self.shared.focused_browser_instance()
        {
            return self.process_browser_key_down(browser_key, keystroke);
        }
        None
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !view.settings_open && view.active_overlay.is_none() && view.active_popover.is_none() {
            if let Some(op_key) = self.shared.open_operation_dialog_instance() {
                self.shared.mutate_operation_dialog(op_key, |dlg| {
                    dlg.insert_text(text);
                    true
                });
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            if let Some(preview_key) = self.shared.open_preview_instance() {
                if self
                    .shared
                    .mutate_preview(preview_key, |p| p.insert_text(text))
                {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                return Some(Vec::new());
            }
            if self.shared.conflicts.has_pending()
                || self.shared.open_compare_instance().is_some()
                || self.active_delete_confirm_instance(view).is_some()
            {
                return Some(Vec::new());
            }
        }
        if !self.ensure_input_context_active(view) {
            return None;
        }
        self.shared.focused_input()?;
        self.shared
            .edit_focused_input(InputEditOp::Insert(text.to_string()));
        Some(vec![HostAction::NotifyPluginUi])
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        self.handle_paste(text, view)
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !view.settings_open && view.active_overlay.is_none() && view.active_popover.is_none() {
            if let Some(op_key) = self.shared.open_operation_dialog_instance() {
                let snap = self.shared.ensure_instance(op_key);
                if let Some(copied) = snap
                    .operation_dialog
                    .as_ref()
                    .and_then(SftpOperationDialog::copy_selection)
                {
                    return Some(copied);
                }
            }
            if let Some(preview_key) = self.shared.open_preview_instance() {
                let snap = self.shared.ensure_instance(preview_key);
                if let Some(draft) = snap
                    .preview
                    .as_ref()
                    .and_then(RemotePreviewState::text_draft)
                {
                    return Some(draft.to_string());
                }
            }
        }
        if !self.has_active_input_context(view) {
            return None;
        }
        self.shared.copy_focused_selection()
    }

    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        vec![TitlebarButtonDescriptor {
            id: "pawsh.sftp.toggle".to_string(),
            owner: self.id(),
            slot: TitlebarSlot::Right,
            label: SftpKey::DrawerTitle.key().to_string(),
            icon_path: Some(IconName::FolderSync.asset_path().to_string()),
        }]
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if slot != TitlebarSlot::Right || !self.shared.is_active() {
            return Vec::new();
        }
        let theme = view.theme.as_ref();
        let motion = view.effective_motion();
        let open = self.shared.is_drawer_open();
        let active_transfers = self.shared.transfers.active_count();
        let sink_click = Rc::clone(sink);
        let tip = view.msg(SftpKey::DrawerTitle);
        let shortcut = if cfg!(target_os = "macos") {
            "⌘⇧E"
        } else {
            "Ctrl+Alt+E"
        };

        let chrome = view.chrome_metrics();
        if active_transfers == 0 {
            let btn = div()
                .flex_shrink_0()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    IconButton::new(
                        "sftp-titlebar-toggle",
                        IconName::FolderSync,
                        &theme.components,
                    )
                    .variant(ButtonVariant::Ghost)
                    .box_size(chrome.titlebar_btn_box)
                    .icon_size(ICON_TOOLBAR)
                    .active(open)
                    .tooltip_with_shortcut(tip, shortcut)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        sink_click(ACTIONS.message(SftpUiMsg::ToggleDrawer), window, cx);
                    }),
                );
            return vec![btn.into_any_element()];
        }

        let fg = theme.accent;
        let bg = if open {
            theme.accent_subtle_bg
        } else {
            gpui_kit::transparent_black()
        };
        let hover_bg = theme.control_hover_bg;
        let active_bg = theme.control_active_bg;

        let comp_copy = theme.components;
        let pill_h = chrome.titlebar_pill_h;
        let btn = pawsh_ui::motion::with_hover_motion(
            "sftp-titlebar-toggle-hover",
            true,
            &motion,
            move |hover_t| {
                div()
                    .id("sftp-titlebar-toggle")
                    .h(ui_rem(pill_h))
                    .px(ui_rem(6.0))
                    .rounded(ui_rem(comp_copy.radius_sm))
                    .bg(pawsh_ui::motion::lerp_hsla(bg, hover_bg, hover_t))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(ui_rem(4.0))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .active(move |s| s.bg(active_bg))
                    .tooltip(TooltipView::for_shortcut(tip, shortcut, &comp_copy, motion))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(move |_, window, cx| {
                        sink_click(ACTIONS.message(SftpUiMsg::ToggleDrawer), window, cx);
                    })
                    .child(render_icon(IconName::FolderSync, ICON_TOOLBAR, fg).flex_shrink_0())
                    .child(
                        Badge::new(active_transfers.to_string(), &comp_copy)
                            .tone(Tone::Accent)
                            .size(ControlSize::Xs),
                    )
            },
        );

        vec![btn.into_any_element()]
    }

    fn render_right_drawer(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<SidebarRenderOutput> {
        if !self.shared.is_active() {
            self.drawer_presence.set_immediate(false);
            return None;
        }
        let target_open = self.shared.is_drawer_open();
        self.drawer_presence.sync_policy(view.motion);
        self.drawer_presence.set_open(target_open);
        let progress = self
            .drawer_presence
            .tick(window, view.motion, view.reduce_motion);
        if !self.drawer_presence.is_visible() {
            return None;
        }
        let is_animating = self.drawer_presence.is_animating();

        self.shared.sync_services(view.services);
        let active_sid = view.active_session.map(|s| s.id);
        self.shared
            .sync_bound_session_from_view(SftpInstanceKey::BoundDrawer, active_sid);
        if let Some(cursor) = view.active_cursor
            && !cursor.is_local
            && let Some(ref cwd) = cursor.cwd
        {
            self.shared.observe_prompt_cwd_hint(cursor.session_id, cwd);
        }

        let cached = self.cached_snapshot(SftpInstanceKey::BoundDrawer);
        let transfers = self.shared.transfers.snapshot();
        let history = self.shared.transfer_history.snapshot();
        let panel = TransferPanelView {
            transfers: &transfers,
            history: &history,
            expanded: self.shared.is_queue_expanded(),
            show_history: self.shared.is_queue_tab_history(),
        };
        let live_sessions = self.shared.live_ssh_sessions();
        let saved_profiles = self.shared.saved_profiles();
        let width_px = self.shared.config().drawer_width_px;
        let conflict_prompt = self
            .shared
            .conflicts
            .active_prompt_for(SftpInstanceKey::BoundDrawer);

        let element = view::render_drawer_cached(
            &cached,
            &panel,
            &live_sessions,
            &saved_profiles,
            conflict_prompt.as_ref(),
            width_px,
            progress,
            view,
            sink,
        );
        Some(SidebarRenderOutput {
            element,
            is_animating,
        })
    }

    fn render_workspace_view(
        &self,
        view_id: &str,
        bound_session: Option<SessionId>,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if !self.shared.is_active() || view_id != VIEW_ID_SFTP {
            return None;
        }
        self.shared.sync_services(view.services);
        let key = match bound_session {
            Some(sid) => SftpInstanceKey::BoundTab(sid),
            None => SftpInstanceKey::Standalone,
        };
        self.shared.sync_bound_session_from_view(key, bound_session);

        let cached = self.cached_snapshot(key);
        let transfers = self.shared.transfers.snapshot();
        let history = self.shared.transfer_history.snapshot();
        let panel = TransferPanelView {
            transfers: &transfers,
            history: &history,
            expanded: self.shared.is_queue_expanded(),
            show_history: self.shared.is_queue_tab_history(),
        };
        let live_sessions = self.shared.live_ssh_sessions();
        let saved_profiles = self.shared.saved_profiles();
        let conflict_prompt = self.shared.conflicts.active_prompt_for(key);

        Some(view::render_workspace_view_cached(
            &cached,
            &panel,
            &live_sessions,
            &saved_profiles,
            conflict_prompt.as_ref(),
            view,
            sink,
        ))
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_SFTP.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: SftpKey::SettingsTabLabel.key().to_string(),
            icon_path: Some(IconName::FolderSync.asset_path().to_string()),
            priority: 67,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        if !self.shared.is_active() {
            return Vec::new();
        }
        vec![
            SettingsSearchItem::new(TAB_SFTP, SftpKey::SettingsTimeoutTitle.key())
                .with_section(SftpKey::SettingsSectionConnection.key())
                .with_description(SftpKey::SettingsTimeoutSubtitle.key())
                .with_keywords(["sftp", "timeout", "request", "hang"]),
            SettingsSearchItem::new(TAB_SFTP, SftpKey::SettingsParallelTitle.key())
                .with_section(SftpKey::SettingsSectionBehavior.key())
                .with_description(SftpKey::SettingsParallelSubtitle.key())
                .with_keywords(["sftp", "parallel", "concurrent", "transfers", "queue"]),
            SettingsSearchItem::new(TAB_SFTP, SftpKey::SettingsConflictTitle.key())
                .with_section(SftpKey::SettingsSectionBehavior.key())
                .with_description(SftpKey::SettingsConflictSubtitle.key())
                .with_keywords(["sftp", "conflict", "overwrite", "rename"]),
            SettingsSearchItem::new(TAB_SFTP, SftpKey::SettingsFollowSshTitle.key())
                .with_section(SftpKey::SettingsSectionBehavior.key())
                .with_description(SftpKey::SettingsFollowSshSubtitle.key()),
            SettingsSearchItem::new(TAB_SFTP, SftpKey::SettingsFollowCwdTitle.key())
                .with_section(SftpKey::SettingsSectionBehavior.key())
                .with_description(SftpKey::SettingsFollowCwdSubtitle.key()),
            SettingsSearchItem::new(TAB_SFTP, SftpKey::SettingsShowHiddenTitle.key())
                .with_section(SftpKey::SettingsSectionBehavior.key())
                .with_description(SftpKey::SettingsShowHiddenSubtitle.key()),
            SettingsSearchItem::new(TAB_SFTP, SftpKey::SettingsAutoUploadTitle.key())
                .with_section(SftpKey::SettingsSectionBehavior.key())
                .with_description(SftpKey::SettingsAutoUploadSubtitle.key()),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if !self.shared.is_active() || tab_id != TAB_SFTP {
            return None;
        }
        let cfg = self.shared.config();
        Some(settings_tab::render_settings_tab(&cfg, view, sink))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;
    use pawsh_core::Locale;
    use pawsh_plugin_api::PluginHost;
    use pawsh_ssh::{
        SftpDirEntry, SftpFileKind, SftpMetadata, SshSessionRegistry, TransferProgress,
    };
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::time::Duration;

    #[test]
    fn i18n_en_and_zh_cn_bundles_have_exact_key_parity() {
        pawsh_core::assert_catalog_valid!(SftpKey);
        pawsh_core::assert_catalog_valid!(SftpCmdKey);

        let en_entries = SFTP_BUNDLE_EN.collect_entries();
        let zh_entries = SFTP_BUNDLE_ZH_CN.collect_entries();
        let en_keys: HashSet<&str> = en_entries.iter().map(|(k, _)| k.as_str()).collect();
        let zh_keys: HashSet<&str> = zh_entries.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(en_keys.len(), en_entries.len());
        assert_eq!(zh_keys.len(), zh_entries.len());
        assert_eq!(en_keys, zh_keys);
        for (_, v) in en_entries.iter().chain(zh_entries.iter()) {
            assert_ne!(v.trim(), "");
        }

        let cmd_en_entries = SFTP_CMD_BUNDLE_EN.collect_entries();
        let cmd_zh_entries = SFTP_CMD_BUNDLE_ZH_CN.collect_entries();
        let cmd_en: HashSet<&str> = cmd_en_entries.iter().map(|(k, _)| k.as_str()).collect();
        let cmd_zh: HashSet<&str> = cmd_zh_entries.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(cmd_en, cmd_zh);
        assert!(cmd_en.contains("cmd.category.sftp"));
        assert!(!cmd_en.contains("cmd.category.SFTP"));
    }

    #[test]
    fn ui_plugin_declares_filtered_events_input_gating_and_shared_ssh_profiles() {
        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        shared.activate(None, None);
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));

        assert_eq!(
            ui.subscribed_events(),
            HookFlags::ON_SESSION_OPENED
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_STATE_CHANGED
                | HookFlags::ON_ACTIVE_TAB_CHANGED
                | HookFlags::ON_ACTIVE_PANE_CHANGED
                | HookFlags::ON_CWD_CHANGED
                | HookFlags::ON_COMMAND_FINISHED
                | HookFlags::ON_COMMAND_BLOCK
                | HookFlags::ON_LOCALE_CHANGED
        );

        // Shared `RwLock<Vec<SshProfile>>` service is preferred over disk `~/.ssh/config` fallback.
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let injected = Arc::new(parking_lot::RwLock::new(vec![pawsh_ssh::SshProfile::new(
            "shared-host",
            "10.0.0.42",
            "ops",
        )]));
        services.register(PluginId::from("pawsh.ssh"), Arc::clone(&injected));
        shared.sync_services(&services);
        let profiles = shared.saved_profiles();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].name, "shared-host");

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_locale(Locale::En).snapshot();
        let terminal_settings = pawsh_config::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let motion = MotionPolicy::instant();
        let make_view = |settings_open: bool| WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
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
            viewport_size: gpui_kit::size(px(1200.0), px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        // Idle -> wants_input returns false.
        assert!(!ui.wants_input(&make_view(false)));

        // Focused drawer input only wants input when drawer is open and settings are closed.
        shared.focus_input(
            SftpInstanceKey::BoundDrawer,
            &SftpActiveInput::SearchFilter,
            String::new(),
        );
        assert!(!ui.wants_input(&make_view(false)));
        shared.set_drawer_open(true);
        assert!(ui.wants_input(&make_view(false)));
        assert!(!ui.wants_input(&make_view(true)));
        shared.cancel_input(SftpInstanceKey::BoundDrawer);
        assert!(!ui.wants_input(&make_view(false)));

        // Pending conflict prompt wakes wants_input.
        let src = pawsh_ssh::ConflictTargetInfo::new(10, None);
        let (_cid, _rx) = shared.conflicts.request_decision(
            SftpInstanceKey::BoundDrawer,
            TransferDirection::Upload,
            "a.txt",
            "/local/a.txt",
            "/remote/a.txt",
            src,
            src,
        );
        assert!(ui.wants_input(&make_view(false)));
        shared.conflicts.cancel_all();
        assert!(!ui.wants_input(&make_view(false)));
    }

    #[tokio::test]
    async fn notify_wakes_immediately_on_revision_bump() {
        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        shared.activate(None, None);
        let notify = shared.notify_handle();

        let mut waiter = std::pin::pin!(notify.notified());
        waiter.as_mut().enable();
        shared.bump_revision();
        tokio::time::timeout(Duration::from_millis(200), waiter)
            .await
            .expect("bump_revision must wake notify waiter");
    }

    #[test]
    fn remote_paths_permissions_and_quick_connect_helpers_work_accurately() {
        assert_eq!(normalize_remote_path(""), "/");
        assert_eq!(normalize_remote_path("/var//log/../www/"), "/var/www");
        assert_eq!(remote_parent_path("/var/www/app"), "/var/www");
        assert_eq!(remote_parent_path("/var"), "/");
        assert_eq!(remote_parent_path("/"), "/");

        let crumbs = remote_breadcrumbs("/srv/app/logs");
        assert_eq!(
            crumbs,
            vec![
                ("/".into(), "/".into()),
                ("srv".into(), "/srv".into()),
                ("app".into(), "/srv/app".into()),
                ("logs".into(), "/srv/app/logs".into()),
            ]
        );

        assert_eq!(format_permissions_rwx(0o755), "rwxr-xr-x");
        assert_eq!(format_permissions_rwx(0o600), "rw-------");
        assert_eq!(format_permissions_octal(0o644), "0644");
        assert_eq!(parse_octal_mode("755"), Some(0o755));
        assert_eq!(parse_octal_mode("0o0644"), Some(0o644));
        assert_eq!(parse_octal_mode("999"), None);
        assert_eq!(parse_octal_mode(""), None);

        assert_eq!(pawsh_core::format_bytes(512), "512 B");
        assert_eq!(pawsh_core::format_bytes(2_048), "2.0 KB");
        assert_eq!(pawsh_core::format_bytes(5 * 1024 * 1024), "5.0 MB");

        let p1 = parse_quick_connect_target("deploy@prod.example.com:2222").unwrap();
        assert_eq!(p1.username, "deploy");
        assert_eq!(p1.host, "prod.example.com");
        assert_eq!(p1.port, 2222);

        let p2 = parse_quick_connect_target("sftp://ops@[::1]:2200").unwrap();
        assert_eq!(p2.username, "ops");
        assert_eq!(p2.host, "::1");
        assert_eq!(p2.port, 2200);

        parse_quick_connect_target("").unwrap_err();
        parse_quick_connect_target("user@host:0").unwrap_err();
    }

    #[test]
    fn transfer_queue_tracks_progress_cancellation_and_clear_finished() {
        let q = TransferQueue::new();
        let (id1, tok1) = q.enqueue(
            TransferDirection::Upload,
            "archive.tar.gz",
            PathBuf::from("/tmp/archive.tar.gz"),
            "/srv/archive.tar.gz",
            1000,
        );
        let (id2, tok2) = q.enqueue(
            TransferDirection::Download,
            "db.sql",
            PathBuf::from("/tmp/db.sql"),
            "/srv/db.sql",
            2000,
        );
        assert_eq!(q.active_count(), 2);

        q.update_progress(
            id1,
            &TransferProgress {
                bytes_transferred: 500,
                total_bytes: 1000,
                current_item: "archive.tar.gz".into(),
                items_completed: 0,
                items_total: 1,
            },
        );
        let snap = q.snapshot();
        let item1 = snap.iter().find(|i| i.id == id1).unwrap();
        assert!((item1.fraction() - 0.5).abs() < 1e-4);

        assert!(q.cancel(id1));
        assert!(tok1.is_cancelled());
        assert!(!tok2.is_cancelled());
        assert_eq!(q.active_count(), 1);

        q.mark_completed(id2, 2000);
        assert_eq!(q.active_count(), 0);

        q.clear_finished();
        assert!(q.is_empty());
    }

    #[test]
    fn dual_bound_and_standalone_instances_stay_isolated_and_sort_accurately() {
        let reg = Arc::new(SshSessionRegistry::new());
        let shared = Arc::new(SftpSharedState::with_session_registry(reg));
        let sid = SessionId::new();

        let k_drawer = SftpInstanceKey::BoundDrawer;
        let k_tab = SftpInstanceKey::BoundTab(sid);
        let k_standalone = SftpInstanceKey::Standalone;

        let _ = shared.ensure_instance(k_drawer);
        let _ = shared.ensure_instance(k_tab);
        let _ = shared.ensure_instance(k_standalone);

        shared.focus_input(
            k_standalone,
            &SftpActiveInput::QuickConnect,
            "alice@box".to_string(),
        );
        assert_eq!(
            shared.focused_input(),
            Some((k_standalone, SftpActiveInput::QuickConnect))
        );
        shared.edit_focused_input(InputEditOp::Insert(":2222".into()));
        let standalone_snap = shared.ensure_instance(k_standalone);
        assert_eq!(standalone_snap.quick_connect_draft, "alice@box:2222");
        assert_eq!(shared.ensure_instance(k_drawer).quick_connect_draft, "");

        // Sorting & hidden filtering check on SftpInstanceSnapshot
        let mut snap = shared.ensure_instance(k_tab);
        snap.show_hidden = false;
        snap.sort_column = SortColumn::Size;
        snap.sort_ascending = false;
        snap.remote_entries = vec![
            SftpDirEntry {
                name: ".env".into(),
                path: "/.env".into(),
                longname: String::new(),
                metadata: SftpMetadata {
                    kind: SftpFileKind::File,
                    size: 9999,
                    permissions: 0o600,
                    uid: None,
                    gid: None,
                    mtime: None,
                    atime: None,
                },
            },
            SftpDirEntry {
                name: "small.txt".into(),
                path: "/small.txt".into(),
                longname: String::new(),
                metadata: SftpMetadata {
                    kind: SftpFileKind::File,
                    size: 10,
                    permissions: 0o644,
                    uid: None,
                    gid: None,
                    mtime: None,
                    atime: None,
                },
            },
            SftpDirEntry {
                name: "big.bin".into(),
                path: "/big.bin".into(),
                longname: String::new(),
                metadata: SftpMetadata {
                    kind: SftpFileKind::File,
                    size: 500,
                    permissions: 0o644,
                    uid: None,
                    gid: None,
                    mtime: None,
                    atime: None,
                },
            },
            SftpDirEntry {
                name: "dir".into(),
                path: "/dir".into(),
                longname: String::new(),
                metadata: SftpMetadata {
                    kind: SftpFileKind::Directory,
                    size: 0,
                    permissions: 0o755,
                    uid: None,
                    gid: None,
                    mtime: None,
                    atime: None,
                },
            },
        ];

        let visible: Vec<&str> = snap
            .visible_remote_entries()
            .into_iter()
            .map(|e| e.name.as_str())
            .collect();
        // Directories always first, hidden filtered out, files sorted descending by size.
        assert_eq!(visible, vec!["dir", "big.bin", "small.txt"]);
    }

    #[test]
    fn lifecycle_registers_commands_translations_and_dispatches_bound_and_standalone_views() {
        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        let domain = SftpPlugin::with_shared(Arc::clone(&shared));
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));

        let mut host = PluginHost::new();
        let id = host.register(Box::new(domain)).unwrap();
        assert_eq!(id.as_str(), PLUGIN_ID);

        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );
        assert!(host.is_active(&id));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_DRAWER))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_TAB))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_WINDOW))
                .is_some()
        );

        assert_eq!(host.i18n().t("sftp.title"), "SFTP Files");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("sftp.title"), "SFTP 文件");

        let sid = SessionId::new();
        let tab_actions = ui.dispatch_command(&CommandId::from(CMD_OPEN_TAB), Some(sid));
        assert!(matches!(
            tab_actions.first(),
            Some(HostAction::OpenPluginTab {
                view_id,
                bound_session: Some(bound),
                ..
            }) if view_id == VIEW_ID_SFTP && *bound == sid
        ));

        let win_actions = ui.dispatch_command(&CommandId::from(CMD_OPEN_WINDOW), None);
        assert!(matches!(
            win_actions.first(),
            Some(HostAction::OpenPluginWindow {
                view_id,
                bound_session: None,
                width,
                height,
                ..
            }) if view_id == VIEW_ID_SFTP
                && (*width - 1080.0).abs() < f32::EPSILON
                && (*height - 700.0).abs() < f32::EPSILON
        ));

        let cfg = SftpConfig {
            show_hidden: true,
            follow_active_ssh: false,
            follow_terminal_cwd: false,
            drawer_width_px: 440,
            default_local_dir: None,
            sort_column: SortColumn::Modified,
            sort_ascending: false,
            conflict_policy: TransferConflictPolicy::Rename,
            external_editor: Some("code --wait".to_string()),
            auto_upload_edited_files: false,
            remote_edit_poll_interval_ms: 2500,
            request_timeout_secs: 45,
            max_parallel_transfers: 4,
            bookmarks: HashMap::new(),
        };
        assert_eq!(SftpConfig::from_toml(Some(&cfg.to_toml())), cfg);

        host.deactivate_plugin(&id).unwrap();
        assert_eq!(host.commands().all(), []);
        assert!(host.hook_mask().is_empty());
    }

    #[tokio::test]
    async fn async_local_directory_refresh_populates_entries_without_blocking() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("pawsh-sftp-local-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("hello.txt"), b"hello sftp").unwrap();

        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        shared.navigate_local(SftpInstanceKey::Standalone, dir.clone());

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut names = Vec::new();
        while tokio::time::Instant::now() < deadline {
            let snap = shared.ensure_instance(SftpInstanceKey::Standalone);
            if !snap.local_loading && !snap.local_entries.is_empty() {
                names = snap
                    .visible_local_entries()
                    .into_iter()
                    .map(|e| e.name.clone())
                    .collect();
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(names, vec!["sub".to_string(), "hello.txt".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ui_messages_toggle_follow_hidden_sort_and_search_filter() {
        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let key = SftpInstanceKey::BoundDrawer;

        let actions = ui.process_message(SftpUiMsg::ToggleFollowActiveSsh(key));
        assert!(!shared.ensure_instance(key).follow_active_ssh);
        assert!(matches!(
            actions.first(),
            Some(HostAction::SavePluginConfig { .. })
        ));

        let _ = ui.process_message(SftpUiMsg::ToggleShowHidden(key));
        assert!(shared.ensure_instance(key).show_hidden);

        let _ = ui.process_message(SftpUiMsg::SetSort(key, SortColumn::Size));
        assert_eq!(shared.ensure_instance(key).sort_column, SortColumn::Size);
        assert!(shared.ensure_instance(key).sort_ascending);
        let _ = ui.process_message(SftpUiMsg::SetSort(key, SortColumn::Size));
        assert!(!shared.ensure_instance(key).sort_ascending);

        let _ = ui.process_message(SftpUiMsg::FocusInput {
            key,
            input: SftpActiveInput::SearchFilter,
            initial: String::new(),
        });
        shared.edit_focused_input(InputEditOp::Insert("nginx".into()));
        assert_eq!(shared.ensure_instance(key).search_query, "nginx");
        let _ = ui.process_message(SftpUiMsg::SubmitInput(key));
        assert!(shared.focused_input().is_none());
    }

    #[test]
    fn bound_disconnect_and_error_suppress_auto_reattach_and_unsafe_download_rejected() {
        let reg = Arc::new(SshSessionRegistry::new());
        let sid = SessionId::new();
        let profile = pawsh_ssh::SshProfile::new("prod", "10.0.0.1", "ops");
        let live = pawsh_ssh::LiveSshSession::new_detached(sid, Arc::new(profile));
        reg.register(live);

        let shared = Arc::new(SftpSharedState::with_session_registry(reg));
        let key = SftpInstanceKey::BoundTab(sid);
        let _ = shared.ensure_instance(key);
        assert!(shared.needs_bound_attach(key, sid));

        // Explicit disconnect sets suppression so sync_bound_session_from_view does not auto-reattach.
        shared.disconnect_instance(key);
        assert!(!shared.needs_bound_attach(key, sid));
        let rev_after_disconnect = shared.revision();
        shared.sync_bound_session_from_view(key, Some(sid));
        assert_eq!(shared.revision(), rev_after_disconnect);
        assert_eq!(
            shared.ensure_instance(key).connection,
            SftpConnectionState::Disconnected
        );

        // Switching to a different SSH session re-allows attachment cleanly.
        let sid_other = SessionId::new();
        assert!(shared.needs_bound_attach(key, sid_other));

        // Error state on a bound session suppresses infinite retry storms for that same session.
        shared.set_bound_error_for_test(key, sid, "subsystem denied");
        assert!(!shared.needs_bound_attach(key, sid));
        assert!(shared.needs_bound_attach(key, sid_other));

        // Malicious entry name with path traversal is rejected before queuing any download.
        let evil_entry = SftpDirEntry {
            name: "../pwned".to_string(),
            path: "/tmp/../pwned".to_string(),
            longname: "-rw-r--r-- 1 ops ops 10 Jan 1 00:00 ../pwned".to_string(),
            metadata: SftpMetadata {
                kind: SftpFileKind::File,
                size: 10,
                permissions: 0o644,
                uid: None,
                gid: None,
                mtime: None,
                atime: None,
            },
        };
        shared.spawn_download(key, evil_entry);
        assert!(shared.transfers.snapshot().is_empty());
        let banner = shared
            .ensure_instance(key)
            .status_banner
            .expect("unsafe entry name must surface an error banner");
        assert!(banner.0);
        assert!(banner.1.contains("unsafe SFTP entry"));

        // Ctrl+V / Cmd+V must NOT be swallowed by `process_key_down` so `PasteClipboard` -> `handle_paste` runs.
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let _ = ui.process_message(SftpUiMsg::FocusInput {
            key: SftpInstanceKey::Standalone,
            input: SftpActiveInput::QuickConnect,
            initial: String::new(),
        });
        let ctrl_v = Keystroke::parse("ctrl-v").unwrap();
        assert!(ui.process_key_down(&ctrl_v).is_none());
        let cmd_v = Keystroke::parse("cmd-v").unwrap();
        assert!(ui.process_key_down(&cmd_v).is_none());
        // Ctrl+U still clears the focused input.
        shared.edit_focused_input(InputEditOp::Insert("ops@prod".into()));
        let ctrl_u = Keystroke::parse("ctrl-u").unwrap();
        assert!(ui.process_key_down(&ctrl_u).is_some());
        assert_eq!(
            shared
                .ensure_instance(SftpInstanceKey::Standalone)
                .quick_connect_draft,
            ""
        );
    }

    #[test]
    fn drawer_presence_animates_under_ultra_and_snaps_under_low_end_and_off() {
        use std::time::Instant;

        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        let mut ui = SftpUiPlugin::with_shared(Arc::clone(&shared));

        // Ultra policy: opening and closing transitions report `is_animating() == true`
        // (deferring terminal SIGWINCH) and settle cleanly.
        let ultra = MotionPolicy::ultra();
        let t0 = Instant::now();
        ui.drawer_presence_mut().sync_policy(&ultra);
        ui.drawer_presence_mut().set_open_at(true, t0);
        assert!(ui.drawer_presence_mut().is_animating());
        assert!(ui.drawer_presence_mut().is_visible());

        ui.drawer_presence_mut()
            .advance_to(t0 + Duration::from_millis(60));
        assert!(ui.drawer_presence_mut().value() > 0.05);
        assert!(ui.drawer_presence_mut().is_animating());

        // Settle open
        let mut t = t0 + Duration::from_millis(60);
        for _ in 0..80 {
            t += Duration::from_millis(16);
            ui.drawer_presence_mut().advance_to(t);
            if !ui.drawer_presence_mut().is_animating() {
                break;
            }
        }
        assert!(!ui.drawer_presence_mut().is_animating());
        assert!((ui.drawer_presence_mut().value() - 1.0).abs() < 1e-3);

        // Close transition stays visible while exiting so DrawerContainer animates out.
        ui.drawer_presence_mut().set_open_at(false, t);
        assert!(ui.drawer_presence_mut().is_animating());
        assert!(ui.drawer_presence_mut().is_visible());

        for _ in 0..80 {
            t += Duration::from_millis(16);
            ui.drawer_presence_mut().advance_to(t);
            if !ui.drawer_presence_mut().is_animating() {
                break;
            }
        }
        assert!(!ui.drawer_presence_mut().is_visible());
        assert!(!ui.drawer_presence_mut().is_animating());

        // Low-End & Off: panel_animations disabled -> instant snap, zero animating frames.
        for policy in [MotionPolicy::low_end(), MotionPolicy::instant()] {
            ui.drawer_presence_mut().sync_policy(&policy);
            ui.drawer_presence_mut().set_open_at(true, t);
            assert!(!ui.drawer_presence_mut().is_animating());
            assert_eq!(ui.drawer_presence_mut().value(), 1.0);
            ui.drawer_presence_mut().set_open_at(false, t);
            assert!(!ui.drawer_presence_mut().is_animating());
            assert!(!ui.drawer_presence_mut().is_visible());
        }
    }

    #[test]
    fn active_input_supports_selection_copy_and_caret_replace() {
        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let key = SftpInstanceKey::Standalone;

        let _ = ui.process_message(SftpUiMsg::FocusInput {
            key,
            input: SftpActiveInput::RemotePath,
            initial: "/var/log/nginx".into(),
        });
        let _ = ui.process_message(SftpUiMsg::SetInputSelection {
            key,
            anchor: Some(5),
            cursor: 8,
        });
        assert_eq!(shared.copy_focused_selection().as_deref(), Some("log"));

        shared.edit_focused_input(InputEditOp::Insert("www".into()));
        let snap = shared.ensure_instance(key);
        assert_eq!(snap.input_buffer, "/var/www/nginx");
        assert_eq!(snap.input_edit.text(), "/var/www/nginx");
        assert_eq!(snap.input_edit.cursor(), 8);
    }

    #[test]
    fn p0_2_shortcut_uses_ctrl_alt_e_and_subscribes_cwd_hook() {
        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        let domain = SftpPlugin::with_shared(shared);

        let mut host = PluginHost::new();
        let id = host.register(Box::new(domain)).unwrap();
        host.activate_configured(
            &pawsh_plugin_api::PluginsConfig::default(),
            &PathBuf::from("/tmp"),
        );

        let cmd = host
            .commands()
            .get(&CommandId::from(CMD_TOGGLE_DRAWER))
            .expect("sftp.toggle_drawer command registered");
        let kb = cmd.keybindings.first().expect("default keybinding present");
        assert_eq!(kb.macos, Some("cmd-shift-e"));
        assert_eq!(kb.other, Some("ctrl-alt-e"));
        assert_eq!(cmd.shortcut_hint_macos.as_deref(), Some("⌘⇧E"));
        assert_eq!(cmd.shortcut_hint_other.as_deref(), Some("Ctrl+Alt+E"));
        assert!(host.hook_mask().is_active(HookFlags::ON_CWD_CHANGED));
        host.deactivate_plugin(&id).unwrap();
    }

    #[test]
    fn follow_terminal_cwd_navigates_and_guards_redundant_fetches() {
        let reg = Arc::new(SshSessionRegistry::new());
        let shared = Arc::new(SftpSharedState::with_session_registry(reg));
        let mut domain = SftpPlugin::with_shared(Arc::clone(&shared));
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let sid = SessionId::new();
        let key = SftpInstanceKey::BoundDrawer;

        shared.set_bound_connected_for_test(key, sid, "ops@prod.example.com", "/home/ops");

        // OSC 7 CWD update navigates the connected bound drawer.
        let update1 =
            pawsh_plugin_api::SessionCwdUpdate::parse_osc7(sid, None, "file://prod/srv/app")
                .unwrap();
        let actions1 = domain.on_host_event(&HostEvent::SessionCwdUpdated(update1.clone()));
        assert!(!actions1.is_empty());
        assert_eq!(shared.ensure_instance(key).remote_dir, "/srv/app");

        // Identical OSC 7 CWD update is guarded against redundant fetches.
        let rev_before = shared.revision();
        let actions_dup = domain.on_host_event(&HostEvent::SessionCwdUpdated(update1));
        assert!(actions_dup.is_empty());
        assert_eq!(shared.revision(), rev_before);

        // Local Windows drive CWD does not pollute POSIX remote path.
        assert!(!shared.handle_session_cwd_updated(sid, "C:/Users/dev"));
        assert_eq!(shared.ensure_instance(key).remote_dir, "/srv/app");

        // Disabling Follow Terminal CWD records CWD without navigating.
        let toggle_off = ui.process_message(SftpUiMsg::ToggleFollowTerminalCwd(key));
        assert!(matches!(
            toggle_off.first(),
            Some(HostAction::SavePluginConfig { .. })
        ));
        assert!(!shared.ensure_instance(key).follow_terminal_cwd);

        let update2 =
            pawsh_plugin_api::SessionCwdUpdate::parse_osc7(sid, None, "file://prod/var/log")
                .unwrap();
        assert!(
            domain
                .on_host_event(&HostEvent::SessionCwdUpdated(update2))
                .is_empty()
        );
        assert_eq!(shared.ensure_instance(key).remote_dir, "/srv/app");
        assert_eq!(shared.tracked_session_cwd(sid).as_deref(), Some("/var/log"));

        // Re-enabling Follow Terminal CWD immediately catches up to tracked `/var/log`.
        let _ = ui.process_message(SftpUiMsg::ToggleFollowTerminalCwd(key));
        assert!(shared.ensure_instance(key).follow_terminal_cwd);
        assert_eq!(shared.ensure_instance(key).remote_dir, "/var/log");
    }

    #[tokio::test]
    async fn conflict_broker_resolves_single_apply_to_all_and_cancel() {
        use pawsh_ssh::{ConflictTargetInfo, TransferConflictPolicy};

        let broker = ConflictBroker::new();
        let k_drawer = SftpInstanceKey::BoundDrawer;
        let k_standalone = SftpInstanceKey::Standalone;
        let src = ConflictTargetInfo::new(500, Some(2000));
        let dst = ConflictTargetInfo::new(400, Some(1000));

        let (id1, rx1) = broker.request_decision(
            k_drawer,
            TransferDirection::Upload,
            "a.txt",
            "/local/a.txt",
            "/remote/a.txt",
            src,
            dst,
        );
        let (id2, rx2) = broker.request_decision(
            k_drawer,
            TransferDirection::Upload,
            "b.txt",
            "/local/b.txt",
            "/remote/b.txt",
            src,
            dst,
        );
        let (_id3, rx3) = broker.request_decision(
            k_drawer,
            TransferDirection::Upload,
            "c.txt",
            "/local/c.txt",
            "/remote/c.txt",
            src,
            dst,
        );
        let (id_other, rx_other) = broker.request_decision(
            k_standalone,
            TransferDirection::Download,
            "d.txt",
            "/remote/d.txt",
            "/local/d.txt",
            src,
            dst,
        );
        assert_eq!(broker.pending_count(), 4);

        // Resolve first prompt without apply-to-all.
        broker.resolve(
            id1,
            ConflictResolution::Apply(TransferConflictPolicy::Rename),
        );
        assert_eq!(
            rx1.await.unwrap(),
            ConflictResolution::Apply(TransferConflictPolicy::Rename)
        );
        assert_eq!(broker.batch_override(k_drawer), None);
        assert_eq!(broker.pending_count(), 3);

        // Toggle apply-to-all on second prompt and choose OverwriteIfNewer -> resolves id2 & id3.
        assert_eq!(broker.toggle_apply_to_all(id2), Some(true));
        broker.resolve(
            id2,
            ConflictResolution::Apply(TransferConflictPolicy::OverwriteIfNewer),
        );
        assert_eq!(
            rx2.await.unwrap(),
            ConflictResolution::Apply(TransferConflictPolicy::OverwriteIfNewer)
        );
        assert_eq!(
            rx3.await.unwrap(),
            ConflictResolution::Apply(TransferConflictPolicy::OverwriteIfNewer)
        );
        assert_eq!(
            broker.batch_override(k_drawer),
            Some(TransferConflictPolicy::OverwriteIfNewer)
        );
        // Standalone prompt stays queued independently.
        assert_eq!(broker.pending_count(), 1);
        assert_eq!(broker.active_prompt_for(k_standalone).unwrap().id, id_other);

        // Subsequent drawer request auto-resolves immediately via batch override.
        let (_id4, rx4) = broker.request_decision(
            k_drawer,
            TransferDirection::Upload,
            "e.txt",
            "/local/e.txt",
            "/remote/e.txt",
            src,
            dst,
        );
        assert_eq!(
            rx4.await.unwrap(),
            ConflictResolution::Apply(TransferConflictPolicy::OverwriteIfNewer)
        );
        assert_eq!(broker.pending_count(), 1);

        // Clearing batch override restores default Ask policy; cancelling standalone resolves Cancel.
        broker.clear_batch_override(k_drawer);
        assert_eq!(
            broker.effective_policy(k_drawer, TransferConflictPolicy::Ask),
            TransferConflictPolicy::Ask
        );
        broker.cancel_for_instance(k_standalone);
        assert_eq!(rx_other.await.unwrap(), ConflictResolution::Cancel);
        assert_eq!(broker.pending_count(), 0);
    }

    #[test]
    fn bookmarks_persist_per_host_and_roundtrip_toml() {
        let reg = Arc::new(SshSessionRegistry::new());
        let shared = Arc::new(SftpSharedState::with_session_registry(reg));
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let sid_a = SessionId::new();
        let sid_b = SessionId::new();
        let key_a = SftpInstanceKey::BoundTab(sid_a);
        let key_b = SftpInstanceKey::BoundTab(sid_b);

        shared.set_bound_connected_for_test(key_a, sid_a, "ops@host-a", "/var/www/app");
        shared.set_bound_connected_for_test(key_b, sid_b, "ops@host-b", "/etc/nginx");

        // Pin current dir on host A.
        let actions = ui.process_message(SftpUiMsg::TogglePinCurrentDir(key_a));
        assert!(matches!(
            actions.first(),
            Some(HostAction::SavePluginConfig { .. })
        ));
        let snap_a = shared.ensure_instance(key_a);
        assert_eq!(snap_a.bookmarks.len(), 1);
        assert_eq!(snap_a.bookmarks[0].label, "app");
        assert_eq!(snap_a.bookmarks[0].path, "/var/www/app");
        assert_eq!(shared.ensure_instance(key_b).bookmarks.len(), 0);

        // Rename bookmark on host A.
        let bm_id = snap_a.bookmarks[0].id.clone();
        let _ = ui.process_message(SftpUiMsg::RenameBookmark {
            key: key_a,
            bookmark_id: bm_id.clone(),
            new_label: "Web Root".to_string(),
        });
        assert_eq!(shared.ensure_instance(key_a).bookmarks[0].label, "Web Root");

        // TOML roundtrip preserves per-host bookmarks.
        let cfg = shared.config();
        let rt = SftpConfig::from_toml(Some(&cfg.to_toml()));
        assert_eq!(rt.bookmarks, cfg.bookmarks);

        // Unpin removes bookmark cleanly.
        let _ = ui.process_message(SftpUiMsg::RemoveBookmark {
            key: key_a,
            bookmark_id: bm_id,
        });
        assert_eq!(shared.ensure_instance(key_a).bookmarks.len(), 0);
    }

    #[test]
    fn preview_quick_edit_dirty_indicator_keyboard_and_editor_command_parser() {
        assert_eq!(
            classify_preview_extension("nginx.conf"),
            PreviewFileHint::Text("Config")
        );
        assert_eq!(
            classify_preview_extension("diagram.PNG"),
            PreviewFileHint::Image("PNG")
        );
        assert_eq!(
            classify_preview_extension("Dockerfile"),
            PreviewFileHint::Text("Config")
        );
        assert!(is_probably_binary(b"ELF\x00binary"));
        assert!(!is_probably_binary(b"hello utf8\nworld"));

        assert_eq!(
            parse_editor_command("code --wait"),
            Some(("code".to_string(), vec!["--wait".to_string()]))
        );
        assert_eq!(
            parse_editor_command(r#""C:\Program Files\VS Code\Code.exe" -w"#),
            Some((
                r"C:\Program Files\VS Code\Code.exe".to_string(),
                vec!["-w".to_string()]
            ))
        );
        assert_eq!(parse_editor_command("   "), None);

        let mut prev =
            RemotePreviewState::loading("/etc/app.conf".into(), "app.conf".into(), 5, 0o644, None);
        prev.kind = PreviewContentKind::Text {
            language: "Config".into(),
            original: "port=80".into(),
            draft: "port=80".into(),
            editing: false,
            cursor: 7,
        };
        assert!(!prev.is_dirty());
        assert!(!prev.insert_text("80")); // Read-only ignores edits
        assert!(prev.toggle_editing());
        assert!(prev.insert_text("80"));
        assert_eq!(prev.text_draft(), Some("port=8080"));
        assert!(prev.is_dirty());
        assert!(prev.backspace());
        assert_eq!(prev.text_draft(), Some("port=808"));
        prev.revert_changes();
        assert!(!prev.is_dirty());
        assert_eq!(prev.text_draft(), Some("port=80"));
        assert!(prev.insert_text("\nhost=0.0.0.0"));
        prev.mark_saved(20);
        assert!(!prev.is_dirty());
        assert_eq!(prev.size_bytes, 20);
    }

    #[test]
    fn transfer_queue_resumable_skipped_drag_out_and_remote_search_controls() {
        let q = TransferQueue::new();
        let (id, tok) = q.enqueue_for_instance(
            SftpInstanceKey::BoundDrawer,
            TransferDirection::Download,
            "dump.sql",
            PathBuf::from("/tmp/dump.sql"),
            "/srv/dump.sql",
            false,
            10_000,
        );
        q.update_progress(
            id,
            &TransferProgress {
                bytes_transferred: 4_000,
                total_bytes: 10_000,
                current_item: "dump.sql".into(),
                items_completed: 0,
                items_total: 1,
            },
        );
        assert!(q.cancel(id));
        assert!(tok.is_cancelled());
        let item = q.get(id).unwrap();
        assert!(item.can_resume());

        let (resumed_item, new_tok) = q.prepare_resume(id).expect("cancelled item is resumable");
        assert!(!new_tok.is_cancelled());
        assert_eq!(resumed_item.status, TransferStatus::Queued);
        q.set_resumed_from_offset(id, 4_000);
        assert_eq!(q.get(id).unwrap().resumed_from_offset, 4_000);
        q.mark_skipped(id);
        assert_eq!(q.get(id).unwrap().status, TransferStatus::Skipped);
        assert!(!q.get(id).unwrap().can_resume());

        // Remote search mode cycling & Drag-out state tracking.
        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let key = SftpInstanceKey::Standalone;

        let _ = ui.process_message(SftpUiMsg::ToggleRemoteSearch(key));
        assert!(shared.ensure_instance(key).remote_search.open);
        assert_eq!(
            shared.ensure_instance(key).remote_search.mode,
            SearchPatternMode::Substring
        );
        let _ = ui.process_message(SftpUiMsg::CycleRemoteSearchMode(key));
        assert_eq!(
            shared.ensure_instance(key).remote_search.mode,
            SearchPatternMode::Glob
        );
        let _ = ui.process_message(SftpUiMsg::CycleRemoteSearchMode(key));
        assert_eq!(
            shared.ensure_instance(key).remote_search.mode,
            SearchPatternMode::Regex
        );

        let entry = SftpDirEntry {
            name: "app.log".into(),
            path: "/var/log/app.log".into(),
            longname: String::new(),
            metadata: SftpMetadata {
                kind: SftpFileKind::File,
                size: 128,
                permissions: 0o644,
                uid: None,
                gid: None,
                mtime: None,
                atime: None,
            },
        };
        let _ = ui.process_message(SftpUiMsg::StartDragOut(RemoteDragPayload {
            source_key: key,
            entries: vec![entry],
        }));
        assert!(shared.ensure_instance(key).drag_out.active_drag.is_some());
        let _ = ui.process_message(SftpUiMsg::CancelDragOut(key));
        assert!(shared.ensure_instance(key).drag_out.active_drag.is_none());
    }

    #[test]
    fn resolve_remote_cwd_expands_tilde_decodes_osc7_uri_and_handles_manual_nav_reentry() {
        use crate::state::resolve_remote_cwd_path;

        assert_eq!(
            resolve_remote_cwd_path("file://prod/var/www/my%20app", None).as_deref(),
            Some("/var/www/my app")
        );
        assert_eq!(
            resolve_remote_cwd_path("~", Some("/home/ops")).as_deref(),
            Some("/home/ops")
        );
        assert_eq!(
            resolve_remote_cwd_path("~/projects/pawsh", Some("/home/ops")).as_deref(),
            Some("/home/ops/projects/pawsh")
        );
        assert_eq!(resolve_remote_cwd_path("~", None).as_deref(), Some("~"));
        assert_eq!(
            resolve_remote_cwd_path("~/app", None).as_deref(),
            Some("~/app")
        );
        assert_eq!(
            resolve_remote_cwd_path("C:/Users/dev", Some("/home/ops")),
            None
        );
        assert_eq!(
            resolve_remote_cwd_path("file:///C:/Users/dev", Some("/home/ops")),
            None
        );
        assert_eq!(
            resolve_remote_cwd_path(r"\\wsl$\Ubuntu\home", Some("/home/ops")),
            None
        );
        assert_eq!(
            resolve_remote_cwd_path("relative/path", Some("/home/ops")),
            None
        );

        // Regression test: if the user manually navigates SFTP to `/srv/app`, then runs
        // `cd /srv/app` in the terminal (matching `remote_dir`), and later runs `cd ~`,
        // SFTP must follow back to `/home/ops` cleanly instead of sticking on `/srv/app`.
        let reg = Arc::new(SshSessionRegistry::new());
        let shared = Arc::new(SftpSharedState::with_session_registry(reg));
        let sid = SessionId::new();
        let key = SftpInstanceKey::BoundDrawer;
        shared.set_bound_connected_for_test(key, sid, "ops@prod", "/home/ops");

        assert!(!shared.handle_session_cwd_updated(sid, "/home/ops"));
        shared.spawn_navigate_remote(key, "/srv/app");
        assert_eq!(shared.ensure_instance(key).remote_dir, "/srv/app");

        // Terminal catches up to `/srv/app` (already displayed) -> records `last_followed_cwd`.
        assert!(!shared.handle_session_cwd_updated(sid, "file://prod/srv/app"));
        // Terminal returns to `~` -> expands against `remote_home` (`/home/ops`) and follows!
        assert!(shared.handle_session_cwd_updated(sid, "~"));
        assert_eq!(shared.ensure_instance(key).remote_dir, "/home/ops");

        // Terminal moves into `~/logs` -> expands to `/home/ops/logs`.
        assert!(shared.handle_session_cwd_updated(sid, "~/logs"));
        assert_eq!(shared.ensure_instance(key).remote_dir, "/home/ops/logs");
    }

    #[test]
    fn follow_active_ssh_session_connected_prompt_hints_and_config_sync() {
        let reg = Arc::new(SshSessionRegistry::new());
        let sid_a = SessionId::new();
        let live_a = pawsh_ssh::LiveSshSession::new_detached(
            sid_a,
            Arc::new(pawsh_ssh::SshProfile::new("host-a", "10.0.0.1", "ops")),
        );
        reg.register(live_a);

        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::clone(&reg)));
        let mut domain = SftpPlugin::with_shared(Arc::clone(&shared));
        let key = SftpInstanceKey::BoundDrawer;
        shared.set_bound_connected_for_test(key, sid_a, "ops@10.0.0.1", "/home/ops");

        // Prompt CWD hint follows when OSC 7 has not been emitted yet.
        shared.observe_prompt_cwd_hint(sid_a, "~/deploy");
        assert_eq!(shared.ensure_instance(key).remote_dir, "/home/ops/deploy");

        // Once authoritative OSC 7 arrives, stale prompt hints are ignored.
        assert!(shared.handle_session_cwd_updated(sid_a, "/var/log"));
        assert_eq!(shared.ensure_instance(key).remote_dir, "/var/log");
        shared.observe_prompt_cwd_hint(sid_a, "/tmp");
        assert_eq!(shared.ensure_instance(key).remote_dir, "/var/log");

        // Transient attach error is cleared when `SessionStateChanged(Connected)` arrives.
        shared.set_bound_error_for_test(key, sid_a, "channel failed");
        assert!(!shared.needs_bound_attach(key, sid_a));
        let actions = domain.on_host_event(&HostEvent::SessionStateChanged {
            session_id: sid_a,
            state: ConnectionState::Connected,
        });
        assert!(!actions.is_empty());
        // Still Error until next attach, but suppression flag was cleared; disconnecting +
        // re-enabling Follow Active SSH also clears suppression cleanly.
        shared.disconnect_instance(key);
        assert!(!shared.needs_bound_attach(key, sid_a));
        let _ = shared.toggle_follow_active_ssh(key); // off
        let _ = shared.toggle_follow_active_ssh(key); // on -> clears suppression
        assert!(shared.needs_bound_attach(key, sid_a));

        // `set_config` propagates `follow_active_ssh` and `show_hidden` to existing panes.
        let mut cfg = shared.config();
        cfg.follow_active_ssh = false;
        cfg.show_hidden = true;
        shared.set_config(cfg);
        let snap = shared.ensure_instance(key);
        assert!(!snap.follow_active_ssh);
        assert!(snap.show_hidden);

        // `SessionClosed` clears drawer `bound_session_id` and tracked CWD state cleanly.
        shared.set_bound_connected_for_test(key, sid_a, "ops@10.0.0.1", "/home/ops");
        shared.handle_session_closed(sid_a);
        let after_close = shared.ensure_instance(key);
        assert_eq!(after_close.bound_session_id, None);
        assert_eq!(after_close.connection, SftpConnectionState::Disconnected);
        assert_eq!(shared.tracked_session_cwd(sid_a), None);
        assert!(!shared.is_osc7_authoritative(sid_a));
    }

    async fn serve_mock_sftp_dir(mut stream: tokio::io::DuplexStream, root: PathBuf) {
        use pawsh_ssh::sftp::protocol::{
            FileAttributes, PacketReader, PacketWriter, SSH_FX_EOF, SSH_FX_NO_SUCH_FILE, SSH_FX_OK,
            SSH_FXP_CLOSE, SSH_FXP_HANDLE, SSH_FXP_INIT, SSH_FXP_NAME, SSH_FXP_OPENDIR,
            SSH_FXP_READDIR, SSH_FXP_REALPATH, SSH_FXP_STATUS, SSH_FXP_VERSION, read_packet,
            write_packet,
        };
        use std::collections::HashMap;
        use std::time::UNIX_EPOCH;

        fn resolve_in_root(root: &Path, remote: &str) -> PathBuf {
            let trimmed = remote.trim_start_matches('/');
            if trimmed.is_empty() || trimmed == "." {
                root.to_path_buf()
            } else {
                root.join(trimmed)
            }
        }

        async fn send_status(
            stream: &mut tokio::io::DuplexStream,
            id: u32,
            code: u32,
            msg: &str,
        ) -> bool {
            let mut w = PacketWriter::new(SSH_FXP_STATUS);
            w.write_u32(id);
            w.write_u32(code);
            w.write_str(msg);
            w.write_str("en");
            write_packet(stream, &w.finish()).await.is_ok()
        }

        let mut dir_handles: HashMap<Vec<u8>, Option<Vec<(String, PathBuf)>>> = HashMap::new();
        let mut next_h = 1u32;

        while let Ok(pkt) = read_packet(&mut stream).await {
            let mut r = PacketReader::new(&pkt.payload);
            match pkt.packet_type {
                SSH_FXP_INIT => {
                    let mut w = PacketWriter::new(SSH_FXP_VERSION);
                    w.write_u32(3);
                    if write_packet(&mut stream, &w.finish()).await.is_err() {
                        break;
                    }
                }
                SSH_FXP_REALPATH => {
                    let Ok(id) = r.read_u32() else { break };
                    let Ok(path) = r.read_str() else { break };
                    let resolved = if path == "." || path.is_empty() {
                        "/".to_string()
                    } else {
                        normalize_remote_path(&path)
                    };
                    let mut w = PacketWriter::new(SSH_FXP_NAME);
                    w.write_u32(id);
                    w.write_u32(1);
                    w.write_str(&resolved);
                    w.write_str(&resolved);
                    w.write_attrs(&FileAttributes::default());
                    if write_packet(&mut stream, &w.finish()).await.is_err() {
                        break;
                    }
                }
                SSH_FXP_OPENDIR => {
                    let Ok(id) = r.read_u32() else { break };
                    let Ok(path) = r.read_str() else { break };
                    let local = resolve_in_root(&root, &path);
                    match std::fs::read_dir(&local) {
                        Ok(rd) => {
                            let mut items = Vec::new();
                            for entry in rd.flatten() {
                                let name = entry.file_name().to_string_lossy().into_owned();
                                items.push((name, entry.path()));
                            }
                            let handle = format!("d{next_h}").into_bytes();
                            next_h += 1;
                            dir_handles.insert(handle.clone(), Some(items));
                            let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                            w.write_u32(id);
                            w.write_bytes(&handle);
                            if write_packet(&mut stream, &w.finish()).await.is_err() {
                                break;
                            }
                        }
                        Err(err) => {
                            if !send_status(&mut stream, id, SSH_FX_NO_SUCH_FILE, &err.to_string())
                                .await
                            {
                                break;
                            }
                        }
                    }
                }
                SSH_FXP_READDIR => {
                    let Ok(id) = r.read_u32() else { break };
                    let Ok(handle) = r.read_bytes() else { break };
                    let batch = dir_handles.get_mut(&handle).and_then(Option::take);
                    match batch {
                        Some(items) if !items.is_empty() => {
                            let mut w = PacketWriter::new(SSH_FXP_NAME);
                            w.write_u32(id);
                            w.write_u32(u32::try_from(items.len()).unwrap_or(u32::MAX));
                            for (name, local_path) in items {
                                let meta = std::fs::metadata(&local_path).ok();
                                let is_dir = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
                                let size = meta
                                    .as_ref()
                                    .map_or(0, |m| if is_dir { 0 } else { m.len() });
                                let mtime = meta
                                    .as_ref()
                                    .and_then(|m| m.modified().ok())
                                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                    .map(|d| u32::try_from(d.as_secs()).unwrap_or(u32::MAX));
                                let mode = if is_dir { 0o040755 } else { 0o100644 };
                                let attrs = FileAttributes {
                                    size: Some(size),
                                    uid: Some(1000),
                                    gid: Some(1000),
                                    permissions: Some(mode),
                                    atime: mtime,
                                    mtime,
                                };
                                let longname = if is_dir {
                                    format!("drwxr-xr-x 1 ops ops 0 Jan 1 00:00 {name}")
                                } else {
                                    format!("-rw-r--r-- 1 ops ops {size} Jan 1 00:00 {name}")
                                };
                                w.write_str(&name);
                                w.write_str(&longname);
                                w.write_attrs(&attrs);
                            }
                            if write_packet(&mut stream, &w.finish()).await.is_err() {
                                break;
                            }
                        }
                        _ => {
                            if !send_status(&mut stream, id, SSH_FX_EOF, "eof").await {
                                break;
                            }
                        }
                    }
                }
                SSH_FXP_CLOSE => {
                    let Ok(id) = r.read_u32() else { break };
                    let Ok(handle) = r.read_bytes() else { break };
                    dir_handles.remove(&handle);
                    if !send_status(&mut stream, id, SSH_FX_OK, "ok").await {
                        break;
                    }
                }
                _ => {
                    let Ok(id) = r.read_u32() else { break };
                    if !send_status(&mut stream, id, SSH_FX_NO_SUCH_FILE, "unsupported").await {
                        break;
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn bound_sftp_syncs_file_list_on_content_create_modify_delete_and_cwd_change() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pawsh-sftp-live-sync-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("notes.txt"), b"hello").unwrap();
        std::fs::write(root.join("sub").join("nested.log"), b"log-data").unwrap();

        let (client_io, server_io) = tokio::io::duplex(64 * 1024);
        let server_task = tokio::spawn(serve_mock_sftp_dir(server_io, root.clone()));
        let client = pawsh_ssh::SftpClient::from_stream(client_io)
            .await
            .expect("connect mock sftp stream");

        let reg = Arc::new(SshSessionRegistry::new());
        let shared = Arc::new(SftpSharedState::with_session_registry(reg));
        shared.activate(None, None);
        let sid = SessionId::new();
        let key = SftpInstanceKey::BoundDrawer;
        shared.set_bound_connected_with_client_for_test(key, sid, "ops@prod", "/", client);

        // 1. Initial sync populates `[sub, notes.txt]`.
        assert!(shared.sync_remote_dir_once(key).await);
        let snap1 = shared.ensure_instance(key);
        let names1: Vec<&str> = snap1
            .visible_remote_entries()
            .into_iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(names1, vec!["sub", "notes.txt"]);
        let notes1 = snap1
            .remote_entries
            .iter()
            .find(|e| e.name == "notes.txt")
            .unwrap();
        assert_eq!(notes1.metadata.size, 5);

        // Select `notes.txt` and confirm an unchanged sync does not bump revision or drop selection.
        shared.select_remote(key, "/notes.txt".to_string());
        let rev_idle = shared.revision();
        assert!(!shared.sync_remote_dir_once(key).await);
        assert_eq!(shared.revision(), rev_idle);
        assert_eq!(
            shared.ensure_instance(key).selected_remote.as_deref(),
            Some("/notes.txt")
        );

        // 2. Creating a file in the bound directory syncs into the file list and keeps selection.
        std::fs::write(root.join("created.txt"), b"new file").unwrap();
        assert!(shared.sync_remote_dir_once(key).await);
        assert!(shared.revision() > rev_idle);
        let snap2 = shared.ensure_instance(key);
        let names2: Vec<&str> = snap2
            .visible_remote_entries()
            .into_iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(names2, vec!["sub", "created.txt", "notes.txt"]);
        assert_eq!(snap2.selected_remote.as_deref(), Some("/notes.txt"));

        // 3. Modifying `notes.txt` content in-place updates its size in the file list and preserves selection.
        std::fs::write(root.join("notes.txt"), b"updated file content!").unwrap();
        assert!(shared.sync_remote_dir_once(key).await);
        let snap3 = shared.ensure_instance(key);
        let notes3 = snap3
            .remote_entries
            .iter()
            .find(|e| e.name == "notes.txt")
            .unwrap();
        assert_eq!(notes3.metadata.size, 21);
        assert_eq!(snap3.selected_remote.as_deref(), Some("/notes.txt"));

        // 4. Deleting the selected file removes it from the file list and clears stale selection.
        std::fs::remove_file(root.join("notes.txt")).unwrap();
        assert!(shared.sync_remote_dir_once(key).await);
        let snap4 = shared.ensure_instance(key);
        assert!(snap4.remote_entries.iter().all(|e| e.name != "notes.txt"));
        assert_eq!(snap4.selected_remote, None);

        // 5. Following terminal CWD into `/sub` switches directory & loads `[nested.log]` atomically.
        assert!(shared.handle_session_cwd_updated(sid, "file://prod/sub"));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            let snap = shared.ensure_instance(key);
            if snap.remote_dir == "/sub"
                && snap.remote_entries.iter().any(|e| e.name == "nested.log")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let snap5 = shared.ensure_instance(key);
        assert_eq!(snap5.remote_dir, "/sub");
        assert_eq!(snap5.remote_entries.len(), 1);
        assert_eq!(snap5.remote_entries[0].name, "nested.log");

        shared.disconnect_instance(key);
        server_task.abort();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn settings_timeout_config_defaults_clamping_live_propagation_and_hot_disable() {
        use pawsh_ssh::sftp::protocol::{
            PacketWriter, SSH_FXP_INIT, SSH_FXP_VERSION, read_packet, write_packet,
        };

        // 1. Default 30s timeout, legacy TOML compatibility, and clamping to 5..=300s.
        assert_eq!(SftpConfig::default().request_timeout_secs, 30);
        let legacy_toml: toml::Value = toml::from_str("show_hidden = true").unwrap();
        let legacy_cfg = SftpConfig::from_toml(Some(&legacy_toml));
        assert!(legacy_cfg.show_hidden);
        assert_eq!(legacy_cfg.request_timeout_secs, 30);

        let low_toml: toml::Value = toml::from_str("request_timeout_secs = 1").unwrap();
        assert_eq!(
            SftpConfig::from_toml(Some(&low_toml)).request_timeout_secs,
            5
        );
        let high_toml: toml::Value = toml::from_str("request_timeout_secs = 9999").unwrap();
        assert_eq!(
            SftpConfig::from_toml(Some(&high_toml)).request_timeout_secs,
            300
        );

        // 2. Bilingual timeout formatting in both `en` and `zh-CN`.
        assert_eq!(
            SftpKey::error_request_timeout("stat", 30u64).format_static(Locale::En),
            "SFTP stat timed out after 30s"
        );
        assert_eq!(
            SftpKey::error_request_timeout("stat", 30u64).format_static(Locale::ZhCn),
            "SFTP stat 请求超时（30 秒）"
        );

        // 3. Live propagation to attached `Arc<SftpClient>` + bookmark-preserving reset.
        let (client_io, mut server_io) = tokio::io::duplex(16 * 1024);
        let srv_task = tokio::spawn(async move {
            let init = read_packet(&mut server_io).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            write_packet(&mut server_io, &ver.finish()).await.unwrap();
            let _ = read_packet(&mut server_io).await;
        });
        let client = pawsh_ssh::SftpClient::from_stream(client_io).await.unwrap();
        assert_eq!(client.request_timeout(), Duration::from_secs(30));

        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        shared.activate(None, None);
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let sid = SessionId::new();
        let key = SftpInstanceKey::BoundDrawer;
        shared.set_bound_connected_with_client_for_test(key, sid, "ops@prod", "/", client);
        let _ = ui.process_message(SftpUiMsg::AddBookmark {
            key,
            label: "Logs".into(),
            path: "/var/log".into(),
        });

        let save_actions = ui.process_message(SftpUiMsg::SetRequestTimeoutSecs(45));
        assert!(matches!(
            save_actions.first(),
            Some(HostAction::SavePluginConfig { .. })
        ));
        assert_eq!(shared.config().request_timeout_secs, 45);
        assert_eq!(
            shared.client_for_test(key).unwrap().request_timeout(),
            Duration::from_secs(45)
        );

        let _ = ui.process_message(SftpUiMsg::SetConflictPolicy(TransferConflictPolicy::Rename));
        assert!(!shared.config().matches_default_preferences());
        let _ = ui.process_message(SftpUiMsg::ResetSettingsDefaults);
        assert!(shared.config().matches_default_preferences());
        assert_eq!(
            shared.client_for_test(key).unwrap().request_timeout(),
            Duration::from_secs(30)
        );
        // Reset preserves per-host bookmarks.
        assert_eq!(shared.ensure_instance(key).bookmarks.len(), 1);

        // 4. Hot-disable hides settings tab, titlebar, and workspace view; hot-enable restores.
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_locale(Locale::En).snapshot();
        let terminal_settings = pawsh_config::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let motion = MotionPolicy::instant();
        let view = WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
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
            viewport_size: gpui_kit::size(px(1200.0), px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_SFTP),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };
        let sink: HostActionSink = Rc::new(|_, _, _| {});

        assert_eq!(ui.settings_tabs().len(), 1);
        assert_eq!(ui.settings_tabs()[0].id, TAB_SFTP);
        assert_eq!(ui.settings_search_items(&view).len(), 7);
        assert!(ui.render_settings_tab(TAB_SFTP, &view, &sink).is_some());
        assert!(
            !ui.render_titlebar_slot(TitlebarSlot::Right, &view, &sink)
                .is_empty()
        );
        assert!(
            ui.render_workspace_view(VIEW_ID_SFTP, None, &view, &sink)
                .is_some()
        );

        shared.deactivate();
        assert_eq!(ui.settings_search_items(&view).len(), 0);
        assert!(ui.render_settings_tab(TAB_SFTP, &view, &sink).is_none());
        assert!(
            ui.render_titlebar_slot(TitlebarSlot::Right, &view, &sink)
                .is_empty()
        );
        assert!(
            ui.render_workspace_view(VIEW_ID_SFTP, None, &view, &sink)
                .is_none()
        );

        shared.activate(None, None);
        assert_eq!(ui.settings_tabs().len(), 1);
        assert!(ui.render_settings_tab(TAB_SFTP, &view, &sink).is_some());

        shared.deactivate();
        srv_task.abort();
    }

    #[tokio::test]
    async fn hanging_sftp_server_surfaces_timeout_banner_and_cleans_up_pending_state() {
        use pawsh_ssh::sftp::protocol::{
            PacketWriter, SSH_FXP_INIT, SSH_FXP_VERSION, read_packet, write_packet,
        };

        let (client_io, mut server_io) = tokio::io::duplex(32 * 1024);
        let srv_task = tokio::spawn(async move {
            let init = read_packet(&mut server_io).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            write_packet(&mut server_io, &ver.finish()).await.unwrap();
            // Swallow all subsequent packets to simulate a hung SFTP server.
            while read_packet(&mut server_io).await.is_ok() {}
        });

        let client =
            pawsh_ssh::SftpClient::from_stream_with_timeout(client_io, Duration::from_millis(80))
                .await
                .unwrap();
        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        shared.activate(None, None);
        let sid = SessionId::new();
        let key = SftpInstanceKey::BoundDrawer;
        shared.set_bound_connected_with_client_for_test(key, sid, "ops@hung", "/", client);

        let t0 = std::time::Instant::now();
        shared.spawn_navigate_remote(key, "/stalled");

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::Instant::now() < deadline {
            let snap = shared.ensure_instance(key);
            if !snap.remote_loading && snap.remote_error.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert!(t0.elapsed() < Duration::from_secs(1));

        let snap = shared.ensure_instance(key);
        assert!(!snap.remote_loading);
        let err_text = snap.remote_error.expect("timeout error must be surfaced");
        assert!(
            err_text.contains("timed out") || err_text.contains("超时"),
            "unexpected timeout error text: {err_text}"
        );
        let banner = snap
            .status_banner
            .expect("timeout must surface in status banner");
        assert!(banner.0, "timeout banner must be marked as error");
        assert_eq!(banner.1, err_text);
        assert_eq!(
            shared.client_for_test(key).unwrap().pending_request_count(),
            0
        );

        shared.disconnect_instance(key);
        srv_task.abort();
    }

    #[tokio::test]
    async fn upload_conflict_prompt_never_blocks_concurrent_directory_browsing() {
        use pawsh_ssh::sftp::protocol::{
            FileAttributes, PacketReader, PacketWriter, SSH_FX_EOF, SSH_FX_NO_SUCH_FILE, SSH_FX_OK,
            SSH_FXF_CREAT, SSH_FXF_TRUNC, SSH_FXF_WRITE, SSH_FXP_ATTRS, SSH_FXP_CLOSE,
            SSH_FXP_HANDLE, SSH_FXP_INIT, SSH_FXP_LSTAT, SSH_FXP_NAME, SSH_FXP_OPEN,
            SSH_FXP_OPENDIR, SSH_FXP_READDIR, SSH_FXP_STAT, SSH_FXP_STATUS, SSH_FXP_VERSION,
            SSH_FXP_WRITE, read_packet, write_packet,
        };
        use std::collections::HashMap;

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "pawsh-sftp-conflict-noblock-{}-{nanos}",
            std::process::id()
        ));
        let remote_root = base.join("remote");
        let local_root = base.join("local");
        std::fs::create_dir_all(remote_root.join("sub")).unwrap();
        std::fs::create_dir_all(&local_root).unwrap();
        std::fs::write(remote_root.join("report.txt"), b"old-remote").unwrap();
        std::fs::write(remote_root.join("sub").join("inside.txt"), b"ok").unwrap();
        let local_file = local_root.join("report.txt");
        std::fs::write(&local_file, b"new-local-upload").unwrap();

        let (client_io, mut server_io) = tokio::io::duplex(128 * 1024);
        let srv_root = remote_root.clone();
        let srv_task = tokio::spawn(async move {
            let status_pkt = |id: u32, code: u32, msg: &str| {
                let mut w = PacketWriter::new(SSH_FXP_STATUS);
                w.write_u32(id);
                w.write_u32(code);
                w.write_str(msg);
                w.write_str("en");
                w.finish()
            };
            let resolve = |p: &str| {
                let trimmed = p.trim_start_matches('/');
                if trimmed.is_empty() || trimmed == "." {
                    srv_root.clone()
                } else {
                    srv_root.join(trimmed)
                }
            };

            let init = read_packet(&mut server_io).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            write_packet(&mut server_io, &ver.finish()).await.unwrap();

            let mut file_handles: HashMap<Vec<u8>, PathBuf> = HashMap::new();
            let mut dir_handles: HashMap<Vec<u8>, Option<Vec<(String, PathBuf)>>> = HashMap::new();
            let mut next_h = 1u32;

            while let Ok(pkt) = read_packet(&mut server_io).await {
                let mut r = PacketReader::new(&pkt.payload);
                let Ok(id) = r.read_u32() else { break };
                let reply = match pkt.packet_type {
                    SSH_FXP_STAT | SSH_FXP_LSTAT => {
                        let p = r.read_str().unwrap_or_default();
                        match std::fs::metadata(resolve(&p)) {
                            Ok(meta) => {
                                let mode = if meta.is_dir() { 0o040755 } else { 0o100644 };
                                let mut w = PacketWriter::new(SSH_FXP_ATTRS);
                                w.write_u32(id);
                                w.write_attrs(&FileAttributes {
                                    size: Some(meta.len()),
                                    permissions: Some(mode),
                                    ..Default::default()
                                });
                                w.finish()
                            }
                            Err(e) => status_pkt(id, SSH_FX_NO_SUCH_FILE, &e.to_string()),
                        }
                    }
                    SSH_FXP_OPENDIR => {
                        let p = r.read_str().unwrap_or_default();
                        match std::fs::read_dir(resolve(&p)) {
                            Ok(rd) => {
                                let items = rd
                                    .flatten()
                                    .map(|e| {
                                        (e.file_name().to_string_lossy().into_owned(), e.path())
                                    })
                                    .collect();
                                let h = format!("d{next_h}").into_bytes();
                                next_h += 1;
                                dir_handles.insert(h.clone(), Some(items));
                                let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                                w.write_u32(id);
                                w.write_bytes(&h);
                                w.finish()
                            }
                            Err(e) => status_pkt(id, SSH_FX_NO_SUCH_FILE, &e.to_string()),
                        }
                    }
                    SSH_FXP_READDIR => {
                        let h = r.read_bytes().unwrap_or_default();
                        match dir_handles.get_mut(&h).and_then(Option::take) {
                            Some(items) if !items.is_empty() => {
                                let mut w = PacketWriter::new(SSH_FXP_NAME);
                                w.write_u32(id);
                                w.write_u32(u32::try_from(items.len()).unwrap_or(u32::MAX));
                                for (name, lp) in items {
                                    let meta = std::fs::metadata(&lp).ok();
                                    let is_dir =
                                        meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
                                    let size = meta
                                        .as_ref()
                                        .map_or(0, |m| if is_dir { 0 } else { m.len() });
                                    w.write_str(&name);
                                    w.write_str(&name);
                                    w.write_attrs(&FileAttributes {
                                        size: Some(size),
                                        permissions: Some(if is_dir { 0o040755 } else { 0o100644 }),
                                        ..Default::default()
                                    });
                                }
                                w.finish()
                            }
                            _ => status_pkt(id, SSH_FX_EOF, "eof"),
                        }
                    }
                    SSH_FXP_OPEN => {
                        let p = r.read_str().unwrap_or_default();
                        let pflags = r.read_u32().unwrap_or(0);
                        let _ = r.read_attrs();
                        let path = resolve(&p);
                        let res = std::fs::OpenOptions::new()
                            .create((pflags & SSH_FXF_CREAT) != 0)
                            .write((pflags & SSH_FXF_WRITE) != 0)
                            .truncate((pflags & SSH_FXF_TRUNC) != 0)
                            .open(&path);
                        match res {
                            Ok(_) => {
                                let h = format!("f{next_h}").into_bytes();
                                next_h += 1;
                                file_handles.insert(h.clone(), path);
                                let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                                w.write_u32(id);
                                w.write_bytes(&h);
                                w.finish()
                            }
                            Err(e) => status_pkt(id, 4, &e.to_string()),
                        }
                    }
                    SSH_FXP_WRITE => {
                        let h = r.read_bytes().unwrap_or_default();
                        let offset = r.read_u64().unwrap_or(0);
                        let data = r.read_bytes().unwrap_or_default();
                        if let Some(path) = file_handles.get(&h) {
                            use std::io::{Seek, SeekFrom, Write};
                            match std::fs::OpenOptions::new().write(true).open(path).and_then(
                                |mut f| {
                                    f.seek(SeekFrom::Start(offset))?;
                                    f.write_all(&data)
                                },
                            ) {
                                Ok(()) => status_pkt(id, SSH_FX_OK, "ok"),
                                Err(e) => status_pkt(id, 4, &e.to_string()),
                            }
                        } else {
                            status_pkt(id, 4, "bad handle")
                        }
                    }
                    SSH_FXP_CLOSE => {
                        let h = r.read_bytes().unwrap_or_default();
                        file_handles.remove(&h);
                        dir_handles.remove(&h);
                        status_pkt(id, SSH_FX_OK, "ok")
                    }
                    _ => status_pkt(id, 8, "unsupported"),
                };
                if write_packet(&mut server_io, &reply).await.is_err() {
                    break;
                }
            }
        });

        let client = pawsh_ssh::SftpClient::from_stream(client_io).await.unwrap();
        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        shared.activate(None, None);
        let sid = SessionId::new();
        let key = SftpInstanceKey::BoundDrawer;
        shared.set_bound_connected_with_client_for_test(key, sid, "ops@prod", "/", client);

        // Start upload of `report.txt`, which collides with existing remote `/report.txt` under
        // default `TransferConflictPolicy::Ask` -> suspends awaiting user conflict modal decision.
        shared.spawn_upload(key, local_file);

        let prompt = {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            loop {
                if let Some(p) = shared.conflicts.active_prompt_for(key) {
                    break p;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "expected conflict prompt to appear"
                );
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
        };

        // WHILE the upload is parked waiting on the conflict prompt, concurrent directory sync
        // AND navigation to `/sub` MUST succeed immediately (proving no lock is held across `.await`).
        assert!(shared.sync_remote_dir_once(key).await);
        shared.spawn_navigate_remote(key, "/sub");
        let nav_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::Instant::now() < nav_deadline {
            let snap = shared.ensure_instance(key);
            if !snap.remote_loading && snap.remote_dir == "/sub" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let sub_snap = shared.ensure_instance(key);
        assert_eq!(sub_snap.remote_dir, "/sub");
        assert!(
            sub_snap
                .remote_entries
                .iter()
                .any(|e| e.name == "inside.txt")
        );

        // Now resolve the conflict prompt with Overwrite -> upload completes cleanly.
        shared.conflicts.resolve(
            prompt.id,
            ConflictResolution::Apply(TransferConflictPolicy::Overwrite),
        );
        let done_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::Instant::now() < done_deadline {
            if shared.transfers.active_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert_eq!(shared.transfers.active_count(), 0);
        assert_eq!(
            std::fs::read(remote_root.join("report.txt")).unwrap(),
            b"new-local-upload"
        );

        shared.disconnect_instance(key);
        srv_task.abort();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn sftp_config_parallel_transfers_backward_compat_clamping_and_hot_disable_cleanup() {
        // Legacy TOML config lacking `max_parallel_transfers` cleanly defaults to 3.
        let legacy: toml::Value =
            toml::from_str("show_hidden = true\nrequest_timeout_secs = 45\n").unwrap();
        let parsed = SftpConfig::from_toml(Some(&legacy));
        assert!(parsed.show_hidden);
        assert_eq!(parsed.request_timeout_secs, 45);
        assert_eq!(
            parsed.max_parallel_transfers,
            DEFAULT_MAX_PARALLEL_TRANSFERS
        );

        // Out-of-range values clamp strictly to 1..=8.
        let mut low = SftpConfig {
            max_parallel_transfers: 0,
            ..SftpConfig::default()
        };
        low = low.clamped();
        assert_eq!(low.max_parallel_transfers, MIN_MAX_PARALLEL_TRANSFERS);

        let mut high = SftpConfig {
            max_parallel_transfers: 42,
            ..SftpConfig::default()
        };
        high = high.clamped();
        assert_eq!(high.max_parallel_transfers, MAX_MAX_PARALLEL_TRANSFERS);

        // Modal + hot-disable cleanup.
        let shared = Arc::new(SftpSharedState::with_session_registry_and_history(
            Arc::new(SshSessionRegistry::new()),
            Arc::new(TransferHistoryStore::in_memory()),
        ));
        shared.activate(None, None);
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let key = SftpInstanceKey::Standalone;

        ui.process_message(SftpUiMsg::SetMaxParallelTransfers(6));
        assert_eq!(shared.config().max_parallel_transfers, 6);
        assert_eq!(shared.transfer_gate.max_parallel(), 6);

        ui.process_message(SftpUiMsg::OpenSymlinkDialog(key));
        assert!(shared.has_open_modal());
        assert_eq!(shared.open_operation_dialog_instance(), Some(key));

        // Escape closes dialog cleanly.
        let esc = Keystroke::parse("escape").unwrap();
        assert!(ui.process_key_down(&esc).is_some());
        assert!(!shared.has_open_modal());

        // Open Compare modal and hot-disable -> clears cleanly.
        let entry = SftpDirEntry {
            name: "archive.tar.gz".to_string(),
            path: "/srv/archive.tar.gz".to_string(),
            longname: String::new(),
            metadata: SftpMetadata {
                kind: SftpFileKind::File,
                size: 1024,
                permissions: 0o644,
                uid: Some(1000),
                gid: Some(1000),
                mtime: Some(1_700_000_000),
                atime: None,
            },
        };
        ui.process_message(SftpUiMsg::OpenExtractDialog { key, entry });
        assert!(shared.has_open_modal());
        shared.deactivate();
        assert!(!shared.is_active());
        assert!(!shared.has_open_modal());
        assert_eq!(shared.open_operation_dialog_instance(), None);
        assert_eq!(shared.open_compare_instance(), None);
    }

    #[test]
    fn sftp_visible_remote_indices_scales_to_10k_entries_and_caches_by_revision() {
        let shared = Arc::new(SftpSharedState::with_session_registry_and_history(
            Arc::new(SshSessionRegistry::new()),
            Arc::new(TransferHistoryStore::in_memory()),
        ));
        shared.activate(None, None);
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let key = SftpInstanceKey::Standalone;

        // Pre-seed the instance with `local_loaded_once = true` so this unit test exercises
        // revision caching deterministically without spawning a background `$HOME` scan.
        let _ = shared.ensure_instance(key);
        if let Some(pane) = shared.instances.write().get_mut(&key) {
            pane.local_loaded_once = true;
        }

        // Verify revision-keyed render_cache reuses Arc without cloning and invalidates on bump.
        let c1 = ui.cached_snapshot(key);
        let c2 = ui.cached_snapshot(key);
        assert!(Arc::ptr_eq(&c1.snap, &c2.snap));
        shared.bump_revision();
        let c3 = ui.cached_snapshot(key);
        assert!(!Arc::ptr_eq(&c1.snap, &c3.snap));

        let mut snap = shared.snapshot_instance(key);
        snap.remote_entries = (0..10_000_usize)
            .map(|i| {
                let is_dir = i % 20 == 0;
                let name = if is_dir {
                    format!("dir-{i:05}")
                } else {
                    format!("file-{i:05}.log")
                };
                SftpDirEntry {
                    path: format!("/srv/{name}"),
                    name,
                    longname: String::new(),
                    metadata: SftpMetadata {
                        kind: if is_dir {
                            SftpFileKind::Directory
                        } else {
                            SftpFileKind::File
                        },
                        size: (i as u64) * 16,
                        permissions: if is_dir { 0o755 } else { 0o644 },
                        uid: Some(1000),
                        gid: Some(1000),
                        mtime: Some(1_700_000_000 + i as u64),
                        atime: None,
                    },
                }
            })
            .collect();

        let indices = snap.visible_remote_indices();
        assert_eq!(indices.len(), 10_000);
        // Directories must sort ahead of files (500 dirs then 9,500 files).
        assert_eq!(
            snap.remote_entries[indices[0]].metadata.kind,
            SftpFileKind::Directory
        );
        assert_eq!(
            snap.remote_entries[indices[499]].metadata.kind,
            SftpFileKind::Directory
        );
        assert_eq!(
            snap.remote_entries[indices[500]].metadata.kind,
            SftpFileKind::File
        );

        // Search query narrows cleanly without cloning entries.
        snap.search_query = "file-0099".to_string();
        let filtered = snap.visible_remote_indices();
        assert_eq!(filtered.len(), 10);
        assert!(
            filtered
                .iter()
                .all(|&idx| snap.remote_entries[idx].name.starts_with("file-0099"))
        );
    }

    #[tokio::test]
    async fn local_drive_path_submission_up_navigation_and_drives_root_guards() {
        let shared = Arc::new(SftpSharedState::with_session_registry_and_history(
            Arc::new(SshSessionRegistry::new()),
            Arc::new(TransferHistoryStore::in_memory()),
        ));
        shared.activate(None, None);
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let key = SftpInstanceKey::Standalone;

        // Switching to the virtual Drives root populates drives asynchronously on Windows
        // and blocks unsafe downloads / folder compares until a real drive/folder is chosen.
        let _ = ui.process_message(SftpUiMsg::LocalDrivesRoot(key));
        let snap_drives = shared.ensure_instance(key);
        assert!(snap_drives.local_showing_drives);
        assert!(!can_navigate_local_up(
            &snap_drives.local_dir,
            snap_drives.local_showing_drives
        ));

        #[cfg(windows)]
        {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
            while tokio::time::Instant::now() < deadline {
                let s = shared.ensure_instance(key);
                if !s.local_loading && !s.local_drives.is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
            let loaded = shared.ensure_instance(key);
            assert_ne!(loaded.local_drives, Vec::<PathBuf>::new());
            assert_eq!(loaded.local_entries.len(), loaded.local_drives.len());
            assert!(loaded.local_entries.iter().all(|e| e.is_dir));
        }

        // Download and Folder Compare are cleanly guarded while viewing the virtual Drives root.
        let sample_remote = SftpDirEntry {
            name: "app.log".to_string(),
            path: "/var/log/app.log".to_string(),
            longname: String::new(),
            metadata: SftpMetadata {
                kind: SftpFileKind::File,
                size: 64,
                permissions: 0o644,
                uid: None,
                gid: None,
                mtime: None,
                atime: None,
            },
        };
        shared.spawn_download(key, sample_remote);
        assert!(shared.transfers.snapshot().is_empty());
        let dl_banner = shared
            .ensure_instance(key)
            .status_banner
            .expect("download at DrivesRoot must show localized guidance banner");
        assert!(dl_banner.0);

        shared.open_folder_compare(key);
        assert!(shared.ensure_instance(key).compare.is_none());

        // Submitting non-C: drive paths via LocalPath input normalizes cleanly and exits DrivesRoot.
        #[cfg(windows)]
        {
            for (typed, expected) in [
                ("D:", r"D:\"),
                ("d:\\", r"D:\"),
                ("d:\\projects", r"D:\projects"),
                ("E:/data/logs/", r"E:\data\logs"),
                (r#""F:\My Files""#, r"F:\My Files"),
            ] {
                let _ = ui.process_message(SftpUiMsg::FocusInput {
                    key,
                    input: SftpActiveInput::LocalPath,
                    initial: String::new(),
                });
                shared.edit_focused_input(InputEditOp::Insert(typed.to_string()));
                let _ = ui.process_message(SftpUiMsg::SubmitInput(key));
                let s = shared.ensure_instance(key);
                assert!(!s.local_showing_drives, "path {typed} must exit DrivesRoot");
                assert_eq!(s.local_dir, PathBuf::from(expected), "input: {typed}");
            }

            // Stepping Up from `D:\projects` -> `D:\` -> virtual DrivesRoot -> stays at DrivesRoot.
            shared.navigate_local(key, PathBuf::from(r"D:\projects"));
            assert_eq!(
                shared.ensure_instance(key).local_dir,
                PathBuf::from(r"D:\projects")
            );
            assert!(!shared.ensure_instance(key).local_showing_drives);

            let _ = ui.process_message(SftpUiMsg::LocalUp(key));
            assert_eq!(shared.ensure_instance(key).local_dir, PathBuf::from(r"D:\"));
            assert!(!shared.ensure_instance(key).local_showing_drives);
            assert!(can_navigate_local_up(&PathBuf::from(r"D:\"), false));

            let _ = ui.process_message(SftpUiMsg::LocalUp(key));
            assert!(shared.ensure_instance(key).local_showing_drives);

            // Typing `..` in LocalPath from a drive root also steps up into DrivesRoot.
            shared.navigate_local(key, PathBuf::from(r"E:\"));
            let _ = ui.process_message(SftpUiMsg::FocusInput {
                key,
                input: SftpActiveInput::LocalPath,
                initial: String::new(),
            });
            shared.edit_focused_input(InputEditOp::Insert("..".to_string()));
            let _ = ui.process_message(SftpUiMsg::SubmitInput(key));
            assert!(shared.ensure_instance(key).local_showing_drives);

            // Clicking a drive chip while LocalPath input is open closes the input and switches drive.
            let _ = ui.process_message(SftpUiMsg::FocusInput {
                key,
                input: SftpActiveInput::LocalPath,
                initial: r"C:\Users\orangel".to_string(),
            });
            assert!(shared.has_focused_input());
            let _ = ui.process_message(SftpUiMsg::NavigateLocal {
                key,
                path: PathBuf::from("d:"),
            });
            let after_chip = shared.ensure_instance(key);
            assert!(!shared.has_focused_input());
            assert_eq!(after_chip.active_input, SftpActiveInput::None);
            assert_eq!(after_chip.local_dir, PathBuf::from(r"D:\"));
            assert!(!after_chip.local_showing_drives);
        }

        shared.deactivate();
    }

    #[test]
    fn bound_tab_wants_input_matches_active_sftp_tab_and_session() {
        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        shared.activate(None, None);
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let sid_a = SessionId::new();
        let sid_b = SessionId::new();
        let key_a = SftpInstanceKey::BoundTab(sid_a);

        shared.focus_input(
            key_a,
            &SftpActiveInput::LocalPath,
            r"C:\Users\orangel".to_string(),
        );

        let services = pawsh_plugin_api::ServiceRegistry::new();
        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_locale(Locale::En).snapshot();
        let terminal_settings = pawsh_config::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let motion = MotionPolicy::instant();

        let empty_tabs: Vec<pawsh_ui::TabSummary> = Vec::new();
        let other_sftp_tab = vec![pawsh_ui::TabSummary {
            id: pawsh_core::TabId::new(),
            title: "SFTP · other".to_string(),
            transport_id: PLUGIN_ID.to_string(),
            icon_path: None,
            color_tag: None,
            connection_state: ConnectionState::Connected,
            pane_count: 1,
            is_active: true,
            focused_session_id: Some(sid_b),
            has_custom_title: false,
            is_plugin_view: true,
            running_command: None,
        }];
        let matching_sftp_tab = vec![pawsh_ui::TabSummary {
            id: pawsh_core::TabId::new(),
            title: "SFTP · prod".to_string(),
            transport_id: PLUGIN_ID.to_string(),
            icon_path: None,
            color_tag: None,
            connection_state: ConnectionState::Connected,
            pane_count: 1,
            is_active: true,
            focused_session_id: Some(sid_a),
            has_custom_title: false,
            is_plugin_view: true,
            running_command: None,
        }];

        let make_view = |tabs| WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs,
            active_tab: pawsh_core::TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(px(1200.0), px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        // Empty tabs (e.g. terminal fast-path) -> BoundTab must not hijack input.
        assert!(!ui.wants_input(&make_view(&empty_tabs)));

        // Active SFTP tab bound to a different session -> does not match `key_a`.
        assert!(!ui.wants_input(&make_view(&other_sftp_tab)));

        // Active SFTP tab bound to `sid_a` -> wants_input is true and text input edits the path!
        let mut ui_mut = ui;
        let matching_view = make_view(&matching_sftp_tab);
        assert!(ui_mut.wants_input(&matching_view));
        assert!(
            ui_mut
                .handle_text_input(r"\projects", &matching_view)
                .is_some()
        );
        assert_eq!(
            shared.ensure_instance(key_a).input_buffer,
            r"C:\Users\orangel\projects"
        );
    }

    #[cfg(windows)]
    #[test]
    fn sftp_config_initial_local_dir_normalizes_bare_windows_drive() {
        let cfg = SftpConfig {
            default_local_dir: Some(PathBuf::from("d:")),
            ..SftpConfig::default()
        };
        assert_eq!(cfg.initial_local_dir(), PathBuf::from(r"D:\"));

        let cfg2 = SftpConfig {
            default_local_dir: Some(PathBuf::from("e:/workspace/")),
            ..SftpConfig::default()
        };
        assert_eq!(cfg2.initial_local_dir(), PathBuf::from(r"E:\workspace"));
    }

    fn make_remote_entry(name: &str, path: &str, is_dir: bool, size: u64) -> SftpDirEntry {
        SftpDirEntry {
            name: name.to_string(),
            path: path.to_string(),
            longname: String::new(),
            metadata: SftpMetadata {
                kind: if is_dir {
                    SftpFileKind::Directory
                } else {
                    SftpFileKind::File
                },
                size,
                permissions: if is_dir { 0o755 } else { 0o644 },
                uid: Some(1000),
                gid: Some(1000),
                mtime: Some(1_735_000_000),
                atime: None,
            },
        }
    }

    #[test]
    fn remote_multi_select_ctrl_shift_anchor_right_click_and_parent_dir_exclusion() {
        let shared = Arc::new(SftpSharedState::with_session_registry_and_history(
            Arc::new(SshSessionRegistry::new()),
            Arc::new(TransferHistoryStore::in_memory()),
        ));
        shared.activate(None, None);
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let sid = SessionId::new();
        let key = SftpInstanceKey::BoundDrawer;
        shared.set_bound_connected_for_test(key, sid, "ops@prod", "/srv");
        {
            let mut guard = shared.instances.write();
            let pane = guard.get_mut(&key).unwrap();
            pane.snap.show_hidden = true;
            pane.snap.remote_entries = vec![
                // Synthetic parent-directory row must NEVER be selectable or deletable.
                make_remote_entry("..", "/srv/..", true, 0),
                make_remote_entry("dir_a", "/srv/dir_a", true, 0),
                make_remote_entry("alpha.txt", "/srv/alpha.txt", false, 10),
                make_remote_entry("beta.txt", "/srv/beta.txt", false, 20),
                make_remote_entry("gamma.txt", "/srv/gamma.txt", false, 30),
                make_remote_entry("delta.txt", "/srv/delta.txt", false, 40),
            ];
        }

        // Visible order (dirs first, then alpha..gamma): .., dir_a, alpha, beta, delta, gamma
        // Selectable visible order excludes `..`: [dir_a, alpha, beta, delta, gamma]
        let selectable = shared
            .ensure_instance(key)
            .visible_selectable_remote_paths();
        assert_eq!(
            selectable,
            vec![
                "/srv/dir_a",
                "/srv/alpha.txt",
                "/srv/beta.txt",
                "/srv/delta.txt",
                "/srv/gamma.txt",
            ]
        );

        // Clicking `..` does nothing.
        let _ = ui.process_message(SftpUiMsg::ClickRemoteRow {
            key,
            path: "/srv/..".into(),
            modifiers: SelectionModifiers::PLAIN,
        });
        assert_eq!(shared.ensure_instance(key).selected_remote_count(), 0);

        // Plain click on alpha.txt sets single selection + anchor.
        let _ = ui.process_message(SftpUiMsg::ClickRemoteRow {
            key,
            path: "/srv/alpha.txt".into(),
            modifiers: SelectionModifiers::PLAIN,
        });
        let s1 = shared.ensure_instance(key);
        assert_eq!(s1.selected_remote_count(), 1);
        assert_eq!(s1.selected_remote.as_deref(), Some("/srv/alpha.txt"));
        assert_eq!(
            s1.remote_selection_anchor.as_deref(),
            Some("/srv/alpha.txt")
        );

        // Shift+Click on delta.txt selects contiguous range [alpha, beta, delta], keeping anchor on alpha.
        let _ = ui.process_message(SftpUiMsg::ClickRemoteRow {
            key,
            path: "/srv/delta.txt".into(),
            modifiers: SelectionModifiers::RANGE,
        });
        let s2 = shared.ensure_instance(key);
        assert_eq!(
            s2.selected_remotes,
            HashSet::from([
                "/srv/alpha.txt".to_string(),
                "/srv/beta.txt".to_string(),
                "/srv/delta.txt".to_string(),
            ])
        );
        assert_eq!(
            s2.remote_selection_anchor.as_deref(),
            Some("/srv/alpha.txt")
        );

        // Reverse Shift+Click on dir_a selects [dir_a, alpha] from the pinned anchor alpha.
        let _ = ui.process_message(SftpUiMsg::ClickRemoteRow {
            key,
            path: "/srv/dir_a".into(),
            modifiers: SelectionModifiers::RANGE,
        });
        let s3 = shared.ensure_instance(key);
        assert_eq!(
            s3.selected_remotes,
            HashSet::from(["/srv/dir_a".to_string(), "/srv/alpha.txt".to_string()])
        );
        assert_eq!(
            s3.remote_selection_anchor.as_deref(),
            Some("/srv/alpha.txt")
        );

        // Ctrl+Click on gamma.txt adds gamma.txt and moves anchor to gamma.txt.
        let _ = ui.process_message(SftpUiMsg::ClickRemoteRow {
            key,
            path: "/srv/gamma.txt".into(),
            modifiers: SelectionModifiers::TOGGLE,
        });
        let s4 = shared.ensure_instance(key);
        assert_eq!(s4.selected_remote_count(), 3);
        assert!(s4.is_remote_selected("/srv/gamma.txt"));
        assert_eq!(
            s4.remote_selection_anchor.as_deref(),
            Some("/srv/gamma.txt")
        );

        // Ctrl+Shift+Click on beta.txt adds range [beta, delta, gamma] while preserving dir_a & alpha.
        let _ = ui.process_message(SftpUiMsg::ClickRemoteRow {
            key,
            path: "/srv/beta.txt".into(),
            modifiers: SelectionModifiers::TOGGLE_RANGE,
        });
        assert_eq!(shared.ensure_instance(key).selected_remote_count(), 5);

        // Ctrl+Click on beta.txt toggles ONLY beta.txt off.
        let _ = ui.process_message(SftpUiMsg::ClickRemoteRow {
            key,
            path: "/srv/beta.txt".into(),
            modifiers: SelectionModifiers::TOGGLE,
        });
        let s5 = shared.ensure_instance(key);
        assert_eq!(s5.selected_remote_count(), 4);
        assert!(!s5.is_remote_selected("/srv/beta.txt"));

        // Right-clicking already-selected alpha.txt preserves all 4 selected items and opens menu.
        let _ = ui.process_message(SftpUiMsg::OpenRemoteContextMenu {
            key,
            target_path: Some("/srv/alpha.txt".into()),
            anchor_x: 120.0,
            anchor_y: 80.0,
        });
        let s6 = shared.ensure_instance(key);
        assert_eq!(s6.selected_remote_count(), 4);
        assert!(s6.context_menu.is_some());
        assert!(shared.has_open_context_menu());

        // First Escape closes context menu while keeping the 4-item selection intact.
        let esc = Keystroke::parse("escape").unwrap();
        assert!(ui.process_key_down(&esc).is_some());
        assert!(!shared.has_open_context_menu());
        assert_eq!(shared.ensure_instance(key).selected_remote_count(), 4);

        // Right-clicking unselected beta.txt collapses selection to ONLY beta.txt.
        let _ = ui.process_message(SftpUiMsg::OpenRemoteContextMenu {
            key,
            target_path: Some("/srv/beta.txt".into()),
            anchor_x: 140.0,
            anchor_y: 90.0,
        });
        let s7 = shared.ensure_instance(key);
        assert_eq!(
            s7.selected_remotes,
            HashSet::from(["/srv/beta.txt".to_string()])
        );
        assert_eq!(s7.remote_selection_anchor.as_deref(), Some("/srv/beta.txt"));
        let _ = ui.process_message(SftpUiMsg::CloseContextMenu(key));

        // Right-clicking synthetic `..` is ignored without clearing selection or opening menu.
        let _ = ui.process_message(SftpUiMsg::OpenRemoteContextMenu {
            key,
            target_path: Some("/srv/..".into()),
            anchor_x: 100.0,
            anchor_y: 20.0,
        });
        assert!(!shared.has_open_context_menu());
        assert_eq!(
            shared.ensure_instance(key).selected_remotes,
            HashSet::from(["/srv/beta.txt".to_string()])
        );

        // Ctrl+A selects all 5 selectable rows and NEVER includes `..`.
        let ctrl_a = Keystroke::parse("ctrl-a").unwrap();
        assert!(ui.process_key_down(&ctrl_a).is_some());
        let s8 = shared.ensure_instance(key);
        assert_eq!(s8.selected_remote_count(), 5);
        assert!(!s8.is_remote_selected("/srv/.."));

        // Delete key opens batch delete confirmation modal for all 5 selectable items (excluding `..`).
        let del_key = Keystroke::parse("delete").unwrap();
        assert!(ui.process_key_down(&del_key).is_some());
        let s9 = shared.ensure_instance(key);
        assert!(shared.has_open_modal());
        assert_eq!(s9.pending_delete.len(), 5);
        assert!(s9.pending_delete.iter().all(|e| e.name != ".."));

        // Escape cancels delete modal while keeping selection intact; next Escape clears selection.
        assert!(ui.process_key_down(&esc).is_some());
        assert!(!shared.has_open_modal());
        assert_eq!(shared.ensure_instance(key).selected_remote_count(), 5);
        assert!(ui.process_key_down(&esc).is_some());
        assert_eq!(shared.ensure_instance(key).selected_remote_count(), 0);

        // Direct RequestDelete on `..` or `/` is rejected cleanly.
        let _ = ui.process_message(SftpUiMsg::RequestDelete {
            key,
            entry: make_remote_entry("..", "/srv/..", true, 0),
        });
        assert_eq!(shared.ensure_instance(key).pending_delete.len(), 0);
        let _ = ui.process_message(SftpUiMsg::RequestDelete {
            key,
            entry: make_remote_entry("/", "/", true, 0),
        });
        assert_eq!(shared.ensure_instance(key).pending_delete.len(), 0);
    }

    #[test]
    fn local_pane_multi_select_and_delete_key_isolation_in_dual_pane() {
        let shared = Arc::new(SftpSharedState::with_session_registry_and_history(
            Arc::new(SshSessionRegistry::new()),
            Arc::new(TransferHistoryStore::in_memory()),
        ));
        shared.activate(None, None);
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let sid = SessionId::new();
        let key = SftpInstanceKey::BoundTab(sid);
        shared.set_bound_connected_for_test(key, sid, "ops@prod", "/srv");
        {
            let mut guard = shared.instances.write();
            let pane = guard.get_mut(&key).unwrap();
            pane.local_loaded_once = true;
            pane.snap.local_entries = vec![
                LocalEntry {
                    name: "..".into(),
                    path: PathBuf::from("/local/.."),
                    is_dir: true,
                    size: 0,
                    modified_secs: None,
                },
                LocalEntry {
                    name: "a.rs".into(),
                    path: PathBuf::from("/local/a.rs"),
                    is_dir: false,
                    size: 100,
                    modified_secs: None,
                },
                LocalEntry {
                    name: "b.rs".into(),
                    path: PathBuf::from("/local/b.rs"),
                    is_dir: false,
                    size: 200,
                    modified_secs: None,
                },
                LocalEntry {
                    name: "c.rs".into(),
                    path: PathBuf::from("/local/c.rs"),
                    is_dir: false,
                    size: 300,
                    modified_secs: None,
                },
            ];
            pane.snap.remote_entries = vec![make_remote_entry("r.txt", "/srv/r.txt", false, 50)];
        }

        // Select remote item first, then interact with Local pane.
        let _ = ui.process_message(SftpUiMsg::ClickRemoteRow {
            key,
            path: "/srv/r.txt".into(),
            modifiers: SelectionModifiers::PLAIN,
        });
        let _ = ui.process_message(SftpUiMsg::ClickLocalRow {
            key,
            path: PathBuf::from("/local/a.rs"),
            modifiers: SelectionModifiers::PLAIN,
        });
        let _ = ui.process_message(SftpUiMsg::ClickLocalRow {
            key,
            path: PathBuf::from("/local/c.rs"),
            modifiers: SelectionModifiers::RANGE,
        });
        let snap = shared.ensure_instance(key);
        assert_eq!(snap.active_pane, SftpPaneFocus::Local);
        assert_eq!(snap.selected_local_count(), 3);
        assert!(!snap.is_local_selected(Path::new("/local/..")));

        // While Local pane is active, Delete key MUST NOT trigger remote delete!
        let del_key = Keystroke::parse("delete").unwrap();
        assert!(ui.process_key_down(&del_key).is_none());
        assert_eq!(shared.ensure_instance(key).pending_delete.len(), 0);

        // Right-clicking selected local item preserves 3-item local selection.
        let _ = ui.process_message(SftpUiMsg::OpenLocalContextMenu {
            key,
            target_path: Some(PathBuf::from("/local/b.rs")),
            anchor_x: 50.0,
            anchor_y: 60.0,
        });
        assert_eq!(shared.ensure_instance(key).selected_local_count(), 3);
        assert!(shared.has_open_context_menu());

        // Close context menu and verify Escape clears ONLY local selection.
        let esc = Keystroke::parse("escape").unwrap();
        assert!(ui.process_key_down(&esc).is_some()); // closes context menu
        assert!(ui.process_key_down(&esc).is_some()); // clears local selection
        assert_eq!(shared.ensure_instance(key).selected_local_count(), 0);
        assert_eq!(shared.ensure_instance(key).selected_remote_count(), 1);
    }

    #[tokio::test]
    async fn batch_delete_deletes_files_and_recursive_dirs_and_handles_partial_failure() {
        use pawsh_ssh::sftp::protocol::{
            FileAttributes, PacketReader, PacketWriter, SSH_FX_EOF, SSH_FX_NO_SUCH_FILE, SSH_FX_OK,
            SSH_FX_PERMISSION_DENIED, SSH_FXP_ATTRS, SSH_FXP_CLOSE, SSH_FXP_HANDLE, SSH_FXP_INIT,
            SSH_FXP_LSTAT, SSH_FXP_NAME, SSH_FXP_OPENDIR, SSH_FXP_READDIR, SSH_FXP_REMOVE,
            SSH_FXP_RMDIR, SSH_FXP_STAT, SSH_FXP_STATUS, SSH_FXP_VERSION, read_packet,
            write_packet,
        };
        use std::collections::HashMap;

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!("pawsh-sftp-batch-del-{nonce}"));
        let remote_root = base.join("remote");
        std::fs::create_dir_all(remote_root.join("folder_a").join("nested")).unwrap();
        std::fs::write(remote_root.join("alpha.txt"), b"alpha").unwrap();
        std::fs::write(remote_root.join("beta.txt"), b"beta").unwrap();
        std::fs::write(remote_root.join("protected.txt"), b"locked").unwrap();
        std::fs::write(remote_root.join("keep.txt"), b"keep").unwrap();
        std::fs::write(
            remote_root.join("folder_a").join("nested").join("deep.txt"),
            b"deep",
        )
        .unwrap();

        let (client_io, mut server_io) = tokio::io::duplex(64 * 1024);
        let srv_root = remote_root.clone();
        let srv_task = tokio::spawn(async move {
            let resolve = |remote: &str| -> PathBuf {
                let trimmed = remote.trim_start_matches('/');
                if trimmed.is_empty() || trimmed == "." {
                    srv_root.clone()
                } else {
                    srv_root.join(trimmed)
                }
            };
            let status_pkt = |id: u32, code: u32, msg: &str| -> Vec<u8> {
                let mut w = PacketWriter::new(SSH_FXP_STATUS);
                w.write_u32(id);
                w.write_u32(code);
                w.write_str(msg);
                w.write_str("en");
                w.finish()
            };

            let init = read_packet(&mut server_io).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            write_packet(&mut server_io, &ver.finish()).await.unwrap();

            let mut dir_handles: HashMap<Vec<u8>, Option<Vec<(String, PathBuf)>>> = HashMap::new();
            let mut next_h = 1u32;

            while let Ok(pkt) = read_packet(&mut server_io).await {
                let mut r = PacketReader::new(&pkt.payload);
                let Ok(id) = r.read_u32() else { break };
                let reply = match pkt.packet_type {
                    SSH_FXP_STAT | SSH_FXP_LSTAT => {
                        let p = r.read_str().unwrap_or_default();
                        match std::fs::metadata(resolve(&p)) {
                            Ok(meta) => {
                                let mode = if meta.is_dir() { 0o040755 } else { 0o100644 };
                                let mut w = PacketWriter::new(SSH_FXP_ATTRS);
                                w.write_u32(id);
                                w.write_attrs(&FileAttributes {
                                    size: Some(if meta.is_dir() { 0 } else { meta.len() }),
                                    permissions: Some(mode),
                                    ..Default::default()
                                });
                                w.finish()
                            }
                            Err(e) => status_pkt(id, SSH_FX_NO_SUCH_FILE, &e.to_string()),
                        }
                    }
                    SSH_FXP_OPENDIR => {
                        let p = r.read_str().unwrap_or_default();
                        match std::fs::read_dir(resolve(&p)) {
                            Ok(rd) => {
                                let items = rd
                                    .flatten()
                                    .map(|e| {
                                        (e.file_name().to_string_lossy().into_owned(), e.path())
                                    })
                                    .collect();
                                let h = format!("d{next_h}").into_bytes();
                                next_h += 1;
                                dir_handles.insert(h.clone(), Some(items));
                                let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                                w.write_u32(id);
                                w.write_bytes(&h);
                                w.finish()
                            }
                            Err(e) => status_pkt(id, SSH_FX_NO_SUCH_FILE, &e.to_string()),
                        }
                    }
                    SSH_FXP_READDIR => {
                        let h = r.read_bytes().unwrap_or_default();
                        match dir_handles.get_mut(&h).and_then(Option::take) {
                            Some(items) if !items.is_empty() => {
                                let mut w = PacketWriter::new(SSH_FXP_NAME);
                                w.write_u32(id);
                                w.write_u32(u32::try_from(items.len()).unwrap_or(u32::MAX));
                                for (name, lp) in items {
                                    let meta = std::fs::metadata(&lp).ok();
                                    let is_dir =
                                        meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
                                    let size = meta
                                        .as_ref()
                                        .map_or(0, |m| if is_dir { 0 } else { m.len() });
                                    w.write_str(&name);
                                    w.write_str(&name);
                                    w.write_attrs(&FileAttributes {
                                        size: Some(size),
                                        permissions: Some(if is_dir { 0o040755 } else { 0o100644 }),
                                        ..Default::default()
                                    });
                                }
                                w.finish()
                            }
                            _ => status_pkt(id, SSH_FX_EOF, "eof"),
                        }
                    }
                    SSH_FXP_REMOVE => {
                        let p = r.read_str().unwrap_or_default();
                        if p.ends_with("protected.txt") {
                            status_pkt(id, SSH_FX_PERMISSION_DENIED, "permission denied")
                        } else {
                            match std::fs::remove_file(resolve(&p)) {
                                Ok(()) => status_pkt(id, SSH_FX_OK, "ok"),
                                Err(e) => status_pkt(id, SSH_FX_NO_SUCH_FILE, &e.to_string()),
                            }
                        }
                    }
                    SSH_FXP_RMDIR => {
                        let p = r.read_str().unwrap_or_default();
                        match std::fs::remove_dir(resolve(&p)) {
                            Ok(()) => status_pkt(id, SSH_FX_OK, "ok"),
                            Err(e) => status_pkt(id, 4, &e.to_string()),
                        }
                    }
                    SSH_FXP_CLOSE => {
                        let h = r.read_bytes().unwrap_or_default();
                        dir_handles.remove(&h);
                        status_pkt(id, SSH_FX_OK, "ok")
                    }
                    _ => status_pkt(id, 8, "unsupported"),
                };
                if write_packet(&mut server_io, &reply).await.is_err() {
                    break;
                }
            }
        });

        let client = pawsh_ssh::SftpClient::from_stream(client_io).await.unwrap();
        let shared = Arc::new(SftpSharedState::with_session_registry_and_history(
            Arc::new(SshSessionRegistry::new()),
            Arc::new(TransferHistoryStore::in_memory()),
        ));
        shared.activate(None, None);
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let sid = SessionId::new();
        let key = SftpInstanceKey::BoundDrawer;
        shared.set_bound_connected_with_client_for_test(key, sid, "ops@prod", "/", client);
        assert!(shared.sync_remote_dir_once(key).await);

        // Part A: Multi-select `alpha.txt` + recursive directory `folder_a`, confirm via Enter.
        let _ = ui.process_message(SftpUiMsg::ClickRemoteRow {
            key,
            path: "/alpha.txt".into(),
            modifiers: SelectionModifiers::PLAIN,
        });
        let _ = ui.process_message(SftpUiMsg::ClickRemoteRow {
            key,
            path: "/folder_a".into(),
            modifiers: SelectionModifiers::TOGGLE,
        });
        assert_eq!(shared.ensure_instance(key).selected_remote_count(), 2);

        let _ = ui.process_message(SftpUiMsg::RequestDeleteSelected(key));
        assert_eq!(shared.ensure_instance(key).pending_delete.len(), 2);
        assert!(shared.has_open_modal());

        // Confirm with Enter key in the delete confirmation modal.
        let enter = Keystroke::parse("enter").unwrap();
        assert!(ui.process_key_down(&enter).is_some());
        assert!(!shared.has_open_modal());

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            let s = shared.ensure_instance(key);
            if !s.remote_loading
                && s.status_banner.is_some()
                && !s.remote_entries.iter().any(|e| e.name == "alpha.txt")
                && !s.remote_entries.iter().any(|e| e.name == "folder_a")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }

        assert!(!remote_root.join("alpha.txt").exists());
        assert!(!remote_root.join("folder_a").exists());
        assert!(remote_root.join("keep.txt").exists());
        let after_a = shared.ensure_instance(key);
        assert_eq!(after_a.selected_remote_count(), 0);
        let (is_err_a, msg_a) = after_a.status_banner.expect("batch delete success banner");
        assert!(!is_err_a, "expected success banner, got error: {msg_a}");
        assert!(
            msg_a.contains('2'),
            "banner should mention count 2: {msg_a}"
        );

        // Part B: Partial failure — multi-select `beta.txt` (deletable) + `protected.txt` (denied).
        shared.clear_banner(key);
        let _ = ui.process_message(SftpUiMsg::ClickRemoteRow {
            key,
            path: "/beta.txt".into(),
            modifiers: SelectionModifiers::PLAIN,
        });
        let _ = ui.process_message(SftpUiMsg::ClickRemoteRow {
            key,
            path: "/protected.txt".into(),
            modifiers: SelectionModifiers::TOGGLE,
        });
        let _ = ui.process_message(SftpUiMsg::RequestDeleteSelected(key));
        let _ = ui.process_message(SftpUiMsg::ConfirmDelete(key));

        let deadline_b = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline_b {
            let s = shared.ensure_instance(key);
            if !s.remote_loading
                && s.status_banner.is_some()
                && !s.remote_entries.iter().any(|e| e.name == "beta.txt")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }

        assert!(!remote_root.join("beta.txt").exists());
        assert!(remote_root.join("protected.txt").exists());
        assert!(remote_root.join("keep.txt").exists());
        let after_b = shared.ensure_instance(key);
        let (is_err_b, msg_b) = after_b
            .status_banner
            .as_ref()
            .expect("partial failure banner");
        assert!(*is_err_b, "partial failure must be flagged as error");
        assert!(
            msg_b.contains("protected.txt"),
            "partial failure banner must name failing item: {msg_b}"
        );
        // Deleted item pruned cleanly; failed item remains selected so user sees what failed.
        assert!(!after_b.is_remote_selected("/beta.txt"));
        assert!(after_b.is_remote_selected("/protected.txt"));
        assert_eq!(after_b.selected_remote_count(), 1);

        // Part C: Defense-in-depth — `spawn_delete_batch` with `..` is a safe no-op.
        shared.spawn_delete_batch(key, vec![make_remote_entry("..", "/..", true, 0)]);
        assert!(remote_root.join("keep.txt").exists());

        shared.disconnect_instance(key);
        srv_task.abort();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[gpui_kit::test]
    fn gpui_sftp_drawer_and_workspace_render_multi_select_context_menu_and_delete_modal(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{Context, IntoElement, Render, Window};

        struct SftpRenderHarness {
            snap: SftpInstanceSnapshot,
            drawer: bool,
        }

        impl Render for SftpRenderHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let theme = pawsh_ui::ResolvedTheme::core_default();
                let i18n = pawsh_core::I18nRegistry::with_locale(Locale::En).snapshot();
                let terminal_settings = pawsh_config::TerminalSettings::default();
                let commands = pawsh_plugin_api::CommandRegistry::new();
                let services = pawsh_plugin_api::ServiceRegistry::new();
                let motion = MotionPolicy::instant();
                let view = WorkspaceRenderView {
                    window_id: pawsh_core::WindowId::new(),
                    theme: &theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: pawsh_core::ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &terminal_settings,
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
                    viewport_size: gpui_kit::size(px(1200.0), px(800.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &services,
                };
                let panel = TransferPanelView {
                    transfers: &[],
                    history: &[],
                    expanded: false,
                    show_history: false,
                };
                let sink = pawsh_ui::host_action_sink(|_, _, _| {});
                if self.drawer {
                    view::render_drawer(&self.snap, &panel, &[], &[], None, 380, 1.0, &view, &sink)
                } else {
                    view::render_workspace_view(&self.snap, &panel, &[], &[], None, &view, &sink)
                }
            }
        }

        let shared = Arc::new(SftpSharedState::with_session_registry_and_history(
            Arc::new(SshSessionRegistry::new()),
            Arc::new(TransferHistoryStore::in_memory()),
        ));
        shared.activate(None, None);
        let sid = SessionId::new();
        let key = SftpInstanceKey::BoundDrawer;
        shared.set_bound_connected_for_test(key, sid, "ops@prod", "/srv");
        {
            let mut guard = shared.instances.write();
            let pane = guard.get_mut(&key).unwrap();
            pane.local_loaded_once = true;
            pane.snap.remote_entries = vec![
                make_remote_entry("logs", "/srv/logs", true, 0),
                make_remote_entry("a.txt", "/srv/a.txt", false, 128),
                make_remote_entry("b.txt", "/srv/b.txt", false, 256),
            ];
        }
        shared.select_all_remote(key);
        shared.open_remote_context_menu(key, Some("/srv/a.txt".into()), 240.0, 160.0);
        let snap_ctx = shared.ensure_instance(key);
        assert_eq!(snap_ctx.selected_remote_count(), 3);
        assert!(snap_ctx.context_menu.is_some());

        // Render drawer with multi-selection + context menu open.
        let (_, vcx1) = cx.add_window_view(|_, _| SftpRenderHarness {
            snap: snap_ctx.clone(),
            drawer: true,
        });
        vcx1.run_until_parked();

        // Render workspace view with batch delete confirmation modal open.
        shared.request_delete_selected(key);
        let snap_del = shared.ensure_instance(key);
        assert_eq!(snap_del.pending_delete.len(), 3);
        let (_, vcx2) = cx.add_window_view(|_, _| SftpRenderHarness {
            snap: snap_del,
            drawer: false,
        });
        vcx2.run_until_parked();

        // Closing drawer clears browser focus, context menu, and pending delete cleanly.
        shared.set_drawer_open(true);
        shared.select_all_remote(key);
        shared.request_delete_selected(key);
        assert!(shared.has_open_modal());
        assert!(shared.has_focused_browser());
        shared.set_drawer_open(false);
        assert!(!shared.has_open_modal());
        assert!(!shared.has_focused_browser());
        assert!(!shared.has_open_context_menu());
    }

    #[gpui_kit::test]
    fn gpui_inactive_bound_tab_delete_modal_does_not_steal_input_or_confirm_on_enter(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{AppContext as _, Context, IntoElement, Render, Window, div};

        struct EmptyView;
        impl Render for EmptyView {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                div()
            }
        }

        let shared = Arc::new(SftpSharedState::with_session_registry_and_history(
            Arc::new(SshSessionRegistry::new()),
            Arc::new(TransferHistoryStore::in_memory()),
        ));
        shared.activate(None, None);
        let mut ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let sid_a = SessionId::new();
        let sid_term = SessionId::new();
        let key_tab = SftpInstanceKey::BoundTab(sid_a);
        let key_standalone = SftpInstanceKey::Standalone;

        shared.set_bound_connected_for_test(key_tab, sid_a, "ops@prod", "/srv");
        shared.set_bound_connected_for_test(key_standalone, sid_a, "ops@standalone", "/srv");
        {
            let mut guard = shared.instances.write();
            for key in [key_tab, key_standalone] {
                let pane = guard.get_mut(&key).unwrap();
                pane.local_loaded_once = true;
                pane.snap.remote_entries = vec![
                    make_remote_entry("a.txt", "/srv/a.txt", false, 10),
                    make_remote_entry("b.txt", "/srv/b.txt", false, 20),
                ];
            }
        }

        // Open delete confirmation on BoundTab(sid_a).
        shared.select_all_remote(key_tab);
        shared.request_delete_selected(key_tab);
        assert_eq!(shared.ensure_instance(key_tab).pending_delete.len(), 2);
        assert!(shared.has_open_modal());

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_locale(Locale::En).snapshot();
        let terminal_settings = pawsh_config::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let motion = MotionPolicy::instant();

        let term_tabs = vec![pawsh_ui::TabSummary {
            id: pawsh_core::TabId::new(),
            title: "SSH · prod".to_string(),
            transport_id: "pawsh.ssh".to_string(),
            icon_path: None,
            color_tag: None,
            connection_state: ConnectionState::Connected,
            pane_count: 1,
            is_active: true,
            focused_session_id: Some(sid_term),
            has_custom_title: false,
            is_plugin_view: false,
            running_command: None,
        }];
        let matching_sftp_tabs = vec![pawsh_ui::TabSummary {
            id: pawsh_core::TabId::new(),
            title: "SFTP · prod".to_string(),
            transport_id: PLUGIN_ID.to_string(),
            icon_path: None,
            color_tag: None,
            connection_state: ConnectionState::Connected,
            pane_count: 1,
            is_active: true,
            focused_session_id: Some(sid_a),
            has_custom_title: false,
            is_plugin_view: true,
            running_command: None,
        }];

        let term_view = WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &term_tabs,
            active_tab: term_tabs[0].id,
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(px(1200.0), px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };
        let active_sftp_view = WorkspaceRenderView {
            window_id: term_view.window_id,
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &matching_sftp_tabs,
            active_tab: matching_sftp_tabs[0].id,
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(px(1200.0), px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        // While terminal tab is active, hidden BoundTab delete modal must NOT steal input.
        assert!(!ui.wants_input(&term_view));
        assert!(ui.wants_input(&active_sftp_view));

        let window_handle = cx.open_window(gpui_kit::size(px(800.0), px(600.0)), |_, _| EmptyView);
        cx.run_until_parked();
        let enter = Keystroke::parse("enter").unwrap();

        cx.update_window(window_handle.into(), |_, window, cx| {
            // Pressing Enter while on the terminal tab must NOT be consumed or confirm delete.
            assert!(ui.handle_key_down(&enter, &term_view, window, cx).is_none());
            assert_eq!(shared.ensure_instance(key_tab).pending_delete.len(), 2);

            // Also verify Standalone delete modal survives ActiveTabChanged while BoundTab cancels.
            shared.select_all_remote(key_standalone);
            shared.request_delete_selected(key_standalone);
            assert_eq!(
                shared.ensure_instance(key_standalone).pending_delete.len(),
                2
            );

            let _ = ui.handle_event(
                &HostEvent::ActiveTabChanged(pawsh_core::TabId::new()),
                window,
                cx,
            );
            assert_eq!(shared.ensure_instance(key_tab).pending_delete.len(), 0);
            assert_eq!(
                shared.ensure_instance(key_standalone).pending_delete.len(),
                2
            );
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn gpui_workspace_outside_click_clears_focus_and_portals_context_menu(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{
            AppContext as _, Context, IntoElement, MouseButton, MouseDownEvent, PlatformInput,
            Render, Window, div, point,
        };
        use std::cell::RefCell;
        use std::rc::Rc;

        struct OffsetWorkspaceHarness {
            snap: SftpInstanceSnapshot,
            shared: Arc<SftpSharedState>,
            cleared: Rc<RefCell<Vec<SftpInstanceKey>>>,
        }

        impl Render for OffsetWorkspaceHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let theme = pawsh_ui::ResolvedTheme::core_default();
                let i18n = pawsh_core::I18nRegistry::with_locale(Locale::En).snapshot();
                let terminal_settings = pawsh_config::TerminalSettings::default();
                let commands = pawsh_plugin_api::CommandRegistry::new();
                let services = pawsh_plugin_api::ServiceRegistry::new();
                let motion = MotionPolicy::instant();
                let view = WorkspaceRenderView {
                    window_id: pawsh_core::WindowId::new(),
                    theme: &theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: pawsh_core::ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &terminal_settings,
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
                    viewport_size: gpui_kit::size(px(1200.0), px(800.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &services,
                };
                let panel = TransferPanelView {
                    transfers: &[],
                    history: &[],
                    expanded: false,
                    show_history: false,
                };
                let shared = Arc::clone(&self.shared);
                let cleared = Rc::clone(&self.cleared);
                let sink = pawsh_ui::host_action_sink(move |action, _, _| {
                    if let HostAction::PluginMessage { payload, .. } = action
                        && let Ok(msg) = payload.downcast::<SftpUiMsg>()
                    {
                        match *msg {
                            SftpUiMsg::ClearBrowserFocus(k) => {
                                cleared.borrow_mut().push(k);
                                shared.clear_browser_focus(k);
                            }
                            SftpUiMsg::OpenLocalContextMenu {
                                key,
                                target_path,
                                anchor_x,
                                anchor_y,
                            } => {
                                shared.open_local_context_menu(
                                    key,
                                    target_path,
                                    anchor_x,
                                    anchor_y,
                                );
                            }
                            _ => {}
                        }
                    }
                });

                // Simulate workbench chrome: 40px top titlebar + 240px left sidebar.
                div()
                    .w(px(1200.0))
                    .h(px(800.0))
                    .flex()
                    .flex_col()
                    .child(div().w_full().h(px(40.0)))
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .flex()
                            .flex_row()
                            .child(div().w(px(240.0)).h_full())
                            .child(div().flex_1().h_full().child(view::render_workspace_view(
                                &self.snap,
                                &panel,
                                &[],
                                &[],
                                None,
                                &view,
                                &sink,
                            ))),
                    )
            }
        }

        let shared = Arc::new(SftpSharedState::with_session_registry_and_history(
            Arc::new(SshSessionRegistry::new()),
            Arc::new(TransferHistoryStore::in_memory()),
        ));
        shared.activate(None, None);
        let sid = SessionId::new();
        let key = SftpInstanceKey::BoundTab(sid);
        shared.set_bound_connected_for_test(key, sid, "ops@prod", "/srv");
        {
            let mut guard = shared.instances.write();
            let pane = guard.get_mut(&key).unwrap();
            pane.local_loaded_once = true;
            pane.snap.local_dir = PathBuf::from("/local/work");
            pane.snap.local_showing_drives = false;
            pane.snap.local_entries = vec![
                LocalEntry {
                    name: "..".into(),
                    path: PathBuf::from("/local"),
                    is_dir: true,
                    size: 0,
                    modified_secs: None,
                },
                LocalEntry {
                    name: "one.txt".into(),
                    path: PathBuf::from("/local/work/one.txt"),
                    is_dir: false,
                    size: 12,
                    modified_secs: None,
                },
                LocalEntry {
                    name: "two.txt".into(),
                    path: PathBuf::from("/local/work/two.txt"),
                    is_dir: false,
                    size: 24,
                    modified_secs: None,
                },
            ];
        }

        shared.select_all_local(key);
        assert_eq!(shared.ensure_instance(key).selected_local_count(), 2);
        assert_eq!(shared.focused_browser_instance(), Some(key));

        let cleared: Rc<RefCell<Vec<SftpInstanceKey>>> = Rc::new(RefCell::new(Vec::new()));
        let cleared_ref = Rc::clone(&cleared);
        let shared_ref = Arc::clone(&shared);
        let snap_initial = shared.ensure_instance(key);
        let window_handle = cx.open_window(gpui_kit::size(px(1200.0), px(800.0)), |_, _| {
            OffsetWorkspaceHarness {
                snap: snap_initial,
                shared: shared_ref,
                cleared: cleared_ref,
            }
        });
        cx.run_until_parked();

        // Paint once so workspace_focus_guard captures root_bounds (x: 240..1200, y: 40..800).
        cx.update_window(window_handle.into(), |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();

        // Click inside the workspace bounds (x=400, y=150): must NOT clear browser focus.
        cx.update_window(window_handle.into(), |_, window, cx| {
            let _ = window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: point(px(400.0), px(150.0)),
                    modifiers: gpui_kit::Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
        })
        .unwrap();
        assert!(cleared.borrow().is_empty());
        assert_eq!(shared.focused_browser_instance(), Some(key));

        // Click outside workspace bounds inside the 240px left sidebar (x=80, y=150): must clear focus!
        cx.update_window(window_handle.into(), |_, window, cx| {
            let _ = window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: point(px(80.0), px(150.0)),
                    modifiers: gpui_kit::Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
        })
        .unwrap();
        assert_eq!(cleared.borrow().as_slice(), &[key]);
        assert_eq!(shared.focused_browser_instance(), None);

        // Right-click on the local `..` row (first row of left pane): must NOT wipe selection or open menu.
        // Local pane starts around x=240..720; first row sits below header/conn/toolbar/nav (~y=215..270).
        // Let's also verify portaled context menu renders cleanly inside the offset workspace.
        shared.open_local_context_menu(
            key,
            Some(PathBuf::from("/local/work/one.txt")),
            360.0,
            260.0,
        );
        let snap_with_menu = shared.ensure_instance(key);
        assert_eq!(snap_with_menu.selected_local_count(), 2);
        assert!(snap_with_menu.context_menu.is_some());
        cx.update_window(window_handle.into(), |root_view, window, cx| {
            let _ = root_view
                .downcast::<OffsetWorkspaceHarness>()
                .map(|entity| {
                    entity.update(cx, |harness, _| {
                        harness.snap = snap_with_menu;
                    });
                });
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }

    #[test]
    fn set_input_text_updates_active_local_path_inputs_and_ignores_inactive() {
        let shared = Arc::new(SftpSharedState::new());
        shared.activate(None, None);
        let ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let key = SftpInstanceKey::Standalone;

        // No-op when no active input bar is open
        let _ = ui.process_message(SftpUiMsg::SetInputText {
            key,
            text: "/should/be/ignored".into(),
        });
        assert_eq!(shared.ensure_instance(key).input_buffer, "");

        // LocalPath, UploadLocalPath, and ExternalEditor modes all update input_edit & input_buffer
        for (mode, picked) in [
            (SftpActiveInput::LocalPath, "/Users/dev/projects"),
            (
                SftpActiveInput::UploadLocalPath,
                "/Users/dev/archive.tar.gz",
            ),
            (SftpActiveInput::ExternalEditor, "/usr/bin/code"),
        ] {
            let _ = ui.process_message(SftpUiMsg::FocusInput {
                key,
                input: mode,
                initial: String::new(),
            });
            let actions = ui.process_message(SftpUiMsg::SetInputText {
                key,
                text: picked.to_string(),
            });
            assert!(
                actions
                    .iter()
                    .any(|a| matches!(a, HostAction::NotifyPluginUi))
            );
            let snap = shared.ensure_instance(key);
            assert_eq!(snap.input_edit.text(), picked);
            assert_eq!(snap.input_buffer, picked);
            assert!(shared.focused_input().is_some());
        }
    }

    #[test]
    fn drawer_delete_confirm_modal_blocks_terminal_ime_and_swallows_committed_text() {
        let shared = Arc::new(SftpSharedState::with_session_registry(Arc::new(
            SshSessionRegistry::new(),
        )));
        shared.activate(None, None);
        shared.set_drawer_open(true);
        let mut ui = SftpUiPlugin::with_shared(Arc::clone(&shared));
        let key = SftpInstanceKey::BoundDrawer;
        let _ = shared.ensure_instance(key);
        shared.request_delete(
            key,
            SftpDirEntry {
                name: "old.log".to_string(),
                path: "/tmp/old.log".to_string(),
                longname: String::new(),
                metadata: SftpMetadata {
                    kind: SftpFileKind::File,
                    size: 10,
                    permissions: 0o644,
                    uid: None,
                    gid: None,
                    mtime: None,
                    atime: None,
                },
            },
        );

        let theme = pawsh_ui::ResolvedTheme::core_default();
        let i18n = pawsh_core::I18nRegistry::with_core_bundles(Locale::En).snapshot();
        let terminal_settings = pawsh_ui::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let motion = MotionPolicy::instant();
        let make_view = |settings_open: bool| WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &terminal_settings,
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
            viewport_size: gpui_kit::size(px(1200.0), px(800.0)),
            active_overlay: None,
            active_popover: None,
            settings_open,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };

        let view = make_view(false);
        assert!(
            ui.blocks_terminal_ime(&view),
            "SFTP drawer Delete Confirm modal must block terminal IME fallback"
        );
        assert!(
            ui.handle_text_input("should-not-leak-to-terminal", &view)
                .is_some(),
            "SFTP drawer Delete Confirm modal must consume committed IME text"
        );

        let settings_view = make_view(true);
        assert!(!ui.blocks_terminal_ime(&settings_view));
        assert!(ui.handle_text_input("ignored", &settings_view).is_none());
    }
}
