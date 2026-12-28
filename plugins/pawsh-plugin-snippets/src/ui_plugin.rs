//! GPUI 0.3 UI companion plugin (`SnippetsUiPlugin`) for `pawsh.snippets`.

use crate::drawer;
use crate::group_ui;
use crate::host_group::format_run_report_markdown;
use crate::i18n;
use crate::io_format::{apply_import, preview_import};
use crate::modals;
use crate::model::{ExecutionMode, is_same_or_descendant_folder};
use crate::search::{SnippetFilter, search_snippets};
use crate::state::{
    DrawerInputFocus, HostGroupConfirmState, ImportExportModalState, ImportExportTab,
    LaunchSnippetRequest, SnippetEditorState, SnippetsMessage, SnippetsSharedState,
    collect_broadcast_session_ids,
};
use crate::{
    CAPABILITIES, CMD_IMPORT_EXPORT, CMD_NEW_SNIPPET, CMD_QUICK_RUN, CMD_RUN_ON_GROUP,
    CMD_TOGGLE_DRAWER, OVERLAY_EDITOR, OVERLAY_HOST_GROUP_CONFIRM, OVERLAY_HOST_GROUP_SUMMARY,
    OVERLAY_IMPORT_EXPORT, OVERLAY_PARAM_PROMPT, OVERLAY_QUICK_RUN, PLUGIN_ID,
};
use gpui_kit::{AnyElement, App, Keystroke, ScrollStrategy, Task, Window};
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, HookFlags, HostAction, HostEvent, OverlayId, PluginCapabilities,
    TitlebarButtonDescriptor, TitlebarSlot,
};
use pawsh_ui::components::{TextEditOutcome, VirtualScrollHandle};
use pawsh_ui::motion::{MotionPolicy, PresenceController};
use pawsh_ui::{HostActionSink, IconName, SidebarRenderOutput, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::path::Path;
use std::sync::Arc;

/// GPUI 0.3 UI companion plugin for `pawsh.snippets`.
pub struct SnippetsUiPlugin {
    pub(crate) shared: Arc<SnippetsSharedState>,
    pub(crate) drawer_presence: PresenceController,
    pub(crate) group_refresh_task: Option<Task<()>>,
    pub(crate) quick_run_scroll: VirtualScrollHandle,
}

impl SnippetsUiPlugin {
    pub fn with_shared(shared: Arc<SnippetsSharedState>) -> Self {
        let open = shared.is_drawer_open();
        Self {
            shared,
            drawer_presence: PresenceController::new(open, &MotionPolicy::instant()),
            group_refresh_task: None,
            quick_run_scroll: VirtualScrollHandle::new(),
        }
    }

    pub fn shared(&self) -> &Arc<SnippetsSharedState> {
        &self.shared
    }

    /// Pure message handler callable from GPUI `handle_message` and headless unit tests.
    pub fn process_message(&self, msg: SnippetsMessage) -> Vec<HostAction> {
        let mut guard = self.shared.write();
        match msg {
            SnippetsMessage::ToggleDrawer => {
                guard.drawer_open = !guard.drawer_open;
                guard.config.drawer_open = guard.drawer_open;
                if guard.drawer_open {
                    guard.drawer_focus = Some(DrawerInputFocus::Search);
                } else {
                    guard.drawer_focus = None;
                }
                vec![guard.save_config_action(), HostAction::NotifyPluginUi]
            }
            SnippetsMessage::CloseDrawer => {
                guard.drawer_open = false;
                guard.config.drawer_open = false;
                guard.drawer_focus = None;
                vec![guard.save_config_action(), HostAction::NotifyPluginUi]
            }
            SnippetsMessage::FocusDrawerInput(focus) => {
                guard.drawer_focus = focus;
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetDrawerSelection {
                focus,
                anchor,
                cursor,
            } => {
                guard.drawer_focus = Some(focus);
                match focus {
                    DrawerInputFocus::Search => guard.search_edit.set_selection(anchor, cursor),
                    DrawerInputFocus::NewFolder => {
                        guard.new_folder_edit.set_selection(anchor, cursor);
                    }
                    DrawerInputFocus::RenameFolder => {
                        if let Some((_, edit)) = guard.renaming_folder.as_mut() {
                            edit.set_selection(anchor, cursor);
                        }
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ClearSearch => {
                guard.search_edit.clear();
                guard.drawer_focus = Some(DrawerInputFocus::Search);
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ToggleFavoritesFilter => {
                guard.favorites_only = !guard.favorites_only;
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SelectFolder(folder) => {
                guard.selected_folder = folder;
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ToggleFolderCollapsed(path) => {
                if !guard.collapsed_folders.remove(&path) {
                    guard.collapsed_folders.insert(path);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::StartNewFolder => {
                guard.creating_folder = true;
                guard.renaming_folder = None;
                guard.new_folder_edit.clear();
                guard.drawer_focus = Some(DrawerInputFocus::NewFolder);
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SubmitNewFolder => {
                let raw = guard.new_folder_edit.text().to_string();
                match guard.config.create_folder(&raw) {
                    Ok(created) => {
                        guard.creating_folder = false;
                        guard.new_folder_edit.clear();
                        guard.drawer_focus = None;
                        guard.selected_folder = Some(created.clone());
                        guard.last_status = Some(
                            pawsh_core::global_i18n()
                                .fmt(i18n::SnippetsKey::status_folder_created(&created)),
                        );
                        vec![guard.save_config_action(), HostAction::NotifyPluginUi]
                    }
                    Err(err) => {
                        guard.last_status = Some(err);
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            SnippetsMessage::CancelNewFolder => {
                guard.creating_folder = false;
                guard.new_folder_edit.clear();
                guard.drawer_focus = None;
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::StartRenameFolder(path) => {
                guard.creating_folder = false;
                guard.renaming_folder = Some((path.clone(), pawsh_ui::TextEditState::new(path)));
                guard.drawer_focus = Some(DrawerInputFocus::RenameFolder);
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SubmitRenameFolder => {
                let Some((old_path, edit)) = guard.renaming_folder.take() else {
                    return Vec::new();
                };
                let new_raw = edit.text().to_string();
                match guard.config.rename_folder(&old_path, &new_raw) {
                    Ok(new_path) => {
                        if guard.selected_folder.as_deref() == Some(old_path.as_str()) {
                            guard.selected_folder = Some(new_path.clone());
                        }
                        guard.drawer_focus = None;
                        guard.last_status = Some(
                            pawsh_core::global_i18n()
                                .fmt(i18n::SnippetsKey::status_folder_renamed(&new_path)),
                        );
                        vec![guard.save_config_action(), HostAction::NotifyPluginUi]
                    }
                    Err(err) => {
                        guard.last_status = Some(err);
                        guard.drawer_focus = None;
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            SnippetsMessage::CancelRenameFolder => {
                guard.renaming_folder = None;
                guard.drawer_focus = None;
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::DeleteFolder {
                path,
                delete_snippets,
            } => {
                if guard.config.delete_folder(&path, delete_snippets) {
                    if guard.selected_folder.as_deref().is_some_and(|sel| {
                        !sel.is_empty() && is_same_or_descendant_folder(sel, &path)
                    }) {
                        guard.selected_folder = None;
                    }
                    guard.last_status = Some(
                        pawsh_core::global_i18n()
                            .fmt(i18n::SnippetsKey::status_folder_deleted(&path)),
                    );
                    vec![guard.save_config_action(), HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            SnippetsMessage::OpenNewSnippetModal => {
                let initial_folder = guard.selected_folder.as_deref().filter(|s| !s.is_empty());
                guard.editor = Some(SnippetEditorState::new_empty(initial_folder));
                guard.drawer_focus = None;
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_EDITOR)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SnippetsMessage::OpenEditSnippetModal(id) => {
                let Some(entry) = guard.config.snippets.iter().find(|s| s.id == id).cloned() else {
                    return Vec::new();
                };
                guard.editor = Some(SnippetEditorState::from_entry(&entry));
                guard.drawer_focus = None;
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_EDITOR)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SnippetsMessage::ToggleFavorite(id) => {
                if guard.config.toggle_favorite(&id) {
                    vec![guard.save_config_action(), HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            SnippetsMessage::DeleteSnippet(id) => {
                if guard.config.delete_snippet(&id) {
                    vec![guard.save_config_action(), HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            SnippetsMessage::LaunchSnippet(req) => {
                let mut actions = guard.launch_snippet(&req);
                let keeps_overlay = actions.iter().any(|a| {
                    matches!(
                        a,
                        HostAction::OpenOverlay(id)
                            if id.as_str() == OVERLAY_PARAM_PROMPT
                                || id.as_str() == OVERLAY_HOST_GROUP_CONFIRM
                    ) || matches!(a, HostAction::PluginMessage { plugin_id, .. } if plugin_id.as_str() == PLUGIN_ID)
                });
                if !keeps_overlay {
                    actions.insert(0, HostAction::CloseOverlay);
                }
                actions
            }
            SnippetsMessage::OpenQuickRun => {
                guard.quick_run_query.clear();
                guard.quick_run_selected = 0;
                guard.drawer_focus = None;
                self.quick_run_scroll.scroll_to_top();
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_QUICK_RUN)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SnippetsMessage::CloseQuickRun => {
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SnippetsMessage::FocusQuickRunSearch => vec![HostAction::NotifyPluginUi],
            SnippetsMessage::SetQuickRunSelection { anchor, cursor } => {
                guard.quick_run_query.set_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ClearQuickRunQuery => {
                guard.quick_run_query.clear();
                guard.quick_run_selected = 0;
                self.quick_run_scroll.scroll_to_top();
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetQuickRunMode(mode) => {
                guard.quick_run_mode = mode;
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SelectQuickRunIndex(idx) => {
                guard.quick_run_selected = idx;
                self.quick_run_scroll
                    .scroll_to_item(idx, ScrollStrategy::Nearest);
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::FocusParamIndex(idx) => {
                if let Some(p) = guard.param_prompt.as_mut()
                    && idx < p.inputs.len()
                {
                    p.focused_index = idx;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetParamSelection {
                index,
                anchor,
                cursor,
            } => {
                if let Some(p) = guard.param_prompt.as_mut()
                    && let Some(edit) = p.inputs.get_mut(index)
                {
                    p.focused_index = index;
                    edit.set_selection(anchor, cursor);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SelectParamChoice {
                index,
                choice_index,
            } => {
                if let Some(p) = guard.param_prompt.as_mut() {
                    p.select_choice(index, choice_index);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ToggleParamDropdown(idx) => {
                if let Some(p) = guard.param_prompt.as_mut() {
                    p.focused_index = idx;
                    p.open_dropdown_index = if p.open_dropdown_index == Some(idx) {
                        None
                    } else {
                        Some(idx)
                    };
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ToggleParamSaveDefaults => {
                if let Some(p) = guard.param_prompt.as_mut() {
                    p.save_defaults = !p.save_defaults;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetParamMode(mode) => {
                if let Some(p) = guard.param_prompt.as_mut() {
                    p.mode = mode;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ConfirmParamPrompt => guard.confirm_param_prompt(),
            SnippetsMessage::CancelParamPrompt => {
                guard.param_prompt = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SnippetsMessage::FocusEditorField(field) => {
                if let Some(ed) = guard.editor.as_mut() {
                    ed.focused_field = field;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetEditorSelection {
                field,
                anchor,
                cursor,
            } => {
                if let Some(ed) = guard.editor.as_mut() {
                    ed.focused_field = field;
                    ed.edit_for_mut(field).set_selection(anchor, cursor);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetEditorShell(shell) => {
                if let Some(ed) = guard.editor.as_mut() {
                    ed.shell_hint = shell;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetEditorOs(os) => {
                if let Some(ed) = guard.editor.as_mut() {
                    ed.os_hint = os;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ToggleEditorFavorite => {
                if let Some(ed) = guard.editor.as_mut() {
                    ed.favorite = !ed.favorite;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ToggleEditorAutoExecute => {
                if let Some(ed) = guard.editor.as_mut() {
                    ed.auto_execute = !ed.auto_execute;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SaveEditor => {
                let build_res = guard.editor.as_ref().map(SnippetEditorState::build_entry);
                match build_res {
                    Some(Ok(entry)) => {
                        guard.config.upsert_snippet(entry);
                        guard.editor = None;
                        vec![
                            HostAction::CloseOverlay,
                            guard.save_config_action(),
                            HostAction::NotifyPluginUi,
                        ]
                    }
                    Some(Err(err_key)) => {
                        if let Some(ed) = guard.editor.as_mut() {
                            ed.validation_error = Some(err_key.to_string());
                        }
                        vec![HostAction::NotifyPluginUi]
                    }
                    None => vec![HostAction::CloseOverlay],
                }
            }
            SnippetsMessage::CancelEditor => {
                guard.editor = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SnippetsMessage::OpenImportExport(tab) => {
                guard.drawer_focus = None;
                let mut st = guard.import_export.take().unwrap_or_default();
                st.tab = tab;
                st.error = None;
                guard.import_export = Some(st);
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_IMPORT_EXPORT)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SnippetsMessage::CloseImportExport => {
                guard.import_export = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetImportExportTab(tab) => {
                let st = guard
                    .import_export
                    .get_or_insert_with(ImportExportModalState::default);
                st.tab = tab;
                st.error = None;
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetExportFormat(fmt) => {
                if let Some(st) = guard.import_export.as_mut() {
                    st.export_format = fmt;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetExportScope(scope) => {
                if let Some(st) = guard.import_export.as_mut() {
                    st.export_scope = scope;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ImportFileLoaded(res) => {
                match res {
                    Ok((label, fmt, bundle)) => {
                        let preview = preview_import(&guard.config, bundle, label, fmt);
                        let st = guard
                            .import_export
                            .get_or_insert_with(ImportExportModalState::default);
                        st.tab = ImportExportTab::Import;
                        st.preview = Some(preview);
                        st.error = None;
                    }
                    Err(err) => {
                        let st = guard
                            .import_export
                            .get_or_insert_with(ImportExportModalState::default);
                        st.preview = None;
                        st.error = Some(err);
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ExportFileCompleted(res) => {
                match res {
                    Ok(status) => {
                        if let Some(st) = guard.import_export.as_mut() {
                            st.error = None;
                        }
                        guard.last_status = Some(status);
                    }
                    Err(err) => {
                        if let Some(st) = guard.import_export.as_mut() {
                            st.error = Some(err);
                        }
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetImportConflictMode(mode) => {
                if let Some(st) = guard.import_export.as_mut()
                    && let Some(prev) = st.preview.as_mut()
                {
                    prev.conflict_mode = mode;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ConfirmImport => {
                let Some(preview) = guard
                    .import_export
                    .as_mut()
                    .and_then(|st| st.preview.take())
                else {
                    return vec![HostAction::NotifyPluginUi];
                };
                let summary =
                    apply_import(&mut guard.config, &preview.bundle, preview.conflict_mode);
                guard.import_export = None;
                guard.last_status = Some(pawsh_core::global_i18n().fmt(
                    i18n::SnippetsKey::status_imported(
                        summary.added,
                        summary.overwritten,
                        summary.renamed,
                        summary.skipped,
                    ),
                ));
                vec![
                    HostAction::CloseOverlay,
                    guard.save_config_action(),
                    HostAction::NotifyPluginUi,
                ]
            }
            SnippetsMessage::OpenHostGroupConfirm {
                snippet_id,
                snippet_title,
                rendered_command,
            } => {
                drop(guard);
                let groups = self.shared.discover_ssh_host_groups();
                let interceptor = self.shared.command_interceptor();
                let confirm = HostGroupConfirmState::new(
                    snippet_id,
                    snippet_title,
                    rendered_command,
                    groups,
                    interceptor.as_deref(),
                );
                self.shared.write().group_confirm = Some(confirm);
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_GROUP_CONFIRM)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SnippetsMessage::SelectHostGroupIndex(idx) => {
                drop(guard);
                let interceptor = self.shared.command_interceptor();
                let mut g = self.shared.write();
                if let Some(confirm) = g.group_confirm.as_mut()
                    && idx < confirm.groups.len()
                {
                    confirm.selected_group_index = idx;
                    confirm.recompute_assessment(interceptor.as_deref());
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::AdjustGroupConcurrency(delta) => {
                if let Some(confirm) = guard.group_confirm.as_mut() {
                    confirm.adjust_concurrency(delta);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::AdjustGroupTimeout(delta) => {
                if let Some(confirm) = guard.group_confirm.as_mut() {
                    confirm.adjust_timeout(delta);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ToggleGroupRedact => {
                if let Some(confirm) = guard.group_confirm.as_mut() {
                    confirm.redact_output = !confirm.redact_output;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ToggleGroupCheckboxConfirm => {
                if let Some(confirm) = guard.group_confirm.as_mut() {
                    confirm.checkbox_confirmed = !confirm.checkbox_confirmed;
                    confirm.validation_error = None;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::FocusGroupTypedConfirm(focused) => {
                if let Some(confirm) = guard.group_confirm.as_mut() {
                    confirm.typed_confirm_focused = focused;
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetGroupTypedConfirmSelection { anchor, cursor } => {
                if let Some(confirm) = guard.group_confirm.as_mut() {
                    confirm.typed_confirm_focused = true;
                    confirm.typed_confirm.set_selection(anchor, cursor);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::CancelHostGroupConfirm => {
                guard.group_confirm = None;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SnippetsMessage::OpenHostGroupSummary => {
                vec![
                    HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_GROUP_SUMMARY)),
                    HostAction::NotifyPluginUi,
                ]
            }
            SnippetsMessage::CloseHostGroupSummary => {
                guard.group_summary.search_focused = false;
                vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]
            }
            SnippetsMessage::FocusGroupSummarySearch(focused) => {
                guard.group_summary.search_focused = focused;
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetGroupSummarySearchSelection { anchor, cursor } => {
                guard.group_summary.search_focused = true;
                guard.group_summary.search.set_selection(anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ClearGroupSummarySearch => {
                guard.group_summary.search.clear();
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetGroupSummaryFilter(filter) => {
                guard.group_summary.status_filter = filter;
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ToggleGroupHostExpanded(pid) => {
                if !guard.group_summary.expanded_hosts.remove(&pid) {
                    guard.group_summary.expanded_hosts.insert(pid);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::CancelHostGroupRun => {
                drop(guard);
                if let Some(run) = self.shared.active_group_run() {
                    run.cancel();
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::CopyGroupReport => {
                drop(guard);
                if let Some(run) = self.shared.active_group_run() {
                    let md = format_run_report_markdown(&run.snapshot());
                    self.shared.write().last_status = Some(
                        pawsh_core::global_i18n()
                            .msg(i18n::SnippetsKey::GroupStatusCopied)
                            .into_owned(),
                    );
                    vec![HostAction::WriteClipboard(md), HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            SnippetsMessage::CopyGroupHostOutput(pid) => {
                drop(guard);
                if let Some(run) = self.shared.active_group_run() {
                    let snap = run.snapshot();
                    if let Some(res) = snap.results.iter().find(|r| r.profile_id == pid) {
                        let mut text = String::new();
                        if !res.stdout.is_empty() {
                            text.push_str(&res.stdout);
                        }
                        if !res.stderr.is_empty() {
                            if !text.is_empty() {
                                text.push('\n');
                            }
                            text.push_str(&res.stderr);
                        }
                        if text.is_empty()
                            && let Some(err) = &res.error_message
                        {
                            text.push_str(err);
                        }
                        return vec![HostAction::WriteClipboard(text), HostAction::NotifyPluginUi];
                    }
                }
                Vec::new()
            }
            SnippetsMessage::GroupReportExportCompleted(res) => {
                match res {
                    Ok(status) => {
                        guard.group_summary.export_error = None;
                        guard.last_status = Some(status);
                    }
                    Err(err) => {
                        guard.group_summary.export_error = Some(err);
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            // Async picker & run triggers are handled with Window/App in `UiPlugin::handle_message`
            SnippetsMessage::TriggerExportPicker
            | SnippetsMessage::TriggerImportPicker
            | SnippetsMessage::ConfirmHostGroupRun
            | SnippetsMessage::RetryFailedHostGroup
            | SnippetsMessage::TriggerExportGroupReport { .. } => {
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    fn overlay_is(active_overlay: Option<&OverlayId>, expected: &str) -> bool {
        active_overlay.is_some_and(|id| id.as_str() == expected)
    }

    fn handle_quick_run_key(
        &self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        if key == "escape" {
            return Some(vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]);
        }

        {
            let mut guard = self.shared.write();
            match guard.quick_run_query.handle_keystroke(keystroke, cx, false) {
                TextEditOutcome::TextChanged => {
                    guard.quick_run_selected = 0;
                    self.quick_run_scroll.scroll_to_top();
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                TextEditOutcome::SelectionChanged => {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                TextEditOutcome::Ignored => {}
            }

            let filter = SnippetFilter {
                query: guard.quick_run_query.text().to_string(),
                ..SnippetFilter::default()
            };
            let results = search_snippets(&guard.config.snippets, &filter);

            if key == "down" || (key == "n" && mods.control && !mods.platform) {
                if !results.is_empty() {
                    guard.quick_run_selected = (guard.quick_run_selected + 1) % results.len();
                    self.quick_run_scroll
                        .scroll_to_item(guard.quick_run_selected, ScrollStrategy::Nearest);
                }
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            if key == "up" || (key == "p" && mods.control && !mods.platform) {
                if !results.is_empty() {
                    guard.quick_run_selected = if guard.quick_run_selected == 0 {
                        results.len() - 1
                    } else {
                        guard.quick_run_selected - 1
                    };
                    self.quick_run_scroll
                        .scroll_to_item(guard.quick_run_selected, ScrollStrategy::Nearest);
                }
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            if key == "enter" {
                if let Some(chosen) = results
                    .get(guard.quick_run_selected)
                    .or_else(|| results.first())
                {
                    let mode = if mods.shift {
                        ExecutionMode::Insert
                    } else {
                        guard.quick_run_mode
                    };
                    let req = LaunchSnippetRequest {
                        snippet_id: chosen.snippet.id.clone(),
                        mode,
                        active_session: view.active_session.map(|s| s.id),
                        target: view.active_session.map(|s| s.target.clone()),
                        session_title: view.active_session.map(|s| s.title.clone()),
                        cwd: view
                            .active_cursor
                            .and_then(|c| c.cwd.as_deref())
                            .map(ToString::to_string),
                        broadcast_targets: collect_broadcast_session_ids(view),
                    };
                    let mut actions = guard.launch_snippet(&req);
                    let keeps_overlay = actions.iter().any(|a| {
                        matches!(
                            a,
                            HostAction::OpenOverlay(id)
                                if id.as_str() == OVERLAY_PARAM_PROMPT
                                    || id.as_str() == OVERLAY_HOST_GROUP_CONFIRM
                        ) || matches!(a, HostAction::PluginMessage { plugin_id, .. } if plugin_id.as_str() == PLUGIN_ID)
                    });
                    if !keeps_overlay {
                        actions.insert(0, HostAction::CloseOverlay);
                    }
                    return Some(actions);
                }
                return Some(Vec::new());
            }
        }

        if mods.platform || mods.control {
            return None;
        }
        Some(Vec::new())
    }

    fn handle_param_prompt_key(
        &self,
        keystroke: &Keystroke,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        let mut guard = self.shared.write();
        let prompt = guard.param_prompt.as_mut()?;

        if key == "escape" {
            if prompt.open_dropdown_index.take().is_some() {
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            guard.param_prompt = None;
            return Some(vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]);
        }

        if key == "tab" {
            prompt.open_dropdown_index = None;
            if mods.shift {
                prompt.focus_prev();
            } else {
                prompt.focus_next();
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        // Full keyboard navigation when focused field is a Choice / Enum variable
        if prompt.is_focused_choice() {
            let idx = prompt.focused_index;
            if !mods.platform && !mods.control && !mods.alt {
                match key {
                    "left" | "up" | "h" | "k" => {
                        prompt.cycle_choice(idx, -1);
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    "right" | "down" | "l" | "j" => {
                        prompt.cycle_choice(idx, 1);
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    "space" => {
                        let is_long = prompt.vars.get(idx).is_some_and(|v| v.choices.len() > 5);
                        if is_long {
                            prompt.open_dropdown_index = if prompt.open_dropdown_index == Some(idx)
                            {
                                None
                            } else {
                                Some(idx)
                            };
                        } else {
                            prompt.cycle_choice(idx, 1);
                        }
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    "enter" => {
                        if prompt.open_dropdown_index.take().is_some() {
                            return Some(vec![HostAction::NotifyPluginUi]);
                        }
                        return Some(guard.confirm_param_prompt());
                    }
                    digit
                        if digit.len() == 1
                            && digit.as_bytes()[0].is_ascii_digit()
                            && digit != "0" =>
                    {
                        let choice_idx = usize::from(digit.as_bytes()[0] - b'1');
                        if prompt.select_choice(idx, choice_idx) {
                            return Some(vec![HostAction::NotifyPluginUi]);
                        }
                    }
                    _ => {}
                }
            }
            if mods.platform || mods.control {
                return None;
            }
            return Some(Vec::new());
        }

        if let Some(edit) = prompt.active_edit_mut() {
            match edit.handle_keystroke(keystroke, cx, false) {
                TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                TextEditOutcome::Ignored => {}
            }
        }

        if key == "enter" {
            return Some(guard.confirm_param_prompt());
        }
        if mods.platform || mods.control {
            return None;
        }
        Some(Vec::new())
    }

    fn handle_editor_key(&self, keystroke: &Keystroke, cx: &mut App) -> Option<Vec<HostAction>> {
        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        if key == "escape" {
            self.shared.write().editor = None;
            return Some(vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]);
        }

        let mut guard = self.shared.write();
        let ed = guard.editor.as_mut()?;

        match ed.active_edit_mut().handle_keystroke(keystroke, cx, false) {
            TextEditOutcome::TextChanged => {
                ed.validation_error = None;
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            TextEditOutcome::SelectionChanged => {
                return Some(vec![HostAction::NotifyPluginUi]);
            }
            TextEditOutcome::Ignored => {}
        }

        if key == "tab" {
            ed.focused_field = if mods.shift {
                ed.focused_field.prev()
            } else {
                ed.focused_field.next()
            };
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if key == "enter" {
            drop(guard);
            return Some(self.process_message(SnippetsMessage::SaveEditor));
        }
        if mods.platform || mods.control {
            return None;
        }
        Some(Vec::new())
    }

    fn handle_group_confirm_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;
        if key == "escape" {
            self.shared.write().group_confirm = None;
            return Some(vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]);
        }
        {
            let mut guard = self.shared.write();
            let confirm = guard.group_confirm.as_mut()?;
            if confirm.typed_confirm_focused {
                match confirm.typed_confirm.handle_keystroke(keystroke, cx, false) {
                    TextEditOutcome::TextChanged => {
                        confirm.validation_error = None;
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    TextEditOutcome::SelectionChanged => {
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    TextEditOutcome::Ignored => {}
                }
            }
        }
        if key == "enter" {
            return Some(self.handle_confirm_host_group_run(window, cx));
        }
        if mods.platform || mods.control {
            return None;
        }
        Some(Vec::new())
    }

    fn handle_group_summary_key(
        &self,
        keystroke: &Keystroke,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;
        if key == "escape" {
            self.shared.write().group_summary.search_focused = false;
            return Some(vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]);
        }
        let mut guard = self.shared.write();
        if guard.group_summary.search_focused {
            match guard
                .group_summary
                .search
                .handle_keystroke(keystroke, cx, false)
            {
                TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                TextEditOutcome::Ignored => {}
            }
        }
        if mods.platform || mods.control {
            return None;
        }
        Some(Vec::new())
    }
}

impl UiPlugin for SnippetsUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        48
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let mut guard = self.shared.write();
        if !guard.active {
            guard.activate_with(config);
        }
        self.drawer_presence.set_immediate(guard.drawer_open);
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.group_refresh_task = None;
        self.drawer_presence.set_immediate(false);
        self.shared.clear_services();
        self.shared.write().deactivate();
        vec![HostAction::NotifyPluginUi]
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(msg) = msg.downcast::<SnippetsMessage>() else {
            return Vec::new();
        };
        match *msg {
            SnippetsMessage::TriggerExportPicker => {
                self.spawn_export_picker(window, cx);
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::TriggerImportPicker => {
                self.spawn_import_picker(window, cx);
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::ConfirmHostGroupRun => self.handle_confirm_host_group_run(window, cx),
            SnippetsMessage::RetryFailedHostGroup => {
                if let Some(run) = self.shared.active_group_run()
                    && let Some(retry_plan) = run.retry_failed_plan()
                {
                    return self.start_group_run(retry_plan, window, cx);
                }
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::TriggerExportGroupReport { as_json } => {
                self.spawn_export_group_report(as_json, window, cx);
                vec![HostAction::NotifyPluginUi]
            }
            other => self.process_message(other),
        }
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_LOCALE_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if Self::overlay_is(view.active_overlay, OVERLAY_QUICK_RUN)
            || Self::overlay_is(view.active_overlay, OVERLAY_PARAM_PROMPT)
            || Self::overlay_is(view.active_overlay, OVERLAY_EDITOR)
            || Self::overlay_is(view.active_overlay, OVERLAY_IMPORT_EXPORT)
            || Self::overlay_is(view.active_overlay, OVERLAY_HOST_GROUP_CONFIRM)
            || Self::overlay_is(view.active_overlay, OVERLAY_HOST_GROUP_SUMMARY)
        {
            return true;
        }
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return false;
        }
        let guard = self.shared.read();
        guard.drawer_open && guard.drawer_focus.is_some()
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if matches!(event, HostEvent::LocaleChanged(_)) {
            return vec![HostAction::NotifyPluginUi];
        }
        Vec::new()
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
            CMD_TOGGLE_DRAWER => self.process_message(SnippetsMessage::ToggleDrawer),
            CMD_QUICK_RUN => {
                if Self::overlay_is(view.active_overlay, OVERLAY_QUICK_RUN) {
                    self.process_message(SnippetsMessage::CloseQuickRun)
                } else {
                    self.process_message(SnippetsMessage::OpenQuickRun)
                }
            }
            CMD_NEW_SNIPPET => self.process_message(SnippetsMessage::OpenNewSnippetModal),
            CMD_IMPORT_EXPORT => {
                self.process_message(SnippetsMessage::OpenImportExport(ImportExportTab::Export))
            }
            CMD_RUN_ON_GROUP => {
                self.shared.write().quick_run_mode = ExecutionMode::HostGroup;
                self.process_message(SnippetsMessage::OpenQuickRun)
            }
            _ => Vec::new(),
        }
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        self.shared.sync_services(view.services);
        if Self::overlay_is(view.active_overlay, OVERLAY_QUICK_RUN) {
            return self.handle_quick_run_key(keystroke, view, cx);
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_PARAM_PROMPT) {
            return self.handle_param_prompt_key(keystroke, cx);
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_EDITOR) {
            return self.handle_editor_key(keystroke, cx);
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_IMPORT_EXPORT) {
            if keystroke.key.as_str() == "escape" {
                return Some(self.process_message(SnippetsMessage::CloseImportExport));
            }
            return Some(Vec::new());
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_HOST_GROUP_CONFIRM) {
            return self.handle_group_confirm_key(keystroke, window, cx);
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_HOST_GROUP_SUMMARY) {
            return self.handle_group_summary_key(keystroke, cx);
        }
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }

        // Drawer focused inputs
        let focus = {
            let guard = self.shared.read();
            if !guard.drawer_open {
                return None;
            }
            guard.drawer_focus?
        };

        let key = keystroke.key.as_str();
        if key == "escape" {
            let mut guard = self.shared.write();
            guard.drawer_focus = None;
            guard.creating_folder = false;
            guard.renaming_folder = None;
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        if key == "enter" {
            return match focus {
                DrawerInputFocus::NewFolder => {
                    Some(self.process_message(SnippetsMessage::SubmitNewFolder))
                }
                DrawerInputFocus::RenameFolder => {
                    Some(self.process_message(SnippetsMessage::SubmitRenameFolder))
                }
                DrawerInputFocus::Search => Some(Vec::new()),
            };
        }

        let mut guard = self.shared.write();
        let edit = match focus {
            DrawerInputFocus::Search => &mut guard.search_edit,
            DrawerInputFocus::NewFolder => &mut guard.new_folder_edit,
            DrawerInputFocus::RenameFolder => &mut guard.renaming_folder.as_mut()?.1,
        };
        match edit.handle_keystroke(keystroke, cx, false) {
            TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                Some(vec![HostAction::NotifyPluginUi])
            }
            TextEditOutcome::Ignored => None,
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        let guard = self.shared.read();
        if Self::overlay_is(view.active_overlay, OVERLAY_QUICK_RUN) {
            return Some(guard.quick_run_query.copy_text(false).unwrap_or_default());
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_PARAM_PROMPT) {
            return guard
                .param_prompt
                .as_ref()
                .and_then(|p| p.active_edit())
                .map(|e| e.copy_text(false).unwrap_or_default());
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_EDITOR) {
            return guard
                .editor
                .as_ref()
                .map(|e| e.active_edit().copy_text(false).unwrap_or_default());
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_HOST_GROUP_CONFIRM) {
            return guard
                .group_confirm
                .as_ref()
                .filter(|c| c.typed_confirm_focused)
                .map(|c| c.typed_confirm.copy_text(false).unwrap_or_default());
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_HOST_GROUP_SUMMARY) {
            return guard.group_summary.search_focused.then(|| {
                guard
                    .group_summary
                    .search
                    .copy_text(false)
                    .unwrap_or_default()
            });
        }
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        if !guard.drawer_open {
            return None;
        }
        match guard.drawer_focus? {
            DrawerInputFocus::Search => {
                Some(guard.search_edit.copy_text(false).unwrap_or_default())
            }
            DrawerInputFocus::NewFolder => {
                Some(guard.new_folder_edit.copy_text(false).unwrap_or_default())
            }
            DrawerInputFocus::RenameFolder => guard
                .renaming_folder
                .as_ref()
                .map(|(_, e)| e.copy_text(false).unwrap_or_default()),
        }
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let mut guard = self.shared.write();
        if Self::overlay_is(view.active_overlay, OVERLAY_QUICK_RUN) {
            guard.quick_run_query.insert_single_line(text);
            guard.quick_run_selected = 0;
            self.quick_run_scroll.scroll_to_top();
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_PARAM_PROMPT) {
            if let Some(p) = guard.param_prompt.as_mut()
                && !p.is_focused_choice()
                && let Some(edit) = p.active_edit_mut()
            {
                edit.insert_single_line(text);
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_EDITOR) {
            if let Some(ed) = guard.editor.as_mut() {
                ed.active_edit_mut().insert_single_line(text);
                ed.validation_error = None;
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_HOST_GROUP_CONFIRM) {
            if let Some(c) = guard.group_confirm.as_mut()
                && c.typed_confirm_focused
            {
                c.typed_confirm.insert_single_line(text);
                c.validation_error = None;
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_HOST_GROUP_SUMMARY) {
            if guard.group_summary.search_focused {
                guard.group_summary.search.insert_single_line(text);
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        if !guard.drawer_open {
            return None;
        }
        let edit = match guard.drawer_focus? {
            DrawerInputFocus::Search => &mut guard.search_edit,
            DrawerInputFocus::NewFolder => &mut guard.new_folder_edit,
            DrawerInputFocus::RenameFolder => &mut guard.renaming_folder.as_mut()?.1,
        };
        edit.insert_single_line(text);
        Some(vec![HostAction::NotifyPluginUi])
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        self.handle_paste(text, view)
    }

    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        vec![TitlebarButtonDescriptor {
            id: "pawsh.snippets.toggle".to_string(),
            owner: self.id(),
            slot: TitlebarSlot::Right,
            label: i18n::SnippetsKey::DrawerTitle.key().to_string(),
            icon_path: Some(IconName::Code.asset_path().to_string()),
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
        vec![drawer::render_titlebar_toggle(
            self.shared.is_drawer_open(),
            view,
            sink,
        )]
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
        self.shared.sync_services(view.services);
        let open = self.shared.is_drawer_open();
        self.drawer_presence.sync_policy(view.motion);
        self.drawer_presence.set_open(open);
        let progress = self
            .drawer_presence
            .tick(window, view.motion, view.reduce_motion);
        if !self.drawer_presence.is_visible() {
            return None;
        }
        let is_animating = self.drawer_presence.is_animating();
        let guard = self.shared.read();
        let element = drawer::render_snippets_drawer(&guard, progress, view, sink);
        Some(SidebarRenderOutput {
            element,
            is_animating,
        })
    }

    fn render_overlay(
        &self,
        overlay_id: &OverlayId,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        self.shared.sync_services(view.services);
        let guard = self.shared.read();
        if !guard.active {
            return None;
        }
        match overlay_id.as_str() {
            OVERLAY_QUICK_RUN => Some(modals::render_quick_run_modal_with_scroll(
                &guard,
                Some(&self.quick_run_scroll),
                view,
                sink,
            )),
            OVERLAY_PARAM_PROMPT => guard
                .param_prompt
                .as_ref()
                .map(|p| modals::render_param_prompt_modal(p, view, sink)),
            OVERLAY_EDITOR => guard
                .editor
                .as_ref()
                .map(|e| modals::render_editor_modal(e, view, sink)),
            OVERLAY_IMPORT_EXPORT => guard
                .import_export
                .as_ref()
                .map(|io| group_ui::render_import_export_modal(io, &guard, view, sink)),
            OVERLAY_HOST_GROUP_CONFIRM => guard
                .group_confirm
                .as_ref()
                .map(|c| group_ui::render_host_group_confirm_modal(c, view, sink)),
            OVERLAY_HOST_GROUP_SUMMARY => {
                let ui = &guard.group_summary;
                self.shared.active_group_run().map(|run| {
                    group_ui::render_host_group_summary_modal(&run.snapshot(), ui, view, sink)
                })
            }
            _ => None,
        }
    }
}
