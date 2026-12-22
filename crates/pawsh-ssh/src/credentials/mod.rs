//! Encrypted OS-native SSH credential storage backed by:
//! - **macOS**: Apple Keychain (`Security.framework` / `SecItem*`)
//! - **Windows**: Windows Hello (`UserConsentVerifier`) + DPAPI-encrypted Windows Credential Manager (`Cred*W`)
//! - **Linux / FreeBSD**: FreeDesktop Secret Service (`oo7` via `org.freedesktop.secrets`)
//!
//! Plaintext secrets are wrapped in [`SecretString`] (`zeroize::Zeroizing<String>`) so memory is
//! wiped on drop and `Debug` output is always redacted.

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use crate::ssh_config::expand_tilde;
use async_trait::async_trait;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use thiserror::Error;
use tokio::sync::Notify;
use zeroize::Zeroizing;

/// Zeroizing wrapper for sensitive credential strings (passwords and key passphrases).
///
/// Automatically clears backing memory on drop and always redacts its value in `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(Zeroizing<String>);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    /// Exposes the underlying secret slice for immediate cryptographic or auth use.
    #[inline]
    pub fn expose(&self) -> &str {
        self.0.as_str()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.0.len()
    }
}

impl From<String> for SecretString {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for SecretString {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString([REDACTED])")
    }
}

/// Category of an SSH credential stored in the OS vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialKind {
    Password,
    KeyPassphrase,
    ProxyPassword,
}

/// Canonical lookup key identifying a stored SSH secret inside the OS credential manager.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CredentialKey {
    Password {
        host: String,
        port: u16,
        username: String,
    },
    KeyPassphrase {
        key_path: PathBuf,
    },
    ProxyPassword {
        proxy_host: String,
        proxy_port: u16,
        username: String,
    },
}

impl CredentialKey {
    /// Builds a normalized password credential key (lowercasing ASCII host and trimming fields).
    pub fn password(host: &str, port: u16, username: &str) -> Self {
        Self::Password {
            host: host.trim().to_ascii_lowercase(),
            port: if port == 0 { 22 } else { port },
            username: username.trim().to_string(),
        }
    }

    /// Builds a normalized private-key passphrase credential key.
    ///
    /// Expands leading `~` and canonicalizes the path when it exists on disk so that
    /// `~/.ssh/id_ed25519` and its absolute path share the same vault entry.
    pub fn key_passphrase(path: &Path) -> Self {
        let home = dirs::home_dir();
        let expanded = expand_tilde(&path.to_string_lossy(), home.as_deref());
        let normalized = std::fs::canonicalize(&expanded).unwrap_or(expanded);
        Self::KeyPassphrase {
            key_path: normalized,
        }
    }

    /// Builds a normalized proxy password credential key (for HTTP CONNECT / SOCKS5 proxies).
    pub fn proxy_password(proxy_host: &str, proxy_port: u16, username: &str) -> Self {
        Self::ProxyPassword {
            proxy_host: proxy_host.trim().to_ascii_lowercase(),
            proxy_port,
            username: username.trim().to_string(),
        }
    }

