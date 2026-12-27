use super::*;
use pawsh_core::{Locale, SessionId, SessionTarget};
use pawsh_plugin_api::{KeybindingPlatform, KeybindingsConfig, PluginHost, PluginsConfig};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "pawsh-p52-runbooks-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn markdown_runbook_parses_frontmatter_ordered_steps_and_roundtrips_losslessly() {
    let md = r#"---
name: "Database Failover: Primary -> Standby"
description: Guided failover runbook for PostgreSQL clusters
tags: [postgres, "ha-ops", failover]
author: SRE Team
---

## Check replication lag

Confirm standby is caught up before promoting.

```bash
psql -h {{standby_host|Standby host|db-02.internal}} -c "SELECT pg_last_wal_replay_lsn();"
```

## Promote standby

Switch environment {{env|choice:staging,prod|staging}} standby to primary.

```sh
pg_ctl promote -D {{data_dir|/var/lib/postgresql/data}}
```

## Verify health

Ensure read/write traffic succeeds on `{{standby_host}}`.

````zsh
echo "Checking ```quoted``` banner on {{date}}"
````
"#;

    let parsed = parse_runbook_markdown(md, None).expect("parse markdown runbook");
    assert_eq!(parsed.name, "Database Failover: Primary -> Standby");
    assert_eq!(
        parsed.description,
        "Guided failover runbook for PostgreSQL clusters"
    );
    assert_eq!(parsed.tags, vec!["postgres", "ha-ops", "failover"]);
    assert_eq!(parsed.author.as_deref(), Some("SRE Team"));
    assert_eq!(parsed.source_format, RunbookSourceFormat::NativeMarkdown);
    assert_eq!(parsed.steps.len(), 3);

    assert_eq!(parsed.steps[0].title, "Check replication lag");
    assert_eq!(
        parsed.steps[0].notes,
        "Confirm standby is caught up before promoting."
    );
    assert_eq!(parsed.steps[0].language, "bash");
    assert!(parsed.steps[0].command.contains("pg_last_wal_replay_lsn"));

    assert_eq!(parsed.steps[1].title, "Promote standby");
    assert_eq!(parsed.steps[1].language, "sh");

    assert_eq!(parsed.steps[2].title, "Verify health");
    assert_eq!(parsed.steps[2].language, "zsh");
    assert!(parsed.steps[2].command.contains("```quoted```"));

    // Effective params aggregate cleanly across all 3 steps in order of appearance.
    let params = parsed.effective_params();
    let param_names: Vec<&str> = params.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(param_names, vec!["standby_host", "data_dir"]);
    assert_eq!(params[0].prompt.as_deref(), Some("Standby host"));
    assert_eq!(params[0].default_value.as_deref(), Some("db-02.internal"));

    // Lossless export -> re-parse round-trip!
    let exported = export_runbook_markdown(&parsed);
    let reparsed = parse_runbook_markdown(&exported, None).expect("reparse exported markdown");
    assert_eq!(reparsed.name, parsed.name);
    assert_eq!(reparsed.description, parsed.description);
    assert_eq!(reparsed.tags, parsed.tags);
    assert_eq!(reparsed.author, parsed.author);
    assert_eq!(reparsed.steps.len(), parsed.steps.len());
    for (a, b) in parsed.steps.iter().zip(reparsed.steps.iter()) {
        assert_eq!(a.title, b.title);
        assert_eq!(a.notes, b.notes);
        assert_eq!(a.language, b.language);
        assert_eq!(a.command, b.command);
    }
}

#[test]
fn markdown_runbook_enforces_4_mib_cap_and_rejects_malformed_inputs() {
    let oversized = vec![b'a'; MAX_RUNBOOK_FILE_BYTES + 1];
    assert_eq!(
        parse_runbook_markdown_bytes(&oversized, None),
        Err(MarkdownRunbookError::FileTooLarge {
            max_bytes: MAX_RUNBOOK_FILE_BYTES
        })
    );

    assert_eq!(
        parse_runbook_markdown("---\nname: Broken\n# missing close", None),
        Err(MarkdownRunbookError::UnterminatedFrontmatter)
    );

    assert!(matches!(
        parse_runbook_markdown("## Step 1\n```bash\necho hi\n", None),
        Err(MarkdownRunbookError::UnterminatedCodeFence { line: 2 })
    ));

    assert_eq!(
        parse_runbook_markdown("# Only prose\nNo fenced blocks here.", None),
        Err(MarkdownRunbookError::NoStepsFound)
    );
}

