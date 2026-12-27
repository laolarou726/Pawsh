//! Team-Vault Signed Member Manifest types, chain verification, and cryptographic role checks.
//!
//! Separated from [`crate::team_crypto`] (Ed25519 keychain operations & signed push envelopes)
//! so both modules remain compact, focused, and easy to audit.

use crate::config::{TeamMemberRole, is_valid_vault_id};
use crate::crypto::{sha256_hex, write_private_file_atomic};
use crate::team_crypto::{
    MAX_MANIFEST_CHAIN_LEN, MAX_MANIFEST_MEMBERS, MAX_MANIFEST_REVOKED_KEYS,
    MEMBER_MANIFEST_FORMAT, MEMBER_MANIFEST_VERSION, TEAM_MANIFEST_CACHE_FORMAT,
    TEAM_MANIFEST_CACHE_VERSION, TeamCryptoError, decode_ed25519_pubkey, is_valid_member_id,
    push_len_prefixed, push_opt_len_prefixed, push_usize, verify_ed25519_signature,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const MANIFEST_SIGNING_DOMAIN: &[u8] = b"pawsh.cloud_sync.team_manifest.v1\0";

/// Active public Ed25519 signing key entry stored inside [`TeamMemberRecord`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberPublicKey {
    pub key_id: String,
    /// Standard Base64 of raw 32-byte Ed25519 public key.
    pub public_key_b64: String,
    pub created_at: String,
}

/// Revoked Ed25519 key entry permanently recorded in [`MemberManifestBody::revoked_keys`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokedKeyRecord {
    pub key_id: String,
    pub member_id: String,
    pub revoked_at: String,
    pub reason: String,
    pub revoked_by: String,
}

/// Member entry inside a [`SignedMemberManifest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMemberRecord {
    pub member_id: String,
    pub display_name: String,
    pub role: TeamMemberRole,
    #[serde(default)]
    pub public_keys: Vec<MemberPublicKey>,
}

const fn default_encryption_key_epoch() -> u64 {
    1
}

/// Canonical unsigned body of a Team Vault [`SignedMemberManifest`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberManifestBody {
    pub format: String,
    pub version: u32,
    pub vault_id: String,
    /// Strictly monotonically increasing epoch (`>= 1`); prevents rollback replay attacks.
    pub manifest_epoch: u64,
    /// Lowercase hex SHA-256 of the previous trusted manifest's canonical signing bytes
    /// (`None` ONLY for epoch 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_manifest_hash: Option<String>,
    pub updated_at: String,
    /// Monotonic encryption-key epoch incremented on member/key revocation to warn clients to
    /// rotate / re-wrap the shared team encryption key.
    #[serde(default = "default_encryption_key_epoch")]
    pub encryption_key_epoch: u64,
    #[serde(default)]
    pub members: Vec<TeamMemberRecord>,
    #[serde(default)]
    pub revoked_keys: Vec<RevokedKeyRecord>,
}

impl MemberManifestBody {
    /// Produces a deterministic, length-prefixed canonical byte stream for Ed25519 signing and
    /// SHA-256 chaining, independent of JSON field ordering or whitespace.
    #[must_use]
    pub fn canonical_signing_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(512);
        out.extend_from_slice(MANIFEST_SIGNING_DOMAIN);
        push_len_prefixed(&mut out, self.format.as_bytes());
        out.extend_from_slice(&self.version.to_be_bytes());
        push_len_prefixed(&mut out, self.vault_id.as_bytes());
        out.extend_from_slice(&self.manifest_epoch.to_be_bytes());
        push_opt_len_prefixed(&mut out, self.prev_manifest_hash.as_deref());
        push_len_prefixed(&mut out, self.updated_at.as_bytes());
        out.extend_from_slice(&self.encryption_key_epoch.to_be_bytes());

