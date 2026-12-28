//! Opt-in compressed and optionally AEAD-encrypted per-pane scrollback persistence for
//! workspace restore (`workspace.persist_scrollback`, `workspace.scrollback_max_lines`,
//! `workspace.encrypt_scrollback`).
//!
//! # Security & Durability Invariants
//! - All file writes use [`pawsh_core::fs::atomic_write_with_mode`] with `0o600` private permissions
//!   set on the temporary file prior to writing (zero TOCTOU window) inside a `0o700` directory on
//!   Unix, and run strictly off the UI thread.
//! - Payloads are compressed with pure-Rust `flate2` gzip and strictly bounded on both write
//!   (`MAX_SCROLLBACK_RAW_BYTES`) and decompression (`MAX_SCROLLBACK_RAW_BYTES`, anti-zip-bomb).
//! - When `encrypt_scrollback` is enabled, payloads are encrypted with `ring::aead::AES_256_GCM`,
//!   fresh 96-bit random nonces, and envelope+pane-key AAD (detecting ciphertext, nonce, header,
//!   and cross-pane swap tampering).
//! - The 256-bit encryption key lives ONLY in the OS keychain (Apple Keychain / Windows Credential
//!   Manager / Linux Secret Service) — NEVER in `config.toml`, `workspace.json`, or logs — and
//!   all key material and decrypted plaintext buffers are wrapped in `zeroize::Zeroizing`.

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use parking_lot::Mutex;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::rand::{SecureRandom as _, SystemRandom};
use std::collections::HashSet;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use thiserror::Error;
use zeroize::Zeroizing;

/// Subdirectory inside `<config_root>` storing per-pane compressed scrollback blobs.
pub const SCROLLBACK_DIR_NAME: &str = "scrollback";

/// File header magic (`"PWSB"` = Pawsh Scrollback).
const MAGIC: &[u8; 4] = b"PWSB";
/// Envelope format version.
const FORMAT_VERSION: u8 = 1;
/// Header flag: gzip-compressed plaintext.
const FLAG_PLAIN: u8 = 0x00;
/// Header flag: gzip-compressed + AES-256-GCM encrypted.
const FLAG_ENCRYPTED: u8 = 0x01;
/// Fixed header length in bytes (`magic[4] + version[1] + flags[1] + reserved[2]`).
const HEADER_LEN: usize = 8;
/// AES-256-GCM nonce length in bytes.
const NONCE_LEN: usize = 12;
/// Hard per-pane uncompressed ANSI byte cap (`8 MiB`).
pub const MAX_SCROLLBACK_RAW_BYTES: usize = 8 * 1024 * 1024;
/// Hard per-pane on-disk file size cap (`12 MiB`).
const MAX_SCROLLBACK_FILE_BYTES: usize = 12 * 1024 * 1024;

/// Typed errors surfaced explicitly when scrollback persistence, OS keychain access, or
/// decryption fails (never swallowed silently).
#[derive(Debug, Error)]
pub enum ScrollbackPersistenceError {
    #[error("OS keychain unavailable for scrollback encryption: {0}")]
    KeychainUnavailable(String),
    #[error("OS keychain operation failed: {0}")]
    Keychain(String),
    #[error("scrollback encryption key missing from OS keychain")]
    MissingKey,
    #[error("failed to encrypt scrollback payload")]
    EncryptionFailed,
    #[error("failed to decrypt scrollback payload (corrupt, tampered, or wrong key)")]
    DecryptionFailed,
    #[error("invalid scrollback archive format: {0}")]
    InvalidFormat(&'static str),
    #[error("scrollback payload exceeds safety size limit")]
    SizeLimitExceeded,
    #[error("scrollback I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Abstract OS keychain store for the 256-bit scrollback AEAD master key.
pub trait ScrollbackKeyStore: Send + Sync {
    /// Retrieves the stored 32-byte key from the OS keychain, or `Ok(None)` if not yet created.
    fn get_key(&self) -> Result<Option<Zeroizing<[u8; 32]>>, ScrollbackPersistenceError>;

    /// Persists the 32-byte key into the OS keychain.
    fn store_key(&self, key: &[u8; 32]) -> Result<(), ScrollbackPersistenceError>;

    /// Deletes the stored key from the OS keychain, if present.
    fn delete_key(&self) -> Result<(), ScrollbackPersistenceError>;

    /// Loads an existing key from the OS keychain, or generates and stores a new random 256-bit key.
    fn get_or_create_key(&self) -> Result<Zeroizing<[u8; 32]>, ScrollbackPersistenceError> {
        if let Some(existing) = self.get_key()? {
            return Ok(existing);
        }
        let rng = SystemRandom::new();
        let mut raw = Zeroizing::new([0u8; 32]);
        rng.fill(raw.as_mut())
            .map_err(|_| ScrollbackPersistenceError::EncryptionFailed)?;
        self.store_key(&raw)?;
        Ok(raw)
    }
}

/// Process-wide in-memory cache of the OS keychain AEAD key (`Zeroizing`), populated off-thread
/// so multi-pane save/restore batches make at most 1 OS keychain / D-Bus round-trip and synchronous
/// window-close flushes never block the UI thread on interactive OS keychain prompts.
static PROCESS_KEY_CACHE: OnceLock<Mutex<Option<Zeroizing<[u8; 32]>>>> = OnceLock::new();

fn process_key_cache() -> &'static Mutex<Option<Zeroizing<[u8; 32]>>> {
    PROCESS_KEY_CACHE.get_or_init(|| Mutex::new(None))
}

/// Returns a clone of the process-cached AEAD key if already loaded off-thread.
pub fn cached_process_key() -> Option<Zeroizing<[u8; 32]>> {
    process_key_cache().lock().clone()
}

/// Updates the process-wide in-memory AEAD key cache.
fn set_cached_process_key(key: Option<Zeroizing<[u8; 32]>>) {
    *process_key_cache().lock() = key;
}

enum CachedKeySlot {
    Unloaded,
    Missing,
    Present(Zeroizing<[u8; 32]>),
}

/// Batch-caching [`ScrollbackKeyStore`] wrapper that resolves the AEAD key from `inner` at most
/// once across an entire multi-pane save or restore pass, optionally updating the process-wide
/// in-memory key cache.
pub struct BatchCachedKeyStore<'a> {
    inner: &'a dyn ScrollbackKeyStore,
    cached: Mutex<CachedKeySlot>,
    use_process_cache: bool,
}

