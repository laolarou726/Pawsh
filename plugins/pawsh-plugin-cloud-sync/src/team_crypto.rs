//! Team-Vault Ed25519 Cryptographic Hardening (`ring::signature::Ed25519KeyPair`).
//!
//! Eliminates client-side-only role enforcement by binding every team-vault push and membership
//! change to cryptographic Ed25519 signatures verified on every pull/apply:
//! 1. **Keychain-Only Signing Keys**: Each member's Ed25519 PKCS#8 signing keypair is generated
//!    via `ring::rand::SystemRandom` and stored **EXCLUSIVELY in the OS keychain**
//!    ([`pawsh_ssh::credentials::CredentialStore`]) — NEVER in `config.toml`, JSON files, or logs.
//!    All PKCS#8 seed buffers are wrapped in [`Zeroizing`] so private key material is wiped on drop.
//! 2. **Signed Member Manifest (`SignedMemberManifest`)**: Versioned, hash-chained, monotonically
//!    increasing `manifest_epoch` listing every member's `member_id`, `display_name`,
//!    `role` (`Owner` | `Admin` | `Editor` | `Viewer`), active `public_keys`, and `revoked_keys`.
//!    Every epoch transition `E -> E+1` MUST be signed by an active non-revoked `Owner` or `Admin`
//!    key in epoch `E` (or pinned TOFU root Owner key for epoch 1), preventing forged manifests,
//!    rollback replay attacks, and privilege escalation.
//! 3. **Signed Push Envelopes (`SignedTeamPushEnvelope`)**: Wraps every encrypted team vault
//!    envelope + canonical metadata (`vault_id`, `scope`, `revision`, `parent_hash`,
//!    `timestamp_utc`, `author_member_id`, `author_key_id`, `payload_sha256`) with an Ed25519
//!    signature verified against the author's active non-revoked key AND cryptographic role
//!    (`Viewer` pushes are ALWAYS rejected even if a malicious client spoofs its local role flag!).
//! 4. **Key Rotation & Revocation**: Supports rotating a member's own signing key and revoking
//!    keys/members while incrementing `encryption_key_epoch` so clients trigger an explicit
//!    team-vault encryption-key rotation / re-wrap warning.

