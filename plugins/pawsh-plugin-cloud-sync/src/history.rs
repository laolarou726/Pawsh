//! Bounded zero-knowledge encrypted Snapshot Revision History & Safe Rollback engine.
//!
//! Security & safety invariants:
//! - Every stored snapshot payload is encrypted with Argon2id + domain-separated HKDF-SHA256 +
//!   AEAD (`AES-256-GCM` or `ChaCha20-Poly1305`) via [`VaultEncryptedEnvelope`], so ZERO plaintext
//!   secrets or settings are ever persisted in local history files on disk.
//! - Retention is strictly bounded (`5..=100`, default `32`), evicting oldest entries first.
//! - One-click rollback ALWAYS authenticates & decrypts the target snapshot BEFORE mutating state
//!   and creates a [`SnapshotReason::PreRollbackBackup`] safety snapshot of the current local state
//!   first so rollbacks are always reversible!

use crate::PLUGIN_ID;
use crate::conflict::SyncDocumentSnapshot;
use crate::crypto::{
    CryptoError, KdfParams, VaultAadContext, VaultCipher, VaultEncryptedEnvelope,
    decrypt_vault_envelope_checked, encrypt_vault_envelope_with_kdf, write_private_file_atomic,
};
use crate::i18n::CloudSyncKey;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;
use zeroize::Zeroizing;

pub const HISTORY_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_MAX_SNAPSHOTS: usize = 32;
pub const MIN_MAX_SNAPSHOTS: usize = 5;
pub const MAX_MAX_SNAPSHOTS: usize = 100;
pub const HISTORY_SCOPE_NAME: &str = "revision_snapshot";

/// Lifecycle trigger explaining why a snapshot revision was captured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotReason {
    PrePush,
    PostPush,
    PrePull,
    PostPull,
    PreMerge,
    PreRollbackBackup,
    ManualCheckpoint,
}

impl SnapshotReason {
    #[must_use]
    pub const fn message_key(self) -> CloudSyncKey {
        match self {
            Self::PrePush => CloudSyncKey::HistoryReasonPrePush,
            Self::PostPush => CloudSyncKey::HistoryReasonPostPush,
            Self::PrePull => CloudSyncKey::HistoryReasonPrePull,
            Self::PostPull => CloudSyncKey::HistoryReasonPostPull,
            Self::PreMerge => CloudSyncKey::HistoryReasonPreMerge,
            Self::PreRollbackBackup => CloudSyncKey::HistoryReasonPreRollback,
            Self::ManualCheckpoint => CloudSyncKey::HistoryReasonManual,
        }
    }

    #[must_use]
    pub const fn i18n_key(self) -> &'static str {
        self.message_key().key()
    }
}

/// Non-secret item count summary stored in snapshot metadata for quick inspection without decrypting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotItemSummary {
    pub settings_sections: usize,
    pub ssh_hosts: usize,
    pub ssh_tunnels: usize,
    pub credentials: usize,
    pub ssh_keys: usize,
    pub contributor_scopes: usize,
    pub custom_themes: usize,
}

impl SnapshotItemSummary {
    #[must_use]
    pub fn from_snapshot(snap: &SyncDocumentSnapshot) -> Self {
        let ssh_hosts = snap
            .config_json
            .get("plugins")
            .and_then(|p| p.get("settings"))
            .and_then(|s| s.get("pawsh.ssh"))
            .and_then(|ssh| ssh.get("hosts"))
            .and_then(serde_json::Value::as_array)
            .map_or(0, Vec::len);
        let ssh_tunnels = snap
            .config_json
            .get("plugins")
            .and_then(|p| p.get("settings"))
            .and_then(|s| s.get("pawsh.ssh_tunnels"))
            .and_then(|t| t.get("tunnels"))
            .and_then(serde_json::Value::as_array)
            .map_or(0, Vec::len);
        Self {
            settings_sections: snap.config_json.len(),
            ssh_hosts,
            ssh_tunnels,
            credentials: snap.credentials.len(),
            ssh_keys: snap.ssh_keys.len(),
            contributor_scopes: snap.contributors.len(),
            custom_themes: snap.custom_themes.len(),
        }
    }
}

