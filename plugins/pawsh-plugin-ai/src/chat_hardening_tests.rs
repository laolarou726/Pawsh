//! P3.5 Domain 4: Comprehensive chat persistence (`chat.rs` & `chat_ops.rs`) hardening tests:
//! plaintext `0o600` atomic round-trip, vault-encrypted AES-256-GCM + HKDF + AAD round-trip,
//! wrong vault key / tampered ciphertext / tampered AAD / truncated JSON / invalid schema version
//! without clobbering disk, no-downgrade guard, per-session vs per-workspace isolation,
//! rename/delete/reopen persistence lifecycle, and hot-disable key-cache wipe.

use crate::chat::{
    ChatConversation, ChatPersistenceError, ChatScope, ChatScopeKind, ChatStorageMode, ChatStore,
    ChatTurn, MAX_CHAT_HISTORY_FILE_BYTES, chat_history_path, load_chat_history_file,
    save_chat_history_file,
};
use crate::config::AiConfig;
use crate::credentials::AiCredentialVault;
use crate::service::AiAssistantService;
use crate::state::{AiCoordinator, AiMessage};
use crate::{AiPlugin, AiUiPlugin, PLUGIN_ID};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use parking_lot::RwLock;
use pawsh_core::{PluginId, SessionId};
use pawsh_plugin_api::{LocalVaultKeyProvider, PawshPlugin, PluginDeactivateContext};
use pawsh_ssh::credentials::InMemoryCredentialStore;
use ring::hkdf::{HKDF_SHA256, KeyType, Salt as HkdfSalt};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use zeroize::Zeroizing;

struct Hkdf32;
impl KeyType for Hkdf32 {
    fn len(&self) -> usize {
        32
    }
}

struct TestVaultProvider {
    unlocked: AtomicBool,
    epoch: AtomicU64,
    secret: RwLock<Vec<u8>>,
}

impl TestVaultProvider {
    fn new(secret: &[u8], unlocked: bool) -> Self {
        Self {
            unlocked: AtomicBool::new(unlocked),
            epoch: AtomicU64::new(1),
            secret: RwLock::new(secret.to_vec()),
        }
    }

    fn lock(&self) {
        self.unlocked.store(false, Ordering::Release);
        self.epoch.fetch_add(1, Ordering::AcqRel);
    }

    fn unlock(&self) {
        self.unlocked.store(true, Ordering::Release);
        self.epoch.fetch_add(1, Ordering::AcqRel);
    }

    fn set_secret(&self, next: &[u8]) {
        *self.secret.write() = next.to_vec();
        self.epoch.fetch_add(1, Ordering::AcqRel);
    }
}

impl LocalVaultKeyProvider for TestVaultProvider {
    fn is_vault_unlocked(&self) -> bool {
        self.unlocked.load(Ordering::Acquire)
    }

