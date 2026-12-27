//! Multi-turn conversation store, per-session & per-workspace scoping, encrypted-at-rest
//! persistence (`ring` AES-256-GCM + HKDF-SHA256 + AAD), and async chat/context coordinator
//! operations for `pawsh.ai`.
//!
//! Security & durability invariants:
//! - Every user message and attached context chip is scrubbed through `pawsh_core::SecretRedactor`
//!   BEFORE sending over HTTP AND BEFORE being appended to conversation state or persisted to disk.
//! - Local persistence ALWAYS runs off the UI thread via `pawsh_core::fs::atomic_write_with_mode`
//!   with Unix `0o600` permissions.
//! - When `pawsh.cloud_sync`'s vault is active & unlocked (discovered cleanly through
//!   [`pawsh_plugin_api::LocalVaultKeyProvider`] in `ServiceRegistry` — zero crate coupling),
//!   persisted history is encrypted at rest with `ring` AES-256-GCM using a fresh 16-byte HKDF
//!   salt and fresh 96-bit random nonce per save, full header AAD binding, and `Zeroizing` key
//!   and plaintext buffers.
//! - Locked encrypted files or corrupt/tampered disk files NEVER fail silently and are NEVER
//!   silently overwritten with empty plaintext: errors surface explicitly in the UI.

use crate::config::AiConfig;
use crate::context_chips::{
    ContextSnapshot, GitStatusState, assemble_redacted_context, extract_error_lines_from_tail,
};
use crate::providers::{ChatRole, ProviderChatMessage};
use crate::service::{MultiTurnChatRequest, prepare_multi_turn_chat_payload};
use crate::state::AiUiState;
use crate::streaming::StreamUsage;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use pawsh_core::SessionId;
use pawsh_plugin_api::LocalVaultKeyProvider;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hkdf::{HKDF_SHA256, KeyType, Salt as HkdfSalt};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;
use zeroize::Zeroizing;

/// Relative subpath inside `<config_root>` where AI chat history is persisted.
pub const CHAT_HISTORY_RELATIVE_PATH: &str = "ai/chat_history.json";
/// Domain-separation label passed to [`LocalVaultKeyProvider::derive_local_key`].
pub const CHAT_VAULT_KEY_DOMAIN: &str = "pawsh.ai.chat.v1";

const CHAT_PLAIN_FORMAT: &str = "pawsh-ai-chat-plain";
const CHAT_ENCRYPTED_FORMAT: &str = "pawsh-ai-chat-encrypted";
const CHAT_FILE_VERSION: u32 = 1;
const CHAT_CIPHER_AES_256_GCM: &str = "aes-256-gcm";
const CHAT_KDF_CLOUD_SYNC_VAULT: &str = "cloud-sync-vault-v1";
const HKDF_INFO_CHAT_DEK: &[u8] = b"pawsh.ai.chat.aead.dek.v1";

/// Maximum file size accepted when loading persisted chat history (8 MiB).
pub const MAX_CHAT_HISTORY_FILE_BYTES: usize = 8 * 1024 * 1024;
/// Maximum stored conversations retained across scopes.
pub const MAX_STORED_CONVERSATIONS: usize = 96;
/// Maximum messages retained per conversation.
pub const MAX_MESSAGES_PER_CONVERSATION: usize = 200;
/// Maximum length of a user-assigned conversation title.
pub const MAX_CONVERSATION_TITLE_CHARS: usize = 80;
/// Special reasoning toggle ID for the currently streaming assistant bubble.
pub const STREAMING_REASONING_ID: &str = "__streaming__";

/// UI scope selector separating session-bound chats from workspace-shared chats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatScopeKind {
    Session,
    #[default]
    Workspace,
}

/// Persistent scope binding of a [`ChatConversation`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatScope {
    Session { session_id: SessionId },
    Workspace,
}

impl ChatScope {
    #[inline]
    pub const fn kind(self) -> ChatScopeKind {
        match self {
            Self::Session { .. } => ChatScopeKind::Session,
            Self::Workspace => ChatScopeKind::Workspace,
        }
    }
}

/// Single persisted turn inside a multi-turn [`ChatConversation`].
///
/// All user text and attached context strings are P1.5-redacted BEFORE entering this struct.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatTurn {
    pub id: String,
    pub role: ChatRole,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attached_context: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attached_chips: Vec<String>,
    #[serde(default)]
    pub stopped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<StreamUsage>,
    pub created_at_ms: i64,
}

impl ChatTurn {
    pub fn user(
        redacted_content: String,
        redacted_context: Option<String>,
        attached_chips: Vec<String>,
    ) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            role: ChatRole::User,
            content: redacted_content,
            reasoning: None,
            attached_context: redacted_context,
            attached_chips,
            stopped: false,
            usage: None,
            created_at_ms: now_unix_ms(),
        }
    }

    pub fn assistant(
        content: String,
        reasoning: Option<String>,
        stopped: bool,
        usage: Option<StreamUsage>,
    ) -> Self {
        let reasoning = reasoning.filter(|r| !r.trim().is_empty());
        Self {
            id: Uuid::new_v4().to_string(),
            role: ChatRole::Assistant,
            content,
            reasoning,
            attached_context: None,
            attached_chips: Vec::new(),
            stopped,
            usage,
            created_at_ms: now_unix_ms(),
        }
    }

    /// Formats this turn into the exact content sent back to the AI provider on follow-up turns.
    pub fn provider_content(&self) -> String {
        match (self.role, self.attached_context.as_deref()) {
            (ChatRole::User, Some(ctx)) if !ctx.trim().is_empty() => {
                format!("{ctx}\n\nUser Question:\n{}", self.content)
            }
            _ => self.content.clone(),
        }
    }
}

