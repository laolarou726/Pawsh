//! Interactive Workflows & Runbooks plugin (`pawsh.runbooks`) for Pawsh.
//!
//! Provides:
//! - Native Markdown runbook parser & lossless round-trip exporter (`.md` with YAML frontmatter,
//!   ordered `## Step` sections, explanatory prose, and fenced shell code blocks)
//! - Pure-Rust Warp workflow YAML importer (single & multi-document `---` files, block scalars,
//!   `arguments` -> typed parameters)
//! - Parameterized command previews powered by `pawsh_core::template` (`{{var|prompt|default}}`,
//!   `{{env|choice:dev,staging,prod}}`, and built-in `{{host}}`/`{{user}}`/`{{cwd}}`/`{{date}}`)
//! - Right-docked collapsible Runbooks Drawer with per-step **Copy**, **Insert**, and
//!   command-guard-enforced **Run** (`HostAction::ExecuteGuardedCommand`)
//! - Atomic off-UI-thread `runbooks.json` persistence, Skip/Overwrite/Rename import conflict
//!   resolution, and decoupled [`RunbooksSyncProvider`] + [`SyncContributor`] (`scope: "runbooks"`)

pub mod drawer;
pub mod editor_modal;
pub mod i18n;
pub mod markdown;
pub mod model;
pub mod state;
pub mod store;
pub mod warp_yaml;

pub use markdown::{
    MarkdownRunbookError, export_runbook_markdown, parse_runbook_markdown,
    parse_runbook_markdown_bytes,
};
pub use model::{
    DEFAULT_DRAWER_WIDTH_PX, MAX_DRAWER_WIDTH_PX, MAX_RUNBOOK_FILE_BYTES, MAX_RUNBOOK_STEPS,
    MAX_RUNBOOKS_COUNT, MIN_DRAWER_WIDTH_PX, Runbook, RunbookImportConflictPolicy, RunbookParam,
    RunbookSourceFormat, RunbookStep, RunbooksConfig, StepRunStatus, default_starter_runbooks,
    parse_tags_csv,
};
pub use state::{
    BannerTone, DrawerBanner, DrawerInputFocus, EditorFocus, RunbookEditorState, RunbooksMessage,
    RunbooksRuntime, RunbooksSharedState, RunbooksSyncContributor, RunbooksSyncService,
    SYNC_SCOPE_ID, StepActionRequest, StepEditorDraft, build_step_copy_actions,
    build_step_insert_actions, build_step_run_actions,
};
pub use store::{
    ImportMergeSummary, RUNBOOKS_SCHEMA_VERSION, RUNBOOKS_STORE_FILENAME, RunbooksBundle,
    RunbooksStoreError, default_store_path, export_markdown_file, import_markdown_file,
    import_warp_yaml_file, load_library, merge_imported_runbooks, read_file_bounded,
    save_library_atomic,
};
pub use warp_yaml::{
    MAX_WARP_YAML_DOCUMENTS, WarpYamlError, parse_warp_yaml, parse_warp_yaml_bytes,
};

use gpui_kit::{AnyElement, App, Keystroke, Window};
use pawsh_core::{PluginId, TemplateContext, global_i18n};
use pawsh_plugin_api::{
    AsyncRuntimeService, CommandId, CommandSpec, HookFlags, HostAction, HostEvent, KeybindingSpec,
    OverlayId, PawshPlugin, PluginActivateContext, PluginCapabilities, PluginCategory,
    PluginDeactivateContext, PluginInitContext, PluginManifest, PluginResult, RunbooksSyncProvider,
    SyncContributor, TitlebarButtonDescriptor, TitlebarSlot,
};
use pawsh_ui::components::TextEditOutcome;
use pawsh_ui::motion::{MotionPolicy, PresenceController};
use pawsh_ui::{HostActionSink, IconName, SidebarRenderOutput, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// Canonical plugin identifier for Pawsh's Workflows & Runbooks plugin.
pub const PLUGIN_ID: &str = "pawsh.runbooks";

/// Embedded SVG icon asset path registered during `RunbooksPlugin::init`.
pub const ICON_RUNBOOKS_ASSET_PATH: &str = "icons/pawsh-runbooks-doc.svg";

const ICON_RUNBOOKS_SVG: &[u8] = IconName::FileText.svg_bytes();

pub const CMD_TOGGLE_DRAWER: &str = "pawsh.runbooks.toggle_drawer";
pub const CMD_NEW_RUNBOOK: &str = "pawsh.runbooks.new_runbook";
pub const CMD_IMPORT_MARKDOWN: &str = "pawsh.runbooks.import_markdown";
pub const CMD_IMPORT_WARP_YAML: &str = "pawsh.runbooks.import_warp_yaml";
pub const CMD_EXPORT_MARKDOWN: &str = "pawsh.runbooks.export_markdown";

pub const OVERLAY_EDITOR: &str = "pawsh.runbooks.editor";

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
/// `pawsh.runbooks` sharing synchronized library, parameter, and modal editor state.
#[must_use]
pub fn create_plugin(config_root: &Path) -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(RunbooksSharedState::new(config_root));
    (
        Box::new(RunbooksPlugin {
            shared: Arc::clone(&shared),
        }),
        Box::new(RunbooksUiPlugin {
            drawer_presence: PresenceController::new(false, &MotionPolicy::instant()),
            shared,
        }),
    )
}