    pub fn kind(&self) -> CredentialKind {
        match self {
            Self::Password { .. } => CredentialKind::Password,
            Self::KeyPassphrase { .. } => CredentialKind::KeyPassphrase,
            Self::ProxyPassword { .. } => CredentialKind::ProxyPassword,
        }
    }

    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::Password { .. } => "password",
            Self::KeyPassphrase { .. } => "passphrase",
            Self::ProxyPassword { .. } => "proxy_password",
        }
    }

    /// Stable account identifier used as the key inside Keychain / Credential Manager / Secret Service.
    pub fn account_key(&self) -> String {
        match self {
            Self::Password {
                host,
                port,
                username,
            } => format!("password:{username}@{host}:{port}"),
            Self::KeyPassphrase { key_path } => {
                format!("passphrase:{}", key_path.to_string_lossy())
            }
            Self::ProxyPassword {
                proxy_host,
                proxy_port,
                username,
            } => format!("proxy:{username}@{proxy_host}:{proxy_port}"),
        }
    }

    /// Human-readable item label shown in OS credential managers (Keychain Access, Credential Manager, Seahorse).
    pub fn display_label(&self) -> String {
        match self {
            Self::Password {
                host,
                port,
                username,
            } => {
                if *port == 22 {
                    format!("Pawsh SSH Password ({username}@{host})")
                } else {
                    format!("Pawsh SSH Password ({username}@{host}:{port})")
                }
            }
            Self::KeyPassphrase { key_path } => {
                let name = key_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("ssh-key");
                format!("Pawsh SSH Key Passphrase ({name})")
            }
            Self::ProxyPassword {
                proxy_host,
                proxy_port,
                username,
            } => format!("Pawsh SSH Proxy Password ({username}@{proxy_host}:{proxy_port})"),
        }
    }

    /// Compact username/subject hint shown in OS credential metadata columns.
    pub fn username_hint(&self) -> String {
        match self {
            Self::Password { username, .. } | Self::ProxyPassword { username, .. } => {
                username.clone()
            }
            Self::KeyPassphrase { key_path } => key_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("ssh-key")
                .to_string(),
        }
    }

    /// Reason message displayed by OS verification prompts (e.g. Windows Hello).
    pub fn verification_reason(&self) -> String {
        match self {
            Self::Password {
                host,
                port,
                username,
            } => {
                if *port == 22 {
                    format!("Unlock SSH password for {username}@{host}")
                } else {
                    format!("Unlock SSH password for {username}@{host}:{port}")
                }
            }
            Self::KeyPassphrase { key_path } => {
                let name = key_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("ssh-key");
                format!("Unlock SSH key passphrase for {name}")
            }
            Self::ProxyPassword {
                proxy_host,
                proxy_port,
                username,
            } => format!("Unlock SSH proxy password for {username}@{proxy_host}:{proxy_port}"),
        }
    }
}

/// Policy controlling whether and how an SSH session accesses the OS credential store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CredentialPolicy {
    pub enabled: bool,
    pub require_os_verification: bool,
}

impl Default for CredentialPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            require_os_verification: true,
        }
    }
}

/// Per-read options passed to [`CredentialStore::get`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialReadOptions {
    pub require_user_verification: bool,
    pub verification_reason: Option<String>,
}

impl Default for CredentialReadOptions {
    fn default() -> Self {
        Self {
            require_user_verification: true,
            verification_reason: None,
        }
    }
}

impl CredentialReadOptions {
    pub fn for_key(key: &CredentialKey, require_user_verification: bool) -> Self {
        Self {
            require_user_verification,
            verification_reason: Some(key.verification_reason()),
        }
    }
}

/// Platform credential backend identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialBackendKind {
    AppleKeychain,
    WindowsHello,
    WindowsCredentialManager,
    LinuxSecretService,
    InMemory,
    Unsupported,
}

/// Lightweight status snapshot describing the active OS credential vault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultStatus {
    pub backend: CredentialBackendKind,
    pub display_name: String,
    pub detail: String,
    pub available: bool,
    pub user_verification_available: bool,
}

impl VaultStatus {
    /// Static initial placeholder constructed with zero disk/IPC/WinRT I/O.
    pub fn static_default_for_platform() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                backend: CredentialBackendKind::AppleKeychain,
                display_name: "Apple Keychain".to_string(),
                detail: "Encrypted in your macOS login Keychain.".to_string(),
                available: true,
                user_verification_available: true,
            }
        }
        #[cfg(target_os = "windows")]
        {
            Self {
                backend: CredentialBackendKind::WindowsHello,
                display_name: "Windows Hello & Credential Manager".to_string(),
                detail: "Encrypted with Windows DPAPI and gated by Windows Hello when available."
                    .to_string(),
                available: true,
                user_verification_available: true,
            }
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        {
            Self {
                backend: CredentialBackendKind::LinuxSecretService,
                display_name: "Secret Service".to_string(),
                detail: "Encrypted via org.freedesktop.secrets (GNOME Keyring / KWallet / Portal)."
                    .to_string(),
                available: true,
                user_verification_available: true,
            }
        }
        #[cfg(not(any(
            target_os = "macos",
            target_os = "windows",
            target_os = "linux",
            target_os = "freebsd"
        )))]
        {
            Self {
                backend: CredentialBackendKind::Unsupported,
                display_name: "System Credential Manager".to_string(),
                detail: "No native OS credential manager backend is available on this platform."
                    .to_string(),
                available: false,
                user_verification_available: false,
            }
        }
    }
}

