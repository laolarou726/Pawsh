//! SSH authentication flow supporting:
//! - Multi-agent discovery (Unix `SSH_AUTH_SOCK`, Windows OpenSSH named pipe, Pageant, 1Password, custom `IdentityAgent`)
//! - YubiKey / FIDO2 hardware security keys (`sk-ssh-ed25519@openssh.com`, `sk-ecdsa-sha2-nistp256@openssh.com`)
//!   via agent AND direct `HardwareKeySigner` + `Fido2Provider`
//! - Encrypted/unencrypted private keys with OS credential vault auto-unlock
//! - Password, keyboard-interactive (2FA), and partial-success multi-factor chains
//! - Zeroized in-session credential cache (`SessionAuthCache`) enabling silent reconnects without re-prompting.

use crate::agent::{
    AgentDiscovery, Fido2Provider, HardwareKeySigner, SecurityKeyHandle, connect_agent_client,
    fido2::is_security_key_algorithm,
};
use crate::credentials::{
    CredentialError, CredentialKey, CredentialPolicy, CredentialReadOptions, CredentialStore,
    SecretString,
};
use crate::known_hosts::KnownHostsStore;
use crate::prompts::SshPromptBroker;
use crate::transport::gssapi::{GssapiProvider, UnsupportedGssapiProvider};
use crate::transport::handler::PawshClientHandler;
use crate::types::{
    AuthPromptKind, SshAuthMethod, SshPluginEvent, SshProfile, SshSessionWarning,
    SshSessionWarningKind,
};
use pawsh_core::{SessionControlEvent, SessionId, SessionNotice, TransportError};
use russh::client::{AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{Certificate, HashAlg, PrivateKey, PrivateKeyWithHashAlg};
use russh::{MethodKind, MethodSet};
use ssh_key::certificate::CertType;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Maximum interactive password / passphrase retry attempts per authentication phase.
const MAX_INTERACTIVE_AUTH_ATTEMPTS: usize = 3;

/// Maximum recursive partial-success multi-factor authentication steps.
const MAX_PARTIAL_AUTH_DEPTH: usize = 4;

/// Zeroized in-memory authentication cache scoped strictly to a single live [`crate::SshTransport`].
///
/// Populated only after an initial successful authentication so seamless post-sleep/network-change
/// reconnects complete silently without re-triggering OS biometric or password dialogs.
/// Automatically zeroized on drop when the session closes.
#[derive(Default)]
pub(crate) struct SessionAuthCache {
    passwords: HashMap<String, SecretString>,
    passphrases: HashMap<PathBuf, SecretString>,
    proxy_passwords: HashMap<String, SecretString>,
}

impl SessionAuthCache {
    fn password_key(profile: &SshProfile) -> String {
        format!(
            "{}@{}:{}",
            profile.username,
            profile.host.to_ascii_lowercase(),
            profile.port
        )
    }

    fn proxy_password_key(proxy: &crate::types::ProxyConfig) -> String {
        format!(
            "{}@{}:{}",
            proxy.username.as_deref().unwrap_or_default(),
            proxy.host.to_ascii_lowercase(),
            proxy.port
        )
    }

    pub(crate) fn get_password(&self, profile: &SshProfile) -> Option<&SecretString> {
        self.passwords.get(&Self::password_key(profile))
    }

    pub(crate) fn set_password(&mut self, profile: &SshProfile, secret: SecretString) {
        self.passwords.insert(Self::password_key(profile), secret);
    }

    pub(crate) fn get_passphrase(&self, key_path: &Path) -> Option<&SecretString> {
        self.passphrases.get(key_path)
    }

    pub(crate) fn set_passphrase(&mut self, key_path: PathBuf, secret: SecretString) {
        self.passphrases.insert(key_path, secret);
    }

    pub(crate) fn get_proxy_password(
        &self,
        proxy: &crate::types::ProxyConfig,
    ) -> Option<&SecretString> {
        self.proxy_passwords.get(&Self::proxy_password_key(proxy))
    }

    pub(crate) fn set_proxy_password(
        &mut self,
        proxy: &crate::types::ProxyConfig,
        secret: SecretString,
    ) {
        self.proxy_passwords
            .insert(Self::proxy_password_key(proxy), secret);
    }

    pub(crate) fn clear(&mut self) {
        self.passwords.clear();
        self.passphrases.clear();
        self.proxy_passwords.clear();
    }
}

/// Cached lazy query for `Handle::best_supported_rsa_hash`.
struct RsaHashCache {
    fetched: bool,
    hash_alg: Option<HashAlg>,
}

impl RsaHashCache {
    fn new() -> Self {
        Self {
            fetched: false,
            hash_alg: None,
        }
    }

    async fn get(&mut self, handle: &Handle<PawshClientHandler>) -> Option<HashAlg> {
        if !self.fetched {
            self.fetched = true;
            self.hash_alg = match handle.best_supported_rsa_hash().await {
                Ok(Some(alg)) => alg,
                Ok(None) | Err(_) => Some(HashAlg::Sha256),
            };
        }
        self.hash_alg
    }
}

enum AuthAttemptOutcome {
    Authenticated,
    PartialSuccess(MethodSet),
    Failed(Option<MethodSet>),
}

#[allow(
    clippy::too_many_arguments,
    reason = "top-level SSH authentication orchestrates profile, credential store, prompts, FIDO2, and auth cache"
)]
pub(crate) async fn authenticate_handle(
    handle: &mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &SshProfile,
    credential_store: &Arc<dyn CredentialStore>,
    credential_policy: CredentialPolicy,
    prompts: &Arc<SshPromptBroker>,
    fido2_provider: &Arc<dyn Fido2Provider>,
    auth_cache: &mut SessionAuthCache,
    silent_mode: bool,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
) -> Result<(), TransportError> {
    let mut rsa_cache = RsaHashCache::new();

    match &profile.auth {
        SshAuthMethod::Agent => {
            match try_agents_auth(handle, session_id, profile, &mut rsa_cache, control_tx).await? {
                AuthAttemptOutcome::Authenticated => Ok(()),
                AuthAttemptOutcome::PartialSuccess(remaining) => {
                    complete_partial_auth(
                        handle,
                        session_id,
                        profile,
                        credential_store,
                        credential_policy,
                        prompts,
                        auth_cache,
                        silent_mode,
                        control_tx,
                        &remaining,
                        0,
                    )
                    .await
                }
                AuthAttemptOutcome::Failed(_) => Err(TransportError::AuthFailed(
                    "SSH agent authentication failed or no matching keys in agent".to_string(),
                )),
            }
        }
        SshAuthMethod::PrivateKey {
            path,
            passphrase_protected,
        } => {
            let expanded =
                pawsh_core::fs::expand_tilde_with_home(path, dirs::home_dir().as_deref());
            let key = load_private_key_with_prompt(
                &expanded,
                *passphrase_protected,
                true,
                session_id,
                profile,
                credential_store,
                credential_policy,
                prompts,
                auth_cache,
                silent_mode,
                control_tx,
            )
            .await?
            .ok_or_else(|| {
                TransportError::AuthFailed(format!(
                    "private key authentication cancelled for {}",
                    expanded.display()
                ))
            })?;

            match authenticate_with_loaded_key(
                handle,
                session_id,
                profile,
                &expanded,
                key,
                fido2_provider,
                &mut rsa_cache,
                control_tx,
            )
            .await?
            {
                AuthAttemptOutcome::Authenticated => Ok(()),
                AuthAttemptOutcome::PartialSuccess(remaining) => {
                    complete_partial_auth(
                        handle,
                        session_id,
                        profile,
                        credential_store,
                        credential_policy,
                        prompts,
                        auth_cache,
                        silent_mode,
                        control_tx,
                        &remaining,
                        0,
                    )
                    .await
                }
                AuthAttemptOutcome::Failed(_) => Err(TransportError::AuthFailed(format!(
                    "server rejected private key {}",
                    expanded.display()
                ))),
            }
        }
        SshAuthMethod::HardwareKey { key_path, resident } => {
            // 1. If resident or no key path given, try SSH agents first (filters/prefers sk-* keys too).
            if *resident || key_path.is_none() {
                match try_agents_auth(handle, session_id, profile, &mut rsa_cache, control_tx).await
                {
                    Ok(AuthAttemptOutcome::Authenticated) => return Ok(()),
                    Ok(AuthAttemptOutcome::PartialSuccess(rem)) => {
                        return complete_partial_auth(
                            handle,
                            session_id,
                            profile,
                            credential_store,
                            credential_policy,
                            prompts,
                            auth_cache,
                            silent_mode,
                            control_tx,
                            &rem,
                            0,
                        )
                        .await;
                    }
                    Ok(AuthAttemptOutcome::Failed(_)) | Err(_) => {}
                }
            }

            // 2. Try explicit or default `id_ed25519_sk` / `id_ecdsa_sk` key-handle files directly via Fido2Provider.
            let mut sk_paths = Vec::new();
            if let Some(p) = key_path {
                sk_paths.push(pawsh_core::fs::expand_tilde_with_home(
                    p,
                    dirs::home_dir().as_deref(),
                ));
            } else if let Some(home) = dirs::home_dir() {
                let ssh_dir = home.join(".ssh");
                sk_paths.push(ssh_dir.join("id_ed25519_sk"));
                sk_paths.push(ssh_dir.join("id_ecdsa_sk"));
            }

            let mut last_err: Option<TransportError> = None;
            for p in sk_paths {
                if !p.is_file() {
                    continue;
                }
                let key = match load_private_key_with_prompt(
                    &p,
                    false,
                    true,
                    session_id,
                    profile,
                    credential_store,
                    credential_policy,
                    prompts,
                    auth_cache,
                    silent_mode,
                    control_tx,
                )
                .await
                {
                    Ok(Some(k)) => k,
                    Ok(None) => continue,
                    Err(e) => {
                        last_err = Some(e);
                        continue;
                    }
                };
                match authenticate_with_loaded_key(
                    handle,
                    session_id,
                    profile,
                    &p,
                    key,
                    fido2_provider,
                    &mut rsa_cache,
                    control_tx,
                )
                .await
                {
                    Ok(AuthAttemptOutcome::Authenticated) => return Ok(()),
                    Ok(AuthAttemptOutcome::PartialSuccess(rem)) => {
                        return complete_partial_auth(
                            handle,
                            session_id,
                            profile,
                            credential_store,
                            credential_policy,
                            prompts,
                            auth_cache,
                            silent_mode,
                            control_tx,
                            &rem,
                            0,
                        )
                        .await;
                    }
                    Ok(AuthAttemptOutcome::Failed(_)) => {}
                    Err(e) => last_err = Some(e),
                }
            }

            Err(last_err.unwrap_or_else(|| {
                TransportError::AuthFailed(
                    "hardware security key (FIDO2/YubiKey) authentication failed".to_string(),
                )
            }))
        }
        SshAuthMethod::Password => {
            authenticate_password_or_kbi(
                handle,
                session_id,
                profile,
                credential_store,
                credential_policy,
                prompts,
                auth_cache,
                silent_mode,
                control_tx,
                true,
                true,
                0,
            )
            .await
        }
        SshAuthMethod::KeyboardInteractive => {
            authenticate_keyboard_interactive(
                handle,
                session_id,
                profile,
                credential_store,
                credential_policy,
                prompts,
                auth_cache,
                silent_mode,
                control_tx,
                0,
                false,
            )
            .await
        }
        SshAuthMethod::Auto => {
            if profile.gssapi_authentication {
                let gssapi = UnsupportedGssapiProvider;
                if let Err(err) =
                    gssapi.init_context(&profile.host, profile.gssapi_delegate_credentials)
                {
                    tracing::debug!(
                        host = %profile.host,
                        %err,
                        "GSSAPIAuthentication enabled on profile but unavailable in pure-Rust build; continuing with agent/key/password auth"
                    );
                }
            }
            let mut remaining: Option<MethodSet> = None;

            // 1. Try all discovered SSH Agents (System / 1Password / Pageant / IdentityAgent).
            match try_agents_auth(handle, session_id, profile, &mut rsa_cache, control_tx).await {
                Ok(AuthAttemptOutcome::Authenticated) => {
                    tracing::info!(%session_id, host = %profile.host, method = "agent", "SSH authentication succeeded");
                    return Ok(());
                }
                Ok(AuthAttemptOutcome::PartialSuccess(rem)) => {
                    return complete_partial_auth(
                        handle,
                        session_id,
                        profile,
                        credential_store,
                        credential_policy,
                        prompts,
                        auth_cache,
                        silent_mode,
                        control_tx,
                        &rem,
                        0,
                    )
                    .await;
                }
                Ok(AuthAttemptOutcome::Failed(rem)) => {
                    if let Some(r) = rem {
                        remaining = Some(r);
                    }
                }
                Err(err) => {
                    tracing::debug!(?err, "SSH agent auth attempt skipped");
                }
            }

            // 2. Try configured IdentityFile(s) and default private keys (including `*_sk` FIDO2 keys) in ~/.ssh/.
            if method_allowed(remaining.as_ref(), MethodKind::PublicKey) {
                for key_path in candidate_key_paths(profile) {
                    if !key_path.is_file() {
                        continue;
                    }
                    let maybe_key = match load_private_key_with_prompt(
                        &key_path,
                        false,
                        false,
                        session_id,
                        profile,
                        credential_store,
                        credential_policy,
                        prompts,
                        auth_cache,
                        silent_mode,
                        control_tx,
                    )
                    .await
                    {
                        Ok(k) => k,
                        Err(TransportError::Closed) => return Err(TransportError::Closed),
                        Err(err) => {
                            tracing::debug!(path = %key_path.display(), ?err, "skipping unreadable key");
                            continue;
                        }
                    };
                    let Some(key) = maybe_key else {
                        continue;
                    };
                    match authenticate_with_loaded_key(
                        handle,
                        session_id,
                        profile,
                        &key_path,
                        key,
                        fido2_provider,
                        &mut rsa_cache,
                        control_tx,
                    )
                    .await
                    {
                        Ok(AuthAttemptOutcome::Authenticated) => {
                            tracing::info!(%session_id, host = %profile.host, method = "publickey", "SSH authentication succeeded");
                            return Ok(());
                        }
                        Ok(AuthAttemptOutcome::PartialSuccess(rem)) => {
                            return complete_partial_auth(
                                handle,
                                session_id,
                                profile,
                                credential_store,
                                credential_policy,
                                prompts,
                                auth_cache,
                                silent_mode,
                                control_tx,
                                &rem,
                                0,
                            )
                            .await;
                        }
                        Ok(AuthAttemptOutcome::Failed(rem)) => {
                            if let Some(r) = rem {
                                remaining = Some(r);
                                if !method_allowed(remaining.as_ref(), MethodKind::PublicKey) {
                                    break;
                                }
                            }
                        }
                        Err(err) => {
                            tracing::debug!(path = %key_path.display(), ?err, "publickey attempt failed; trying next");
                        }
                    }
                }
            }

            // 3. Fallback to interactive Password / Keyboard-Interactive.
            let allow_password = method_allowed(remaining.as_ref(), MethodKind::Password);
            let allow_kbi = method_allowed(remaining.as_ref(), MethodKind::KeyboardInteractive);
            if !allow_password && !allow_kbi {
                tracing::warn!(
                    %session_id,
                    host = %profile.host,
                    user = %profile.username,
                    "SSH authentication failed: no supported authentication methods remaining"
                );
                return Err(TransportError::AuthFailed(format!(
                    "no supported authentication methods remaining for {}@{}",
                    profile.username, profile.host
                )));
            }
            authenticate_password_or_kbi(
                handle,
                session_id,
                profile,
                credential_store,
                credential_policy,
                prompts,
                auth_cache,
                silent_mode,
                control_tx,
                allow_password,
                allow_kbi,
                0,
            )
            .await
        }
    }
}