        let mut sorted_members: Vec<&TeamMemberRecord> = self.members.iter().collect();
        sorted_members.sort_by(|a, b| a.member_id.cmp(&b.member_id));
        push_usize(&mut out, sorted_members.len());
        for member in sorted_members {
            push_len_prefixed(&mut out, member.member_id.as_bytes());
            push_len_prefixed(&mut out, member.display_name.as_bytes());
            push_len_prefixed(&mut out, member.role.as_str().as_bytes());

            let mut sorted_keys: Vec<&MemberPublicKey> = member.public_keys.iter().collect();
            sorted_keys.sort_by(|a, b| a.key_id.cmp(&b.key_id));
            push_usize(&mut out, sorted_keys.len());
            for key in sorted_keys {
                push_len_prefixed(&mut out, key.key_id.as_bytes());
                push_len_prefixed(&mut out, key.public_key_b64.as_bytes());
                push_len_prefixed(&mut out, key.created_at.as_bytes());
            }
        }

        let mut sorted_revoked: Vec<&RevokedKeyRecord> = self.revoked_keys.iter().collect();
        sorted_revoked.sort_by(|a, b| {
            a.key_id
                .cmp(&b.key_id)
                .then_with(|| a.member_id.cmp(&b.member_id))
                .then_with(|| a.revoked_at.cmp(&b.revoked_at))
        });
        push_usize(&mut out, sorted_revoked.len());
        for rev in sorted_revoked {
            push_len_prefixed(&mut out, rev.key_id.as_bytes());
            push_len_prefixed(&mut out, rev.member_id.as_bytes());
            push_len_prefixed(&mut out, rev.revoked_at.as_bytes());
            push_len_prefixed(&mut out, rev.reason.as_bytes());
            push_len_prefixed(&mut out, rev.revoked_by.as_bytes());
        }
        out
    }

    /// Lowercase hex SHA-256 digest of [`Self::canonical_signing_bytes`].
    #[must_use]
    pub fn canonical_hash(&self) -> String {
        sha256_hex(&self.canonical_signing_bytes())
    }

    /// Finds a member record by `member_id`.
    #[must_use]
    pub fn find_member(&self, member_id: &str) -> Option<&TeamMemberRecord> {
        self.members.iter().find(|m| m.member_id == member_id)
    }

    /// Finds a mutable member record by `member_id`.
    pub fn find_member_mut(&mut self, member_id: &str) -> Option<&mut TeamMemberRecord> {
        self.members.iter_mut().find(|m| m.member_id == member_id)
    }

    /// Returns `true` if `key_id` is listed in `revoked_keys`.
    #[must_use]
    pub fn is_key_revoked(&self, key_id: &str) -> bool {
        self.revoked_keys.iter().any(|r| r.key_id == key_id)
    }

    /// Looks up a member's active (non-revoked) 32-byte Ed25519 public key.
    pub fn resolve_active_key(
        &self,
        member_id: &str,
        key_id: &str,
    ) -> Result<(&TeamMemberRecord, [u8; 32]), TeamCryptoError> {
        if self.is_key_revoked(key_id) {
            return Err(TeamCryptoError::RevokedKey {
                member_id: member_id.to_string(),
                key_id: key_id.to_string(),
            });
        }
        let member = self
            .find_member(member_id)
            .ok_or_else(|| TeamCryptoError::UnknownMember {
                member_id: member_id.to_string(),
            })?;
        let key_entry = member
            .public_keys
            .iter()
            .find(|k| k.key_id == key_id)
            .ok_or_else(|| TeamCryptoError::UnknownKey {
                member_id: member_id.to_string(),
                key_id: key_id.to_string(),
            })?;
        let pub_bytes = decode_ed25519_pubkey(&key_entry.public_key_b64)?;
        Ok((member, pub_bytes))
    }

    /// Collects every active public key across all members keyed by `(member_id, key_id)`.
    #[must_use]
    pub fn active_key_map(&self) -> BTreeMap<(String, String), [u8; 32]> {
        let mut out = BTreeMap::new();
        for member in &self.members {
            for key in &member.public_keys {
                if !self.is_key_revoked(&key.key_id)
                    && let Ok(bytes) = decode_ed25519_pubkey(&key.public_key_b64)
                {
                    out.insert((member.member_id.clone(), key.key_id.clone()), bytes);
                }
            }
        }
        out
    }

    /// Validates structural invariants before cryptographic verification.
    pub fn validate_structure(&self, expected_vault_id: &str) -> Result<(), TeamCryptoError> {
        if self.format != MEMBER_MANIFEST_FORMAT || self.version != MEMBER_MANIFEST_VERSION {
            return Err(TeamCryptoError::UnsupportedFormat(format!(
                "{} v{}",
                self.format, self.version
            )));
        }
        if !is_valid_vault_id(&self.vault_id) || self.vault_id != expected_vault_id {
            return Err(TeamCryptoError::InvalidManifest(format!(
                "manifest vault_id '{}' does not match expected '{expected_vault_id}'",
                self.vault_id
            )));
        }
        if self.manifest_epoch == 0 {
            return Err(TeamCryptoError::InvalidManifest(
                "manifest_epoch must be >= 1".to_string(),
            ));
        }
        if self.manifest_epoch == 1 && self.prev_manifest_hash.is_some() {
            return Err(TeamCryptoError::InvalidManifest(
                "epoch 1 manifest must not have prev_manifest_hash".to_string(),
            ));
        }
        if self.manifest_epoch > 1
            && self
                .prev_manifest_hash
                .as_deref()
                .is_none_or(|h| h.trim().is_empty())
        {
            return Err(TeamCryptoError::InvalidManifest(format!(
                "epoch {} manifest is missing prev_manifest_hash",
                self.manifest_epoch
            )));
        }
        if self.members.len() > MAX_MANIFEST_MEMBERS {
            return Err(TeamCryptoError::InvalidManifest(format!(
                "manifest has {} members (max {MAX_MANIFEST_MEMBERS})",
                self.members.len()
            )));
        }
        if self.revoked_keys.len() > MAX_MANIFEST_REVOKED_KEYS {
            return Err(TeamCryptoError::InvalidManifest(format!(
                "manifest has {} revoked keys (max {MAX_MANIFEST_REVOKED_KEYS})",
                self.revoked_keys.len()
            )));
        }

        let revoked_ids: BTreeSet<&str> = self
            .revoked_keys
            .iter()
            .map(|r| r.key_id.as_str())
            .collect();
        let mut seen_members = BTreeSet::new();
        let mut seen_key_ids = BTreeSet::new();
        let mut active_owners = 0usize;

        for member in &self.members {
            if !is_valid_member_id(&member.member_id) {
                return Err(TeamCryptoError::InvalidMemberId(member.member_id.clone()));
            }
            if !seen_members.insert(member.member_id.as_str()) {
                return Err(TeamCryptoError::InvalidManifest(format!(
                    "duplicate member_id '{}'",
                    member.member_id
                )));
            }
            let mut valid_active_keys = 0usize;
            for key in &member.public_keys {
                if key.key_id.trim().is_empty() || key.key_id.len() > 64 {
                    return Err(TeamCryptoError::InvalidManifest(format!(
                        "invalid key_id '{}' for member '{}'",
                        key.key_id, member.member_id
                    )));
                }
                if revoked_ids.contains(key.key_id.as_str()) {
                    return Err(TeamCryptoError::InvalidManifest(format!(
                        "revoked key '{}' must not appear in active public_keys",
                        key.key_id
                    )));
                }
                if !seen_key_ids.insert(key.key_id.as_str()) {
                    return Err(TeamCryptoError::InvalidManifest(format!(
                        "duplicate active key_id '{}'",
                        key.key_id
                    )));
                }
                let _ = decode_ed25519_pubkey(&key.public_key_b64)?;
                valid_active_keys += 1;
            }
            if member.role == TeamMemberRole::Owner && valid_active_keys > 0 {
                active_owners += 1;
            }
        }

        if active_owners == 0 {
            return Err(TeamCryptoError::InvalidManifest(
                "manifest must contain at least one Owner with an active Ed25519 public key"
                    .to_string(),
            ));
        }
        Ok(())
    }
}

