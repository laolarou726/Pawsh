//! Shared runtime state, `SnippetProvider` service, `SyncContributor` ("snippets" scope),
//! execution helpers (Insert / Execute / Broadcast), and modal/drawer editor models for
//! `pawsh.snippets`.

use crate::PLUGIN_ID;
use crate::host_group::{
    DEFAULT_GROUP_CONCURRENCY, DEFAULT_HOST_TIMEOUT_SECS, HostGroupInfo, HostGroupRunTracker,
    HostGroupSafetyAssessment, HostResultFilter, MAX_GROUP_CONCURRENCY, MAX_HOST_TIMEOUT_SECS,
    MIN_HOST_TIMEOUT_SECS, assess_host_group_execution, discover_host_groups,
};
use crate::i18n::SnippetsKey;
use crate::io_format::{
    ConflictResolution, ExportScope, ImportPreview, SnippetExportBundle, SnippetFileFormat,
};
use crate::model::{
    ExecutionMode, OsHint, ShellHint, SnippetEntry, SnippetsConfig, normalize_folder_path,
    parse_tags_csv,
};
use crate::search::{SnippetFilter, search_snippets};
use crate::template::{
    TemplateContext, TemplateVarSpec, extract_interactive_vars, render_template,
};
use parking_lot::RwLock;
use pawsh_core::{PluginId, SessionId, SessionTarget};
use pawsh_plugin_api::{
    AsyncRuntimeService, CommandExecutionInterceptor, HostAction, ServiceRegistry, SnippetProvider,
    SnippetSummary, SyncContributor, SyncScopeDescriptor, WorkspaceHub,
};
use pawsh_ssh::{SshProfile, SshSessionRegistry};
use pawsh_ui::WorkspaceRenderView;
use pawsh_ui::components::TextEditState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use uuid::Uuid;

/// Stable sync scope registered with `SyncContributorRegistry` for `pawsh-plugin-cloud-sync`.
pub const SYNC_SCOPE_ID: &str = "snippets";
pub const SYNC_SCHEMA_VERSION: u32 = 1;

/// Which text input inside the Snippets Drawer currently holds keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DrawerInputFocus {
    Search,
    NewFolder,
    RenameFolder,
}

/// Which field inside the Add/Edit Snippet modal currently holds keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditorField {
    Title,
    Folder,
    Tags,
    Description,
    Command,
}

impl EditorField {
    pub const ORDER: [Self; 5] = [
        Self::Title,
        Self::Folder,
        Self::Tags,
        Self::Description,
        Self::Command,
    ];

    pub fn next(self) -> Self {
        let idx = Self::ORDER.iter().position(|&f| f == self).unwrap_or(0);
        Self::ORDER[(idx + 1) % Self::ORDER.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ORDER.iter().position(|&f| f == self).unwrap_or(0);
        Self::ORDER[(idx + Self::ORDER.len() - 1) % Self::ORDER.len()]
    }
}

/// Interactive parameter prompt modal state shown before Insert/Execute/Broadcast when a
/// snippet template contains one or more interactive placeholders (`{{var}}`, `{{var:def}}`,
/// `{{var|prompt|def}}`).
#[derive(Clone, Debug)]
pub struct ParamPromptState {
    pub snippet_id: String,
    pub snippet_title: String,
    pub command_template: String,
    pub mode: ExecutionMode,
    pub target_session: Option<SessionId>,
    pub broadcast_targets: Vec<SessionId>,
    pub context: TemplateContext,
    pub vars: Vec<TemplateVarSpec>,
    pub inputs: Vec<TextEditState>,
    pub focused_index: usize,
    /// When a choice variable has >5 options, tracks which field's dropdown list is expanded.
    pub open_dropdown_index: Option<usize>,
    pub save_defaults: bool,
    pub original_defaults: BTreeMap<String, String>,
}

impl ParamPromptState {
    pub fn new(
        snippet: &SnippetEntry,
        vars: Vec<TemplateVarSpec>,
        mode: ExecutionMode,
        target_session: Option<SessionId>,
        broadcast_targets: Vec<SessionId>,
        context: TemplateContext,
    ) -> Self {
        let inputs = vars
            .iter()
            .map(|v| {
                let init = v
                    .default_value
                    .clone()
                    .or_else(|| v.choices.first().cloned())
                    .unwrap_or_default();
                TextEditState::new(init)
            })
            .collect();
        Self {
            snippet_id: snippet.id.clone(),
            snippet_title: snippet.title.clone(),
            command_template: snippet.command.clone(),
            mode,
            target_session,
            broadcast_targets,
            context,
            vars,
            inputs,
            focused_index: 0,
            open_dropdown_index: None,
            save_defaults: false,
            original_defaults: snippet.param_defaults.clone(),
        }
    }

    pub fn is_focused_choice(&self) -> bool {
        self.vars
            .get(self.focused_index)
            .is_some_and(TemplateVarSpec::is_choice)
    }

    pub fn select_choice(&mut self, var_idx: usize, choice_idx: usize) -> bool {
        let Some(spec) = self.vars.get(var_idx) else {
            return false;
        };
        let Some(choice_val) = spec.choices.get(choice_idx) else {
            return false;
        };
        if let Some(edit) = self.inputs.get_mut(var_idx) {
            edit.set_text(choice_val.clone());
            self.focused_index = var_idx;
            self.open_dropdown_index = None;
            return true;
        }
        false
    }