impl<'a> BatchCachedKeyStore<'a> {
    /// Creates a batch-only cache around `inner` (isolated from the process-wide cache; ideal
    /// for unit tests and custom key stores).
    pub fn new(inner: &'a dyn ScrollbackKeyStore) -> Self {
        Self {
            inner,
            cached: Mutex::new(CachedKeySlot::Unloaded),
            use_process_cache: false,
        }
    }

    /// Creates a batch cache backed by the OS keychain AND synced with the process-wide in-memory
    /// cache so repeated saves/restores and sync window-close flushes reuse the loaded key.
    pub fn with_process_cache(inner: &'a dyn ScrollbackKeyStore) -> Self {
        let seeded = match cached_process_key() {
            Some(key) => CachedKeySlot::Present(key),
            None => CachedKeySlot::Unloaded,
        };
        Self {
            inner,
            cached: Mutex::new(seeded),
            use_process_cache: true,
        }
    }
}

impl ScrollbackKeyStore for BatchCachedKeyStore<'_> {
    fn get_key(&self) -> Result<Option<Zeroizing<[u8; 32]>>, ScrollbackPersistenceError> {
        match &*self.cached.lock() {
            CachedKeySlot::Present(key) => return Ok(Some(key.clone())),
            CachedKeySlot::Missing => return Ok(None),
            CachedKeySlot::Unloaded => {}
        }
        let fetched = self.inner.get_key()?;
        *self.cached.lock() = match fetched.clone() {
            Some(key) => CachedKeySlot::Present(key),
            None => CachedKeySlot::Missing,
        };
        if self.use_process_cache && fetched.is_some() {
            set_cached_process_key(fetched.clone());
        }
        Ok(fetched)
    }

    fn store_key(&self, key: &[u8; 32]) -> Result<(), ScrollbackPersistenceError> {
        self.inner.store_key(key)?;
        let z = Zeroizing::new(*key);
        *self.cached.lock() = CachedKeySlot::Present(z.clone());
        if self.use_process_cache {
            set_cached_process_key(Some(z));
        }
        Ok(())
    }

    fn delete_key(&self) -> Result<(), ScrollbackPersistenceError> {
        self.inner.delete_key()?;
        *self.cached.lock() = CachedKeySlot::Missing;
        if self.use_process_cache {
            set_cached_process_key(None);
        }
        Ok(())
    }
}

/// Non-blocking [`ScrollbackKeyStore`] view that serves ONLY an already-cached in-memory key and
/// NEVER triggers synchronous OS Keychain / D-Bus IPC on the UI thread (used during window close).
#[derive(Clone)]
pub struct CachedOnlyKeyStore {
    key: Zeroizing<[u8; 32]>,
}

impl CachedOnlyKeyStore {
    /// Returns a [`CachedOnlyKeyStore`] when the process-wide key cache is already populated.
    #[must_use]
    pub fn from_process_cache() -> Option<Self> {
        cached_process_key().map(|key| Self { key })
    }
}

impl ScrollbackKeyStore for CachedOnlyKeyStore {
    fn get_key(&self) -> Result<Option<Zeroizing<[u8; 32]>>, ScrollbackPersistenceError> {
        Ok(Some(self.key.clone()))
    }

    fn store_key(&self, _key: &[u8; 32]) -> Result<(), ScrollbackPersistenceError> {
        Err(ScrollbackPersistenceError::KeychainUnavailable(
            "cannot create keychain key synchronously on UI thread".to_string(),
        ))
    }

    fn delete_key(&self) -> Result<(), ScrollbackPersistenceError> {
        Err(ScrollbackPersistenceError::KeychainUnavailable(
            "cannot delete keychain key synchronously on UI thread".to_string(),
        ))
    }
}

/// Returns `<config_root>/scrollback`.
#[must_use]
pub fn scrollback_dir(config_root: &Path) -> PathBuf {
    config_root.join(SCROLLBACK_DIR_NAME)
}

/// Sanitizes a workspace `pane_key` into a safe flat filename stem (`[A-Za-z0-9_-]`).
fn sanitize_pane_filename(pane_key: &str) -> Result<String, ScrollbackPersistenceError> {
    let clean: String = pane_key
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(96)
        .collect();
    if clean.is_empty() {
        return Err(ScrollbackPersistenceError::InvalidFormat("empty pane key"));
    }
    Ok(format!("{clean}.sb"))
}