/// Errors produced by [`CredentialStore`] operations.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CredentialError {
    #[error("credential access was canceled by user")]
    UserCanceled,
    #[error("OS verification failed: {0}")]
    VerificationFailed(String),
    #[error("system credential manager unavailable: {0}")]
    Unavailable(String),
    #[error("credential is too large ({len} bytes; maximum {max} bytes)")]
    SecretTooLarge { len: usize, max: usize },
    #[error("stored credential is not valid UTF-8")]
    InvalidEncoding,
    #[error("credential store error: {0}")]
    Backend(String),
}

/// Asynchronous abstraction over encrypted OS-native credential stores.
#[async_trait]
pub trait CredentialStore: Send + Sync {
    fn backend_kind(&self) -> CredentialBackendKind;
    fn backend_name(&self) -> &'static str;

    /// Checks whether the OS vault and optional user verification (e.g. Windows Hello) are available.
    async fn probe_status(&self) -> VaultStatus;

    /// Retrieves a stored credential, optionally requiring OS user verification first.
    async fn get(
        &self,
        key: &CredentialKey,
        opts: &CredentialReadOptions,
    ) -> Result<Option<SecretString>, CredentialError>;

    /// Encrypts and persists a credential in the OS vault (replacing any existing item for `key`).
    async fn store(
        &self,
        key: &CredentialKey,
        secret: &SecretString,
    ) -> Result<(), CredentialError>;

    /// Removes any stored credential for `key` (idempotent when missing).
    async fn delete(&self, key: &CredentialKey) -> Result<(), CredentialError>;

    /// Metadata-only existence check.
    ///
    /// Implementations MUST NOT trigger biometric/Windows Hello prompts or return secret bytes.
    async fn has(&self, key: &CredentialKey) -> Result<bool, CredentialError>;

    /// Supplies the owning native window handle (used on Windows to parent the Windows Hello dialog).
    fn set_parent_window_handle(&self, _raw_hwnd: isize) {}
}

/// Runs a blocking closure off the async worker when inside a Tokio runtime,
/// or executes inline when already running on a non-Tokio background thread (e.g. GPUI).
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(crate) async fn run_blocking<F, R>(f: F) -> Result<R, CredentialError>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(f).await.map_err(|err| {
            CredentialError::Backend(format!("credential backend blocking task failed: {err}"))
        })
    } else {
        Ok(f())
    }
}

/// Per-key write barrier ensuring reads (`get` / `has`) for key `K` wait for any in-flight
/// `store` or `delete` on the same key `K` without blocking unrelated keys or long-running
/// user verification prompts.
#[derive(Default)]
struct WriteBarrier {
    in_flight: Mutex<HashMap<String, Arc<Notify>>>,
}

impl WriteBarrier {
    async fn wait_for_key(&self, account_key: &str) {
        loop {
            let notify = {
                let guard = self.in_flight.lock();
                guard.get(account_key).cloned()
            };
            let Some(notify) = notify else {
                return;
            };
            let notified = notify.notified();
            // Re-check after registering waiter so we never miss a notification.
            let still_in_flight = self
                .in_flight
                .lock()
                .get(account_key)
                .is_some_and(|n| Arc::ptr_eq(n, &notify));
            if !still_in_flight {
                return;
            }
            notified.await;
        }
    }

    async fn begin_write(&self, account_key: String) -> WriteGuard<'_> {
        loop {
            let existing = {
                let mut guard = self.in_flight.lock();
                if let Some(n) = guard.get(&account_key) {
                    Some(Arc::clone(n))
                } else {
                    let n = Arc::new(Notify::new());
                    guard.insert(account_key.clone(), n);
                    None
                }
            };
            let Some(existing) = existing else {
                return WriteGuard {
                    barrier: self,
                    account_key,
                };
            };
            let notified = existing.notified();
            let still_present = self
                .in_flight
                .lock()
                .get(&account_key)
                .is_some_and(|n| Arc::ptr_eq(n, &existing));
            if still_present {
                notified.await;
            }
        }
    }
}

struct WriteGuard<'a> {
    barrier: &'a WriteBarrier,
    account_key: String,
}

impl Drop for WriteGuard<'_> {
    fn drop(&mut self) {
        let notify = self.barrier.in_flight.lock().remove(&self.account_key);
        if let Some(n) = notify {
            n.notify_waiters();
        }
    }
}