    pub fn cycle_choice(&mut self, var_idx: usize, delta: isize) -> bool {
        let Some(spec) = self.vars.get(var_idx) else {
            return false;
        };
        if spec.choices.is_empty() {
            return false;
        }
        let current_val = self.inputs.get(var_idx).map_or("", |e| e.text());
        let cur = spec.selected_choice_index(current_val);
        let len = spec.choices.len();
        let next = if delta >= 0 {
            (cur + usize::try_from(delta).unwrap_or(1)) % len
        } else {
            let back = delta.unsigned_abs() % len;
            (cur + len - back) % len
        };
        if let Some(choice_val) = spec.choices.get(next).cloned()
            && let Some(edit) = self.inputs.get_mut(var_idx)
        {
            edit.set_text(choice_val);
            return true;
        }
        false
    }

    pub fn collected_values(&self) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        for (spec, edit) in self.vars.iter().zip(self.inputs.iter()) {
            map.insert(spec.name.clone(), edit.text().to_string());
        }
        map
    }

    pub fn rendered_preview(&self) -> String {
        let vals = self.collected_values();
        render_template(
            &self.command_template,
            &self.context,
            &vals,
            &self.original_defaults,
        )
    }

    pub fn active_edit(&self) -> Option<&TextEditState> {
        self.inputs.get(self.focused_index)
    }

    pub fn active_edit_mut(&mut self) -> Option<&mut TextEditState> {
        self.inputs.get_mut(self.focused_index)
    }

    pub fn focus_next(&mut self) {
        if !self.inputs.is_empty() {
            self.focused_index = (self.focused_index + 1) % self.inputs.len();
        }
    }

    pub fn focus_prev(&mut self) {
        if !self.inputs.is_empty() {
            self.focused_index = if self.focused_index == 0 {
                self.inputs.len() - 1
            } else {
                self.focused_index - 1
            };
        }
    }
}

/// Add / Edit Snippet modal draft state.
#[derive(Clone, Debug)]
pub struct SnippetEditorState {
    pub editing_id: Option<String>,
    pub title: TextEditState,
    pub folder: TextEditState,
    pub tags: TextEditState,
    pub description: TextEditState,
    pub command: TextEditState,
    pub shell_hint: ShellHint,
    pub os_hint: OsHint,
    pub favorite: bool,
    pub auto_execute: bool,
    pub existing_param_defaults: BTreeMap<String, String>,
    pub existing_use_count: u64,
    pub focused_field: EditorField,
    pub validation_error: Option<String>,
}

impl SnippetEditorState {
    pub fn new_empty(initial_folder: Option<&str>) -> Self {
        Self {
            editing_id: None,
            title: TextEditState::default(),
            folder: TextEditState::new(initial_folder.unwrap_or_default()),
            tags: TextEditState::default(),
            description: TextEditState::default(),
            command: TextEditState::default(),
            shell_hint: ShellHint::Any,
            os_hint: OsHint::Any,
            favorite: false,
            auto_execute: false,
            existing_param_defaults: BTreeMap::new(),
            existing_use_count: 0,
            focused_field: EditorField::Title,
            validation_error: None,
        }
    }

    pub fn from_entry(entry: &SnippetEntry) -> Self {
        Self {
            editing_id: Some(entry.id.clone()),
            title: TextEditState::new(entry.title.clone()),
            folder: TextEditState::new(entry.folder.clone().unwrap_or_default()),
            tags: TextEditState::new(entry.tags.join(", ")),
            description: TextEditState::new(entry.description.clone()),
            command: TextEditState::new(entry.command.clone()),
            shell_hint: entry.shell_hint,
            os_hint: entry.os_hint,
            favorite: entry.favorite,
            auto_execute: entry.auto_execute,
            existing_param_defaults: entry.param_defaults.clone(),
            existing_use_count: entry.use_count,
            focused_field: EditorField::Title,
            validation_error: None,
        }
    }

    pub fn edit_for(&self, field: EditorField) -> &TextEditState {
        match field {
            EditorField::Title => &self.title,
            EditorField::Folder => &self.folder,
            EditorField::Tags => &self.tags,
            EditorField::Description => &self.description,
            EditorField::Command => &self.command,
        }
    }

    pub fn edit_for_mut(&mut self, field: EditorField) -> &mut TextEditState {
        match field {
            EditorField::Title => &mut self.title,
            EditorField::Folder => &mut self.folder,
            EditorField::Tags => &mut self.tags,
            EditorField::Description => &mut self.description,
            EditorField::Command => &mut self.command,
        }
    }

    pub fn active_edit(&self) -> &TextEditState {
        self.edit_for(self.focused_field)
    }

    pub fn active_edit_mut(&mut self) -> &mut TextEditState {
        self.edit_for_mut(self.focused_field)
    }

