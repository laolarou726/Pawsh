//! Command Snippets Library plugin (`pawsh.snippets`) for Pawsh.
//!
//! Provides:
//! - Hierarchical folder-organized command snippets library with tags, favorites, shell/OS hints,
//!   and persisted custom parameter defaults
//! - Built-in context variable substitution (`{{host}}`, `{{user}}`, `{{cwd}}`, `{{session}}`,
//!   `{{date}}`, `{{time}}`) and interactive variable prompt modal (`{{var}}`, `{{var:default}}`,
//!   `{{var|prompt|default}}`)
//! - Fast multi-token fuzzy search across title, folder, tags, description, and command body
//! - Three explicit execution modes: **Insert** (no newline), **Execute** (`\r`), and
//!   **Broadcast Execute** across open terminal panes
//! - [`SnippetProvider`] registered in `ServiceRegistry` + [`SyncContributor`] (`scope: "snippets"`)
//!   for seamless integration with Command Palette and `pawsh-plugin-cloud-sync`

pub mod drawer;
pub mod i18n;
pub mod modals;
pub mod model;
pub mod search;
pub mod state;
pub mod template;

pub use model::{
    DEFAULT_DRAWER_WIDTH_PX, ExecutionMode, FolderTreeRow, MAX_DRAWER_WIDTH_PX,
    MIN_DRAWER_WIDTH_PX, OsHint, ShellHint, SnippetEntry, SnippetsConfig, folder_ancestors,
    folder_leaf_name, is_same_or_descendant_folder, normalize_folder_path, parent_folder_path,
    parse_tags_csv,
};
pub use search::{ScoredSnippet, SnippetFilter, fuzzy_score, fuzzy_token_score, search_snippets};
pub use state::{
    DrawerInputFocus, EditorField, LaunchSnippetRequest, ParamPromptState, SYNC_SCHEMA_VERSION,
    SYNC_SCOPE_ID, SnippetEditorState, SnippetsMessage, SnippetsProviderService, SnippetsRuntime,
    SnippetsSharedState, SnippetsSyncBundle, SnippetsSyncContributor, build_execution_actions,
    collect_broadcast_session_ids,
};
pub use template::{
    BuiltinVar, ParsedTemplate, TemplateContext, TemplateToken, TemplateVarSpec,
    extract_interactive_vars, parse_template, render_template,
};

use gpui_kit::{AnyElement, App, Keystroke, Window};
use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, OverlayId,
    PawshPlugin, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, SnippetProvider,
    SyncContributor, TitlebarButtonDescriptor, TitlebarSlot,
};
use pawsh_ui::components::TextEditOutcome;
use pawsh_ui::motion::{MotionPolicy, PresenceController};
use pawsh_ui::{HostActionSink, IconName, SidebarRenderOutput, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::path::Path;
use std::sync::Arc;

/// Canonical plugin identifier for Pawsh's Command Snippets Library plugin.
pub const PLUGIN_ID: &str = "pawsh.snippets";

/// Embedded SVG icon asset path registered during `SnippetsPlugin::init`.
pub const ICON_SNIPPETS_ASSET_PATH: &str = "icons/pawsh-snippets-code.svg";

const ICON_SNIPPETS_SVG: &[u8] = IconName::Code.svg_bytes();

pub const CMD_TOGGLE_DRAWER: &str = "pawsh.snippets.toggle_drawer";
pub const CMD_QUICK_RUN: &str = "pawsh.snippets.quick_run";
pub const CMD_NEW_SNIPPET: &str = "pawsh.snippets.new_snippet";

pub const OVERLAY_QUICK_RUN: &str = "pawsh.snippets.quick_run";
pub const OVERLAY_PARAM_PROMPT: &str = "pawsh.snippets.param_prompt";
pub const OVERLAY_EDITOR: &str = "pawsh.snippets.editor";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::WORKSPACE_VIEW
    .union(PluginCapabilities::TITLEBAR_UI)
    .union(PluginCapabilities::OVERLAY_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::KEYBINDINGS)
    .union(PluginCapabilities::SERVICES)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE);

const SUBSCRIBED_HOOKS: HookFlags = HookFlags::ON_LOCALE_CHANGED
    .union(HookFlags::ON_SESSION_OPENED)
    .union(HookFlags::ON_SESSION_CLOSED)
    .union(HookFlags::ON_TITLE_CHANGED)
    .union(HookFlags::ON_CWD_CHANGED)
    .union(HookFlags::ON_ACTIVE_PANE_CHANGED);