#[cfg(target_os = "macos")]
type PlatformBackend = macos::AppleKeychainBackend;
#[cfg(target_os = "windows")]
type PlatformBackend = windows::WindowsHelloCredentialBackend;
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
type PlatformBackend = linux::LinuxSecretServiceBackend;
#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd"
)))]
type PlatformBackend = UnsupportedBackend;

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd"
)))]
#[derive(Default)]
struct UnsupportedBackend;

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd"
)))]
#[async_trait]
impl CredentialStore for UnsupportedBackend {
    fn backend_kind(&self) -> CredentialBackendKind {
        CredentialBackendKind::Unsupported
    }

    fn backend_name(&self) -> &'static str {
        "System Credential Manager"
    }

    async fn probe_status(&self) -> VaultStatus {
        VaultStatus::static_default_for_platform()
    }

    async fn get(
        &self,
        _key: &CredentialKey,
        _opts: &CredentialReadOptions,
    ) -> Result<Option<SecretString>, CredentialError> {
        Err(CredentialError::Unavailable(
            "no native OS credential manager backend for this platform".to_string(),
        ))
    }

    async fn store(
        &self,
        _key: &CredentialKey,
        _secret: &SecretString,
    ) -> Result<(), CredentialError> {
        Err(CredentialError::Unavailable(
            "no native OS credential manager backend for this platform".to_string(),
        ))
    }

    async fn delete(&self, _key: &CredentialKey) -> Result<(), CredentialError> {
        Err(CredentialError::Unavailable(
            "no native OS credential manager backend for this platform".to_string(),
        ))
    }

    async fn has(&self, _key: &CredentialKey) -> Result<bool, CredentialError> {
        Ok(false)
    }
}

/// Cross-platform OS-native [`CredentialStore`] with per-key write-read synchronization.
///
/// Construction performs **zero** disk, IPC, or WinRT I/O.
#[derive(Default)]
pub struct SystemCredentialStore {
    inner: PlatformBackend,
    barrier: WriteBarrier,
}

impl SystemCredentialStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn default_store() -> Arc<dyn CredentialStore> {
        Arc::new(Self::new())
    }
}

#[async_trait]
impl CredentialStore for SystemCredentialStore {
    fn backend_kind(&self) -> CredentialBackendKind {
        self.inner.backend_kind()
    }

    fn backend_name(&self) -> &'static str {
        self.inner.backend_name()
    }

    async fn probe_status(&self) -> VaultStatus {
        self.inner.probe_status().await
    }

    async fn get(
        &self,
        key: &CredentialKey,
        opts: &CredentialReadOptions,
    ) -> Result<Option<SecretString>, CredentialError> {
        self.barrier.wait_for_key(&key.account_key()).await;
        self.inner.get(key, opts).await
    }

    async fn store(
        &self,
        key: &CredentialKey,
        secret: &SecretString,
    ) -> Result<(), CredentialError> {
        let _guard = self.barrier.begin_write(key.account_key()).await;
        self.inner.store(key, secret).await
    }

    async fn delete(&self, key: &CredentialKey) -> Result<(), CredentialError> {
        let _guard = self.barrier.begin_write(key.account_key()).await;
        self.inner.delete(key).await
    }

    async fn has(&self, key: &CredentialKey) -> Result<bool, CredentialError> {
        self.barrier.wait_for_key(&key.account_key()).await;
        self.inner.has(key).await
    }

    fn set_parent_window_handle(&self, raw_hwnd: isize) {
        self.inner.set_parent_window_handle(raw_hwnd);
    }
}

/// Deterministic in-memory [`CredentialStore`] for unit and loopback integration tests.
#[derive(Default)]
pub struct InMemoryCredentialStore {
    entries: Mutex<HashMap<String, SecretString>>,
    force_cancel: AtomicBool,
    force_unavailable: AtomicBool,
    verification_calls: AtomicUsize,
    store_calls: AtomicUsize,
    delete_calls: AtomicUsize,
    get_calls: AtomicUsize,
}

impl InMemoryCredentialStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_force_cancel(&self, cancel: bool) {
        self.force_cancel.store(cancel, Ordering::Release);
    }

    pub fn set_force_unavailable(&self, unavailable: bool) {
        self.force_unavailable.store(unavailable, Ordering::Release);
    }

    pub fn verification_calls(&self) -> usize {
        self.verification_calls.load(Ordering::Acquire)
    }

    pub fn store_calls(&self) -> usize {
        self.store_calls.load(Ordering::Acquire)
    }

    pub fn delete_calls(&self) -> usize {
        self.delete_calls.load(Ordering::Acquire)
    }

    pub fn get_calls(&self) -> usize {
        self.get_calls.load(Ordering::Acquire)
    }

    pub fn insert_sync(&self, key: &CredentialKey, secret: impl Into<SecretString>) {
        self.entries.lock().insert(key.account_key(), secret.into());
    }

    pub fn peek_sync(&self, key: &CredentialKey) -> Option<SecretString> {
        self.entries.lock().get(&key.account_key()).cloned()
    }

    pub fn len(&self) -> usize {
        self.entries.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.lock().is_empty()
    }

    /// Returns all currently stored canonical account keys in deterministic sorted order.
    pub fn all_account_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.entries.lock().keys().cloned().collect();
        keys.sort();
        keys
    }
}