#[test]
fn warp_yaml_imports_single_and_multi_document_workflows_with_block_scalars_and_arguments() {
    let yaml = r#"---
name: Tail Kubernetes Pod Logs
command: |
  kubectl --context {{context}} \
    -n {{namespace}} logs -f deploy/{{deployment}} --tail={{lines}}
tags:
  - kubernetes
  - logs
description: >
  Stream logs from a deployment
  in a selected cluster context.
author: Platform Ops
shells: [zsh, bash]
arguments:
  - name: context
    description: Kubeconfig context
    default_value: dev
  - name: namespace
    description: Target namespace
    default_value: default
  - name: deployment
    description: Deployment name
    default_value: api
  - name: lines
    description: Tail line count
    default_value: "200"
---
name: "Inspect Open Ports"
command: "lsof -nP -iTCP:{{port}} -sTCP:LISTEN"
tags: [network, macos]
description: List processes listening on a TCP port
arguments: [{ name: port, description: "TCP port number", default_value: "8080" }]
"#;

    let runbooks = parse_warp_yaml(yaml).expect("parse multi-doc warp yaml");
    assert_eq!(runbooks.len(), 2);

    let first = &runbooks[0];
    assert_eq!(first.name, "Tail Kubernetes Pod Logs");
    assert_eq!(first.source_format, RunbookSourceFormat::WarpYaml);
    assert_eq!(first.tags, vec!["kubernetes", "logs"]);
    assert_eq!(first.author.as_deref(), Some("Platform Ops"));
    assert_eq!(
        first.description,
        "Stream logs from a deployment in a selected cluster context."
    );
    assert_eq!(first.steps.len(), 1);
    assert_eq!(first.steps[0].language, "zsh");
    assert!(
        first.steps[0]
            .command
            .contains("kubectl --context {{context}}")
    );
    assert!(first.steps[0].command.contains("--tail={{lines}}"));

    let params = first.effective_params();
    assert_eq!(params.len(), 4);
    assert_eq!(params[0].name, "context");
    assert_eq!(params[0].prompt.as_deref(), Some("Kubeconfig context"));
    assert_eq!(params[0].default_value.as_deref(), Some("dev"));
    assert_eq!(params[3].name, "lines");
    assert_eq!(params[3].default_value.as_deref(), Some("200"));

    let second = &runbooks[1];
    assert_eq!(second.name, "Inspect Open Ports");
    assert_eq!(second.tags, vec!["network", "macos"]);
    assert_eq!(second.params.len(), 1);
    assert_eq!(second.params[0].name, "port");
    assert_eq!(second.params[0].default_value.as_deref(), Some("8080"));
}

#[test]
fn warp_yaml_rejects_oversized_empty_and_malformed_documents() {
    let oversized = vec![b'x'; MAX_RUNBOOK_FILE_BYTES + 1];
    assert_eq!(
        parse_warp_yaml_bytes(&oversized),
        Err(WarpYamlError::FileTooLarge {
            max_bytes: MAX_RUNBOOK_FILE_BYTES
        })
    );

    assert_eq!(
        parse_warp_yaml("   \n# comment only\n"),
        Err(WarpYamlError::EmptyFile)
    );

    assert_eq!(
        parse_warp_yaml("name: Missing Command\ntags: [ops]\n"),
        Err(WarpYamlError::MissingField {
            doc_index: 1,
            field: "command"
        })
    );

    assert!(matches!(
        parse_warp_yaml("name: \"unterminated\ncommand: echo hi\n"),
        Err(WarpYamlError::Syntax { line: 1, .. })
    ));

    assert!(matches!(
        parse_warp_yaml("\tname: tabbed\ncommand: echo hi\n"),
        Err(WarpYamlError::Syntax { line: 1, .. })
    ));
}