fn method_allowed(remaining: Option<&MethodSet>, kind: MethodKind) -> bool {
    match remaining {
        None => true,
        Some(set) => set.is_empty() || set.contains(&kind),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "recursive multi-factor partial authentication threads full session auth state and remaining methods"
)]
fn complete_partial_auth<'a>(
    handle: &'a mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &'a SshProfile,
    credential_store: &'a Arc<dyn CredentialStore>,
    credential_policy: CredentialPolicy,
    prompts: &'a Arc<SshPromptBroker>,
    auth_cache: &'a mut SessionAuthCache,
    silent_mode: bool,
    control_tx: &'a mpsc::UnboundedSender<SessionControlEvent>,
    remaining: &'a MethodSet,
    depth: usize,
) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'a>> {
    Box::pin(async move {
        if depth >= MAX_PARTIAL_AUTH_DEPTH {
            return Err(TransportError::AuthFailed(
                "exceeded maximum multi-factor authentication steps".to_string(),
            ));
        }
        let allow_kbi = remaining.contains(&MethodKind::KeyboardInteractive);
        let allow_password = remaining.contains(&MethodKind::Password);
        if allow_kbi {
            authenticate_keyboard_interactive(
                handle,
                session_id,
                profile,
                credential_store,
                credential_policy,
                prompts,
                auth_cache,
                silent_mode,
                control_tx,
                depth + 1,
                false,
            )
            .await
        } else if allow_password {
            authenticate_password_or_kbi(
                handle,
                session_id,
                profile,
                credential_store,
                credential_policy,
                prompts,
                auth_cache,
                silent_mode,
                control_tx,
                true,
                false,
                depth + 1,
            )
            .await
        } else {
            Err(TransportError::AuthFailed(
                "server requires an additional unsupported authentication method".to_string(),
            ))
        }
    })
}

