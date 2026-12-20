//! SSH authentication flow supporting SSH Agent (Unix `SSH_AUTH_SOCK`, Windows OpenSSH pipe
//! & Pageant), encrypted/unencrypted private keys, password, keyboard-interactive (2FA),
//! and partial-success multi-factor chains.

use crate::prompts::SshPromptBroker;
use crate::ssh_config::expand_tilde;
use crate::transport::handler::PawshClientHandler;
use crate::types::{AuthPromptKind, AuthResponse, SshAuthMethod, SshProfile};
use pawsh_core::{SessionControlEvent, SessionId, TransportError};
use russh::client::{AuthResult, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{HashAlg, PrivateKey, PrivateKeyWithHashAlg};
use russh::{MethodKind, MethodSet};
use std::collections::HashSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Maximum interactive password / passphrase retry attempts per authentication phase.
const MAX_INTERACTIVE_AUTH_ATTEMPTS: usize = 3;

/// Maximum recursive partial-success multi-factor authentication steps.
const MAX_PARTIAL_AUTH_DEPTH: usize = 4;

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

pub(super) async fn authenticate_handle(
    handle: &mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &SshProfile,
    prompts: &Arc<SshPromptBroker>,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
) -> Result<(), TransportError> {
    let mut rsa_cache = RsaHashCache::new();

    match &profile.auth {
        SshAuthMethod::Agent => {
            match try_agent_auth(handle, &profile.username, &mut rsa_cache).await? {
                AuthAttemptOutcome::Authenticated => Ok(()),
                AuthAttemptOutcome::PartialSuccess(remaining) => {
                    complete_partial_auth(
                        handle,
                        session_id,
                        profile,
                        prompts,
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
            let expanded = expand_tilde(&path.to_string_lossy(), dirs::home_dir().as_deref());
            let key = load_private_key_with_prompt(
                &expanded,
                *passphrase_protected,
                true,
                session_id,
                profile,
                prompts,
                control_tx,
            )
            .await?
            .ok_or_else(|| {
                TransportError::AuthFailed(format!(
                    "private key authentication cancelled for {}",
                    expanded.display()
                ))
            })?;

            match authenticate_with_private_key(handle, &profile.username, key, &mut rsa_cache)
                .await?
            {
                AuthAttemptOutcome::Authenticated => Ok(()),
                AuthAttemptOutcome::PartialSuccess(remaining) => {
                    complete_partial_auth(
                        handle,
                        session_id,
                        profile,
                        prompts,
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
        SshAuthMethod::Password => {
            authenticate_password_or_kbi(
                handle,
                session_id,
                profile,
                prompts,
                control_tx,
                true,
                true,
                0,
            )
            .await
        }
        SshAuthMethod::KeyboardInteractive => {
            authenticate_keyboard_interactive(handle, session_id, profile, prompts, control_tx, 0)
                .await
        }
        SshAuthMethod::Auto => {
            let mut remaining: Option<MethodSet> = None;

            // 1. Try SSH Agent (gracefully skipped if unavailable).
            match try_agent_auth(handle, &profile.username, &mut rsa_cache).await {
                Ok(AuthAttemptOutcome::Authenticated) => return Ok(()),
                Ok(AuthAttemptOutcome::PartialSuccess(rem)) => {
                    return complete_partial_auth(
                        handle, session_id, profile, prompts, control_tx, &rem, 0,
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

            // 2. Try configured IdentityFile and default private keys in ~/.ssh/.
            if method_allowed(remaining.as_ref(), MethodKind::PublicKey) {
                for key_path in candidate_key_paths(profile) {
                    if !key_path.is_file() {
                        continue;
                    }
                    let maybe_key = match load_private_key_with_prompt(
                        &key_path, false, false, session_id, profile, prompts, control_tx,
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
                    match authenticate_with_private_key(
                        handle,
                        &profile.username,
                        key,
                        &mut rsa_cache,
                    )
                    .await?
                    {
                        AuthAttemptOutcome::Authenticated => return Ok(()),
                        AuthAttemptOutcome::PartialSuccess(rem) => {
                            return complete_partial_auth(
                                handle, session_id, profile, prompts, control_tx, &rem, 0,
                            )
                            .await;
                        }
                        AuthAttemptOutcome::Failed(rem) => {
                            if let Some(r) = rem {
                                remaining = Some(r);
                                if !method_allowed(remaining.as_ref(), MethodKind::PublicKey) {
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            // 3. Fallback to interactive Password / Keyboard-Interactive.
            let allow_password = method_allowed(remaining.as_ref(), MethodKind::Password);
            let allow_kbi = method_allowed(remaining.as_ref(), MethodKind::KeyboardInteractive);
            if !allow_password && !allow_kbi {
                return Err(TransportError::AuthFailed(format!(
                    "no supported authentication methods remaining for {}@{}",
                    profile.username, profile.host
                )));
            }
            authenticate_password_or_kbi(
                handle,
                session_id,
                profile,
                prompts,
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

fn complete_partial_auth<'a>(
    handle: &'a mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &'a SshProfile,
    prompts: &'a Arc<SshPromptBroker>,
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
                prompts,
                control_tx,
                depth + 1,
            )
            .await
        } else if allow_password {
            authenticate_password_or_kbi(
                handle,
                session_id,
                profile,
                prompts,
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

async fn authenticate_with_private_key(
    handle: &mut Handle<PawshClientHandler>,
    username: &str,
    key: PrivateKey,
    rsa_cache: &mut RsaHashCache,
) -> Result<AuthAttemptOutcome, TransportError> {
    let hash_alg = if key.algorithm().is_rsa() {
        rsa_cache.get(handle).await
    } else {
        None
    };
    let key_with_hash = PrivateKeyWithHashAlg::new(Arc::new(key), hash_alg);
    let res = handle
        .authenticate_publickey(username, key_with_hash)
        .await
        .map_err(|err| TransportError::AuthFailed(format!("publickey auth error: {err}")))?;

    Ok(match res {
        AuthResult::Success => AuthAttemptOutcome::Authenticated,
        AuthResult::Failure {
            remaining_methods,
            partial_success: true,
        } => AuthAttemptOutcome::PartialSuccess(remaining_methods),
        AuthResult::Failure {
            remaining_methods,
            partial_success: false,
        } => AuthAttemptOutcome::Failed(Some(remaining_methods)),
    })
}

#[allow(clippy::too_many_arguments)]
async fn load_private_key_with_prompt(
    path: &Path,
    prompt_immediately: bool,
    fail_on_cancel: bool,
    session_id: SessionId,
    profile: &SshProfile,
    prompts: &Arc<SshPromptBroker>,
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

    for attempt in 0..MAX_INTERACTIVE_AUTH_ATTEMPTS {
        let response = prompts
            .request_auth(
                control_tx,
                session_id,
                profile.host.clone(),
                profile.username.clone(),
                AuthPromptKind::KeyPassphrase {
                    key_path: path.to_path_buf(),
                },
            )
            .await?;

        let passphrase = match response {
            AuthResponse::Submit(pass) => pass,
            AuthResponse::Cancel => {
                return if fail_on_cancel {
                    Err(TransportError::AuthFailed(
                        "key passphrase prompt cancelled by user".to_string(),
                    ))
                } else {
                    Ok(None)
                };
            }
        };

        match russh::keys::load_secret_key(path, Some(&passphrase)) {
            Ok(key) => return Ok(Some(key)),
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

async fn try_agent_auth(
    handle: &mut Handle<PawshClientHandler>,
    username: &str,
    rsa_cache: &mut RsaHashCache,
) -> Result<AuthAttemptOutcome, TransportError> {
    #[cfg(unix)]
    {
        use russh::keys::agent::client::AgentClient;
        let mut agent = match AgentClient::connect_env().await {
            Ok(client) => client,
            Err(err) => {
                tracing::debug!(?err, "SSH_AUTH_SOCK agent unavailable");
                return Ok(AuthAttemptOutcome::Failed(None));
            }
        };
        authenticate_with_agent_client(handle, username, &mut agent, rsa_cache).await
    }

    #[cfg(windows)]
    {
        use russh::keys::agent::client::AgentClient;
        if let Ok(mut agent) = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await
        {
            return authenticate_with_agent_client(handle, username, &mut agent, rsa_cache).await;
        }
        if let Ok(mut agent) = AgentClient::connect_pageant().await {
            return authenticate_with_agent_client(handle, username, &mut agent, rsa_cache).await;
        }
        Ok(AuthAttemptOutcome::Failed(None))
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = (handle, username, rsa_cache);
        Ok(AuthAttemptOutcome::Failed(None))
    }
}

#[cfg(any(unix, windows))]
async fn authenticate_with_agent_client<S>(
    handle: &mut Handle<PawshClientHandler>,
    username: &str,
    agent: &mut russh::keys::agent::client::AgentClient<S>,
    rsa_cache: &mut RsaHashCache,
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
        let auth_res = match identity {
            AgentIdentity::PublicKey { key, .. } => {
                let hash_alg = if key.algorithm().is_rsa() {
                    rsa_cache.get(handle).await
                } else {
                    None
                };
                handle
                    .authenticate_publickey_with(username, key, hash_alg, agent)
                    .await
            }
            AgentIdentity::Certificate { certificate, .. } => {
                let hash_alg = if certificate.algorithm().is_rsa() {
                    rsa_cache.get(handle).await
                } else {
                    None
                };
                handle
                    .authenticate_certificate_with(username, certificate, hash_alg, agent)
                    .await
            }
        };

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

#[allow(clippy::too_many_arguments)]
async fn authenticate_password_or_kbi(
    handle: &mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &SshProfile,
    prompts: &Arc<SshPromptBroker>,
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
            prompts,
            control_tx,
            partial_depth,
        )
        .await;
    }

    for attempt in 0..MAX_INTERACTIVE_AUTH_ATTEMPTS {
        let response = prompts
            .request_auth(
                control_tx,
                session_id,
                profile.host.clone(),
                profile.username.clone(),
                AuthPromptKind::Password,
            )
            .await?;

        let password = match response {
            AuthResponse::Submit(pw) => pw,
            AuthResponse::Cancel => {
                return Err(TransportError::AuthFailed(
                    "authentication cancelled by user".to_string(),
                ));
            }
        };

        let result = handle
            .authenticate_password(&profile.username, password)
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
                    prompts,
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
                let server_allows_pw =
                    remaining_methods.is_empty() || remaining_methods.contains(&MethodKind::Password);
                let server_allows_kbi =
                    remaining_methods.contains(&MethodKind::KeyboardInteractive);

                if !server_allows_pw && allow_kbi && server_allows_kbi {
                    return authenticate_keyboard_interactive(
                        handle,
                        session_id,
                        profile,
                        prompts,
                        control_tx,
                        partial_depth,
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
                        prompts,
                        control_tx,
                        partial_depth,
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

async fn authenticate_keyboard_interactive(
    handle: &mut Handle<PawshClientHandler>,
    session_id: SessionId,
    profile: &SshProfile,
    prompts: &Arc<SshPromptBroker>,
    control_tx: &mpsc::UnboundedSender<SessionControlEvent>,
    partial_depth: usize,
) -> Result<(), TransportError> {
    for attempt in 0..MAX_INTERACTIVE_AUTH_ATTEMPTS {
        let mut response = handle
            .authenticate_keyboard_interactive_start(&profile.username, None)
            .await
            .map_err(|err| {
                TransportError::AuthFailed(format!("keyboard-interactive auth error: {err}"))
            })?;

        loop {
            match response {
                KeyboardInteractiveAuthResponse::Success => return Ok(()),
                KeyboardInteractiveAuthResponse::Failure {
                    remaining_methods,
                    partial_success,
                } => {
                    if partial_success {
                        return complete_partial_auth(
                            handle,
                            session_id,
                            profile,
                            prompts,
                            control_tx,
                            &remaining_methods,
                            partial_depth,
                        )
                        .await;
                    }
                    let can_retry = remaining_methods.is_empty()
                        || remaining_methods.contains(&MethodKind::KeyboardInteractive);
                    if attempt + 1 < MAX_INTERACTIVE_AUTH_ATTEMPTS && can_retry {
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

                    let mut answers = Vec::with_capacity(kbi_prompts.len());
                    for kbi_prompt in kbi_prompts {
                        let user_reply = prompts
                            .request_auth(
                                control_tx,
                                session_id,
                                profile.host.clone(),
                                profile.username.clone(),
                                AuthPromptKind::KeyboardInteractive {
                                    instruction: combined_instruction.clone(),
                                    prompt: kbi_prompt.prompt,
                                    echo: kbi_prompt.echo,
                                },
                            )
                            .await?;

                        match user_reply {
                            AuthResponse::Submit(val) => answers.push(val),
                            AuthResponse::Cancel => {
                                return Err(TransportError::AuthFailed(
                                    "keyboard-interactive authentication cancelled by user"
                                        .to_string(),
                                ));
                            }
                        }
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
        let expanded = expand_tilde(&id_file.to_string_lossy(), home.as_deref());
        if seen.insert(expanded.clone()) {
            paths.push(expanded);
        }
    }

    if let Some(ref home_dir) = home {
        let ssh_dir = home_dir.join(".ssh");
        for name in ["id_ed25519", "id_ecdsa", "id_rsa"] {
            let p = ssh_dir.join(name);
            if seen.insert(p.clone()) {
                paths.push(p);
            }
        }
    }

    paths
}