/// Truncates `text` to at most `max_lines` trailing lines and `max_bytes` trailing UTF-8 bytes
/// (always keeping the most recent lines cleanly on line boundaries).
pub fn cap_scrollback_tail(text: &str, max_lines: usize, max_bytes: usize) -> &str {
    if text.is_empty() || max_lines == 0 || max_bytes == 0 {
        return "";
    }
    let mut start = 0usize;
    let total_lines =
        text.bytes().filter(|&b| b == b'\n').count() + usize::from(!text.ends_with('\n'));
    if total_lines > max_lines {
        let mut drop_lines = total_lines - max_lines;
        for (idx, b) in text.bytes().enumerate() {
            if b == b'\n' {
                drop_lines -= 1;
                if drop_lines == 0 {
                    start = idx + 1;
                    break;
                }
            }
        }
    }
    let mut tail = &text[start..];
    if tail.len() > max_bytes {
        let mut cut = tail.len() - max_bytes;
        while cut < tail.len() && !tail.is_char_boundary(cut) {
            cut += 1;
        }
        // Advance to the next line boundary when possible so we don't slice mid-ANSI-escape.
        if let Some(rel_nl) = tail[cut..].find('\n') {
            cut += rel_nl + 1;
        }
        tail = &tail[cut.min(tail.len())..];
    }
    tail
}

fn build_aad(header: [u8; HEADER_LEN], pane_key: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(HEADER_LEN + pane_key.len());
    aad.extend_from_slice(&header);
    aad.extend_from_slice(pane_key.as_bytes());
    aad
}

fn compress_gzip(raw: &[u8]) -> Result<Vec<u8>, ScrollbackPersistenceError> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(raw)?;
    Ok(encoder.finish()?)
}

fn decompress_gzip_bounded(
    compressed: &[u8],
    max_bytes: usize,
) -> Result<Vec<u8>, ScrollbackPersistenceError> {
    let decoder = GzDecoder::new(compressed);
    let max_u64 = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    let mut limited = decoder.take(max_u64.saturating_add(1));
    let mut out = Vec::new();
    limited.read_to_end(&mut out)?;
    if out.len() > max_bytes {
        return Err(ScrollbackPersistenceError::SizeLimitExceeded);
    }
    Ok(out)
}

/// Encodes `ansi_text` into a compressed (and optionally AES-256-GCM encrypted) binary envelope.
pub fn encode_scrollback_blob(
    pane_key: &str,
    ansi_text: &str,
    max_lines: usize,
    encrypt: bool,
    key_store: &dyn ScrollbackKeyStore,
) -> Result<Vec<u8>, ScrollbackPersistenceError> {
    let capped = cap_scrollback_tail(ansi_text, max_lines, MAX_SCROLLBACK_RAW_BYTES);
    let compressed = compress_gzip(capped.as_bytes())?;

    if !encrypt {
        let mut out = Vec::with_capacity(HEADER_LEN + compressed.len());
        out.extend_from_slice(MAGIC);
        out.push(FORMAT_VERSION);
        out.push(FLAG_PLAIN);
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&compressed);
        return Ok(out);
    }

    let key_bytes = key_store.get_or_create_key()?;
    let unbound = UnboundKey::new(&AES_256_GCM, key_bytes.as_slice())
        .map_err(|_| ScrollbackPersistenceError::EncryptionFailed)?;
    let key = LessSafeKey::new(unbound);

    let rng = SystemRandom::new();
    let mut nonce_bytes = [0u8; NONCE_LEN];
    rng.fill(&mut nonce_bytes)
        .map_err(|_| ScrollbackPersistenceError::EncryptionFailed)?;

    let header: [u8; HEADER_LEN] = [
        MAGIC[0],
        MAGIC[1],
        MAGIC[2],
        MAGIC[3],
        FORMAT_VERSION,
        FLAG_ENCRYPTED,
        0,
        0,
    ];
    let aad = build_aad(header, pane_key);
    let mut in_out = compressed;
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::from(&aad),
        &mut in_out,
    )
    .map_err(|_| ScrollbackPersistenceError::EncryptionFailed)?;

    let mut out = Vec::with_capacity(HEADER_LEN + NONCE_LEN + in_out.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&in_out);
    Ok(out)
}

/// Decodes a persisted scrollback blob, decrypting via OS keychain when encrypted and verifying
/// header + pane-key AAD + bounded gzip decompression.
pub fn decode_scrollback_blob(
    pane_key: &str,
    blob: &[u8],
    key_store: &dyn ScrollbackKeyStore,
) -> Result<Vec<u8>, ScrollbackPersistenceError> {
    if blob.len() < HEADER_LEN {
        return Err(ScrollbackPersistenceError::InvalidFormat(
            "truncated header",
        ));
    }
    if blob.len() > MAX_SCROLLBACK_FILE_BYTES {
        return Err(ScrollbackPersistenceError::SizeLimitExceeded);
    }
    if &blob[0..4] != MAGIC {
        return Err(ScrollbackPersistenceError::InvalidFormat("invalid magic"));
    }
    if blob[4] != FORMAT_VERSION {
        return Err(ScrollbackPersistenceError::InvalidFormat(
            "unsupported format version",
        ));
    }
    let flags = blob[5];
    match flags {
        FLAG_PLAIN => decompress_gzip_bounded(&blob[HEADER_LEN..], MAX_SCROLLBACK_RAW_BYTES),
        FLAG_ENCRYPTED => {
            if blob.len() < HEADER_LEN + NONCE_LEN + 16 {
                return Err(ScrollbackPersistenceError::DecryptionFailed);
            }
            let Some(key_bytes) = key_store.get_key()? else {
                return Err(ScrollbackPersistenceError::MissingKey);
            };
            let unbound = UnboundKey::new(&AES_256_GCM, key_bytes.as_slice())
                .map_err(|_| ScrollbackPersistenceError::DecryptionFailed)?;
            let key = LessSafeKey::new(unbound);

            let mut header = [0u8; HEADER_LEN];
            header.copy_from_slice(&blob[0..HEADER_LEN]);
            let mut nonce_bytes = [0u8; NONCE_LEN];
            nonce_bytes.copy_from_slice(&blob[HEADER_LEN..HEADER_LEN + NONCE_LEN]);
            let aad = build_aad(header, pane_key);

            let mut ciphertext = Zeroizing::new(blob[HEADER_LEN + NONCE_LEN..].to_vec());
            let plaintext = key
                .open_in_place(
                    Nonce::assume_unique_for_key(nonce_bytes),
                    Aad::from(&aad),
                    ciphertext.as_mut_slice(),
                )
                .map_err(|_| ScrollbackPersistenceError::DecryptionFailed)?;
            decompress_gzip_bounded(plaintext, MAX_SCROLLBACK_RAW_BYTES)
        }
        _ => Err(ScrollbackPersistenceError::InvalidFormat("unknown flags")),
    }
}