/// Zero-UI lifecycle plugin registering i18n bundles, SVG icon, commands, keybindings,
/// [`RunbooksSyncProvider`] service, and `"runbooks"` [`SyncContributor`].
pub struct RunbooksPlugin {
    shared: Arc<RunbooksSharedState>,
}

impl RunbooksPlugin {
    #[must_use]
    pub fn with_shared(shared: Arc<RunbooksSharedState>) -> Self {
        Self { shared }
    }

    #[must_use]
    pub fn shared(&self) -> &Arc<RunbooksSharedState> {
        &self.shared
    }
}

impl PawshPlugin for RunbooksPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Workflows & Runbooks",
            version: env!("CARGO_PKG_VERSION"),
            description: "Interactive Markdown runbooks with parameterized guarded step execution and Warp workflow YAML import.",
            author: "Pawsh",
            category: PluginCategory::Utility,
            capabilities: CAPABILITIES,
            optional_dependencies: &[],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(i18n::BUNDLES);
        ctx.register_svg_asset(ICON_RUNBOOKS_ASSET_PATH, ICON_RUNBOOKS_SVG);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.shared
            .write()
            .activate_with(ctx.raw_config(), ctx.config_root());
        ctx.subscribe_hooks(SUBSCRIBED_HOOKS)?;

        // Offload runbooks.json load off the UI thread whenever the shared Tokio runtime is active.
        if let Some(rt) = ctx.services().get::<AsyncRuntimeService>() {
            let shared_bg = Arc::clone(&self.shared);
            rt.handle().spawn_blocking(move || {
                if let Err(err) = shared_bg.ensure_loaded_from_disk_blocking() {
                    tracing::warn!(%err, "failed to load persisted runbooks.json");
                }
            });
        }

        let sync_provider: Arc<dyn RunbooksSyncProvider> =
            Arc::new(RunbooksSyncService::new(Arc::clone(&self.shared)));
        ctx.register_service::<Arc<dyn RunbooksSyncProvider>>(Arc::new(sync_provider))?;

        let sync_contributor: Arc<dyn SyncContributor> =
            Arc::new(RunbooksSyncContributor::new(Arc::clone(&self.shared)));
        ctx.register_sync_contributor(sync_contributor)?;

        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_DRAWER, PLUGIN_ID, "Open Runbooks Drawer")
                .with_description("Show or hide the interactive Markdown Runbooks drawer")
                .with_category("Terminal")
                .with_icon(IconName::FileText.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-j", "ctrl-alt-j"))
                .with_shortcut_hints("⌘⌥J", "Ctrl+Alt+J"),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_NEW_RUNBOOK, PLUGIN_ID, "Runbooks: New Runbook…")
                .with_description("Create a new parameterized multi-step runbook")
                .with_category("Terminal")
                .with_icon(IconName::FileText.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_IMPORT_MARKDOWN, PLUGIN_ID, "Import Runbook…")
                .with_description("Import a native Markdown (.md) runbook file")
                .with_category("Terminal")
                .with_icon(IconName::FileInput.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_IMPORT_WARP_YAML, PLUGIN_ID, "Import Warp Workflow…")
                .with_description("Import a Warp workflow (.yaml / .yml) into Runbooks")
                .with_category("Terminal")
                .with_icon(IconName::Download.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_EXPORT_MARKDOWN, PLUGIN_ID, "Export Runbook…")
                .with_description("Export the selected runbook as a Markdown (.md) file")
                .with_category("Terminal")
                .with_icon(IconName::FileOutput.asset_path()),
        )?;
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.write().deactivate();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        let mut guard = self.shared.write();
        guard.config = RunbooksConfig::from_toml(Some(config));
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

