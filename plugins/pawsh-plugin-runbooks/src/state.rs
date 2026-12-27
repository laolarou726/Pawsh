//! Shared runtime state, off-UI-thread serialized persistence, guarded step execution builders,
//! Runbook Editor state, and decoupled [`RunbooksSyncProvider`] / [`SyncContributor`] services for
//! `pawsh.runbooks`.

use crate::PLUGIN_ID;
use crate::i18n::RunbooksKey;
use crate::model::{
    MAX_RUNBOOK_STEPS, Runbook, RunbookImportConflictPolicy, RunbookParam, RunbookSourceFormat,
    RunbookStep, RunbooksConfig, StepRunStatus, default_starter_runbooks, parse_tags_csv,
};
use crate::store::{
    ImportMergeSummary, RUNBOOKS_SCHEMA_VERSION, RunbooksBundle, default_store_path, load_library,
    merge_imported_runbooks, save_library_atomic, validate_runbooks_limits,
};
use parking_lot::{Mutex, RwLock};
use pawsh_core::{
    PluginId, SessionId, SessionTarget, TemplateContext, global_i18n, render_template,
    unix_epoch_ms,
};
use pawsh_plugin_api::{HostAction, RunbooksSyncProvider, SyncContributor, SyncScopeDescriptor};
use pawsh_ui::components::TextEditState;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use uuid::Uuid;

/// Stable sync scope identifier registered with `SyncContributorRegistry`.
pub const SYNC_SCOPE_ID: &str = "runbooks";

/// Severity tone for the drawer's explicit status/error banner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerTone {
    Success,
    Info,
    Danger,
}

/// Dismissible status or error banner shown inside the Runbooks drawer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawerBanner {
    pub tone: BannerTone,
    pub message: String,
}

/// Identifies which text input inside the Runbooks drawer currently holds keyboard focus.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DrawerInputFocus {
    Search,
    Param(String),
}

/// Identifies which field inside the Runbook Editor modal currently holds keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EditorFocus {
    Name,
    Description,
    Tags,
    StepTitle(usize),
    StepNotes(usize),
    StepLanguage(usize),
    StepCommand(usize),
}

/// Editable step draft inside [`RunbookEditorState`].
#[derive(Clone, Debug)]
pub struct StepEditorDraft {
    pub id: String,
    pub title: TextEditState,
    pub notes: TextEditState,
    pub language: TextEditState,
    pub command: TextEditState,
}

impl StepEditorDraft {
    #[must_use]
    pub fn new_empty(step_number: usize) -> Self {
        Self {
            id: Uuid::new_v4().simple().to_string(),
            title: TextEditState::new(global_i18n().fmt(RunbooksKey::step_badge(step_number))),
            notes: TextEditState::default(),
            language: TextEditState::new("bash"),
            command: TextEditState::default(),
        }
    }

    #[must_use]
    pub fn from_step(step: &RunbookStep) -> Self {
        Self {
            id: step.id.clone(),
            title: TextEditState::new(step.title.clone()),
            notes: TextEditState::new(step.notes.clone()),
            language: TextEditState::new(step.language.clone()),
            command: TextEditState::new(step.command.clone()),
        }
    }
}

/// Modal editor draft state for creating or editing a [`Runbook`].
#[derive(Clone, Debug)]
pub struct RunbookEditorState {
    pub editing_id: Option<String>,
    pub existing_author: Option<String>,
    pub existing_source_format: RunbookSourceFormat,
    pub existing_params: Vec<RunbookParam>,
    pub name: TextEditState,
    pub description: TextEditState,
    pub tags: TextEditState,
    pub steps: Vec<StepEditorDraft>,
    pub focus: EditorFocus,
    pub validation_error: Option<RunbooksKey>,
}

impl RunbookEditorState {
    #[must_use]
    pub fn new_empty() -> Self {
        Self {
            editing_id: None,
            existing_author: None,
            existing_source_format: RunbookSourceFormat::Manual,
            existing_params: Vec::new(),
            name: TextEditState::default(),
            description: TextEditState::default(),
            tags: TextEditState::default(),
            steps: vec![StepEditorDraft::new_empty(1)],
            focus: EditorFocus::Name,
            validation_error: None,
        }
    }