/// Atomically persists a single pane's scrollback under `dir/<pane_key>.sb` (`0o600` on Unix).
pub fn save_pane_scrollback(
    dir: &Path,
    pane_key: &str,
    ansi_text: &str,
    max_lines: usize,
    encrypt: bool,
    key_store: &dyn ScrollbackKeyStore,
) -> Result<(), ScrollbackPersistenceError> {
    let filename = sanitize_pane_filename(pane_key)?;
    let path = dir.join(filename);
    if ansi_text.is_empty() {
        if path.exists() {
            let _ = std::fs::remove_file(&path);
        }
        return Ok(());
    }
    let encoded = encode_scrollback_blob(pane_key, ansi_text, max_lines, encrypt, key_store)?;
    write_private_atomic(&path, &encoded)?;
    Ok(())
}

/// Reads and decodes a pane's persisted scrollback from `dir/<pane_key>.sb`.
/// Returns `Ok(None)` when no scrollback file exists for `pane_key`.
pub fn load_pane_scrollback(
    dir: &Path,
    pane_key: &str,
    key_store: &dyn ScrollbackKeyStore,
) -> Result<Option<Vec<u8>>, ScrollbackPersistenceError> {
    let filename = sanitize_pane_filename(pane_key)?;
    let path = dir.join(filename);
    let file = match std::fs::File::open(&path) {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(ScrollbackPersistenceError::Io(err)),
    };
    let meta = file.metadata()?;
    let cap_u64 = u64::try_from(MAX_SCROLLBACK_FILE_BYTES).unwrap_or(u64::MAX);
    if meta.len() > cap_u64 {
        return Err(ScrollbackPersistenceError::SizeLimitExceeded);
    }
    let mut blob = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    file.take(cap_u64.saturating_add(1))
        .read_to_end(&mut blob)?;
    let raw = decode_scrollback_blob(pane_key, &blob, key_store)?;
    Ok(Some(raw))
}

/// Removes stale `.sb` scrollback files not present in `live_pane_keys`.
pub fn prune_scrollback_dir<S: std::hash::BuildHasher>(
    dir: &Path,
    live_pane_keys: &HashSet<String, S>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let live_files: HashSet<String> = live_pane_keys
        .iter()
        .filter_map(|k| sanitize_pane_filename(k).ok())
        .collect();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("sb") {
            continue;
        }
        let keep = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| live_files.contains(name));
        if !keep {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// Removes all `.sb` files from `dir` (called when `persist_scrollback` is disabled).
pub fn clear_scrollback_dir(dir: &Path) {
    prune_scrollback_dir(dir, &HashSet::new());
}

fn ensure_private_dir(dir: &Path) -> Result<(), std::io::Error> {
    if !dir.exists() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        #[cfg(not(unix))]
        {
            std::fs::create_dir_all(dir)?;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn write_private_atomic(path: &Path, data: &[u8]) -> Result<(), std::io::Error> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        ensure_private_dir(parent)?;
    }
    pawsh_core::fs::atomic_write_with_mode(path, data, Some(0o600))
}

// ============================================================================
// Platform OS Keychain Backend (`SystemScrollbackKeyStore`)
// ============================================================================

/// OS-native keychain key store (Apple Keychain on macOS, Windows Credential Manager on
/// Windows, freedesktop Secret Service via `oo7` on Linux/FreeBSD).
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemScrollbackKeyStore;

#[cfg(target_os = "macos")]
#[expect(
    ffi_unwind_calls,
    reason = "objc2-security binds Apple Security.framework Keychain APIs with extern \"C-unwind\" ABI"
)]
mod platform_keychain {
    use super::{ScrollbackKeyStore, ScrollbackPersistenceError, SystemScrollbackKeyStore};
    use objc2_core_foundation::{
        CFData, CFDictionary, CFRetained, CFString, CFType, kCFBooleanTrue,
    };
    use objc2_security::{
        SecItemAdd, SecItemCopyMatching, SecItemDelete, SecItemUpdate, errSecAuthFailed,
        errSecDuplicateItem, errSecInteractionNotAllowed, errSecItemNotFound, errSecSuccess,
        errSecUserCanceled, kSecAttrAccessible, kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
        kSecAttrAccount, kSecAttrLabel, kSecAttrService, kSecClass, kSecClassGenericPassword,
        kSecMatchLimit, kSecMatchLimitOne, kSecReturnData, kSecValueData,
    };
    use std::ptr;
    use zeroize::Zeroizing;

    const SERVICE: &str = "com.pawsh.scrollback";
    const ACCOUNT: &str = "scrollback-aead-key-v1";
    const LABEL: &str = "Pawsh Scrollback Encryption Key";

