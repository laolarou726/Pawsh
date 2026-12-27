//! Comprehensive P5.5 Cloud Sync 2.0 integration & cryptographic security tests:
//! - All 5 personal encrypted scopes (`hosts`, `keybindings`, `launch_configs`, `runbooks`,
//!   `history`): encrypted round-trip, zero secret leakage, idempotent merge, explicit
//!   corrupted-payload rejection, and `hosts` toggle isolation.
//! - Debounced auto-sync coalescing & zero-wakeup verification when disabled/locked/unconfigured.
//! - Shared Team Vault Ed25519 hardening: Owner/Admin/Editor pushes, Viewer cryptographic
//!   rejection (even with spoofed client flag or forged raw envelope), tampering rejection,
//!   revoked key rejection, manifest rollback/equivocation rejection, Admin privilege-escalation
//!   rejection, end-to-end key rotation, encryption-key rotation warning, and tamper-evident
//!   hash-chained audit trail verification.

use crate::config::{
    CloudSyncConfig, DEFAULT_SYNC_FILENAME, ProviderKind, SyncScopes, TeamMemberRole,
    TeamVaultConfig, TeamVaultRole,
};
use crate::crypto::{
    KDF_ARGON2ID, KdfParams, PERSONAL_NAMESPACE, PERSONAL_VAULT_ID, VaultAadContext, VaultCipher,
    derive_vault_master_kek, encrypt_vault_envelope_with_kdf, encrypt_vault_envelope_with_kek,
};
use crate::payload::{export_payload, merge_payload_into_config};
use crate::personal_scopes::{
    PersonalScopeId, SCOPE_HOSTS, SCOPE_KEYBINDINGS, SCOPE_LAUNCH_CONFIGS, SCOPE_RUNBOOKS,
    ScopeSyncStatus,
};
use crate::providers::SyncProvider;
use crate::providers::folder::LocalFolderProvider;
use crate::state::{
    CloudSyncCoordinator, PullOutcome, PushOutcome, execute_pull_full, execute_push_full,
};
use crate::team::{
    TeamPullRequest, TeamPullVerifyContext, TeamPushRequest, TeamPushSigningContext, TeamSyncError,
    TeamVaultPayload, execute_team_pull, execute_team_push, team_namespace,
};
use crate::team_audit::{
    AuditSignatureStatus, MAX_TEAM_AUDIT_ENTRIES, NewAuditEvent, TeamAuditAction, TeamAuditFilter,
    TeamAuditFilterCategory, TeamAuditStore, team_audit_file_path,
};
use crate::team_crypto::{
    MemberPublicKey, SIGNED_TEAM_ENVELOPE_FORMAT, SIGNED_TEAM_ENVELOPE_VERSION,
    SignedTeamPushEnvelope, SignedTeamPushMetadata, TeamCryptoError, TeamMemberRecord,
    bootstrap_team_owner_manifest, canonical_encrypted_envelope_sha256,
    delete_signing_key_from_keychain, generate_and_store_signing_key, revoke_member_keys,
    rotate_own_signing_key, sign_bytes_with_keychain_key, sign_manifest_body,
    sign_team_push_envelope, signing_key_credential_key, upsert_member_and_sign_manifest,
    verify_manifest_transition, verify_signed_team_push,
};
use crate::vault::{
    EncryptedVaultBundle, SCOPE_HISTORY, VAULT_BUNDLE_FORMAT, VAULT_BUNDLE_VERSION,
    open_vault_bundle,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use parking_lot::RwLock;
use pawsh_config::{
    LaunchConfig, LaunchConfigStore, LaunchConfigsFile, LaunchPaneSpec, LaunchTabSpec,
};
use pawsh_core::{HistoryPrivacyPolicy, HistoryService, HistoryServiceConfig, NewHistoryEntry};
use pawsh_plugin_api::{RunbooksSyncProvider, SettingsSnapshotProvider};
use pawsh_ssh::credentials::{CredentialReadOptions, CredentialStore, InMemoryCredentialStore};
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
    fn set_table(&self, table: toml::Table) {
        *self.table.write() = table;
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

struct MockRunbooksProvider {
    items: RwLock<BTreeMap<String, JsonValue>>,
}
impl MockRunbooksProvider {
    fn new(initial: Vec<(&str, &str)>) -> Self {
        let mut map = BTreeMap::new();
        for (id, title) in initial {
            map.insert(
                id.to_string(),
                json!({ "id": id, "title": title, "steps": [{ "command": format!("echo {id}") }] }),
            );
        }
        Self {
            items: RwLock::new(map),
        }
    }
    fn ids(&self) -> Vec<String> {
        self.items.read().keys().cloned().collect()
    }
}
impl RunbooksSyncProvider for MockRunbooksProvider {
    fn export_runbooks_json(&self) -> Result<Vec<u8>, String> {
        let vals: Vec<JsonValue> = self.items.read().values().cloned().collect();
        serde_json::to_vec(&json!({ "schema_version": 1, "runbooks": vals }))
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

fn read_all_files_concat(dir: &Path) -> String {
    let mut out = String::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            out.push_str(&read_all_files_concat(&p));
        } else if let Ok(text) = std::fs::read_to_string(&p) {
            out.push_str(&text);
            out.push('\n');
        }
    }
    out
}

fn make_folder_provider(sync_dir: &Path) -> LocalFolderProvider {
    LocalFolderProvider::new(sync_dir.to_string_lossy().as_ref(), DEFAULT_SYNC_FILENAME)
        .expect("create LocalFolderProvider")
}

fn personal_v2_scopes() -> SyncScopes {
    SyncScopes {
        core_terminal: false,
        appearance: false,
        plugins: false,
        hosts: true,
        keybindings: true,
        launch_configs: true,
        runbooks: true,
        history: true,
        ..SyncScopes::default()
    }
}

fn make_base_config(sync_dir: &Path, device_id: &str) -> CloudSyncConfig {
    CloudSyncConfig {
        provider: ProviderKind::LocalFolder,
        folder_path: sync_dir.to_string_lossy().into_owned(),
        folder_filename: DEFAULT_SYNC_FILENAME.to_string(),
        device_id: device_id.to_string(),
        device_name: format!("Test-{device_id}"),
        scopes: personal_v2_scopes(),
        ..CloudSyncConfig::default()
    }
}

#[tokio::test]
async fn all_five_personal_scopes_encrypted_round_trip_zero_secret_leakage_and_idempotent_merge() {
    let sync_dir = TempDirGuard::new("pawsh-p55-sync");
    let dev_a = TempDirGuard::new("pawsh-p55-deva");
    let dev_b = TempDirGuard::new("pawsh-p55-devb");

    let provider = make_folder_provider(sync_dir.path());
    let pass = Zeroizing::new("Correct-Horse-Battery-Staple-2026!".to_string());

    // Device A: populate all 5 personal scopes + forbidden secrets & repo workspace files.
    let dev_a_table: toml::Table = toml::from_str(
        r#"
[keybindings]
"terminal.copy" = ["cmd-shift-c"]
"app.new_tab" = ["cmd-t"]

[plugins.settings."pawsh.ssh"]
[[plugins.settings."pawsh.ssh".hosts]]
id = "prod-eu-db-1"
name = "Prod EU DB 1"
host = "10.42.0.10"
port = 2222
username = "sre"
group = "Prod/EU/DB"
password = "SUPER-SECRET-SSH-PASSWORD"
passphrase = "SUPER-SECRET-KEY-PASSPHRASE"
private_key = "-----BEGIN OPENSSH PRIVATE KEY-----FAKE-----END OPENSSH PRIVATE KEY-----"
totp_secret = "JBSWY3DPEHPK3PXP"
set_env = [["AWS_SECRET_ACCESS_KEY", "AKIAIOSFODNN7EXAMPLE"], ["SAFE_FLAG", "enabled"]]

[plugins.settings."pawsh.ssh".hosts.totp]
enabled = true
issuer = "CorpSSO"
account = "sre@corp"
secret_base32 = "JBSWY3DPEHPK3PXP"
auto_fill = true
"#,
    )
    .expect("parse dev_a config");

    let mut lc_env = BTreeMap::new();
    lc_env.insert("RUST_LOG".to_string(), "info".to_string());
    lc_env.insert(
        "GITHUB_TOKEN".to_string(),
        "ghp_1234567890abcdef1234567890abcdef1234".to_string(),
    );
    lc_env.insert(
        "CUSTOM_API_KEY".to_string(),
        "sk-super-secret-value".to_string(),
    );
    let mut lc_file_a = LaunchConfigsFile::default();
    lc_file_a
        .upsert(&LaunchConfig {
            name: "sre-war-room".to_string(),
            description: "Primary SRE workspace".to_string(),
            tabs: vec![LaunchTabSpec::single_pane(
                Some("API".to_string()),
                LaunchPaneSpec {
                    cwd: Some("/srv/api".to_string()),
                    profile: Some("zsh".to_string()),
                    env: lc_env,
                    startup_commands: vec![
                        "curl -H \"Authorization: Bearer tok_live_secret999\" https://api.internal"
                            .to_string(),
                    ],
                    ssh_target: None,
                },
            )],
        })
        .expect("upsert dev_a launch config");
    LaunchConfigStore::in_config_dir(dev_a.path())
        .save(&lc_file_a)
        .expect("save dev_a launch_configs.toml");

    // Plant forbidden repo-local `.pawsh/workspace.toml` and `workspace_trust.json` on Dev A!
    let repo_pawsh_dir = dev_a.path().join(".pawsh");
    std::fs::create_dir_all(&repo_pawsh_dir).expect("create .pawsh");
    std::fs::write(
        repo_pawsh_dir.join("workspace.toml"),
        "default_launch = \"FORBIDDEN_REPO_WORKSPACE\"\n",
    )
    .expect("write repo workspace.toml");
    std::fs::write(
        dev_a.path().join("workspace_trust.json"),
        "{\"trusted\":\"FORBIDDEN_TRUST_SENTINEL_A\"}\n",
    )
    .expect("write dev_a workspace_trust.json");

    let runbooks_a = MockRunbooksProvider::new(vec![
        ("rb-failover", "EU DB Failover"),
        ("rb-drain", "Drain Node"),
    ]);

    let rt = tokio::runtime::Handle::current();
    let make_hist = |root: &Path| {
        let mut hcfg = HistoryServiceConfig::new(
            root.join("history.redb"),
            1_000,
            HistoryPrivacyPolicy::default(),
        );
        hcfg.import_shell_history_on_first_run = false;
        HistoryService::start(hcfg, &rt)
    };
    let hist_a = make_hist(dev_a.path());
    hist_a.wait_ready().await;
    assert!(hist_a.record_async(NewHistoryEntry::new(
        "kubectl get pods -n prod",
        "/srv/api",
        "dev-a",
        "zsh",
        Some(0),
        Some(12),
        1_735_000_001_000,
    )));
    assert!(hist_a.record_async(NewHistoryEntry::new(
        "curl -H \"Authorization: Bearer hist_secret_xyz123\" https://ops.local",
        "/srv/api",
        "dev-a",
        "zsh",
        Some(0),
        Some(15),
        1_735_000_002_000,
    )));
    tokio::time::sleep(Duration::from_millis(80)).await;

    let snap_a = MockSnapshotProvider::new(dev_a.path().to_path_buf(), dev_a_table);
    let cfg_a = make_base_config(sync_dir.path(), "dev-a");

    let push_res = execute_push_full(
        &provider,
        &cfg_a,
        &pass,
        &snap_a,
        None,
        Some(&runbooks_a),
        Some(&hist_a),
        None,
        None,
        None,
        false,
        KdfParams::TEST_FAST,
        false,
    )
    .await;
    match push_res {
        PushOutcome::Pushed {
            revision,
            scope_statuses,
            ..
        } => {
            assert_eq!(revision, 1);
            for scope in PersonalScopeId::ALL {
                assert!(
                    matches!(
                        scope_statuses.get(&scope),
                        Some(ScopeSyncStatus::Synced { .. })
                    ),
                    "scope {scope:?} should report Synced after push, got {:?}",
                    scope_statuses.get(&scope)
                );
            }
        }
        PushOutcome::Conflict { .. } => panic!("unexpected Conflict"),
        PushOutcome::ScopeError { message, .. } => panic!("unexpected ScopeError: {message}"),
        PushOutcome::Error(err) => panic!("unexpected PushOutcome::Error: {err}"),
    }

    // Verify ZERO plaintext leakage on disk in remote sync folder!
    let raw_remote = read_all_files_concat(sync_dir.path());
    for forbidden in [
        "Prod EU DB 1",
        "Prod/EU/DB",
        "cmd-shift-c",
        "sre-war-room",
        "EU DB Failover",
        "kubectl get pods",
        "SUPER-SECRET-SSH-PASSWORD",
        "SUPER-SECRET-KEY-PASSPHRASE",
        "OPENSSH PRIVATE KEY",
        "JBSWY3DPEHPK3PXP",
        "AKIAIOSFODNN7EXAMPLE",
        "ghp_1234567890abcdef1234567890abcdef1234",
        "sk-super-secret-value",
        "tok_live_secret999",
        "hist_secret_xyz123",
        "FORBIDDEN_REPO_WORKSPACE",
        "FORBIDDEN_TRUST_SENTINEL_A",
    ] {
        assert!(
            !raw_remote.contains(forbidden),
            "plaintext or secret leaked into encrypted remote bundle: {forbidden}"
        );
    }

    // Verify all 5 scopes are present as separate encrypted envelopes in the bundle.
    let fetched = provider
        .fetch_envelope()
        .await
        .expect("fetch bundle")
        .expect("bundle exists");
    let bundle: EncryptedVaultBundle =
        serde_json::from_slice(&fetched.envelope_json).expect("valid v2 bundle");
    for scope_key in [
        SCOPE_HOSTS,
        SCOPE_KEYBINDINGS,
        SCOPE_LAUNCH_CONFIGS,
        SCOPE_RUNBOOKS,
        SCOPE_HISTORY,
    ] {
        assert!(
            bundle.encrypted_scopes.contains_key(scope_key),
            "expected encrypted scope envelope '{scope_key}' in bundle"
        );
    }

    // Device B: seed local-only items in all 5 scopes + local `workspace_trust.json`.
    let dev_b_table: toml::Table = toml::from_str(
        r#"
[keybindings]
"pane.split_right" = ["cmd-d"]

[plugins.settings."pawsh.ssh"]
[[plugins.settings."pawsh.ssh".hosts]]
id = "local-dev-box"
name = "Local Dev Box"
host = "127.0.0.1"
port = 22
username = "dev"
folder = "Local"
"#,
    )
    .expect("parse dev_b config");

    let mut lc_file_b = LaunchConfigsFile::default();
    lc_file_b
        .upsert(&LaunchConfig {
            name: "local-only-layout".to_string(),
            description: "Local workspace".to_string(),
            tabs: vec![LaunchTabSpec::default()],
        })
        .expect("upsert dev_b launch config");
    LaunchConfigStore::in_config_dir(dev_b.path())
        .save(&lc_file_b)
        .expect("save dev_b launch_configs.toml");

    let trust_path_b = dev_b.path().join("workspace_trust.json");
    let original_trust_b = "{\"trusted\":\"LOCAL_TRUST_B_MUST_STAY_INTACT\"}\n";
    std::fs::write(&trust_path_b, original_trust_b).expect("write dev_b trust");

    let runbooks_b = MockRunbooksProvider::new(vec![("rb-local", "Local Runbook")]);
    let hist_b = make_hist(dev_b.path());
    hist_b.wait_ready().await;
    assert!(hist_b.record_async(NewHistoryEntry::new(
        "cargo test --workspace",
        "/work",
        "dev-b",
        "zsh",
        Some(0),
        Some(5),
        1_735_000_003_000,
    )));
    tokio::time::sleep(Duration::from_millis(80)).await;

    let snap_b = MockSnapshotProvider::new(dev_b.path().to_path_buf(), dev_b_table);
    let cfg_b = make_base_config(sync_dir.path(), "dev-b");

    // PULL #1 onto Device B!
    let pull1 = execute_pull_full(
        &provider,
        &cfg_b,
        &pass,
        &snap_b,
        None,
        Some(&runbooks_b),
        Some(&hist_b),
        None,
        None,
        false,
    )
    .await;
    let merged_table_1 = match pull1 {
        PullOutcome::Pulled {
            merged_config,
            scope_statuses,
            ..
        } => {
            for scope in PersonalScopeId::ALL {
                assert!(
                    matches!(
                        scope_statuses.get(&scope),
                        Some(ScopeSyncStatus::Synced { .. })
                    ),
                    "scope {scope:?} should report Synced after pull, got {:?}",
                    scope_statuses.get(&scope)
                );
            }
            merged_config
        }
        PullOutcome::Empty => panic!("unexpected PullOutcome::Empty"),
        PullOutcome::ScopeError { message, .. } => panic!("unexpected ScopeError: {message}"),
        PullOutcome::Error(err) => panic!("unexpected PullOutcome::Error: {err}"),
    };

    // Inspect merged hosts: preserves local + synced nested folder + TOTP metadata, ZERO secrets!
    let merged_hosts = merged_table_1["plugins"]["settings"]["pawsh.ssh"]["hosts"]
        .as_array()
        .expect("merged hosts array");
    assert_eq!(merged_hosts.len(), 2);
    let synced_host = merged_hosts
        .iter()
        .find(|h| h.get("id").and_then(toml::Value::as_str) == Some("prod-eu-db-1"))
        .expect("prod-eu-db-1 merged");
    assert_eq!(
        synced_host.get("group").and_then(toml::Value::as_str),
        Some("Prod/EU/DB")
    );
    assert_eq!(
        synced_host
            .get("totp")
            .and_then(|t| t.get("enabled"))
            .and_then(toml::Value::as_bool),
        Some(true)
    );
    assert_eq!(
        synced_host
            .get("totp")
            .and_then(|t| t.get("issuer"))
            .and_then(toml::Value::as_str),
        Some("CorpSSO")
    );
    let host_toml_str = toml::to_string(synced_host).expect("serialize host");
    for secret in [
        "SUPER-SECRET-SSH-PASSWORD",
        "SUPER-SECRET-KEY-PASSPHRASE",
        "OPENSSH PRIVATE KEY",
        "JBSWY3DPEHPK3PXP",
        "AKIAIOSFODNN7EXAMPLE",
    ] {
        assert!(
            !host_toml_str.contains(secret),
            "host secret leaked after decrypt/merge: {secret}"
        );
    }

    // Inspect merged keybindings: both remote and local-only keys present.
    let kb_tbl = merged_table_1["keybindings"]
        .as_table()
        .expect("merged keybindings");
    assert!(kb_tbl.contains_key("terminal.copy"));
    assert!(kb_tbl.contains_key("pane.split_right"));

    // Inspect merged launch_configs.toml: preserves local + synced, secrets redacted,
    // workspace_trust.json untouched!
    let lc_store_b = LaunchConfigStore::in_config_dir(dev_b.path());
    let lc_after_1 = lc_store_b.load().expect("load merged launch_configs.toml");
    assert_eq!(lc_after_1.configs.len(), 2);
    let synced_lc = lc_after_1
        .find("sre-war-room")
        .expect("sre-war-room merged");
    let lc_toml_raw = toml::to_string(&lc_after_1).expect("serialize launch configs");
    for secret in [
        "ghp_1234567890abcdef1234567890abcdef1234",
        "sk-super-secret-value",
        "tok_live_secret999",
    ] {
        assert!(
            !lc_toml_raw.contains(secret),
            "launch_configs secret leaked: {secret}"
        );
    }
    let mut saw_rust_log = false;
    synced_lc.visit_panes(|pane| {
        if pane.env.get("RUST_LOG").map(String::as_str) == Some("info") {
            saw_rust_log = true;
        }
    });
    assert!(saw_rust_log, "non-secret RUST_LOG env var preserved");
    assert_eq!(
        std::fs::read_to_string(&trust_path_b).expect("read dev_b trust"),
        original_trust_b,
        "workspace_trust.json MUST never be overwritten by Cloud Sync!"
    );

    assert_eq!(
        runbooks_b.ids(),
        vec!["rb-drain", "rb-failover", "rb-local"]
    );

    tokio::time::sleep(Duration::from_millis(80)).await;
    let hist_records_1 = hist_b.recent_records(50);
    assert!(
        hist_records_1
            .iter()
            .any(|r| r.command.contains("kubectl get pods"))
    );
    assert!(
        hist_records_1
            .iter()
            .any(|r| r.command.contains("cargo test --workspace"))
    );
    assert!(
        hist_records_1
            .iter()
            .all(|r| !r.command.contains("hist_secret_xyz123")),
        "history secret must be redacted!"
    );
    let hist_count_1 = hist_records_1.len();

    // PULL #2 (idempotency check): repeat pull onto updated Device B -> zero duplicates!
    snap_b.set_table(merged_table_1);
    let pull2 = execute_pull_full(
        &provider,
        &cfg_b,
        &pass,
        &snap_b,
        None,
        Some(&runbooks_b),
        Some(&hist_b),
        None,
        None,
        false,
    )
    .await;
    let merged_table_2 = match pull2 {
        PullOutcome::Pulled { merged_config, .. } => merged_config,
        PullOutcome::Empty => panic!("unexpected Empty on second pull"),
        PullOutcome::ScopeError { message, .. } => {
            panic!("unexpected ScopeError on second pull: {message}")
        }
        PullOutcome::Error(err) => panic!("unexpected Error on second pull: {err}"),
    };
    assert_eq!(
        merged_table_2["plugins"]["settings"]["pawsh.ssh"]["hosts"]
            .as_array()
            .expect("hosts after second pull")
            .len(),
        2
    );
    assert_eq!(lc_store_b.load().expect("reload lc").configs.len(), 2);
    assert_eq!(runbooks_b.ids().len(), 3);
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(hist_b.recent_records(50).len(), hist_count_1);
}

#[tokio::test]
async fn corrupted_payload_rejected_explicitly_for_every_personal_scope() {
    let pass = Zeroizing::new("Strong-Passphrase-2026!".to_string());
    let salt = [7u8; 16];
    let kek = derive_vault_master_kek(&pass, &salt, KdfParams::TEST_FAST).expect("derive kek");

    let make_corrupted_bundle = |scope_name: &str, bad_plaintext: &[u8]| -> EncryptedVaultBundle {
        let env = encrypt_vault_envelope_with_kek(
            bad_plaintext,
            &kek,
            &salt,
            KdfParams::TEST_FAST,
            VaultAadContext {
                vault_id: PERSONAL_VAULT_ID.to_string(),
                namespace: PERSONAL_NAMESPACE.to_string(),
                scope: scope_name.to_string(),
                schema_version: 2,
                revision_id: "rev-corrupt".to_string(),
                revision: 1,
                device_id: "dev-corrupt".to_string(),
                device_name: "Corrupt".to_string(),
                updated_at: "2026-12-27T17:00:00Z".to_string(),
            },
            VaultCipher::Aes256Gcm,
        )
        .expect("encrypt corrupted scope");
        let mut encrypted_scopes = BTreeMap::new();
        encrypted_scopes.insert(scope_name.to_string(), env);
        EncryptedVaultBundle {
            format: VAULT_BUNDLE_FORMAT.to_string(),
            version: VAULT_BUNDLE_VERSION,
            vault_id: PERSONAL_VAULT_ID.to_string(),
            namespace: PERSONAL_NAMESPACE.to_string(),
            revision: 1,
            revision_id: "rev-corrupt".to_string(),
            kdf: KDF_ARGON2ID.to_string(),
            kdf_params: KdfParams::TEST_FAST,
            salt_b64: BASE64.encode(salt),
            cipher: VaultCipher::Aes256Gcm,
            device_id: "dev-corrupt".to_string(),
            device_name: "Corrupt".to_string(),
            updated_at: "2026-12-27T17:00:00Z".to_string(),
            scopes: vec![scope_name.to_string()],
            encrypted_scopes,
        }
    };

    for scope_name in [
        SCOPE_HOSTS,
        SCOPE_KEYBINDINGS,
        SCOPE_LAUNCH_CONFIGS,
        SCOPE_RUNBOOKS,
        SCOPE_HISTORY,
    ] {
        let bad_bundle = make_corrupted_bundle(scope_name, b"{not valid json!!!");
        assert!(
            open_vault_bundle(
                &bad_bundle,
                &pass,
                Some(PERSONAL_VAULT_ID),
                Some(PERSONAL_NAMESPACE),
                false,
            )
            .is_err(),
            "scope '{scope_name}' MUST explicitly reject corrupted payload"
        );
    }

    let _ = open_vault_bundle(
        &make_corrupted_bundle(SCOPE_HOSTS, br#"{"schema_version":999,"hosts":[]}"#),
        &pass,
        Some(PERSONAL_VAULT_ID),
        Some(PERSONAL_NAMESPACE),
        false,
    )
    .unwrap_err();
    let _ = open_vault_bundle(
        &make_corrupted_bundle(SCOPE_HISTORY, br#"{"version":999,"entries":[]}"#),
        &pass,
        Some(PERSONAL_VAULT_ID),
        Some(PERSONAL_NAMESPACE),
        false,
    )
    .unwrap_err();
}

#[test]
fn hosts_scope_toggle_off_does_not_export_or_clobber_ssh_hosts() {
    let local: toml::Table = toml::from_str(
        r#"
[plugins.settings."pawsh.ssh"]
sidebar_open = true
[[plugins.settings."pawsh.ssh".hosts]]
id = "keep-local-host"
name = "Keep Local"
host = "192.168.1.50"
port = 22
username = "ops"
"#,
    )
    .expect("parse local");

    let scopes = SyncScopes {
        plugins: true,
        hosts: false,
        core_terminal: false,
        appearance: false,
        keybindings: false,
        launch_configs: false,
        runbooks: false,
        history: false,
        ..SyncScopes::default()
    };

    let root = TempDirGuard::new("pawsh-p55-hosts-off");
    let exported = export_payload(
        &local,
        root.path(),
        scopes,
        "2026-12-27T17:00:00Z".to_string(),
    )
    .expect("export payload");
    let ssh_val = exported
        .other_plugin_settings
        .as_ref()
        .expect("other plugin settings exported")
        .get("pawsh.ssh")
        .expect("pawsh.ssh non-host settings exported");
    assert!(ssh_val.get("hosts").is_none());

    let (merged, _) = merge_payload_into_config(&local, &exported, scopes).expect("merge payload");
    let hosts_after = merged["plugins"]["settings"]["pawsh.ssh"]["hosts"]
        .as_array()
        .expect("local hosts preserved");
    assert_eq!(hosts_after.len(), 1);
    assert_eq!(
        hosts_after[0].get("id").and_then(toml::Value::as_str),
        Some("keep-local-host")
    );
}

#[tokio::test]
async fn debounced_auto_sync_coalesces_rapid_edits_and_zero_wakeups_when_disabled() {
    let sync_dir = TempDirGuard::new("pawsh-p55-debounce-sync");
    let cfg_dir = TempDirGuard::new("pawsh-p55-debounce-cfg");

    let coord = Arc::new(CloudSyncCoordinator::default());
    let rt = tokio::runtime::Handle::current();
    let snap = Arc::new(MockSnapshotProvider::new(
        cfg_dir.path().to_path_buf(),
        toml::Table::new(),
    ));

    let mut cfg = make_base_config(sync_dir.path(), "dev-debounce");
    cfg.auto_sync = false;
    cfg.scopes = SyncScopes {
        core_terminal: true,
        appearance: false,
        plugins: false,
        hosts: false,
        keybindings: false,
        launch_configs: false,
        runbooks: false,
        history: false,
        ..SyncScopes::default()
    };

    // 1. Disabled auto_sync -> ZERO wakeups / zero timers scheduled!
    {
        let mut st = coord.inner.write();
        st.active = true;
        st.config = cfg;
        let cfg_snapshot = st.config.clone();
        st.inputs.sync_from_config(&cfg_snapshot);
        st.config_root = cfg_dir.path().to_path_buf();
        st.runtime = Some(rt.clone());
        st.snapshot_provider = Some(Arc::clone(&snap) as Arc<dyn SettingsSnapshotProvider>);
        st.passphrase = Some(Zeroizing::new("Debounce-Passphrase-2026!".to_string()));
    }
    for _ in 0..5 {
        coord.schedule_auto_sync_with_delay(Duration::from_millis(40));
    }
    assert_eq!(coord.auto_sync_schedule_count(), 0);

    // 2. Enabled auto_sync while locked -> ZERO wakeups!
    coord.inner.write().config.auto_sync = true;
    let _ = coord.lock_vault();
    let locked_seq = coord.auto_sync_schedule_count();
    for _ in 0..3 {
        coord.schedule_auto_sync_with_delay(Duration::from_millis(40));
    }
    assert_eq!(coord.auto_sync_schedule_count(), locked_seq);

    // 3. Enabled auto_sync + unlocked + configured -> 6 rapid edits coalesce into EXACTLY 1 push!
    coord.inner.write().passphrase = Some(Zeroizing::new("Debounce-Passphrase-2026!".to_string()));
    let before_burst = coord.auto_sync_schedule_count();
    for _ in 0..6 {
        coord.schedule_auto_sync_with_delay(Duration::from_millis(90));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(coord.auto_sync_schedule_count(), before_burst + 6);

    let (provider, mut pushed_rev) = (make_folder_provider(sync_dir.path()), 0u64);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
        if let Ok(Some(env)) = provider.fetch_envelope().await
            && let Ok(parsed) = serde_json::from_slice::<JsonValue>(&env.envelope_json)
            && let Some(rev) = parsed.get("revision").and_then(JsonValue::as_u64)
        {
            pushed_rev = rev;
            break;
        }
    }
    assert_eq!(pushed_rev, 1, "rapid edit burst MUST coalesce into 1 push");

    // 4. Cancel pending auto-sync prevents any further push!
    coord.schedule_auto_sync_with_delay(Duration::from_millis(120));
    coord.cancel_auto_sync();
    tokio::time::sleep(Duration::from_millis(240)).await;
    let env_after = provider
        .fetch_envelope()
        .await
        .expect("fetch after cancel")
        .expect("bundle still exists");
    let parsed_after: JsonValue =
        serde_json::from_slice(&env_after.envelope_json).expect("parse bundle");
    assert_eq!(
        parsed_after.get("revision").and_then(JsonValue::as_u64),
        Some(1)
    );
}

fn sample_team_payload(vault_id: &str, host_name: &str) -> TeamVaultPayload {
    TeamVaultPayload {
        schema_version: 1,
        vault_id: vault_id.to_string(),
        team_name: "SRE Core".to_string(),
        exported_at: "2026-12-27T17:30:00Z".to_string(),
        author_device: "workstation".to_string(),
        shared_hosts: vec![json!({
            "id": format!("host-{host_name}"),
            "name": host_name,
            "host": "10.99.0.1",
            "port": 22,
            "username": "ops",
            "environment": "PROD"
        })],
        environment_tags: BTreeMap::new(),
        ssh_tunnels: Vec::new(),
        snippets: Vec::new(),
        shared_credentials: Vec::new(),
    }
}

#[tokio::test]
async fn team_vault_ed25519_hardening_full_security_matrix() {
    let sync_dir = TempDirGuard::new("pawsh-p55-team-sec");
    let store = InMemoryCredentialStore::new();
    let vault_id = "sre-prod";
    let ns = team_namespace(vault_id).expect("team namespace");
    let provider = make_folder_provider(sync_dir.path());
    let team_pass = Zeroizing::new("Team-Vault-Super-Passphrase-2026!".to_string());
    let cfg = CloudSyncConfig::default();

    // 1. Bootstrap Owner (Alice, epoch 1) + Admin (Dave), Editor (Bob), Viewer (Carol).
    let (alice_key, mut trusted) =
        bootstrap_team_owner_manifest(&store, vault_id, "alice", "Alice Owner")
            .await
            .expect("bootstrap owner");
    let root_pin = alice_key.public_key_b64.clone();
    let dave_key = generate_and_store_signing_key(&store, vault_id, "dave")
        .await
        .expect("dave key");
    let bob_key = generate_and_store_signing_key(&store, vault_id, "bob")
        .await
        .expect("bob key");
    let carol_key = generate_and_store_signing_key(&store, vault_id, "carol")
        .await
        .expect("carol key");

    for (id, name, role, key) in [
        ("dave", "Dave Admin", TeamMemberRole::Admin, &dave_key),
        ("bob", "Bob Editor", TeamMemberRole::Editor, &bob_key),
        ("carol", "Carol Viewer", TeamMemberRole::Viewer, &carol_key),
    ] {
        let next = upsert_member_and_sign_manifest(
            &store,
            &trusted,
            "alice",
            &alice_key.key_id,
            TeamMemberRecord {
                member_id: id.to_string(),
                display_name: name.to_string(),
                role,
                public_keys: vec![MemberPublicKey {
                    key_id: key.key_id.clone(),
                    public_key_b64: key.public_key_b64.clone(),
                    created_at: key.created_at.clone(),
                }],
            },
        )
        .await
        .expect("add member");
        trusted.advance_with_verified(&[], next).expect("advance");
    }
    let epoch4_manifest = trusted.current.clone();
    let make_team_cfg = |rev: u64, hash: Option<String>, role: TeamVaultRole| TeamVaultConfig {
        vault_id: vault_id.to_string(),
        name: "SRE Core".to_string(),
        role,
        last_synced_revision: rev,
        last_synced_hash: hash,
        ..TeamVaultConfig::default()
    };

    // 2. Owner, Admin, Editor pushes ALL accepted & verified cryptographically!
    let mut prev_rev = 0u64;
    let mut prev_hash: Option<String> = None;
    for (member, key_id, host_label, expected_role) in [
        (
            "alice",
            alice_key.key_id.as_str(),
            "owner-host",
            TeamMemberRole::Owner,
        ),
        (
            "dave",
            dave_key.key_id.as_str(),
            "admin-host",
            TeamMemberRole::Admin,
        ),
        (
            "bob",
            bob_key.key_id.as_str(),
            "editor-host",
            TeamMemberRole::Editor,
        ),
    ] {
        let pushed = execute_team_push(
            &provider,
            TeamPushRequest {
                cfg: &cfg,
                team: &make_team_cfg(prev_rev, prev_hash.clone(), TeamVaultRole::ReadWrite),
                team_passphrase: &team_pass,
                payload: &sample_team_payload(vault_id, host_label),
                signing: TeamPushSigningContext {
                    credential_store: &store,
                    trusted_manifest: &trusted,
                    author_member_id: member,
                    author_key_id: key_id,
                },
                force: false,
                kdf_params: KdfParams::TEST_FAST,
            },
        )
        .await
        .expect("authorized push");
        match pushed {
            crate::team::TeamPushOutcome::Pushed {
                revision,
                envelope_hash,
                ..
            } => {
                assert_eq!(revision, prev_rev + 1);
                prev_rev = revision;
                prev_hash = Some(envelope_hash);
            }
            crate::team::TeamPushOutcome::Conflict { .. } => panic!("unexpected conflict"),
        }

        let pulled = execute_team_pull(
            &provider,
            TeamPullRequest {
                team: &make_team_cfg(0, None, TeamVaultRole::ReadOnly),
                team_passphrase: &team_pass,
                local_config: &toml::Table::new(),
                verify: TeamPullVerifyContext {
                    trusted_manifest: None,
                    pinned_root_owner_pubkey_b64: Some(&root_pin),
                    acknowledged_encryption_key_epoch: 1,
                },
                contributors: None,
                credential_store: None,
                enforce_production_kdf: false,
            },
        )
        .await
        .expect("pull authorized push");
        assert_eq!(
            pulled.verified.as_ref().map(|v| v.author_role),
            Some(expected_role)
        );
    }
    let hash3 = prev_hash.expect("hash3");

    // 3. VIEWER PUSH CRYPTOGRAPHICALLY REJECTED even when client spoofs `TeamVaultRole::ReadWrite`!
    let viewer_push_err = execute_team_push(
        &provider,
        TeamPushRequest {
            cfg: &cfg,
            team: &make_team_cfg(3, Some(hash3.clone()), TeamVaultRole::ReadWrite),
            team_passphrase: &team_pass,
            payload: &sample_team_payload(vault_id, "rogue-viewer-host"),
            signing: TeamPushSigningContext {
                credential_store: &store,
                trusted_manifest: &trusted,
                author_member_id: "carol",
                author_key_id: &carol_key.key_id,
            },
            force: false,
            kdf_params: KdfParams::TEST_FAST,
        },
    )
    .await;
    assert!(matches!(
        viewer_push_err,
        Err(TeamSyncError::Signature(
            TeamCryptoError::ViewerPushForbidden { .. }
        ))
    ));

    // Compromised Viewer uploading a raw Ed25519-signed envelope directly to remote backend
    // MUST be cryptographically rejected on EVERY peer's pull!
    let rogue_env = encrypt_vault_envelope_with_kdf(
        br#"{"schema_version":1,"vault_id":"sre-prod","team_name":"SRE Core","exported_at":"2026-12-27T18:00:00Z","author_device":"rogue"}"#,
        &team_pass,
        VaultAadContext {
            vault_id: vault_id.to_string(),
            namespace: ns.clone(),
            scope: "team_vault".to_string(),
            schema_version: 1,
            revision_id: "rev-rogue".to_string(),
            revision: 4,
            device_id: "rogue-dev".to_string(),
            device_name: "Rogue".to_string(),
            updated_at: "2026-12-27T18:00:00Z".to_string(),
        },
        VaultCipher::Aes256Gcm,
        KdfParams::TEST_FAST,
    )
    .expect("encrypt rogue");
    let rogue_meta = SignedTeamPushMetadata {
        vault_id: vault_id.to_string(),
        scope: "team_vault".to_string(),
        revision: 4,
        parent_hash: hash3.clone(),
        timestamp_utc: rogue_env.updated_at.clone(),
        author_member_id: "carol".to_string(),
        author_key_id: carol_key.key_id.clone(),
        payload_sha256: canonical_encrypted_envelope_sha256(&rogue_env),
    };
    let rogue_sig = sign_bytes_with_keychain_key(
        &store,
        vault_id,
        "carol",
        &carol_key.key_id,
        &rogue_meta.canonical_signing_bytes(),
    )
    .await
    .expect("carol raw sign");
    let forged_viewer_env = SignedTeamPushEnvelope {
        format: SIGNED_TEAM_ENVELOPE_FORMAT.to_string(),
        version: SIGNED_TEAM_ENVELOPE_VERSION,
        metadata: rogue_meta,
        signature_b64: rogue_sig,
        encrypted_envelope: rogue_env.clone(),
        manifest: trusted.current.clone(),
        manifest_chain: trusted.chain.clone(),
    };
    provider
        .put_envelope(&serde_json::to_vec(&forged_viewer_env).expect("ser forged"))
        .await
        .expect("upload forged viewer push");
    let pull_rogue = execute_team_pull(
        &provider,
        TeamPullRequest {
            team: &make_team_cfg(3, Some(hash3.clone()), TeamVaultRole::ReadOnly),
            team_passphrase: &team_pass,
            local_config: &toml::Table::new(),
            verify: TeamPullVerifyContext {
                trusted_manifest: Some(&trusted.current),
                pinned_root_owner_pubkey_b64: Some(&root_pin),
                acknowledged_encryption_key_epoch: 1,
            },
            contributors: None,
            credential_store: None,
            enforce_production_kdf: false,
        },
    )
    .await;
    assert!(matches!(
        pull_rogue,
        Err(TeamSyncError::Signature(
            TeamCryptoError::ViewerPushForbidden { .. }
        ))
    ));

    // 4. Tampered ciphertext, tampered metadata & unsigned legacy envelope MUST be rejected!
    let mut tampered_cipher = forged_viewer_env.clone();
    tampered_cipher.encrypted_envelope.ciphertext_b64.push('X');
    assert_eq!(
        verify_signed_team_push(
            &tampered_cipher,
            vault_id,
            &ns,
            "team_vault",
            Some(&trusted.current),
            Some(&root_pin),
            1,
        ),
        Err(TeamCryptoError::PayloadHashMismatch)
    );
    let mut tampered_meta = forged_viewer_env.clone();
    tampered_meta.metadata.author_member_id = "alice".to_string();
    tampered_meta.metadata.author_key_id = alice_key.key_id.clone();
    assert!(matches!(
        verify_signed_team_push(
            &tampered_meta,
            vault_id,
            &ns,
            "team_vault",
            Some(&trusted.current),
            Some(&root_pin),
            1,
        ),
        Err(TeamCryptoError::InvalidSignature { .. })
    ));

    provider
        .put_envelope(&serde_json::to_vec(&rogue_env).expect("ser raw"))
        .await
        .expect("upload unsigned legacy");
    let pull_unsigned = execute_team_pull(
        &provider,
        TeamPullRequest {
            team: &make_team_cfg(3, Some(hash3.clone()), TeamVaultRole::ReadOnly),
            team_passphrase: &team_pass,
            local_config: &toml::Table::new(),
            verify: TeamPullVerifyContext {
                trusted_manifest: Some(&trusted.current),
                pinned_root_owner_pubkey_b64: Some(&root_pin),
                acknowledged_encryption_key_epoch: 1,
            },
            contributors: None,
            credential_store: None,
            enforce_production_kdf: false,
        },
    )
    .await;
    assert!(matches!(pull_unsigned, Err(TeamSyncError::Payload(_))));

    // 5. Admin privilege escalation & Editor manifest forgery MUST be rejected!
    let admin_promote_owner = upsert_member_and_sign_manifest(
        &store,
        &trusted,
        "dave",
        &dave_key.key_id,
        TeamMemberRecord {
            member_id: "carol".to_string(),
            display_name: "Carol Escalated".to_string(),
            role: TeamMemberRole::Owner,
            public_keys: vec![MemberPublicKey {
                key_id: carol_key.key_id.clone(),
                public_key_b64: carol_key.public_key_b64.clone(),
                created_at: carol_key.created_at.clone(),
            }],
        },
    )
    .await;
    assert!(matches!(
        admin_promote_owner,
        Err(TeamCryptoError::AdminCannotModifyOwner { .. })
    ));

    let mut editor_forged_body = trusted.current.body.clone();
    editor_forged_body.manifest_epoch += 1;
    editor_forged_body.prev_manifest_hash = Some(trusted.current.canonical_hash());
    let editor_forged_manifest =
        sign_manifest_body(&store, editor_forged_body, "bob", &bob_key.key_id)
            .await
            .expect("bob signs forged manifest");
    assert!(matches!(
        verify_manifest_transition(
            &editor_forged_manifest,
            vault_id,
            Some(&trusted.current),
            Some(&root_pin),
        ),
        Err(TeamCryptoError::UnauthorizedManifestSigner { .. })
    ));

    // 6. Key rotation end-to-end (Alice old_key -> new_key -> revoke old_key after persisting).
    let rot = rotate_own_signing_key(&store, &trusted, "alice", &alice_key.key_id, true)
        .await
        .expect("rotate alice key");
    assert!(rot.old_key_revoked);
    let old_cred_key = signing_key_credential_key(vault_id, "alice", &alice_key.key_id);
    let opts = CredentialReadOptions::for_key(&old_cred_key, false);
    // Old key stays in OS keychain until caller commits/persists the rotated manifest!
    assert!(
        store
            .get(&old_cred_key, &opts)
            .await
            .expect("pre-persist")
            .is_some()
    );
    trusted
        .advance_with_verified(&[], rot.updated_manifest.clone())
        .expect("advance to epoch 5");
    delete_signing_key_from_keychain(&store, vault_id, "alice", &alice_key.key_id)
        .await
        .expect("delete old key after persist");
    assert!(
        store
            .get(&old_cred_key, &opts)
            .await
            .expect("post-delete")
            .is_none()
    );

    // 7. Manifest rollback (epoch 5 -> 4) & same-epoch equivocation MUST be rejected!
    assert_eq!(
        verify_manifest_transition(
            &epoch4_manifest,
            vault_id,
            Some(&trusted.current),
            Some(&root_pin),
        ),
        Err(TeamCryptoError::ManifestRollback {
            vault_id: vault_id.to_string(),
            trusted_epoch: 5,
            incoming_epoch: 4,
        })
    );
    let mut equivocated = trusted.current.clone();
    equivocated.body.updated_at = "2099-01-01T00:00:00Z".to_string();
    assert_eq!(
        verify_manifest_transition(
            &equivocated,
            vault_id,
            Some(&trusted.current),
            Some(&root_pin),
        ),
        Err(TeamCryptoError::ManifestEquivocation {
            vault_id: vault_id.to_string(),
            epoch: 5,
        })
    );

    // 8. Revoke Bob (Editor) -> epoch 6, encryption_key_epoch bumped to 2!
    let rev = revoke_member_keys(
        &store,
        &trusted,
        "alice",
        &rot.new_key.key_id,
        "bob",
        Some(&bob_key.key_id),
        "departed_sre",
    )
    .await
    .expect("revoke bob");
    assert_eq!(rev.new_encryption_key_epoch, 2);
    trusted
        .advance_with_verified(&[], rev.updated_manifest.clone())
        .expect("advance to epoch 6");
    let bob_revoked_err = sign_team_push_envelope(
        &store,
        &trusted,
        "bob",
        &bob_key.key_id,
        hash3.clone(),
        rogue_env,
    )
    .await;
    assert!(matches!(
        bob_revoked_err,
        Err(TeamCryptoError::RevokedKey { .. })
    ));

    // Alice pushes using rotated key -> offline peer catches up epoch 1 -> 6 & gets rotation warn!
    let p4 = execute_team_push(
        &provider,
        TeamPushRequest {
            cfg: &cfg,
            team: &make_team_cfg(3, Some(hash3), TeamVaultRole::ReadWrite),
            team_passphrase: &team_pass,
            payload: &sample_team_payload(vault_id, "post-revoke-host"),
            signing: TeamPushSigningContext {
                credential_store: &store,
                trusted_manifest: &trusted,
                author_member_id: "alice",
                author_key_id: &rot.new_key.key_id,
            },
            force: true,
            kdf_params: KdfParams::TEST_FAST,
        },
    )
    .await
    .expect("alice push with rotated key");
    assert!(matches!(p4, crate::team::TeamPushOutcome::Pushed { .. }));

    let offline_pull = execute_team_pull(
        &provider,
        TeamPullRequest {
            team: &make_team_cfg(0, None, TeamVaultRole::ReadOnly),
            team_passphrase: &team_pass,
            local_config: &toml::Table::new(),
            verify: TeamPullVerifyContext {
                trusted_manifest: None,
                pinned_root_owner_pubkey_b64: Some(&root_pin),
                acknowledged_encryption_key_epoch: 1,
            },
            contributors: None,
            credential_store: None,
            enforce_production_kdf: false,
        },
    )
    .await
    .expect("offline peer verifies epoch 1 -> 6 catch-up");
    let verified_catchup = offline_pull.verified.expect("verified metadata");
    assert_eq!(verified_catchup.manifest_epoch, 6);
    assert_eq!(verified_catchup.author_key_id, rot.new_key.key_id);
    assert!(verified_catchup.encryption_key_rotation_recommended);
}

#[tokio::test]
async fn team_audit_hash_chain_verification_rotation_and_tamper_detection() {
    let dir = TempDirGuard::new("pawsh-p55-audit");
    let store = InMemoryCredentialStore::new();
    let vault_id = "audit-vault";

    let (k1, mut trusted) = bootstrap_team_owner_manifest(&store, vault_id, "alice", "Alice Owner")
        .await
        .expect("bootstrap");
    let mut audit = TeamAuditStore::new(vault_id, MAX_TEAM_AUDIT_ENTRIES);

    audit
        .append_signed_entry(
            &store,
            NewAuditEvent {
                action: TeamAuditAction::ManifestUpdate,
                actor_member_id: "alice".to_string(),
                actor_key_id: k1.key_id.clone(),
                target_member_id: None,
                target_key_id: None,
                revision: None,
                manifest_epoch: Some(1),
                detail: "bootstrapped epoch 1".to_string(),
            },
            Some(("alice", &k1.key_id)),
        )
        .await;
    audit
        .append_signed_entry(
            &store,
            NewAuditEvent {
                action: TeamAuditAction::Push,
                actor_member_id: "alice".to_string(),
                actor_key_id: k1.key_id.clone(),
                target_member_id: None,
                target_key_id: None,
                revision: Some(1),
                manifest_epoch: Some(1),
                detail: "pushed rev 1".to_string(),
            },
            Some(("alice", &k1.key_id)),
        )
        .await;

    let rot = rotate_own_signing_key(&store, &trusted, "alice", &k1.key_id, true)
        .await
        .expect("rotate");
    trusted
        .advance_with_verified(&[], rot.updated_manifest)
        .expect("advance");

    audit
        .append_signed_entry(
            &store,
            NewAuditEvent {
                action: TeamAuditAction::KeyRotated,
                actor_member_id: "alice".to_string(),
                actor_key_id: rot.new_key.key_id.clone(),
                target_member_id: Some("alice".to_string()),
                target_key_id: Some(k1.key_id.clone()),
                revision: None,
                manifest_epoch: Some(2),
                detail: "rotated key".to_string(),
            },
            Some(("alice", &rot.new_key.key_id)),
        )
        .await;
    audit
        .append_signed_entry(
            &store,
            NewAuditEvent {
                action: TeamAuditAction::RejectedVerification,
                actor_member_id: "alice".to_string(),
                actor_key_id: rot.new_key.key_id.clone(),
                target_member_id: Some("carol".to_string()),
                target_key_id: None,
                revision: Some(2),
                manifest_epoch: Some(2),
                detail: "rejected viewer push from carol".to_string(),
            },
            Some(("alice", &rot.new_key.key_id)),
        )
        .await;

    let path = team_audit_file_path(dir.path(), vault_id);
    audit.save_to_disk(&path).expect("save audit");
    let mut loaded =
        TeamAuditStore::load_checked(&path, vault_id, MAX_TEAM_AUDIT_ENTRIES).expect("reload");
    assert_eq!(loaded.entries.len(), 4);

    let report = loaded.verify_chain(Some(&trusted));
    assert!(report.chain_intact);
    assert_eq!(report.total_entries, 4);
    assert_eq!(report.verified_signatures, 4);
    assert_eq!(report.tampered_entries, 0);
    assert_eq!(
        report.per_entry_status[0],
        AuditSignatureStatus::VerifiedHistoricalKey
    );
    assert_eq!(
        report.per_entry_status[1],
        AuditSignatureStatus::VerifiedHistoricalKey
    );
    assert_eq!(report.per_entry_status[2], AuditSignatureStatus::Verified);
    assert_eq!(report.per_entry_status[3], AuditSignatureStatus::Verified);

    let filtered = loaded.filtered_entries(
        &TeamAuditFilter {
            query: "carol".to_string(),
            category: TeamAuditFilterCategory::Rejected,
        },
        &report,
    );
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].0.seq, 4);

    // Tampering entry 2 detail MUST break integrity!
    loaded.entries[1].detail = "TAMPERED DETAIL".to_string();
    let tampered_report = loaded.verify_chain(Some(&trusted));
    assert!(!tampered_report.chain_intact);
    assert_eq!(
        tampered_report.per_entry_status[1],
        AuditSignatureStatus::Tampered
    );
    assert!(tampered_report.tampered_entries >= 1);
}