    #[must_use]
    pub fn from_runbook(rb: &Runbook) -> Self {
        let steps = if rb.steps.is_empty() {
            vec![StepEditorDraft::new_empty(1)]
        } else {
            rb.steps.iter().map(StepEditorDraft::from_step).collect()
        };
        Self {
            editing_id: Some(rb.id.clone()),
            existing_author: rb.author.clone(),
            existing_source_format: rb.source_format,
            existing_params: rb.params.clone(),
            name: TextEditState::new(rb.name.clone()),
            description: TextEditState::new(rb.description.clone()),
            tags: TextEditState::new(rb.tags.join(", ")),
            steps,
            focus: EditorFocus::Name,
            validation_error: None,
        }
    }

    pub fn active_edit(&self) -> Option<&TextEditState> {
        match self.focus {
            EditorFocus::Name => Some(&self.name),
            EditorFocus::Description => Some(&self.description),
            EditorFocus::Tags => Some(&self.tags),
            EditorFocus::StepTitle(i) => self.steps.get(i).map(|s| &s.title),
            EditorFocus::StepNotes(i) => self.steps.get(i).map(|s| &s.notes),
            EditorFocus::StepLanguage(i) => self.steps.get(i).map(|s| &s.language),
            EditorFocus::StepCommand(i) => self.steps.get(i).map(|s| &s.command),
        }
    }

    pub fn active_edit_mut(&mut self) -> Option<&mut TextEditState> {
        match self.focus {
            EditorFocus::Name => Some(&mut self.name),
            EditorFocus::Description => Some(&mut self.description),
            EditorFocus::Tags => Some(&mut self.tags),
            EditorFocus::StepTitle(i) => self.steps.get_mut(i).map(|s| &mut s.title),
            EditorFocus::StepNotes(i) => self.steps.get_mut(i).map(|s| &mut s.notes),
            EditorFocus::StepLanguage(i) => self.steps.get_mut(i).map(|s| &mut s.language),
            EditorFocus::StepCommand(i) => self.steps.get_mut(i).map(|s| &mut s.command),
        }
    }

    pub fn add_step(&mut self) {
        if self.steps.len() >= MAX_RUNBOOK_STEPS {
            return;
        }
        let next_idx = self.steps.len();
        self.steps.push(StepEditorDraft::new_empty(next_idx + 1));
        self.focus = EditorFocus::StepCommand(next_idx);
        self.validation_error = None;
    }

    pub fn remove_step(&mut self, idx: usize) {
        if self.steps.len() <= 1 || idx >= self.steps.len() {
            return;
        }
        self.steps.remove(idx);
        self.focus = EditorFocus::Name;
        self.validation_error = None;
    }

    pub fn move_step(&mut self, idx: usize, up: bool) {
        if up && idx > 0 && idx < self.steps.len() {
            self.steps.swap(idx, idx - 1);
            self.focus = EditorFocus::StepCommand(idx - 1);
        } else if !up && idx + 1 < self.steps.len() {
            self.steps.swap(idx, idx + 1);
            self.focus = EditorFocus::StepCommand(idx + 1);
        }
    }

    pub fn focus_cycle(&mut self, reverse: bool) {
        let mut order = vec![
            EditorFocus::Name,
            EditorFocus::Description,
            EditorFocus::Tags,
        ];
        for idx in 0..self.steps.len() {
            order.push(EditorFocus::StepTitle(idx));
            order.push(EditorFocus::StepNotes(idx));
            order.push(EditorFocus::StepLanguage(idx));
            order.push(EditorFocus::StepCommand(idx));
        }
        let pos = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        let next = if reverse {
            if pos == 0 { order.len() - 1 } else { pos - 1 }
        } else {
            (pos + 1) % order.len()
        };
        self.focus = order[next];
    }