/// Signed Team Vault member manifest verified on every pull/apply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedMemberManifest {
    pub body: MemberManifestBody,
    pub signer_member_id: String,
    pub signer_key_id: String,
    /// Standard Base64 of 64-byte Ed25519 signature over `body.canonical_signing_bytes()`.
    pub signature_b64: String,
}

impl SignedMemberManifest {
    /// Canonical SHA-256 digest of the manifest body (used for `prev_manifest_hash` chaining).
    #[must_use]
    pub fn canonical_hash(&self) -> String {
        self.body.canonical_hash()
    }
}

/// Local trusted manifest anchor & verified history persisted per team vault (contains ZERO
/// private keys — only public keys, epochs, and verified signed manifests!).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrustedManifestState {
    pub format: String,
    pub version: u32,
    pub vault_id: String,
    /// Pinned Base64-encoded 32-byte Ed25519 public key of the epoch-1 root Owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_root_owner_pubkey_b64: Option<String>,
    /// Latest cryptographically verified manifest.
    pub current: SignedMemberManifest,
    /// Last compacted verified manifest dropped when `chain` exceeded [`MAX_MANIFEST_CHAIN_LEN`],
    /// preserving uninterrupted verification across `load_checked` beyond epoch 64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_anchor: Option<SignedMemberManifest>,
    /// Historical verified manifests kept for offline peers to catch up via chain verification.
    #[serde(default)]
    pub chain: Vec<SignedMemberManifest>,
    /// Historical public keys keyed by `key_id` (including keys later rotated/revoked)
    /// so past audit trail signatures remain cryptographically verifiable.
    #[serde(default)]
    pub historical_public_keys: BTreeMap<String, String>,
}

