//! Tamper-Evident Append-Only Hash-Chained & Ed25519-Signed Team Vault Audit Trail.
//!
//! Records every security-relevant team vault event (`Push`, `ManifestUpdate`, `MemberAdded`,
//! `RoleChanged`, `KeyRotated`, `KeyRevoked`, `RejectedVerification`) in a SHA-256 hash chain
//! (`prev_entry_hash` -> `entry_hash`) with optional Ed25519 signature per entry, persisted
//! atomically off the UI thread with strict bounded retention (`MAX_TEAM_AUDIT_ENTRIES = 2,000`).

use crate::PLUGIN_ID;
use crate::config::sanitize_vault_id;
use crate::crypto::{sha256_hex, write_private_file_atomic};
use crate::team_crypto::{
    TrustedManifestState, sign_bytes_with_keychain_key, verify_ed25519_signature,
};
use jiff::Timestamp;
use pawsh_ssh::credentials::CredentialStore;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

pub const TEAM_AUDIT_FORMAT: &str = "pawsh-team-audit-trail";
pub const TEAM_AUDIT_VERSION: u32 = 1;
pub const MAX_TEAM_AUDIT_ENTRIES: usize = 2_000;
pub const GENESIS_AUDIT_HASH: &str = "genesis";

const AUDIT_HASH_DOMAIN: &[u8] = b"pawsh.cloud_sync.team_audit_entry.v1\0";

/// Security-relevant event types recorded in a Team Vault's tamper-evident audit trail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamAuditAction {
    Push,
    ManifestUpdate,
    MemberAdded,
    RoleChanged,
    KeyRotated,
    KeyRevoked,
    RejectedVerification,
}

impl TeamAuditAction {
    pub const ALL: [Self; 7] = [
        Self::Push,
        Self::ManifestUpdate,
        Self::MemberAdded,
        Self::RoleChanged,
        Self::KeyRotated,
        Self::KeyRevoked,
        Self::RejectedVerification,
    ];

    #[inline]
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Push => "push",
            Self::ManifestUpdate => "manifest_update",
            Self::MemberAdded => "member_added",
            Self::RoleChanged => "role_changed",
            Self::KeyRotated => "key_rotated",
            Self::KeyRevoked => "key_revoked",
            Self::RejectedVerification => "rejected_verification",
        }
    }
}

/// Verification outcome for a single [`TeamAuditEntry`]'s Ed25519 signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditSignatureStatus {
    /// Entry hash-chain AND Ed25519 signature verified against an active member key.
    Verified,
    /// Entry hash-chain AND Ed25519 signature verified against a historical/revoked key.
    VerifiedHistoricalKey,
    /// Entry hash-chain is intact, no Ed25519 signature attached (e.g. rejected unauthenticated peer).
    Unsigned,
    /// Entry hash-chain link broken or Ed25519 signature invalid (TAMPERING DETECTED!).
    Tampered,
}

/// Single append-only record in a Team Vault's hash-chained audit trail.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamAuditEntry {
    pub seq: u64,
    pub entry_id: String,
    pub vault_id: String,
    pub timestamp_utc: String,
    pub action: TeamAuditAction,
    pub actor_member_id: String,
    pub actor_key_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_member_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_key_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_epoch: Option<u64>,
    pub detail: String,
    /// SHA-256 hex digest of the preceding entry's `entry_hash` (or `"genesis"` / compaction anchor).
    pub prev_entry_hash: String,
    /// SHA-256 hex digest over canonical fields + `prev_entry_hash`.
    pub entry_hash: String,
    /// Optional Base64 64-byte Ed25519 signature over `entry_hash.as_bytes()`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_b64: Option<String>,
}