/// Multi-turn conversation bound either to a single terminal session or to the workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatConversation {
    pub id: String,
    pub title: String,
    pub scope: ChatScope,
    #[serde(default)]
    pub messages: Vec<ChatTurn>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

impl ChatConversation {
    pub fn new(title: impl Into<String>, scope: ChatScope) -> Self {
        let now = now_unix_ms();
        Self {
            id: Uuid::new_v4().to_string(),
            title: sanitize_conversation_title(&title.into()),
            scope,
            messages: Vec::new(),
            created_at_ms: now,
            updated_at_ms: now,
        }
    }

    /// Returns prior messages formatted for multi-turn provider requests.
    pub fn to_provider_history(&self) -> Vec<ProviderChatMessage> {
        self.messages
            .iter()
            .filter(|m| !m.content.trim().is_empty())
            .map(|m| ProviderChatMessage {
                role: m.role,
                content: m.provider_content(),
            })
            .collect()
    }

    pub fn push_turn(&mut self, turn: ChatTurn) {
        let is_first_user = self.messages.is_empty()
            && turn.role == ChatRole::User
            && !turn.content.trim().is_empty();
        if is_first_user && is_default_conversation_title(&self.title) {
            self.title = derive_title_from_prompt(&turn.content);
        }
        self.updated_at_ms = turn.created_at_ms;
        self.messages.push(turn);
        if self.messages.len() > MAX_MESSAGES_PER_CONVERSATION {
            let excess = self.messages.len() - MAX_MESSAGES_PER_CONVERSATION;
            self.messages.drain(..excess);
        }
    }
}

/// Active local storage encryption mode displayed in the Chat UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChatStorageMode {
    #[default]
    Plaintext,
    VaultEncrypted,
    VaultLocked,
}

/// Explicit persistence/decryption errors surfaced in the Chat UI (never swallowed!).
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ChatPersistenceError {
    #[error("chat history is encrypted with Cloud Sync Vault; unlock vault to decrypt")]
    VaultLocked,
    #[error("failed to decrypt chat history (wrong vault key or tampered file): {0}")]
    DecryptFailed(String),
    #[error("corrupt or unsupported chat history file: {0}")]
    CorruptFile(String),
    #[error("chat history I/O error: {0}")]
    Io(String),
}

/// Cached vault-derived master key bound to a specific Cloud Sync unlock epoch and KDF salt.
///
/// Automatically zeroized on drop and invalidated immediately on vault lock/unlock or plugin disable.
pub struct CachedChatVaultKey {
    pub epoch: u64,
    pub kdf_salt: [u8; 16],
    pub master_key: Zeroizing<[u8; 32]>,
}

/// In-memory store managing per-session and per-workspace chat conversations and UI CRUD state.
#[derive(Clone, Debug, Default)]
pub struct ChatStore {
    pub active_scope: ChatScopeKind,
    pub conversations: Vec<ChatConversation>,
    pub active_workspace_id: Option<String>,
    pub active_session_ids: HashMap<SessionId, String>,
    pub expanded_reasoning_ids: HashSet<String>,
    pub renaming_conversation_id: Option<String>,
    pub pending_delete_id: Option<String>,
    pub storage_mode: ChatStorageMode,
    pub persistence_error: Option<ChatPersistenceError>,
    /// Prevents overwriting a locked or corrupt disk file with an empty in-memory store.
    pub persistence_blocked: bool,
    pub loaded_from_disk: bool,
    pub last_vault_epoch: Option<u64>,
    pub streaming_conversation_id: Option<String>,
    pub streaming_dispatched: Option<(crate::config::AiProviderKind, String)>,
}

impl ChatStore {
    /// Resolves the concrete [`ChatScope`] for `active_scope` given the current terminal session.
    pub fn resolved_scope(&self, active_session: Option<SessionId>) -> ChatScope {
        match (self.active_scope, active_session) {
            (ChatScopeKind::Session, Some(sid)) => ChatScope::Session { session_id: sid },
            _ => ChatScope::Workspace,
        }
    }

    /// Lists all conversations belonging to `scope`, newest-updated first.
    pub fn conversations_in_scope(&self, scope: ChatScope) -> Vec<&ChatConversation> {
        let mut list: Vec<&ChatConversation> = self
            .conversations
            .iter()
            .filter(|c| c.scope == scope)
            .collect();
        list.sort_by_key(|a| std::cmp::Reverse(a.updated_at_ms));
        list
    }

    /// Returns the currently selected conversation ID for `scope`, if one exists.
    pub fn active_id_for_scope(&self, scope: ChatScope) -> Option<&str> {
        let candidate = match scope {
            ChatScope::Workspace => self.active_workspace_id.as_deref(),
            ChatScope::Session { session_id } => {
                self.active_session_ids.get(&session_id).map(String::as_str)
            }
        };
        if let Some(id) = candidate
            && self
                .conversations
                .iter()
                .any(|c| c.id == id && c.scope == scope)
        {
            return Some(id);
        }
        self.conversations_in_scope(scope)
            .first()
            .map(|c| c.id.as_str())
    }

