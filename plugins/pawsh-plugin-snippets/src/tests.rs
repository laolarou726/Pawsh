//! Integration and unit tests for `pawsh.snippets` lifecycle, parameterized prompts,
//! choice variables, YAML/JSON import-export, and SSH Host-Group execution gating.

use super::*;
use parking_lot::RwLock;
use pawsh_core::{Locale, SessionId};
use pawsh_plugin_api::{
    CommandId, KeybindingPlatform, KeybindingsConfig, PluginHost, PluginsConfig,
};
use pawsh_ssh::{EnvironmentPreset, SshEnvironmentTag, SshProfile};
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

    // All 5 commands registered with non-conflicting shortcuts
    for cmd_id in [
        CMD_TOGGLE_DRAWER,
        CMD_QUICK_RUN,
        CMD_NEW_SNIPPET,
        CMD_IMPORT_EXPORT,
        CMD_RUN_ON_GROUP,
    ] {
        assert!(
            host.commands().get(&CommandId::from(cmd_id)).is_some(),
            "missing command {cmd_id}"
        );
    }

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
fn choice_variable_selection_and_host_group_preflight_flow_work_end_to_end() {
    let shared = Arc::new(SnippetsSharedState::new());
    shared.write().activate_with(None);
    shared.write().config.upsert_snippet(SnippetEntry {
        id: "deploy.choice".to_string(),
        title: "Deploy Service".to_string(),
        command: "deploy --env {{env|choice:dev,staging,prod}} --service {{svc:api}}".to_string(),
        ..SnippetEntry::default()
    });

    // Inject decoupled SSH profiles via ServiceRegistry
    let services = pawsh_plugin_api::ServiceRegistry::new();
    let mut prod_host = SshProfile::new("prod-api-01", "10.0.1.10", "deploy");
    prod_host.group = Some("Prod Cluster".to_string());
    prod_host.environment = Some(SshEnvironmentTag::from_preset(
        EnvironmentPreset::Production,
    ));
    services.register(
        PluginId::from("pawsh.ssh"),
        Arc::new(RwLock::new(vec![prod_host])),
    );
    shared.sync_services(&services);

    let ui = SnippetsUiPlugin::with_shared(Arc::clone(&shared));

    // Launching in HostGroup mode opens ParamPrompt first because of choice + text vars
    let a1 = ui.process_message(SnippetsMessage::LaunchSnippet(Box::new(
        LaunchSnippetRequest {
            snippet_id: "deploy.choice".to_string(),
            mode: ExecutionMode::HostGroup,
            active_session: None,
            target: None,
            session_title: None,
            cwd: None,
            broadcast_targets: Vec::new(),
        },
    )));
    assert!(a1.iter().any(|a| matches!(
        a,
        HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_PARAM_PROMPT
    )));

    // Select choice index 2 ("prod") via message
    ui.process_message(SnippetsMessage::SelectParamChoice {
        index: 0,
        choice_index: 2,
    });
    assert_eq!(
        shared
            .read()
            .param_prompt
            .as_ref()
            .unwrap()
            .rendered_preview(),
        "deploy --env prod --service api"
    );

    // Confirming ParamPrompt in HostGroup mode emits OpenHostGroupConfirm (NEVER executes directly!)
    let a2 = ui.process_message(SnippetsMessage::ConfirmParamPrompt);
    assert!(!a2.iter().any(|a| matches!(
        a,
        HostAction::SendSessionInput { .. } | HostAction::SendBroadcastInput { .. }
    )));

    // Open HostGroupConfirm modal and verify PROD safety guard is enforced
    let a3 = ui.process_message(SnippetsMessage::OpenHostGroupConfirm {
        snippet_id: "deploy.choice".to_string(),
        snippet_title: "Deploy Service".to_string(),
        rendered_command: "deploy --env prod --service api".to_string(),
    });
    assert!(a3.iter().any(|a| matches!(
        a,
        HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_HOST_GROUP_CONFIRM
    )));
    let confirm = shared.read().group_confirm.clone().expect("confirm open");
    assert_eq!(confirm.groups.len(), 1);
    assert_eq!(confirm.groups[0].group_name, "Prod Cluster");
    assert_eq!(confirm.assessment.prod_host_count, 1);
    assert_eq!(
        confirm.assessment.required_typed_phrase.as_deref(),
        Some("PROD")
    );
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
        HostAction::SendSessionInput { session_id, bytes } => Some((*session_id, bytes.clone())),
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
fn ui_messages_drive_folder_crud_import_preview_and_snippet_editor() {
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
            .insert_str("redis-cli -h {{host}} INFO {{section|choice:memory,stats,cpu}}");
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

    // Import preview -> Rename conflict -> confirms and persists
    let incoming = SnippetExportBundle::from_entries(
        vec!["Imported".to_string()],
        vec![SnippetEntry {
            id: saved_id.clone(),
            title: "Redis Info".to_string(),
            command: "redis-cli PING".to_string(),
            folder: Some("Ops/Redis".to_string()),
            ..SnippetEntry::default()
        }],
    );
    ui.process_message(SnippetsMessage::OpenImportExport(ImportExportTab::Import));
    ui.process_message(SnippetsMessage::ImportFileLoaded(Ok((
        "redis.yaml".to_string(),
        SnippetFileFormat::Yaml,
        incoming,
    ))));
    assert_eq!(
        shared
            .read()
            .import_export
            .as_ref()
            .unwrap()
            .preview
            .as_ref()
            .unwrap()
            .conflicts
            .len(),
        1
    );
    ui.process_message(SnippetsMessage::SetImportConflictMode(
        ConflictResolution::Rename,
    ));
    let imported = ui.process_message(SnippetsMessage::ConfirmImport);
    assert!(
        imported
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert!(
        shared
            .read()
            .config
            .snippets
            .iter()
            .any(|s| s.title == "Redis Info (2)")
    );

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

#[test]
fn replacing_active_host_group_run_cancels_unfinished_previous_tracker() {
    let shared = SnippetsSharedState::new();
    let make_plan = |id: &str| HostGroupExecutionPlan {
        snippet_id: id.to_string(),
        snippet_title: "Check".to_string(),
        group_name: "Dev".to_string(),
        rendered_command: "uptime".to_string(),
        members: vec![HostGroupMember {
            profile_id: "p1".to_string(),
            name: "dev-01".to_string(),
            host: "10.0.0.1".to_string(),
            port: 22,
            username: "ops".to_string(),
            group: Some("Dev".to_string()),
            env_tier: HostEnvTier::Dev,
            has_live_session: false,
            profile: None,
        }],
        max_concurrency: 2,
        per_host_timeout: std::time::Duration::from_secs(10),
        redact_output: true,
    };

    let first = Arc::new(HostGroupRunTracker::new(1, make_plan("s1")));
    let second = Arc::new(HostGroupRunTracker::new(2, make_plan("s2")));
    let cancel_rx = first.cancel_receiver();

    shared.set_active_group_run(Some(Arc::clone(&first)));
    assert!(!*cancel_rx.borrow());

    shared.set_active_group_run(Some(Arc::clone(&second)));
    assert!(
        *cancel_rx.borrow(),
        "replacing an unfinished host-group run must cancel the superseded tracker"
    );
    assert!(first.snapshot().cancelled);
    assert!(!second.snapshot().cancelled);
}