    fn map_status(status: i32, op: &str) -> ScrollbackPersistenceError {
        match status {
            s if s == errSecUserCanceled => {
                ScrollbackPersistenceError::Keychain(format!("Keychain {op} canceled by user"))
            }
            s if s == errSecInteractionNotAllowed || s == errSecAuthFailed => {
                ScrollbackPersistenceError::KeychainUnavailable(format!(
                    "Keychain {op} denied (OSStatus {s})"
                ))
            }
            s => {
                ScrollbackPersistenceError::Keychain(format!("Keychain {op} failed (OSStatus {s})"))
            }
        }
    }

    impl ScrollbackKeyStore for SystemScrollbackKeyStore {
        fn get_key(&self) -> Result<Option<Zeroizing<[u8; 32]>>, ScrollbackPersistenceError> {
            let service = CFString::from_str(SERVICE);
            let account = CFString::from_str(ACCOUNT);
            // SAFETY: Reading immutable Security.framework / CoreFoundation static keys.
            let (
                true_val,
                class_key,
                service_key,
                account_key,
                return_data_key,
                limit_key,
                limit_one,
                generic_pw,
            ) = unsafe {
                (
                    kCFBooleanTrue.ok_or_else(|| {
                        ScrollbackPersistenceError::KeychainUnavailable(
                            "kCFBooleanTrue unavailable".to_string(),
                        )
                    })?,
                    kSecClass,
                    kSecAttrService,
                    kSecAttrAccount,
                    kSecReturnData,
                    kSecMatchLimit,
                    kSecMatchLimitOne,
                    kSecClassGenericPassword,
                )
            };

            let query = CFDictionary::<CFString, CFType>::from_slices(
                &[
                    class_key,
                    service_key,
                    account_key,
                    return_data_key,
                    limit_key,
                ],
                &[generic_pw, &service, &account, true_val, limit_one],
            );

            let mut result_ptr: *const CFType = ptr::null();
            // SAFETY: Query dictionary is valid; `result_ptr` receives an owned CFData on success.
            let status = unsafe { SecItemCopyMatching(query.as_opaque(), &raw mut result_ptr) };
            if status == errSecItemNotFound {
                return Ok(None);
            }
            if status != errSecSuccess {
                return Err(map_status(status, "read"));
            }
            let Some(non_null) = ptr::NonNull::new(result_ptr.cast_mut()) else {
                return Ok(None);
            };
            // SAFETY: `SecItemCopyMatching` with `kSecReturnData=true` transfers ownership (+1).
            let cf_type = unsafe { CFRetained::from_raw(non_null) };
            let cf_data = cf_type.downcast::<CFData>().map_err(|_| {
                ScrollbackPersistenceError::Keychain("unexpected keychain value type".to_string())
            })?;
            let bytes = Zeroizing::new(cf_data.to_vec());
            let mut key = Zeroizing::new([0u8; 32]);
            if bytes.len() != 32 {
                return Err(ScrollbackPersistenceError::Keychain(
                    "stored scrollback key has invalid length".to_string(),
                ));
            }
            key.copy_from_slice(&bytes);
            Ok(Some(key))
        }

        fn store_key(&self, key: &[u8; 32]) -> Result<(), ScrollbackPersistenceError> {
            let service = CFString::from_str(SERVICE);
            let account = CFString::from_str(ACCOUNT);
            let label = CFString::from_str(LABEL);
            let data = CFData::from_bytes(key);

            // SAFETY: Reading immutable Security.framework static constants.
            let (
                class_key,
                service_key,
                account_key,
                label_key,
                accessible_key,
                data_key,
                generic_pw,
                when_unlocked,
            ) = unsafe {
                (
                    kSecClass,
                    kSecAttrService,
                    kSecAttrAccount,
                    kSecAttrLabel,
                    kSecAttrAccessible,
                    kSecValueData,
                    kSecClassGenericPassword,
                    kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
                )
            };

            let query = CFDictionary::<CFString, CFType>::from_slices(
                &[class_key, service_key, account_key],
                &[generic_pw, &service, &account],
            );
            let update_attrs = CFDictionary::<CFString, CFType>::from_slices(
                &[data_key, label_key],
                &[&data, &label],
            );
            // SAFETY: Valid CoreFoundation attribute dictionaries.
            let status = unsafe { SecItemUpdate(query.as_opaque(), update_attrs.as_opaque()) };
            if status == errSecSuccess {
                return Ok(());
            }
            if status != errSecItemNotFound {
                return Err(map_status(status, "update"));
            }

            let add_attrs = CFDictionary::<CFString, CFType>::from_slices(
                &[
                    class_key,
                    service_key,
                    account_key,
                    label_key,
                    accessible_key,
                    data_key,
                ],
                &[generic_pw, &service, &account, &label, when_unlocked, &data],
            );
            // SAFETY: Null result pointer discards returned attributes.
            let add_status = unsafe { SecItemAdd(add_attrs.as_opaque(), ptr::null_mut()) };
            if add_status == errSecSuccess {
                Ok(())
            } else if add_status == errSecDuplicateItem {
                // SAFETY: Retry update on concurrent race.
                let retry = unsafe { SecItemUpdate(query.as_opaque(), update_attrs.as_opaque()) };
                if retry == errSecSuccess {
                    Ok(())
                } else {
                    Err(map_status(retry, "update"))
                }
            } else {
                Err(map_status(add_status, "add"))
            }
        }