    /// Validates and builds a [`SnippetEntry`]; returns `Err(i18n_key)` on validation error.
    pub fn build_entry(&self) -> Result<SnippetEntry, &'static str> {
        let title = self.title.text().trim().to_string();
        if title.is_empty() {
            return Err("snippets.editor.err.title_required");
        }
        let command = self.command.text().trim().to_string();
        if command.is_empty() {
            return Err("snippets.editor.err.command_required");
        }
        let folder = normalize_folder_path(self.folder.text());
        let tags = parse_tags_csv(self.tags.text());
        let description = self.description.text().trim().to_string();
        let id = self
            .editing_id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        Ok(SnippetEntry {
            id,
            title,
            command,
            description,
            folder,
            tags,
            favorite: self.favorite,
            shell_hint: self.shell_hint,
            os_hint: self.os_hint,
            auto_execute: self.auto_execute,
            param_defaults: self.existing_param_defaults.clone(),
            use_count: self.existing_use_count,
        }
        .normalized())
    }
}

/// Active tab inside the Import/Export modal (`OVERLAY_IMPORT_EXPORT`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImportExportTab {
    #[default]
    Export,
    Import,
}

impl ImportExportTab {
    pub fn index(self) -> usize {
        match self {
            Self::Export => 0,
            Self::Import => 1,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        if idx == 1 { Self::Import } else { Self::Export }
    }
}

/// Modal state for YAML/JSON export & import preview with conflict resolution.
#[derive(Clone, Debug, Default)]
pub struct ImportExportModalState {
    pub tab: ImportExportTab,
    pub export_format: SnippetFileFormat,
    pub export_scope: ExportScope,
    pub preview: Option<ImportPreview>,
    pub error: Option<String>,
}

/// Pre-flight confirmation modal state for running a snippet on an SSH host group.
#[derive(Clone, Debug)]
pub struct HostGroupConfirmState {
    pub snippet_id: String,
    pub snippet_title: String,
    pub rendered_command: String,
    pub groups: Vec<HostGroupInfo>,
    pub selected_group_index: usize,
    pub max_concurrency: usize,
    pub timeout_secs: u64,
    pub redact_output: bool,
    pub checkbox_confirmed: bool,
    pub typed_confirm: TextEditState,
    pub typed_confirm_focused: bool,
    pub assessment: HostGroupSafetyAssessment,
    pub validation_error: Option<String>,
}

impl HostGroupConfirmState {
    pub fn new(
        snippet_id: String,
        snippet_title: String,
        rendered_command: String,
        groups: Vec<HostGroupInfo>,
        interceptor: Option<&dyn CommandExecutionInterceptor>,
    ) -> Self {
        let members = groups.first().map_or(&[][..], |g| g.hosts.as_slice());
        let assessment = assess_host_group_execution(&rendered_command, members, interceptor);
        Self {
            snippet_id,
            snippet_title,
            rendered_command,
            groups,
            selected_group_index: 0,
            max_concurrency: DEFAULT_GROUP_CONCURRENCY,
            timeout_secs: DEFAULT_HOST_TIMEOUT_SECS,
            redact_output: true,
            checkbox_confirmed: false,
            typed_confirm: TextEditState::default(),
            typed_confirm_focused: false,
            assessment,
            validation_error: None,
        }
    }

    pub fn selected_group(&self) -> Option<&HostGroupInfo> {
        self.groups.get(self.selected_group_index)
    }

    pub fn recompute_assessment(&mut self, interceptor: Option<&dyn CommandExecutionInterceptor>) {
        let members = self
            .selected_group()
            .map_or(&[][..], |g| g.hosts.as_slice());
        self.assessment = assess_host_group_execution(&self.rendered_command, members, interceptor);
        self.checkbox_confirmed = false;
        self.typed_confirm.clear();
        self.validation_error = None;
    }

    pub fn adjust_concurrency(&mut self, delta: isize) {
        let next = self
            .max_concurrency
            .saturating_add_signed(delta)
            .clamp(1, MAX_GROUP_CONCURRENCY);
        self.max_concurrency = next;
    }