    pub fn active_conversation(
        &self,
        active_session: Option<SessionId>,
    ) -> Option<&ChatConversation> {
        let scope = self.resolved_scope(active_session);
        let id = self.active_id_for_scope(scope)?;
        self.conversations.iter().find(|c| c.id == id)
    }

    pub fn conversation_by_id(&self, id: &str) -> Option<&ChatConversation> {
        self.conversations.iter().find(|c| c.id == id)
    }

    pub fn conversation_by_id_mut(&mut self, id: &str) -> Option<&mut ChatConversation> {
        self.conversations.iter_mut().find(|c| c.id == id)
    }

    pub fn set_active_id(&mut self, scope: ChatScope, id: String) {
        match scope {
            ChatScope::Workspace => self.active_workspace_id = Some(id),
            ChatScope::Session { session_id } => {
                self.active_session_ids.insert(session_id, id);
            }
        }
    }

    /// Creates a new conversation in `scope`, selects it, and returns its ID.
    pub fn create_conversation(&mut self, scope: ChatScope, default_title: &str) -> String {
        let conv = ChatConversation::new(default_title, scope);
        let id = conv.id.clone();
        self.conversations.push(conv);
        self.trim_excess_conversations();
        self.set_active_id(scope, id.clone());
        self.renaming_conversation_id = None;
        self.pending_delete_id = None;
        id
    }

    /// Returns the active conversation ID for `scope`, lazily creating one when none exists.
    pub fn ensure_active_conversation(&mut self, scope: ChatScope, default_title: &str) -> String {
        if let Some(existing) = self.active_id_for_scope(scope).map(ToString::to_string) {
            self.set_active_id(scope, existing.clone());
            return existing;
        }
        self.create_conversation(scope, default_title)
    }

    pub fn select_conversation(&mut self, id: &str) -> bool {
        let Some(scope) = self
            .conversations
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.scope)
        else {
            return false;
        };
        self.active_scope = scope.kind();
        self.set_active_id(scope, id.to_string());
        self.renaming_conversation_id = None;
        self.pending_delete_id = None;
        true
    }

    pub fn rename_conversation(&mut self, id: &str, new_title: &str) -> Result<(), &'static str> {
        let cleaned = sanitize_conversation_title(new_title);
        if cleaned.is_empty() {
            return Err("empty title");
        }
        let Some(conv) = self.conversations.iter_mut().find(|c| c.id == id) else {
            return Err("conversation not found");
        };
        conv.title = cleaned;
        conv.updated_at_ms = now_unix_ms();
        self.renaming_conversation_id = None;
        Ok(())
    }

    pub fn delete_conversation(&mut self, id: &str) -> Option<ChatConversation> {
        let idx = self.conversations.iter().position(|c| c.id == id)?;
        let removed = self.conversations.remove(idx);
        if self.active_workspace_id.as_deref() == Some(id) {
            self.active_workspace_id = self
                .conversations_in_scope(ChatScope::Workspace)
                .first()
                .map(|c| c.id.clone());
        }
        if let ChatScope::Session { session_id } = removed.scope
            && self.active_session_ids.get(&session_id).map(String::as_str) == Some(id)
        {
            if let Some(next_id) = self
                .conversations_in_scope(removed.scope)
                .first()
                .map(|c| c.id.clone())
            {
                self.active_session_ids.insert(session_id, next_id);
            } else {
                self.active_session_ids.remove(&session_id);
            }
        }
        if self.renaming_conversation_id.as_deref() == Some(id) {
            self.renaming_conversation_id = None;
        }
        if self.pending_delete_id.as_deref() == Some(id) {
            self.pending_delete_id = None;
        }
        Some(removed)
    }

    /// Removes transient session pointer on `SessionClosed` without wiping workspace chats.
    pub fn forget_closed_session(&mut self, session_id: SessionId) {
        self.active_session_ids.remove(&session_id);
    }

    pub fn toggle_reasoning_expanded(&mut self, message_id: &str) -> bool {
        if self.expanded_reasoning_ids.contains(message_id) {
            self.expanded_reasoning_ids.remove(message_id);
            false
        } else {
            self.expanded_reasoning_ids.insert(message_id.to_string());
            true
        }
    }

    #[inline]
    pub fn is_reasoning_expanded(&self, message_id: &str) -> bool {
        self.expanded_reasoning_ids.contains(message_id)
    }

    /// Merges conversations loaded from disk into in-memory state without clobbering any
    /// conversations created or updated in memory while the async disk load was in flight.
    pub fn merge_loaded_conversations(&mut self, loaded: Vec<ChatConversation>) {
        for conv in loaded {
            if let Some(existing) = self.conversations.iter_mut().find(|c| c.id == conv.id) {
                if conv.updated_at_ms > existing.updated_at_ms
                    || (conv.updated_at_ms == existing.updated_at_ms
                        && conv.messages.len() > existing.messages.len())
                {
                    *existing = conv;
                }
            } else {
                self.conversations.push(conv);
            }
        }
        self.trim_excess_conversations();
    }

    fn trim_excess_conversations(&mut self) {
        if self.conversations.len() <= MAX_STORED_CONVERSATIONS {
            return;
        }
        self.conversations
            .sort_by_key(|a| std::cmp::Reverse(a.updated_at_ms));
        self.conversations.truncate(MAX_STORED_CONVERSATIONS);
    }
}