/// Constructs the paired domain (`PawshPlugin`) and GPUI UI (`UiPlugin`) instances for
/// `pawsh.snippets` sharing synchronized library, session-context, and modal state.
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(SnippetsSharedState::new());
    (
        Box::new(SnippetsPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(SnippetsUiPlugin {
            drawer_presence: PresenceController::new(false, &MotionPolicy::instant()),
            shared,
        }),
    )
}

/// Zero-UI lifecycle plugin registering i18n bundles, SVG icon, commands, keybindings,
/// [`SnippetProvider`] service, and `"snippets"` [`SyncContributor`].
pub struct SnippetsPlugin {
    shared: Arc<SnippetsSharedState>,
}

impl SnippetsPlugin {
    pub fn with_shared(shared: Arc<SnippetsSharedState>) -> Self {
        Self { shared }
    }

    pub fn shared(&self) -> &Arc<SnippetsSharedState> {
        &self.shared
    }
}

impl PawshPlugin for SnippetsPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Command Snippets",
            version: env!("CARGO_PKG_VERSION"),
            description: "Hierarchical parameterized command snippets library with fuzzy search, cloud sync, and Insert/Execute/Broadcast actions.",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: CAPABILITIES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        ctx.register_svg_asset(ICON_SNIPPETS_ASSET_PATH, ICON_SNIPPETS_SVG);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.shared.write().activate_with(ctx.raw_config());
        ctx.subscribe_hooks(SUBSCRIBED_HOOKS)?;

        let provider: Arc<dyn SnippetProvider> =
            Arc::new(SnippetsProviderService::new(Arc::clone(&self.shared)));
        ctx.register_service::<Arc<dyn SnippetProvider>>(Arc::new(provider))?;

        let sync_contributor: Arc<dyn SyncContributor> =
            Arc::new(SnippetsSyncContributor::new(Arc::clone(&self.shared)));
        ctx.register_sync_contributor(sync_contributor)?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_DRAWER, PLUGIN_ID, "Toggle Snippets Drawer")
                .with_description("Show or hide the Command Snippets Library sidebar drawer")
                .with_category("Terminal")
                .with_icon(IconName::Code.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-shift-s", "ctrl-shift-s"))
                .with_shortcut_hints("⌘⇧S", "Ctrl+Shift+S"),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_QUICK_RUN, PLUGIN_ID, "Snippets: Quick Run…")
                .with_description(
                    "Fuzzy-search and insert, execute, or broadcast a command snippet",
                )
                .with_category("Terminal")
                .with_icon(IconName::Code.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-k", "ctrl-alt-k"))
                .with_shortcut_hints("⌘⌥K", "Ctrl+Alt+K"),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_NEW_SNIPPET, PLUGIN_ID, "Snippets: New Command Snippet…")
                .with_description("Create a new parameterized command snippet in your library")
                .with_category("Terminal")
                .with_icon(IconName::Code.asset_path()),
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.write().deactivate();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let mut guard = self.shared.write();
        guard.config = SnippetsConfig::from_toml(Some(config));
        guard.drawer_open = guard.config.drawer_open;
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionOpened { session_id, target } => {
                let mut guard = self.shared.write();
                guard.session_targets.insert(*session_id, target.clone());
                guard
                    .session_titles
                    .insert(*session_id, target.label.clone());
                Vec::new()
            }
            HostEvent::SessionClosed { session_id } => {
                let mut guard = self.shared.write();
                guard.session_cwds.remove(session_id);
                guard.session_targets.remove(session_id);
                guard.session_titles.remove(session_id);
                Vec::new()
            }
            HostEvent::SessionTitleChanged { session_id, title } => {
                self.shared
                    .write()
                    .session_titles
                    .insert(*session_id, title.clone());
                Vec::new()
            }
            HostEvent::CwdChanged { session_id, cwd } => {
                self.shared
                    .write()
                    .session_cwds
                    .insert(*session_id, cwd.clone());
                Vec::new()
            }
            HostEvent::SessionCwdUpdated(update) => {
                self.shared
                    .write()
                    .session_cwds
                    .insert(update.session_id, update.cwd.clone());
                Vec::new()
            }
            HostEvent::ActivePaneChanged(_) => {
                let mut guard = self.shared.write();
                if guard.drawer_focus.is_some() {
                    guard.drawer_focus = None;
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }
}

/// GPUI 0.3 UI companion plugin for `pawsh.snippets`.
pub struct SnippetsUiPlugin {
    shared: Arc<SnippetsSharedState>,
    drawer_presence: PresenceController,
}