/// GPUI 0.3 UI companion plugin for `pawsh.runbooks`.
pub struct RunbooksUiPlugin {
    shared: Arc<RunbooksSharedState>,
    drawer_presence: PresenceController,
}

impl RunbooksUiPlugin {
    #[must_use]
    pub fn with_shared(shared: Arc<RunbooksSharedState>) -> Self {
        let open = shared.is_drawer_open();
        Self {
            shared,
            drawer_presence: PresenceController::new(open, &MotionPolicy::instant()),
        }
    }

    #[must_use]
    pub fn shared(&self) -> &Arc<RunbooksSharedState> {
        &self.shared
    }

    fn overlay_is(active_overlay: Option<&OverlayId>, expected: &str) -> bool {
        active_overlay.is_some_and(|id| id.as_str() == expected)
    }

    fn spawn_persist_library(&self, window: &mut Window, cx: &mut App) {
        let shared = Arc::clone(&self.shared);
        let shared_bg = Arc::clone(&shared);
        let win_handle = window.window_handle();
        cx.spawn(async move |cx| {
            let res = cx
                .background_executor()
                .spawn(async move { shared_bg.persist_latest_blocking() })
                .await;
            if let Err(detail) = res {
                let _ = win_handle.update(cx, |_, _, cx| {
                    let mut g = shared.write();
                    if g.active {
                        g.banner = Some(DrawerBanner {
                            tone: BannerTone::Danger,
                            message: global_i18n().fmt(i18n::RunbooksKey::err_save_failed(&detail)),
                        });
                    }
                    cx.refresh_windows();
                });
            }
        })
        .detach();
    }