#[async_trait]
impl CredentialStore for InMemoryCredentialStore {
    fn backend_kind(&self) -> CredentialBackendKind {
        CredentialBackendKind::InMemory
    }

    fn backend_name(&self) -> &'static str {
        "In-Memory Test Vault"
    }

    async fn probe_status(&self) -> VaultStatus {
        let available = !self.force_unavailable.load(Ordering::Acquire);
        VaultStatus {
            backend: CredentialBackendKind::InMemory,
            display_name: "In-Memory Test Vault".to_string(),
            detail: if available {
                "Deterministic in-memory vault active for testing.".to_string()
            } else {
                "Simulated unavailable vault.".to_string()
            },
            available,
            user_verification_available: available,
        }
    }

    async fn get(
        &self,
        key: &CredentialKey,
        opts: &CredentialReadOptions,
    ) -> Result<Option<SecretString>, CredentialError> {
        self.get_calls.fetch_add(1, Ordering::AcqRel);
        if self.force_unavailable.load(Ordering::Acquire) {
            return Err(CredentialError::Unavailable("simulated unavailable".into()));
        }
        let existing = self.entries.lock().get(&key.account_key()).cloned();
        if existing.is_none() {
            return Ok(None);
        }
        if opts.require_user_verification {
            self.verification_calls.fetch_add(1, Ordering::AcqRel);
            if self.force_cancel.load(Ordering::Acquire) {
                return Err(CredentialError::UserCanceled);
            }
        }
        Ok(existing)
    }

    async fn store(
        &self,
        key: &CredentialKey,
        secret: &SecretString,
    ) -> Result<(), CredentialError> {
        if self.force_unavailable.load(Ordering::Acquire) {
            return Err(CredentialError::Unavailable("simulated unavailable".into()));
        }
        self.store_calls.fetch_add(1, Ordering::AcqRel);
        self.entries
            .lock()
            .insert(key.account_key(), secret.clone());
        Ok(())
    }

    async fn delete(&self, key: &CredentialKey) -> Result<(), CredentialError> {
        if self.force_unavailable.load(Ordering::Acquire) {
            return Err(CredentialError::Unavailable("simulated unavailable".into()));
        }
        self.delete_calls.fetch_add(1, Ordering::AcqRel);
        self.entries.lock().remove(&key.account_key());
        Ok(())
    }

    async fn has(&self, key: &CredentialKey) -> Result<bool, CredentialError> {
        if self.force_unavailable.load(Ordering::Acquire) {
            return Err(CredentialError::Unavailable("simulated unavailable".into()));
        }
        Ok(self.entries.lock().contains_key(&key.account_key()))
    }
}

/// In-memory zeroizing record exported from or imported into a [`CredentialStore`] for
/// zero-knowledge encrypted cloud/team vault sync.
///
/// Secrets are held exclusively in [`SecretString`] (`Zeroizing<String>`) and NEVER exposed in
/// `Debug` output.
#[derive(Clone, PartialEq, Eq)]
pub struct VaultCredentialRecord {
    pub account_key: String,
    pub kind: CredentialKind,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub key_path: Option<PathBuf>,
    pub secret: SecretString,
}

impl VaultCredentialRecord {
    /// Builds a [`VaultCredentialRecord`] from a canonical [`CredentialKey`] and [`SecretString`].
    pub fn from_key_and_secret(key: &CredentialKey, secret: SecretString) -> Self {
        match key {
            CredentialKey::Password {
                host,
                port,
                username,
            } => Self {
                account_key: key.account_key(),
                kind: CredentialKind::Password,
                host: Some(host.clone()),
                port: Some(*port),
                username: Some(username.clone()),
                key_path: None,
                secret,
            },
            CredentialKey::KeyPassphrase { key_path } => Self {
                account_key: key.account_key(),
                kind: CredentialKind::KeyPassphrase,
                host: None,
                port: None,
                username: None,
                key_path: Some(key_path.clone()),
                secret,
            },
            CredentialKey::ProxyPassword {
                proxy_host,
                proxy_port,
                username,
            } => Self {
                account_key: key.account_key(),
                kind: CredentialKind::ProxyPassword,
                host: Some(proxy_host.clone()),
                port: Some(*proxy_port),
                username: Some(username.clone()),
                key_path: None,
                secret,
            },
        }
    }