use crate::PLUGIN_ID;
use crate::config::{TeamMemberRole, is_valid_vault_id};
use crate::crypto::{VaultEncryptedEnvelope, sha256_hex};
pub use crate::team_manifest::{
    MemberManifestBody, MemberPublicKey, RevokedKeyRecord, SignedMemberManifest, TeamMemberRecord,
    TrustedManifestState, verify_manifest_chain, verify_manifest_transition,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use jiff::Timestamp;
use pawsh_ssh::credentials::{CredentialKey, CredentialReadOptions, CredentialStore, SecretString};
use ring::rand::SystemRandom;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;
use zeroize::Zeroizing;

pub const MEMBER_MANIFEST_FORMAT: &str = "pawsh-team-member-manifest";
pub const MEMBER_MANIFEST_VERSION: u32 = 1;
pub const SIGNED_TEAM_ENVELOPE_FORMAT: &str = "pawsh-signed-team-push";
pub const SIGNED_TEAM_ENVELOPE_VERSION: u32 = 1;
pub const TEAM_MANIFEST_CACHE_FORMAT: &str = "pawsh-team-manifest-cache";
pub const TEAM_MANIFEST_CACHE_VERSION: u32 = 1;

const TEAM_SIGNING_KEY_NAMESPACE_HOST: &str = "team-signing.pawsh.local";
const TEAM_SIGNING_KEY_NAMESPACE_PORT: u16 = 443;

const PUSH_SIGNING_DOMAIN: &[u8] = b"pawsh.cloud_sync.team_push.v1\0";
const PAYLOAD_DIGEST_DOMAIN: &[u8] = b"pawsh.cloud_sync.team_payload_sha256.v1\0";

/// Maximum cached historical manifest chain length kept alongside the current manifest.
pub const MAX_MANIFEST_CHAIN_LEN: usize = 64;
/// Maximum active members permitted inside a single team vault manifest.
pub const MAX_MANIFEST_MEMBERS: usize = 512;
/// Maximum revoked key records retained inside a manifest.
pub const MAX_MANIFEST_REVOKED_KEYS: usize = 2_048;

/// Cryptographic verification and key-management errors for Shared Team Vaults.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum TeamCryptoError {
    #[error("invalid team vault ID: {0}")]
    InvalidVaultId(String),
    #[error("invalid member ID: {0}")]
    InvalidMemberId(String),
    #[error("OS keychain error while accessing Ed25519 signing key: {0}")]
    Keychain(String),
    #[error("Ed25519 signing key '{key_id}' for member '{member_id}' was not found in OS keychain")]
    SigningKeyMissing { member_id: String, key_id: String },
    #[error("Ed25519 key generation or parsing failed: {0}")]
    KeyGeneration(String),
    #[error("invalid public key or signature encoding: {0}")]
    InvalidEncoding(String),
    #[error("unsupported manifest or envelope format/version: {0}")]
    UnsupportedFormat(String),
    #[error("corrupted member manifest: {0}")]
    InvalidManifest(String),
    #[error(
        "manifest rollback rejected for vault '{vault_id}': received epoch {incoming_epoch} < trusted epoch {trusted_epoch}"
    )]
    ManifestRollback {
        vault_id: String,
        trusted_epoch: u64,
        incoming_epoch: u64,
    },
    #[error(
        "manifest equivocation rejected for vault '{vault_id}' at epoch {epoch}: digest mismatch"
    )]
    ManifestEquivocation { vault_id: String, epoch: u64 },
    #[error(
        "manifest hash chain broken for vault '{vault_id}' at epoch {epoch}: previous hash mismatch"
    )]
    ManifestChainBroken { vault_id: String, epoch: u64 },
    #[error(
        "pinned root Owner key mismatch for vault '{vault_id}': epoch 1 manifest was not signed by the pinned Owner key"
    )]
    RootOwnerKeyMismatch { vault_id: String },
    #[error(
        "unauthorized manifest signer '{member_id}' (role '{role}'): only Owner or Admin may update member manifests"
    )]
    UnauthorizedManifestSigner { member_id: String, role: String },
    #[error(
        "privilege escalation rejected: Admin '{signer_member_id}' cannot modify or grant Owner role"
    )]
    AdminCannotModifyOwner { signer_member_id: String },
    #[error(
        "cryptographic role enforcement rejected push from Viewer '{member_id}': Viewers are strictly read-only"
    )]
    ViewerPushForbidden { member_id: String },
    #[error("key '{key_id}' for member '{member_id}' has been revoked")]
    RevokedKey { member_id: String, key_id: String },
    #[error("member '{member_id}' is not registered in the verified team manifest")]
    UnknownMember { member_id: String },
    #[error("signing key '{key_id}' is not active for member '{member_id}'")]
    UnknownKey { member_id: String, key_id: String },
    #[error("Ed25519 signature verification failed for {context}")]
    InvalidSignature { context: String },
    #[error("signed push payload SHA-256 mismatch (ciphertext or envelope metadata was tampered)")]
    PayloadHashMismatch,
    #[error("signed push metadata mismatch: {0}")]
    MetadataMismatch(String),
    #[error("manifest cache I/O error: {0}")]
    Io(String),
}

/// Canonical metadata signed by the pushing member's Ed25519 key on every team-vault push.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedTeamPushMetadata {
    pub vault_id: String,
    pub scope: String,
    pub revision: u64,
    pub parent_hash: String,
    pub timestamp_utc: String,
    pub author_member_id: String,
    pub author_key_id: String,
    /// Lowercase hex SHA-256 digest of the canonical encrypted payload envelope.
    pub payload_sha256: String,
}

impl SignedTeamPushMetadata {
    /// Deterministic length-prefixed byte buffer signed by Ed25519.
    #[must_use]
    pub fn canonical_signing_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(256);
        out.extend_from_slice(PUSH_SIGNING_DOMAIN);
        push_len_prefixed(&mut out, self.vault_id.as_bytes());
        push_len_prefixed(&mut out, self.scope.as_bytes());
        out.extend_from_slice(&self.revision.to_be_bytes());
        push_len_prefixed(&mut out, self.parent_hash.as_bytes());
        push_len_prefixed(&mut out, self.timestamp_utc.as_bytes());
        push_len_prefixed(&mut out, self.author_member_id.as_bytes());
        push_len_prefixed(&mut out, self.author_key_id.as_bytes());
        push_len_prefixed(&mut out, self.payload_sha256.as_bytes());
        out
    }
}

/// Signed Team Vault push envelope uploaded to remote storage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedTeamPushEnvelope {
    pub format: String,
    pub version: u32,
    pub metadata: SignedTeamPushMetadata,
    /// Standard Base64 of 64-byte Ed25519 signature over `metadata.canonical_signing_bytes()`.
    pub signature_b64: String,
    /// Encrypted payload envelope (Argon2id + HKDF-SHA256 + AEAD).
    pub encrypted_envelope: VaultEncryptedEnvelope,
    /// Signed member manifest active at the time of push.
    pub manifest: SignedMemberManifest,
    /// Optional ordered historical manifests allowing offline peers to verify multi-epoch jumps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manifest_chain: Vec<SignedMemberManifest>,
}