    /// Validates draft fields and constructs a [`Runbook`] ready to upsert into the library.
    pub fn build_runbook(&self) -> Result<Runbook, RunbooksKey> {
        let name = self.name.text().trim().to_string();
        if name.is_empty() {
            return Err(RunbooksKey::ErrNameRequired);
        }
        let mut built_steps = Vec::new();
        for (idx, step) in self.steps.iter().enumerate() {
            let cmd = step.command.text().trim().to_string();
            if cmd.is_empty() {
                continue;
            }
            let title = {
                let t = step.title.text().trim();
                if t.is_empty() {
                    global_i18n().fmt(RunbooksKey::step_badge(idx + 1))
                } else {
                    t.to_string()
                }
            };
            let lang = {
                let l = step.language.text().trim();
                if l.is_empty() {
                    "bash".to_string()
                } else {
                    l.to_string()
                }
            };
            built_steps.push(RunbookStep {
                id: step.id.clone(),
                title,
                notes: step.notes.text().trim().to_string(),
                language: lang,
                command: cmd,
            });
        }
        if built_steps.is_empty() {
            return Err(RunbooksKey::ErrStepRequired);
        }

        Ok(Runbook {
            id: self
                .editing_id
                .clone()
                .unwrap_or_else(|| Uuid::new_v4().simple().to_string()),
            name,
            description: self.description.text().trim().to_string(),
            tags: parse_tags_csv(self.tags.text()),
            author: self.existing_author.clone(),
            source_format: self.existing_source_format,
            params: self.existing_params.clone(),
            steps: built_steps,
            updated_at_ms: unix_epoch_ms(),
        })
    }
}

/// Request metadata bundled when invoking a step action from the Runbooks drawer.
#[derive(Clone, Debug)]
pub struct StepActionRequest {
    pub runbook_id: String,
    pub step_id: String,
    pub active_session: Option<SessionId>,
    pub target: Option<SessionTarget>,
    pub session_title: Option<String>,
    pub cwd: Option<String>,
}

/// Plugin-private UI messages dispatched via `HostAction::plugin_message(PLUGIN_ID, msg)`.
#[derive(Clone, Debug)]
pub enum RunbooksMessage {
    ToggleDrawer,
    CloseDrawer,
    FocusDrawerInput(Option<DrawerInputFocus>),
    SetSearchSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearSearch,
    SelectTag(Option<String>),
    SelectRunbook(String),
    SetConflictPolicy(RunbookImportConflictPolicy),
    SetParamChoice {
        runbook_id: String,
        param_name: String,
        value: String,
    },
    SetParamSelection {
        runbook_id: String,
        param_name: String,
        anchor: Option<usize>,
        cursor: usize,
    },
    ResetParams(String),
    CopyStep(Box<StepActionRequest>),
    InsertStep(Box<StepActionRequest>),
    RunStepGuarded(Box<StepActionRequest>),
    OpenNewEditor,
    OpenEditEditor(String),
    DeleteRunbook(String),
    DismissBanner,
    ApplyImportedRunbooks {
        runbooks: Vec<Runbook>,
    },
    ReportImportError(String),
    ReportExportSuccess(String),
    ReportExportError(String),
    ReportSaveError(String),
    FocusEditor(EditorFocus),
    SetEditorSelection {
        focus: EditorFocus,
        anchor: Option<usize>,
        cursor: usize,
    },
    EditorAddStep,
    EditorRemoveStep(usize),
    EditorMoveStep {
        index: usize,
        up: bool,
    },
    SaveEditor,
    CancelEditor,
}

/// Mutable runtime state protected by [`RunbooksSharedState`].
#[derive(Debug)]
pub struct RunbooksRuntime {
    pub active: bool,
    pub config: RunbooksConfig,
    pub store_path: PathBuf,
    pub runbooks: Vec<Runbook>,
    pub drawer_open: bool,
    pub search_edit: TextEditState,
    pub active_tag: Option<String>,
    pub selected_runbook_id: Option<String>,
    pub drawer_focus: Option<DrawerInputFocus>,
    /// Live parameter edits keyed by `runbook_id -> (param_name -> TextEditState)`.
    pub param_edits: HashMap<String, BTreeMap<String, TextEditState>>,
    /// Per-step status keyed by `(runbook_id, step_id)`.
    pub step_statuses: HashMap<(String, String), StepRunStatus>,
    /// Set once the background startup/re-activation load has completed for the active cycle.
    pub disk_load_completed: bool,
    /// Set whenever the user or sync mutates `runbooks` in-memory during the active cycle so a
    /// late startup disk load can never clobber newer edits.
    pub library_mutated_since_activate: bool,
    /// Active Runbook Editor modal state, if open.
    pub editor: Option<RunbookEditorState>,
    /// Set when domain `deactivate()` clears an open editor modal so `UiPlugin::on_deactivate`
    /// knows to emit `HostAction::CloseOverlay`.
    pub pending_close_overlay_on_ui_deactivate: bool,
    /// Explicit dismissible status/error banner.
    pub banner: Option<DrawerBanner>,
    /// Session metadata mirrors kept updated via `HostEvent` hooks.
    pub session_targets: HashMap<SessionId, SessionTarget>,
    pub session_titles: HashMap<SessionId, String>,
    pub session_cwds: HashMap<SessionId, String>,
}