        fn delete_key(&self) -> Result<(), ScrollbackPersistenceError> {
            let service = CFString::from_str(SERVICE);
            let account = CFString::from_str(ACCOUNT);
            // SAFETY: Reading immutable Security.framework static constants.
            let (class_key, service_key, account_key, generic_pw) = unsafe {
                (
                    kSecClass,
                    kSecAttrService,
                    kSecAttrAccount,
                    kSecClassGenericPassword,
                )
            };
            let query = CFDictionary::<CFString, CFType>::from_slices(
                &[class_key, service_key, account_key],
                &[generic_pw, &service, &account],
            );
            // SAFETY: `query` is a valid CoreFoundation dictionary kept alive across `SecItemDelete`.
            let status = unsafe { SecItemDelete(query.as_opaque()) };
            if status == errSecSuccess || status == errSecItemNotFound {
                Ok(())
            } else {
                Err(map_status(status, "delete"))
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod platform_keychain {
    use super::{ScrollbackKeyStore, ScrollbackPersistenceError, SystemScrollbackKeyStore};
    use std::ptr;
    use windows::Win32::Foundation::{ERROR_NOT_FOUND, FILETIME};
    use windows::Win32::Security::Credentials::{
        CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW,
        CredFree, CredReadW, CredWriteW,
    };
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use zeroize::Zeroizing;

    const TARGET_NAME: &str = "Pawsh:scrollback:aead-key-v1";

    struct CredGuard(*mut CREDENTIALW);
    impl Drop for CredGuard {
        fn drop(&mut self) {
            // SAFETY: `self.0` was allocated by `CredReadW`.
            unsafe { CredFree(self.0.cast()) };
        }
    }

    impl ScrollbackKeyStore for SystemScrollbackKeyStore {
        fn get_key(&self) -> Result<Option<Zeroizing<[u8; 32]>>, ScrollbackPersistenceError> {
            let target = HSTRING::from(TARGET_NAME);
            let mut cred_ptr: *mut CREDENTIALW = ptr::null_mut();
            // SAFETY: `target` is a valid NUL-terminated UTF-16 string and `cred_ptr` is an out-pointer.
            let res = unsafe {
                CredReadW(
                    PCWSTR(target.as_ptr()),
                    CRED_TYPE_GENERIC,
                    Some(0),
                    &raw mut cred_ptr,
                )
            };
            if let Err(err) = res {
                if err.code() == ERROR_NOT_FOUND.to_hresult() {
                    return Ok(None);
                }
                return Err(ScrollbackPersistenceError::Keychain(err.to_string()));
            }
            if cred_ptr.is_null() {
                return Ok(None);
            }
            let _guard = CredGuard(cred_ptr);
            // SAFETY: `cred_ptr` is non-null and initialized by `CredReadW`.
            let cred = unsafe { &*cred_ptr };
            if cred.CredentialBlob.is_null() || cred.CredentialBlobSize != 32 {
                return Err(ScrollbackPersistenceError::Keychain(
                    "stored scrollback key has invalid length".to_string(),
                ));
            }
            // SAFETY: `CredentialBlob` points to `CredentialBlobSize` (32) readable bytes.
            let slice = unsafe { std::slice::from_raw_parts(cred.CredentialBlob, 32) };
            let mut key = Zeroizing::new([0u8; 32]);
            key.copy_from_slice(slice);
            Ok(Some(key))
        }

        fn store_key(&self, key: &[u8; 32]) -> Result<(), ScrollbackPersistenceError> {
            let mut target_w: Vec<u16> = TARGET_NAME
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let mut user_w: Vec<u16> = "pawsh".encode_utf16().chain(std::iter::once(0)).collect();
            let mut blob = Zeroizing::new(*key);
            let cred = CREDENTIALW {
                Flags: CRED_FLAGS(0),
                Type: CRED_TYPE_GENERIC,
                TargetName: PWSTR(target_w.as_mut_ptr()),
                Comment: PWSTR::null(),
                LastWritten: FILETIME::default(),
                CredentialBlobSize: 32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                AttributeCount: 0,
                Attributes: ptr::null_mut(),
                TargetAlias: PWSTR::null(),
                UserName: PWSTR(user_w.as_mut_ptr()),
            };
            // SAFETY: All pointers in `cred` remain valid for the duration of `CredWriteW`.
            unsafe { CredWriteW(&raw const cred, 0) }
                .map_err(|err| ScrollbackPersistenceError::Keychain(err.to_string()))
        }

        fn delete_key(&self) -> Result<(), ScrollbackPersistenceError> {
            let target = HSTRING::from(TARGET_NAME);
            // SAFETY: `target` is a valid NUL-terminated UTF-16 string.
            match unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, Some(0)) } {
                Ok(()) => Ok(()),
                Err(err) if err.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
                Err(err) => Err(ScrollbackPersistenceError::Keychain(err.to_string())),
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod platform_keychain {
    use super::{ScrollbackKeyStore, ScrollbackPersistenceError, SystemScrollbackKeyStore};
    use zeroize::Zeroizing;

    const SCHEMA_ATTR: &str = "org.pawsh.ScrollbackKey";
    const SERVICE_ATTR: &str = "pawsh.scrollback";
    const ACCOUNT_ATTR: &str = "scrollback-aead-key-v1";
    const LABEL: &str = "Pawsh Scrollback Encryption Key";

    fn attrs() -> Vec<(&'static str, &'static str)> {
        vec![
            ("xdg:schema", SCHEMA_ATTR),
            ("service", SERVICE_ATTR),
            ("account", ACCOUNT_ATTR),
        ]
    }

    const KEYCHAIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

    fn run_async<F, T>(fut: F) -> Result<T, ScrollbackPersistenceError>
    where
        F: Future<Output = Result<T, ScrollbackPersistenceError>> + Send + 'static,
        T: Send + 'static,
    {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| ScrollbackPersistenceError::KeychainUnavailable(e.to_string()))?;
        rt.block_on(async move {
            tokio::time::timeout(KEYCHAIN_TIMEOUT, fut)
                .await
                .map_err(|_| {
                    ScrollbackPersistenceError::KeychainUnavailable(
                        "Secret Service request timed out".to_string(),
                    )
                })?
        })
    }

    fn map_err(err: oo7::Error) -> ScrollbackPersistenceError {
        match err {
            oo7::Error::DBus(oo7::dbus::Error::ZBus(e)) => {
                ScrollbackPersistenceError::KeychainUnavailable(e.to_string())
            }
            other => ScrollbackPersistenceError::Keychain(other.to_string()),
        }
    }

    impl ScrollbackKeyStore for SystemScrollbackKeyStore {
        fn get_key(&self) -> Result<Option<Zeroizing<[u8; 32]>>, ScrollbackPersistenceError> {
            run_async(async {
                let keyring = oo7::Keyring::new().await.map_err(map_err)?;
                keyring.unlock().await.map_err(map_err)?;
                let items = keyring.search_items(&attrs()).await.map_err(map_err)?;
                let Some(item) = items.into_iter().next() else {
                    return Ok(None);
                };
                item.unlock().await.map_err(map_err)?;
                let secret = item.secret().await.map_err(map_err)?;
                let decoded = Zeroizing::new(hex::decode(secret.as_bytes()).map_err(|_| {
                    ScrollbackPersistenceError::Keychain("invalid hex key in keyring".to_string())
                })?);
                if decoded.len() != 32 {
                    return Err(ScrollbackPersistenceError::Keychain(
                        "stored scrollback key has invalid length".to_string(),
                    ));
                }
                let mut key = Zeroizing::new([0u8; 32]);
                key.copy_from_slice(&decoded);
                Ok(Some(key))
            })
        }

        fn store_key(&self, key: &[u8; 32]) -> Result<(), ScrollbackPersistenceError> {
            let encoded = Zeroizing::new(hex::encode(key));
            run_async(async move {
                let keyring = oo7::Keyring::new().await.map_err(map_err)?;
                keyring.unlock().await.map_err(map_err)?;
                keyring
                    .create_item(LABEL, &attrs(), oo7::Secret::text(encoded.as_str()), true)
                    .await
                    .map_err(map_err)
            })
        }

        fn delete_key(&self) -> Result<(), ScrollbackPersistenceError> {
            run_async(async {
                let keyring = oo7::Keyring::new().await.map_err(map_err)?;
                keyring.unlock().await.map_err(map_err)?;
                keyring.delete(&attrs()).await.map_err(map_err)
            })
        }
    }
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd"
)))]
impl ScrollbackKeyStore for SystemScrollbackKeyStore {
    fn get_key(&self) -> Result<Option<Zeroizing<[u8; 32]>>, ScrollbackPersistenceError> {
        Err(ScrollbackPersistenceError::KeychainUnavailable(
            "unsupported platform".to_string(),
        ))
    }