    pub fn adjust_timeout(&mut self, delta_secs: i64) {
        let next = self
            .timeout_secs
            .saturating_add_signed(delta_secs)
            .clamp(MIN_HOST_TIMEOUT_SECS, MAX_HOST_TIMEOUT_SECS);
        self.timeout_secs = next;
    }
}

/// UI filter/search state for the Host-Group Execution Summary Panel (`OVERLAY_HOST_GROUP_SUMMARY`).
#[derive(Clone, Debug, Default)]
pub struct HostGroupSummaryUiState {
    pub search: TextEditState,
    pub search_focused: bool,
    pub status_filter: HostResultFilter,
    pub expanded_hosts: HashSet<String>,
    pub export_error: Option<String>,
}

/// Payload for [`SnippetsMessage::LaunchSnippet`] (boxed to keep the message enum compact).
#[derive(Clone, Debug)]
pub struct LaunchSnippetRequest {
    pub snippet_id: String,
    pub mode: ExecutionMode,
    pub active_session: Option<SessionId>,
    pub target: Option<SessionTarget>,
    pub session_title: Option<String>,
    pub cwd: Option<String>,
    pub broadcast_targets: Vec<SessionId>,
}

/// Plugin-private UI messages routed via [`HostAction::PluginMessage`].
#[derive(Clone, Debug)]
pub enum SnippetsMessage {
    // Drawer navigation & filters
    ToggleDrawer,
    CloseDrawer,
    FocusDrawerInput(Option<DrawerInputFocus>),
    SetDrawerSelection {
        focus: DrawerInputFocus,
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearSearch,
    ToggleFavoritesFilter,
    SelectFolder(Option<String>),
    ToggleFolderCollapsed(String),

    // Folder CRUD
    StartNewFolder,
    SubmitNewFolder,
    CancelNewFolder,
    StartRenameFolder(String),
    SubmitRenameFolder,
    CancelRenameFolder,
    DeleteFolder {
        path: String,
        delete_snippets: bool,
    },

    // Snippet CRUD
    OpenNewSnippetModal,
    OpenEditSnippetModal(String),
    ToggleFavorite(String),
    DeleteSnippet(String),

    // Snippet Execution
    LaunchSnippet(Box<LaunchSnippetRequest>),

    // Quick Run modal
    OpenQuickRun,
    CloseQuickRun,
    FocusQuickRunSearch,
    SetQuickRunSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearQuickRunQuery,
    SetQuickRunMode(ExecutionMode),
    SelectQuickRunIndex(usize),

    // Interactive Parameter Prompt modal
    FocusParamIndex(usize),
    SetParamSelection {
        index: usize,
        anchor: Option<usize>,
        cursor: usize,
    },
    SelectParamChoice {
        index: usize,
        choice_index: usize,
    },
    ToggleParamDropdown(usize),
    ToggleParamSaveDefaults,
    SetParamMode(ExecutionMode),
    ConfirmParamPrompt,
    CancelParamPrompt,

    // Snippet Editor modal
    FocusEditorField(EditorField),
    SetEditorSelection {
        field: EditorField,
        anchor: Option<usize>,
        cursor: usize,
    },
    SetEditorShell(ShellHint),
    SetEditorOs(OsHint),
    ToggleEditorFavorite,
    ToggleEditorAutoExecute,
    SaveEditor,
    CancelEditor,

    // Import & Export modal (YAML / JSON)
    OpenImportExport(ImportExportTab),
    CloseImportExport,
    SetImportExportTab(ImportExportTab),
    SetExportFormat(SnippetFileFormat),
    SetExportScope(ExportScope),
    TriggerExportPicker,
    TriggerImportPicker,
    ImportFileLoaded(Result<(String, SnippetFileFormat, SnippetExportBundle), String>),
    ExportFileCompleted(Result<String, String>),
    SetImportConflictMode(ConflictResolution),
    ConfirmImport,

    // Host-Group Pre-Flight Confirmation & Summary Panel
    OpenHostGroupConfirm {
        snippet_id: String,
        snippet_title: String,
        rendered_command: String,
    },
    SelectHostGroupIndex(usize),
    AdjustGroupConcurrency(isize),
    AdjustGroupTimeout(i64),
    ToggleGroupRedact,
    ToggleGroupCheckboxConfirm,
    FocusGroupTypedConfirm(bool),
    SetGroupTypedConfirmSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ConfirmHostGroupRun,
    CancelHostGroupConfirm,
    OpenHostGroupSummary,
    CloseHostGroupSummary,
    FocusGroupSummarySearch(bool),
    SetGroupSummarySearchSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearGroupSummarySearch,
    SetGroupSummaryFilter(HostResultFilter),
    ToggleGroupHostExpanded(String),
    CancelHostGroupRun,
    RetryFailedHostGroup,
    CopyGroupReport,
    CopyGroupHostOutput(String),
    TriggerExportGroupReport {
        as_json: bool,
    },
    GroupReportExportCompleted(Result<String, String>),
}

/// Core mutable state protected inside [`SnippetsSharedState`].
#[derive(Clone, Debug)]
pub struct SnippetsRuntime {
    pub active: bool,
    pub config: SnippetsConfig,
    pub drawer_open: bool,

    // Live terminal session context caches
    pub session_cwds: HashMap<SessionId, String>,
    pub session_targets: HashMap<SessionId, SessionTarget>,
    pub session_titles: HashMap<SessionId, String>,

    // Drawer filter & folder editing state
    pub search_edit: TextEditState,
    pub drawer_focus: Option<DrawerInputFocus>,
    pub selected_folder: Option<String>,
    pub favorites_only: bool,
    pub collapsed_folders: HashSet<String>,
    pub creating_folder: bool,
    pub new_folder_edit: TextEditState,
    pub renaming_folder: Option<(String, TextEditState)>,
    pub last_status: Option<String>,

    // Quick Run modal state
    pub quick_run_query: TextEditState,
    pub quick_run_selected: usize,
    pub quick_run_mode: ExecutionMode,

    // Active modal drafts
    pub param_prompt: Option<ParamPromptState>,
    pub editor: Option<SnippetEditorState>,
    pub import_export: Option<ImportExportModalState>,
    pub group_confirm: Option<HostGroupConfirmState>,
    pub group_summary: HostGroupSummaryUiState,
}

impl Default for SnippetsRuntime {
    fn default() -> Self {
        Self {
            active: false,
            config: SnippetsConfig::default(),
            drawer_open: false,
            session_cwds: HashMap::new(),
            session_targets: HashMap::new(),
            session_titles: HashMap::new(),
            search_edit: TextEditState::default(),
            drawer_focus: None,
            selected_folder: None,
            favorites_only: false,
            collapsed_folders: HashSet::new(),
            creating_folder: false,
            new_folder_edit: TextEditState::default(),
            renaming_folder: None,
            last_status: None,
            quick_run_query: TextEditState::default(),
            quick_run_selected: 0,
            quick_run_mode: ExecutionMode::Execute,
            param_prompt: None,
            editor: None,
            import_export: None,
            group_confirm: None,
            group_summary: HostGroupSummaryUiState::default(),
        }
    }
}

impl SnippetsRuntime {
    pub fn activate_with(&mut self, raw_config: Option<&toml::Value>) {
        self.config = SnippetsConfig::from_toml(raw_config);
        self.drawer_open = self.config.drawer_open;
        self.active = true;
    }