impl RunbooksRuntime {
    #[must_use]
    pub fn new(config_root: &Path) -> Self {
        let runbooks = default_starter_runbooks();
        let first_id = runbooks.first().map(|r| r.id.clone());
        Self {
            active: false,
            config: RunbooksConfig::default(),
            store_path: default_store_path(config_root),
            runbooks,
            drawer_open: false,
            search_edit: TextEditState::default(),
            active_tag: None,
            selected_runbook_id: first_id,
            drawer_focus: None,
            param_edits: HashMap::new(),
            step_statuses: HashMap::new(),
            disk_load_completed: false,
            library_mutated_since_activate: false,
            editor: None,
            pending_close_overlay_on_ui_deactivate: false,
            banner: None,
            session_targets: HashMap::new(),
            session_titles: HashMap::new(),
            session_cwds: HashMap::new(),
        }
    }

    pub fn activate_with(&mut self, raw_config: Option<&toml::Value>, config_root: &Path) {
        self.active = true;
        self.pending_close_overlay_on_ui_deactivate = false;
        self.disk_load_completed = false;
        self.library_mutated_since_activate = false;
        self.config = RunbooksConfig::from_toml(raw_config);
        self.drawer_open = self.config.drawer_open;
        self.store_path = default_store_path(config_root);
        if let Some(ref sel) = self.config.selected_runbook_id {
            self.selected_runbook_id = Some(sel.clone());
        }
        self.ensure_valid_selection();
    }

    pub fn apply_loaded_library(&mut self, runbooks: Vec<Runbook>) {
        self.runbooks = runbooks;
        self.ensure_valid_selection();
    }

    pub fn deactivate(&mut self) {
        self.active = false;
        self.drawer_open = false;
        self.drawer_focus = None;
        self.disk_load_completed = false;
        self.library_mutated_since_activate = false;
        if self.editor.take().is_some() {
            self.pending_close_overlay_on_ui_deactivate = true;
        }
        self.banner = None;
        self.step_statuses.clear();
        self.session_targets.clear();
        self.session_titles.clear();
        self.session_cwds.clear();
    }

    pub fn take_pending_close_overlay(&mut self) -> bool {
        std::mem::replace(&mut self.pending_close_overlay_on_ui_deactivate, false)
    }

    pub fn ensure_valid_selection(&mut self) {
        let valid = self
            .selected_runbook_id
            .as_deref()
            .is_some_and(|id| self.runbooks.iter().any(|r| r.id == id));
        if !valid {
            self.selected_runbook_id = self.runbooks.first().map(|r| r.id.clone());
        }
    }

    #[must_use]
    pub fn selected_runbook(&self) -> Option<&Runbook> {
        let id = self.selected_runbook_id.as_deref()?;
        self.runbooks.iter().find(|r| r.id == id)
    }