impl TrustedManifestState {
    /// Constructs an initial trusted state from a verified epoch-1 [`SignedMemberManifest`].
    pub fn from_genesis(
        manifest: SignedMemberManifest,
        pinned_root_owner_pubkey_b64: Option<String>,
    ) -> Result<Self, TeamCryptoError> {
        let root_pin = match pinned_root_owner_pubkey_b64 {
            Some(pin) => Some(pin),
            None => manifest
                .body
                .find_member(&manifest.signer_member_id)
                .and_then(|m| {
                    m.public_keys
                        .iter()
                        .find(|k| k.key_id == manifest.signer_key_id)
                })
                .map(|k| k.public_key_b64.clone()),
        };
        verify_manifest_transition(
            &manifest,
            &manifest.body.vault_id,
            None,
            root_pin.as_deref(),
        )?;
        let mut historical_public_keys = BTreeMap::new();
        record_manifest_pubkeys(&manifest, &mut historical_public_keys);
        Ok(Self {
            format: TEAM_MANIFEST_CACHE_FORMAT.to_string(),
            version: TEAM_MANIFEST_CACHE_VERSION,
            vault_id: manifest.body.vault_id.clone(),
            pinned_root_owner_pubkey_b64: root_pin,
            current: manifest,
            checkpoint_anchor: None,
            chain: Vec::new(),
            historical_public_keys,
        })
    }