    pub fn deactivate(&mut self) {
        self.active = false;
        self.drawer_open = false;
        self.drawer_focus = None;
        self.creating_folder = false;
        self.renaming_folder = None;
        self.param_prompt = None;
        self.editor = None;
        self.import_export = None;
        self.group_confirm = None;
        self.last_status = None;
    }

    pub fn save_config_action(&self) -> HostAction {
        let mut cfg = self.config.clone();
        cfg.drawer_open = self.drawer_open;
        HostAction::SavePluginConfig {
            plugin_id: PluginId::from(PLUGIN_ID),
            config: cfg.to_toml(),
        }
    }

    pub fn drawer_filter(&self) -> SnippetFilter {
        SnippetFilter {
            query: self.search_edit.text().to_string(),
            folder: self.selected_folder.clone(),
            favorites_only: self.favorites_only,
            tag: None,
        }
    }

    pub fn resolved_context_for(
        &self,
        session_id: Option<SessionId>,
        target: Option<&SessionTarget>,
        title: Option<&str>,
        cwd: Option<&str>,
    ) -> TemplateContext {
        let cached_target = session_id.and_then(|sid| self.session_targets.get(&sid));
        let cached_title = session_id
            .and_then(|sid| self.session_titles.get(&sid))
            .map(String::as_str);
        let cached_cwd = session_id
            .and_then(|sid| self.session_cwds.get(&sid))
            .map(String::as_str);

        TemplateContext::resolve_now(
            target.or(cached_target),
            title.or(cached_title),
            cwd.or(cached_cwd),
        )
    }

    /// Launches a snippet in `req.mode`. If the snippet contains interactive template variables,
    /// prepares [`ParamPromptState`] and opens the parameter prompt overlay; otherwise renders
    /// immediately and returns the execution [`HostAction`]s (or opens Host-Group pre-flight
    /// confirmation when `req.mode == ExecutionMode::HostGroup`).
    pub fn launch_snippet(&mut self, req: &LaunchSnippetRequest) -> Vec<HostAction> {
        let Some(snippet) = self
            .config
            .snippets
            .iter()
            .find(|s| s.id == req.snippet_id)
            .cloned()
        else {
            return Vec::new();
        };

        let ctx = self.resolved_context_for(
            req.active_session,
            req.target.as_ref(),
            req.session_title.as_deref(),
            req.cwd.as_deref(),
        );
        let interactive_vars = extract_interactive_vars(&snippet.command, &snippet.param_defaults);

        if !interactive_vars.is_empty() {
            self.param_prompt = Some(ParamPromptState::new(
                &snippet,
                interactive_vars,
                req.mode,
                req.active_session,
                req.broadcast_targets.clone(),
                ctx,
            ));
            return vec![
                HostAction::OpenOverlay(crate::OVERLAY_PARAM_PROMPT.into()),
                HostAction::NotifyPluginUi,
            ];
        }

        let rendered = render_template(
            &snippet.command,
            &ctx,
            &BTreeMap::new(),
            &snippet.param_defaults,
        );
        if req.mode == ExecutionMode::HostGroup {
            return vec![HostAction::plugin_message(
                PLUGIN_ID,
                SnippetsMessage::OpenHostGroupConfirm {
                    snippet_id: snippet.id,
                    snippet_title: snippet.title,
                    rendered_command: rendered,
                },
            )];
        }
        self.dispatch_rendered_command(
            &snippet.id,
            &snippet.title,
            &rendered,
            req.mode,
            req.active_session,
            &req.broadcast_targets,
        )
    }

    /// Confirms the currently open [`ParamPromptState`], optionally saving defaults, and
    /// dispatches the rendered command (or transitions into Host-Group pre-flight confirmation).
    pub fn confirm_param_prompt(&mut self) -> Vec<HostAction> {
        let Some(prompt) = self.param_prompt.take() else {
            return vec![HostAction::CloseOverlay];
        };
        let values = prompt.collected_values();
        let rendered = render_template(
            &prompt.command_template,
            &prompt.context,
            &values,
            &prompt.original_defaults,
        );
        if prompt.save_defaults {
            self.config
                .update_param_defaults(&prompt.snippet_id, &values);
        }
        if prompt.mode == ExecutionMode::HostGroup {
            let mut actions = Vec::new();
            if prompt.save_defaults {
                actions.push(self.save_config_action());
            }
            actions.push(HostAction::plugin_message(
                PLUGIN_ID,
                SnippetsMessage::OpenHostGroupConfirm {
                    snippet_id: prompt.snippet_id,
                    snippet_title: prompt.snippet_title,
                    rendered_command: rendered,
                },
            ));
            return actions;
        }
        let mut actions = vec![HostAction::CloseOverlay];
        actions.extend(self.dispatch_rendered_command(
            &prompt.snippet_id,
            &prompt.snippet_title,
            &rendered,
            prompt.mode,
            prompt.target_session,
            &prompt.broadcast_targets,
        ));
        actions
    }