/// Resolves the canonical local chat history path under `config_root`.
pub fn chat_history_path(config_root: &Path) -> PathBuf {
    config_root.join(CHAT_HISTORY_RELATIVE_PATH)
}

#[derive(Serialize, Deserialize)]
struct ChatHistoryPlainFile {
    format: String,
    version: u32,
    conversations: Vec<ChatConversation>,
}

#[derive(Serialize, Deserialize)]
struct ChatHistoryEncryptedFile {
    format: String,
    version: u32,
    cipher: String,
    kdf: String,
    kdf_salt_b64: String,
    wrap_salt_b64: String,
    nonce_b64: String,
    ciphertext_b64: String,
}

impl ChatHistoryEncryptedFile {
    fn canonical_aad(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(256);
        push_len_prefixed(&mut out, self.format.as_bytes());
        out.extend_from_slice(&self.version.to_be_bytes());
        push_len_prefixed(&mut out, self.cipher.as_bytes());
        push_len_prefixed(&mut out, self.kdf.as_bytes());
        push_len_prefixed(&mut out, self.kdf_salt_b64.as_bytes());
        push_len_prefixed(&mut out, self.wrap_salt_b64.as_bytes());
        push_len_prefixed(&mut out, self.nonce_b64.as_bytes());
        out
    }
}

#[inline]
fn push_len_prefixed(buf: &mut Vec<u8>, bytes: &[u8]) {
    let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(bytes);
}

struct Aes256KeyType;

impl KeyType for Aes256KeyType {
    fn len(&self) -> usize {
        32
    }
}

fn random_bytes<const N: usize>() -> Result<[u8; N], ChatPersistenceError> {
    let rng = SystemRandom::new();
    let mut out = [0u8; N];
    rng.fill(&mut out)
        .map_err(|_| ChatPersistenceError::Io("CSPRNG failure".to_string()))?;
    Ok(out)
}

fn derive_per_save_dek(
    master_key: &[u8; 32],
    wrap_salt: &[u8; 16],
) -> Result<Zeroizing<[u8; 32]>, ChatPersistenceError> {
    let salt = HkdfSalt::new(HKDF_SHA256, wrap_salt);
    let prk = salt.extract(master_key);
    let info = [HKDF_INFO_CHAT_DEK];
    let okm = prk
        .expand(&info, Aes256KeyType)
        .map_err(|_| ChatPersistenceError::DecryptFailed("HKDF expand failed".to_string()))?;
    let mut dek = Zeroizing::new([0u8; 32]);
    okm.fill(dek.as_mut())
        .map_err(|_| ChatPersistenceError::DecryptFailed("HKDF fill failed".to_string()))?;
    Ok(dek)
}

fn resolve_master_key(
    vault: &dyn LocalVaultKeyProvider,
    kdf_salt: [u8; 16],
    cache: &mut Option<CachedChatVaultKey>,
) -> Result<Zeroizing<[u8; 32]>, ChatPersistenceError> {
    if !vault.is_vault_unlocked() {
        *cache = None;
        return Err(ChatPersistenceError::VaultLocked);
    }
    let epoch = vault.vault_unlock_epoch();
    if let Some(entry) = cache.as_ref()
        && entry.epoch == epoch
        && entry.kdf_salt == kdf_salt
    {
        return Ok(entry.master_key.clone());
    }
    let derived = vault
        .derive_local_key(CHAT_VAULT_KEY_DOMAIN, &kdf_salt)
        .ok_or(ChatPersistenceError::VaultLocked)?;
    *cache = Some(CachedChatVaultKey {
        epoch,
        kdf_salt,
        master_key: derived.clone(),
    });
    Ok(derived)
}

/// Outcome returned by [`load_chat_history_file`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedChatHistory {
    pub conversations: Vec<ChatConversation>,
    pub storage_mode: ChatStorageMode,
}