/// Discovers and loads an OpenSSH user [`Certificate`] matching `key` from explicit
/// `CertificateFile` paths or OpenSSH's default `<key_path>-cert.pub` companion file.
pub(crate) fn load_matching_user_certificate(
    key_path: &Path,
    key: &PrivateKey,
    explicit_cert_files: &[PathBuf],
) -> Option<Certificate> {
    let home = dirs::home_dir();
    let expected_pubkey = key.public_key().key_data();
    let mut candidates: Vec<PathBuf> = Vec::with_capacity(explicit_cert_files.len() + 1);
    for cert_path in explicit_cert_files {
        candidates.push(pawsh_core::fs::expand_tilde_with_home(
            cert_path,
            home.as_deref(),
        ));
    }
    candidates.push(crate::key_manager::certificate_path_for(key_path));

    for path in candidates {
        if !path.is_file() {
            continue;
        }
        let Ok(contents) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(cert) = Certificate::from_openssh(contents.trim()) else {
            tracing::debug!(path = %path.display(), "skipping unparseable OpenSSH certificate file");
            continue;
        };
        if cert.cert_type() != CertType::User {
            tracing::debug!(
                path = %path.display(),
                "skipping non-user OpenSSH certificate during user authentication"
            );
            continue;
        }
        if cert.public_key() == expected_pubkey {
            return Some(cert);
        }
    }
    None
}