    /// Emits [`HostAction::SendSessionInput`] or [`HostAction::SendBroadcastInput`] for a
    /// fully rendered snippet command and updates usage count + persistence.
    pub fn dispatch_rendered_command(
        &mut self,
        snippet_id: &str,
        snippet_title: &str,
        rendered: &str,
        mode: ExecutionMode,
        active_session: Option<SessionId>,
        broadcast_targets: &[SessionId],
    ) -> Vec<HostAction> {
        if mode == ExecutionMode::HostGroup {
            return vec![HostAction::plugin_message(
                PLUGIN_ID,
                SnippetsMessage::OpenHostGroupConfirm {
                    snippet_id: snippet_id.to_string(),
                    snippet_title: snippet_title.to_string(),
                    rendered_command: rendered.to_string(),
                },
            )];
        }
        let mut actions =
            build_execution_actions(rendered, mode, active_session, broadcast_targets);
        if actions.is_empty() {
            self.last_status = Some(
                pawsh_core::global_i18n()
                    .msg(SnippetsKey::StatusNoTargets)
                    .into_owned(),
            );
            return vec![HostAction::NotifyPluginUi];
        }

        self.config.record_use(snippet_id);
        let i18n = pawsh_core::global_i18n();
        self.last_status = Some(match mode {
            ExecutionMode::Insert => i18n.fmt(SnippetsKey::status_inserted(snippet_title)),
            ExecutionMode::Execute => i18n.fmt(SnippetsKey::status_executed(snippet_title)),
            ExecutionMode::BroadcastExecute | ExecutionMode::HostGroup => i18n.fmt(
                SnippetsKey::status_broadcasted(snippet_title, broadcast_targets.len()),
            ),
        });
        actions.push(self.save_config_action());
        actions.push(HostAction::NotifyPluginUi);
        actions
    }
}

/// Builds pure [`HostAction`]s for direct terminal execution modes:
/// - `Insert`: writes bytes without trailing newline to `active_session`
/// - `Execute`: writes bytes + `\r` to `active_session`
/// - `BroadcastExecute`: writes bytes + `\r` to all `broadcast_targets` via `SendBroadcastInput`
/// - `HostGroup`: always routed through pre-flight confirmation modal (never direct PTY write!)
pub fn build_execution_actions(
    rendered_cmd: &str,
    mode: ExecutionMode,
    active_session: Option<SessionId>,
    broadcast_targets: &[SessionId],
) -> Vec<HostAction> {
    if rendered_cmd.is_empty() {
        return Vec::new();
    }
    match mode {
        ExecutionMode::HostGroup => Vec::new(),
        ExecutionMode::Insert => {
            let Some(session_id) = active_session else {
                return Vec::new();
            };
            vec![HostAction::SendSessionInput {
                session_id,
                bytes: rendered_cmd.as_bytes().to_vec(),
            }]
        }
        ExecutionMode::Execute => {
            let Some(session_id) = active_session else {
                return Vec::new();
            };
            let mut bytes = rendered_cmd.as_bytes().to_vec();
            if !bytes.ends_with(b"\r") && !bytes.ends_with(b"\n") {
                bytes.push(b'\r');
            }
            vec![HostAction::SendSessionInput { session_id, bytes }]
        }
        ExecutionMode::BroadcastExecute => {
            let targets: Vec<SessionId> = if broadcast_targets.is_empty() {
                active_session.into_iter().collect()
            } else {
                broadcast_targets.to_vec()
            };
            if targets.is_empty() {
                return Vec::new();
            }
            let mut bytes = rendered_cmd.as_bytes().to_vec();
            if !bytes.ends_with(b"\r") && !bytes.ends_with(b"\n") {
                bytes.push(b'\r');
            }
            vec![HostAction::SendBroadcastInput {
                session_ids: targets,
                bytes,
            }]
        }
    }
}

/// Discovers broadcast target session IDs across all open Pawsh windows via `WorkspaceHub`,
/// falling back gracefully to `view.all_sessions` when running without a multi-window hub.
pub fn collect_broadcast_session_ids(view: &WorkspaceRenderView<'_>) -> Vec<SessionId> {
    if let Some(hub) = resolve_workspace_hub(view.services) {
        let ids: Vec<SessionId> = hub
            .list_targets()
            .into_iter()
            .map(|t| t.session_id)
            .collect();
        if !ids.is_empty() {
            return ids;
        }
    }
    let mut ids: Vec<SessionId> = view.all_sessions.iter().map(|s| s.session_id).collect();
    if ids.is_empty()
        && let Some(active) = view.active_session
    {
        ids.push(active.id);
    }
    ids
}

/// Resolves the shared [`WorkspaceHub`] trait object from [`ServiceRegistry`].
pub fn resolve_workspace_hub(services: &ServiceRegistry) -> Option<Arc<dyn WorkspaceHub>> {
    services
        .get::<Arc<dyn WorkspaceHub>>()
        .map(|boxed| Arc::clone(&*boxed))
}

/// Thread-safe shared state container bridging `SnippetsPlugin`, `SnippetsUiPlugin`,
/// `SnippetsProviderService`, `SnippetsSyncContributor`, and decoupled SSH host-group execution.
#[derive(Default)]
pub struct SnippetsSharedState {
    inner: RwLock<SnippetsRuntime>,
    runtime: RwLock<Option<tokio::runtime::Handle>>,
    shared_ssh_profiles: RwLock<Option<Arc<RwLock<Vec<SshProfile>>>>>,
    ssh_session_registry: RwLock<Option<Arc<SshSessionRegistry>>>,
    command_interceptor: RwLock<Option<Arc<dyn CommandExecutionInterceptor>>>,
    active_group_run: RwLock<Option<Arc<HostGroupRunTracker>>>,
    next_group_run_id: AtomicU64,
}

impl SnippetsSharedState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read(&self) -> parking_lot::RwLockReadGuard<'_, SnippetsRuntime> {
        self.inner.read()
    }