impl TeamAuditEntry {
    /// Recomputes the canonical SHA-256 `entry_hash` from all immutable fields + `prev_entry_hash`.
    #[must_use]
    pub fn compute_hash(&self) -> String {
        let mut buf = Vec::with_capacity(256);
        buf.extend_from_slice(AUDIT_HASH_DOMAIN);
        buf.extend_from_slice(&self.seq.to_be_bytes());
        push_len(&mut buf, self.entry_id.as_bytes());
        push_len(&mut buf, self.vault_id.as_bytes());
        push_len(&mut buf, self.timestamp_utc.as_bytes());
        push_len(&mut buf, self.action.as_str().as_bytes());
        push_len(&mut buf, self.actor_member_id.as_bytes());
        push_len(&mut buf, self.actor_key_id.as_bytes());
        push_opt(&mut buf, self.target_member_id.as_deref());
        push_opt(&mut buf, self.target_key_id.as_deref());
        push_opt_u64(&mut buf, self.revision);
        push_opt_u64(&mut buf, self.manifest_epoch);
        push_len(&mut buf, self.detail.as_bytes());
        push_len(&mut buf, self.prev_entry_hash.as_bytes());
        sha256_hex(&buf)
    }
}

/// Parameters for appending a new entry to [`TeamAuditStore`].
#[derive(Clone, Debug)]
pub struct NewAuditEvent {
    pub action: TeamAuditAction,
    pub actor_member_id: String,
    pub actor_key_id: String,
    pub target_member_id: Option<String>,
    pub target_key_id: Option<String>,
    pub revision: Option<u64>,
    pub manifest_epoch: Option<u64>,
    pub detail: String,
}

/// Errors returned while loading, verifying, or saving a [`TeamAuditStore`].
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum TeamAuditError {
    #[error("corrupted team audit trail: {0}")]
    Corrupted(String),
    #[error("team audit trail tampering detected at seq {seq}: {reason}")]
    Tampered { seq: u64, reason: String },
    #[error("team audit trail I/O error: {0}")]
    Io(String),
}

/// Summary produced by [`TeamAuditStore::verify_chain`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditChainReport {
    pub chain_intact: bool,
    pub total_entries: usize,
    pub verified_signatures: usize,
    pub tampered_entries: usize,
    pub first_error: Option<String>,
    pub per_entry_status: Vec<AuditSignatureStatus>,
}

/// High-level filter category for the Team Audit Trail viewer covering all 7 [`TeamAuditAction`]s.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TeamAuditFilterCategory {
    #[default]
    All,
    Push,
    /// Covers `ManifestUpdate`, `MemberAdded`, and `RoleChanged`.
    Manifest,
    /// Covers both `KeyRotated` and `KeyRevoked`.
    Keys,
    Rejected,
}

impl TeamAuditFilterCategory {
    #[must_use]
    pub const fn matches(self, action: TeamAuditAction) -> bool {
        match self {
            Self::All => true,
            Self::Push => matches!(action, TeamAuditAction::Push),
            Self::Manifest => matches!(
                action,
                TeamAuditAction::ManifestUpdate
                    | TeamAuditAction::MemberAdded
                    | TeamAuditAction::RoleChanged
            ),
            Self::Keys => matches!(
                action,
                TeamAuditAction::KeyRotated | TeamAuditAction::KeyRevoked
            ),
            Self::Rejected => matches!(action, TeamAuditAction::RejectedVerification),
        }
    }
}

/// Search & category filter model for the Team Audit UI viewer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TeamAuditFilter {
    pub query: String,
    pub category: TeamAuditFilterCategory,
}

/// Bounded append-only hash-chained Team Vault audit trail persisted at
/// `<config_root>/plugins/pawsh.cloud_sync/team-audit-<vault_id>.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamAuditStore {
    pub format: String,
    pub version: u32,
    pub vault_id: String,
    pub max_entries: usize,
    /// Sequence number of the last compacted entry (`0` when no compaction has occurred).
    #[serde(default)]
    pub chain_anchor_seq: u64,
    /// Hash of the last compacted entry (`"genesis"` when no compaction has occurred).
    #[serde(default = "default_genesis_hash")]
    pub chain_anchor_hash: String,
    #[serde(default)]
    pub entries: Vec<TeamAuditEntry>,
}