impl SignedTeamPushEnvelope {
    /// Deterministic SHA-256 envelope hash binding encrypted payload + signature + manifest hash.
    #[must_use]
    pub fn signed_envelope_hash(&self) -> String {
        let mut buf = Vec::with_capacity(256);
        buf.extend_from_slice(b"pawsh-signed-team-envelope-hash-v1\0");
        push_len_prefixed(&mut buf, self.encrypted_envelope.envelope_hash().as_bytes());
        push_len_prefixed(&mut buf, self.metadata.payload_sha256.as_bytes());
        push_len_prefixed(&mut buf, self.signature_b64.as_bytes());
        push_len_prefixed(&mut buf, self.manifest.canonical_hash().as_bytes());
        sha256_hex(&buf)
    }
}

/// Verified cryptographic identity returned by [`verify_signed_team_push`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedTeamPush {
    pub author_member_id: String,
    pub author_display_name: String,
    pub author_role: TeamMemberRole,
    pub author_key_id: String,
    pub verified_manifest: SignedMemberManifest,
    pub manifest_epoch: u64,
    pub encryption_key_epoch: u64,
    pub encryption_key_rotation_recommended: bool,
}

/// Generated public metadata returned when creating a fresh Ed25519 keypair in the OS keychain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedSigningKey {
    pub key_id: String,
    pub public_key_b64: String,
    pub created_at: String,
}

/// Outcome of rotating a member's signing key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRotationOutcome {
    pub old_key_id: String,
    pub new_key: GeneratedSigningKey,
    pub updated_manifest: SignedMemberManifest,
    pub old_key_revoked: bool,
}

/// Outcome of revoking a member key (or all keys of a member).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRevocationOutcome {
    pub revoked_key_ids: Vec<String>,
    pub updated_manifest: SignedMemberManifest,
    pub new_encryption_key_epoch: u64,
}

/// Computes the deterministic canonical SHA-256 hex digest of a [`VaultEncryptedEnvelope`]
/// bound into [`SignedTeamPushMetadata::payload_sha256`].
#[must_use]
pub fn canonical_encrypted_envelope_sha256(env: &VaultEncryptedEnvelope) -> String {
    let mut buf = Vec::with_capacity(512);
    buf.extend_from_slice(PAYLOAD_DIGEST_DOMAIN);
    push_len_prefixed(&mut buf, &env.canonical_aad());
    push_len_prefixed(&mut buf, env.ciphertext_b64.as_bytes());
    sha256_hex(&buf)
}

/// Validates a safe team member ID (`1..=64` ASCII `[A-Za-z0-9._@-]`).
#[must_use]
pub fn is_valid_member_id(member_id: &str) -> bool {
    !member_id.is_empty()
        && member_id.len() <= 64
        && member_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'@'))
}

/// Builds the isolated OS keychain [`CredentialKey`] storing a member's Ed25519 PKCS#8 private key.
///
/// Private signing keys live **EXCLUSIVELY** in the OS keychain and NEVER appear in config files.
#[must_use]
pub fn signing_key_credential_key(vault_id: &str, member_id: &str, key_id: &str) -> CredentialKey {
    let clean = |s: &str| -> String {
        s.trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'))
            .take(64)
            .collect()
    };
    CredentialKey::password(
        TEAM_SIGNING_KEY_NAMESPACE_HOST,
        TEAM_SIGNING_KEY_NAMESPACE_PORT,
        &format!(
            "ed25519:{}:{}:{}",
            clean(vault_id),
            clean(member_id),
            clean(key_id)
        ),
    )
}

/// Returns `<config_root>/plugins/pawsh.cloud_sync/team-manifest-<vault_id>.json`.
#[must_use]
pub fn team_manifest_cache_path(config_root: &Path, vault_id: &str) -> PathBuf {
    let safe_id = crate::config::sanitize_vault_id(vault_id);
    config_root
        .join("plugins")
        .join(PLUGIN_ID)
        .join(format!("team-manifest-{safe_id}.json"))
}

