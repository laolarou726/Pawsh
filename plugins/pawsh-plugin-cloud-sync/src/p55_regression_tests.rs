//! P5.5 personal-scope unit tests & targeted cryptographic / lifecycle regression tests:
//! - Personal scope export/merge/sanitization/corruption unit tests (`hosts`, `keybindings`,
//!   `launch_configs`, `runbooks`, and explicit `ScopeSyncStatus::Error` reporting).
//! - Multi-epoch (`epoch > 1`) first-join pull via `TrustedManifestState::from_chain` and
//!   end-to-end `run_signed_team_pull`.
//! - `> 64`-epoch manifest cache compaction with `checkpoint_anchor` persistence, clean reload,
//!   and tamper rejection.
//! - Explicit failure on corrupted local `team-manifest-<vault_id>.json` cache during both
//!   `run_signed_team_pull` and `run_signed_team_push` (zero fallback to `None` or auto-bootstrap).
//! - Cryptographic enforcement in `CloudSyncMessage::TeamSwitchRole` refusing to promote a
//!   verified `Viewer` to `ReadWrite`.
//! - `TeamAuditFilterCategory` (`Keys` matching both `KeyRotated` & `KeyRevoked`, `Manifest`
//!   matching all 3 manifest/member actions), `OpenTeamSecurity` focus handoff, `Escape` cleanup,
//!   and `on_config_changed` cancelling pending auto-sync when disabled.

use crate::CloudSyncPlugin;
use crate::CloudSyncUiPlugin;
use crate::config::{
    CloudSyncConfig, DEFAULT_SYNC_FILENAME, ProviderKind, ProviderSecrets, SyncScopes,
    TeamMemberRole, TeamVaultConfig, TeamVaultRole,
};
use crate::crypto::VaultCipher;
use crate::personal_scopes::{
    HostsScopePayload, KeybindingsScopePayload, LaunchConfigsScopePayload, PersonalScopeId,
    RunbooksScopePayload, ScopeSyncStatus, export_hosts_scope, export_keybindings_scope,
    export_launch_configs_scope, export_personal_scopes, export_runbooks_scope,
    import_runbooks_scope, merge_hosts_into_config, merge_keybindings_into_config,
    merge_launch_configs_on_disk,
};
use crate::providers::folder::LocalFolderProvider;
use crate::state::{CloudSyncCoordinator, CloudSyncInputFocus, CloudSyncMessage, SyncStatus};
use crate::team::{
    TeamPushOutcome, TeamPushRequest, TeamPushSigningContext, TeamSyncedItemRecord,
    TeamVaultPayload, execute_team_push,
};
use crate::team_audit::{
    MAX_TEAM_AUDIT_ENTRIES, NewAuditEvent, TeamAuditAction, TeamAuditFilter,
    TeamAuditFilterCategory, TeamAuditStore,
};
use crate::team_crypto::{
    MAX_MANIFEST_CHAIN_LEN, MemberPublicKey, TeamMemberRecord, TrustedManifestState,
    bootstrap_team_owner_manifest, generate_and_store_signing_key, rotate_own_signing_key,
    team_manifest_cache_path, upsert_member_and_sign_manifest,
};
use crate::team_ops::{run_signed_team_pull, run_signed_team_push};
use parking_lot::RwLock;
use pawsh_config::{
    LaunchConfig, LaunchConfigStore, LaunchConfigsFile, LaunchPaneSpec, LaunchTabSpec,
};
use pawsh_plugin_api::{PawshPlugin, RunbooksSyncProvider, SettingsSnapshotProvider};
use pawsh_ssh::credentials::InMemoryCredentialStore;
use serde_json::{Value as JsonValue, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

struct TempDirGuard(PathBuf);
impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        Self(dir)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct MockSnapshotProvider {
    root: PathBuf,
    table: RwLock<toml::Table>,
}
impl MockSnapshotProvider {
    fn new(root: PathBuf, table: toml::Table) -> Self {
        Self {
            root,
            table: RwLock::new(table),
        }
    }
}
impl SettingsSnapshotProvider for MockSnapshotProvider {
    fn current_config_table(&self) -> (u64, toml::Table) {
        (1, self.table.read().clone())
    }
    fn config_root(&self) -> PathBuf {
        self.root.clone()
    }
}

struct MockRunbooks {
    items: RwLock<BTreeMap<String, JsonValue>>,
    fail_export: bool,
}
impl MockRunbooks {
    fn new(items: Vec<(&str, &str)>) -> Self {
        let mut map = BTreeMap::new();
        for (id, title) in items {
            map.insert(id.to_string(), json!({ "id": id, "title": title }));
        }
        Self {
            items: RwLock::new(map),
            fail_export: false,
        }
    }
}
impl RunbooksSyncProvider for MockRunbooks {
    fn export_runbooks_json(&self) -> Result<Vec<u8>, String> {
        if self.fail_export {
            return Err("simulated runbooks export failure".to_string());
        }
        let values: Vec<JsonValue> = self.items.read().values().cloned().collect();
        serde_json::to_vec(&json!({ "schema_version": 1, "runbooks": values }))
            .map_err(|e| e.to_string())
    }
    fn merge_runbooks_json(&self, payload: &[u8]) -> Result<usize, String> {
        let parsed: JsonValue = serde_json::from_slice(payload).map_err(|e| e.to_string())?;
        let arr = parsed
            .get("runbooks")
            .and_then(JsonValue::as_array)
            .ok_or_else(|| "missing runbooks array".to_string())?;
        let mut guard = self.items.write();
        let mut added = 0usize;
        for item in arr {
            let id = item
                .get("id")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| "runbook missing id".to_string())?;
            if !guard.contains_key(id) {
                added += 1;
            }
            guard.insert(id.to_string(), item.clone());
        }
        Ok(added)
    }
}