    /// Initializes a [`TrustedManifestState`] on first join at ANY epoch `>= 1` by verifying the
    /// complete uninterrupted chain from epoch 1 through `latest` (binding `pinned_root_owner_pubkey_b64`
    /// when present or pinning the epoch-1 Owner key via TOFU).
    pub fn from_chain(
        incoming_chain: &[SignedMemberManifest],
        latest: SignedMemberManifest,
        expected_vault_id: &str,
        pinned_root_owner_pubkey_b64: Option<&str>,
    ) -> Result<Self, TeamCryptoError> {
        if latest.body.manifest_epoch == 1 {
            return Self::from_genesis(
                latest,
                pinned_root_owner_pubkey_b64.map(ToString::to_string),
            );
        }
        verify_manifest_chain(
            incoming_chain,
            &latest,
            expected_vault_id,
            None,
            pinned_root_owner_pubkey_b64,
        )?;
        let genesis = incoming_chain
            .iter()
            .find(|m| m.body.manifest_epoch == 1)
            .cloned()
            .ok_or_else(|| TeamCryptoError::ManifestChainBroken {
                vault_id: expected_vault_id.to_string(),
                epoch: latest.body.manifest_epoch,
            })?;
        let mut state = Self::from_genesis(
            genesis,
            pinned_root_owner_pubkey_b64.map(ToString::to_string),
        )?;
        state.advance_with_verified(incoming_chain, latest)?;
        Ok(state)
    }

    /// Advances this trusted state to a newer verified manifest (plus any intermediate chain steps).
    pub fn advance_with_verified(
        &mut self,
        incoming_chain: &[SignedMemberManifest],
        latest: SignedMemberManifest,
    ) -> Result<(), TeamCryptoError> {
        verify_manifest_chain(
            incoming_chain,
            &latest,
            &self.vault_id,
            Some(&self.current),
            self.pinned_root_owner_pubkey_b64.as_deref(),
        )?;

        if latest.body.manifest_epoch == self.current.body.manifest_epoch {
            return Ok(());
        }

        // Preserve previous current manifest in bounded history chain for peers.
        self.chain.push(self.current.clone());
        for step in incoming_chain {
            if step.body.manifest_epoch > self.current.body.manifest_epoch
                && step.body.manifest_epoch < latest.body.manifest_epoch
            {
                record_manifest_pubkeys(step, &mut self.historical_public_keys);
                self.chain.push(step.clone());
            }
        }
        self.chain.sort_by_key(|m| m.body.manifest_epoch);
        self.chain.dedup_by_key(|m| m.body.manifest_epoch);
        if self.chain.len() > MAX_MANIFEST_CHAIN_LEN {
            let excess = self.chain.len() - MAX_MANIFEST_CHAIN_LEN;
            if let Some(last_dropped) = self.chain.get(excess - 1).cloned() {
                record_manifest_pubkeys(&last_dropped, &mut self.historical_public_keys);
                self.checkpoint_anchor = Some(last_dropped);
            }
            self.chain.drain(0..excess);
        }
        record_manifest_pubkeys(&latest, &mut self.historical_public_keys);
        self.current = latest;
        Ok(())
    }

    /// Looks up a public key by `key_id` across both active and historical keys (for audit verification).
    #[must_use]
    pub fn lookup_any_pubkey(&self, key_id: &str) -> Option<[u8; 32]> {
        for member in &self.current.body.members {
            if let Some(k) = member.public_keys.iter().find(|k| k.key_id == key_id)
                && let Ok(bytes) = decode_ed25519_pubkey(&k.public_key_b64)
            {
                return Some(bytes);
            }
        }
        self.historical_public_keys
            .get(key_id)
            .and_then(|b64| decode_ed25519_pubkey(b64).ok())
    }