/// Single revision entry stored in [`RevisionHistoryStore`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionSnapshotEntry {
    pub snapshot_id: String,
    pub vault_id: String,
    pub namespace: String,
    pub revision: u64,
    pub timestamp: String,
    pub device_id: String,
    pub author_label: String,
    pub reason: SnapshotReason,
    pub scopes: Vec<String>,
    pub item_summary: SnapshotItemSummary,
    /// SHA-256 hex digest of canonical plaintext snapshot.
    pub content_hash: String,
    /// Zero-knowledge AEAD encrypted snapshot payload.
    pub encrypted_envelope: VaultEncryptedEnvelope,
}

/// Result of a safe rollback operation, including the automatically created safety backup entry.
pub struct RollbackResult {
    pub restored_snapshot: SyncDocumentSnapshot,
    pub target_entry: RevisionSnapshotEntry,
    pub safety_backup_entry: RevisionSnapshotEntry,
}

/// Parameters for recording a new encrypted snapshot into [`RevisionHistoryStore`].
#[derive(Clone, Debug)]
pub struct RecordSnapshotParams {
    pub revision: u64,
    pub device_id: String,
    pub author_label: String,
    pub reason: SnapshotReason,
    pub scopes: Vec<String>,
    pub cipher: VaultCipher,
    pub kdf_params: KdfParams,
}

/// Bounded encrypted snapshot revision history store for a single vault (`personal` or `team/<id>`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RevisionHistoryStore {
    pub schema_version: u32,
    pub vault_id: String,
    pub namespace: String,
    pub max_entries: usize,
    /// Snapshots ordered newest-first (`entries[0]` is most recent).
    pub entries: Vec<RevisionSnapshotEntry>,
}

impl RevisionHistoryStore {
    pub fn new(
        vault_id: impl Into<String>,
        namespace: impl Into<String>,
        max_entries: usize,
    ) -> Self {
        Self {
            schema_version: HISTORY_SCHEMA_VERSION,
            vault_id: vault_id.into(),
            namespace: namespace.into(),
            max_entries: max_entries.clamp(MIN_MAX_SNAPSHOTS, MAX_MAX_SNAPSHOTS),
            entries: Vec::new(),
        }
    }

    pub fn set_max_entries(&mut self, max_entries: usize) {
        self.max_entries = max_entries.clamp(MIN_MAX_SNAPSHOTS, MAX_MAX_SNAPSHOTS);
        self.enforce_retention();
    }

    fn enforce_retention(&mut self) {
        if self.entries.len() > self.max_entries {
            self.entries.truncate(self.max_entries);
        }
    }

    /// Encrypts `snapshot` with Argon2id + HKDF-SHA256 + AEAD and prepends it to bounded history.
    pub fn record_snapshot(
        &mut self,
        snapshot: &SyncDocumentSnapshot,
        passphrase: &str,
        params: RecordSnapshotParams,
    ) -> Result<RevisionSnapshotEntry, CryptoError> {
        let snapshot_id = Uuid::new_v4().to_string();
        let timestamp = Timestamp::now().to_string();
        let content_hash = snapshot.content_hash();
        let item_summary = SnapshotItemSummary::from_snapshot(snapshot);

        let plaintext = Zeroizing::new(
            serde_json::to_vec(snapshot).map_err(|_| CryptoError::EncryptionFailed)?,
        );
        let ctx = VaultAadContext {
            vault_id: self.vault_id.clone(),
            namespace: self.namespace.clone(),
            scope: HISTORY_SCOPE_NAME.to_string(),
            schema_version: HISTORY_SCHEMA_VERSION,
            revision_id: snapshot_id.clone(),
            revision: params.revision,
            device_id: params.device_id.clone(),
            device_name: params.author_label.clone(),
            updated_at: timestamp.clone(),
        };
        let encrypted_envelope = encrypt_vault_envelope_with_kdf(
            &plaintext,
            passphrase,
            ctx,
            params.cipher,
            params.kdf_params,
        )?;

        let entry = RevisionSnapshotEntry {
            snapshot_id,
            vault_id: self.vault_id.clone(),
            namespace: self.namespace.clone(),
            revision: params.revision,
            timestamp,
            device_id: params.device_id,
            author_label: params.author_label,
            reason: params.reason,
            scopes: params.scopes,
            item_summary,
            content_hash,
            encrypted_envelope,
        };

        self.entries.insert(0, entry.clone());
        self.enforce_retention();
        Ok(entry)
    }