#[allow(
    clippy::too_many_arguments,
    reason = "key authentication coordinates loaded key, optional certificate, FIDO2 provider, RSA cache, and events"
)]
async fn authenticate_with_loaded_key(
    handle: &mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &SshProfile,
    key_path: &Path,
    key: PrivateKey,
    fido2_provider: &Arc<dyn Fido2Provider>,
    rsa_cache: &mut RsaHashCache,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
) -> Result<AuthAttemptOutcome, TransportError> {
    let matching_cert = load_matching_user_certificate(key_path, &key, &profile.certificate_files);

    if let Some(sk_handle) = SecurityKeyHandle::from_private_key(&key) {
        let pubkey = sk_handle.public_key.clone();
        let mut signer = HardwareKeySigner::new(
            Arc::clone(fido2_provider),
            sk_handle,
            session_id,
            profile.host.clone(),
            None,
            None,
            control_tx.clone(),
        );
        if let Some(cert) = matching_cert {
            let cert_res = handle
                .authenticate_certificate_with(&profile.username, cert, None, &mut signer)
                .await
                .map_err(|err| {
                    TransportError::AuthFailed(format!(
                        "FIDO2 hardware key certificate auth error: {err}"
                    ))
                })?;
            match map_auth_result(cert_res) {
                outcome @ (AuthAttemptOutcome::Authenticated
                | AuthAttemptOutcome::PartialSuccess(_)) => return Ok(outcome),
                AuthAttemptOutcome::Failed(ref rem)
                    if !method_allowed(rem.as_ref(), MethodKind::PublicKey) =>
                {
                    return Ok(AuthAttemptOutcome::Failed(rem.clone()));
                }
                AuthAttemptOutcome::Failed(_) => {}
            }
        }
        let res = handle
            .authenticate_publickey_with(&profile.username, pubkey, None, &mut signer)
            .await
            .map_err(|err| {
                TransportError::AuthFailed(format!("FIDO2 hardware key auth error: {err}"))
            })?;
        return Ok(map_auth_result(res));
    }

    let hash_alg = if key.algorithm().is_rsa() {
        rsa_cache.get(handle).await
    } else {
        None
    };
    let key_arc = Arc::new(key);

    if let Some(cert) = matching_cert {
        let key_with_hash = PrivateKeyWithHashAlg::new(Arc::clone(&key_arc), hash_alg);
        let cert_res = handle
            .authenticate_openssh_cert(&profile.username, key_with_hash, cert)
            .await
            .map_err(|err| {
                TransportError::AuthFailed(format!("OpenSSH certificate auth error: {err}"))
            })?;
        match map_auth_result(cert_res) {
            outcome @ (AuthAttemptOutcome::Authenticated
            | AuthAttemptOutcome::PartialSuccess(_)) => return Ok(outcome),
            AuthAttemptOutcome::Failed(ref rem)
                if !method_allowed(rem.as_ref(), MethodKind::PublicKey) =>
            {
                return Ok(AuthAttemptOutcome::Failed(rem.clone()));
            }
            AuthAttemptOutcome::Failed(_) => {
                tracing::debug!(
                    path = %key_path.display(),
                    "OpenSSH certificate rejected; falling back to bare public key"
                );
            }
        }
    }

    let key_with_hash = PrivateKeyWithHashAlg::new(key_arc, hash_alg);
    let res = handle
        .authenticate_publickey(&profile.username, key_with_hash)
        .await
        .map_err(|err| TransportError::AuthFailed(format!("publickey auth error: {err}")))?;

    Ok(map_auth_result(res))
}

fn map_auth_result(res: AuthResult) -> AuthAttemptOutcome {
    match res {
        AuthResult::Success => AuthAttemptOutcome::Authenticated,
        AuthResult::Failure {
            remaining_methods,
            partial_success: true,
        } => AuthAttemptOutcome::PartialSuccess(remaining_methods),
        AuthResult::Failure {
            remaining_methods,
            partial_success: false,
        } => AuthAttemptOutcome::Failed(Some(remaining_methods)),
    }
}