    pub fn write(&self) -> parking_lot::RwLockWriteGuard<'_, SnippetsRuntime> {
        self.inner.write()
    }

    pub fn is_active(&self) -> bool {
        self.inner.read().active
    }

    pub fn is_drawer_open(&self) -> bool {
        self.inner.read().drawer_open
    }

    /// Synchronizes decoupled peer services from [`ServiceRegistry`] (SSH profiles, live SSH
    /// session registry, Tokio runtime handle, and optional command execution interceptor).
    pub fn sync_services(&self, services: &ServiceRegistry) {
        if let Some(rt) = services.get::<AsyncRuntimeService>() {
            *self.runtime.write() = Some(rt.handle().clone());
        }
        *self.shared_ssh_profiles.write() = services.get::<RwLock<Vec<SshProfile>>>();
        *self.ssh_session_registry.write() = services.get::<SshSessionRegistry>();
        *self.command_interceptor.write() = services
            .get::<Arc<dyn CommandExecutionInterceptor>>()
            .map(|s| Arc::clone(&*s));
    }

    pub fn clear_services(&self) {
        let active_run = self.active_group_run.write().take();
        if let Some(run) = active_run {
            run.cancel();
        }
        *self.shared_ssh_profiles.write() = None;
        *self.ssh_session_registry.write() = None;
        *self.command_interceptor.write() = None;
    }

    pub fn tokio_handle(&self) -> Option<tokio::runtime::Handle> {
        self.runtime
            .read()
            .clone()
            .or_else(|| tokio::runtime::Handle::try_current().ok())
    }

    pub fn ssh_profiles_snapshot(&self) -> Vec<SshProfile> {
        self.shared_ssh_profiles
            .read()
            .as_ref()
            .map_or_default(|lock| lock.read().clone())
    }

    pub fn ssh_session_registry(&self) -> Option<Arc<SshSessionRegistry>> {
        self.ssh_session_registry.read().clone()
    }

    pub fn command_interceptor(&self) -> Option<Arc<dyn CommandExecutionInterceptor>> {
        self.command_interceptor.read().clone()
    }

    pub fn discover_ssh_host_groups(&self) -> Vec<HostGroupInfo> {
        let profiles = self.ssh_profiles_snapshot();
        let reg = self.ssh_session_registry();
        discover_host_groups(&profiles, reg.as_deref())
    }

    pub fn active_group_run(&self) -> Option<Arc<HostGroupRunTracker>> {
        self.active_group_run.read().clone()
    }

    pub fn set_active_group_run(&self, tracker: Option<Arc<HostGroupRunTracker>>) {
        let prev = std::mem::replace(&mut *self.active_group_run.write(), tracker);
        if let Some(old) = prev
            && !old.snapshot().is_finished()
        {
            old.cancel();
        }
    }

    pub fn next_run_id(&self) -> u64 {
        self.next_group_run_id.fetch_add(1, Ordering::AcqRel) + 1
    }
}

/// Cross-plugin [`SnippetProvider`] registered in [`ServiceRegistry`] as
/// `Arc<dyn SnippetProvider>` so Command Palette and IntelliSense can query snippets cleanly.
pub struct SnippetsProviderService {
    shared: Arc<SnippetsSharedState>,
}

impl SnippetsProviderService {
    pub fn new(shared: Arc<SnippetsSharedState>) -> Self {
        Self { shared }
    }
}

impl SnippetProvider for SnippetsProviderService {
    fn search_snippets(&self, query: &str) -> Vec<SnippetSummary> {
        let guard = self.shared.read();
        if !guard.active {
            return Vec::new();
        }
        let filter = SnippetFilter {
            query: query.to_string(),
            ..SnippetFilter::default()
        };
        search_snippets(&guard.config.snippets, &filter)
            .into_iter()
            .map(|scored| scored.snippet.to_summary())
            .collect()
    }

    fn get_snippet(&self, id: &str) -> Option<SnippetSummary> {
        let guard = self.shared.read();
        if !guard.active {
            return None;
        }
        guard
            .config
            .snippets
            .iter()
            .find(|s| s.id == id)
            .map(SnippetEntry::to_summary)
    }
}

/// Versioned JSON bundle exported/imported by [`SnippetsSyncContributor`] for `pawsh-plugin-cloud-sync`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetsSyncBundle {
    pub schema_version: u32,
    #[serde(default)]
    pub folders: Vec<String>,
    #[serde(default)]
    pub snippets: Vec<SnippetEntry>,
}