impl SnippetsUiPlugin {
    pub fn with_shared(shared: Arc<SnippetsSharedState>) -> Self {
        let open = shared.is_drawer_open();
        Self {
            shared,
            drawer_presence: PresenceController::new(open, &MotionPolicy::instant()),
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
                let mut actions = guard.launch_snippet(
                    &req.snippet_id,
                    req.mode,
                    req.active_session,
                    req.target.as_ref(),
                    req.session_title.as_deref(),
                    req.cwd.as_deref(),
                    req.broadcast_targets,
                );
                // If quick-run didn't transition to param prompt, close any active overlay
                let opening_param_prompt = actions.iter().any(|a| {
                    matches!(
                        a,
                        HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_PARAM_PROMPT
                    )
                });
                if !opening_param_prompt {
                    actions.insert(0, HostAction::CloseOverlay);
                }
                actions
            }
            SnippetsMessage::OpenQuickRun => {
                guard.quick_run_query.clear();
                guard.quick_run_selected = 0;
                guard.drawer_focus = None;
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
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SetQuickRunMode(mode) => {
                guard.quick_run_mode = mode;
                vec![HostAction::NotifyPluginUi]
            }
            SnippetsMessage::SelectQuickRunIndex(idx) => {
                guard.quick_run_selected = idx;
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
                    let active_sid = view.active_session.map(|s| s.id);
                    let active_target = view.active_session.map(|s| s.target.clone());
                    let active_title = view.active_session.map(|s| s.title.clone());
                    let active_cwd = view
                        .active_cursor
                        .and_then(|c| c.cwd.as_deref())
                        .map(ToString::to_string);
                    let broadcast_targets = collect_broadcast_session_ids(view);
                    let mut actions = guard.launch_snippet(
                        &chosen.snippet.id,
                        mode,
                        active_sid,
                        active_target.as_ref(),
                        active_title.as_deref(),
                        active_cwd.as_deref(),
                        broadcast_targets,
                    );
                    let opening_prompt = actions.iter().any(|a| {
                        matches!(
                            a,
                            HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_PARAM_PROMPT
                        )
                    });
                    if !opening_prompt {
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

        if key == "escape" {
            self.shared.write().param_prompt = None;
            return Some(vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]);
        }

        let mut guard = self.shared.write();
        let prompt = guard.param_prompt.as_mut()?;

        if let Some(edit) = prompt.active_edit_mut() {
            match edit.handle_keystroke(keystroke, cx, false) {
                TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                TextEditOutcome::Ignored => {}
            }
        }

        if key == "tab" {
            if mods.shift {
                prompt.focus_prev();
            } else {
                prompt.focus_next();
            }
            return Some(vec![HostAction::NotifyPluginUi]);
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
        self.drawer_presence.set_immediate(false);
        self.shared.write().deactivate();
        vec![HostAction::NotifyPluginUi]
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        let Ok(msg) = msg.downcast::<SnippetsMessage>() else {
            return Vec::new();
        };
        self.process_message(*msg)
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_LOCALE_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if Self::overlay_is(view.active_overlay, OVERLAY_QUICK_RUN)
            || Self::overlay_is(view.active_overlay, OVERLAY_PARAM_PROMPT)
            || Self::overlay_is(view.active_overlay, OVERLAY_EDITOR)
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
            _ => Vec::new(),
        }
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if Self::overlay_is(view.active_overlay, OVERLAY_QUICK_RUN) {
            return self.handle_quick_run_key(keystroke, view, cx);
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_PARAM_PROMPT) {
            return self.handle_param_prompt_key(keystroke, cx);
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_EDITOR) {
            return self.handle_editor_key(keystroke, cx);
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
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_PARAM_PROMPT) {
            if let Some(p) = guard.param_prompt.as_mut()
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
        let guard = self.shared.read();
        if !guard.active {
            return None;
        }
        match overlay_id.as_str() {
            OVERLAY_QUICK_RUN => Some(modals::render_quick_run_modal(&guard, view, sink)),
            OVERLAY_PARAM_PROMPT => guard
                .param_prompt
                .as_ref()
                .map(|p| modals::render_param_prompt_modal(p, view, sink)),
            OVERLAY_EDITOR => guard
                .editor
                .as_ref()
                .map(|e| modals::render_editor_modal(e, view, sink)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{Locale, SessionId};
    use pawsh_plugin_api::{KeybindingPlatform, KeybindingsConfig, PluginHost, PluginsConfig};
    use std::path::PathBuf;

    #[test]
    fn plugin_lifecycle_registers_commands_provider_sync_and_purges_on_deactivate() {
        let (domain, ui) = create_plugin();
        assert_eq!(ui.id().as_str(), PLUGIN_ID);
        assert_eq!(ui.capabilities(), CAPABILITIES);
        assert_eq!(ui.subscribed_events(), HookFlags::ON_LOCALE_CHANGED);

        let mut host = PluginHost::new();
        let id = host.register(domain).expect("register snippets");

        // Verify EN + zh-CN i18n registered during init
        assert_eq!(host.i18n().t("snippets.drawer.title"), "Snippets");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("snippets.drawer.title"), "命令片段");
        host.i18n().set_locale(Locale::En);

        // Activate plugin
        host.activate_configured(&PluginsConfig::default(), &PathBuf::from("/tmp"));
        assert!(host.is_active(&id));

        // All 3 commands registered with non-conflicting shortcuts
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_DRAWER))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_QUICK_RUN))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_NEW_SNIPPET))
                .is_some()
        );

        let overrides = KeybindingsConfig::new();
        for platform in [KeybindingPlatform::MacOs, KeybindingPlatform::Other] {
            let conflicts = host
                .commands()
                .detect_keybinding_conflicts(&overrides, &[], platform);
            assert!(
                conflicts.is_empty(),
                "conflicts on {platform:?}: {conflicts:?}"
            );
        }

        // SnippetProvider registered in ServiceRegistry
        let provider = host
            .services()
            .get::<Arc<dyn SnippetProvider>>()
            .expect("SnippetProvider registered");
        let results = provider.search_snippets("docker");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, "builtin.docker.tail_logs");
        assert!(provider.get_snippet("builtin.git.compact_log").is_some());

        // SyncContributor registered under scope "snippets"
        let sync = host
            .sync_contributors()
            .get(SYNC_SCOPE_ID)
            .expect("snippets sync contributor registered");
        let payload = sync.export_sync_payload().expect("export sync payload");
        assert_ne!(payload.len(), 0);

        // Deactivation purges 100% of contributions
        host.deactivate_plugin(&id).expect("deactivate");
        assert!(!host.is_active(&id));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_DRAWER))
                .is_none()
        );
        assert!(host.services().get::<Arc<dyn SnippetProvider>>().is_none());
        assert!(host.sync_contributors().get(SYNC_SCOPE_ID).is_none());
        assert!(host.hook_mask().is_empty());
    }

    #[test]
    fn launch_parameterized_snippet_opens_prompt_and_confirm_broadcasts_and_saves_defaults() {
        let shared = Arc::new(SnippetsSharedState::new());
        shared.write().activate_with(None);
        let ui = SnippetsUiPlugin::with_shared(Arc::clone(&shared));

        let s1 = SessionId::new();
        let s2 = SessionId::new();

        // Launching parameterized snippet opens interactive prompt overlay
        let actions = ui.process_message(SnippetsMessage::LaunchSnippet(Box::new(
            LaunchSnippetRequest {
                snippet_id: "builtin.docker.tail_logs".to_string(),
                mode: ExecutionMode::BroadcastExecute,
                active_session: Some(s1),
                target: None,
                session_title: Some("web-1".to_string()),
                cwd: Some("/srv".to_string()),
                broadcast_targets: vec![s1, s2],
            },
        )));
        assert!(actions.iter().any(|a| matches!(
            a,
            HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_PARAM_PROMPT
        )));

        // Fill interactive variable values and enable "remember defaults"
        {
            let mut guard = shared.write();
            let prompt = guard.param_prompt.as_mut().expect("prompt open");
            assert_eq!(prompt.vars.len(), 2);
            prompt.inputs[0].clear();
            prompt.inputs[0].insert_str("250");
            prompt.inputs[1].clear();
            prompt.inputs[1].insert_str("api-gateway");
            prompt.save_defaults = true;
            assert_eq!(
                prompt.rendered_preview(),
                "docker logs -f --tail 250 api-gateway"
            );
        }

        // Confirm dispatches SendBroadcastInput to both sessions and persists defaults
        let confirm_actions = ui.process_message(SnippetsMessage::ConfirmParamPrompt);
        assert!(confirm_actions.iter().any(|a| matches!(
            a,
            HostAction::SendBroadcastInput { session_ids, bytes }
                if session_ids == &vec![s1, s2]
                    && bytes == b"docker logs -f --tail 250 api-gateway\r"
        )));
        let saved = shared
            .read()
            .config
            .snippets
            .iter()
            .find(|s| s.id == "builtin.docker.tail_logs")
            .unwrap()
            .clone();
        assert_eq!(
            saved.param_defaults.get("lines").map(String::as_str),
            Some("250")
        );
        assert_eq!(
            saved.param_defaults.get("container").map(String::as_str),
            Some("api-gateway")
        );
        assert_eq!(saved.use_count, 1);
    }

    #[test]
    fn launch_builtin_only_snippet_substitutes_context_without_prompt_modal() {
        let shared = Arc::new(SnippetsSharedState::new());
        shared.write().activate_with(None);
        let ui = SnippetsUiPlugin::with_shared(Arc::clone(&shared));

        let sid = SessionId::new();
        let actions = ui.process_message(SnippetsMessage::LaunchSnippet(Box::new(
            LaunchSnippetRequest {
                snippet_id: "builtin.sys.context_banner".to_string(),
                mode: ExecutionMode::Insert,
                active_session: Some(sid),
                target: None,
                session_title: Some("dev-shell".to_string()),
                cwd: Some("/workspace/pawsh".to_string()),
                broadcast_targets: vec![sid],
            },
        )));

        // No prompt modal; directly emits SendSessionInput without trailing newline
        assert!(shared.read().param_prompt.is_none());
        let sent = actions.iter().find_map(|a| match a {
            HostAction::SendSessionInput { session_id, bytes } => {
                Some((*session_id, bytes.clone()))
            }
            _ => None,
        });
        let (target_sid, bytes) = sent.expect("SendSessionInput emitted");
        assert_eq!(target_sid, sid);
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.ends_with('\r') && !text.ends_with('\n'));
        assert!(text.contains("(dev-shell)"));
        assert!(text.contains("/workspace/pawsh"));
    }

    #[test]
    fn ui_messages_drive_folder_crud_and_snippet_editor_validation_and_persistence() {
        let shared = Arc::new(SnippetsSharedState::new());
        shared.write().activate_with(None);
        let ui = SnippetsUiPlugin::with_shared(Arc::clone(&shared));

        // Create folder via UI messages
        ui.process_message(SnippetsMessage::StartNewFolder);
        shared.write().new_folder_edit.insert_str("Ops/Redis");
        let created = ui.process_message(SnippetsMessage::SubmitNewFolder);
        assert!(
            created
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert_eq!(shared.read().selected_folder.as_deref(), Some("Ops/Redis"));

        // Open new snippet modal -> inherits selected folder -> rejects empty title
        ui.process_message(SnippetsMessage::OpenNewSnippetModal);
        assert_eq!(
            shared.read().editor.as_ref().unwrap().folder.text(),
            "Ops/Redis"
        );
        ui.process_message(SnippetsMessage::SaveEditor);
        assert_eq!(
            shared
                .read()
                .editor
                .as_ref()
                .unwrap()
                .validation_error
                .as_deref(),
            Some("snippets.editor.err.title_required")
        );

        // Fill title & command -> saves snippet cleanly
        {
            let mut g = shared.write();
            let ed = g.editor.as_mut().unwrap();
            ed.title.insert_str("Redis Info");
            ed.command
                .insert_str("redis-cli -h {{host}} INFO {{section:memory}}");
            ed.tags.insert_str("redis, ops");
        }
        let saved_actions = ui.process_message(SnippetsMessage::SaveEditor);
        assert!(
            saved_actions
                .iter()
                .any(|a| matches!(a, HostAction::CloseOverlay))
        );
        assert!(shared.read().editor.is_none());
        let saved_id = shared
            .read()
            .config
            .snippets
            .iter()
            .find(|s| s.title == "Redis Info")
            .expect("new snippet persisted")
            .id
            .clone();

        // Rename parent folder cascades to snippet
        ui.process_message(SnippetsMessage::StartRenameFolder("Ops".to_string()));
        {
            let mut g = shared.write();
            let (_, edit) = g.renaming_folder.as_mut().unwrap();
            edit.clear();
            edit.insert_str("Infra");
        }
        ui.process_message(SnippetsMessage::SubmitRenameFolder);
        let renamed_folder = shared
            .read()
            .config
            .snippets
            .iter()
            .find(|s| s.id == saved_id)
            .unwrap()
            .folder
            .clone();
        assert_eq!(renamed_folder.as_deref(), Some("Infra/Redis"));

        // Toggle favorite & delete snippet
        ui.process_message(SnippetsMessage::ToggleFavorite(saved_id.clone()));
        assert!(
            shared
                .read()
                .config
                .snippets
                .iter()
                .find(|s| s.id == saved_id)
                .unwrap()
                .favorite
        );
        ui.process_message(SnippetsMessage::DeleteSnippet(saved_id.clone()));
        assert!(
            !shared
                .read()
                .config
                .snippets
                .iter()
                .any(|s| s.id == saved_id)
        );
    }
}