fn default_genesis_hash() -> String {
    GENESIS_AUDIT_HASH.to_string()
}

impl TeamAuditStore {
    #[must_use]
    pub fn new(vault_id: &str, max_entries: usize) -> Self {
        Self {
            format: TEAM_AUDIT_FORMAT.to_string(),
            version: TEAM_AUDIT_VERSION,
            vault_id: sanitize_vault_id(vault_id),
            max_entries: max_entries.clamp(50, MAX_TEAM_AUDIT_ENTRIES),
            chain_anchor_seq: 0,
            chain_anchor_hash: GENESIS_AUDIT_HASH.to_string(),
            entries: Vec::new(),
        }
    }

    /// Appends a new hash-chained entry (optionally signed with `signature_b64`) and enforces
    /// bounded retention (`self.max_entries`, <= 2,000).
    pub fn append_entry(
        &mut self,
        event: NewAuditEvent,
        signature_b64: Option<String>,
    ) -> TeamAuditEntry {
        let (seq, prev_hash) = match self.entries.last() {
            Some(last) => (last.seq.saturating_add(1), last.entry_hash.clone()),
            None => (
                self.chain_anchor_seq.saturating_add(1),
                self.chain_anchor_hash.clone(),
            ),
        };
        let mut entry = TeamAuditEntry {
            seq,
            entry_id: Uuid::new_v4().to_string(),
            vault_id: self.vault_id.clone(),
            timestamp_utc: Timestamp::now().to_string(),
            action: event.action,
            actor_member_id: event.actor_member_id,
            actor_key_id: event.actor_key_id,
            target_member_id: event.target_member_id,
            target_key_id: event.target_key_id,
            revision: event.revision,
            manifest_epoch: event.manifest_epoch,
            detail: event.detail.chars().take(512).collect(),
            prev_entry_hash: prev_hash,
            entry_hash: String::new(),
            signature_b64,
        };
        entry.entry_hash = entry.compute_hash();
        self.entries.push(entry.clone());
        self.enforce_retention();
        entry
    }

    /// Appends a new hash-chained entry and signs its `entry_hash` with the local member's
    /// Ed25519 key in the OS keychain (falling back to unsigned ONLY if `sign_with_key` is `None`).
    pub async fn append_signed_entry(
        &mut self,
        store: &dyn CredentialStore,
        event: NewAuditEvent,
        sign_with_key: Option<(&str, &str)>,
    ) -> TeamAuditEntry {
        let (seq, prev_hash) = match self.entries.last() {
            Some(last) => (last.seq.saturating_add(1), last.entry_hash.clone()),
            None => (
                self.chain_anchor_seq.saturating_add(1),
                self.chain_anchor_hash.clone(),
            ),
        };
        let mut entry = TeamAuditEntry {
            seq,
            entry_id: Uuid::new_v4().to_string(),
            vault_id: self.vault_id.clone(),
            timestamp_utc: Timestamp::now().to_string(),
            action: event.action,
            actor_member_id: event.actor_member_id,
            actor_key_id: event.actor_key_id,
            target_member_id: event.target_member_id,
            target_key_id: event.target_key_id,
            revision: event.revision,
            manifest_epoch: event.manifest_epoch,
            detail: event.detail.chars().take(512).collect(),
            prev_entry_hash: prev_hash,
            entry_hash: String::new(),
            signature_b64: None,
        };
        entry.entry_hash = entry.compute_hash();

        if let Some((signer_member, signer_key)) = sign_with_key
            && let Ok(sig) = sign_bytes_with_keychain_key(
                store,
                &self.vault_id,
                signer_member,
                signer_key,
                entry.entry_hash.as_bytes(),
            )
            .await
        {
            entry.signature_b64 = Some(sig);
        }

        self.entries.push(entry.clone());
        self.enforce_retention();
        entry
    }