/// Generates a fresh Ed25519 signing keypair using `ring::rand::SystemRandom`, stores its PKCS#8
/// document **EXCLUSIVELY in the OS keychain** via `store`, and zeroizes all private key bytes.
pub async fn generate_and_store_signing_key(
    store: &dyn CredentialStore,
    vault_id: &str,
    member_id: &str,
) -> Result<GeneratedSigningKey, TeamCryptoError> {
    if !is_valid_vault_id(vault_id) {
        return Err(TeamCryptoError::InvalidVaultId(vault_id.to_string()));
    }
    if !is_valid_member_id(member_id) {
        return Err(TeamCryptoError::InvalidMemberId(member_id.to_string()));
    }

    let rng = SystemRandom::new();
    let pkcs8_doc = Ed25519KeyPair::generate_pkcs8(&rng)
        .map_err(|_| TeamCryptoError::KeyGeneration("CSPRNG failed".to_string()))?;
    let pkcs8_bytes = Zeroizing::new(pkcs8_doc.as_ref().to_vec());
    let keypair = Ed25519KeyPair::from_pkcs8(pkcs8_bytes.as_ref())
        .map_err(|_| TeamCryptoError::KeyGeneration("invalid generated PKCS#8".to_string()))?;

    let pub_bytes = keypair.public_key().as_ref();
    let public_key_b64 = BASE64.encode(pub_bytes);
    let key_id = format!("k-{}", &sha256_hex(pub_bytes)[..16]);
    let created_at = Timestamp::now().to_string();

    let pkcs8_b64 = Zeroizing::new(BASE64.encode(pkcs8_bytes.as_slice()));
    let secret = SecretString::new(pkcs8_b64.as_str());
    let cred_key = signing_key_credential_key(vault_id, member_id, &key_id);
    store
        .store(&cred_key, &secret)
        .await
        .map_err(|e| TeamCryptoError::Keychain(e.to_string()))?;

    Ok(GeneratedSigningKey {
        key_id,
        public_key_b64,
        created_at,
    })
}

/// Deletes an Ed25519 signing keypair from the OS keychain cleanly (e.g. after rotation/revocation).
pub async fn delete_signing_key_from_keychain(
    store: &dyn CredentialStore,
    vault_id: &str,
    member_id: &str,
    key_id: &str,
) -> Result<(), TeamCryptoError> {
    let cred_key = signing_key_credential_key(vault_id, member_id, key_id);
    store
        .delete(&cred_key)
        .await
        .map_err(|e| TeamCryptoError::Keychain(e.to_string()))
}

/// Loads an Ed25519 signing keypair from the OS keychain into zeroizing RAM and signs `message`.
pub async fn sign_bytes_with_keychain_key(
    store: &dyn CredentialStore,
    vault_id: &str,
    member_id: &str,
    key_id: &str,
    message: &[u8],
) -> Result<String, TeamCryptoError> {
    let cred_key = signing_key_credential_key(vault_id, member_id, key_id);
    let opts = CredentialReadOptions::for_key(&cred_key, false);
    let secret = store
        .get(&cred_key, &opts)
        .await
        .map_err(|e| TeamCryptoError::Keychain(e.to_string()))?
        .ok_or_else(|| TeamCryptoError::SigningKeyMissing {
            member_id: member_id.to_string(),
            key_id: key_id.to_string(),
        })?;

    let pkcs8_bytes =
        Zeroizing::new(BASE64.decode(secret.expose().trim()).map_err(|_| {
            TeamCryptoError::InvalidEncoding("corrupted PKCS#8 base64".to_string())
        })?);
    let keypair = Ed25519KeyPair::from_pkcs8(pkcs8_bytes.as_ref())
        .map_err(|_| TeamCryptoError::KeyGeneration("corrupted Ed25519 PKCS#8 key".to_string()))?;
    let sig = keypair.sign(message);
    Ok(BASE64.encode(sig.as_ref()))
}

/// Verifies a raw Base64 Ed25519 signature against a 32-byte public key and canonical message.
pub fn verify_ed25519_signature(
    public_key_bytes: &[u8; 32],
    message: &[u8],
    signature_b64: &str,
    context: &str,
) -> Result<(), TeamCryptoError> {
    let sig_bytes = BASE64
        .decode(signature_b64.trim())
        .map_err(|_| TeamCryptoError::InvalidEncoding("invalid base64 signature".to_string()))?;
    if sig_bytes.len() != 64 {
        return Err(TeamCryptoError::InvalidEncoding(format!(
            "Ed25519 signature must be 64 bytes, got {}",
            sig_bytes.len()
        )));
    }
    let verifier = UnparsedPublicKey::new(&ED25519, public_key_bytes);
    verifier
        .verify(message, &sig_bytes)
        .map_err(|_| TeamCryptoError::InvalidSignature {
            context: context.to_string(),
        })
}