/// Serializes and atomically persists `conversations` to `path` (`0o600` on Unix).
///
/// When `vault` is present and unlocked, encrypts the serialized JSON payload with `ring`
/// AES-256-GCM + HKDF-SHA256 + canonical AAD binding, zeroizing all plaintext and key buffers.
pub fn save_chat_history_file(
    path: &Path,
    conversations: &[ChatConversation],
    vault: Option<&dyn LocalVaultKeyProvider>,
    cache: &mut Option<CachedChatVaultKey>,
) -> Result<ChatStorageMode, ChatPersistenceError> {
    let plain_wrapper = ChatHistoryPlainFile {
        format: CHAT_PLAIN_FORMAT.to_string(),
        version: CHAT_FILE_VERSION,
        conversations: conversations.to_vec(),
    };
    let plaintext = Zeroizing::new(
        serde_json::to_vec(&plain_wrapper)
            .map_err(|e| ChatPersistenceError::Io(format!("serialize chat history: {e}")))?,
    );

    if let Some(vault_provider) = vault
        && vault_provider.is_vault_unlocked()
    {
        let epoch = vault_provider.vault_unlock_epoch();
        let kdf_salt = match cache.as_ref() {
            Some(c) if c.epoch == epoch => c.kdf_salt,
            _ => random_bytes::<16>()?,
        };
        let master_key = resolve_master_key(vault_provider, kdf_salt, cache)?;
        let wrap_salt = random_bytes::<16>()?;
        let nonce_bytes = random_bytes::<12>()?;
        let dek = derive_per_save_dek(&master_key, &wrap_salt)?;

        let mut env = ChatHistoryEncryptedFile {
            format: CHAT_ENCRYPTED_FORMAT.to_string(),
            version: CHAT_FILE_VERSION,
            cipher: CHAT_CIPHER_AES_256_GCM.to_string(),
            kdf: CHAT_KDF_CLOUD_SYNC_VAULT.to_string(),
            kdf_salt_b64: BASE64.encode(kdf_salt),
            wrap_salt_b64: BASE64.encode(wrap_salt),
            nonce_b64: BASE64.encode(nonce_bytes),
            ciphertext_b64: String::new(),
        };
        let aad = env.canonical_aad();

        let unbound = UnboundKey::new(&AES_256_GCM, dek.as_ref()).map_err(|_| {
            ChatPersistenceError::Io("failed to initialize AES-256-GCM key".to_string())
        })?;
        let key = LessSafeKey::new(unbound);
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);
        let mut in_out = Zeroizing::new(plaintext.to_vec());
        key.seal_in_place_append_tag(nonce, Aad::from(aad.as_slice()), &mut *in_out)
            .map_err(|_| ChatPersistenceError::Io("AES-256-GCM encryption failed".to_string()))?;
        env.ciphertext_b64 = BASE64.encode(in_out.as_slice());

        let out_bytes = serde_json::to_vec_pretty(&env)
            .map_err(|e| ChatPersistenceError::Io(format!("encode encrypted envelope: {e}")))?;
        pawsh_core::fs::atomic_write_with_mode(path, &out_bytes, Some(0o600))
            .map_err(|e| ChatPersistenceError::Io(e.to_string()))?;
        return Ok(ChatStorageMode::VaultEncrypted);
    }

    *cache = None;
    // Refuse to silently downgrade an existing vault-encrypted chat file to plaintext if the
    // Cloud Sync vault was locked after loading.
    if let Ok(existing) = std::fs::read(path)
        && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&existing)
        && val.get("format").and_then(serde_json::Value::as_str) == Some(CHAT_ENCRYPTED_FORMAT)
    {
        return Err(ChatPersistenceError::VaultLocked);
    }
    let out_bytes = serde_json::to_vec_pretty(&plain_wrapper)
        .map_err(|e| ChatPersistenceError::Io(format!("encode chat history: {e}")))?;
    pawsh_core::fs::atomic_write_with_mode(path, &out_bytes, Some(0o600))
        .map_err(|e| ChatPersistenceError::Io(e.to_string()))?;
    Ok(ChatStorageMode::Plaintext)
}