    fn enforce_retention(&mut self) {
        let cap = self.max_entries.clamp(50, MAX_TEAM_AUDIT_ENTRIES);
        if self.entries.len() > cap {
            let drop_count = self.entries.len() - cap;
            if let Some(last_dropped) = self.entries.get(drop_count - 1) {
                self.chain_anchor_seq = last_dropped.seq;
                self.chain_anchor_hash = last_dropped.entry_hash.clone();
            }
            self.entries.drain(0..drop_count);
        }
    }

    /// Verifies the entire SHA-256 hash chain AND every entry's Ed25519 signature against
    /// `trusted_manifest` (including historical/rotated keys when available).
    #[must_use]
    pub fn verify_chain(
        &self,
        trusted_manifest: Option<&TrustedManifestState>,
    ) -> AuditChainReport {
        let mut per_entry_status = Vec::with_capacity(self.entries.len());
        let mut verified_signatures = 0usize;
        let mut tampered_entries = 0usize;
        let mut first_error: Option<String> = None;

        let mut expected_seq = self.chain_anchor_seq.saturating_add(1);
        let mut expected_prev_hash = self.chain_anchor_hash.as_str();

        for entry in &self.entries {
            let computed = entry.compute_hash();
            let seq_ok = entry.seq == expected_seq;
            let link_ok = entry.prev_entry_hash == expected_prev_hash;
            let hash_ok = entry.entry_hash == computed;

            if !seq_ok || !link_ok || !hash_ok {
                tampered_entries += 1;
                if first_error.is_none() {
                    let reason = if !seq_ok {
                        format!("expected seq {expected_seq}, got {}", entry.seq)
                    } else if !link_ok {
                        "prev_entry_hash chain link broken".to_string()
                    } else {
                        "entry_hash mismatch (entry body modified)".to_string()
                    };
                    first_error = Some(format!("seq {}: {reason}", entry.seq));
                }
                per_entry_status.push(AuditSignatureStatus::Tampered);
            } else if let Some(ref sig_b64) = entry.signature_b64 {
                if let Some(tm) = trusted_manifest {
                    if let Ok((_, active_pub)) = tm
                        .current
                        .body
                        .resolve_active_key(&entry.actor_member_id, &entry.actor_key_id)
                    {
                        if verify_ed25519_signature(
                            &active_pub,
                            entry.entry_hash.as_bytes(),
                            sig_b64,
                            "audit entry",
                        )
                        .is_ok()
                        {
                            verified_signatures += 1;
                            per_entry_status.push(AuditSignatureStatus::Verified);
                        } else {
                            tampered_entries += 1;
                            if first_error.is_none() {
                                first_error =
                                    Some(format!("seq {}: invalid Ed25519 signature", entry.seq));
                            }
                            per_entry_status.push(AuditSignatureStatus::Tampered);
                        }
                    } else if let Some(hist_pub) = tm.lookup_any_pubkey(&entry.actor_key_id) {
                        if verify_ed25519_signature(
                            &hist_pub,
                            entry.entry_hash.as_bytes(),
                            sig_b64,
                            "historical audit entry",
                        )
                        .is_ok()
                        {
                            verified_signatures += 1;
                            per_entry_status.push(AuditSignatureStatus::VerifiedHistoricalKey);
                        } else {
                            tampered_entries += 1;
                            if first_error.is_none() {
                                first_error = Some(format!(
                                    "seq {}: invalid historical Ed25519 signature",
                                    entry.seq
                                ));
                            }
                            per_entry_status.push(AuditSignatureStatus::Tampered);
                        }
                    } else {
                        per_entry_status.push(AuditSignatureStatus::Unsigned);
                    }
                } else {
                    per_entry_status.push(AuditSignatureStatus::Unsigned);
                }
            } else {
                per_entry_status.push(AuditSignatureStatus::Unsigned);
            }

            expected_seq = entry.seq.saturating_add(1);
            expected_prev_hash = entry.entry_hash.as_str();
        }

        AuditChainReport {
            chain_intact: tampered_entries == 0,
            total_entries: self.entries.len(),
            verified_signatures,
            tampered_entries,
            first_error,
            per_entry_status,
        }
    }