    fn vault_unlock_epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    fn derive_local_key(&self, domain: &str, salt: &[u8]) -> Option<Zeroizing<[u8; 32]>> {
        if !self.is_vault_unlocked() {
            return None;
        }
        let secret = self.secret.read();
        let prk = HkdfSalt::new(HKDF_SHA256, salt).extract(&secret);
        let info = [domain.as_bytes()];
        let okm = prk.expand(&info, Hkdf32).ok()?;
        let mut key = Zeroizing::new([0u8; 32]);
        okm.fill(key.as_mut()).ok()?;
        Some(key)
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "pawsh-ai-chat-harden-{tag}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&d).expect("create temp dir");
    d
}

fn make_chat_harness(
    root: PathBuf,
    vault: Option<Arc<dyn LocalVaultKeyProvider>>,
) -> (Arc<AiCoordinator>, AiPlugin, AiUiPlugin) {
    let store = Arc::new(InMemoryCredentialStore::new());
    let active = Arc::new(RwLock::new(true));
    let config = Arc::new(RwLock::new(AiConfig::default()));
    let service = Arc::new(AiAssistantService::new(
        Arc::clone(&active),
        Arc::clone(&config),
        AiCredentialVault::with_store(store),
    ));
    let coord = Arc::new(AiCoordinator::new(Arc::clone(&service), active, config));
    coord.set_config_root(root);
    *coord.vault_key_provider.write() = vault;
    let domain = AiPlugin {
        coordinator: Arc::clone(&coord),
        service,
    };
    let ui = AiUiPlugin::new(Arc::clone(&coord));
    (coord, domain, ui)
}

#[test]
fn plaintext_0600_atomic_roundtrip_and_vault_encrypted_fresh_nonce_salt_per_save() {
    let dir = temp_dir("roundtrip");
    let path = chat_history_path(&dir);

    let mut conv = ChatConversation::new("Disk Triage", ChatScope::Workspace);
    conv.push_turn(ChatTurn::user(
        "df -h shows 99% full".to_string(),
        Some("[Attached Working Directory]\n/var/log".to_string()),
        vec!["CWD".to_string()],
    ));
    conv.push_turn(ChatTurn::assistant(
        "Run `du -sh /var/log/* | sort -h`".to_string(),
        Some("Check biggest directories first".to_string()),
        false,
        None,
    ));
    let list = vec![conv];

    // 1. Plaintext atomic round-trip + 0o600 permissions + no stray temp files
    let mut cache = None;
    let mode = save_chat_history_file(&path, &list, None, &mut cache).expect("save plain");
    assert_eq!(mode, ChatStorageMode::Plaintext);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perm = std::fs::metadata(&path).expect("stat").permissions().mode() & 0o777;
        assert_eq!(perm, 0o600);
    }
    let dir_entries: Vec<_> = std::fs::read_dir(path.parent().expect("ai dir"))
        .expect("read_dir")
        .filter_map(Result::ok)
        .collect();
    assert_eq!(
        dir_entries.len(),
        1,
        "atomic write must leave no temp files"
    );

    let loaded = load_chat_history_file(&path, None, &mut cache).expect("load plain");
    assert_eq!(loaded.storage_mode, ChatStorageMode::Plaintext);
    assert_eq!(loaded.conversations, list);