    /// Pure state transition handler callable from GPUI `handle_message` and headless unit tests.
    /// Returns `(actions, needs_disk_persist)`.
    pub fn process_message_with_persist(&self, msg: RunbooksMessage) -> (Vec<HostAction>, bool) {
        let mut guard = self.shared.write();
        if !guard.active {
            return (Vec::new(), false);
        }

        match msg {
            RunbooksMessage::ToggleDrawer => {
                guard.drawer_open = !guard.drawer_open;
                guard.config.drawer_open = guard.drawer_open;
                if guard.drawer_open {
                    if let Some(sel) = guard.selected_runbook_id.clone() {
                        guard.ensure_param_edits(&sel);
                    }
                    guard.drawer_focus = Some(DrawerInputFocus::Search);
                } else {
                    guard.drawer_focus = None;
                }
                (
                    vec![guard.save_config_action(), HostAction::NotifyPluginUi],
                    false,
                )
            }
            RunbooksMessage::CloseDrawer => {
                guard.drawer_open = false;
                guard.config.drawer_open = false;
                guard.drawer_focus = None;
                (
                    vec![guard.save_config_action(), HostAction::NotifyPluginUi],
                    false,
                )
            }
            RunbooksMessage::FocusDrawerInput(focus) => {
                if let Some(DrawerInputFocus::Param(_)) = &focus
                    && let Some(sel) = guard.selected_runbook_id.clone()
                {
                    guard.ensure_param_edits(&sel);
                }
                guard.drawer_focus = focus;
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::SetSearchSelection { anchor, cursor } => {
                guard.drawer_focus = Some(DrawerInputFocus::Search);
                guard.search_edit.set_selection(anchor, cursor);
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::ClearSearch => {
                guard.search_edit.clear();
                guard.drawer_focus = Some(DrawerInputFocus::Search);
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::SelectTag(tag) => {
                guard.active_tag = tag;
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::SelectRunbook(id) => {
                if guard.runbooks.iter().any(|r| r.id == id) {
                    guard.selected_runbook_id = Some(id.clone());
                    guard.config.selected_runbook_id = Some(id.clone());
                    guard.ensure_param_edits(&id);
                    return (
                        vec![guard.save_config_action(), HostAction::NotifyPluginUi],
                        false,
                    );
                }
                (Vec::new(), false)
            }
            RunbooksMessage::SetConflictPolicy(policy) => {
                guard.config.conflict_policy = policy;
                (
                    vec![guard.save_config_action(), HostAction::NotifyPluginUi],
                    false,
                )
            }
            RunbooksMessage::SetParamChoice {
                runbook_id,
                param_name,
                value,
            } => {
                guard.ensure_param_edits(&runbook_id);
                guard
                    .param_edits
                    .entry(runbook_id)
                    .or_default()
                    .insert(param_name, pawsh_ui::components::TextEditState::new(value));
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::SetParamSelection {
                runbook_id,
                param_name,
                anchor,
                cursor,
            } => {
                guard.ensure_param_edits(&runbook_id);
                guard.drawer_focus = Some(DrawerInputFocus::Param(param_name.clone()));
                if let Some(edit) = guard
                    .param_edits
                    .get_mut(&runbook_id)
                    .and_then(|m| m.get_mut(&param_name))
                {
                    edit.set_selection(anchor, cursor);
                }
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::ResetParams(runbook_id) => {
                guard.param_edits.remove(&runbook_id);
                guard.ensure_param_edits(&runbook_id);
                guard.banner = Some(DrawerBanner {
                    tone: BannerTone::Info,
                    message: global_i18n()
                        .msg(i18n::RunbooksKey::StatusParamsReset)
                        .to_string(),
                });
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::CopyStep(req) => {
                let Some((rendered, rb_id, st_id)) = resolve_step_for_action(&guard, &req) else {
                    return (Vec::new(), false);
                };
                guard
                    .step_statuses
                    .insert((rb_id, st_id), StepRunStatus::Copied);
                guard.banner = Some(DrawerBanner {
                    tone: BannerTone::Info,
                    message: global_i18n()
                        .msg(i18n::RunbooksKey::StatusStepCopied)
                        .to_string(),
                });
                let mut actions = build_step_copy_actions(rendered);
                actions.push(HostAction::NotifyPluginUi);
                (actions, false)
            }
            RunbooksMessage::InsertStep(req) => {
                let Some(sid) = req.active_session else {
                    guard.banner = Some(DrawerBanner {
                        tone: BannerTone::Danger,
                        message: global_i18n()
                            .msg(i18n::RunbooksKey::ErrNoActiveSession)
                            .to_string(),
                    });
                    return (vec![HostAction::NotifyPluginUi], false);
                };
                let Some((rendered, rb_id, st_id)) = resolve_step_for_action(&guard, &req) else {
                    return (Vec::new(), false);
                };
                guard
                    .step_statuses
                    .insert((rb_id, st_id), StepRunStatus::Inserted);
                guard.banner = Some(DrawerBanner {
                    tone: BannerTone::Info,
                    message: global_i18n()
                        .msg(i18n::RunbooksKey::StatusStepInserted)
                        .to_string(),
                });
                let mut actions = build_step_insert_actions(sid, &rendered);
                actions.push(HostAction::NotifyPluginUi);
                (actions, false)
            }
            RunbooksMessage::RunStepGuarded(req) => {
                let Some(sid) = req.active_session else {
                    guard.banner = Some(DrawerBanner {
                        tone: BannerTone::Danger,
                        message: global_i18n()
                            .msg(i18n::RunbooksKey::ErrNoActiveSession)
                            .to_string(),
                    });
                    return (vec![HostAction::NotifyPluginUi], false);
                };
                let Some((rendered, rb_id, st_id)) = resolve_step_for_action(&guard, &req) else {
                    return (Vec::new(), false);
                };
                guard
                    .step_statuses
                    .insert((rb_id, st_id), StepRunStatus::Executed);
                guard.banner = Some(DrawerBanner {
                    tone: BannerTone::Success,
                    message: global_i18n()
                        .msg(i18n::RunbooksKey::StatusStepDispatched)
                        .to_string(),
                });
                let mut actions = build_step_run_actions(sid, &rendered);
                actions.push(HostAction::NotifyPluginUi);
                (actions, false)
            }
            RunbooksMessage::OpenNewEditor => {
                guard.editor = Some(RunbookEditorState::new_empty());
                guard.drawer_focus = None;
                (
                    vec![
                        HostAction::OpenOverlay(OverlayId::new(OVERLAY_EDITOR)),
                        HostAction::NotifyPluginUi,
                    ],
                    false,
                )
            }
            RunbooksMessage::OpenEditEditor(id) => {
                let Some(rb) = guard.runbooks.iter().find(|r| r.id == id).cloned() else {
                    return (Vec::new(), false);
                };
                guard.editor = Some(RunbookEditorState::from_runbook(&rb));
                guard.drawer_focus = None;
                (
                    vec![
                        HostAction::OpenOverlay(OverlayId::new(OVERLAY_EDITOR)),
                        HostAction::NotifyPluginUi,
                    ],
                    false,
                )
            }
            RunbooksMessage::DeleteRunbook(id) => {
                let Some(pos) = guard.runbooks.iter().position(|r| r.id == id) else {
                    return (Vec::new(), false);
                };
                let removed = guard.runbooks.remove(pos);
                guard.library_mutated_since_activate = true;
                guard.param_edits.remove(&removed.id);
                guard
                    .step_statuses
                    .retain(|(rb_id, _), _| rb_id != &removed.id);
                guard.ensure_valid_selection();
                let next_selected = guard.selected_runbook_id.clone();
                guard.config.selected_runbook_id = next_selected;
                guard.banner = Some(DrawerBanner {
                    tone: BannerTone::Info,
                    message: global_i18n().fmt(i18n::RunbooksKey::status_deleted(&removed.name)),
                });
                (
                    vec![guard.save_config_action(), HostAction::NotifyPluginUi],
                    true,
                )
            }
            RunbooksMessage::DismissBanner => {
                guard.banner = None;
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::ApplyImportedRunbooks { runbooks } => {
                let policy = guard.config.conflict_policy;
                match merge_imported_runbooks(&mut guard.runbooks, runbooks, policy) {
                    Ok(summary) => {
                        if summary.applied_count() > 0 {
                            guard.library_mutated_since_activate = true;
                        }
                        if summary.applied_count() > 0
                            && let Some(last) = guard.runbooks.last()
                        {
                            let sel = last.id.clone();
                            guard.selected_runbook_id = Some(sel.clone());
                            guard.config.selected_runbook_id = Some(sel.clone());
                            guard.ensure_param_edits(&sel);
                        }
                        guard.drawer_open = true;
                        guard.config.drawer_open = true;
                        guard.banner = Some(DrawerBanner {
                            tone: BannerTone::Success,
                            message: global_i18n().fmt(i18n::RunbooksKey::status_imported(
                                summary.applied_count(),
                                summary.skipped,
                            )),
                        });
                        (
                            vec![guard.save_config_action(), HostAction::NotifyPluginUi],
                            summary.applied_count() > 0,
                        )
                    }
                    Err(err) => {
                        guard.banner = Some(DrawerBanner {
                            tone: BannerTone::Danger,
                            message: global_i18n()
                                .fmt(i18n::RunbooksKey::err_import_failed(&err.to_string())),
                        });
                        (vec![HostAction::NotifyPluginUi], false)
                    }
                }
            }
            RunbooksMessage::ReportImportError(detail) => {
                guard.drawer_open = true;
                guard.banner = Some(DrawerBanner {
                    tone: BannerTone::Danger,
                    message: global_i18n().fmt(i18n::RunbooksKey::err_import_failed(&detail)),
                });
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::ReportExportSuccess(path) => {
                guard.banner = Some(DrawerBanner {
                    tone: BannerTone::Success,
                    message: global_i18n().fmt(i18n::RunbooksKey::status_exported(&path)),
                });
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::ReportExportError(detail) => {
                guard.banner = Some(DrawerBanner {
                    tone: BannerTone::Danger,
                    message: global_i18n().fmt(i18n::RunbooksKey::err_export_failed(&detail)),
                });
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::ReportSaveError(detail) => {
                guard.banner = Some(DrawerBanner {
                    tone: BannerTone::Danger,
                    message: global_i18n().fmt(i18n::RunbooksKey::err_save_failed(&detail)),
                });
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::FocusEditor(focus) => {
                if let Some(ed) = guard.editor.as_mut() {
                    ed.focus = focus;
                }
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::SetEditorSelection {
                focus,
                anchor,
                cursor,
            } => {
                if let Some(ed) = guard.editor.as_mut() {
                    ed.focus = focus;
                    if let Some(edit) = ed.active_edit_mut() {
                        edit.set_selection(anchor, cursor);
                    }
                }
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::EditorAddStep => {
                if let Some(ed) = guard.editor.as_mut() {
                    ed.add_step();
                }
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::EditorRemoveStep(idx) => {
                if let Some(ed) = guard.editor.as_mut() {
                    ed.remove_step(idx);
                }
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::EditorMoveStep { index, up } => {
                if let Some(ed) = guard.editor.as_mut() {
                    ed.move_step(index, up);
                }
                (vec![HostAction::NotifyPluginUi], false)
            }
            RunbooksMessage::SaveEditor => {
                let built = guard.editor.as_ref().map(RunbookEditorState::build_runbook);
                match built {
                    Some(Ok(rb)) => {
                        let saved_id = rb.id.clone();
                        let saved_name = rb.name.clone();
                        if let Some(existing) = guard.runbooks.iter_mut().find(|r| r.id == saved_id)
                        {
                            *existing = rb;
                        } else if guard.runbooks.len() < MAX_RUNBOOKS_COUNT {
                            guard.runbooks.push(rb);
                        } else {
                            if let Some(ed) = guard.editor.as_mut() {
                                ed.validation_error = Some(i18n::RunbooksKey::ErrLibraryFull);
                            }
                            return (vec![HostAction::NotifyPluginUi], false);
                        }
                        guard.library_mutated_since_activate = true;
                        guard.editor = None;
                        guard.selected_runbook_id = Some(saved_id.clone());
                        guard.config.selected_runbook_id = Some(saved_id.clone());
                        guard.drawer_open = true;
                        guard.config.drawer_open = true;
                        guard.ensure_param_edits(&saved_id);
                        guard.banner = Some(DrawerBanner {
                            tone: BannerTone::Success,
                            message: global_i18n()
                                .fmt(i18n::RunbooksKey::status_saved(&saved_name)),
                        });
                        (
                            vec![
                                HostAction::CloseOverlay,
                                guard.save_config_action(),
                                HostAction::NotifyPluginUi,
                            ],
                            true,
                        )
                    }
                    Some(Err(err_key)) => {
                        if let Some(ed) = guard.editor.as_mut() {
                            ed.validation_error = Some(err_key);
                        }
                        (vec![HostAction::NotifyPluginUi], false)
                    }
                    None => (vec![HostAction::CloseOverlay], false),
                }
            }
            RunbooksMessage::CancelEditor => {
                guard.editor = None;
                (
                    vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi],
                    false,
                )
            }
        }
    }

    /// Convenience wrapper for unit tests that only inspect emitted [`HostAction`]s.
    pub fn process_message(&self, msg: RunbooksMessage) -> Vec<HostAction> {
        self.process_message_with_persist(msg).0
    }

    fn handle_editor_key(
        &self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        if key == "escape" {
            self.shared.write().editor = None;
            return Some(vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi]);
        }

        let mut guard = self.shared.write();
        let ed = guard.editor.as_mut()?;

        if let Some(edit) = ed.active_edit_mut() {
            match edit.handle_keystroke(keystroke, cx, false) {
                TextEditOutcome::TextChanged => {
                    ed.validation_error = None;
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                TextEditOutcome::SelectionChanged => {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                TextEditOutcome::Ignored => {}
            }
        }

        if key == "tab" {
            ed.focus_cycle(mods.shift);
            return Some(vec![HostAction::NotifyPluginUi]);
        }
        if key == "enter" && (mods.platform || mods.control) {
            drop(guard);
            let (actions, persist) = self.process_message_with_persist(RunbooksMessage::SaveEditor);
            if persist {
                self.spawn_persist_library(window, cx);
            }
            return Some(actions);
        }
        if mods.platform || mods.control {
            return None;
        }
        Some(Vec::new())
    }
}

fn resolve_step_for_action(
    guard: &RunbooksRuntime,
    req: &StepActionRequest,
) -> Option<(String, String, String)> {
    let rb = guard.runbooks.iter().find(|r| r.id == req.runbook_id)?;
    let step = rb.steps.iter().find(|s| s.id == req.step_id)?;
    let ctx = TemplateContext::resolve_now(
        req.target.as_ref(),
        req.session_title.as_deref(),
        req.cwd.as_deref(),
    );
    let rendered = guard.render_step_command(rb, step, &ctx);
    Some((rendered, rb.id.clone(), step.id.clone()))
}

impl UiPlugin for RunbooksUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        47
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        config_root: &Path,
        _window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        {
            let mut guard = self.shared.write();
            if !guard.active {
                guard.activate_with(config, config_root);
            }
            self.drawer_presence.set_immediate(guard.drawer_open);
        }
        // Always ensure disk load has completed (waiting on any in-flight `RunbooksPlugin::activate`
        // load without double-reading disk) and then refresh GPUI windows so an initially-open
        // drawer immediately renders persisted runbooks instead of stale starter entries.
        let shared_bg = Arc::clone(&self.shared);
        cx.spawn(async move |cx| {
            let load_res = cx
                .background_executor()
                .spawn(async move { shared_bg.ensure_loaded_from_disk_blocking() })
                .await;
            if let Err(err) = load_res {
                tracing::warn!(error = %err, "failed loading runbooks store on activate");
            }
            cx.update(App::refresh_windows);
        })
        .detach();
        Vec::new()
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.drawer_presence.set_immediate(false);
        let had_editor = {
            let mut guard = self.shared.write();
            let open = guard.editor.is_some();
            guard.deactivate();
            open || guard.take_pending_close_overlay()
        };
        let mut actions = Vec::with_capacity(2);
        if had_editor {
            actions.push(HostAction::CloseOverlay);
        }
        actions.push(HostAction::NotifyPluginUi);
        actions
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        if !self.shared.is_active() {
            return Vec::new();
        }
        let Ok(msg) = msg.downcast::<RunbooksMessage>() else {
            return Vec::new();
        };
        let (actions, persist) = self.process_message_with_persist(*msg);
        if persist {
            self.spawn_persist_library(window, cx);
        }
        actions
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_LOCALE_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if !self.shared.is_active() {
            return false;
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_EDITOR) {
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
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        if !self.shared.is_active() {
            return Vec::new();
        }
        match command_id.as_str() {
            CMD_TOGGLE_DRAWER => self.process_message(RunbooksMessage::ToggleDrawer),
            CMD_NEW_RUNBOOK => self.process_message(RunbooksMessage::OpenNewEditor),
            CMD_IMPORT_MARKDOWN => {
                let prompt = view.msg(i18n::RunbooksKey::PickerImportMdTitle);
                let shared_for_cb = Arc::clone(&self.shared);
                let sink: HostActionSink = Rc::new(move |action, window, cx| {
                    if !shared_for_cb.is_active() {
                        return;
                    }
                    if let HostAction::PluginMessage { payload, .. } = action
                        && let Ok(msg) = payload.downcast::<RunbooksMessage>()
                    {
                        let ui = RunbooksUiPlugin::with_shared(Arc::clone(&shared_for_cb));
                        let (_, persist) = ui.process_message_with_persist(*msg);
                        if persist {
                            ui.spawn_persist_library(window, cx);
                        }
                        cx.refresh_windows();
                    }
                });
                drawer::launch_native_import_picker(false, prompt, window, cx, sink);
                Vec::new()
            }
            CMD_IMPORT_WARP_YAML => {
                let prompt = view.msg(i18n::RunbooksKey::PickerImportWarpTitle);
                let shared_for_cb = Arc::clone(&self.shared);
                let sink: HostActionSink = Rc::new(move |action, window, cx| {
                    if !shared_for_cb.is_active() {
                        return;
                    }
                    if let HostAction::PluginMessage { payload, .. } = action
                        && let Ok(msg) = payload.downcast::<RunbooksMessage>()
                    {
                        let ui = RunbooksUiPlugin::with_shared(Arc::clone(&shared_for_cb));
                        let (_, persist) = ui.process_message_with_persist(*msg);
                        if persist {
                            ui.spawn_persist_library(window, cx);
                        }
                        cx.refresh_windows();
                    }
                });
                drawer::launch_native_import_picker(true, prompt, window, cx, sink);
                Vec::new()
            }
            CMD_EXPORT_MARKDOWN => {
                let selected = self.shared.read().selected_runbook().cloned();
                let Some(rb) = selected else {
                    let mut g = self.shared.write();
                    g.drawer_open = true;
                    g.banner = Some(DrawerBanner {
                        tone: BannerTone::Danger,
                        message: global_i18n()
                            .msg(i18n::RunbooksKey::ErrNoRunbookSelected)
                            .to_string(),
                    });
                    return vec![HostAction::NotifyPluginUi];
                };
                let shared_for_cb = Arc::clone(&self.shared);
                let sink: HostActionSink = Rc::new(move |action, _window, cx| {
                    if !shared_for_cb.is_active() {
                        return;
                    }
                    if let HostAction::PluginMessage { payload, .. } = action
                        && let Ok(msg) = payload.downcast::<RunbooksMessage>()
                    {
                        let ui = RunbooksUiPlugin::with_shared(Arc::clone(&shared_for_cb));
                        let _actions = ui.process_message(*msg);
                        cx.refresh_windows();
                    }
                });
                drawer::launch_native_export_picker(rb, window, cx, sink);
                Vec::new()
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
        if !self.shared.is_active() {
            return None;
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_EDITOR) {
            return self.handle_editor_key(keystroke, window, cx);
        }
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }

        let focus = {
            let guard = self.shared.read();
            if !guard.drawer_open {
                return None;
            }
            guard.drawer_focus.clone()?
        };

        if keystroke.key.as_str() == "escape" {
            self.shared.write().drawer_focus = None;
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        let mut guard = self.shared.write();
        match focus {
            DrawerInputFocus::Search => {
                match guard.search_edit.handle_keystroke(keystroke, cx, false) {
                    TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                        Some(vec![HostAction::NotifyPluginUi])
                    }
                    TextEditOutcome::Ignored => None,
                }
            }
            DrawerInputFocus::Param(param_name) => {
                let sel_id = guard.selected_runbook_id.clone()?;
                guard.ensure_param_edits(&sel_id);
                let edit = guard
                    .param_edits
                    .get_mut(&sel_id)
                    .and_then(|m| m.get_mut(&param_name))?;
                match edit.handle_keystroke(keystroke, cx, false) {
                    TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                        Some(vec![HostAction::NotifyPluginUi])
                    }
                    TextEditOutcome::Ignored => None,
                }
            }
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        let guard = self.shared.read();
        if !guard.active {
            return None;
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_EDITOR) {
            return guard
                .editor
                .as_ref()
                .and_then(RunbookEditorState::active_edit)
                .map(|e| e.copy_text(false).unwrap_or_default());
        }
        if view.settings_open || view.active_overlay.is_some() || view.active_popover.is_some() {
            return None;
        }
        if !guard.drawer_open {
            return None;
        }
        match guard.drawer_focus.as_ref()? {
            DrawerInputFocus::Search => {
                Some(guard.search_edit.copy_text(false).unwrap_or_default())
            }
            DrawerInputFocus::Param(param_name) => {
                let sel_id = guard.selected_runbook_id.as_deref()?;
                guard
                    .param_edits
                    .get(sel_id)
                    .and_then(|m| m.get(param_name))
                    .map(|e| e.copy_text(false).unwrap_or_default())
            }
        }
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        let mut guard = self.shared.write();
        if !guard.active {
            return None;
        }
        if Self::overlay_is(view.active_overlay, OVERLAY_EDITOR) {
            if let Some(ed) = guard.editor.as_mut()
                && let Some(edit) = ed.active_edit_mut()
            {
                edit.insert_single_line(text);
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
        match guard.drawer_focus.clone()? {
            DrawerInputFocus::Search => {
                guard.search_edit.insert_single_line(text);
            }
            DrawerInputFocus::Param(param_name) => {
                let sel_id = guard.selected_runbook_id.clone()?;
                guard.ensure_param_edits(&sel_id);
                if let Some(edit) = guard
                    .param_edits
                    .get_mut(&sel_id)
                    .and_then(|m| m.get_mut(&param_name))
                {
                    edit.insert_single_line(text);
                }
            }
        }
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
            id: "pawsh.runbooks.toggle".to_string(),
            owner: self.id(),
            slot: TitlebarSlot::Right,
            label: i18n::RunbooksKey::DrawerTitle.key().to_string(),
            icon_path: Some(IconName::FileText.asset_path().to_string()),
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
        let element = drawer::render_runbooks_drawer(&guard, progress, view, sink);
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
            OVERLAY_EDITOR => guard
                .editor
                .as_ref()
                .map(|ed| editor_modal::render_editor_modal(ed, view, sink)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