    /// Decrypts and authenticates a stored snapshot for read-only inspection without mutating state.
    pub fn inspect_snapshot(
        &self,
        snapshot_id: &str,
        passphrase: &str,
        enforce_production_kdf: bool,
    ) -> Result<SyncDocumentSnapshot, CryptoError> {
        let entry = self
            .entries
            .iter()
            .find(|e| e.snapshot_id == snapshot_id)
            .ok_or_else(|| {
                CryptoError::AuthenticationFailed(format!("snapshot '{snapshot_id}' not found"))
            })?;
        let plain = decrypt_vault_envelope_checked(
            &entry.encrypted_envelope,
            passphrase,
            Some(&self.vault_id),
            Some(&self.namespace),
            Some(HISTORY_SCOPE_NAME),
            enforce_production_kdf,
        )?;
        let snapshot: SyncDocumentSnapshot = serde_json::from_slice(&plain).map_err(|_| {
            CryptoError::AuthenticationFailed("corrupted snapshot payload".to_string())
        })?;
        Ok(snapshot)
    }

    /// Safely rolls back to `snapshot_id`:
    /// 1. Authenticates & decrypts target snapshot FIRST (fails cleanly without writing if wrong
    ///    passphrase or tampered).
    /// 2. Records a [`SnapshotReason::PreRollbackBackup`] safety backup of `current_local_state`.
    /// 3. Returns the decrypted target [`SyncDocumentSnapshot`] and backup entry.
    #[allow(
        clippy::too_many_arguments,
        reason = "snapshot rollback requires target id, current state, credentials, device metadata, and crypto parameters"
    )]
    pub fn rollback_to_snapshot(
        &mut self,
        snapshot_id: &str,
        current_local_state: &SyncDocumentSnapshot,
        passphrase: &str,
        device_id: String,
        author_label: String,
        current_revision: u64,
        scopes: Vec<String>,
        cipher: VaultCipher,
        kdf_params: KdfParams,
        enforce_production_kdf: bool,
    ) -> Result<RollbackResult, CryptoError> {
        // 1. Verify and decrypt target snapshot FIRST before creating backup or mutating state!
        let target_entry = self
            .entries
            .iter()
            .find(|e| e.snapshot_id == snapshot_id)
            .cloned()
            .ok_or_else(|| {
                CryptoError::AuthenticationFailed(format!("snapshot '{snapshot_id}' not found"))
            })?;
        let restored_snapshot =
            self.inspect_snapshot(snapshot_id, passphrase, enforce_production_kdf)?;

        // 2. Capture automatic safety backup of current state before rollback applies!
        let safety_backup_entry = self.record_snapshot(
            current_local_state,
            passphrase,
            RecordSnapshotParams {
                revision: current_revision,
                device_id,
                author_label,
                reason: SnapshotReason::PreRollbackBackup,
                scopes,
                cipher,
                kdf_params,
            },
        )?;

        Ok(RollbackResult {
            restored_snapshot,
            target_entry,
            safety_backup_entry,
        })
    }

    /// Persists the encrypted history store atomically (`0600` on Unix).
    pub fn save_to_disk(&self, path: &Path) -> Result<(), CryptoError> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|_| CryptoError::EncryptionFailed)?;
        write_private_file_atomic(path, &bytes)
    }

    /// Loads an existing encrypted history store from disk, returning an empty store ONLY when
    /// the history file does not yet exist. Corrupted JSON, I/O errors, schema mismatches, or
    /// mismatched vault/namespace metadata return an explicit error rather than silently
    /// replacing user history with an empty default.
    pub fn load_checked(
        path: &Path,
        vault_id: &str,
        namespace: &str,
        max_entries: usize,
    ) -> Result<Self, CryptoError> {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::new(vault_id, namespace, max_entries));
            }
            Err(err) => {
                return Err(CryptoError::Io(format!(
                    "failed to read revision history '{}': {err}",
                    path.display()
                )));
            }
        };
        let mut store: Self = serde_json::from_slice(&bytes).map_err(|err| {
            CryptoError::AuthenticationFailed(format!(
                "corrupted revision history file '{}': {err}",
                path.display()
            ))
        })?;
        if store.schema_version != HISTORY_SCHEMA_VERSION {
            return Err(CryptoError::UnsupportedVersion(store.schema_version));
        }
        if store.vault_id != vault_id || store.namespace != namespace {
            return Err(CryptoError::AuthenticationFailed(format!(
                "revision history metadata mismatch for '{}': expected {namespace}/{vault_id}, found {}/{}",
                path.display(),
                store.namespace,
                store.vault_id
            )));
        }
        store.set_max_entries(max_entries);
        Ok(store)
    }

    /// Loads an existing encrypted history store from disk, or returns an empty store when absent.
    /// Logs an error if the existing history file is corrupted; prefer [`Self::load_checked`] so
    /// callers can surface corruption without overwriting disk state.
    pub fn load_or_new(path: &Path, vault_id: &str, namespace: &str, max_entries: usize) -> Self {
        match Self::load_checked(path, vault_id, namespace, max_entries) {
            Ok(store) => store,
            Err(err) => {
                tracing::error!(
                    path = %path.display(),
                    %err,
                    "failed to load revision history store; refusing silent data assumption"
                );
                Self::new(vault_id, namespace, max_entries)
            }
        }
    }
}