/// Decodes a Base64-encoded 32-byte Ed25519 public key.
pub fn decode_ed25519_pubkey(pubkey_b64: &str) -> Result<[u8; 32], TeamCryptoError> {
    let raw = BASE64
        .decode(pubkey_b64.trim())
        .map_err(|_| TeamCryptoError::InvalidEncoding("invalid base64 public key".to_string()))?;
    raw.try_into().map_err(|_| {
        TeamCryptoError::InvalidEncoding("Ed25519 public key must be exactly 32 bytes".to_string())
    })
}

/// Bootstraps a new Team Vault by generating the founding `Owner`'s Ed25519 keypair in the OS
/// keychain and signing epoch 1 of [`SignedMemberManifest`].
pub async fn bootstrap_team_owner_manifest(
    store: &dyn CredentialStore,
    vault_id: &str,
    owner_member_id: &str,
    owner_display_name: &str,
) -> Result<(GeneratedSigningKey, TrustedManifestState), TeamCryptoError> {
    let key = generate_and_store_signing_key(store, vault_id, owner_member_id).await?;
    let body = MemberManifestBody {
        format: MEMBER_MANIFEST_FORMAT.to_string(),
        version: MEMBER_MANIFEST_VERSION,
        vault_id: vault_id.to_string(),
        manifest_epoch: 1,
        prev_manifest_hash: None,
        updated_at: Timestamp::now().to_string(),
        encryption_key_epoch: 1,
        members: vec![TeamMemberRecord {
            member_id: owner_member_id.to_string(),
            display_name: if owner_display_name.trim().is_empty() {
                owner_member_id.to_string()
            } else {
                owner_display_name.trim().to_string()
            },
            role: TeamMemberRole::Owner,
            public_keys: vec![MemberPublicKey {
                key_id: key.key_id.clone(),
                public_key_b64: key.public_key_b64.clone(),
                created_at: key.created_at.clone(),
            }],
        }],
        revoked_keys: Vec::new(),
    };
    let signed = sign_manifest_body(store, body, owner_member_id, &key.key_id).await?;
    let trusted = TrustedManifestState::from_genesis(signed, Some(key.public_key_b64.clone()))?;
    Ok((key, trusted))
}

/// Signs a [`MemberManifestBody`] with `(signer_member_id, signer_key_id)` from the OS keychain.
pub async fn sign_manifest_body(
    store: &dyn CredentialStore,
    body: MemberManifestBody,
    signer_member_id: &str,
    signer_key_id: &str,
) -> Result<SignedMemberManifest, TeamCryptoError> {
    let signing_bytes = body.canonical_signing_bytes();
    let signature_b64 = sign_bytes_with_keychain_key(
        store,
        &body.vault_id,
        signer_member_id,
        signer_key_id,
        &signing_bytes,
    )
    .await?;
    Ok(SignedMemberManifest {
        body,
        signer_member_id: signer_member_id.to_string(),
        signer_key_id: signer_key_id.to_string(),
        signature_b64,
    })
}

/// Adds or updates a member (role & public keys) in a new manifest epoch signed by an active
/// `Owner` or `Admin`.
pub async fn upsert_member_and_sign_manifest(
    store: &dyn CredentialStore,
    trusted: &TrustedManifestState,
    signer_member_id: &str,
    signer_key_id: &str,
    member: TeamMemberRecord,
) -> Result<SignedMemberManifest, TeamCryptoError> {
    let (signer, _) = trusted
        .current
        .body
        .resolve_active_key(signer_member_id, signer_key_id)?;
    if !signer.role.can_manage_manifest() {
        return Err(TeamCryptoError::UnauthorizedManifestSigner {
            member_id: signer.member_id.clone(),
            role: signer.role.as_str().to_string(),
        });
    }
    let existing_role = trusted
        .current
        .body
        .find_member(&member.member_id)
        .map(|m| m.role);
    if !signer.role.can_manage_target_role(member.role)
        || existing_role.is_some_and(|r| !signer.role.can_manage_target_role(r))
    {
        return Err(TeamCryptoError::AdminCannotModifyOwner {
            signer_member_id: signer_member_id.to_string(),
        });
    }

    let mut next_body = trusted.current.body.clone();
    next_body.manifest_epoch = next_body.manifest_epoch.saturating_add(1);
    next_body.prev_manifest_hash = Some(trusted.current.canonical_hash());
    next_body.updated_at = Timestamp::now().to_string();

    if let Some(existing) = next_body.find_member_mut(&member.member_id) {
        *existing = member;
    } else {
        next_body.members.push(member);
    }

    let signed = sign_manifest_body(store, next_body, signer_member_id, signer_key_id).await?;
    verify_manifest_transition(
        &signed,
        &trusted.vault_id,
        Some(&trusted.current),
        trusted.pinned_root_owner_pubkey_b64.as_deref(),
    )?;
    Ok(signed)
}

