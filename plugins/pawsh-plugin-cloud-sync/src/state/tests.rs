//! Unit and integration tests for `pawsh-plugin-cloud-sync` state coordinator.

use super::execution::decrypt_remote_to_snapshot;
use super::*;
use crate::config::{TeamVaultConfig, WebDavAuthMode};
use crate::crypto::KdfParams;
use crate::providers::build_provider;
use crate::providers::folder::LocalFolderProvider;
use crate::vault::EncryptedVaultBundle;
use pawsh_ssh::credentials::{CredentialKey, InMemoryCredentialStore, SecretString};

struct MockSnapshotProvider {
    table: toml::Table,
    root: PathBuf,
}

impl SettingsSnapshotProvider for MockSnapshotProvider {
    fn current_config_table(&self) -> (u64, toml::Table) {
        (1, self.table.clone())
    }

    fn config_root(&self) -> PathBuf {
        self.root.clone()
    }
}

#[tokio::test]
async fn end_to_end_push_conflict_detection_force_push_and_pull() {
    let sync_dir = std::env::temp_dir().join(format!("pawsh-e2e-sync-{}", uuid::Uuid::new_v4()));
    let dev_a_root = std::env::temp_dir().join(format!("pawsh-e2e-deva-{}", uuid::Uuid::new_v4()));
    let dev_b_root = std::env::temp_dir().join(format!("pawsh-e2e-devb-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dev_a_root).unwrap();
    std::fs::create_dir_all(&dev_b_root).unwrap();

    let provider =
        LocalFolderProvider::new(&sync_dir.to_string_lossy(), "pawsh-sync-v1.json").unwrap();
    let pass = Zeroizing::new("super-secret-passphrase-42".to_string());

    // Device A pushes initial config.
    let mut cfg_a = CloudSyncConfig {
        device_name: "laptop-a".to_string(),
        ..CloudSyncConfig::default()
    };
    let snap_a = MockSnapshotProvider {
        table: toml::from_str(
            r#"
[terminal]
font_size = 15.5
[plugins.settings."pawsh.themes"]
active_theme = "nord"
"#,
        )
        .unwrap(),
        root: dev_a_root.clone(),
    };

    let PushOutcome::Pushed {
        envelope_hash: hash_1,
        revision: rev_1,
        ..
    } = execute_push(
        &provider,
        &cfg_a,
        &pass,
        &snap_a,
        false,
        KdfParams::TEST_FAST,
    )
    .await
    else {
        panic!("expected initial push to succeed");
    };
    assert_eq!(rev_1, 1);
    cfg_a.last_synced_hash = Some(hash_1.clone());
    cfg_a.last_synced_revision = rev_1;

    // Device B tries to push without pulling -> MUST conflict AND populate ConflictSession!
    let mut cfg_b = CloudSyncConfig {
        device_name: "desktop-b".to_string(),
        ..CloudSyncConfig::default()
    };
    let snap_b = MockSnapshotProvider {
        table: toml::from_str(
            r#"
[terminal]
font_size = 12.0
[plugins.settings."pawsh.themes"]
active_theme = "dracula"
"#,
        )
        .unwrap(),
        root: dev_b_root.clone(),
    };

    let conflict = execute_push(
        &provider,
        &cfg_b,
        &pass,
        &snap_b,
        false,
        KdfParams::TEST_FAST,
    )
    .await;
    match conflict {
        PushOutcome::Conflict {
            remote_revision: 1,
            conflict_session: Some(cs),
            ..
        } => {
            assert!(cs.conflicts.iter().any(|c| c.field_path == "font_size"));
        }
        _ => panic!("expected conflict with populated field-level ConflictSession"),
    }

    // Device B pulls Device A's encrypted config cleanly.
    let PullOutcome::Pulled {
        merged_config,
        envelope_hash: pulled_hash,
        revision: pulled_rev,
        remote_device,
        ..
    } = execute_pull(&provider, &cfg_b, &pass, &snap_b, false).await
    else {
        panic!("expected pull to succeed");
    };
    assert_eq!(pulled_hash, hash_1);
    assert_eq!(pulled_rev, 1);
    assert_eq!(remote_device, "laptop-a");
    assert_eq!(
        merged_config["terminal"]["font_size"].as_float(),
        Some(15.5)
    );
    assert_eq!(
        merged_config["plugins"]["settings"]["pawsh.themes"]["active_theme"].as_str(),
        Some("nord")
    );

    // Device B records synced hash and pushes revision 2 without conflict.
    cfg_b.last_synced_hash = Some(pulled_hash);
    cfg_b.last_synced_revision = pulled_rev;
    let PushOutcome::Pushed {
        revision: rev_2, ..
    } = execute_push(
        &provider,
        &cfg_b,
        &pass,
        &snap_b,
        false,
        KdfParams::TEST_FAST,
    )
    .await
    else {
        panic!("expected rev 2 push to succeed");
    };
    assert_eq!(rev_2, 2);

    // Device A (stale hash_1) pushes -> detects conflict, then force-pushes rev 3!
    assert!(matches!(
        execute_push(
            &provider,
            &cfg_a,
            &pass,
            &snap_a,
            false,
            KdfParams::TEST_FAST
        )
        .await,
        PushOutcome::Conflict {
            remote_revision: 2,
            ..
        }
    ));
    let PushOutcome::Pushed {
        revision: rev_3, ..
    } = execute_push(
        &provider,
        &cfg_a,
        &pass,
        &snap_a,
        true,
        KdfParams::TEST_FAST,
    )
    .await
    else {
        panic!("expected force push rev 3 to succeed");
    };
    assert_eq!(rev_3, 3);

    let _ = std::fs::remove_dir_all(&sync_dir);
    let _ = std::fs::remove_dir_all(&dev_a_root);
    let _ = std::fs::remove_dir_all(&dev_b_root);
}

#[tokio::test]
async fn end_to_end_opt_in_encrypted_vault_syncs_ssh_credentials_and_rejects_wrong_passphrase() {
    let sync_dir = std::env::temp_dir().join(format!("pawsh-e2e-vault-{}", uuid::Uuid::new_v4()));
    let dev_a_root = std::env::temp_dir().join(format!("pawsh-e2e-va-{}", uuid::Uuid::new_v4()));
    let dev_b_root = std::env::temp_dir().join(format!("pawsh-e2e-vb-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dev_a_root).unwrap();
    std::fs::create_dir_all(&dev_b_root).unwrap();

    let provider =
        LocalFolderProvider::new(&sync_dir.to_string_lossy(), "pawsh-vault-v2.json").unwrap();
    let pass = Zeroizing::new("vault-e2e-master-passphrase".to_string());

    let cred_store_a = InMemoryCredentialStore::new();
    let cred_key = CredentialKey::password("prod.cluster.local", 22, "deploy");
    cred_store_a
        .store(&cred_key, &SecretString::new("super-secret-prod-pw-777"))
        .await
        .unwrap();

    let mut cfg_a = CloudSyncConfig::default();
    cfg_a.scopes.encrypted_vault = true;
    cfg_a.scopes.vault_ssh_credentials = true;
    let snap_a = MockSnapshotProvider {
        table: toml::from_str(
            r#"
[[plugins.settings."pawsh.ssh".hosts]]
id = "prod-1"
name = "Prod Cluster"
host = "prod.cluster.local"
port = 22
username = "deploy"
"#,
        )
        .unwrap(),
        root: dev_a_root.clone(),
    };

    let pushed = execute_push_full(
        &provider,
        &cfg_a,
        &pass,
        &snap_a,
        None,
        None,
        None,
        Some(&cred_store_a),
        None,
        None,
        false,
        KdfParams::TEST_FAST,
        false,
    )
    .await;
    assert!(matches!(pushed, PushOutcome::Pushed { revision: 1, .. }));

    // Verify remote file on disk contains ZERO plaintext secret!
    let on_disk = std::fs::read_to_string(sync_dir.join("pawsh-vault-v2.json")).unwrap();
    assert!(!on_disk.contains("super-secret-prod-pw-777"));
    assert!(!on_disk.contains("prod.cluster.local"));

    // Pull with wrong passphrase MUST fail without corrupting Device B's local credential!
    let cred_store_b = InMemoryCredentialStore::new();
    cred_store_b
        .store(&cred_key, &SecretString::new("existing-device-b-secret"))
        .await
        .unwrap();
    let snap_b = MockSnapshotProvider {
        table: toml::Table::new(),
        root: dev_b_root.clone(),
    };
    let wrong_pull = execute_pull_full(
        &provider,
        &cfg_a,
        &Zeroizing::new("wrong-passphrase-abc".to_string()),
        &snap_b,
        None,
        None,
        None,
        Some(&cred_store_b),
        None,
        false,
    )
    .await;
    assert!(matches!(wrong_pull, PullOutcome::Error(_)));
    assert_eq!(
        cred_store_b.peek_sync(&cred_key).unwrap().expose(),
        "existing-device-b-secret"
    );

    // Pull with correct passphrase restores credential strictly in memory!
    let ok_pull = execute_pull_full(
        &provider,
        &cfg_a,
        &pass,
        &snap_b,
        None,
        None,
        None,
        Some(&cred_store_b),
        None,
        false,
    )
    .await;
    assert!(matches!(ok_pull, PullOutcome::Pulled { revision: 1, .. }));
    assert_eq!(
        cred_store_b.peek_sync(&cred_key).unwrap().expose(),
        "super-secret-prod-pw-777"
    );

    let _ = std::fs::remove_dir_all(&sync_dir);
    let _ = std::fs::remove_dir_all(&dev_a_root);
    let _ = std::fs::remove_dir_all(&dev_b_root);
}

fn sample_multi_provider_config() -> CloudSyncConfig {
    CloudSyncConfig {
        provider: ProviderKind::S3,
        s3_endpoint: "http://10.0.0.100:9001".to_string(),
        s3_region: "auto".to_string(),
        s3_bucket: "backup-desktop".to_string(),
        s3_object_key: "pawsh-sync".to_string(),
        s3_access_key_id: "S0CE2719GbTSJ3P2aYsT".to_string(),
        s3_force_path_style: true,
        s3_allow_insecure_http: true,
        webdav_url: "https://dav.example.com/remote.php/dav/files/alice".to_string(),
        webdav_path: "pawsh-sync-v1.json".to_string(),
        webdav_username: "alice".to_string(),
        webdav_auth_mode: WebDavAuthMode::Basic,
        gist_id: "gist-12345".to_string(),
        gist_filename: "pawsh-sync-v1.json".to_string(),
        team_vaults: vec![TeamVaultConfig {
            vault_id: "sre-prod".to_string(),
            name: "SRE Prod".to_string(),
            ..TeamVaultConfig::default()
        }],
        ..CloudSyncConfig::default()
    }
}

fn assert_all_providers_build(cfg_base: &CloudSyncConfig, secrets: &ProviderSecrets) {
    let mut s3_cfg = cfg_base.clone();
    s3_cfg.provider = ProviderKind::S3;
    assert!(
        build_provider(&s3_cfg, secrets).is_ok(),
        "S3 provider must build after unlock"
    );

    let mut dav_cfg = cfg_base.clone();
    dav_cfg.provider = ProviderKind::WebDav;
    assert!(
        build_provider(&dav_cfg, secrets).is_ok(),
        "WebDAV provider must build after unlock"
    );

    let mut gist_cfg = cfg_base.clone();
    gist_cfg.provider = ProviderKind::GitHubGist;
    assert!(
        build_provider(&gist_cfg, secrets).is_ok(),
        "GitHub Gist provider must build after unlock"
    );
}

#[test]
fn disk_mode_lock_and_unlock_preserves_s3_webdav_gist_and_team_credentials() {
    let root = std::env::temp_dir().join(format!("pawsh-lock-disk-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();

    let coord = Arc::new(CloudSyncCoordinator::default());
    let cfg = sample_multi_provider_config();
    {
        let mut st = coord.inner.write();
        st.active = true;
        st.config_root = root.clone();
        st.config = cfg.clone();
        st.config.remember_encrypted_credentials = true;
        st.inputs.sync_from_config(&cfg);
        st.inputs.passphrase.set_text("master-pass-2026");
    }

    // 1. Unlock vault, then enter S3/WebDAV/Gist/Team secrets (without pushing first!).
    coord.unlock_vault();
    assert!(coord.inner.read().is_unlocked());
    {
        let mut st = coord.inner.write();
        st.inputs
            .s3_secret_key
            .set_text("s3-secret-key-super-secret-01");
        st.inputs.webdav_password.set_text("webdav-app-password-02");
        st.inputs.github_pat.set_text("ghp_github_gist_token_03");
        st.team_passphrases.insert(
            "sre-prod".to_string(),
            Zeroizing::new("team-sre-passphrase-04".to_string()),
        );
        st.mark_secrets_dirty();
    }

    // 2. Lock vault -> must persist credentials.enc atomically BEFORE wiping RAM!
    coord.lock_vault();
    {
        let st = coord.inner.read();
        assert!(!st.is_unlocked());
        assert!(st.passphrase.is_none());
        assert!(st.secrets.is_empty());
        assert!(st.team_passphrases.is_empty());
        assert!(st.inputs.s3_secret_key.is_empty());
        assert!(st.inputs.webdav_password.is_empty());
        assert!(st.inputs.github_pat.is_empty());
        assert!(st.has_encrypted_vault_on_disk());
        assert!(st.sealed_session_secrets.is_none());
        assert!(st.saved_secret_hints.s3_secret_access_key);
        assert!(st.saved_secret_hints.webdav_password);
        assert!(st.saved_secret_hints.github_pat);
        assert!(st.saved_secret_hints.team_vault_ids.contains("sre-prod"));
        assert_eq!(st.status, SyncStatus::Locked);
    }

    // Verify disk file has ZERO plaintext secret strings.
    let disk_raw = std::fs::read_to_string(credentials_vault_path_for(&root)).unwrap();
    assert!(!disk_raw.contains("s3-secret-key-super-secret-01"));
    assert!(!disk_raw.contains("webdav-app-password-02"));
    assert!(!disk_raw.contains("ghp_github_gist_token_03"));
    assert!(!disk_raw.contains("team-sre-passphrase-04"));

    // 3. Attempting TestConnection / PushNow / PullNow while locked gives actionable notices.
    coord.test_connection();
    assert_eq!(
        coord.inner.read().status_notice,
        Some(SyncNotice::VaultLockedForTest)
    );
    coord.push_now(false);
    assert_eq!(
        coord.inner.read().status_notice,
        Some(SyncNotice::VaultLockedForSync)
    );
    coord.pull_now();
    assert_eq!(
        coord.inner.read().status_notice,
        Some(SyncNotice::VaultLockedForSync)
    );

    // 4. Wrong passphrase fails cleanly without unlocking.
    coord
        .inner
        .write()
        .inputs
        .passphrase
        .set_text("wrong-passphrase-999");
    coord.unlock_vault();
    assert!(!coord.inner.read().is_unlocked());
    assert_eq!(
        coord.inner.read().status_notice,
        Some(SyncNotice::WrongPassphrase)
    );

    // 5. Right passphrase unlocks & restores ALL provider + team credentials!
    coord
        .inner
        .write()
        .inputs
        .passphrase
        .set_text("master-pass-2026");
    coord.unlock_vault();
    {
        let st = coord.inner.read();
        assert!(st.is_unlocked());
        assert_eq!(
            st.status_notice,
            Some(SyncNotice::VaultUnlockedRestoredDisk)
        );
        assert_eq!(
            st.secrets.s3_secret_access_key,
            "s3-secret-key-super-secret-01"
        );
        assert_eq!(
            st.inputs.s3_secret_key.text(),
            "s3-secret-key-super-secret-01"
        );
        assert_eq!(st.secrets.webdav_password, "webdav-app-password-02");
        assert_eq!(st.inputs.webdav_password.text(), "webdav-app-password-02");
        assert_eq!(st.secrets.github_pat, "ghp_github_gist_token_03");
        assert_eq!(st.inputs.github_pat.text(), "ghp_github_gist_token_03");
        assert_eq!(
            st.team_passphrases.get("sre-prod").map(|p| p.as_str()),
            Some("team-sre-passphrase-04")
        );
        assert!(st.is_provider_configured());
        assert_all_providers_build(&st.config, &st.secrets);
    }

    // 6. Simulate app restart with a brand-new coordinator pointing at the same config_root.
    let coord2 = Arc::new(CloudSyncCoordinator::default());
    {
        let mut st = coord2.inner.write();
        st.active = true;
        st.config_root = root.clone();
        st.config = cfg.clone();
        st.inputs.sync_from_config(&cfg);
        assert!(st.has_encrypted_vault_on_disk());
        assert!(
            st.saved_secret_hints
                .has_secret_for(CloudSyncInputFocus::S3SecretKey, true)
        );
        st.inputs.passphrase.set_text("master-pass-2026");
    }
    coord2.unlock_vault();
    {
        let st = coord2.inner.read();
        assert!(st.is_unlocked());
        assert_eq!(
            st.secrets.s3_secret_access_key,
            "s3-secret-key-super-secret-01"
        );
        assert_eq!(st.secrets.webdav_password, "webdav-app-password-02");
        assert_eq!(st.secrets.github_pat, "ghp_github_gist_token_03");
        assert_all_providers_build(&st.config, &st.secrets);
    }

    // 7. Editing secret while unlocked -> lock -> unlock preserves the NEW secret.
    {
        let mut st = coord2.inner.write();
        st.inputs.s3_secret_key.set_text("s3-rotated-secret-v2");
        st.mark_secrets_dirty();
    }
    coord2.lock_vault();
    coord2
        .inner
        .write()
        .inputs
        .passphrase
        .set_text("master-pass-2026");
    coord2.unlock_vault();
    {
        let st = coord2.inner.read();
        assert_eq!(st.secrets.s3_secret_access_key, "s3-rotated-secret-v2");
        assert_eq!(st.inputs.s3_secret_key.text(), "s3-rotated-secret-v2");
        assert_all_providers_build(&st.config, &st.secrets);
    }

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn memory_only_mode_lock_and_unlock_preserves_credentials_without_touching_disk() {
    let root = std::env::temp_dir().join(format!("pawsh-lock-ram-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();

    let coord = Arc::new(CloudSyncCoordinator::default());
    let mut cfg = sample_multi_provider_config();
    cfg.remember_encrypted_credentials = false;
    {
        let mut st = coord.inner.write();
        st.active = true;
        st.config_root = root.clone();
        st.config = cfg.clone();
        st.inputs.sync_from_config(&cfg);
        st.inputs.passphrase.set_text("session-master-pass-88");
    }

    // 1. Unlock in memory-only mode and configure S3 + WebDAV + GitHub Gist secrets.
    coord.unlock_vault();
    {
        let mut st = coord.inner.write();
        assert!(st.is_unlocked());
        st.inputs.s3_secret_key.set_text("ram-only-s3-secret");
        st.inputs.webdav_password.set_text("ram-only-dav-pass");
        st.inputs.github_pat.set_text("ghp_ram_only_token");
        st.mark_secrets_dirty();
    }

    // 2. Lock vault -> must NOT create credentials.enc, MUST wipe plaintext RAM, MUST seal in-memory!
    coord.lock_vault();
    assert!(!credentials_vault_path_for(&root).exists());
    {
        let st = coord.inner.read();
        assert!(!st.is_unlocked());
        assert!(st.passphrase.is_none());
        assert!(st.secrets.is_empty());
        assert!(st.inputs.s3_secret_key.is_empty());
        assert!(st.inputs.webdav_password.is_empty());
        assert!(st.inputs.github_pat.is_empty());
        let sealed = st
            .sealed_session_secrets
            .as_ref()
            .expect("session secrets must be sealed encrypted in memory");
        let sealed_str = String::from_utf8_lossy(sealed);
        assert!(!sealed_str.contains("ram-only-s3-secret"));
        assert!(!sealed_str.contains("ram-only-dav-pass"));
        assert!(!sealed_str.contains("ghp_ram_only_token"));
        assert!(st.has_saved_credentials());
        assert!(st.saved_secret_hints.s3_secret_access_key);
    }

    // 3. Wrong passphrase fails and preserves the sealed blob.
    coord
        .inner
        .write()
        .inputs
        .passphrase
        .set_text("wrong-session-pass");
    coord.unlock_vault();
    assert!(!coord.inner.read().is_unlocked());
    assert_eq!(
        coord.inner.read().status_notice,
        Some(SyncNotice::WrongPassphrase)
    );
    assert!(coord.inner.read().sealed_session_secrets.is_some());

    // 4. Correct passphrase restores all 3 provider secrets cleanly without disk persistence!
    coord
        .inner
        .write()
        .inputs
        .passphrase
        .set_text("session-master-pass-88");
    coord.unlock_vault();
    assert!(!credentials_vault_path_for(&root).exists());
    {
        let st = coord.inner.read();
        assert!(st.is_unlocked());
        assert_eq!(
            st.status_notice,
            Some(SyncNotice::VaultUnlockedRestoredSession)
        );
        assert_eq!(st.secrets.s3_secret_access_key, "ram-only-s3-secret");
        assert_eq!(st.inputs.s3_secret_key.text(), "ram-only-s3-secret");
        assert_eq!(st.secrets.webdav_password, "ram-only-dav-pass");
        assert_eq!(st.inputs.webdav_password.text(), "ram-only-dav-pass");
        assert_eq!(st.secrets.github_pat, "ghp_ram_only_token");
        assert_eq!(st.inputs.github_pat.text(), "ghp_ram_only_token");
        assert_all_providers_build(&st.config, &st.secrets);
    }

    // 5. Deactivation wipes both RAM and in-memory sealed session bytes and still writes no file.
    coord.lock_vault();
    assert!(coord.inner.read().sealed_session_secrets.is_some());
    coord.deactivate_and_lock();
    assert!(coord.inner.read().sealed_session_secrets.is_none());
    assert!(!credentials_vault_path_for(&root).exists());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn s3_missing_credential_errors_are_distinct_and_map_to_localized_notices() {
    let mut cfg = sample_multi_provider_config();
    let empty = ProviderSecrets::default();

    // Access Key ID present, Secret Access Key missing:
    let err = build_provider(&cfg, &empty)
        .err()
        .expect("missing secret must fail");
    assert_eq!(
        SyncNotice::from_sync_error(&err),
        Some(SyncNotice::MissingS3SecretKey)
    );

    // Access Key ID missing, Secret Access Key present:
    cfg.s3_access_key_id.clear();
    let mut with_secret = ProviderSecrets::default();
    with_secret.s3_secret_access_key = "secret-only".to_string();
    let err_ak = build_provider(&cfg, &with_secret)
        .err()
        .expect("missing access key must fail");
    assert_eq!(
        SyncNotice::from_sync_error(&err_ak),
        Some(SyncNotice::MissingS3AccessKey)
    );

    // Both missing:
    let err_both = build_provider(&cfg, &empty)
        .err()
        .expect("missing both must fail");
    assert_eq!(
        SyncNotice::from_sync_error(&err_both),
        Some(SyncNotice::MissingS3Credentials)
    );
}

#[tokio::test]
async fn corrupted_remote_payload_is_rejected_on_push_and_pull_instead_of_silent_overwrite() {
    let sync_dir =
        std::env::temp_dir().join(format!("pawsh-sync-corrupt-{}", uuid::Uuid::new_v4()));
    let dev_root = std::env::temp_dir().join(format!("pawsh-dev-corrupt-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&sync_dir).unwrap();
    std::fs::create_dir_all(&dev_root).unwrap();

    // Plant a corrupted JSON file where the remote sync envelope lives.
    let remote_file = sync_dir.join("pawsh-sync.enc.json");
    std::fs::write(&remote_file, b"{corrupted-envelope-garbage").unwrap();

    let provider =
        LocalFolderProvider::new(&sync_dir.to_string_lossy(), "pawsh-sync.enc.json").unwrap();
    let cfg = CloudSyncConfig {
        provider: ProviderKind::LocalFolder,
        folder_path: sync_dir.to_string_lossy().to_string(),
        folder_filename: "pawsh-sync.enc.json".to_string(),
        ..CloudSyncConfig::default()
    };
    let pass = Zeroizing::new("strong-sync-passphrase-123".to_string());
    let snap = MockSnapshotProvider {
        table: toml::from_str("[terminal]\nfont_size = 14.0\n").unwrap(),
        root: dev_root.clone(),
    };

    // 1. Pull MUST reject corrupted remote payload with explicit Error.
    let pull_res = execute_pull(&provider, &cfg, &pass, &snap, false).await;
    assert!(
        matches!(pull_res, PullOutcome::Error(ref msg) if msg.contains("invalid encrypted sync envelope")),
        "expected explicit error on corrupted remote pull"
    );

    // 2. Non-forced push MUST reject corrupted remote payload instead of silently overwriting it!
    let push_res = execute_push(&provider, &cfg, &pass, &snap, false, KdfParams::TEST_FAST).await;
    assert!(
        matches!(push_res, PushOutcome::Error(ref msg) if msg.contains("corrupted")),
        "expected explicit error on non-forced push over corrupted remote"
    );
    assert_eq!(
        std::fs::read(&remote_file).unwrap(),
        b"{corrupted-envelope-garbage",
        "corrupted remote file must not be overwritten without force"
    );

    // 3. Decrypt helper also returns explicit Err (never silent default) on corrupted bytes.
    let dec_err = decrypt_remote_to_snapshot(
        b"{bad",
        &pass,
        &snap.current_config_table().1,
        cfg.scopes,
        false,
    )
    .expect_err("decrypt_remote_to_snapshot must error on corrupted bytes");
    assert!(dec_err.contains("corrupted"));

    let _ = std::fs::remove_dir_all(&sync_dir);
    let _ = std::fs::remove_dir_all(&dev_root);
}

#[tokio::test]
async fn encrypted_history_scope_roundtrip_idempotent_two_machine_merge_and_corrupted_rejection() {
    use crate::crypto::{VaultAadContext, encrypt_vault_envelope_with_kek};
    use crate::vault::SCOPE_HISTORY;
    use pawsh_core::{HistoryPrivacyPolicy, HistoryService, HistoryServiceConfig, NewHistoryEntry};

    let sync_dir = std::env::temp_dir().join(format!("pawsh-sync-hist-{}", uuid::Uuid::new_v4()));
    let dev_a_root =
        std::env::temp_dir().join(format!("pawsh-sync-hista-{}", uuid::Uuid::new_v4()));
    let dev_b_root =
        std::env::temp_dir().join(format!("pawsh-sync-histb-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dev_a_root).expect("create dev_a");
    std::fs::create_dir_all(&dev_b_root).expect("create dev_b");

    let rt = tokio::runtime::Handle::current();
    let make_svc = |root: &Path| {
        let mut cfg = HistoryServiceConfig::new(
            root.join("history.redb"),
            1_000,
            HistoryPrivacyPolicy::default(),
        );
        cfg.import_shell_history_on_first_run = false;
        HistoryService::start(cfg, &rt)
    };

    let svc_a = make_svc(&dev_a_root);
    let svc_b = make_svc(&dev_b_root);
    svc_a.wait_ready().await;
    svc_b.wait_ready().await;

    // Machine A records a normal command + a secret-bearing command (redacted via P1.5!).
    assert!(svc_a.record_async(NewHistoryEntry {
        raw_command: "cargo test --workspace".to_string(),
        started_with_space: false,
        cwd: "/repo/pawsh".to_string(),
        host: "laptop-a".to_string(),
        shell: "zsh".to_string(),
        exit_code: Some(0),
        duration_ms: Some(420),
        timestamp_ms: 1_700_000_001_000,
    }));
    assert!(svc_a.record_async(NewHistoryEntry {
            raw_command: "curl -H 'Authorization: Bearer ghp_1234567890abcdef1234567890abcdef1234' https://api.example.com".to_string(),
            started_with_space: false,
            cwd: "/repo/pawsh".to_string(),
            host: "laptop-a".to_string(),
            shell: "zsh".to_string(),
            exit_code: Some(0),
            duration_ms: Some(100),
            timestamp_ms: 1_700_000_002_000,
        }));
    svc_a.flush().await.expect("flush svc_a");

    // Machine B already has its own distinct command plus a duplicate of Machine A's command.
    assert!(svc_b.record_async(NewHistoryEntry {
        raw_command: "cargo test --workspace".to_string(),
        started_with_space: false,
        cwd: "/repo/pawsh".to_string(),
        host: "laptop-a".to_string(),
        shell: "zsh".to_string(),
        exit_code: Some(0),
        duration_ms: Some(420),
        timestamp_ms: 1_700_000_001_000,
    }));
    assert!(svc_b.record_async(NewHistoryEntry {
        raw_command: "git status -sb".to_string(),
        started_with_space: false,
        cwd: "/work/app".to_string(),
        host: "desktop-b".to_string(),
        shell: "bash".to_string(),
        exit_code: Some(0),
        duration_ms: Some(15),
        timestamp_ms: 1_700_000_003_000,
    }));
    svc_b.flush().await.expect("flush svc_b");

    let provider = LocalFolderProvider::new(&sync_dir.to_string_lossy(), "pawsh-hist-sync.json")
        .expect("folder provider");
    let pass = Zeroizing::new("history-sync-passphrase-2026".to_string());

    // History scope is strictly opt-in (false by default)!
    let mut cfg_a = CloudSyncConfig::default();
    assert!(!cfg_a.scopes.history);
    cfg_a.scopes.history = true;
    cfg_a.scopes.core_terminal = false;
    cfg_a.scopes.appearance = false;
    cfg_a.scopes.plugins = false;
    cfg_a.device_name = "laptop-a".to_string();

    let snap_a = MockSnapshotProvider {
        table: toml::Table::new(),
        root: dev_a_root.clone(),
    };
    let snap_b = MockSnapshotProvider {
        table: toml::Table::new(),
        root: dev_b_root.clone(),
    };

    // 1. Machine A pushes encrypted history-only bundle.
    let PushOutcome::Pushed {
        envelope_hash: hash_1,
        revision: 1,
        ..
    } = execute_push_full(
        &provider,
        &cfg_a,
        &pass,
        &snap_a,
        None,
        None,
        Some(svc_a.as_ref()),
        None,
        None,
        None,
        false,
        KdfParams::TEST_FAST,
        false,
    )
    .await
    else {
        panic!("expected history push from machine A to succeed");
    };

    // Verify remote JSON on disk is encrypted and leaks ZERO plaintext commands or tokens!
    let on_disk = std::fs::read_to_string(sync_dir.join("pawsh-hist-sync.json"))
        .expect("read encrypted sync file");
    assert!(!on_disk.contains("cargo test --workspace"));
    assert!(!on_disk.contains("ghp_1234567890abcdef1234567890abcdef1234"));
    assert!(on_disk.contains("\"history\""));

    // 2. Machine B pulls and merges idempotently (no duplicate of `cargo test --workspace`!).
    let mut cfg_b = cfg_a.clone();
    cfg_b.device_name = "desktop-b".to_string();
    let PullOutcome::Pulled { revision: 1, .. } = execute_pull_full(
        &provider,
        &cfg_b,
        &pass,
        &snap_b,
        None,
        None,
        Some(svc_b.as_ref()),
        None,
        None,
        false,
    )
    .await
    else {
        panic!("expected history pull on machine B to succeed");
    };

    assert_eq!(svc_b.cached_len(), 3);
    let b_records = svc_b.recent_records(10);
    assert!(b_records.iter().all(|r| {
        !r.command
            .contains("ghp_1234567890abcdef1234567890abcdef1234")
    }));
    assert!(b_records.iter().any(|r| {
        r.command.contains("[REDACTED_GITHUB_TOKEN]")
            || r.command.contains("[REDACTED_TOKEN]")
            || r.command.contains("[REDACTED]")
    }));

    // Repeating the exact same pull MUST produce zero duplicates!
    let PullOutcome::Pulled { revision: 1, .. } = execute_pull_full(
        &provider,
        &cfg_b,
        &pass,
        &snap_b,
        None,
        None,
        Some(svc_b.as_ref()),
        None,
        None,
        false,
    )
    .await
    else {
        panic!("expected repeated idempotent pull on machine B to succeed");
    };
    assert_eq!(svc_b.cached_len(), 3);

    // 3. Machine B pushes merged state back; Machine A pulls -> both converge to 3 records!
    cfg_b.last_synced_hash = Some(hash_1);
    cfg_b.last_synced_revision = 1;
    let PushOutcome::Pushed { revision: 2, .. } = execute_push_full(
        &provider,
        &cfg_b,
        &pass,
        &snap_b,
        None,
        None,
        Some(svc_b.as_ref()),
        None,
        None,
        None,
        false,
        KdfParams::TEST_FAST,
        false,
    )
    .await
    else {
        panic!("expected push from machine B to succeed");
    };

    let PullOutcome::Pulled { revision: 2, .. } = execute_pull_full(
        &provider,
        &cfg_a,
        &pass,
        &snap_a,
        None,
        None,
        Some(svc_a.as_ref()),
        None,
        None,
        false,
    )
    .await
    else {
        panic!("expected pull on machine A to succeed");
    };
    assert_eq!(svc_a.cached_len(), 3);

    // 4. Corrupted history payload inside a legitimately encrypted vault envelope MUST be
    //    rejected with an explicit error (NEVER silently dropped!).
    let mut bundle: EncryptedVaultBundle = serde_json::from_str(&on_disk).expect("parse bundle");
    let salt_bytes =
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &bundle.salt_b64)
            .expect("decode salt");
    let salt: [u8; 16] = salt_bytes.try_into().expect("salt len 16");
    let kek = crate::crypto::derive_vault_master_kek(&pass, &salt, bundle.kdf_params)
        .expect("derive kek");
    let bad_env = encrypt_vault_envelope_with_kek(
            b"{\"schema_version\":1,\"snapshot\":{\"schema_version\":1,\"exported_at_ms\":1,\"records\":[{\"id\":1,\"command\":\"   \",\"cwd\":\"/\",\"host\":\"h\",\"shell\":\"sh\",\"exit_code\":0,\"duration_ms\":1,\"timestamp_ms\":1}]}}",
            &kek,
            &salt,
            bundle.kdf_params,
            VaultAadContext {
                vault_id: bundle.vault_id.clone(),
                namespace: bundle.namespace.clone(),
                scope: SCOPE_HISTORY.to_string(),
                schema_version: crate::vault::VAULT_HISTORY_SCHEMA_VERSION,
                revision_id: bundle.revision_id.clone(),
                revision: bundle.revision,
                device_id: bundle.device_id.clone(),
                device_name: bundle.device_name.clone(),
                updated_at: bundle.updated_at.clone(),
            },
            bundle.cipher,
        )
        .expect("encrypt malformed history payload");
    bundle
        .encrypted_scopes
        .insert(SCOPE_HISTORY.to_string(), bad_env);
    let corrupted_bytes = serde_json::to_vec(&bundle).expect("serialize tampered bundle");
    std::fs::write(sync_dir.join("pawsh-hist-sync.json"), corrupted_bytes)
        .expect("write corrupted bundle");

    let corrupt_pull = execute_pull_full(
        &provider,
        &cfg_b,
        &pass,
        &snap_b,
        None,
        None,
        Some(svc_b.as_ref()),
        None,
        None,
        false,
    )
    .await;
    assert!(
        matches!(corrupt_pull, PullOutcome::Error(ref msg) if msg.contains("corrupted history payload")),
        "expected explicit error for corrupted history sync payload"
    );

    // 5. Coordinator hot-disable clears history_service cleanly.
    let coord = CloudSyncCoordinator::default();
    coord.set_history_service(Some(Arc::clone(&svc_a)));
    assert!(coord.inner.read().history_service.is_some());
    coord.deactivate_and_lock();
    assert!(coord.inner.read().history_service.is_none());

    let _ = std::fs::remove_dir_all(&sync_dir);
    let _ = std::fs::remove_dir_all(&dev_a_root);
    let _ = std::fs::remove_dir_all(&dev_b_root);
}