    /// Reconstructs the normalized [`CredentialKey`] for importing back into a [`CredentialStore`].
    pub fn to_credential_key(&self) -> Option<CredentialKey> {
        match self.kind {
            CredentialKind::Password => {
                let host = self.host.as_deref()?.trim();
                let username = self.username.as_deref()?.trim();
                if host.is_empty() || username.is_empty() {
                    return None;
                }
                Some(CredentialKey::password(
                    host,
                    self.port.unwrap_or(22),
                    username,
                ))
            }
            CredentialKind::KeyPassphrase => {
                let path = self.key_path.as_deref()?;
                if path.as_os_str().is_empty() {
                    return None;
                }
                Some(CredentialKey::key_passphrase(path))
            }
            CredentialKind::ProxyPassword => {
                let host = self.host.as_deref()?.trim();
                let username = self.username.as_deref()?.trim();
                let port = self.port?;
                if host.is_empty() || username.is_empty() || port == 0 {
                    return None;
                }
                Some(CredentialKey::proxy_password(host, port, username))
            }
        }
    }
}

impl fmt::Debug for VaultCredentialRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultCredentialRecord")
            .field("account_key", &self.account_key)
            .field("kind", &self.kind)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("key_path", &self.key_path)
            .field("secret", &"[REDACTED]")
            .finish()
    }
}

/// Options governing in-memory credential export for encrypted vault sync.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VaultExportOptions {
    /// Whether to request OS user verification (e.g. Windows Hello) when reading secrets.
    pub require_user_verification: bool,
    /// Skip keys that are not currently stored in the OS vault without erroring.
    pub skip_missing: bool,
}

impl Default for VaultExportOptions {
    fn default() -> Self {
        Self {
            require_user_verification: true,
            skip_missing: true,
        }
    }
}

/// Summary returned by [`import_vault_credentials`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VaultImportReport {
    pub imported: usize,
    pub skipped_existing: usize,
    pub failed: Vec<(String, String)>,
}

/// Exports existing credentials for `keys` directly from `store` into zeroizing memory buffers.
///
/// Checks `store.has(key)` first so absent keys never trigger OS biometric/Windows Hello prompts.
/// Secrets are NEVER written to disk by this helper.
pub async fn export_vault_credentials(
    store: &dyn CredentialStore,
    keys: &[CredentialKey],
    opts: &VaultExportOptions,
) -> Result<Vec<VaultCredentialRecord>, CredentialError> {
    let mut seen = HashSet::with_capacity(keys.len());
    let mut exported = Vec::new();
    for key in keys {
        let acct = key.account_key();
        if !seen.insert(acct) {
            continue;
        }
        if !store.has(key).await? {
            if opts.skip_missing {
                continue;
            }
            return Err(CredentialError::Backend(format!(
                "credential not found for {}",
                key.display_label()
            )));
        }
        let read_opts = CredentialReadOptions::for_key(key, opts.require_user_verification);
        if let Some(secret) = store.get(key, &read_opts).await? {
            exported.push(VaultCredentialRecord::from_key_and_secret(key, secret));
        }
    }
    Ok(exported)
}