pub(crate) async fn store_credential_with_warning(
    session_id: SessionId,
    host: &str,
    credential_store: &Arc<dyn CredentialStore>,
    key: &CredentialKey,
    secret: &SecretString,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
) {
    if let Err(err) = credential_store.store(key, secret).await {
        let backend = credential_store.backend_name().to_string();
        let detail = err.to_string();
        tracing::warn!(
            %session_id,
            %host,
            %backend,
            %detail,
            "failed to save SSH credential to OS store"
        );
        let warning = SshSessionWarning {
            session_id,
            host: host.to_string(),
            kind: SshSessionWarningKind::CredentialSaveFailed { backend, detail },
        };
        let msg = warning.localized_message(pawsh_core::current_locale());
        let _ = control_tx.send(SessionControlEvent::PluginEvent(
            SshPluginEvent::SessionWarning(warning).into_plugin_event(session_id),
        ));
        let _ = control_tx.send(SessionControlEvent::Notice(SessionNotice::warning(
            msg, 6_500,
        )));
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "private key decryption coordinates OS vault lookup, session cache, interactive prompt broker, and policy"
)]
async fn load_private_key_with_prompt(
    path: &Path,
    prompt_immediately: bool,
    fail_on_cancel: bool,
    session_id: SessionId,
    profile: &SshProfile,
    credential_store: &Arc<dyn CredentialStore>,
    credential_policy: CredentialPolicy,
    prompts: &Arc<SshPromptBroker>,
    auth_cache: &mut SessionAuthCache,
    silent_mode: bool,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
) -> Result<Option<PrivateKey>, TransportError> {
    if !prompt_immediately {
        match russh::keys::load_secret_key(path, None) {
            Ok(key) => return Ok(Some(key)),
            Err(russh::keys::Error::KeyIsEncrypted) => {}
            Err(err) => {
                return Err(TransportError::AuthFailed(format!(
                    "failed to load private key {}: {err}",
                    path.display()
                )));
            }
        }
    }

    // 0. Check in-session zeroized passphrase cache first (enables zero-prompt silent reconnect!).
    if let Some(cached) = auth_cache.get_passphrase(path)
        && let Ok(key) = russh::keys::load_secret_key(path, Some(cached.expose()))
    {
        return Ok(Some(key));
    }

    let cred_key = CredentialKey::key_passphrase(path);
    let mut status_hint: Option<String> = None;

    if credential_policy.enabled {
        // During silent reconnect, avoid triggering interactive OS biometric prompts unless needed.
        let read_opts = CredentialReadOptions::for_key(
            &cred_key,
            credential_policy.require_os_verification && !silent_mode,
        );
        match credential_store.get(&cred_key, &read_opts).await {
            Ok(Some(saved_pass)) => {
                match russh::keys::load_secret_key(path, Some(saved_pass.expose())) {
                    Ok(key) => {
                        auth_cache.set_passphrase(path.to_path_buf(), saved_pass);
                        return Ok(Some(key));
                    }
                    Err(err) => {
                        tracing::debug!(?err, path = %path.display(), "saved key passphrase failed to decrypt key");
                        status_hint = Some(format!(
                            "Saved passphrase in {} did not unlock this key. Enter a new passphrase to update it.",
                            credential_store.backend_name()
                        ));
                    }
                }
            }
            Ok(None) => {}
            Err(CredentialError::UserCanceled) => {
                status_hint = Some(
                    "System credential verification was canceled. Enter passphrase manually."
                        .to_string(),
                );
            }
            Err(err) => {
                tracing::warn!(?err, path = %path.display(), "failed to read saved key passphrase");
                status_hint = Some(format!(
                    "Could not read saved passphrase ({err}). Enter passphrase manually."
                ));
            }
        }
    }

    for attempt in 0..MAX_INTERACTIVE_AUTH_ATTEMPTS {
        let response = prompts
            .request_auth_with_options(
                control_tx,
                session_id,
                profile.host.clone(),
                profile.port,
                profile.username.clone(),
                AuthPromptKind::KeyPassphrase {
                    key_path: path.to_path_buf(),
                },
                credential_policy.enabled,
                status_hint.take(),
            )
            .await?;

        let Some((passphrase, should_save)) = response.into_secret_and_save() else {
            return if fail_on_cancel {
                Err(TransportError::AuthFailed(
                    "key passphrase prompt cancelled by user".to_string(),
                ))
            } else {
                Ok(None)
            };
        };

        match russh::keys::load_secret_key(path, Some(passphrase.expose())) {
            Ok(key) => {
                if should_save && credential_policy.enabled {
                    store_credential_with_warning(
                        session_id,
                        &profile.host,
                        credential_store,
                        &cred_key,
                        &passphrase,
                        control_tx,
                    )
                    .await;
                }
                auth_cache.set_passphrase(path.to_path_buf(), passphrase);
                return Ok(Some(key));
            }
            Err(err) => {
                tracing::debug!(attempt, ?err, path = %path.display(), "passphrase decrypt failed");
                if attempt + 1 < MAX_INTERACTIVE_AUTH_ATTEMPTS {
                    let _ = control_tx.send(SessionControlEvent::Error(format!(
                        "Incorrect passphrase for {}. Please try again.",
                        path.display()
                    )));
                } else {
                    return Err(TransportError::AuthFailed(format!(
                        "failed to decrypt private key {} after {} attempts",
                        path.display(),
                        MAX_INTERACTIVE_AUTH_ATTEMPTS
                    )));
                }
            }
        }
    }

    Ok(None)
}

async fn try_agents_auth(
    handle: &mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &SshProfile,
    rsa_cache: &mut RsaHashCache,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
) -> Result<AuthAttemptOutcome, TransportError> {
    let candidates = AgentDiscovery::discover(&profile.agent);
    let mut last_remaining: Option<MethodSet> = None;

    for agent_info in candidates {
        if !agent_info.available {
            continue;
        }
        let mut agent = match connect_agent_client(&agent_info.endpoint).await {
            Ok(client) => client,
            Err(err) => {
                tracing::debug!(agent = %agent_info.display_name, ?err, "SSH agent unavailable");
                continue;
            }
        };

        match authenticate_with_agent_client(
            handle, session_id, profile, &mut agent, rsa_cache, control_tx,
        )
        .await?
        {
            AuthAttemptOutcome::Authenticated => return Ok(AuthAttemptOutcome::Authenticated),
            AuthAttemptOutcome::PartialSuccess(rem) => {
                return Ok(AuthAttemptOutcome::PartialSuccess(rem));
            }
            AuthAttemptOutcome::Failed(rem) => {
                if let Some(r) = rem {
                    let still_pubkey = r.contains(&MethodKind::PublicKey);
                    last_remaining = Some(r);
                    if !still_pubkey {
                        break;
                    }
                }
            }
        }
    }

    Ok(AuthAttemptOutcome::Failed(last_remaining))
}

async fn authenticate_with_agent_client<S>(
    handle: &mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &SshProfile,
    agent: &mut russh::keys::agent::client::AgentClient<S>,
    rsa_cache: &mut RsaHashCache,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
) -> Result<AuthAttemptOutcome, TransportError>
where
    S: russh::keys::agent::client::AgentStream + Send + Unpin + 'static,
{
    use russh::keys::agent::AgentIdentity;

    if let Some(binding) = handle.agent_session_binding() {
        let _ = agent.bind_session(binding, false).await;
    }

    let identities = match agent.request_identities().await {
        Ok(ids) => ids,
        Err(err) => {
            tracing::debug!(?err, "failed to request SSH agent identities");
            return Ok(AuthAttemptOutcome::Failed(None));
        }
    };

    let mut last_remaining: Option<MethodSet> = None;

    for identity in identities {
        let is_sk = match &identity {
            AgentIdentity::PublicKey { key, .. } => is_security_key_algorithm(&key.algorithm()),
            AgentIdentity::Certificate { certificate, .. } => {
                is_security_key_algorithm(&certificate.algorithm())
            }
        };

        if is_sk {
            let (key_type, fp) = match &identity {
                AgentIdentity::PublicKey { key, .. } => (
                    key.algorithm().as_str().to_string(),
                    KnownHostsStore::fingerprint_sha256(key),
                ),
                AgentIdentity::Certificate { certificate, .. } => (
                    certificate.algorithm().as_str().to_string(),
                    certificate
                        .public_key()
                        .fingerprint(HashAlg::Sha256)
                        .to_string(),
                ),
            };
            let _ = control_tx.send(SessionControlEvent::PluginEvent(
                SshPluginEvent::HardwareKeyTouchRequired {
                    session_id,
                    host: profile.host.clone(),
                    key_type,
                    application: "ssh:".to_string(),
                    fingerprint: fp,
                }
                .into_plugin_event(session_id),
            ));
        }

        let auth_res = match identity {
            AgentIdentity::PublicKey { key, .. } => {
                let hash_alg = if key.algorithm().is_rsa() {
                    rsa_cache.get(handle).await
                } else {
                    None
                };
                handle
                    .authenticate_publickey_with(&profile.username, key, hash_alg, agent)
                    .await
            }
            AgentIdentity::Certificate { certificate, .. } => {
                let hash_alg = if certificate.algorithm().is_rsa() {
                    rsa_cache.get(handle).await
                } else {
                    None
                };
                handle
                    .authenticate_certificate_with(&profile.username, certificate, hash_alg, agent)
                    .await
            }
        };

        if is_sk {
            let _ = control_tx.send(SessionControlEvent::PluginEvent(
                SshPluginEvent::HardwareKeyTouchCleared { session_id }
                    .into_plugin_event(session_id),
            ));
        }

        match auth_res {
            Ok(AuthResult::Success) => return Ok(AuthAttemptOutcome::Authenticated),
            Ok(AuthResult::Failure {
                remaining_methods,
                partial_success: true,
            }) => return Ok(AuthAttemptOutcome::PartialSuccess(remaining_methods)),
            Ok(AuthResult::Failure {
                remaining_methods,
                partial_success: false,
            }) => {
                let still_pubkey = remaining_methods.contains(&MethodKind::PublicKey);
                last_remaining = Some(remaining_methods);
                if !still_pubkey {
                    break;
                }
            }
            Err(err) => {
                tracing::debug!(?err, "agent signing attempt failed; trying next identity");
            }
        }
    }

    Ok(AuthAttemptOutcome::Failed(last_remaining))
}