/// Rotates an Owner/Admin's own Ed25519 signing key:
/// 1. Generates a fresh Ed25519 keypair in the OS keychain.
/// 2. Produces epoch `E+1` adding the new public key and optionally revoking `old_key_id`
///    immediately.
/// 3. Signs epoch `E+1` using `old_key_id` (active in epoch `E`), verifies the transition, and
///    deletes `old_key_id` from the OS keychain if `revoke_old_immediately == true`.
pub async fn rotate_own_signing_key(
    store: &dyn CredentialStore,
    trusted: &TrustedManifestState,
    member_id: &str,
    old_key_id: &str,
    revoke_old_immediately: bool,
) -> Result<KeyRotationOutcome, TeamCryptoError> {
    let (member, _) = trusted
        .current
        .body
        .resolve_active_key(member_id, old_key_id)?;
    if !member.role.can_manage_manifest() {
        return Err(TeamCryptoError::UnauthorizedManifestSigner {
            member_id: member.member_id.clone(),
            role: member.role.as_str().to_string(),
        });
    }

    let new_key = generate_and_store_signing_key(store, &trusted.vault_id, member_id).await?;
    let mut next_body = trusted.current.body.clone();
    next_body.manifest_epoch = next_body.manifest_epoch.saturating_add(1);
    next_body.prev_manifest_hash = Some(trusted.current.canonical_hash());
    next_body.updated_at = Timestamp::now().to_string();

    if let Some(m) = next_body.find_member_mut(member_id) {
        m.public_keys.push(MemberPublicKey {
            key_id: new_key.key_id.clone(),
            public_key_b64: new_key.public_key_b64.clone(),
            created_at: new_key.created_at.clone(),
        });
        if revoke_old_immediately {
            m.public_keys.retain(|k| k.key_id != old_key_id);
        }
    }
    if revoke_old_immediately {
        next_body.revoked_keys.push(RevokedKeyRecord {
            key_id: old_key_id.to_string(),
            member_id: member_id.to_string(),
            revoked_at: Timestamp::now().to_string(),
            reason: "self_key_rotation".to_string(),
            revoked_by: member_id.to_string(),
        });
    }

    // Sign epoch E+1 with old_key_id (which is authorized in epoch E!).
    // NOTE: Callers MUST persist `updated_manifest` FIRST before deleting `old_key_id` from OS
    // keychain via `delete_signing_key_from_keychain` so a persistence failure cannot lose keys.
    let signed = sign_manifest_body(store, next_body, member_id, old_key_id).await?;
    verify_manifest_transition(
        &signed,
        &trusted.vault_id,
        Some(&trusted.current),
        trusted.pinned_root_owner_pubkey_b64.as_deref(),
    )?;

    Ok(KeyRotationOutcome {
        old_key_id: old_key_id.to_string(),
        new_key,
        updated_manifest: signed,
        old_key_revoked: revoke_old_immediately,
    })
}