    /// Filters entries in reverse chronological order (newest first) matching `filter`, returning
    /// `(entry, signature_status)` pairs for the Team Audit UI viewer.
    #[must_use]
    pub fn filtered_entries<'a>(
        &'a self,
        filter: &TeamAuditFilter,
        report: &AuditChainReport,
    ) -> Vec<(&'a TeamAuditEntry, AuditSignatureStatus)> {
        let needle = filter.query.trim().to_ascii_lowercase();
        self.entries
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, entry)| {
                if !filter.category.matches(entry.action) {
                    return false;
                }
                if needle.is_empty() {
                    return true;
                }
                entry.actor_member_id.to_ascii_lowercase().contains(&needle)
                    || entry.actor_key_id.to_ascii_lowercase().contains(&needle)
                    || entry.action.as_str().contains(&needle)
                    || entry.detail.to_ascii_lowercase().contains(&needle)
                    || entry
                        .target_member_id
                        .as_deref()
                        .is_some_and(|t| t.to_ascii_lowercase().contains(&needle))
                    || entry
                        .target_key_id
                        .as_deref()
                        .is_some_and(|t| t.to_ascii_lowercase().contains(&needle))
            })
            .map(|(idx, entry)| {
                let st = report
                    .per_entry_status
                    .get(idx)
                    .copied()
                    .unwrap_or(AuditSignatureStatus::Unsigned);
                (entry, st)
            })
            .collect()
    }

    /// Atomically persists the audit trail with private permissions (`0o600` on Unix).
    pub fn save_to_disk(&self, path: &Path) -> Result<(), TeamAuditError> {
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| TeamAuditError::Io(format!("serialize audit trail: {e}")))?;
        write_private_file_atomic(path, &bytes)
            .map_err(|e| TeamAuditError::Io(format!("write audit trail: {e}")))
    }

    /// Loads and structurally validates an audit trail file from disk (explicit error if corrupted).
    pub fn load_checked(
        path: &Path,
        expected_vault_id: &str,
        max_entries: usize,
    ) -> Result<Self, TeamAuditError> {
        if !path.exists() {
            return Ok(Self::new(expected_vault_id, max_entries));
        }
        let raw = std::fs::read(path)
            .map_err(|e| TeamAuditError::Io(format!("read audit trail: {e}")))?;
        let mut parsed: Self = serde_json::from_slice(&raw)
            .map_err(|e| TeamAuditError::Corrupted(format!("invalid audit JSON: {e}")))?;
        if parsed.format != TEAM_AUDIT_FORMAT || parsed.version != TEAM_AUDIT_VERSION {
            return Err(TeamAuditError::Corrupted(format!(
                "unsupported audit format '{} v{}'",
                parsed.format, parsed.version
            )));
        }
        if parsed.vault_id != sanitize_vault_id(expected_vault_id) {
            return Err(TeamAuditError::Corrupted(format!(
                "audit vault_id '{}' does not match expected '{expected_vault_id}'",
                parsed.vault_id
            )));
        }
        parsed.max_entries = max_entries.clamp(50, MAX_TEAM_AUDIT_ENTRIES);
        Ok(parsed)
    }
}

/// Returns `<config_root>/plugins/pawsh.cloud_sync/team-audit-<vault_id>.json`.
#[must_use]
pub fn team_audit_file_path(config_root: &Path, vault_id: &str) -> PathBuf {
    let safe_id = sanitize_vault_id(vault_id);
    config_root
        .join("plugins")
        .join(PLUGIN_ID)
        .join(format!("team-audit-{safe_id}.json"))
}

#[inline]
fn push_len(buf: &mut Vec<u8>, bytes: &[u8]) {
    buf.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
    buf.extend_from_slice(bytes);
}

#[inline]
fn push_opt(buf: &mut Vec<u8>, opt: Option<&str>) {
    match opt {
        Some(s) => {
            buf.push(1);
            push_len(buf, s.as_bytes());
        }
        None => buf.push(0),
    }
}