    /// Atomically persists the non-secret trusted manifest cache to disk.
    pub fn save_to_disk(&self, path: &Path) -> Result<(), TeamCryptoError> {
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| TeamCryptoError::Io(format!("serialize manifest cache: {e}")))?;
        write_private_file_atomic(path, &bytes)
            .map_err(|e| TeamCryptoError::Io(format!("write manifest cache: {e}")))
    }

    /// Loads and cryptographically re-verifies the trusted manifest cache from disk.
    pub fn load_checked(
        path: &Path,
        expected_vault_id: &str,
        pinned_root_owner_pubkey_b64: Option<&str>,
    ) -> Result<Option<Self>, TeamCryptoError> {
        if !path.exists() {
            return Ok(None);
        }
        let raw = std::fs::read(path)
            .map_err(|e| TeamCryptoError::Io(format!("read manifest cache: {e}")))?;
        let parsed: Self = serde_json::from_slice(&raw).map_err(|e| {
            TeamCryptoError::InvalidManifest(format!("corrupted manifest cache: {e}"))
        })?;
        if parsed.format != TEAM_MANIFEST_CACHE_FORMAT
            || parsed.version != TEAM_MANIFEST_CACHE_VERSION
        {
            return Err(TeamCryptoError::UnsupportedFormat(format!(
                "{} v{}",
                parsed.format, parsed.version
            )));
        }
        if parsed.vault_id != expected_vault_id {
            return Err(TeamCryptoError::InvalidManifest(format!(
                "manifest cache vault_id '{}' does not match '{expected_vault_id}'",
                parsed.vault_id
            )));
        }
        // Re-verify cached chain integrity from checkpoint anchor (if compacted past epoch 64)
        // or from genesis epoch 1 (with pinned root Owner key).
        let effective_pin =
            pinned_root_owner_pubkey_b64.or(parsed.pinned_root_owner_pubkey_b64.as_deref());
        if let Some(ref anchor) = parsed.checkpoint_anchor {
            anchor.body.validate_structure(expected_vault_id)?;
            if anchor.body.manifest_epoch == 1 {
                verify_manifest_transition(anchor, expected_vault_id, None, effective_pin)?;
            } else {
                let signer_pubkey =
                    parsed
                        .lookup_any_pubkey(&anchor.signer_key_id)
                        .ok_or_else(|| TeamCryptoError::UnknownKey {
                            member_id: anchor.signer_member_id.clone(),
                            key_id: anchor.signer_key_id.clone(),
                        })?;
                verify_ed25519_signature(
                    &signer_pubkey,
                    &anchor.body.canonical_signing_bytes(),
                    &anchor.signature_b64,
                    &format!(
                        "compacted checkpoint manifest epoch {} by '{}' ({})",
                        anchor.body.manifest_epoch, anchor.signer_member_id, anchor.signer_key_id
                    ),
                )?;
            }
            verify_manifest_chain(
                &parsed.chain,
                &parsed.current,
                expected_vault_id,
                Some(anchor),
                effective_pin,
            )?;
        } else {
            verify_manifest_chain(
                &parsed.chain,
                &parsed.current,
                expected_vault_id,
                None,
                effective_pin,
            )?;
        }
        Ok(Some(parsed))
    }
}

fn record_manifest_pubkeys(manifest: &SignedMemberManifest, dest: &mut BTreeMap<String, String>) {
    for member in &manifest.body.members {
        for key in &member.public_keys {
            dest.insert(key.key_id.clone(), key.public_key_b64.clone());
        }
    }
}

