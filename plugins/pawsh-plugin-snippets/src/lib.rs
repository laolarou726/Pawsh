//! Command Snippets Library plugin (`pawsh.snippets`) for Pawsh.
//!
//! Provides:
//! - Hierarchical folder-organized command snippets library with tags, favorites, shell/OS hints,
//!   and persisted custom parameter defaults
//! - Built-in context variable substitution (`{{host}}`, `{{user}}`, `{{cwd}}`, `{{session}}`,
//!   `{{date}}`, `{{time}}`), interactive variable prompt modal (`{{var}}`, `{{var:default}}`,
//!   `{{var|prompt|default}}`), and choice/enum variables (`{{env|choice:dev,staging,prod}}`)
//! - Pure-Rust YAML & JSON import/export with 4 MiB file cap, preview, and Skip/Overwrite/Rename
//!   conflict resolution via non-blocking native file pickers
//! - Fast multi-token fuzzy search across title, folder, tags, description, and command body
//! - Four execution modes: **Insert** (no newline), **Execute** (`\r`), **Broadcast Execute**,
//!   and **Run on SSH Host Group** with pre-flight safety confirmation, PROD/STAGING guard,
//!   bounded concurrent execution, P1.5 secret redaction, and searchable summary panel
//! - [`SnippetProvider`] registered in `ServiceRegistry` + [`SyncContributor`] (`scope: "snippets"`)
//!   for seamless integration with Command Palette and `pawsh-plugin-cloud-sync`

mod async_ops;
pub mod drawer;
pub mod group_ui;
pub mod host_group;
pub mod i18n;
pub mod io_format;
pub mod modals;
pub mod model;
pub mod search;
pub mod state;
pub mod template;
mod ui_plugin;
mod yaml_codec;

#[cfg(test)]
mod host_group_tests;

#[cfg(test)]
mod tests;

pub use host_group::{
    BackendHostOutcome, DEFAULT_GROUP_CONCURRENCY, DEFAULT_HOST_TIMEOUT_SECS, HostEnvTier,
    HostExecBackend, HostExecResult, HostExecStatus, HostGroupExecutionPlan, HostGroupGuardError,
    HostGroupInfo, HostGroupMember, HostGroupRunSnapshot, HostGroupRunTracker,
    HostGroupSafetyAssessment, HostResultFilter, MAX_GROUP_CONCURRENCY, MAX_HOST_OUTPUT_BYTES,
    SnippetHazardLevel, SshHostExecBackend, UNGROUPED_HOST_GROUP, assess_host_group_execution,
    discover_host_groups, filter_host_results, format_run_report_json, format_run_report_markdown,
    run_host_group_plan, validate_preflight_confirmation,
};
pub use io_format::{
    ConflictResolution, EXPORT_SCHEMA_VERSION, ExportScope, ImportConflict, ImportPreview,
    ImportSummary, MAX_IMPORT_BYTES, SnippetExportBundle, SnippetFileFormat, SnippetIoError,
    apply_import, export_bundle, export_to_json, export_to_yaml, parse_import_bytes,
    preview_import, read_bounded_file, write_export_file,
};
pub use model::{
    DEFAULT_DRAWER_WIDTH_PX, ExecutionMode, FolderTreeRow, MAX_DRAWER_WIDTH_PX,
    MIN_DRAWER_WIDTH_PX, OsHint, ShellHint, SnippetEntry, SnippetsConfig, folder_ancestors,
    folder_leaf_name, is_same_or_descendant_folder, normalize_folder_path, parent_folder_path,
    parse_tags_csv,
};
pub use search::{ScoredSnippet, SnippetFilter, fuzzy_score, fuzzy_token_score, search_snippets};
pub use state::{
    DrawerInputFocus, EditorField, HostGroupConfirmState, HostGroupSummaryUiState,
    ImportExportModalState, ImportExportTab, LaunchSnippetRequest, ParamPromptState,
    SYNC_SCHEMA_VERSION, SYNC_SCOPE_ID, SnippetEditorState, SnippetsMessage,
    SnippetsProviderService, SnippetsRuntime, SnippetsSharedState, SnippetsSyncBundle,
    SnippetsSyncContributor, build_execution_actions, collect_broadcast_session_ids,
};
pub use template::{
    BuiltinVar, ParsedTemplate, TemplateContext, TemplateToken, TemplateVarSpec,
    extract_interactive_vars, parse_template, render_template,
};
pub use ui_plugin::SnippetsUiPlugin;