#[test]
fn store_persists_atomically_enforces_bounds_and_handles_skip_overwrite_rename_conflicts() {
    let dir = unique_temp_dir("store-conflicts");
    let store_path = default_store_path(&dir);

    // Missing file seeds curated starter runbooks.
    let starters = load_library(&store_path).expect("seed starters on not found");
    assert!(starters.len() >= 3);

    // Atomic save + reload roundtrip.
    save_library_atomic(&store_path, &starters).expect("save atomic");
    let reloaded = load_library(&store_path).expect("reload saved");
    assert_eq!(reloaded, starters);

    // Conflict policy tests: Skip, Overwrite, Rename.
    let mut lib = vec![starters[0].clone()];
    let mut incoming_dup = starters[0].clone();
    incoming_dup.id = "different-id".to_string();
    incoming_dup.description = "Updated description".to_string();

    let skip_res = merge_imported_runbooks(
        &mut lib,
        vec![incoming_dup.clone()],
        RunbookImportConflictPolicy::Skip,
    )
    .expect("skip conflict");
    assert_eq!(skip_res.skipped, 1);
    assert_eq!(skip_res.applied_count(), 0);
    assert_eq!(lib.len(), 1);
    assert_ne!(lib[0].description, "Updated description");

    let overwrite_res = merge_imported_runbooks(
        &mut lib,
        vec![incoming_dup.clone()],
        RunbookImportConflictPolicy::Overwrite,
    )
    .expect("overwrite conflict");
    assert_eq!(overwrite_res.overwritten, 1);
    assert_eq!(lib.len(), 1);
    assert_eq!(lib[0].description, "Updated description");
    assert_eq!(lib[0].id, starters[0].id);

    let rename_res = merge_imported_runbooks(
        &mut lib,
        vec![incoming_dup],
        RunbookImportConflictPolicy::Rename,
    )
    .expect("rename conflict");
    assert_eq!(rename_res.renamed, 1);
    assert_eq!(lib.len(), 2);
    assert_eq!(lib[1].name, format!("{} (2)", starters[0].name));
    assert_ne!(lib[1].id, lib[0].id);

    // Oversized file rejected via bounded reader.
    let huge_path = dir.join("huge.md");
    std::fs::write(&huge_path, vec![b'a'; MAX_RUNBOOK_FILE_BYTES + 16]).expect("write huge");
    assert!(matches!(
        import_markdown_file(&huge_path),
        Err(RunbooksStoreError::FileTooLarge { .. })
    ));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn step_run_routes_exclusively_through_guarded_command_action_never_raw_cr() {
    let dir = unique_temp_dir("guarded-step");
    let shared = Arc::new(RunbooksSharedState::new(&dir));
    shared.write().activate_with(None, &dir);
    let ui = RunbooksUiPlugin::with_shared(Arc::clone(&shared));

    let rb = shared
        .read()
        .selected_runbook()
        .expect("starter runbook selected")
        .clone();
    let step = rb.steps[0].clone();
    let sid = SessionId::new();

    // Update choice parameter `env` to `prod` so rendered command targets prod!
    let _ = ui.process_message(RunbooksMessage::SetParamChoice {
        runbook_id: rb.id.clone(),
        param_name: "env".to_string(),
        value: "prod".to_string(),
    });

    let make_req = || {
        Box::new(StepActionRequest {
            runbook_id: rb.id.clone(),
            step_id: step.id.clone(),
            active_session: Some(sid),
            target: Some(SessionTarget::local_default()),
            session_title: Some("prod-cluster".to_string()),
            cwd: Some("/srv/app".to_string()),
        })
    };

    // 1. Copy -> WriteClipboard (no session input!)
    let copy_actions = ui.process_message(RunbooksMessage::CopyStep(make_req()));
    assert!(copy_actions.iter().any(|a| matches!(
        a,
        HostAction::WriteClipboard(text) if text.contains("--context prod")
    )));
    assert!(!copy_actions.iter().any(|a| matches!(
        a,
        HostAction::SendSessionInput { .. } | HostAction::ExecuteGuardedCommand { .. }
    )));

    // 2. Insert -> SendSessionInput with NO trailing CR/LF!
    let insert_actions = ui.process_message(RunbooksMessage::InsertStep(make_req()));
    let inserted_bytes = insert_actions
        .iter()
        .find_map(|a| match a {
            HostAction::SendSessionInput { session_id, bytes } if *session_id == sid => Some(bytes),
            _ => None,
        })
        .expect("Insert emits SendSessionInput");
    assert!(!inserted_bytes.ends_with(b"\r"));
    assert!(!inserted_bytes.ends_with(b"\n"));
    assert!(String::from_utf8_lossy(inserted_bytes).contains("--context prod"));

    // 3. Run -> MUST emit ExecuteGuardedCommand and MUST NOT emit raw SendSessionInput!
    let run_actions = ui.process_message(RunbooksMessage::RunStepGuarded(make_req()));
    let guarded_cmd = run_actions
        .iter()
        .find_map(|a| match a {
            HostAction::ExecuteGuardedCommand {
                session_id,
                command,
            } if *session_id == sid => Some(command.clone()),
            _ => None,
        })
        .expect("Run MUST emit ExecuteGuardedCommand");
    assert!(guarded_cmd.contains("--context prod"));
    assert!(
        !run_actions
            .iter()
            .any(|a| matches!(a, HostAction::SendSessionInput { .. })),
        "Run step MUST NEVER bypass CommandGuard via raw SendSessionInput"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plugin_lifecycle_registers_commands_sync_provider_and_purges_cleanly_on_deactivate() {
    let dir = unique_temp_dir("lifecycle");
    let (domain, ui) = create_plugin(&dir);
    assert_eq!(ui.id().as_str(), PLUGIN_ID);
    assert_eq!(ui.capabilities(), CAPABILITIES);

    let mut host = PluginHost::new();
    let id = host.register(domain).expect("register runbooks plugin");

    // EN + zh-CN i18n registered during init
    assert_eq!(host.i18n().t("runbooks.drawer.title"), "Runbooks");
    host.i18n().set_locale(Locale::ZhCn);
    assert_eq!(host.i18n().t("runbooks.drawer.title"), "操作手册");
    host.i18n().set_locale(Locale::En);

    // Activate plugin
    host.activate_configured(&PluginsConfig::default(), &dir);
    assert!(host.is_active(&id));

    for cmd_id in [
        CMD_TOGGLE_DRAWER,
        CMD_NEW_RUNBOOK,
        CMD_IMPORT_MARKDOWN,
        CMD_IMPORT_WARP_YAML,
        CMD_EXPORT_MARKDOWN,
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
            "keybinding conflicts on {platform:?}: {conflicts:?}"
        );
    }

    // RunbooksSyncProvider registered in ServiceRegistry and supports export/merge round-trip!
    let sync_provider = host
        .services()
        .get::<Arc<dyn RunbooksSyncProvider>>()
        .expect("RunbooksSyncProvider registered");
    let exported = sync_provider
        .export_runbooks_json()
        .expect("export runbooks json");
    assert_ne!(exported, Vec::<u8>::new());

    let mut parsed_bundle: RunbooksBundle =
        serde_json::from_slice(&exported).expect("valid exported bundle");
    parsed_bundle.runbooks.push(Runbook {
        id: "sync.test.runbook".to_string(),
        name: "Synced Incident Checklist".to_string(),
        description: "Synced from another device".to_string(),
        tags: vec!["incident".into()],
        author: Some("Cloud Sync".into()),
        source_format: RunbookSourceFormat::NativeMarkdown,
        params: Vec::new(),
        steps: vec![RunbookStep::new("Ping", "", "sh", "ping -c 1 {{host}}")],
        updated_at_ms: 1,
    });
    let incoming_bytes = serde_json::to_vec(&parsed_bundle).expect("encode updated bundle");
    let merged = sync_provider
        .merge_runbooks_json(&incoming_bytes)
        .expect("merge runbooks json");
    assert!(merged >= 1);

    // SyncContributor registered under scope "runbooks"
    let contributor = host
        .sync_contributors()
        .get(SYNC_SCOPE_ID)
        .expect("runbooks SyncContributor registered");
    assert!(
        String::from_utf8_lossy(&contributor.export_sync_payload().expect("export sync"))
            .contains("Synced Incident Checklist")
    );

    // Deactivation purges 100% of commands, services, sync contributors, and hooks!
    host.deactivate_plugin(&id).expect("deactivate runbooks");
    assert!(!host.is_active(&id));
    assert!(
        host.commands()
            .get(&CommandId::from(CMD_TOGGLE_DRAWER))
            .is_none()
    );
    assert!(
        host.services()
            .get::<Arc<dyn RunbooksSyncProvider>>()
            .is_none()
    );
    assert!(host.sync_contributors().get(SYNC_SCOPE_ID).is_none());
    assert!(host.hook_mask().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn editor_validates_required_fields_reorders_steps_and_saves_runbook() {
    let dir = unique_temp_dir("editor");
    let shared = Arc::new(RunbooksSharedState::new(&dir));
    shared.write().activate_with(None, &dir);
    let ui = RunbooksUiPlugin::with_shared(Arc::clone(&shared));

    let _ = ui.process_message(RunbooksMessage::OpenNewEditor);
    // Empty name fails validation cleanly.
    let _ = ui.process_message(RunbooksMessage::SaveEditor);
    assert_eq!(
        shared
            .read()
            .editor
            .as_ref()
            .and_then(|e| e.validation_error),
        Some(i18n::RunbooksKey::ErrNameRequired)
    );

    // Fill name but leave command empty -> fails with ErrStepRequired.
    if let Some(ed) = shared.write().editor.as_mut() {
        ed.name = pawsh_ui::components::TextEditState::new("Custom Checklist");
    }
    let _ = ui.process_message(RunbooksMessage::SaveEditor);
    assert_eq!(
        shared
            .read()
            .editor
            .as_ref()
            .and_then(|e| e.validation_error),
        Some(i18n::RunbooksKey::ErrStepRequired)
    );

    // Add second step, populate both, swap order, and save!
    let _ = ui.process_message(RunbooksMessage::EditorAddStep);
    if let Some(ed) = shared.write().editor.as_mut() {
        ed.steps[0].title = pawsh_ui::components::TextEditState::new("First");
        ed.steps[0].command = pawsh_ui::components::TextEditState::new("echo one");
        ed.steps[1].title = pawsh_ui::components::TextEditState::new("Second");
        ed.steps[1].command = pawsh_ui::components::TextEditState::new("echo two");
    }
    let _ = ui.process_message(RunbooksMessage::EditorMoveStep { index: 1, up: true });
    let (actions, needs_persist) = ui.process_message_with_persist(RunbooksMessage::SaveEditor);
    assert!(needs_persist);
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::CloseOverlay))
    );
    let active = shared
        .read()
        .selected_runbook()
        .expect("selected saved")
        .clone();
    assert_eq!(active.name, "Custom Checklist");
    assert_eq!(active.steps.len(), 2);
    assert_eq!(active.steps[0].title, "Second");
    assert_eq!(active.steps[1].title, "First");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn multiline_step_insert_never_emits_newlines_and_preserves_warp_params_on_edit() {
    let sid = SessionId::new();

    // 1. Multi-line command with backslash continuation + separate lines must NEVER emit \r or \n
    //    on Insert so the shell cannot prematurely execute earlier lines before the user presses Enter.
    let multi = "curl -sS \\\n  https://example.com/health\necho done\r\n";
    let actions = build_step_insert_actions(sid, multi);
    assert_eq!(actions.len(), 1);
    match &actions[0] {
        HostAction::SendSessionInput { session_id, bytes } => {
            assert_eq!(*session_id, sid);
            assert!(
                !bytes.contains(&b'\r') && !bytes.contains(&b'\n'),
                "Insert must strip ALL CR/LF bytes to prevent premature execution"
            );
            let text = String::from_utf8(bytes.clone()).expect("utf8");
            assert_eq!(text, "curl -sS https://example.com/health; echo done");
        }
        other => panic!("expected SendSessionInput, got {other:?}"),
    }

    // 2. Editing an imported Warp workflow preserves its declared argument prompts & defaults.
    let warp_yaml = "
name: Inspect Pod
command: kubectl -n {{ns}} describe pod {{pod}}
arguments:
  - name: ns
    description: Kubernetes namespace
    default_value: production
  - name: pod
    description: Target pod name
    default_value: api-0
";
    let imported = parse_warp_yaml(warp_yaml).expect("parse warp yaml");
    let mut editor = RunbookEditorState::from_runbook(&imported[0]);
    editor.name = pawsh_ui::components::TextEditState::new("Inspect Pod (Edited)");
    let rebuilt = editor.build_runbook().expect("rebuild edited warp runbook");
    assert_eq!(rebuilt.name, "Inspect Pod (Edited)");
    assert_eq!(rebuilt.params.len(), 2);
    assert_eq!(
        rebuilt.params[0].prompt.as_deref(),
        Some("Kubernetes namespace")
    );
    assert_eq!(
        rebuilt.params[0].default_value.as_deref(),
        Some("production")
    );
    assert_eq!(rebuilt.source_format, RunbookSourceFormat::WarpYaml);

    // 3. Deactivating while editor modal is open flags pending overlay close cleanly.
    let dir = unique_temp_dir("deactivate-editor");
    let mut rt = RunbooksRuntime::new(&dir);
    rt.activate_with(None, &dir);
    rt.editor = Some(editor);
    rt.deactivate();
    assert!(!rt.active);
    assert!(rt.editor.is_none());
    assert!(rt.take_pending_close_overlay());
    assert!(!rt.take_pending_close_overlay());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn late_startup_disk_load_does_not_clobber_in_memory_mutations_and_ensure_loaded_runs_once() {
    let dir = unique_temp_dir("startup-race");
    let store_path = default_store_path(&dir);

    // Seed an older on-disk library with 1 runbook.
    let disk_rb = Runbook {
        id: "disk.rb.1".to_string(),
        name: "Persisted Disk Runbook".to_string(),
        description: "On disk".to_string(),
        tags: vec!["disk".into()],
        author: None,
        source_format: RunbookSourceFormat::NativeMarkdown,
        params: Vec::new(),
        steps: vec![RunbookStep::new("Check", "", "sh", "echo from-disk")],
        updated_at_ms: 1,
    };
    save_library_atomic(&store_path, &[disk_rb]).expect("seed disk library");

    // 1. Clean activation: `ensure_loaded_from_disk_blocking` loads disk runbook once.
    let shared = Arc::new(RunbooksSharedState::new(&dir));
    shared.write().activate_with(None, &dir);
    shared
        .ensure_loaded_from_disk_blocking()
        .expect("initial load");
    assert_eq!(shared.read().runbooks.len(), 1);
    assert_eq!(shared.read().runbooks[0].name, "Persisted Disk Runbook");
    assert!(shared.read().disk_load_completed);

    // Subsequent call does not re-read or overwrite disk.
    std::fs::write(&store_path, b"not-valid-json").expect("corrupt file after load");
    shared
        .ensure_loaded_from_disk_blocking()
        .expect("already loaded -> no double read");
    assert_eq!(shared.read().runbooks[0].name, "Persisted Disk Runbook");

    // 2. Late startup load after an in-memory user mutation must NEVER clobber the user's save!
    save_library_atomic(&store_path, &default_starter_runbooks()).expect("re-seed disk");
    shared.write().deactivate();
    shared.write().activate_with(None, &dir);
    let ui = RunbooksUiPlugin::with_shared(Arc::clone(&shared));
    let _ = ui.process_message(RunbooksMessage::OpenNewEditor);
    if let Some(ed) = shared.write().editor.as_mut() {
        ed.name = pawsh_ui::components::TextEditState::new("Fresh User Runbook");
        ed.steps[0].command = pawsh_ui::components::TextEditState::new("echo fresh");
    }
    let (_, persist) = ui.process_message_with_persist(RunbooksMessage::SaveEditor);
    assert!(persist);

    // Simulate a late startup disk load arriving after the user's SaveEditor.
    shared
        .load_from_disk_blocking()
        .expect("late load skips clobbering");
    assert!(
        shared
            .read()
            .runbooks
            .iter()
            .any(|r| r.name == "Fresh User Runbook"),
        "late startup load MUST preserve newer in-memory user mutations"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cloud_sync_merge_persists_to_disk_and_enforces_max_steps_limit() {
    let dir = unique_temp_dir("sync-persist-limits");
    let store_path = default_store_path(&dir);
    let shared = Arc::new(RunbooksSharedState::new(&dir));
    shared.write().activate_with(None, &dir);

    // 1. Merge via RunbooksSyncService -> must persist atomically to runbooks.json!
    let sync_svc = RunbooksSyncService::new(Arc::clone(&shared));
    let bundle = RunbooksBundle::new(vec![Runbook {
        id: "cloud.persisted.1".to_string(),
        name: "Cloud Persisted Runbook".to_string(),
        description: "Must survive restart".to_string(),
        tags: vec!["cloud".into()],
        author: None,
        source_format: RunbookSourceFormat::NativeMarkdown,
        params: Vec::new(),
        steps: vec![RunbookStep::new("Hello", "", "sh", "echo synced")],
        updated_at_ms: 42,
    }]);
    let payload = serde_json::to_vec(&bundle).expect("encode sync bundle");
    let applied = sync_svc
        .merge_runbooks_json(&payload)
        .expect("merge sync json");
    assert_eq!(applied, 1);

    let reloaded = load_library(&store_path).expect("reload persisted sync library");
    assert!(
        reloaded.iter().any(|r| r.id == "cloud.persisted.1"),
        "merged sync runbook MUST be persisted to runbooks.json"
    );

    // 2. Merge via SyncContributor -> must also persist atomically to runbooks.json!
    let contributor = RunbooksSyncContributor::new(Arc::clone(&shared));
    let bundle2 = RunbooksBundle::new(vec![Runbook {
        id: "cloud.persisted.2".to_string(),
        name: "Contributor Persisted Runbook".to_string(),
        description: String::new(),
        tags: Vec::new(),
        author: None,
        source_format: RunbookSourceFormat::NativeMarkdown,
        params: Vec::new(),
        steps: vec![RunbookStep::new("Two", "", "sh", "echo two")],
        updated_at_ms: 43,
    }]);
    let payload2 = serde_json::to_vec(&bundle2).expect("encode sync bundle 2");
    let _ = contributor
        .import_sync_payload(&payload2)
        .expect("import via SyncContributor");
    let reloaded2 = load_library(&store_path).expect("reload persisted contributor library");
    assert!(reloaded2.iter().any(|r| r.id == "cloud.persisted.2"));

    // 3. Crafted bundle with > MAX_RUNBOOK_STEPS MUST be rejected by BOTH merge_sync_json and load_library!
    let bloated_steps: Vec<RunbookStep> = (0..=MAX_RUNBOOK_STEPS)
        .map(|i| RunbookStep::new(format!("S{i}"), "", "sh", "echo x"))
        .collect();
    let bad_bundle = RunbooksBundle::new(vec![Runbook {
        id: "bad.steps".to_string(),
        name: "Too Many Steps".to_string(),
        description: String::new(),
        tags: Vec::new(),
        author: None,
        source_format: RunbookSourceFormat::NativeMarkdown,
        params: Vec::new(),
        steps: bloated_steps,
        updated_at_ms: 44,
    }]);
    let bad_bytes = serde_json::to_vec(&bad_bundle).expect("encode bad bundle");
    assert!(
        sync_svc.merge_runbooks_json(&bad_bytes).is_err(),
        "merge_sync_json must reject runbooks exceeding MAX_RUNBOOK_STEPS"
    );

    let bad_path = dir.join("bad-steps.json");
    std::fs::write(&bad_path, &bad_bytes).expect("write bad json");
    assert!(
        matches!(
            load_library(&bad_path),
            Err(RunbooksStoreError::TooManySteps { .. })
        ),
        "load_library must reject runbooks exceeding MAX_RUNBOOK_STEPS"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn save_editor_at_capacity_keeps_modal_open_with_library_full_error() {
    let dir = unique_temp_dir("capacity-full");
    let shared = Arc::new(RunbooksSharedState::new(&dir));
    shared.write().activate_with(None, &dir);
    {
        let mut g = shared.write();
        g.runbooks = (0..MAX_RUNBOOKS_COUNT)
            .map(|i| Runbook {
                id: format!("rb.{i}"),
                name: format!("Runbook {i}"),
                description: String::new(),
                tags: Vec::new(),
                author: None,
                source_format: RunbookSourceFormat::Manual,
                params: Vec::new(),
                steps: vec![RunbookStep::new("Run", "", "sh", "echo ok")],
                updated_at_ms: 1,
            })
            .collect();
        g.selected_runbook_id = Some("rb.0".to_string());
    }

    let ui = RunbooksUiPlugin::with_shared(Arc::clone(&shared));
    let _ = ui.process_message(RunbooksMessage::OpenNewEditor);
    if let Some(ed) = shared.write().editor.as_mut() {
        ed.name = pawsh_ui::components::TextEditState::new("Overflow Runbook");
        ed.steps[0].command = pawsh_ui::components::TextEditState::new("echo overflow");
    }
    let (actions, needs_persist) = ui.process_message_with_persist(RunbooksMessage::SaveEditor);
    assert!(!needs_persist);
    assert!(
        !actions
            .iter()
            .any(|a| matches!(a, HostAction::CloseOverlay)),
        "editor modal must stay open when library is at MAX_RUNBOOKS_COUNT"
    );
    {
        let g = shared.read();
        assert_eq!(g.runbooks.len(), MAX_RUNBOOKS_COUNT);
        assert_eq!(g.selected_runbook_id.as_deref(), Some("rb.0"));
        assert_eq!(
            g.editor.as_ref().and_then(|e| e.validation_error),
            Some(i18n::RunbooksKey::ErrLibraryFull)
        );
    }

    // Editing an EXISTING runbook at capacity must still succeed cleanly.
    let _ = ui.process_message(RunbooksMessage::OpenEditEditor("rb.0".to_string()));
    if let Some(ed) = shared.write().editor.as_mut() {
        ed.name = pawsh_ui::components::TextEditState::new("Updated Runbook 0");
    }
    let (edit_actions, edit_persist) = ui.process_message_with_persist(RunbooksMessage::SaveEditor);
    assert!(edit_persist);
    assert!(
        edit_actions
            .iter()
            .any(|a| matches!(a, HostAction::CloseOverlay))
    );
    assert_eq!(shared.read().runbooks[0].name, "Updated Runbook 0");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn warp_yaml_params_survive_markdown_export_reimport_roundtrip_and_editor_step_title_is_localized()
{
    let warp_yaml = "
name: Restart K8s Deployment
description: Trigger a rolling restart in the chosen namespace
tags: [k8s, ops]
author: SRE Team
command: kubectl -n {{ns}} rollout restart deploy/{{service}}
arguments:
  - name: ns
    description: Target Kubernetes namespace
    default_value: staging
  - name: service
    description: Deployment name
    default_value: checkout-api
";
    let mut imported = parse_warp_yaml(warp_yaml).expect("parse warp yaml");
    assert_eq!(imported.len(), 1);
    // Also exercise choices serialization in frontmatter params.
    imported[0].params[0].choices = vec!["dev".into(), "staging".into(), "prod".into()];

    let exported_md = export_runbook_markdown(&imported[0]);
    assert!(exported_md.contains("params:"));
    assert!(exported_md.contains("Target Kubernetes namespace"));

    let reparsed = parse_runbook_markdown(&exported_md, None).expect("reparse exported md");
    assert_eq!(reparsed.name, imported[0].name);
    assert_eq!(reparsed.params.len(), 2);
    assert_eq!(reparsed.params[0].name, "ns");
    assert_eq!(
        reparsed.params[0].prompt.as_deref(),
        Some("Target Kubernetes namespace")
    );
    assert_eq!(reparsed.params[0].default_value.as_deref(), Some("staging"));
    assert_eq!(reparsed.params[0].choices, vec!["dev", "staging", "prod"]);
    assert_eq!(reparsed.params[1].name, "service");
    assert_eq!(
        reparsed.params[1].prompt.as_deref(),
        Some("Deployment name")
    );
    assert_eq!(
        reparsed.params[1].default_value.as_deref(),
        Some("checkout-api")
    );

    // Verify StepEditorDraft::new_empty uses localized i18n StepBadge when zh-CN is active.
    let i18n = global_i18n();
    i18n.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
    let prev = pawsh_core::current_locale();
    pawsh_core::set_global_locale(Locale::ZhCn);
    let zh_draft = StepEditorDraft::new_empty(3);
    pawsh_core::set_global_locale(prev);
    assert_eq!(zh_draft.title.text(), "步骤 3");
}