/// Loads persisted chat history from `path`, decrypting transparently when encrypted and the
/// Cloud Sync vault is unlocked, and surfacing explicit errors on lock/tamper/corruption.
pub fn load_chat_history_file(
    path: &Path,
    vault: Option<&dyn LocalVaultKeyProvider>,
    cache: &mut Option<CachedChatVaultKey>,
) -> Result<LoadedChatHistory, ChatPersistenceError> {
    let raw = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let mode = if vault.is_some_and(LocalVaultKeyProvider::is_vault_unlocked) {
                ChatStorageMode::VaultEncrypted
            } else {
                ChatStorageMode::Plaintext
            };
            return Ok(LoadedChatHistory {
                conversations: Vec::new(),
                storage_mode: mode,
            });
        }
        Err(err) => return Err(ChatPersistenceError::Io(err.to_string())),
    };

    if raw.len() > MAX_CHAT_HISTORY_FILE_BYTES {
        return Err(ChatPersistenceError::CorruptFile(format!(
            "file exceeds {MAX_CHAT_HISTORY_FILE_BYTES} byte limit"
        )));
    }

    let header: serde_json::Value = serde_json::from_slice(&raw)
        .map_err(|e| ChatPersistenceError::CorruptFile(format!("invalid JSON: {e}")))?;
    let format = header
        .get("format")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| {
            ChatPersistenceError::CorruptFile("missing 'format' header field".to_string())
        })?;

    match format {
        CHAT_PLAIN_FORMAT => {
            let parsed: ChatHistoryPlainFile = serde_json::from_slice(&raw)
                .map_err(|e| ChatPersistenceError::CorruptFile(format!("invalid schema: {e}")))?;
            if parsed.version != CHAT_FILE_VERSION {
                return Err(ChatPersistenceError::CorruptFile(format!(
                    "unsupported chat history version {}",
                    parsed.version
                )));
            }
            let mode = if vault.is_some_and(LocalVaultKeyProvider::is_vault_unlocked) {
                ChatStorageMode::VaultEncrypted
            } else {
                ChatStorageMode::Plaintext
            };
            Ok(LoadedChatHistory {
                conversations: parsed.conversations,
                storage_mode: mode,
            })
        }
        CHAT_ENCRYPTED_FORMAT => {
            let env: ChatHistoryEncryptedFile = serde_json::from_slice(&raw).map_err(|e| {
                ChatPersistenceError::CorruptFile(format!("invalid encrypted envelope: {e}"))
            })?;
            if env.version != CHAT_FILE_VERSION {
                return Err(ChatPersistenceError::CorruptFile(format!(
                    "unsupported encrypted envelope version {}",
                    env.version
                )));
            }
            if env.cipher != CHAT_CIPHER_AES_256_GCM {
                return Err(ChatPersistenceError::CorruptFile(format!(
                    "unsupported cipher '{}'",
                    env.cipher
                )));
            }
            if env.kdf != CHAT_KDF_CLOUD_SYNC_VAULT {
                return Err(ChatPersistenceError::CorruptFile(format!(
                    "unsupported KDF '{}'",
                    env.kdf
                )));
            }
            let Some(vault_provider) = vault else {
                return Err(ChatPersistenceError::VaultLocked);
            };
            if !vault_provider.is_vault_unlocked() {
                *cache = None;
                return Err(ChatPersistenceError::VaultLocked);
            }

            let kdf_salt = decode_fixed::<16>(&env.kdf_salt_b64, "kdf_salt_b64")?;
            let wrap_salt = decode_fixed::<16>(&env.wrap_salt_b64, "wrap_salt_b64")?;
            let nonce_bytes = decode_fixed::<12>(&env.nonce_b64, "nonce_b64")?;
            let mut ciphertext =
                Zeroizing::new(BASE64.decode(env.ciphertext_b64.as_bytes()).map_err(|_| {
                    ChatPersistenceError::CorruptFile("invalid base64 ciphertext".to_string())
                })?);

            let master_key = resolve_master_key(vault_provider, kdf_salt, cache)?;
            let dek = derive_per_save_dek(&master_key, &wrap_salt)?;
            let aad = env.canonical_aad();

            let unbound = UnboundKey::new(&AES_256_GCM, dek.as_ref()).map_err(|_| {
                ChatPersistenceError::DecryptFailed("failed to initialize AEAD key".to_string())
            })?;
            let key = LessSafeKey::new(unbound);
            let nonce = Nonce::assume_unique_for_key(nonce_bytes);
            let plaintext = key
                .open_in_place(nonce, Aad::from(aad.as_slice()), &mut ciphertext)
                .map_err(|_| {
                    ChatPersistenceError::DecryptFailed(
                        "AEAD authentication failed (wrong vault passphrase or tampered file)"
                            .to_string(),
                    )
                })?;

            let parsed: ChatHistoryPlainFile = serde_json::from_slice(plaintext).map_err(|e| {
                ChatPersistenceError::CorruptFile(format!(
                    "decrypted chat payload JSON invalid: {e}"
                ))
            })?;
            if parsed.version != CHAT_FILE_VERSION {
                return Err(ChatPersistenceError::CorruptFile(format!(
                    "unsupported inner chat history version {}",
                    parsed.version
                )));
            }
            Ok(LoadedChatHistory {
                conversations: parsed.conversations,
                storage_mode: ChatStorageMode::VaultEncrypted,
            })
        }
        other => Err(ChatPersistenceError::CorruptFile(format!(
            "unknown format '{other}'"
        ))),
    }
}

fn decode_fixed<const N: usize>(
    b64: &str,
    field: &'static str,
) -> Result<[u8; N], ChatPersistenceError> {
    let raw = BASE64
        .decode(b64.as_bytes())
        .map_err(|_| ChatPersistenceError::CorruptFile(format!("invalid base64 in {field}")))?;
    if raw.len() != N {
        return Err(ChatPersistenceError::CorruptFile(format!(
            "unexpected length in {field}: expected {N} bytes, got {}",
            raw.len()
        )));
    }
    let mut out = [0u8; N];
    out.copy_from_slice(&raw);
    Ok(out)
}

fn now_unix_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn sanitize_conversation_title(raw: &str) -> String {
    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .chars()
        .take(MAX_CONVERSATION_TITLE_CHARS)
        .collect()
}

fn is_default_conversation_title(title: &str) -> bool {
    let t = title.trim();
    t.is_empty() || t == "New Chat" || t == "新对话"
}

fn derive_title_from_prompt(prompt: &str) -> String {
    let first_line = prompt
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("Chat");
    let chars: Vec<char> = first_line.chars().collect();
    if chars.len() <= 36 {
        first_line.to_string()
    } else {
        let mut s: String = chars.into_iter().take(35).collect();
        s.push('…');
        s
    }
}

/// Builds a live [`ContextSnapshot`] from `ui` for chip rendering, preview, and outbound chat.
pub fn build_context_snapshot(ui: &AiUiState) -> ContextSnapshot {
    let sid = ui.active_context.session_id;
    let last_command_block = sid.and_then(|s| ui.last_command_blocks.get(&s).cloned());
    let recent_errors = sid
        .and_then(|s| ui.recent_failed_commands.get(&s))
        .map_or_default(|q| q.iter().cloned().collect::<Vec<_>>());
    let output_error_tail = sid.and_then(|s| {
        let tail = ui.recent_output_for(s);
        extract_error_lines_from_tail(&tail, 16)
    });
    let git_status = match (&ui.git_status, ui.active_context.cwd.as_deref()) {
        (GitStatusState::Ready(info), Some(cwd)) if info.cwd == cwd => ui.git_status.clone(),
        (GitStatusState::Loading { cwd: loading_cwd }, Some(cwd)) if loading_cwd == cwd => {
            ui.git_status.clone()
        }
        (GitStatusState::Unavailable { cwd: err_cwd, .. }, Some(cwd)) if err_cwd == cwd => {
            ui.git_status.clone()
        }
        _ => GitStatusState::Idle,
    };

    ContextSnapshot {
        selection: ui.active_selection.clone(),
        last_command_block,
        cwd: ui.active_context.cwd.clone(),
        git_status,
        recent_errors,
        output_error_tail,
        is_local_session: ui.active_context.is_local,
    }
}