/// Returns `true` strictly for non-echoed, password-style PAM keyboard-interactive prompts
/// (excluding 2FA/OTP/token/PIN challenges which must never be stored or auto-filled).
pub(crate) fn is_password_like_kbi_prompt(prompt: &str, echo: bool) -> bool {
    const NON_PASSWORD_MARKERS: [&str; 9] = [
        "otp",
        "code",
        "token",
        "verification",
        "passcode",
        "authenticator",
        "2fa",
        "duo",
        "pin",
    ];
    if echo {
        return false;
    }
    let lower = prompt.to_ascii_lowercase();
    if !lower.contains("password") {
        return false;
    }
    !NON_PASSWORD_MARKERS.iter().any(|m| lower.contains(m))
}

#[allow(
    clippy::too_many_arguments,
    reason = "password and keyboard-interactive fallback threads auth state, credential policy, and partial-auth depth"
)]
async fn authenticate_password_or_kbi(
    handle: &mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &SshProfile,
    credential_store: &Arc<dyn CredentialStore>,
    credential_policy: CredentialPolicy,
    prompts: &Arc<SshPromptBroker>,
    auth_cache: &mut SessionAuthCache,
    silent_mode: bool,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    allow_password: bool,
    allow_kbi: bool,
    partial_depth: usize,
) -> Result<(), TransportError> {
    if !allow_password && allow_kbi {
        return authenticate_keyboard_interactive(
            handle,
            session_id,
            profile,
            credential_store,
            credential_policy,
            prompts,
            auth_cache,
            silent_mode,
            control_tx,
            partial_depth,
            false,
        )
        .await;
    }

    let cred_key = CredentialKey::password(&profile.host, profile.port, &profile.username);
    let mut tried_stored_password = false;
    let mut status_hint: Option<String> = None;

    // 0. Try in-session zeroized password cache first (prompt-free silent reconnect!).
    if allow_password && let Some(cached_pw) = auth_cache.get_password(profile).cloned() {
        tried_stored_password = true;
        let result = handle
            .authenticate_password(&profile.username, cached_pw.expose())
            .await
            .map_err(|err| TransportError::AuthFailed(format!("password auth error: {err}")))?;
        match result {
            AuthResult::Success => return Ok(()),
            AuthResult::Failure {
                remaining_methods,
                partial_success: true,
            } => {
                return complete_partial_auth(
                    handle,
                    session_id,
                    profile,
                    credential_store,
                    credential_policy,
                    prompts,
                    auth_cache,
                    silent_mode,
                    control_tx,
                    &remaining_methods,
                    partial_depth,
                )
                .await;
            }
            AuthResult::Failure {
                remaining_methods,
                partial_success: false,
            } => {
                let server_allows_pw = remaining_methods.is_empty()
                    || remaining_methods.contains(&MethodKind::Password);
                let server_allows_kbi =
                    remaining_methods.contains(&MethodKind::KeyboardInteractive);
                if !server_allows_pw && allow_kbi && server_allows_kbi {
                    return authenticate_keyboard_interactive(
                        handle,
                        session_id,
                        profile,
                        credential_store,
                        credential_policy,
                        prompts,
                        auth_cache,
                        silent_mode,
                        control_tx,
                        partial_depth,
                        true,
                    )
                    .await;
                }
            }
        }
    }

    if allow_password && !tried_stored_password && credential_policy.enabled {
        let read_opts = CredentialReadOptions::for_key(
            &cred_key,
            credential_policy.require_os_verification && !silent_mode,
        );
        match credential_store.get(&cred_key, &read_opts).await {
            Ok(Some(saved_pw)) => {
                tried_stored_password = true;
                let result = handle
                    .authenticate_password(&profile.username, saved_pw.expose())
                    .await
                    .map_err(|err| {
                        TransportError::AuthFailed(format!("password auth error: {err}"))
                    })?;
                match result {
                    AuthResult::Success => {
                        auth_cache.set_password(profile, saved_pw);
                        return Ok(());
                    }
                    AuthResult::Failure {
                        remaining_methods,
                        partial_success: true,
                    } => {
                        auth_cache.set_password(profile, saved_pw);
                        return complete_partial_auth(
                            handle,
                            session_id,
                            profile,
                            credential_store,
                            credential_policy,
                            prompts,
                            auth_cache,
                            silent_mode,
                            control_tx,
                            &remaining_methods,
                            partial_depth,
                        )
                        .await;
                    }
                    AuthResult::Failure {
                        remaining_methods,
                        partial_success: false,
                    } => {
                        let server_allows_pw = remaining_methods.is_empty()
                            || remaining_methods.contains(&MethodKind::Password);
                        let server_allows_kbi =
                            remaining_methods.contains(&MethodKind::KeyboardInteractive);
                        if !server_allows_pw && allow_kbi && server_allows_kbi {
                            return authenticate_keyboard_interactive(
                                handle,
                                session_id,
                                profile,
                                credential_store,
                                credential_policy,
                                prompts,
                                auth_cache,
                                silent_mode,
                                control_tx,
                                partial_depth,
                                tried_stored_password,
                            )
                            .await;
                        }
                        if !server_allows_pw {
                            return Err(TransportError::AuthFailed(format!(
                                "password authentication failed for {}@{}",
                                profile.username, profile.host
                            )));
                        }
                        status_hint = Some(format!(
                            "Saved password in {} was rejected by the server. Enter the updated password.",
                            credential_store.backend_name()
                        ));
                    }
                }
            }
            Ok(None) => {}
            Err(CredentialError::UserCanceled) => {
                tried_stored_password = true;
                status_hint = Some(
                    "System credential verification was canceled. Enter password manually."
                        .to_string(),
                );
            }
            Err(err) => {
                tracing::warn!(?err, "failed to read saved SSH password");
                status_hint = Some(format!(
                    "Could not read saved password ({err}). Enter password manually."
                ));
            }
        }
    }

    for attempt in 0..MAX_INTERACTIVE_AUTH_ATTEMPTS {
        let response = prompts
            .request_auth_with_options(
                control_tx,
                session_id,
                profile.host.clone(),
                profile.port,
                profile.username.clone(),
                AuthPromptKind::Password,
                credential_policy.enabled,
                status_hint.take(),
            )
            .await?;

        let Some((password, should_save)) = response.into_secret_and_save() else {
            return Err(TransportError::AuthFailed(
                "authentication cancelled by user".to_string(),
            ));
        };

        let result = handle
            .authenticate_password(&profile.username, password.expose())
            .await
            .map_err(|err| TransportError::AuthFailed(format!("password auth error: {err}")))?;

        match result {
            AuthResult::Success => {
                if should_save && credential_policy.enabled {
                    store_credential_with_warning(
                        session_id,
                        &profile.host,
                        credential_store,
                        &cred_key,
                        &password,
                        control_tx,
                    )
                    .await;
                }
                auth_cache.set_password(profile, password);
                return Ok(());
            }
            AuthResult::Failure {
                remaining_methods,
                partial_success: true,
            } => {
                if should_save && credential_policy.enabled {
                    store_credential_with_warning(
                        session_id,
                        &profile.host,
                        credential_store,
                        &cred_key,
                        &password,
                        control_tx,
                    )
                    .await;
                }
                auth_cache.set_password(profile, password);
                return complete_partial_auth(
                    handle,
                    session_id,
                    profile,
                    credential_store,
                    credential_policy,
                    prompts,
                    auth_cache,
                    silent_mode,
                    control_tx,
                    &remaining_methods,
                    partial_depth,
                )
                .await;
            }
            AuthResult::Failure {
                remaining_methods,
                partial_success: false,
            } => {
                let server_allows_pw = remaining_methods.is_empty()
                    || remaining_methods.contains(&MethodKind::Password);
                let server_allows_kbi =
                    remaining_methods.contains(&MethodKind::KeyboardInteractive);

                if !server_allows_pw && allow_kbi && server_allows_kbi {
                    return authenticate_keyboard_interactive(
                        handle,
                        session_id,
                        profile,
                        credential_store,
                        credential_policy,
                        prompts,
                        auth_cache,
                        silent_mode,
                        control_tx,
                        partial_depth,
                        tried_stored_password,
                    )
                    .await;
                }

                if attempt + 1 < MAX_INTERACTIVE_AUTH_ATTEMPTS && server_allows_pw {
                    let _ = control_tx.send(SessionControlEvent::Error(
                        "Authentication failed. Check credentials and try again.".to_string(),
                    ));
                } else if allow_kbi && server_allows_kbi {
                    return authenticate_keyboard_interactive(
                        handle,
                        session_id,
                        profile,
                        credential_store,
                        credential_policy,
                        prompts,
                        auth_cache,
                        silent_mode,
                        control_tx,
                        partial_depth,
                        tried_stored_password,
                    )
                    .await;
                } else {
                    return Err(TransportError::AuthFailed(format!(
                        "password authentication failed for {}@{}",
                        profile.username, profile.host
                    )));
                }
            }
        }
    }

    Err(TransportError::AuthFailed(format!(
        "authentication failed for {}@{}",
        profile.username, profile.host
    )))
}