    /// Collects all unique tags across the library in deterministic sorted order.
    #[must_use]
    pub fn all_tags(&self) -> Vec<String> {
        let mut tags: Vec<String> = Vec::new();
        for rb in &self.runbooks {
            for tag in &rb.tags {
                if !tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                    tags.push(tag.clone());
                }
            }
        }
        tags.sort_by_key(|t| t.to_ascii_lowercase());
        tags
    }

    /// Returns filtered runbooks matching the active search query and tag chip.
    #[must_use]
    pub fn filtered_runbooks(&self) -> Vec<&Runbook> {
        let q = self.search_edit.text();
        let tag = self.active_tag.as_deref();
        self.runbooks
            .iter()
            .filter(|rb| rb.matches_filter(q, tag))
            .collect()
    }

    /// Returns the live parameter value map for `runbook`, combining any user edits in
    /// `param_edits` with defaults declared on `runbook`.
    #[must_use]
    pub fn param_values_for(&self, runbook: &Runbook) -> BTreeMap<String, String> {
        let mut values = runbook.default_param_values();
        if let Some(edits) = self.param_edits.get(&runbook.id) {
            for (k, edit) in edits {
                values.insert(k.clone(), edit.text().to_string());
            }
        }
        values
    }

    /// Ensures every parameter of `runbook_id` has a populated [`TextEditState`] entry.
    pub fn ensure_param_edits(&mut self, runbook_id: &str) {
        let Some(rb) = self.runbooks.iter().find(|r| r.id == runbook_id).cloned() else {
            return;
        };
        let entry = self.param_edits.entry(rb.id.clone()).or_default();
        for param in rb.effective_params() {
            entry
                .entry(param.name.clone())
                .or_insert_with(|| TextEditState::new(param.effective_default()));
        }
    }

    /// Renders `step` using the current parameter values and session [`TemplateContext`].
    #[must_use]
    pub fn render_step_command(
        &self,
        runbook: &Runbook,
        step: &RunbookStep,
        ctx: &TemplateContext,
    ) -> String {
        let values = self.param_values_for(runbook);
        let defaults = runbook.default_param_values();
        render_template(&step.command, ctx, &values, &defaults)
    }

    #[must_use]
    pub fn save_config_action(&self) -> HostAction {
        HostAction::try_save_plugin_config(PLUGIN_ID, &self.config)
            .unwrap_or_else(|_| HostAction::save_plugin_config(PLUGIN_ID, toml::Table::new()))
    }
}

/// Builds the exact [`HostAction`] sequence to **Copy** a rendered step command to the clipboard.
#[must_use]
pub fn build_step_copy_actions(rendered_command: String) -> Vec<HostAction> {
    if rendered_command.trim().is_empty() {
        return Vec::new();
    }
    vec![HostAction::WriteClipboard(rendered_command)]
}

/// Builds the exact [`HostAction`] sequence to **Insert** a rendered step command into the
/// active terminal prompt WITHOUT executing.
///
/// SECURITY INVARIANT: Strips ALL `\r`/`\n` (including internal line breaks on multi-line
/// runbook steps, flattening `\` continuations and joining lines safely) so inserting a step
/// can NEVER trigger premature shell execution before the user reviews and presses Enter.
#[must_use]
pub fn build_step_insert_actions(session_id: SessionId, rendered_command: &str) -> Vec<HostAction> {
    let sanitized = flatten_command_for_non_executing_insert(rendered_command);
    if sanitized.is_empty() {
        return Vec::new();
    }
    vec![HostAction::SendSessionInput {
        session_id,
        bytes: sanitized.into_bytes(),
    }]
}

fn flatten_command_for_non_executing_insert(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim_matches('\n');
    if !trimmed.contains('\n') {
        return trimmed.trim().to_string();
    }

    let mut out = String::new();
    let mut continued = false;
    for line in trimmed.lines() {
        let part = line.trim();
        if part.is_empty() {
            continue;
        }
        let has_continuation = part.ends_with('\\') && !part.ends_with("\\\\");
        let clean_part = if has_continuation {
            part.trim_end_matches('\\').trim_end()
        } else {
            part
        };
        if clean_part.is_empty() {
            continued = has_continuation;
            continue;
        }
        if !out.is_empty() {
            let needs_space_only = continued
                || out.ends_with("&&")
                || out.ends_with("||")
                || out.ends_with('|')
                || out.ends_with(';')
                || out.ends_with('{')
                || out.ends_with('(')
                || out.ends_with(" then")
                || out.ends_with(" do");
            if needs_space_only {
                out.push(' ');
            } else {
                out.push_str("; ");
            }
        }
        out.push_str(clean_part);
        continued = has_continuation;
    }
    out
}

/// Builds the exact [`HostAction`] sequence to **Run** a rendered step command through Pawsh's
/// environment-isolation command guard (`HostAction::ExecuteGuardedCommand`).
///
/// SECURITY INVARIANT: Never emits raw unguarded `\r` via [`HostAction::SendSessionInput`].
#[must_use]
pub fn build_step_run_actions(session_id: SessionId, rendered_command: &str) -> Vec<HostAction> {
    let clean = rendered_command.trim_end_matches(['\r', '\n']).to_string();
    if clean.trim().is_empty() {
        return Vec::new();
    }
    vec![HostAction::ExecuteGuardedCommand {
        session_id,
        command: clean,
    }]
}