/// Computes the live redacted outbound payload preview for `AiOverlayMode::Chat`.
pub fn preview_chat_outbound_payload(
    cfg: &AiConfig,
    ui: &AiUiState,
) -> Option<crate::service::RedactedAiPayload> {
    let draft = ui.inputs.chat_input.text().trim();
    let snapshot = build_context_snapshot(ui);
    let assembled = assemble_redacted_context(cfg, &ui.context_chips, &snapshot);
    if draft.is_empty() && assembled.is_empty() {
        return None;
    }

    let history = ui
        .chat
        .active_conversation(ui.active_context.session_id)
        .map_or_default(ChatConversation::to_provider_history);

    let effective_msg = if draft.is_empty() {
        " ".to_string()
    } else {
        draft.to_string()
    };
    let req = MultiTurnChatRequest {
        history,
        user_message: if effective_msg.trim().is_empty() {
            "(attach context preview)".to_string()
        } else {
            effective_msg
        },
        attached_context: (!assembled.combined_prompt.is_empty())
            .then_some(assembled.combined_prompt),
        shell: ui.active_context.shell.clone(),
        os: ui.active_context.os,
        cwd: ui.active_context.cwd.clone(),
        env_tier: ui.active_context.env_tier,
    };
    let mut prepared = prepare_multi_turn_chat_payload(cfg, &req).ok()?;
    // Include secrets already redacted inside context chips so the badge reflects true total.
    prepared.preview_payload.redacted_count = prepared
        .preview_payload
        .redacted_count
        .saturating_add(assembled.redacted_count);
    for (cat, cnt) in assembled.categories {
        *prepared.preview_payload.categories.entry(cat).or_insert(0) += cnt;
    }
    Some(prepared.preview_payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    struct MockVaultProvider {
        unlocked: AtomicBool,
        epoch: AtomicU64,
        secret: parking_lot::RwLock<Vec<u8>>,
    }

    impl MockVaultProvider {
        fn new(secret: &[u8], unlocked: bool) -> Self {
            Self {
                unlocked: AtomicBool::new(unlocked),
                epoch: AtomicU64::new(1),
                secret: parking_lot::RwLock::new(secret.to_vec()),
            }
        }

        fn set_unlocked(&self, val: bool) {
            self.unlocked.store(val, Ordering::Release);
            self.epoch.fetch_add(1, Ordering::AcqRel);
        }

        fn rotate_secret(&self, next: &[u8]) {
            *self.secret.write() = next.to_vec();
            self.epoch.fetch_add(1, Ordering::AcqRel);
        }
    }

    impl LocalVaultKeyProvider for MockVaultProvider {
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
            let hkdf_salt = HkdfSalt::new(HKDF_SHA256, salt);
            let prk = hkdf_salt.extract(&secret);
            let info = [domain.as_bytes()];
            let okm = prk.expand(&info, Aes256KeyType).ok()?;
            let mut key = Zeroizing::new([0u8; 32]);
            okm.fill(key.as_mut()).ok()?;
            Some(key)
        }
    }

    fn temp_chat_file(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "pawsh-ai-chat-test-{tag}-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir.join("chat_history.json")
    }

    #[test]
    fn conversation_crud_isolates_session_and_workspace_scopes() {
        let mut store = ChatStore::default();
        let s1 = SessionId::new();
        let s2 = SessionId::new();

        let ws_id = store.create_conversation(ChatScope::Workspace, "New Chat");
        let s1_id = store.create_conversation(ChatScope::Session { session_id: s1 }, "New Chat");
        let s2_id = store.create_conversation(ChatScope::Session { session_id: s2 }, "New Chat");

        assert_eq!(store.conversations_in_scope(ChatScope::Workspace).len(), 1);
        assert_eq!(
            store
                .conversations_in_scope(ChatScope::Session { session_id: s1 })
                .len(),
            1
        );
        assert_eq!(
            store
                .conversations_in_scope(ChatScope::Session { session_id: s2 })
                .len(),
            1
        );

        // Auto-title on first user message & rename CRUD
        store
            .conversation_by_id_mut(&ws_id)
            .expect("ws conv")
            .push_turn(ChatTurn::user(
                "How do I inspect listening TCP ports on macOS?".to_string(),
                None,
                Vec::new(),
            ));
        assert!(
            store
                .conversation_by_id(&ws_id)
                .expect("ws")
                .title
                .contains("How do I inspect")
        );

        assert!(store.rename_conversation(&ws_id, "   ").is_err());
        store
            .rename_conversation(&ws_id, "Port Diagnostics")
            .expect("rename");
        assert_eq!(
            store.conversation_by_id(&ws_id).expect("ws").title,
            "Port Diagnostics"
        );

        // Delete session 1 conversation leaves workspace and session 2 intact
        let deleted = store.delete_conversation(&s1_id).expect("delete s1");
        assert_eq!(deleted.id, s1_id);
        assert_eq!(
            store
                .conversations_in_scope(ChatScope::Session { session_id: s1 })
                .len(),
            0
        );
        assert_eq!(store.conversations_in_scope(ChatScope::Workspace).len(), 1);
        assert!(store.conversation_by_id(&s2_id).is_some());
    }

    #[test]
    fn atomic_plaintext_and_encrypted_vault_roundtrip_plus_tamper_and_locked_error_surfacing() {
        let path = temp_chat_file("vault-crypto");
        let mut conv = ChatConversation::new("Prod Triage", ChatScope::Workspace);
        conv.push_turn(ChatTurn::user(
            "Check nginx logs with [REDACTED]".to_string(),
            Some("[Attached Working Directory]\n/etc/nginx".to_string()),
            vec!["CWD".to_string()],
        ));
        conv.push_turn(ChatTurn::assistant(
            "Run `sudo nginx -t` to validate syntax.".to_string(),
            Some("Verified nginx config path".to_string()),
            false,
            None,
        ));
        let conversations = vec![conv];

        // 1. Plaintext atomic save & load when no vault is active.
        let mut cache = None;
        let mode = save_chat_history_file(&path, &conversations, None, &mut cache)
            .expect("save plaintext");
        assert_eq!(mode, ChatStorageMode::Plaintext);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perm = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(perm, 0o600, "chat history file must use 0o600 permissions");
        }
        let loaded_plain = load_chat_history_file(&path, None, &mut cache).expect("load plaintext");
        assert_eq!(loaded_plain.conversations, conversations);

        // 2. Encrypted at-rest round-trip when Cloud Sync vault is active & unlocked.
        let vault = MockVaultProvider::new(b"vault-master-passphrase-2026", true);
        let enc_mode = save_chat_history_file(&path, &conversations, Some(&vault), &mut cache)
            .expect("save encrypted");
        assert_eq!(enc_mode, ChatStorageMode::VaultEncrypted);

        // On-disk bytes MUST NOT contain plaintext message content!
        let on_disk = std::fs::read_to_string(&path).expect("read encrypted file");
        assert!(on_disk.contains(CHAT_ENCRYPTED_FORMAT));
        assert!(!on_disk.contains("Prod Triage"));
        assert!(!on_disk.contains("sudo nginx -t"));

        // Decrypting with unlocked vault succeeds (even after clearing cache).
        cache = None;
        let loaded_enc =
            load_chat_history_file(&path, Some(&vault), &mut cache).expect("decrypt encrypted");
        assert_eq!(loaded_enc.storage_mode, ChatStorageMode::VaultEncrypted);
        assert_eq!(loaded_enc.conversations, conversations);

        // 3. Locking vault surfaces explicit VaultLocked error AND refuses to overwrite encrypted
        //    file with plaintext!
        vault.set_unlocked(false);
        let locked_err = load_chat_history_file(&path, Some(&vault), &mut cache)
            .expect_err("locked vault must fail explicitly");
        assert_eq!(locked_err, ChatPersistenceError::VaultLocked);

        let downgrade_err = save_chat_history_file(&path, &[], Some(&vault), &mut cache)
            .expect_err("must refuse to downgrade encrypted file to plaintext while locked");
        assert_eq!(downgrade_err, ChatPersistenceError::VaultLocked);
        let still_encrypted = std::fs::read_to_string(&path).expect("still encrypted");
        assert!(still_encrypted.contains(CHAT_ENCRYPTED_FORMAT));

        // 4. Wrong passphrase / key surfaces DecryptFailed error explicitly!
        vault.set_unlocked(true);
        vault.rotate_secret(b"wrong-vault-passphrase");
        let wrong_key_err = load_chat_history_file(&path, Some(&vault), &mut cache)
            .expect_err("wrong key must fail authentication");
        assert!(matches!(
            wrong_key_err,
            ChatPersistenceError::DecryptFailed(_)
        ));

        // 5. Tampering with AAD header or ciphertext fails authentication explicitly!
        vault.rotate_secret(b"vault-master-passphrase-2026");
        let mut parsed_env: serde_json::Value =
            serde_json::from_str(&on_disk).expect("parse envelope");
        let orig_ct = parsed_env["ciphertext_b64"]
            .as_str()
            .expect("ct")
            .to_string();
        let mut ct_bytes = BASE64.decode(orig_ct.as_bytes()).expect("b64");
        ct_bytes[0] ^= 0xFF;
        parsed_env["ciphertext_b64"] = serde_json::Value::String(BASE64.encode(&ct_bytes));
        std::fs::write(&path, serde_json::to_vec(&parsed_env).expect("ser"))
            .expect("write tampered");
        let tamper_err = load_chat_history_file(&path, Some(&vault), &mut cache)
            .expect_err("tampered ciphertext must fail");
        assert!(matches!(tamper_err, ChatPersistenceError::DecryptFailed(_)));

        // 6. Corrupt JSON surfaces CorruptFile error explicitly!
        std::fs::write(&path, b"{not-valid-json").expect("write corrupt");
        let corrupt_err = load_chat_history_file(&path, Some(&vault), &mut cache)
            .expect_err("corrupt json must fail");
        assert!(matches!(corrupt_err, ChatPersistenceError::CorruptFile(_)));

        let _ = std::fs::remove_dir_all(path.parent().expect("parent"));
    }
}