#[allow(
    clippy::too_many_arguments,
    reason = "keyboard-interactive loop coordinates OS credential reuse, session cache, prompts, and MFA depth"
)]
async fn authenticate_keyboard_interactive(
    handle: &mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &SshProfile,
    credential_store: &Arc<dyn CredentialStore>,
    credential_policy: CredentialPolicy,
    prompts: &Arc<SshPromptBroker>,
    auth_cache: &mut SessionAuthCache,
    silent_mode: bool,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    partial_depth: usize,
    mut tried_stored_password: bool,
) -> Result<(), TransportError> {
    let cred_key = CredentialKey::password(&profile.host, profile.port, &profile.username);
    let mut status_hint: Option<String> = None;

    for attempt in 0..MAX_INTERACTIVE_AUTH_ATTEMPTS {
        let mut response = handle
            .authenticate_keyboard_interactive_start(&profile.username, None)
            .await
            .map_err(|err| {
                TransportError::AuthFailed(format!("keyboard-interactive auth error: {err}"))
            })?;

        let mut pending_save: Option<SecretString> = None;
        let mut pending_cache: Option<SecretString> = None;

        loop {
            match response {
                KeyboardInteractiveAuthResponse::Success => {
                    if let Some(secret) = pending_save.take()
                        && credential_policy.enabled
                    {
                        store_credential_with_warning(
                            session_id,
                            &profile.host,
                            credential_store,
                            &cred_key,
                            &secret,
                            control_tx,
                        )
                        .await;
                    }
                    if let Some(secret) = pending_cache.take() {
                        auth_cache.set_password(profile, secret);
                    }
                    return Ok(());
                }
                KeyboardInteractiveAuthResponse::Failure {
                    remaining_methods,
                    partial_success,
                } => {
                    if partial_success {
                        if let Some(secret) = pending_save.take()
                            && credential_policy.enabled
                        {
                            store_credential_with_warning(
                                session_id,
                                &profile.host,
                                credential_store,
                                &cred_key,
                                &secret,
                                control_tx,
                            )
                            .await;
                        }
                        if let Some(secret) = pending_cache.take() {
                            auth_cache.set_password(profile, secret);
                        }
                        return complete_partial_auth(
                            handle,
                            session_id,
                            profile,
                            credential_store,
                            credential_policy,
                            prompts,
                            auth_cache,
                            silent_mode,
                            control_tx,
                            &remaining_methods,
                            partial_depth,
                        )
                        .await;
                    }
                    let can_retry = remaining_methods.is_empty()
                        || remaining_methods.contains(&MethodKind::KeyboardInteractive);
                    if attempt + 1 < MAX_INTERACTIVE_AUTH_ATTEMPTS && can_retry {
                        if pending_save.is_none()
                            && status_hint.is_none()
                            && attempt == 0
                            && tried_stored_password
                        {
                            status_hint = Some(format!(
                                "Saved password in {} was rejected by the server. Enter the updated password.",
                                credential_store.backend_name()
                            ));
                        }
                        let _ = control_tx.send(SessionControlEvent::Error(
                            "Authentication failed. Check credentials and try again.".to_string(),
                        ));
                        break;
                    }
                    return Err(TransportError::AuthFailed(format!(
                        "keyboard-interactive authentication failed for {}@{}",
                        profile.username, profile.host
                    )));
                }
                KeyboardInteractiveAuthResponse::InfoRequest {
                    name,
                    instructions,
                    prompts: kbi_prompts,
                } => {
                    let combined_instruction = match (name.trim(), instructions.trim()) {
                        ("", "") => String::new(),
                        (n, "") => n.to_string(),
                        ("", i) => i.to_string(),
                        (n, i) => format!("{n}\n{i}"),
                    };

                    let is_single_pw_prompt = kbi_prompts.len() == 1
                        && is_password_like_kbi_prompt(&kbi_prompts[0].prompt, kbi_prompts[0].echo);

                    if is_single_pw_prompt && attempt == 0 && !tried_stored_password {
                        if let Some(cached_pw) = auth_cache.get_password(profile).cloned() {
                            tried_stored_password = true;
                            response = handle
                                .authenticate_keyboard_interactive_respond(vec![
                                    cached_pw.expose().to_string(),
                                ])
                                .await
                                .map_err(|err| {
                                    TransportError::AuthFailed(format!(
                                        "keyboard-interactive response error: {err}"
                                    ))
                                })?;
                            continue;
                        }
                        if credential_policy.enabled {
                            let read_opts = CredentialReadOptions::for_key(
                                &cred_key,
                                credential_policy.require_os_verification && !silent_mode,
                            );
                            match credential_store.get(&cred_key, &read_opts).await {
                                Ok(Some(saved_pw)) => {
                                    tried_stored_password = true;
                                    pending_cache = Some(saved_pw.clone());
                                    response = handle
                                        .authenticate_keyboard_interactive_respond(vec![
                                            saved_pw.expose().to_string(),
                                        ])
                                        .await
                                        .map_err(|err| {
                                            TransportError::AuthFailed(format!(
                                                "keyboard-interactive response error: {err}"
                                            ))
                                        })?;
                                    continue;
                                }
                                Ok(None) => {}
                                Err(CredentialError::UserCanceled) => {
                                    tried_stored_password = true;
                                    status_hint = Some(
                                        "System credential verification was canceled. Enter password manually."
                                            .to_string(),
                                    );
                                }
                                Err(err) => {
                                    tracing::warn!(
                                        ?err,
                                        "failed to read saved password for KBI prompt"
                                    );
                                    status_hint = Some(format!(
                                        "Could not read saved password ({err}). Enter password manually."
                                    ));
                                }
                            }
                        }
                    }

                    let mut answers = Vec::with_capacity(kbi_prompts.len());
                    for kbi_prompt in kbi_prompts {
                        let can_save = is_single_pw_prompt && credential_policy.enabled;
                        let hint = if can_save { status_hint.take() } else { None };
                        let user_reply = prompts
                            .request_auth_with_options(
                                control_tx,
                                session_id,
                                profile.host.clone(),
                                profile.port,
                                profile.username.clone(),
                                AuthPromptKind::KeyboardInteractive {
                                    instruction: combined_instruction.clone(),
                                    prompt: kbi_prompt.prompt,
                                    echo: kbi_prompt.echo,
                                },
                                can_save,
                                hint,
                            )
                            .await?;

                        let Some((secret, should_save)) = user_reply.into_secret_and_save() else {
                            return Err(TransportError::AuthFailed(
                                "keyboard-interactive authentication cancelled by user".to_string(),
                            ));
                        };
                        if is_single_pw_prompt {
                            pending_cache = Some(secret.clone());
                        }
                        if can_save && should_save {
                            pending_save = Some(secret.clone());
                        }
                        answers.push(secret.expose().to_string());
                    }

                    response = handle
                        .authenticate_keyboard_interactive_respond(answers)
                        .await
                        .map_err(|err| {
                            TransportError::AuthFailed(format!(
                                "keyboard-interactive response error: {err}"
                            ))
                        })?;
                }
            }
        }
    }

    Err(TransportError::AuthFailed(format!(
        "keyboard-interactive authentication failed for {}@{}",
        profile.username, profile.host
    )))
}

fn candidate_key_paths(profile: &SshProfile) -> Vec<PathBuf> {
    let home = dirs::home_dir();
    let mut paths = Vec::new();
    let mut seen = HashSet::new();

    if let Some(ref id_file) = profile.identity_file {
        let expanded = pawsh_core::fs::expand_tilde_with_home(id_file, home.as_deref());
        if seen.insert(expanded.clone()) {
            paths.push(expanded);
        }
    }

    for id_file in &profile.identity_files {
        let expanded = pawsh_core::fs::expand_tilde_with_home(id_file, home.as_deref());
        if seen.insert(expanded.clone()) {
            paths.push(expanded);
        }
    }

    if let Some(ref home_dir) = home {
        let ssh_dir = home_dir.join(".ssh");
        for name in [
            "id_ed25519",
            "id_ed25519_sk",
            "id_ecdsa",
            "id_ecdsa_sk",
            "id_rsa",
        ] {
            let p = ssh_dir.join(name);
            if seen.insert(p.clone()) {
                paths.push(p);
            }
        }
    }

    paths
}