    // 2. Vault-encrypted AES-256-GCM + HKDF + AAD: two consecutive saves of IDENTICAL plaintext
    //    MUST produce fresh random wrap_salt & nonce & distinct ciphertexts!
    let vault = TestVaultProvider::new(b"strong-vault-passphrase", true);
    let m1 = save_chat_history_file(&path, &list, Some(&vault), &mut cache).expect("enc save 1");
    assert_eq!(m1, ChatStorageMode::VaultEncrypted);
    let env1: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).expect("read 1")).expect("json 1");

    let m2 = save_chat_history_file(&path, &list, Some(&vault), &mut cache).expect("enc save 2");
    assert_eq!(m2, ChatStorageMode::VaultEncrypted);
    let env2: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).expect("read 2")).expect("json 2");

    assert_ne!(env1["wrap_salt_b64"], env2["wrap_salt_b64"]);
    assert_ne!(env1["nonce_b64"], env2["nonce_b64"]);
    assert_ne!(env1["ciphertext_b64"], env2["ciphertext_b64"]);
    let raw2 = std::fs::read_to_string(&path).expect("raw 2");
    assert!(!raw2.contains("Disk Triage"));
    assert!(!raw2.contains("du -sh /var/log/*"));

    // Decrypting cold (empty cache) succeeds identically
    cache = None;
    let dec = load_chat_history_file(&path, Some(&vault), &mut cache).expect("decrypt");
    assert_eq!(dec.storage_mode, ChatStorageMode::VaultEncrypted);
    assert_eq!(dec.conversations, list);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn encrypted_tamper_wrong_key_aad_mutation_truncated_json_and_invalid_schema_never_clobber_disk() {
    let dir = temp_dir("tamper");
    let path = chat_history_path(&dir);
    let vault = TestVaultProvider::new(b"vault-pass-alpha", true);

    let conv = ChatConversation::new("Protected Chat", ChatScope::Workspace);
    let mut cache = None;
    save_chat_history_file(&path, &[conv], Some(&vault), &mut cache).expect("save encrypted");
    let valid_bytes = std::fs::read(&path).expect("read valid");

    // 1. Wrong vault key -> DecryptFailed, disk untouched
    let wrong_vault = TestVaultProvider::new(b"vault-pass-wrong", true);
    let mut c2 = None;
    let err = load_chat_history_file(&path, Some(&wrong_vault), &mut c2)
        .expect_err("wrong vault key must fail");
    assert!(matches!(err, ChatPersistenceError::DecryptFailed(_)));
    assert_eq!(std::fs::read(&path).expect("still valid"), valid_bytes);

    // 2. Tampering with EVERY authenticated header field (kdf_salt_b64, wrap_salt_b64, nonce_b64)
    //    AND ciphertext_b64 MUST fail AEAD verification with DecryptFailed!
    for field in [
        "kdf_salt_b64",
        "wrap_salt_b64",
        "nonce_b64",
        "ciphertext_b64",
    ] {
        let mut parsed: serde_json::Value = serde_json::from_slice(&valid_bytes).expect("json");
        let orig = parsed[field].as_str().expect("b64 field").to_string();
        let mut raw = BASE64.decode(orig.as_bytes()).expect("decode");
        raw[0] ^= 0x01;
        parsed[field] = serde_json::Value::String(BASE64.encode(&raw));
        let tampered_bytes = serde_json::to_vec(&parsed).expect("ser");
        std::fs::write(&path, &tampered_bytes).expect("write tampered");

        let mut tmp_cache = None;
        let err = load_chat_history_file(&path, Some(&vault), &mut tmp_cache)
            .expect_err("tampered field must fail AEAD");
        assert!(
            matches!(err, ChatPersistenceError::DecryptFailed(_)),
            "tampering `{field}` expected DecryptFailed, got {err:?}"
        );
        assert_eq!(
            std::fs::read(&path).expect("disk untouched"),
            tampered_bytes
        );
    }

    // 3. Invalid schema versions & unsupported cipher/KDF/format/truncated JSON -> CorruptFile
    let corrupt_payloads: &[(&str, Vec<u8>)] = &[
        (
            "truncated_json",
            b"{\"format\":\"pawsh-ai-chat-plain\",\"version\":1,\"conversations\":[{\"id\":\"x".to_vec(),
        ),
        (
            "plain_wrong_version",
            br#"{"format":"pawsh-ai-chat-plain","version":99,"conversations":[]}"#.to_vec(),
        ),
        (
            "enc_wrong_version",
            br#"{"format":"pawsh-ai-chat-encrypted","version":2,"cipher":"aes-256-gcm","kdf":"cloud-sync-vault-v1","kdf_salt_b64":"","wrap_salt_b64":"","nonce_b64":"","ciphertext_b64":""}"#.to_vec(),
        ),
        (
            "enc_wrong_cipher",
            br#"{"format":"pawsh-ai-chat-encrypted","version":1,"cipher":"chacha20-poly1305","kdf":"cloud-sync-vault-v1","kdf_salt_b64":"","wrap_salt_b64":"","nonce_b64":"","ciphertext_b64":""}"#.to_vec(),
        ),
        (
            "enc_wrong_kdf",
            br#"{"format":"pawsh-ai-chat-encrypted","version":1,"cipher":"aes-256-gcm","kdf":"unknown-kdf","kdf_salt_b64":"","wrap_salt_b64":"","nonce_b64":"","ciphertext_b64":""}"#.to_vec(),
        ),
        (
            "unknown_format",
            br#"{"format":"some-other-format","version":1}"#.to_vec(),
        ),
        (
            "missing_format",
            br#"{"version":1,"conversations":[]}"#.to_vec(),
        ),
    ];

    for (label, bytes) in corrupt_payloads {
        std::fs::write(&path, bytes).expect("write corrupt");
        let mut c = None;
        let err = load_chat_history_file(&path, Some(&vault), &mut c)
            .expect_err("corrupt payload must fail");
        assert!(
            matches!(err, ChatPersistenceError::CorruptFile(_)),
            "case `{label}` expected CorruptFile, got {err:?}"
        );
        assert_eq!(
            std::fs::read(&path).expect("read after error"),
            *bytes,
            "case `{label}` must not clobber disk file"
        );
    }

    // 4. Oversized file (> MAX_CHAT_HISTORY_FILE_BYTES) rejected cleanly before JSON parsing
    let oversized = vec![b' '; MAX_CHAT_HISTORY_FILE_BYTES + 16];
    std::fs::write(&path, &oversized).expect("write oversized");
    let mut c = None;
    let err =
        load_chat_history_file(&path, Some(&vault), &mut c).expect_err("oversized file must fail");
    assert!(matches!(err, ChatPersistenceError::CorruptFile(_)));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn no_downgrade_guard_refuses_plaintext_overwrite_after_vault_locks() {
    let dir = temp_dir("no-downgrade");
    let path = chat_history_path(&dir);
    let vault = Arc::new(TestVaultProvider::new(b"vault-secret", true));

    let mut conv = ChatConversation::new("Confidential Ops", ChatScope::Workspace);
    conv.push_turn(ChatTurn::user(
        "run migration".to_string(),
        None,
        Vec::new(),
    ));

    let mut cache = None;
    save_chat_history_file(&path, &[conv], Some(vault.as_ref()), &mut cache)
        .expect("initial encrypted save");
    let encrypted_bytes = std::fs::read(&path).expect("read encrypted");

    // Vault locks -> direct save with locked vault OR with `vault = None` MUST refuse downgrade!
    vault.lock();
    assert_eq!(
        save_chat_history_file(&path, &[], Some(vault.as_ref()), &mut cache),
        Err(ChatPersistenceError::VaultLocked)
    );
    assert_eq!(
        save_chat_history_file(&path, &[], None, &mut cache),
        Err(ChatPersistenceError::VaultLocked)
    );
    assert_eq!(
        std::fs::read(&path).expect("disk unchanged"),
        encrypted_bytes
    );

    // Unlocking vault allows reading & saving encrypted again; rotating to wrong key fails cleanly
    vault.unlock();
    let reloaded = load_chat_history_file(&path, Some(vault.as_ref()), &mut cache)
        .expect("reloaded after unlock");
    assert_eq!(reloaded.conversations.len(), 1);
    assert_eq!(reloaded.conversations[0].title, "Confidential Ops");

    vault.set_secret(b"other-secret");
    assert!(matches!(
        load_chat_history_file(&path, Some(vault.as_ref()), &mut cache),
        Err(ChatPersistenceError::DecryptFailed(_))
    ));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn per_session_vs_workspace_isolation_rename_delete_reopen_and_hot_disable_cache_wipe() {
    let dir = temp_dir("crud-reopen");
    let vault = Arc::new(TestVaultProvider::new(b"reopen-vault-key", true));
    let s1 = SessionId::new();
    let s2 = SessionId::new();

    // Session 1: Create conversations across Workspace, Session 1, and Session 2, rename & delete
    let (ws_keep_id, s1_id) = {
        let (coord, mut domain, ui_plugin) = make_chat_harness(
            dir.clone(),
            Some(Arc::clone(&vault) as Arc<dyn LocalVaultKeyProvider>),
        );
        coord.ui.write().active_context.session_id = Some(s1);
        coord.ui.write().chat.loaded_from_disk = true;

        // Create two Workspace conversations: rename one, delete the other
        let _ = ui_plugin.process_message(AiMessage::SetChatScope(ChatScopeKind::Workspace));
        let _ = ui_plugin.process_message(AiMessage::NewConversation);
        let ws_keep_id = coord
            .ui
            .read()
            .chat
            .active_workspace_id
            .clone()
            .expect("ws keep");
        let _ = ui_plugin.process_message(AiMessage::StartRenameConversation);
        coord
            .ui
            .write()
            .inputs
            .chat_rename
            .set_text("Renamed Workspace Thread".to_string());
        let _ = ui_plugin.process_message(AiMessage::ConfirmRenameConversation);
        assert_eq!(
            coord
                .ui
                .read()
                .chat
                .conversation_by_id(&ws_keep_id)
                .expect("renamed")
                .title,
            "Renamed Workspace Thread"
        );

        let _ = ui_plugin.process_message(AiMessage::NewConversation);
        let ws_del_id = coord
            .ui
            .read()
            .chat
            .active_workspace_id
            .clone()
            .expect("ws del");
        let _ = ui_plugin.process_message(AiMessage::ConfirmDeleteConversation(ws_del_id.clone()));
        assert!(
            coord
                .ui
                .read()
                .chat
                .conversation_by_id(&ws_del_id)
                .is_none()
        );

        // Create isolated Session 1 and Session 2 conversations
        let _ = ui_plugin.process_message(AiMessage::SetChatScope(ChatScopeKind::Session));
        let _ = ui_plugin.process_message(AiMessage::NewConversation);
        let s1_id = coord
            .ui
            .read()
            .chat
            .active_id_for_scope(ChatScope::Session { session_id: s1 })
            .expect("s1 conv")
            .to_string();

        coord.ui.write().active_context.session_id = Some(s2);
        let _ = ui_plugin.process_message(AiMessage::NewConversation);
        let s2_id = coord
            .ui
            .read()
            .chat
            .active_id_for_scope(ChatScope::Session { session_id: s2 })
            .expect("s2 conv")
            .to_string();
        assert_ne!(s1_id, s2_id);

        // Verify forget_closed_session clears transient pointer without wiping workspace chats
        coord.ui.write().chat.forget_closed_session(s2);
        assert!(!coord.ui.read().chat.active_session_ids.contains_key(&s2));
        assert_eq!(
            coord
                .ui
                .read()
                .chat
                .conversations_in_scope(ChatScope::Workspace)
                .len(),
            1
        );

        // Verify vault key cache was populated during persistence, then wiped on hot-disable!
        assert!(coord.chat_vault_key_cache.lock().is_some());
        let mut ctx = PluginDeactivateContext {
            plugin_id: PluginId::from(PLUGIN_ID),
        };
        domain.deactivate(&mut ctx).expect("hot-disable");
        assert!(
            coord.chat_vault_key_cache.lock().is_none(),
            "hot-disable MUST wipe cached vault key immediately"
        );
        assert_eq!(coord.ui.read().chat.conversations.len(), 0);

        (ws_keep_id, s1_id)
    };

    // Reopen fresh coordinator from disk -> renamed title, deletion, and session scopes persisted!
    let (coord2, _domain2, _ui2) = make_chat_harness(
        dir.clone(),
        Some(Arc::clone(&vault) as Arc<dyn LocalVaultKeyProvider>),
    );
    coord2.load_chat_history_async(true);
    let ui = coord2.ui.read();
    assert_eq!(ui.chat.storage_mode, ChatStorageMode::VaultEncrypted);
    assert!(ui.chat.persistence_error.is_none());
    assert_eq!(
        ui.chat.conversations_in_scope(ChatScope::Workspace).len(),
        1
    );
    assert_eq!(
        ui.chat
            .conversation_by_id(&ws_keep_id)
            .expect("reopened ws conv")
            .title,
        "Renamed Workspace Thread"
    );
    assert!(ui.chat.conversation_by_id(&s1_id).is_some());
    assert_eq!(
        ui.chat
            .conversations_in_scope(ChatScope::Session { session_id: s1 })
            .len(),
        1
    );

    // Pure ChatStore scope resolution check when active_session is None falls back to Workspace
    let mut store = ChatStore {
        active_scope: ChatScopeKind::Session,
        ..ChatStore::default()
    };
    assert_eq!(store.resolved_scope(None), ChatScope::Workspace);
    assert_eq!(
        store.resolved_scope(Some(s1)),
        ChatScope::Session { session_id: s1 }
    );
    assert!(!store.select_conversation("nonexistent-id"));

    let _ = std::fs::remove_dir_all(&dir);
}