use pawsh_core::PluginId;
use pawsh_plugin_api::{
    CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec, PawshPlugin,
    PluginActivateContext, PluginCapabilities, PluginCategory, PluginDeactivateContext,
    PluginInitContext, PluginManifest, PluginResult, SnippetProvider, SyncContributor,
};
use pawsh_ui::{IconName, UiPlugin};
use std::sync::Arc;

/// Canonical plugin identifier for Pawsh's Command Snippets Library plugin.
pub const PLUGIN_ID: &str = "pawsh.snippets";

/// Embedded SVG icon asset path registered during `SnippetsPlugin::init`.
pub const ICON_SNIPPETS_ASSET_PATH: &str = "icons/pawsh-snippets-code.svg";

const ICON_SNIPPETS_SVG: &[u8] = IconName::Code.svg_bytes();

pub const CMD_TOGGLE_DRAWER: &str = "pawsh.snippets.toggle_drawer";
pub const CMD_QUICK_RUN: &str = "pawsh.snippets.quick_run";
pub const CMD_NEW_SNIPPET: &str = "pawsh.snippets.new_snippet";
pub const CMD_IMPORT_EXPORT: &str = "pawsh.snippets.import_export";
pub const CMD_RUN_ON_GROUP: &str = "pawsh.snippets.run_on_group";

pub const OVERLAY_QUICK_RUN: &str = "pawsh.snippets.quick_run";
pub const OVERLAY_PARAM_PROMPT: &str = "pawsh.snippets.param_prompt";
pub const OVERLAY_EDITOR: &str = "pawsh.snippets.editor";
pub const OVERLAY_IMPORT_EXPORT: &str = "pawsh.snippets.import_export";
pub const OVERLAY_HOST_GROUP_CONFIRM: &str = "pawsh.snippets.host_group_confirm";
pub const OVERLAY_HOST_GROUP_SUMMARY: &str = "pawsh.snippets.host_group_summary";

pub(crate) const CAPABILITIES: PluginCapabilities = PluginCapabilities::WORKSPACE_VIEW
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
        Box::new(SnippetsUiPlugin::with_shared(shared)),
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
            description: "Hierarchical parameterized command snippets library with YAML/JSON import-export, choice variables, fuzzy search, cloud sync, and Host-Group execution.",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: CAPABILITIES,
            optional_dependencies: &["pawsh.ssh"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        ctx.register_svg_asset(ICON_SNIPPETS_ASSET_PATH, ICON_SNIPPETS_SVG);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.shared.sync_services(ctx.services());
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
                    "Fuzzy-search and insert, execute, broadcast, or run a snippet on a host group",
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
        ctx.register_command(
            CommandSpec::new(
                CMD_IMPORT_EXPORT,
                PLUGIN_ID,
                "Snippets: Import / Export (YAML & JSON)…",
            )
            .with_description("Import or export your snippets library in YAML or JSON format")
            .with_category("Terminal")
            .with_icon(IconName::FileCode.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_RUN_ON_GROUP, PLUGIN_ID, "Snippets: Run on Host Group…")
                .with_description(
                    "Pick a snippet to run across a saved SSH host group with safety confirmation",
                )
                .with_category("Terminal")
                .with_icon(IconName::Server.asset_path()),
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.clear_services();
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