/// [`SyncContributor`] registered under scope `"snippets"` so `pawsh-plugin-cloud-sync`
/// automatically includes the Command Snippets library in encrypted sync cycles.
pub struct SnippetsSyncContributor {
    shared: Arc<SnippetsSharedState>,
}

impl SnippetsSyncContributor {
    pub fn new(shared: Arc<SnippetsSharedState>) -> Self {
        Self { shared }
    }
}

impl SyncContributor for SnippetsSyncContributor {
    fn descriptor(&self) -> SyncScopeDescriptor {
        SyncScopeDescriptor {
            scope_id: SYNC_SCOPE_ID.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: "snippets.sync.label".to_string(),
            sensitive: false,
            schema_version: SYNC_SCHEMA_VERSION,
        }
    }

    fn export_sync_payload(&self) -> Result<Vec<u8>, String> {
        let guard = self.shared.read();
        let bundle = SnippetsSyncBundle {
            schema_version: SYNC_SCHEMA_VERSION,
            folders: guard.config.all_folder_paths(),
            snippets: guard.config.snippets.clone(),
        };
        serde_json::to_vec(&bundle)
            .map_err(|e| format!("failed to serialize snippets sync bundle: {e}"))
    }

    fn import_sync_payload(&self, payload: &[u8]) -> Result<Vec<HostAction>, String> {
        let bundle: SnippetsSyncBundle = serde_json::from_slice(payload)
            .map_err(|e| format!("invalid snippets sync payload JSON: {e}"))?;
        if bundle.schema_version != SYNC_SCHEMA_VERSION {
            return Err(format!(
                "unsupported snippets sync schema version {}",
                bundle.schema_version
            ));
        }

        let mut guard = self.shared.write();
        guard.config.folders = bundle.folders;
        guard.config.snippets = bundle.snippets;
        guard.config.normalize();
        let save_action = guard.save_config_action();
        Ok(vec![save_action, HostAction::NotifyPluginUi])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_contributor_roundtrips_and_rejects_unsupported_schema() {
        let state_a = Arc::new(SnippetsSharedState::new());
        state_a.write().activate_with(None);
        state_a.write().config.create_folder("Deploy/Prod").unwrap();
        state_a.write().config.upsert_snippet(SnippetEntry {
            id: "sync-1".to_string(),
            title: "Rollout Status".to_string(),
            command: "kubectl rollout status deploy/{{app:web}}".to_string(),
            folder: Some("Deploy/Prod".to_string()),
            tags: vec!["deploy".to_string()],
            favorite: true,
            ..SnippetEntry::default()
        });

        let contrib_a = SnippetsSyncContributor::new(Arc::clone(&state_a));
        let desc = contrib_a.descriptor();
        assert_eq!(desc.scope_id, "snippets");
        assert_eq!(desc.owner.as_str(), PLUGIN_ID);
        assert_eq!(desc.schema_version, 1);

        let bytes = contrib_a.export_sync_payload().expect("export JSON");

        // Import into a fresh instance
        let state_b = Arc::new(SnippetsSharedState::new());
        state_b.write().config = SnippetsConfig::empty();
        state_b.write().active = true;
        let contrib_b = SnippetsSyncContributor::new(Arc::clone(&state_b));
        let actions = contrib_b.import_sync_payload(&bytes).expect("import JSON");
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(
            state_b
                .read()
                .config
                .folders
                .contains(&"Deploy/Prod".to_string())
        );
        assert!(
            state_b
                .read()
                .config
                .snippets
                .iter()
                .any(|s| s.id == "sync-1")
        );

        // Unsupported schema version returns error
        let bad = br#"{"schema_version":99,"folders":[],"snippets":[]}"#;
        contrib_b.import_sync_payload(bad).unwrap_err();
    }

    #[test]
    fn execution_modes_emit_exact_host_actions() {
        let s1 = SessionId::new();
        let s2 = SessionId::new();

        // 1. Insert: no trailing newline
        let ins = build_execution_actions("ls -la", ExecutionMode::Insert, Some(s1), &[s1, s2]);
        assert_eq!(ins.len(), 1);
        match &ins[0] {
            HostAction::SendSessionInput { session_id, bytes } => {
                assert_eq!(*session_id, s1);
                assert_eq!(bytes, b"ls -la");
            }
            other => panic!("unexpected action: {other:?}"),
        }

        // 2. Execute: appends '\r'
        let exec = build_execution_actions("ls -la", ExecutionMode::Execute, Some(s1), &[s1, s2]);
        assert_eq!(exec.len(), 1);
        match &exec[0] {
            HostAction::SendSessionInput { session_id, bytes } => {
                assert_eq!(*session_id, s1);
                assert_eq!(bytes, b"ls -la\r");
            }
            other => panic!("unexpected action: {other:?}"),
        }

        // 3. BroadcastExecute: sends to all targets via SendBroadcastInput
        let bcast = build_execution_actions(
            "uptime",
            ExecutionMode::BroadcastExecute,
            Some(s1),
            &[s1, s2],
        );
        assert_eq!(bcast.len(), 1);
        match &bcast[0] {
            HostAction::SendBroadcastInput { session_ids, bytes } => {
                assert_eq!(session_ids, &vec![s1, s2]);
                assert_eq!(bytes, b"uptime\r");
            }
            other => panic!("unexpected action: {other:?}"),
        }
    }
}