/// Imports decrypted [`VaultCredentialRecord`]s directly into `store` in memory without staging
/// any plaintext files on disk.
pub async fn import_vault_credentials(
    store: &dyn CredentialStore,
    records: &[VaultCredentialRecord],
    overwrite_existing: bool,
) -> Result<VaultImportReport, CredentialError> {
    let mut report = VaultImportReport::default();
    for rec in records {
        let Some(key) = rec.to_credential_key() else {
            report.failed.push((
                rec.account_key.clone(),
                "incomplete credential key metadata".to_string(),
            ));
            continue;
        };
        if !overwrite_existing && store.has(&key).await? {
            report.skipped_existing += 1;
            continue;
        }
        match store.store(&key, &rec.secret).await {
            Ok(()) => report.imported += 1,
            Err(err) => report
                .failed
                .push((rec.account_key.clone(), err.to_string())),
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[cfg(target_os = "windows")]
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn credential_key_normalizes_hosts_ports_and_paths() {
        let pw_a = CredentialKey::password("  PROD.Example.COM ", 22, " deploy ");
        let pw_b = CredentialKey::password("prod.example.com", 0, "deploy");
        let pw_port = CredentialKey::password("prod.example.com", 2222, "deploy");
        assert_eq!(pw_a, pw_b);
        assert_eq!(pw_a.account_key(), "password:deploy@prod.example.com:22");
        assert_ne!(pw_a.account_key(), pw_port.account_key());
        assert_eq!(
            pw_a.display_label(),
            "Pawsh SSH Password (deploy@prod.example.com)"
        );
        assert_eq!(
            pw_port.display_label(),
            "Pawsh SSH Password (deploy@prod.example.com:2222)"
        );

        let key = CredentialKey::key_passphrase(Path::new("/tmp/id_ed25519_test"));
        assert_eq!(key.kind(), CredentialKind::KeyPassphrase);
        assert_eq!(key.kind_str(), "passphrase");
        assert!(key.account_key().starts_with("passphrase:"));
        assert_ne!(key.account_key(), pw_a.account_key());
        assert_eq!(key.username_hint(), "id_ed25519_test");
        assert_eq!(
            key.display_label(),
            "Pawsh SSH Key Passphrase (id_ed25519_test)"
        );
    }

    #[test]
    fn secret_string_redacts_debug_output() {
        let secret = SecretString::new("super-secret-value-123");
        let dbg = format!("{secret:?}");
        assert!(!dbg.contains("super-secret"));
        assert!(dbg.contains("REDACTED"));
        assert_eq!(secret.expose(), "super-secret-value-123");
        assert_eq!(secret.len(), "super-secret-value-123".len());
        assert!(!secret.is_empty());
    }

    #[tokio::test]
    async fn in_memory_store_crud_and_verification_semantics() {
        let store = InMemoryCredentialStore::new();
        let key = CredentialKey::password("box.local", 22, "ops");
        let opts = CredentialReadOptions::for_key(&key, true);

        assert!(!store.has(&key).await.unwrap());
        assert_eq!(store.get(&key, &opts).await.unwrap(), None);
        // No verification prompt should fire when key does not exist.
        assert_eq!(store.verification_calls(), 0);

        store
            .store(&key, &SecretString::new("hunter2"))
            .await
            .unwrap();
        assert!(store.has(&key).await.unwrap());
        // `has()` is metadata-only and never prompts.
        assert_eq!(store.verification_calls(), 0);

        let got = store.get(&key, &opts).await.unwrap().unwrap();
        assert_eq!(got.expose(), "hunter2");
        assert_eq!(store.verification_calls(), 1);

        // Simulated cancel fails closed.
        store.set_force_cancel(true);
        assert_eq!(
            store.get(&key, &opts).await,
            Err(CredentialError::UserCanceled)
        );
        // Reading without verification still works when explicitly disabled.
        let no_verify = CredentialReadOptions::for_key(&key, false);
        assert_eq!(
            store.get(&key, &no_verify).await.unwrap().unwrap().expose(),
            "hunter2"
        );

        // Simulated unavailable.
        store.set_force_unavailable(true);
        assert!(matches!(
            store.store(&key, &SecretString::new("x")).await,
            Err(CredentialError::Unavailable(_))
        ));
        store.set_force_unavailable(false);

        store.delete(&key).await.unwrap();
        assert!(!store.has(&key).await.unwrap());
        // Idempotent delete.
        store.delete(&key).await.unwrap();
    }

    #[tokio::test]
    async fn write_barrier_blocks_same_key_only() {
        let barrier = Arc::new(WriteBarrier::default());
        let guard = barrier.begin_write("k1".to_string()).await;

        let b_other = Arc::clone(&barrier);
        tokio::time::timeout(Duration::from_millis(200), b_other.wait_for_key("k2"))
            .await
            .expect("unrelated key must not block");

        let b_same = Arc::clone(&barrier);
        let waiter = tokio::spawn(async move {
            b_same.wait_for_key("k1").await;
        });

        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!waiter.is_finished(), "same key read must wait for write");

        drop(guard);
        tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("waiter must resume once write finishes")
            .unwrap();
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn windows_credential_manager_roundtrip_and_probe_smoke() {
        // Ensure cleanup runs even if an assertion fails.
        struct CleanupGuard(CredentialKey);
        impl Drop for CleanupGuard {
            fn drop(&mut self) {
                let _ = windows::delete_credential_sync(&self.0);
            }
        }
        let store = SystemCredentialStore::new();
        let status = store.probe_status().await;
        assert!(status.available);
        assert_ne!(status.display_name, "");

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let key = CredentialKey::password(
            &format!("pawsh-test-{}-{nanos}.invalid", std::process::id()),
            2222,
            "pawsh-unit-test",
        );
        let secret = SecretString::new("dpapi-roundtrip-secret-✓");
        let read_opts = CredentialReadOptions::for_key(&key, false);

        let _cleanup = CleanupGuard(key.clone());

        assert!(!store.has(&key).await.unwrap());
        assert_eq!(store.get(&key, &read_opts).await.unwrap(), None);

        store.store(&key, &secret).await.unwrap();
        assert!(store.has(&key).await.unwrap());

        let loaded = store
            .get(&key, &read_opts)
            .await
            .unwrap()
            .expect("stored credential should be readable");
        assert_eq!(loaded.expose(), secret.expose());

        // Overwrite with updated secret.
        let updated = SecretString::new("dpapi-updated-secret");
        store.store(&key, &updated).await.unwrap();
        let loaded_updated = store.get(&key, &read_opts).await.unwrap().unwrap();
        assert_eq!(loaded_updated.expose(), updated.expose());

        store.delete(&key).await.unwrap();
        assert!(!store.has(&key).await.unwrap());
        // Idempotent delete.
        store.delete(&key).await.unwrap();
    }

    #[tokio::test]
    async fn vault_export_and_import_roundtrip_deduplicates_skips_missing_and_redacts_debug() {
        let src = InMemoryCredentialStore::new();
        let k_pw = CredentialKey::password("prod.example.com", 22, "deploy");
        let k_pass = CredentialKey::key_passphrase(Path::new("/tmp/pawsh-vault-id_ed25519"));
        let k_proxy = CredentialKey::proxy_password("proxy.corp.local", 8080, "svc");
        let k_missing = CredentialKey::password("missing.example.com", 22, "nobody");

        src.store(&k_pw, &SecretString::new("s3cr3t-pw"))
            .await
            .unwrap();
        src.store(&k_pass, &SecretString::new("key-passphrase-42"))
            .await
            .unwrap();
        src.store(&k_proxy, &SecretString::new("proxy-secret-99"))
            .await
            .unwrap();

        let keys = vec![
            k_pw.clone(),
            k_pw.clone(), // duplicate should be exported only once
            k_pass.clone(),
            k_proxy.clone(),
            k_missing.clone(), // absent key must not trigger verification
        ];

        let records = export_vault_credentials(
            &src,
            &keys,
            &VaultExportOptions {
                require_user_verification: true,
                skip_missing: true,
            },
        )
        .await
        .expect("export vault credentials");

        assert_eq!(records.len(), 3);
        assert_eq!(src.verification_calls(), 3);
        for rec in &records {
            let dbg = format!("{rec:?}");
            assert!(!dbg.contains("s3cr3t-pw"));
            assert!(!dbg.contains("key-passphrase-42"));
            assert!(!dbg.contains("proxy-secret-99"));
            assert!(dbg.contains("[REDACTED]"));
        }

        // Import into destination store with one pre-existing credential.
        let dst = InMemoryCredentialStore::new();
        dst.store(&k_pw, &SecretString::new("local-existing"))
            .await
            .unwrap();

        let preserve_report = import_vault_credentials(&dst, &records, false)
            .await
            .expect("import preserving existing");
        assert_eq!(preserve_report.imported, 2);
        assert_eq!(preserve_report.skipped_existing, 1);
        assert_eq!(preserve_report.failed.len(), 0);
        assert_eq!(dst.peek_sync(&k_pw).unwrap().expose(), "local-existing");
        assert_eq!(dst.peek_sync(&k_proxy).unwrap().expose(), "proxy-secret-99");

        let overwrite_report = import_vault_credentials(&dst, &records, true)
            .await
            .expect("import overwriting existing");
        assert_eq!(overwrite_report.imported, 3);
        assert_eq!(overwrite_report.skipped_existing, 0);
        assert_eq!(dst.peek_sync(&k_pw).unwrap().expose(), "s3cr3t-pw");
        assert_eq!(dst.all_account_keys().len(), 3);
    }
}