/// Verifies a single manifest transition (`previous_trusted -> candidate`) or epoch-1 bootstrap.
///
/// Enforces:
/// 1. Structural integrity & non-empty active Owner set.
/// 2. Monotonic `manifest_epoch` (rejects rollback & same-epoch equivocation).
/// 3. Exact `prev_manifest_hash` link to `previous_trusted`.
/// 4. Signer authority verified against **`previous_trusted`** (`Owner` or `Admin` with active
///    non-revoked key — never trusting the untrusted candidate's self-declared role!).
/// 5. Privilege escalation check (`Admin` cannot grant or alter `Owner` role!).
/// 6. Exact Ed25519 signature verification over `candidate.body.canonical_signing_bytes()`.
pub fn verify_manifest_transition(
    candidate: &SignedMemberManifest,
    expected_vault_id: &str,
    previous_trusted: Option<&SignedMemberManifest>,
    pinned_root_owner_pubkey_b64: Option<&str>,
) -> Result<(), TeamCryptoError> {
    candidate.body.validate_structure(expected_vault_id)?;

    if let Some(prev) = previous_trusted {
        if candidate.body.manifest_epoch < prev.body.manifest_epoch {
            return Err(TeamCryptoError::ManifestRollback {
                vault_id: expected_vault_id.to_string(),
                trusted_epoch: prev.body.manifest_epoch,
                incoming_epoch: candidate.body.manifest_epoch,
            });
        }
        if candidate.body.manifest_epoch == prev.body.manifest_epoch {
            if candidate.canonical_hash() != prev.canonical_hash()
                || candidate.signer_member_id != prev.signer_member_id
                || candidate.signer_key_id != prev.signer_key_id
                || candidate.signature_b64 != prev.signature_b64
            {
                return Err(TeamCryptoError::ManifestEquivocation {
                    vault_id: expected_vault_id.to_string(),
                    epoch: candidate.body.manifest_epoch,
                });
            }
            return Ok(());
        }
        if candidate.body.manifest_epoch != prev.body.manifest_epoch.saturating_add(1) {
            return Err(TeamCryptoError::ManifestChainBroken {
                vault_id: expected_vault_id.to_string(),
                epoch: candidate.body.manifest_epoch,
            });
        }
        let expected_prev_hash = prev.canonical_hash();
        if candidate.body.prev_manifest_hash.as_deref() != Some(expected_prev_hash.as_str()) {
            return Err(TeamCryptoError::ManifestChainBroken {
                vault_id: expected_vault_id.to_string(),
                epoch: candidate.body.manifest_epoch,
            });
        }

        // CRITICAL: Look up signer authority in `prev` (the previously trusted manifest!).
        let (signer_record, signer_pubkey) = prev
            .body
            .resolve_active_key(&candidate.signer_member_id, &candidate.signer_key_id)?;
        if !signer_record.role.can_manage_manifest() {
            return Err(TeamCryptoError::UnauthorizedManifestSigner {
                member_id: signer_record.member_id.clone(),
                role: signer_record.role.as_str().to_string(),
            });
        }

        // Enforce Admin cannot grant, revoke, or modify any Owner membership or Owner keys!
        if signer_record.role == TeamMemberRole::Admin {
            verify_admin_did_not_touch_owners(
                &prev.body,
                &candidate.body,
                &signer_record.member_id,
            )?;
        }

        // Ensure previously revoked keys cannot be silently resurrected!
        for old_rev in &prev.body.revoked_keys {
            if !candidate.body.is_key_revoked(&old_rev.key_id) {
                return Err(TeamCryptoError::InvalidManifest(format!(
                    "revoked key '{}' cannot be removed from revoked_keys",
                    old_rev.key_id
                )));
            }
        }

        verify_ed25519_signature(
            &signer_pubkey,
            &candidate.body.canonical_signing_bytes(),
            &candidate.signature_b64,
            &format!(
                "manifest epoch {} by '{}' ({})",
                candidate.body.manifest_epoch, candidate.signer_member_id, candidate.signer_key_id
            ),
        )?;
    } else {
        if candidate.body.manifest_epoch != 1 {
            return Err(TeamCryptoError::ManifestChainBroken {
                vault_id: expected_vault_id.to_string(),
                epoch: candidate.body.manifest_epoch,
            });
        }
        let (signer_record, signer_pubkey) = candidate
            .body
            .resolve_active_key(&candidate.signer_member_id, &candidate.signer_key_id)?;
        if signer_record.role != TeamMemberRole::Owner {
            return Err(TeamCryptoError::UnauthorizedManifestSigner {
                member_id: signer_record.member_id.clone(),
                role: signer_record.role.as_str().to_string(),
            });
        }
        if let Some(pin_b64) = pinned_root_owner_pubkey_b64 {
            let pin_bytes = decode_ed25519_pubkey(pin_b64)?;
            if pin_bytes != signer_pubkey {
                return Err(TeamCryptoError::RootOwnerKeyMismatch {
                    vault_id: expected_vault_id.to_string(),
                });
            }
        }
        verify_ed25519_signature(
            &signer_pubkey,
            &candidate.body.canonical_signing_bytes(),
            &candidate.signature_b64,
            &format!(
                "genesis manifest epoch 1 by '{}' ({})",
                candidate.signer_member_id, candidate.signer_key_id
            ),
        )?;
    }
    Ok(())
}