/// Canonical on-disk history path `<config_root>/plugins/pawsh.cloud_sync/history/<vault_id>.enc.json`.
#[must_use]
pub fn history_file_path_for(config_root: &Path, vault_id: &str) -> PathBuf {
    let safe_id: String = vault_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect();
    let leaf = if safe_id.is_empty() {
        "personal".to_string()
    } else {
        safe_id
    };
    config_root
        .join("plugins")
        .join(PLUGIN_ID)
        .join("history")
        .join(format!("{leaf}.enc.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::{VaultCredentialItem, VaultCredentialKind};
    use std::collections::BTreeMap;

    fn make_snapshot(font_size: f64, secret: &str) -> SyncDocumentSnapshot {
        let tbl: toml::Table =
            toml::from_str(&format!("[terminal]\nfont_size = {font_size}\n")).unwrap();
        SyncDocumentSnapshot::from_toml_table(
            &tbl,
            BTreeMap::new(),
            vec![VaultCredentialItem {
                id: "password:ops@box:22".to_string(),
                kind: VaultCredentialKind::Password,
                label: "ops@box:22".to_string(),
                host: Some("box".to_string()),
                port: Some(22),
                username: Some("ops".to_string()),
                key_path: None,
                secret: secret.to_string(),
                updated_at: "2026-12-21T09:00:00Z".to_string(),
            }],
            Vec::new(),
            BTreeMap::new(),
        )
        .unwrap()
    }

    #[test]
    fn revision_history_enforces_retention_hides_plaintext_on_disk_and_creates_safety_backup_on_rollback()
     {
        let dir = std::env::temp_dir().join(format!("pawsh-history-{}", Uuid::new_v4()));
        let path = history_file_path_for(&dir, "personal");
        let pass = "history-vault-passphrase-2026";

        let mut store = RevisionHistoryStore::new("personal", "personal", 5);
        let mut first_id = String::new();

        // Record 7 snapshots into a store bounded to 5 entries -> oldest 2 evicted!
        for rev in 1..=7u64 {
            let snap = make_snapshot(12.0 + rev as f64, &format!("secret-rev-{rev}"));
            let entry = store
                .record_snapshot(
                    &snap,
                    pass,
                    RecordSnapshotParams {
                        revision: rev,
                        device_id: "dev-1".to_string(),
                        author_label: "workstation".to_string(),
                        reason: SnapshotReason::PostPush,
                        scopes: vec!["core_terminal".to_string(), "encrypted_vault".to_string()],
                        cipher: VaultCipher::Aes256Gcm,
                        kdf_params: KdfParams::TEST_FAST,
                    },
                )
                .expect("record snapshot");
            if rev == 3 {
                first_id = entry.snapshot_id;
            }
        }

        assert_eq!(store.entries.len(), 5);
        // Newest-first ordering: rev 7 down to rev 3
        assert_eq!(store.entries[0].revision, 7);
        assert_eq!(store.entries[4].revision, 3);

        // Save to disk and verify ZERO plaintext secrets appear on disk!
        store.save_to_disk(&path).expect("save history");
        let on_disk = std::fs::read_to_string(&path).expect("read history file");
        assert!(!on_disk.contains("secret-rev-7"));
        assert!(!on_disk.contains("secret-rev-3"));

        // Reload from disk via checked loader
        let mut reloaded = RevisionHistoryStore::load_checked(&path, "personal", "personal", 5)
            .expect("load valid history");
        assert_eq!(reloaded.entries.len(), 5);

        // Wrong passphrase fails rollback WITHOUT creating spurious backup
        let current = make_snapshot(20.0, "secret-current-live");
        assert!(matches!(
            reloaded.rollback_to_snapshot(
                &first_id,
                &current,
                "wrong-passphrase-999",
                "dev-1".to_string(),
                "workstation".to_string(),
                8,
                vec!["core_terminal".to_string()],
                VaultCipher::Aes256Gcm,
                KdfParams::TEST_FAST,
                false,
            ),
            Err(CryptoError::AuthenticationFailed(_))
        ));
        assert_eq!(reloaded.entries[0].revision, 7);

        // Valid rollback restores rev 3 AND creates PreRollbackBackup of current state at index 0!
        let result = reloaded
            .rollback_to_snapshot(
                &first_id,
                &current,
                pass,
                "dev-1".to_string(),
                "workstation".to_string(),
                8,
                vec!["core_terminal".to_string(), "encrypted_vault".to_string()],
                VaultCipher::Aes256Gcm,
                KdfParams::TEST_FAST,
                false,
            )
            .expect("rollback to rev 3");

        assert_eq!(result.target_entry.revision, 3);
        assert_eq!(
            result.restored_snapshot.credentials[0].secret,
            "secret-rev-3"
        );
        assert_eq!(
            result.safety_backup_entry.reason,
            SnapshotReason::PreRollbackBackup
        );
        assert_eq!(
            reloaded.entries[0].reason,
            SnapshotReason::PreRollbackBackup
        );

        // Verify the safety backup itself can be inspected to recover `current`!
        let inspected_backup = reloaded
            .inspect_snapshot(&result.safety_backup_entry.snapshot_id, pass, false)
            .expect("inspect safety backup");
        assert_eq!(
            inspected_backup.credentials[0].secret,
            "secret-current-live"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_checked_rejects_corrupted_history_and_vault_mismatch() {
        let dir = std::env::temp_dir().join(format!("pawsh-history-corrupt-{}", Uuid::new_v4()));
        let path = history_file_path_for(&dir, "personal");

        // Absent file returns empty store cleanly.
        let empty = RevisionHistoryStore::load_checked(&path, "personal", "personal", 10)
            .expect("missing history returns fresh store");
        assert_eq!(empty.entries.len(), 0);

        // Corrupted JSON MUST return an error instead of silently wiping history to empty.
        std::fs::create_dir_all(path.parent().expect("parent")).unwrap();
        std::fs::write(&path, b"{not valid json!!!").unwrap();
        assert!(matches!(
            RevisionHistoryStore::load_checked(&path, "personal", "personal", 10),
            Err(CryptoError::AuthenticationFailed(ref msg)) if msg.contains("corrupted")
        ));

        // Wrong vault_id / namespace MUST also return an explicit error.
        let wrong_vault = RevisionHistoryStore::new("other-vault", "team/other", 10);
        wrong_vault.save_to_disk(&path).unwrap();
        assert!(matches!(
            RevisionHistoryStore::load_checked(&path, "personal", "personal", 10),
            Err(CryptoError::AuthenticationFailed(ref msg)) if msg.contains("mismatch")
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