    fn store_key(&self, _key: &[u8; 32]) -> Result<(), ScrollbackPersistenceError> {
        Err(ScrollbackPersistenceError::KeychainUnavailable(
            "unsupported platform".to_string(),
        ))
    }

    fn delete_key(&self) -> Result<(), ScrollbackPersistenceError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;

    #[derive(Default)]
    struct InMemoryKeyStore {
        key: Mutex<Option<Zeroizing<[u8; 32]>>>,
    }

    impl ScrollbackKeyStore for InMemoryKeyStore {
        fn get_key(&self) -> Result<Option<Zeroizing<[u8; 32]>>, ScrollbackPersistenceError> {
            Ok(self.key.lock().clone())
        }

        fn store_key(&self, key: &[u8; 32]) -> Result<(), ScrollbackPersistenceError> {
            *self.key.lock() = Some(Zeroizing::new(*key));
            Ok(())
        }

        fn delete_key(&self) -> Result<(), ScrollbackPersistenceError> {
            *self.key.lock() = None;
            Ok(())
        }
    }

    #[test]
    fn plain_compressed_scrollback_roundtrip_caps_and_pruning() {
        let dir = std::env::temp_dir().join(format!(
            "pawsh-scrollback-plain-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let ks = InMemoryKeyStore::default();

        // Repetitive 200-line history should compress dramatically and cap to last 50 lines.
        let mut history = String::new();
        for i in 1..=200 {
            let _ = std::fmt::Write::write_fmt(
                &mut history,
                format_args!("\x1b[32mline-{i:04}-repeated-payload-abcdef\x1b[0m\r\n"),
            );
        }
        save_pane_scrollback(&dir, "pane-1", &history, 50, false, &ks)
            .expect("save plain scrollback");

        let on_disk = std::fs::read(dir.join("pane-1.sb")).expect("read .sb file");
        assert_eq!(&on_disk[0..4], MAGIC);
        assert_eq!(on_disk[5], FLAG_PLAIN);
        assert!(
            on_disk.len() < history.len() / 4,
            "expected gzip compression, got {} vs {}",
            on_disk.len(),
            history.len()
        );

        let restored_bytes = load_pane_scrollback(&dir, "pane-1", &ks)
            .expect("load plain scrollback")
            .expect("scrollback present");
        let restored = String::from_utf8(restored_bytes).expect("valid utf-8");
        assert!(!restored.contains("line-0150"));
        assert!(restored.contains("line-0151"));
        assert!(restored.contains("line-0200"));

        // Byte cap enforcement truncates oldest lines cleanly.
        let capped = cap_scrollback_tail(&history, 1_000, 120);
        assert!(capped.len() <= 120);
        assert!(capped.contains("line-0200"));

        // Pruning removes closed pane files while keeping live panes.
        save_pane_scrollback(&dir, "pane-2", "stale\r\n", 100, false, &ks).expect("save pane-2");
        let live: HashSet<String> = std::iter::once("pane-1".to_string()).collect();
        prune_scrollback_dir(&dir, &live);
        assert!(dir.join("pane-1.sb").exists());
        assert!(!dir.join("pane-2.sb").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn encrypted_scrollback_roundtrip_and_tamper_detection() {
        let dir =
            std::env::temp_dir().join(format!("pawsh-scrollback-enc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ks = InMemoryKeyStore::default();

        let secret_text = "SUPER_SECRET_TOKEN_XYZ_999\r\nsecond line\r\n";
        save_pane_scrollback(&dir, "pane-enc-1", secret_text, 100, true, &ks)
            .expect("save encrypted scrollback");

        // Key was stored in keystore (never embedded in file); ciphertext must not leak plaintext.
        assert!(ks.get_key().expect("key query").is_some());
        let blob = std::fs::read(dir.join("pane-enc-1.sb")).expect("read encrypted blob");
        assert_eq!(&blob[0..4], MAGIC);
        assert_eq!(blob[5], FLAG_ENCRYPTED);
        assert!(
            !String::from_utf8_lossy(&blob).contains("SUPER_SECRET_TOKEN"),
            "plaintext leaked in encrypted scrollback file"
        );

        // Clean round-trip succeeds.
        let loaded = load_pane_scrollback(&dir, "pane-enc-1", &ks)
            .expect("decrypt scrollback")
            .expect("present");
        assert_eq!(String::from_utf8(loaded).expect("utf-8"), secret_text);

        // Tamper 1: flip a ciphertext byte -> MUST fail decryption!
        let mut tampered_ct = blob.clone();
        let last = tampered_ct.len() - 1;
        tampered_ct[last] ^= 0x01;
        assert!(matches!(
            decode_scrollback_blob("pane-enc-1", &tampered_ct, &ks),
            Err(ScrollbackPersistenceError::DecryptionFailed)
        ));

        // Tamper 2: flip a nonce byte -> MUST fail decryption!
        let mut tampered_nonce = blob.clone();
        tampered_nonce[HEADER_LEN] ^= 0x80;
        assert!(matches!(
            decode_scrollback_blob("pane-enc-1", &tampered_nonce, &ks),
            Err(ScrollbackPersistenceError::DecryptionFailed)
        ));

        // Tamper 3: swap file onto a different pane_key (AAD mismatch) -> MUST fail decryption!
        assert!(matches!(
            decode_scrollback_blob("pane-enc-2", &blob, &ks),
            Err(ScrollbackPersistenceError::DecryptionFailed)
        ));

        // Missing keychain key -> explicit MissingKey error (never silent!).
        let empty_ks = InMemoryKeyStore::default();
        assert!(matches!(
            load_pane_scrollback(&dir, "pane-enc-1", &empty_ks),
            Err(ScrollbackPersistenceError::MissingKey)
        ));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let dir_mode = std::fs::metadata(&dir)
                .expect("stat scrollback dir")
                .permissions()
                .mode()
                & 0o777;
            let file_mode = std::fs::metadata(dir.join("pane-enc-1.sb"))
                .expect("stat scrollback file")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700, "scrollback dir must be private 0o700");
            assert_eq!(file_mode, 0o600, "scrollback file must be private 0o600");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn batch_cached_key_store_queries_backend_once_across_multiple_panes() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingKeyStore {
            inner: InMemoryKeyStore,
            get_calls: AtomicUsize,
            store_calls: AtomicUsize,
        }

        impl ScrollbackKeyStore for CountingKeyStore {
            fn get_key(&self) -> Result<Option<Zeroizing<[u8; 32]>>, ScrollbackPersistenceError> {
                self.get_calls.fetch_add(1, Ordering::SeqCst);
                self.inner.get_key()
            }

            fn store_key(&self, key: &[u8; 32]) -> Result<(), ScrollbackPersistenceError> {
                self.store_calls.fetch_add(1, Ordering::SeqCst);
                self.inner.store_key(key)
            }

            fn delete_key(&self) -> Result<(), ScrollbackPersistenceError> {
                self.inner.delete_key()
            }
        }

        let dir = std::env::temp_dir().join(format!(
            "pawsh-scrollback-batch-cache-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let backend = CountingKeyStore {
            inner: InMemoryKeyStore::default(),
            get_calls: AtomicUsize::new(0),
            store_calls: AtomicUsize::new(0),
        };

        // Save 5 encrypted panes through a single batch cache -> 1 get + 1 store total!
        let save_cache = BatchCachedKeyStore::new(&backend);
        for idx in 1..=5 {
            save_pane_scrollback(
                &dir,
                &format!("pane-{idx}"),
                &format!("history for pane {idx}\r\n"),
                100,
                true,
                &save_cache,
            )
            .expect("save pane");
        }
        assert_eq!(backend.get_calls.load(Ordering::SeqCst), 1);
        assert_eq!(backend.store_calls.load(Ordering::SeqCst), 1);

        // Restore all 5 panes through a fresh batch cache -> ONLY 1 get call total!
        let restore_cache = BatchCachedKeyStore::new(&backend);
        for idx in 1..=5 {
            let loaded = load_pane_scrollback(&dir, &format!("pane-{idx}"), &restore_cache)
                .expect("load pane")
                .expect("present");
            assert_eq!(
                String::from_utf8(loaded).expect("utf8"),
                format!("history for pane {idx}\r\n")
            );
        }
        assert_eq!(backend.get_calls.load(Ordering::SeqCst), 2);
        assert_eq!(backend.store_calls.load(Ordering::SeqCst), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