#[inline]
fn push_opt_u64(buf: &mut Vec<u8>, opt: Option<u64>) {
    match opt {
        Some(v) => {
            buf.push(1);
            buf.extend_from_slice(&v.to_be_bytes());
        }
        None => buf.push(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team_crypto::bootstrap_team_owner_manifest;
    use pawsh_ssh::credentials::InMemoryCredentialStore;

    #[tokio::test]
    async fn hash_chained_signed_audit_trail_verifies_compacts_and_detects_tampering() {
        let creds = InMemoryCredentialStore::new();
        let (owner_key, trusted) =
            bootstrap_team_owner_manifest(&creds, "sre-prod", "alice", "Alice")
                .await
                .expect("bootstrap");

        let mut audit = TeamAuditStore::new("sre-prod", 60);
        audit
            .append_signed_entry(
                &creds,
                NewAuditEvent {
                    action: TeamAuditAction::ManifestUpdate,
                    actor_member_id: "alice".to_string(),
                    actor_key_id: owner_key.key_id.clone(),
                    target_member_id: None,
                    target_key_id: None,
                    revision: None,
                    manifest_epoch: Some(1),
                    detail: "Initialized epoch 1 manifest".to_string(),
                },
                Some(("alice", owner_key.key_id.as_str())),
            )
            .await;

        audit
            .append_signed_entry(
                &creds,
                NewAuditEvent {
                    action: TeamAuditAction::Push,
                    actor_member_id: "alice".to_string(),
                    actor_key_id: owner_key.key_id.clone(),
                    target_member_id: None,
                    target_key_id: None,
                    revision: Some(1),
                    manifest_epoch: Some(1),
                    detail: "Pushed rev 1 (3 hosts)".to_string(),
                },
                Some(("alice", owner_key.key_id.as_str())),
            )
            .await;

        let report = audit.verify_chain(Some(&trusted));
        assert!(report.chain_intact);
        assert_eq!(report.total_entries, 2);
        assert_eq!(report.verified_signatures, 2);
        assert_eq!(report.tampered_entries, 0);

        // Search & filter works in reverse chronological order.
        let filtered = audit.filtered_entries(
            &TeamAuditFilter {
                query: "rev 1".to_string(),
                category: TeamAuditFilterCategory::Push,
            },
            &report,
        );
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].1, AuditSignatureStatus::Verified);

        // Persist atomically and reload cleanly.
        let tmp = std::env::temp_dir().join(format!("pawsh-audit-{}.json", Uuid::new_v4()));
        audit.save_to_disk(&tmp).expect("save audit");
        let reloaded = TeamAuditStore::load_checked(&tmp, "sre-prod", 60).expect("reload audit");
        assert!(reloaded.verify_chain(Some(&trusted)).chain_intact);

        // Tampering with entry 1's detail MUST be caught immediately!
        let mut tampered = reloaded;
        tampered.entries[0].detail = "Tampered audit message!".to_string();
        let bad_report = tampered.verify_chain(Some(&trusted));
        assert!(!bad_report.chain_intact);
        assert!(bad_report.tampered_entries >= 1);
        assert_eq!(
            bad_report.per_entry_status[0],
            AuditSignatureStatus::Tampered
        );

        // Bounded retention compaction preserves chain integrity via anchor!
        let mut bounded = TeamAuditStore::new("sre-prod", 50);
        for i in 0..75u64 {
            bounded.append_entry(
                NewAuditEvent {
                    action: TeamAuditAction::Push,
                    actor_member_id: "alice".to_string(),
                    actor_key_id: owner_key.key_id.clone(),
                    target_member_id: None,
                    target_key_id: None,
                    revision: Some(i + 1),
                    manifest_epoch: Some(1),
                    detail: format!("Push #{i}"),
                },
                None,
            );
        }
        assert_eq!(bounded.entries.len(), 50);
        assert_eq!(bounded.chain_anchor_seq, 25);
        assert!(bounded.verify_chain(Some(&trusted)).chain_intact);

        let _ = std::fs::remove_file(&tmp);
    }
}