fn verify_admin_did_not_touch_owners(
    prev: &MemberManifestBody,
    next: &MemberManifestBody,
    admin_member_id: &str,
) -> Result<(), TeamCryptoError> {
    let prev_owners: BTreeMap<&str, &TeamMemberRecord> = prev
        .members
        .iter()
        .filter(|m| m.role == TeamMemberRole::Owner)
        .map(|m| (m.member_id.as_str(), m))
        .collect();
    let next_owners: BTreeMap<&str, &TeamMemberRecord> = next
        .members
        .iter()
        .filter(|m| m.role == TeamMemberRole::Owner)
        .map(|m| (m.member_id.as_str(), m))
        .collect();

    if prev_owners.len() != next_owners.len() {
        return Err(TeamCryptoError::AdminCannotModifyOwner {
            signer_member_id: admin_member_id.to_string(),
        });
    }
    for (id, prev_owner) in prev_owners {
        match next_owners.get(id) {
            Some(next_owner) if *next_owner == prev_owner => {}
            _ => {
                return Err(TeamCryptoError::AdminCannotModifyOwner {
                    signer_member_id: admin_member_id.to_string(),
                });
            }
        }
    }
    Ok(())
}

/// Verifies an uninterrupted manifest chain (`chain` + `latest`) from `previous_trusted` (or
/// genesis epoch 1 with optional pinned root Owner key).
pub fn verify_manifest_chain(
    chain: &[SignedMemberManifest],
    latest: &SignedMemberManifest,
    expected_vault_id: &str,
    previous_trusted: Option<&SignedMemberManifest>,
    pinned_root_owner_pubkey_b64: Option<&str>,
) -> Result<(), TeamCryptoError> {
    if chain.len() > MAX_MANIFEST_CHAIN_LEN {
        return Err(TeamCryptoError::InvalidManifest(format!(
            "manifest chain length {} exceeds maximum allowed ({MAX_MANIFEST_CHAIN_LEN})",
            chain.len()
        )));
    }
    if let Some(prev) = previous_trusted {
        if latest.body.manifest_epoch < prev.body.manifest_epoch {
            return Err(TeamCryptoError::ManifestRollback {
                vault_id: expected_vault_id.to_string(),
                trusted_epoch: prev.body.manifest_epoch,
                incoming_epoch: latest.body.manifest_epoch,
            });
        }
        if latest.body.manifest_epoch == prev.body.manifest_epoch {
            return verify_manifest_transition(
                latest,
                expected_vault_id,
                Some(prev),
                pinned_root_owner_pubkey_b64,
            );
        }
    }

    let start_epoch = previous_trusted.map_or(0, |m| m.body.manifest_epoch);
    let mut ordered: Vec<&SignedMemberManifest> = chain
        .iter()
        .filter(|m| {
            m.body.manifest_epoch > start_epoch
                && m.body.manifest_epoch < latest.body.manifest_epoch
        })
        .collect();
    ordered.sort_by_key(|m| m.body.manifest_epoch);
    ordered.push(latest);

    let mut anchor: Option<&SignedMemberManifest> = previous_trusted;
    for step in ordered {
        verify_manifest_transition(
            step,
            expected_vault_id,
            anchor,
            pinned_root_owner_pubkey_b64,
        )?;
        anchor = Some(step);
    }
    Ok(())
}