async fn wait_until_idle(coord: &CloudSyncCoordinator) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while tokio::time::Instant::now() < deadline {
        if !coord.inner.read().is_busy() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn sample_team_payload(vault_id: &str, host_name: &str) -> TeamVaultPayload {
    TeamVaultPayload {
        schema_version: 1,
        vault_id: vault_id.to_string(),
        team_name: "SRE Core".to_string(),
        exported_at: "2026-12-27T18:00:00Z".to_string(),
        author_device: "workstation".to_string(),
        shared_hosts: vec![json!({
            "id": format!("host-{host_name}"),
            "name": host_name,
            "host": "10.99.0.1",
            "port": 22,
            "username": "ops"
        })],
        environment_tags: BTreeMap::new(),
        ssh_tunnels: Vec::new(),
        snippets: Vec::new(),
        shared_credentials: Vec::new(),
    }
}

#[test]
fn hosts_scope_preserves_nested_folders_and_totp_metadata_while_stripping_all_secrets() {
    let local: toml::Table = toml::from_str(
        r#"
[plugins.settings."pawsh.ssh"]
[[plugins.settings."pawsh.ssh".hosts]]
id = "prod-db-1"
name = "Prod DB 1"
host = "10.0.1.5"
port = 2222
username = "ops"
group = "Prod/EU/DB"
password = "plaintext-password-123"
passphrase = "secret-key-passphrase"
private_key = "-----BEGIN OPENSSH PRIVATE KEY-----SECRET-----END OPENSSH PRIVATE KEY-----"
totp_secret = "JBSWY3DPEHPK3PXP"
set_env = [["GITHUB_TOKEN", "ghp_0123456789abcdef0123456789abcdef0123"], ["SAFE_VAR", "ok"]]

[plugins.settings."pawsh.ssh".hosts.totp]
enabled = true
issuer = "CorpSSO"
account = "ops@corp"
secret_base32 = "JBSWY3DPEHPK3PXP"
digits = 6
period = 30
"#,
    )
    .expect("parse toml");

    let exported =
        export_hosts_scope(&local, "2026-12-27T18:00:00Z".to_string()).expect("export hosts");
    assert_eq!(exported.hosts.len(), 1);
    let json_text = serde_json::to_string(&exported).expect("serialize exported hosts");
    for forbidden in [
        "plaintext-password-123",
        "secret-key-passphrase",
        "OPENSSH PRIVATE KEY",
        "JBSWY3DPEHPK3PXP",
        "ghp_0123456789abcdef",
    ] {
        assert!(
            !json_text.contains(forbidden),
            "host export leaked forbidden secret: {forbidden}"
        );
    }
    assert!(json_text.contains("Prod/EU/DB"));
    assert!(json_text.contains("CorpSSO"));
    assert!(json_text.contains("SAFE_VAR"));

    let mut target: toml::Table = toml::from_str(
        r#"
[plugins.settings."pawsh.ssh"]
[[plugins.settings."pawsh.ssh".hosts]]
id = "local-only"
name = "Local Dev"
host = "127.0.0.1"
port = 22
username = "dev"
"#,
    )
    .expect("parse target");

    let merged_1 = merge_hosts_into_config(&mut target, &exported).expect("apply hosts 1");
    assert_eq!(merged_1, 2);
    let merged_2 = merge_hosts_into_config(&mut target, &exported).expect("apply hosts 2");
    assert_eq!(merged_2, 2);
    let hosts_arr = target["plugins"]["settings"]["pawsh.ssh"]["hosts"]
        .as_array()
        .expect("hosts array");
    assert_eq!(hosts_arr.len(), 2);
}

#[test]
fn hosts_scope_rejects_corrupted_payload_instead_of_silent_default() {
    let mut target = toml::Table::new();
    let _ = serde_json::from_value::<HostsScopePayload>(json!("not-an-object")).unwrap_err();
    let bad_ver = HostsScopePayload {
        schema_version: 999,
        exported_at: "2026-12-27T18:00:00Z".to_string(),
        hosts: Vec::new(),
    };
    let _ = merge_hosts_into_config(&mut target, &bad_ver).unwrap_err();
    let _ = serde_json::from_value::<HostsScopePayload>(
        json!({ "schema_version": 1, "exported_at": "2026-12-27T18:00:00Z", "hosts": "corrupted" }),
    )
    .unwrap_err();
}

#[test]
fn keybindings_scope_roundtrips_merges_idempotently_and_rejects_corrupted() {
    let src: toml::Table = toml::from_str(
        r#"
[keybindings]
"terminal.copy" = ["cmd-shift-c"]
"app.new_tab" = ["cmd-t"]
"#,
    )
    .expect("parse src");
    let exported = export_keybindings_scope(&src, "2026-12-27T18:00:00Z".to_string())
        .expect("export keybindings");
    assert_eq!(exported.keybindings.len(), 2);

    let mut dst: toml::Table = toml::from_str(
        r#"
[keybindings]
"app.close_tab" = ["cmd-w"]
"#,
    )
    .expect("parse dst");
    let total_1 = merge_keybindings_into_config(&mut dst, &exported).expect("apply 1");
    let total_2 = merge_keybindings_into_config(&mut dst, &exported).expect("apply 2");
    assert_eq!(total_1, 3);
    assert_eq!(total_2, 3);

    let bad_kb = KeybindingsScopePayload {
        schema_version: 999,
        exported_at: "2026-12-27T18:00:00Z".to_string(),
        keybindings: exported.keybindings,
    };
    let _ = merge_keybindings_into_config(&mut dst, &bad_kb).unwrap_err();
}

#[test]
fn launch_configs_scope_redacts_secrets_excludes_repo_trust_and_merges_atomically() {
    let src_dir = TempDirGuard::new("pawsh-lc-src");
    let dst_dir = TempDirGuard::new("pawsh-lc-dst");

    let mut env = BTreeMap::new();
    env.insert("RUST_LOG".to_string(), "info".to_string());
    env.insert(
        "GITHUB_TOKEN".to_string(),
        "ghp_0123456789abcdef0123456789abcdef0123".to_string(),
    );
    env.insert(
        "API_SECRET_KEY".to_string(),
        "super-secret-api-key".to_string(),
    );

    let mut file = LaunchConfigsFile::default();
    file.upsert(&LaunchConfig {
        name: "dev-stack".to_string(),
        description: "Backend + logs".to_string(),
        tabs: vec![LaunchTabSpec::single_pane(
            Some("Server".to_string()),
            LaunchPaneSpec {
                cwd: Some("/work/app".to_string()),
                profile: Some("zsh".to_string()),
                env,
                startup_commands: vec![
                    "curl -H \"Authorization: Bearer tok_secret_98765\" https://api.local"
                        .to_string(),
                ],
                ssh_target: None,
            },
        )],
    })
    .expect("upsert");
    LaunchConfigStore::in_config_dir(src_dir.path())
        .save(&file)
        .expect("save src");

    let repo_dir = src_dir.path().join(".pawsh");
    std::fs::create_dir_all(&repo_dir).expect("mkdir .pawsh");
    std::fs::write(
        repo_dir.join("workspace.toml"),
        "default_launch = \"SHOULD_NEVER_SYNC\"\n",
    )
    .expect("write repo workspace.toml");
    std::fs::write(
        src_dir.path().join("workspace_trust.json"),
        "{\"trusted\":[\"SHOULD_NEVER_SYNC\"]}",
    )
    .expect("write workspace_trust.json");

    let exported = export_launch_configs_scope(src_dir.path(), "2026-12-27T18:00:00Z".to_string())
        .expect("export lc");
    assert_eq!(exported.configs.len(), 1);
    let raw = serde_json::to_string(&exported).expect("ser");
    for forbidden in [
        "ghp_0123456789abcdef",
        "super-secret-api-key",
        "tok_secret_98765",
        "SHOULD_NEVER_SYNC",
    ] {
        assert!(
            !raw.contains(forbidden),
            "launch_configs leaked: {forbidden}"
        );
    }
    assert!(raw.contains("RUST_LOG"));

    let mut dst_file = LaunchConfigsFile::default();
    dst_file
        .upsert(&LaunchConfig {
            name: "local-only".to_string(),
            description: "Kept locally".to_string(),
            tabs: vec![LaunchTabSpec::default()],
        })
        .expect("upsert dst");
    LaunchConfigStore::in_config_dir(dst_dir.path())
        .save(&dst_file)
        .expect("save dst");
    let dst_trust = dst_dir.path().join("workspace_trust.json");
    std::fs::write(&dst_trust, "{\"local_trust\":true}").expect("write dst trust");

    let total_1 = merge_launch_configs_on_disk(dst_dir.path(), &exported).expect("apply 1");
    let total_2 = merge_launch_configs_on_disk(dst_dir.path(), &exported).expect("apply 2");
    assert_eq!(total_1, 2);
    assert_eq!(total_2, 2);
    assert_eq!(
        std::fs::read_to_string(&dst_trust).expect("read dst trust"),
        "{\"local_trust\":true}"
    );

    let bad_lc = LaunchConfigsScopePayload {
        schema_version: 999,
        exported_at: "2026-12-27T18:00:00Z".to_string(),
        configs: Vec::new(),
    };
    let _ = merge_launch_configs_on_disk(dst_dir.path(), &bad_lc).unwrap_err();
}

#[test]
fn runbooks_scope_roundtrips_via_decoupled_provider_and_rejects_corrupted() {
    let src = MockRunbooks::new(vec![("rb-deploy", "Deploy"), ("rb-rollback", "Rollback")]);
    let (exported, count) =
        export_runbooks_scope(Some(&src), None, "2026-12-27T18:00:00Z".to_string())
            .expect("export runbooks")
            .expect("runbooks present");
    assert_eq!(count, 2);

    let dst = MockRunbooks::new(vec![("rb-local", "Local")]);
    let (count_1, _) = import_runbooks_scope(&exported, Some(&dst), None).expect("merge 1");
    let (count_2, _) = import_runbooks_scope(&exported, Some(&dst), None).expect("merge 2");
    assert_eq!(count_1, 2);
    assert_eq!(count_2, 2);
    assert_eq!(dst.items.read().len(), 3);

    let bad_rb = RunbooksScopePayload {
        schema_version: 1,
        exported_at: "2026-12-27T18:00:00Z".to_string(),
        bundle_json: "{corrupted".to_string(),
    };
    let _ = import_runbooks_scope(&bad_rb, Some(&dst), None).unwrap_err();
}

#[tokio::test]
async fn export_personal_scopes_records_explicit_error_status_on_failure() {
    let dir = TempDirGuard::new("pawsh-p55-scope-err");
    let failing_runbooks = MockRunbooks {
        items: RwLock::new(BTreeMap::new()),
        fail_export: true,
    };
    let scopes = SyncScopes {
        runbooks: true,
        hosts: false,
        keybindings: false,
        launch_configs: false,
        history: false,
        ..SyncScopes::default()
    };
    let (err_msg, statuses) = export_personal_scopes(
        scopes,
        &toml::Table::new(),
        dir.path(),
        Some(&failing_runbooks),
        None,
        None,
        "2026-12-27T18:00:00Z",
    )
    .await
    .unwrap_err();
    assert!(err_msg.contains("simulated runbooks export failure"));
    assert!(matches!(
        statuses.get(&PersonalScopeId::Runbooks),
        Some(ScopeSyncStatus::Error { message }) if message.contains("simulated runbooks export failure")
    ));
}

#[tokio::test]
async fn first_pull_of_multi_epoch_team_vault_initializes_trusted_manifest_via_from_chain() {
    let sync_dir = TempDirGuard::new("pawsh-p55-multiepoch-sync");
    let peer_b_cfg_dir = TempDirGuard::new("pawsh-p55-multiepoch-peerb");
    let alice_store = InMemoryCredentialStore::new();
    let peer_b_store = Arc::new(InMemoryCredentialStore::new());
    let vault_id = "multi-epoch-vault";
    let team_pass = Zeroizing::new("Multi-Epoch-Team-Passphrase-2026!".to_string());

    // Alice creates epoch 1, advances to epoch 2 (Bob), epoch 3 (Carol), epoch 4 (Alice key rotation).
    let (alice_k1, mut alice_trusted) =
        bootstrap_team_owner_manifest(&alice_store, vault_id, "alice", "Alice Owner")
            .await
            .expect("bootstrap epoch 1");
    let root_pin = alice_k1.public_key_b64.clone();

    let bob_key = generate_and_store_signing_key(&alice_store, vault_id, "bob")
        .await
        .expect("bob key");
    let m2 = upsert_member_and_sign_manifest(
        &alice_store,
        &alice_trusted,
        "alice",
        &alice_k1.key_id,
        TeamMemberRecord {
            member_id: "bob".to_string(),
            display_name: "Bob Editor".to_string(),
            role: TeamMemberRole::Editor,
            public_keys: vec![MemberPublicKey {
                key_id: bob_key.key_id.clone(),
                public_key_b64: bob_key.public_key_b64.clone(),
                created_at: bob_key.created_at.clone(),
            }],
        },
    )
    .await
    .expect("epoch 2");
    alice_trusted
        .advance_with_verified(&[], m2)
        .expect("advance to epoch 2");

    let carol_key = generate_and_store_signing_key(&alice_store, vault_id, "carol")
        .await
        .expect("carol key");
    let m3 = upsert_member_and_sign_manifest(
        &alice_store,
        &alice_trusted,
        "alice",
        &alice_k1.key_id,
        TeamMemberRecord {
            member_id: "carol".to_string(),
            display_name: "Carol Viewer".to_string(),
            role: TeamMemberRole::Viewer,
            public_keys: vec![MemberPublicKey {
                key_id: carol_key.key_id.clone(),
                public_key_b64: carol_key.public_key_b64.clone(),
                created_at: carol_key.created_at.clone(),
            }],
        },
    )
    .await
    .expect("epoch 3");
    alice_trusted
        .advance_with_verified(&[], m3)
        .expect("advance to epoch 3");

    let rot = rotate_own_signing_key(
        &alice_store,
        &alice_trusted,
        "alice",
        &alice_k1.key_id,
        true,
    )
    .await
    .expect("epoch 4 rotation");
    alice_trusted
        .advance_with_verified(&[], rot.updated_manifest)
        .expect("advance to epoch 4");
    assert_eq!(alice_trusted.current.body.manifest_epoch, 4);

    // Direct `TrustedManifestState::from_chain` test at epoch 4 (> 1)!
    let fresh_state = TrustedManifestState::from_chain(
        &alice_trusted.chain,
        alice_trusted.current.clone(),
        vault_id,
        Some(&root_pin),
    )
    .expect("from_chain MUST accept multi-epoch first join");
    assert_eq!(fresh_state.current.body.manifest_epoch, 4);
    assert_eq!(
        fresh_state.pinned_root_owner_pubkey_b64.as_deref(),
        Some(root_pin.as_str())
    );

    // Alice pushes signed rev 1 at epoch 4 to shared LocalFolderProvider.
    let alice_cfg = CloudSyncConfig {
        provider: ProviderKind::LocalFolder,
        folder_path: sync_dir.path().to_string_lossy().into_owned(),
        folder_filename: DEFAULT_SYNC_FILENAME.to_string(),
        device_id: "alice-dev".to_string(),
        device_name: "Alice Mac".to_string(),
        ..CloudSyncConfig::default()
    };
    let team_cfg = TeamVaultConfig {
        vault_id: vault_id.to_string(),
        name: "SRE Multi-Epoch".to_string(),
        role: TeamVaultRole::ReadWrite,
        folder_override: None,
        cipher: VaultCipher::Aes256Gcm,
        ..TeamVaultConfig::default()
    };
    let provider =
        crate::providers::build_team_provider(&alice_cfg, &ProviderSecrets::default(), &team_cfg)
            .expect("provider");
    let push_res = execute_team_push(
        provider.as_ref(),
        TeamPushRequest {
            cfg: &alice_cfg,
            team: &team_cfg,
            team_passphrase: &team_pass,
            payload: &sample_team_payload(vault_id, "eu-multi-1"),
            signing: TeamPushSigningContext {
                credential_store: &alice_store,
                trusted_manifest: &alice_trusted,
                author_member_id: "alice",
                author_key_id: &rot.new_key.key_id,
            },
            force: false,
            kdf_params: team_cfg.kdf_profile.params(),
        },
    )
    .await
    .expect("alice push");
    assert!(matches!(push_res, TeamPushOutcome::Pushed { .. }));

    // Peer B (Carol) joins fresh with NO local manifest cache -> `run_signed_team_pull` MUST
    // initialize `TrustedManifestState` at epoch 4, persist it, and lock Carol's role to ReadOnly!
    let coord = Arc::new(CloudSyncCoordinator::default());
    let snap = Arc::new(MockSnapshotProvider::new(
        peer_b_cfg_dir.path().to_path_buf(),
        toml::Table::new(),
    ));
    {
        let mut st = coord.inner.write();
        st.active = true;
        st.runtime = Some(tokio::runtime::Handle::current());
        st.config_root = peer_b_cfg_dir.path().to_path_buf();
        st.snapshot_provider = Some(snap);
        st.credential_store = peer_b_store;
        st.config = CloudSyncConfig {
            provider: ProviderKind::LocalFolder,
            folder_path: sync_dir.path().to_string_lossy().into_owned(),
            folder_filename: DEFAULT_SYNC_FILENAME.to_string(),
            device_id: "carol-dev".to_string(),
            device_name: "Carol Laptop".to_string(),
            team_vaults: vec![TeamVaultConfig {
                vault_id: vault_id.to_string(),
                name: "SRE Multi-Epoch".to_string(),
                role: TeamVaultRole::ReadWrite, // intentionally spoofed; verified Viewer must clamp to ReadOnly!
                local_member_id: "carol".to_string(),
                folder_override: None,
                pinned_root_owner_pubkey_b64: Some(root_pin.clone()),
                ..TeamVaultConfig::default()
            }],
            ..CloudSyncConfig::default()
        };
        let cfg_snap = st.config.clone();
        st.inputs.sync_from_config(&cfg_snap);
        st.team_passphrases
            .insert(vault_id.to_string(), team_pass.clone());
    }

    let _ = run_signed_team_pull(&coord, vault_id.to_string());
    wait_until_idle(&coord).await;
    let st = coord.inner.read();
    assert!(
        matches!(st.status, SyncStatus::Synced { .. }),
        "first multi-epoch pull should succeed, got {:?}",
        st.status
    );
    let tv = st.config.find_team_vault(vault_id).expect("team vault");
    assert_eq!(tv.trusted_manifest_epoch, 4);
    assert_eq!(tv.verified_role, Some(TeamMemberRole::Viewer));
    assert_eq!(tv.role, TeamVaultRole::ReadOnly);
    assert!(st.team_manifests.contains_key(vault_id));
    drop(st);

    // Persisted manifest cache must reload cleanly via `load_checked`!
    let cache_path = team_manifest_cache_path(peer_b_cfg_dir.path(), vault_id);
    let reloaded = TrustedManifestState::load_checked(&cache_path, vault_id, Some(&root_pin))
        .expect("reload persisted multi-epoch manifest")
        .expect("cache exists");
    assert_eq!(reloaded.current.body.manifest_epoch, 4);
}

#[tokio::test]
async fn manifest_cache_compaction_past_64_epochs_persists_and_reloads_cleanly() {
    let dir = TempDirGuard::new("pawsh-p55-compact-64");
    let store = InMemoryCredentialStore::new();
    let vault_id = "compact-vault";

    let (alice_key, mut trusted) =
        bootstrap_team_owner_manifest(&store, vault_id, "alice", "Alice Owner")
            .await
            .expect("bootstrap epoch 1");
    let root_pin = alice_key.public_key_b64.clone();
    let bob_key = generate_and_store_signing_key(&store, vault_id, "bob")
        .await
        .expect("bob key");

    let target_epoch = (MAX_MANIFEST_CHAIN_LEN as u64) + 4; // 68 > 64!
    for idx in 2..=target_epoch {
        let next = upsert_member_and_sign_manifest(
            &store,
            &trusted,
            "alice",
            &alice_key.key_id,
            TeamMemberRecord {
                member_id: "bob".to_string(),
                display_name: format!("Bob Rev {idx}"),
                role: TeamMemberRole::Editor,
                public_keys: vec![MemberPublicKey {
                    key_id: bob_key.key_id.clone(),
                    public_key_b64: bob_key.public_key_b64.clone(),
                    created_at: bob_key.created_at.clone(),
                }],
            },
        )
        .await
        .expect("advance manifest");
        trusted
            .advance_with_verified(&[], next)
            .expect("advance trusted state");
    }

    assert_eq!(trusted.current.body.manifest_epoch, target_epoch);
    assert_eq!(trusted.chain.len(), MAX_MANIFEST_CHAIN_LEN);
    assert!(
        trusted.checkpoint_anchor.is_some(),
        "compaction beyond 64 epochs MUST retain checkpoint_anchor"
    );

    let cache_path = team_manifest_cache_path(dir.path(), vault_id);
    trusted.save_to_disk(&cache_path).expect("save compacted");
    let reloaded = TrustedManifestState::load_checked(&cache_path, vault_id, Some(&root_pin))
        .expect("load_checked MUST succeed past 64 epochs")
        .expect("cache present");
    assert_eq!(reloaded.current.body.manifest_epoch, target_epoch);
    assert!(reloaded.checkpoint_anchor.is_some());

    // Tampering `checkpoint_anchor` signature MUST be rejected by `load_checked`!
    let mut tampered = reloaded;
    if let Some(ref mut anchor) = tampered.checkpoint_anchor {
        anchor.signature_b64 = "AAAA".to_string();
    }
    tampered.save_to_disk(&cache_path).expect("save tampered");
    let _ = TrustedManifestState::load_checked(&cache_path, vault_id, Some(&root_pin)).unwrap_err();
}

#[tokio::test]
async fn corrupted_local_manifest_cache_fails_explicitly_on_signed_pull_and_push_without_autobootstrap()
 {
    let sync_dir = TempDirGuard::new("pawsh-p55-corrupt-sync");
    let cfg_dir = TempDirGuard::new("pawsh-p55-corrupt-cfg");
    let vault_id = "corrupt-vault";
    let team_pass = Zeroizing::new("Corrupt-Cache-Passphrase-2026!".to_string());

    // Write deliberately corrupted JSON into `team-manifest-<vault_id>.json`.
    let cache_path = team_manifest_cache_path(cfg_dir.path(), vault_id);
    std::fs::create_dir_all(cache_path.parent().expect("parent")).expect("mkdir");
    let corrupted_bytes = b"{not-valid-json-manifest!!!";
    std::fs::write(&cache_path, corrupted_bytes).expect("write corrupted manifest");

    let build_coord = |trusted_epoch: u64, pinned: Option<String>| {
        let coord = Arc::new(CloudSyncCoordinator::default());
        let snap = Arc::new(MockSnapshotProvider::new(
            cfg_dir.path().to_path_buf(),
            toml::Table::new(),
        ));
        let mut st = coord.inner.write();
        st.active = true;
        st.runtime = Some(tokio::runtime::Handle::current());
        st.config_root = cfg_dir.path().to_path_buf();
        st.snapshot_provider = Some(snap);
        st.credential_store = Arc::new(InMemoryCredentialStore::new());
        st.config = CloudSyncConfig {
            provider: ProviderKind::LocalFolder,
            folder_path: sync_dir.path().to_string_lossy().into_owned(),
            folder_filename: DEFAULT_SYNC_FILENAME.to_string(),
            device_id: "ops-dev".to_string(),
            device_name: "Ops".to_string(),
            team_vaults: vec![TeamVaultConfig {
                vault_id: vault_id.to_string(),
                name: "Corrupt Vault".to_string(),
                role: TeamVaultRole::ReadWrite,
                local_member_id: "alice".to_string(),
                trusted_manifest_epoch: trusted_epoch,
                pinned_root_owner_pubkey_b64: pinned,
                ..TeamVaultConfig::default()
            }],
            ..CloudSyncConfig::default()
        };
        let cfg_snap = st.config.clone();
        st.inputs.sync_from_config(&cfg_snap);
        st.team_passphrases
            .insert(vault_id.to_string(), team_pass.clone());
        drop(st);
        coord
    };

    // 1. `run_signed_team_pull` MUST fail explicitly (never swallow load error as None!).
    let coord_pull = build_coord(2, None);
    let _ = run_signed_team_pull(&coord_pull, vault_id.to_string());
    wait_until_idle(&coord_pull).await;
    assert!(
        matches!(coord_pull.inner.read().status, SyncStatus::Error(ref msg) if msg.contains("manifest")),
        "corrupted local manifest cache MUST fail pull explicitly with manifest error, got {:?}",
        coord_pull.inner.read().status
    );

    // 2. `run_signed_team_push` MUST fail explicitly and NEVER overwrite cache or auto-bootstrap!
    let coord_push = build_coord(0, None);
    let _ = run_signed_team_push(&coord_push, vault_id.to_string(), false);
    wait_until_idle(&coord_push).await;
    assert!(
        matches!(coord_push.inner.read().status, SyncStatus::Error(ref msg) if msg.contains("manifest")),
        "corrupted local manifest cache MUST fail push explicitly with manifest error, got {:?}",
        coord_push.inner.read().status
    );
    assert_eq!(
        std::fs::read(&cache_path).expect("read cache"),
        corrupted_bytes,
        "corrupted manifest file MUST not be clobbered by auto-bootstrap"
    );

    // 3. Even if cache file is deleted on disk, `trusted_manifest_epoch > 0` MUST block auto-bootstrap!
    std::fs::remove_file(&cache_path).expect("remove cache");
    let coord_missing = build_coord(3, Some("pinned-root-pubkey".to_string()));
    let _ = run_signed_team_push(&coord_missing, vault_id.to_string(), false);
    wait_until_idle(&coord_missing).await;
    let st = coord_missing.inner.read();
    assert!(
        matches!(st.status, SyncStatus::Error(ref msg) if msg.contains("Refusing to auto-bootstrap")),
        "missing cache with trusted_manifest_epoch > 0 MUST refuse auto-bootstrap, got {:?}",
        st.status
    );
}

#[test]
fn team_switch_role_refuses_promoting_cryptographically_verified_viewer_to_read_write() {
    let coord = Arc::new(CloudSyncCoordinator::default());
    let vault_id = "viewer-vault";
    {
        let mut st = coord.inner.write();
        st.active = true;
        st.config.team_vaults.push(TeamVaultConfig {
            vault_id: vault_id.to_string(),
            name: "Viewer Team".to_string(),
            role: TeamVaultRole::ReadOnly,
            verified_role: Some(TeamMemberRole::Viewer),
            ..TeamVaultConfig::default()
        });
        st.team_synced_items.insert(
            vault_id.to_string(),
            vec![TeamSyncedItemRecord {
                vault_id: vault_id.to_string(),
                team_name: "Viewer Team".to_string(),
                item_kind: "shared_host".to_string(),
                item_id: "h1".to_string(),
                label: "Prod DB".to_string(),
                env_tag: None,
                read_only: true,
            }],
        );
    }

    let ui = CloudSyncUiPlugin::new(Arc::clone(&coord));
    let _ = ui.process_message(CloudSyncMessage::TeamSwitchRole {
        vault_id: vault_id.to_string(),
        role: TeamVaultRole::ReadWrite,
    });

    let st = coord.inner.read();
    let tv = st.config.find_team_vault(vault_id).expect("team vault");
    assert_eq!(tv.role, TeamVaultRole::ReadOnly);
    assert!(st.team_synced_items[vault_id][0].read_only);
    assert!(matches!(st.status, SyncStatus::Error(_)));
}

#[tokio::test]
async fn audit_filter_categories_ui_focus_and_on_config_changed_auto_sync_cancel_work() {
    // 1. `TeamAuditFilterCategory::Keys` matches BOTH `KeyRotated` and `KeyRevoked`;
    //    `Manifest` matches `ManifestUpdate`, `MemberAdded`, and `RoleChanged`.
    let mut store = TeamAuditStore::new("cat-vault", MAX_TEAM_AUDIT_ENTRIES);
    for (idx, action) in [
        TeamAuditAction::Push,
        TeamAuditAction::ManifestUpdate,
        TeamAuditAction::MemberAdded,
        TeamAuditAction::RoleChanged,
        TeamAuditAction::KeyRotated,
        TeamAuditAction::KeyRevoked,
        TeamAuditAction::RejectedVerification,
    ]
    .into_iter()
    .enumerate()
    {
        store.append_entry(
            NewAuditEvent {
                action,
                actor_member_id: "alice".to_string(),
                actor_key_id: "k1".to_string(),
                target_member_id: None,
                target_key_id: None,
                revision: Some(idx as u64),
                manifest_epoch: Some(1),
                detail: format!("event-{idx}"),
            },
            None,
        );
    }
    let report = store.verify_chain(None);

    let keys_hits = store.filtered_entries(
        &TeamAuditFilter {
            query: String::new(),
            category: TeamAuditFilterCategory::Keys,
        },
        &report,
    );
    assert_eq!(keys_hits.len(), 2);
    assert!(
        keys_hits
            .iter()
            .any(|(e, _)| e.action == TeamAuditAction::KeyRotated)
    );
    assert!(
        keys_hits
            .iter()
            .any(|(e, _)| e.action == TeamAuditAction::KeyRevoked)
    );

    let manifest_hits = store.filtered_entries(
        &TeamAuditFilter {
            query: String::new(),
            category: TeamAuditFilterCategory::Manifest,
        },
        &report,
    );
    assert_eq!(manifest_hits.len(), 3);

    // 2. `OpenTeamSecurity` redirects focus to `TeamAuditSearch` (preventing hidden settings input leak),
    //    and `CloseTeamSecurity` clears `active_team_security_vault_id`.
    let sync_dir = TempDirGuard::new("pawsh-p55-cancel-sync");
    let cfg_dir = TempDirGuard::new("pawsh-p55-cancel-cfg");
    let coord = Arc::new(CloudSyncCoordinator::default());
    {
        let mut st = coord.inner.write();
        st.active = true;
        st.runtime = Some(tokio::runtime::Handle::current());
        st.config_root = cfg_dir.path().to_path_buf();
        st.snapshot_provider = Some(Arc::new(MockSnapshotProvider::new(
            cfg_dir.path().to_path_buf(),
            toml::Table::new(),
        )));
        st.passphrase = Some(Zeroizing::new("Cancel-Config-Passphrase-2026!".to_string()));
        st.config = CloudSyncConfig {
            provider: ProviderKind::LocalFolder,
            folder_path: sync_dir.path().to_string_lossy().into_owned(),
            folder_filename: DEFAULT_SYNC_FILENAME.to_string(),
            auto_sync: true,
            team_vaults: vec![TeamVaultConfig {
                vault_id: "sre".to_string(),
                name: "SRE".to_string(),
                ..TeamVaultConfig::default()
            }],
            ..CloudSyncConfig::default()
        };
        st.inputs.focused = Some(CloudSyncInputFocus::Passphrase);
    }
    let ui = CloudSyncUiPlugin::new(Arc::clone(&coord));
    let _ = ui.process_message(CloudSyncMessage::OpenTeamSecurity("sre".to_string()));
    assert_eq!(
        coord.inner.read().inputs.focused,
        Some(CloudSyncInputFocus::TeamAuditSearch)
    );
    assert_eq!(
        coord.inner.read().active_team_security_vault_id.as_deref(),
        Some("sre")
    );
    let _ = ui.process_message(CloudSyncMessage::CloseTeamSecurity);
    assert!(coord.inner.read().active_team_security_vault_id.is_none());

    // 3. `on_config_changed` with `auto_sync = false` MUST cancel any pending debounced push!
    coord.schedule_auto_sync_with_delay(Duration::from_millis(120));
    let mut plugin = CloudSyncPlugin {
        coordinator: Arc::clone(&coord),
    };
    let mut disabled_cfg = coord.inner.read().config.clone();
    disabled_cfg.auto_sync = false;
    plugin.on_config_changed(&disabled_cfg.to_toml());

    tokio::time::sleep(Duration::from_millis(240)).await;
    let provider = LocalFolderProvider::new(
        sync_dir.path().to_string_lossy().as_ref(),
        DEFAULT_SYNC_FILENAME,
    )
    .expect("provider");
    assert!(
        crate::providers::SyncProvider::fetch_envelope(&provider)
            .await
            .expect("fetch")
            .is_none(),
        "on_config_changed(auto_sync = false) MUST cancel pending debounced push"
    );
}