/// Revokes a specific key (or all active keys when `target_key_id` is `None`) belonging to
/// `target_member_id`, increments `manifest_epoch` and `encryption_key_epoch`, and signs with
/// `(signer_member_id, signer_key_id)`.
pub async fn revoke_member_keys(
    store: &dyn CredentialStore,
    trusted: &TrustedManifestState,
    signer_member_id: &str,
    signer_key_id: &str,
    target_member_id: &str,
    target_key_id: Option<&str>,
    reason: &str,
) -> Result<KeyRevocationOutcome, TeamCryptoError> {
    let (signer, _) = trusted
        .current
        .body
        .resolve_active_key(signer_member_id, signer_key_id)?;
    if !signer.role.can_manage_manifest() {
        return Err(TeamCryptoError::UnauthorizedManifestSigner {
            member_id: signer.member_id.clone(),
            role: signer.role.as_str().to_string(),
        });
    }
    let target = trusted
        .current
        .body
        .find_member(target_member_id)
        .ok_or_else(|| TeamCryptoError::UnknownMember {
            member_id: target_member_id.to_string(),
        })?;
    if !signer.role.can_manage_target_role(target.role) {
        return Err(TeamCryptoError::AdminCannotModifyOwner {
            signer_member_id: signer_member_id.to_string(),
        });
    }

    let keys_to_revoke: Vec<String> = match target_key_id {
        Some(kid) => {
            if !target.public_keys.iter().any(|k| k.key_id == kid) {
                return Err(TeamCryptoError::UnknownKey {
                    member_id: target_member_id.to_string(),
                    key_id: kid.to_string(),
                });
            }
            vec![kid.to_string()]
        }
        None => target
            .public_keys
            .iter()
            .map(|k| k.key_id.clone())
            .collect(),
    };
    if keys_to_revoke.is_empty() {
        return Err(TeamCryptoError::UnknownKey {
            member_id: target_member_id.to_string(),
            key_id: "<none>".to_string(),
        });
    }

    let now = Timestamp::now().to_string();
    let clean_reason = if reason.trim().is_empty() {
        "revoked_by_admin".to_string()
    } else {
        reason.trim().chars().take(160).collect()
    };

    let mut next_body = trusted.current.body.clone();
    next_body.manifest_epoch = next_body.manifest_epoch.saturating_add(1);
    next_body.prev_manifest_hash = Some(trusted.current.canonical_hash());
    next_body.updated_at.clone_from(&now);
    next_body.encryption_key_epoch = next_body.encryption_key_epoch.saturating_add(1);

    if let Some(m) = next_body.find_member_mut(target_member_id) {
        m.public_keys
            .retain(|k| !keys_to_revoke.iter().any(|r| r == &k.key_id));
    }
    for kid in &keys_to_revoke {
        if !next_body.is_key_revoked(kid) {
            next_body.revoked_keys.push(RevokedKeyRecord {
                key_id: kid.clone(),
                member_id: target_member_id.to_string(),
                revoked_at: now.clone(),
                reason: clean_reason.clone(),
                revoked_by: signer_member_id.to_string(),
            });
        }
    }

    let new_enc_epoch = next_body.encryption_key_epoch;
    let signed = sign_manifest_body(store, next_body, signer_member_id, signer_key_id).await?;
    verify_manifest_transition(
        &signed,
        &trusted.vault_id,
        Some(&trusted.current),
        trusted.pinned_root_owner_pubkey_b64.as_deref(),
    )?;

    Ok(KeyRevocationOutcome {
        revoked_key_ids: keys_to_revoke,
        updated_manifest: signed,
        new_encryption_key_epoch: new_enc_epoch,
    })
}

/// Wraps an encrypted team vault envelope in a canonical Ed25519 [`SignedTeamPushEnvelope`].
///
/// Enforces cryptographic role check BEFORE signing so a `Viewer` cannot even emit a signed push
/// through normal client code (and remote peers independently verify on pull!).
pub async fn sign_team_push_envelope(
    store: &dyn CredentialStore,
    trusted: &TrustedManifestState,
    author_member_id: &str,
    author_key_id: &str,
    parent_hash: String,
    encrypted_envelope: VaultEncryptedEnvelope,
) -> Result<SignedTeamPushEnvelope, TeamCryptoError> {
    let (member, _) = trusted
        .current
        .body
        .resolve_active_key(author_member_id, author_key_id)?;
    if !member.role.can_push() {
        return Err(TeamCryptoError::ViewerPushForbidden {
            member_id: member.member_id.clone(),
        });
    }

    let metadata = SignedTeamPushMetadata {
        vault_id: encrypted_envelope.vault_id.clone(),
        scope: encrypted_envelope.scope.clone(),
        revision: encrypted_envelope.revision,
        parent_hash,
        timestamp_utc: encrypted_envelope.updated_at.clone(),
        author_member_id: author_member_id.to_string(),
        author_key_id: author_key_id.to_string(),
        payload_sha256: canonical_encrypted_envelope_sha256(&encrypted_envelope),
    };
    let signing_bytes = metadata.canonical_signing_bytes();
    let signature_b64 = sign_bytes_with_keychain_key(
        store,
        &encrypted_envelope.vault_id,
        author_member_id,
        author_key_id,
        &signing_bytes,
    )
    .await?;

    Ok(SignedTeamPushEnvelope {
        format: SIGNED_TEAM_ENVELOPE_FORMAT.to_string(),
        version: SIGNED_TEAM_ENVELOPE_VERSION,
        metadata,
        signature_b64,
        encrypted_envelope,
        manifest: trusted.current.clone(),
        manifest_chain: trusted.chain.clone(),
    })
}