/// Thread-safe shared state between [`crate::RunbooksPlugin`], [`crate::RunbooksUiPlugin`],
/// [`RunbooksSyncService`], and [`RunbooksSyncContributor`].
pub struct RunbooksSharedState {
    inner: RwLock<RunbooksRuntime>,
    /// Serializes background disk saves so rapid edits can never overwrite newer state with a stale snapshot.
    persist_lock: Arc<Mutex<()>>,
    /// Monotonic revision bumped whenever runbooks or UI state updates asynchronously.
    revision: AtomicU64,
}

impl RunbooksSharedState {
    #[must_use]
    pub fn new(config_root: &Path) -> Self {
        Self {
            inner: RwLock::new(RunbooksRuntime::new(config_root)),
            persist_lock: Arc::new(Mutex::new(())),
            revision: AtomicU64::new(0),
        }
    }

    pub fn read(&self) -> parking_lot::RwLockReadGuard<'_, RunbooksRuntime> {
        self.inner.read()
    }

    pub fn write(&self) -> parking_lot::RwLockWriteGuard<'_, RunbooksRuntime> {
        self.inner.write()
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.inner.read().active
    }

    #[must_use]
    pub fn is_drawer_open(&self) -> bool {
        let g = self.inner.read();
        g.active && g.drawer_open
    }

    pub fn bump_revision(&self) -> u64 {
        self.revision.fetch_add(1, Ordering::AcqRel) + 1
    }

    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Persists the **latest** runbooks snapshot atomically while holding `persist_lock` so
    /// concurrent background saves never write stale data out of order.
    pub fn persist_latest_blocking(&self) -> Result<(), String> {
        let _guard = self.persist_lock.lock();
        let (path, snapshot) = {
            let g = self.inner.read();
            (g.store_path.clone(), g.runbooks.clone())
        };
        save_library_atomic(&path, &snapshot).map_err(|e| e.to_string())
    }

    /// Loads `store_path` from disk (seeding starters on `NotFound`) and updates runtime state
    /// while holding `persist_lock`.
    ///
    /// If the user or Cloud Sync already mutated `runbooks` in-memory during the current
    /// activation cycle (`library_mutated_since_activate`), the late disk load is skipped so
    /// newer in-memory changes are never clobbered.
    pub fn load_from_disk_blocking(&self) -> Result<(), String> {
        let _guard = self.persist_lock.lock();
        let (path, active, already_mutated) = {
            let g = self.inner.read();
            (
                g.store_path.clone(),
                g.active,
                g.library_mutated_since_activate,
            )
        };
        if !active {
            return Ok(());
        }
        if already_mutated {
            let mut g = self.inner.write();
            if g.active {
                g.disk_load_completed = true;
            }
            return Ok(());
        }
        match load_library(&path) {
            Ok(loaded) => {
                let mut g = self.inner.write();
                if g.active {
                    if !g.library_mutated_since_activate {
                        g.apply_loaded_library(loaded);
                    }
                    g.disk_load_completed = true;
                }
                self.bump_revision();
                Ok(())
            }
            Err(err) => {
                let msg = global_i18n().fmt(RunbooksKey::err_import_failed(&err.to_string()));
                let mut g = self.inner.write();
                if g.active {
                    g.disk_load_completed = true;
                    g.banner = Some(DrawerBanner {
                        tone: BannerTone::Danger,
                        message: msg,
                    });
                }
                self.bump_revision();
                Err(err.to_string())
            }
        }
    }

    /// Ensures the active cycle's startup/re-activation disk load has run exactly once under
    /// `persist_lock`. Callers that arrive after an in-flight load wait for it to finish and
    /// return immediately without double-reading disk.
    pub fn ensure_loaded_from_disk_blocking(&self) -> Result<(), String> {
        {
            let _guard = self.persist_lock.lock();
            let g = self.inner.read();
            if !g.active || g.disk_load_completed || g.library_mutated_since_activate {
                return Ok(());
            }
        }
        self.load_from_disk_blocking()
    }

    /// Exports the current runbooks library as versioned UTF-8 JSON bytes.
    pub fn export_sync_json(&self) -> Result<Vec<u8>, String> {
        let runbooks = self.inner.read().runbooks.clone();
        let bundle = RunbooksBundle::new(runbooks);
        serde_json::to_vec(&bundle).map_err(|e| format!("failed to serialize runbooks bundle: {e}"))
    }

    /// Imports, validates, merges (Overwrite by ID/name), and atomically persists a versioned
    /// UTF-8 JSON runbooks bundle to `store_path`, returning how many runbooks were applied.
    pub fn merge_sync_json(&self, payload: &[u8]) -> Result<ImportMergeSummary, String> {
        if payload.len() > crate::model::MAX_RUNBOOK_FILE_BYTES {
            return Err("runbooks sync payload exceeds 4 MiB limit".to_string());
        }
        let bundle: RunbooksBundle = serde_json::from_slice(payload)
            .map_err(|e| format!("invalid runbooks sync bundle: {e}"))?;
        if bundle.schema_version != RUNBOOKS_SCHEMA_VERSION {
            return Err(format!(
                "unsupported runbooks sync schema version {}",
                bundle.schema_version
            ));
        }
        validate_runbooks_limits(&bundle.runbooks).map_err(|e| e.to_string())?;

        // Serialize merge + atomic disk persistence under `persist_lock` (always acquired outside
        // `self.inner`) so merged runbooks survive restarts and never race concurrent saves.
        let _persist_guard = self.persist_lock.lock();
        let (store_path, mut next_runbooks) = {
            let g = self.inner.read();
            (g.store_path.clone(), g.runbooks.clone())
        };
        let summary = merge_imported_runbooks(
            &mut next_runbooks,
            bundle.runbooks,
            RunbookImportConflictPolicy::Overwrite,
        )
        .map_err(|e| e.to_string())?;
        validate_runbooks_limits(&next_runbooks).map_err(|e| e.to_string())?;
        save_library_atomic(&store_path, &next_runbooks).map_err(|e| e.to_string())?;

        {
            let mut g = self.inner.write();
            g.runbooks = next_runbooks;
            g.library_mutated_since_activate = true;
            g.disk_load_completed = true;
            g.ensure_valid_selection();
        }
        self.bump_revision();
        Ok(summary)
    }
}