/// Cryptographically verifies a pulled [`SignedTeamPushEnvelope`] BEFORE decrypting or applying
/// any payload:
/// 1. Format/version & metadata-to-envelope binding (`vault_id`, `namespace`, `scope`, `revision`).
/// 2. `payload_sha256` digest matches the encrypted envelope (rejects tampered ciphertext/headers).
/// 3. Manifest chain signature & monotonic `manifest_epoch` (rejects forged or rolled-back manifests).
/// 4. Author exists in verified manifest, key is active and NOT revoked, and author's role permits
///    pushing (`Viewer` pushes are cryptographically rejected!).
/// 5. Ed25519 signature over canonical metadata verifies against the author's active public key.
pub fn verify_signed_team_push(
    signed: &SignedTeamPushEnvelope,
    expected_vault_id: &str,
    expected_namespace: &str,
    expected_scope: &str,
    trusted_manifest: Option<&SignedMemberManifest>,
    pinned_root_owner_pubkey_b64: Option<&str>,
    acknowledged_encryption_key_epoch: u64,
) -> Result<VerifiedTeamPush, TeamCryptoError> {
    if signed.format != SIGNED_TEAM_ENVELOPE_FORMAT
        || signed.version != SIGNED_TEAM_ENVELOPE_VERSION
    {
        return Err(TeamCryptoError::UnsupportedFormat(format!(
            "{} v{}",
            signed.format, signed.version
        )));
    }
    if signed.metadata.vault_id != expected_vault_id
        || signed.encrypted_envelope.vault_id != expected_vault_id
    {
        return Err(TeamCryptoError::MetadataMismatch(format!(
            "vault_id mismatch (expected '{expected_vault_id}')"
        )));
    }
    if signed.encrypted_envelope.namespace != expected_namespace {
        return Err(TeamCryptoError::MetadataMismatch(format!(
            "namespace mismatch (expected '{expected_namespace}')"
        )));
    }
    if signed.metadata.scope != expected_scope || signed.encrypted_envelope.scope != expected_scope
    {
        return Err(TeamCryptoError::MetadataMismatch(format!(
            "scope mismatch (expected '{expected_scope}')"
        )));
    }
    if signed.metadata.revision != signed.encrypted_envelope.revision {
        return Err(TeamCryptoError::MetadataMismatch(
            "metadata revision does not match encrypted envelope revision".to_string(),
        ));
    }

    // 1. Verify payload SHA-256 digest binding.
    let actual_payload_sha256 = canonical_encrypted_envelope_sha256(&signed.encrypted_envelope);
    if actual_payload_sha256 != signed.metadata.payload_sha256 {
        return Err(TeamCryptoError::PayloadHashMismatch);
    }

    // 2. Verify signed member manifest chain & anti-rollback monotonic epoch.
    verify_manifest_chain(
        &signed.manifest_chain,
        &signed.manifest,
        expected_vault_id,
        trusted_manifest,
        pinned_root_owner_pubkey_b64,
    )?;

    // 3. Verify author membership, active non-revoked key, and cryptographic push permission.
    let (author, author_pubkey) = signed.manifest.body.resolve_active_key(
        &signed.metadata.author_member_id,
        &signed.metadata.author_key_id,
    )?;
    if !author.role.can_push() {
        return Err(TeamCryptoError::ViewerPushForbidden {
            member_id: author.member_id.clone(),
        });
    }

    // 4. Verify Ed25519 signature over canonical metadata bytes.
    verify_ed25519_signature(
        &author_pubkey,
        &signed.metadata.canonical_signing_bytes(),
        &signed.signature_b64,
        &format!(
            "team push rev {} by '{}' ({})",
            signed.metadata.revision, author.member_id, signed.metadata.author_key_id
        ),
    )?;

    let enc_epoch = signed.manifest.body.encryption_key_epoch;
    let rotation_recommended = enc_epoch > acknowledged_encryption_key_epoch;

    Ok(VerifiedTeamPush {
        author_member_id: author.member_id.clone(),
        author_display_name: author.display_name.clone(),
        author_role: author.role,
        author_key_id: signed.metadata.author_key_id.clone(),
        verified_manifest: signed.manifest.clone(),
        manifest_epoch: signed.manifest.body.manifest_epoch,
        encryption_key_epoch: enc_epoch,
        encryption_key_rotation_recommended: rotation_recommended,
    })
}

#[inline]
pub(crate) fn push_len_prefixed(buf: &mut Vec<u8>, bytes: &[u8]) {
    buf.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
    buf.extend_from_slice(bytes);
}

#[inline]
pub(crate) fn push_opt_len_prefixed(buf: &mut Vec<u8>, opt: Option<&str>) {
    match opt {
        Some(val) => {
            buf.push(1);
            push_len_prefixed(buf, val.as_bytes());
        }
        None => buf.push(0),
    }
}

#[inline]
pub(crate) fn push_usize(buf: &mut Vec<u8>, n: usize) {
    buf.extend_from_slice(&u32::try_from(n).unwrap_or(u32::MAX).to_be_bytes());
}