/// Decoupled [`RunbooksSyncProvider`] registered in `ServiceRegistry` so Cloud Sync (Phase 5.5)
/// can export and merge runbooks with zero plugin-to-plugin compile-time dependencies.
pub struct RunbooksSyncService {
    shared: Arc<RunbooksSharedState>,
}

impl RunbooksSyncService {
    #[must_use]
    pub fn new(shared: Arc<RunbooksSharedState>) -> Self {
        Self { shared }
    }
}

impl RunbooksSyncProvider for RunbooksSyncService {
    fn export_runbooks_json(&self) -> Result<Vec<u8>, String> {
        self.shared.export_sync_json()
    }

    fn merge_runbooks_json(&self, payload: &[u8]) -> Result<usize, String> {
        let summary = self.shared.merge_sync_json(payload)?;
        Ok(summary.applied_count())
    }
}

/// [`SyncContributor`] registered under scope `"runbooks"` in `SyncContributorRegistry`.
pub struct RunbooksSyncContributor {
    shared: Arc<RunbooksSharedState>,
}

impl RunbooksSyncContributor {
    #[must_use]
    pub fn new(shared: Arc<RunbooksSharedState>) -> Self {
        Self { shared }
    }
}

impl SyncContributor for RunbooksSyncContributor {
    fn descriptor(&self) -> SyncScopeDescriptor {
        SyncScopeDescriptor {
            scope_id: SYNC_SCOPE_ID.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: RunbooksKey::SyncLabel.key().to_string(),
            sensitive: false,
            schema_version: RUNBOOKS_SCHEMA_VERSION,
        }
    }

    fn export_sync_payload(&self) -> Result<Vec<u8>, String> {
        self.shared.export_sync_json()
    }

    fn import_sync_payload(&self, payload: &[u8]) -> Result<Vec<HostAction>, String> {
        let _summary = self.shared.merge_sync_json(payload)?;
        Ok(vec![HostAction::NotifyPluginUi])
    }
}
