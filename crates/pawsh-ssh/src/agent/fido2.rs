//! YubiKey / FIDO2 Hardware Security Key (`sk-ssh-ed25519@openssh.com` and
//! `sk-ecdsa-sha2-nistp256@openssh.com`) signing abstraction implementing `russh::client::auth::Signer`.
//!
//! - **Via SSH Agent**: `russh 0.66.2` + `ssh-key 0.7.0` already handle `sk-*` keys and
//!   `(flags, counter)` signature trailers natively through `AgentClient`.
//! - **Direct key-handle files** (`~/.ssh/id_ed25519_sk` / `~/.ssh/id_ecdsa_sk`) without an agent:
//!   [`HardwareKeySigner`] delegates assertion signing to a [`Fido2Provider`]:
//!   - **Windows**: Native `webauthn.dll` loaded dynamically via `LoadLibraryW` / `GetProcAddress`
//!     (no Admin elevation required, zero C/C++ build dependencies).
//!   - **macOS / Linux**: Pure-Rust CTAP2 over USB HID (`crate::agent::ctap2_hid`) using native
//!     `IOKit.framework` (`IOHIDManager`) on macOS and `/dev/hidraw*` on Linux (zero C/CMake/libhidapi
//!     build dependencies), with live `KEEPALIVE(UPNEEDED)` touch prompts, `ClientPin` PIN entry via
//!     [`crate::prompts::SshPromptBroker`], and `CTAPHID_CANCEL` support.
//!   - **Tests**: [`MockFido2Provider`] for deterministic loopback & signature framing tests.

use crate::credentials::SecretString;
use crate::known_hosts::KnownHostsStore;
use crate::prompts::SshPromptBroker;
use crate::types::SshPluginEvent;
use async_trait::async_trait;
use pawsh_core::{SessionControlEvent, SessionId, TransportError};
use russh::keys::agent::AgentIdentity;
use russh::keys::ssh_encoding::Encode;
use ssh_key::private::KeypairData;
use ssh_key::{HashAlg, PrivateKey, PublicKey};
use std::future::Future;
use std::sync::Arc;
use tokio::sync::mpsc;

/// FIDO2 `flags` bit: user presence (physical touch) required (`SSH_SK_USER_PRESENCE_REQD`).
pub const SK_FLAG_USER_PRESENCE_REQD: u8 = 0x01;
/// FIDO2 `flags` bit: user verification (PIN / biometric) required (`SSH_SK_USER_VERIFICATION_REQD`).
pub const SK_FLAG_USER_VERIFICATION_REQD: u8 = 0x04;

/// Supported OpenSSH FIDO2 / Security Key signature algorithms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SecurityKeyAlgorithm {
    /// `sk-ssh-ed25519@openssh.com`
    Ed25519,
    /// `sk-ecdsa-sha2-nistp256@openssh.com`
    EcdsaNistP256,
}

impl SecurityKeyAlgorithm {
    pub const fn ssh_name(self) -> &'static str {
        match self {
            Self::Ed25519 => "sk-ssh-ed25519@openssh.com",
            Self::EcdsaNistP256 => "sk-ecdsa-sha2-nistp256@openssh.com",
        }
    }
}

/// Decoded OpenSSH FIDO2 security key handle (loaded from `id_ed25519_sk` / `id_ecdsa_sk`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecurityKeyHandle {
    pub algorithm: SecurityKeyAlgorithm,
    pub public_key: PublicKey,
    /// Relying-party / application identifier (typically `"ssh:"`).
    pub application: String,
    /// OpenSSH security-key flags (`0x01` UP, `0x04` UV).
    pub flags: u8,
    /// Opaque FIDO2 credential ID (`allowCredentials[0].id`).
    pub key_handle: Vec<u8>,
}

impl SecurityKeyHandle {
    /// Extracts a [`SecurityKeyHandle`] if `private_key` is a FIDO2 `sk-*` key handle file.
    pub fn from_private_key(private_key: &PrivateKey) -> Option<Self> {
        let public_key = private_key.public_key().clone();
        match private_key.key_data() {
            KeypairData::SkEd25519(sk) => Some(Self {
                algorithm: SecurityKeyAlgorithm::Ed25519,
                public_key,
                application: sk.public().application().to_string(),
                flags: sk.flags(),
                key_handle: sk.key_handle().to_vec(),
            }),
            KeypairData::SkEcdsaSha2NistP256(sk) => Some(Self {
                algorithm: SecurityKeyAlgorithm::EcdsaNistP256,
                public_key,
                application: sk.public().application().to_string(),
                flags: sk.flags(),
                key_handle: sk.key_handle().to_vec(),
            }),
            _ => None,
        }
    }

    pub fn requires_user_verification(&self) -> bool {
        (self.flags & SK_FLAG_USER_VERIFICATION_REQD) != 0
    }

    /// Loads an OpenSSH FIDO2 `id_ed25519_sk` / `id_ecdsa_sk` key handle file from disk.
    pub fn load_from_file(
        path: &std::path::Path,
        passphrase: Option<&str>,
    ) -> Result<Self, TransportError> {
        let raw = std::fs::read_to_string(path).map_err(|err| {
            TransportError::AuthFailed(format!(
                "failed to read FIDO2 key handle '{}': {err}",
                path.display()
            ))
        })?;
        let mut key = PrivateKey::from_openssh(&raw).map_err(|err| {
            TransportError::AuthFailed(format!(
                "failed to parse OpenSSH key '{}': {err}",
                path.display()
            ))
        })?;
        if key.is_encrypted() {
            let pw = passphrase.ok_or_else(|| {
                TransportError::AuthFailed(format!(
                    "FIDO2 key handle '{}' requires a passphrase",
                    path.display()
                ))
            })?;
            key = key.decrypt(pw).map_err(|err| {
                TransportError::AuthFailed(format!(
                    "failed to decrypt FIDO2 key handle '{}': {err}",
                    path.display()
                ))
            })?;
        }
        Self::from_private_key(&key).ok_or_else(|| {
            TransportError::AuthFailed(format!(
                "'{}' is not an OpenSSH FIDO2 security key (sk-ssh-ed25519 / sk-ecdsa-sha2-nistp256)",
                path.display()
            ))
        })
    }
}

/// Returns `true` if `key` is an OpenSSH FIDO2/U2F hardware security key (`sk-*`).
#[inline]
pub fn is_security_key_algorithm(alg: &ssh_key::Algorithm) -> bool {
    matches!(
        alg,
        ssh_key::Algorithm::SkEd25519 | ssh_key::Algorithm::SkEcdsaSha2NistP256
    )
}

/// Hardware authenticator assertion returned by a [`Fido2Provider`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HardwareAssertion {
    /// SSH-formatted signature blob:
    /// - For `Ed25519`: raw 64-byte Ed25519 signature.
    /// - For `EcdsaNistP256`: SSH-encoded `mpint r || mpint s`.
    pub signature_blob: Vec<u8>,
    /// Authenticator data flags byte (bit 0 = User Presence, bit 2 = User Verification).
    pub flags: u8,
    /// Big-endian 32-bit signature counter from `authenticatorData[33..37]`.
    pub counter: u32,
}

/// Session & prompt-broker context allowing a [`Fido2Provider`] to emit live touch
/// (`KEEPALIVE(UPNEEDED)`) events and request interactive FIDO2 PINs via [`SshPromptBroker`].
#[derive(Clone)]
pub struct Fido2InteractionContext {
    pub session_id: SessionId,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub fingerprint: String,
    pub prompts: Option<Arc<SshPromptBroker>>,
    pub control_tx: mpsc::UnboundedSender<SessionControlEvent>,
}

/// Pluggable platform / mock FIDO2 hardware security key signing backend.
#[async_trait]
pub trait Fido2Provider: Send + Sync {
    fn provider_name(&self) -> &'static str;
    fn is_available(&self) -> bool;

    /// Requests a FIDO2 assertion over raw SSH `to_sign` bytes (the authenticator hashes
    /// `to_sign` with SHA-256 to derive `clientDataHash` per OpenSSH `PROTOCOL.u2f`).
    async fn get_assertion(
        &self,
        handle: &SecurityKeyHandle,
        to_sign: &[u8],
        pin: Option<&SecretString>,
        parent_hwnd: Option<isize>,
    ) -> Result<HardwareAssertion, TransportError>;

    /// Interactive assertion entry point wired to live touch notifications and PIN prompts.
    ///
    /// Default implementation emits [`SshPluginEvent::HardwareKeyTouchRequired`], delegates to
    /// [`Self::get_assertion`], and always clears the touch prompt afterward.
    async fn get_assertion_interactive(
        &self,
        handle: &SecurityKeyHandle,
        to_sign: &[u8],
        pin: Option<&SecretString>,
        parent_hwnd: Option<isize>,
        interaction: &Fido2InteractionContext,
    ) -> Result<HardwareAssertion, TransportError> {
        let _ = interaction
            .control_tx
            .send(SessionControlEvent::PluginEvent(
                SshPluginEvent::HardwareKeyTouchRequired {
                    session_id: interaction.session_id,
                    host: interaction.host.clone(),
                    key_type: handle.algorithm.ssh_name().to_string(),
                    application: handle.application.clone(),
                    fingerprint: interaction.fingerprint.clone(),
                }
                .into_plugin_event(interaction.session_id),
            ));

        let assertion_res = self.get_assertion(handle, to_sign, pin, parent_hwnd).await;

        let _ = interaction
            .control_tx
            .send(SessionControlEvent::PluginEvent(
                SshPluginEvent::HardwareKeyTouchCleared {
                    session_id: interaction.session_id,
                }
                .into_plugin_event(interaction.session_id),
            ));

        assertion_res
    }
}

/// Error returned by [`HardwareKeySigner`] conforming to `russh::client::auth::Signer::Error`.
#[derive(Debug, thiserror::Error)]
pub enum HardwareSignError {
    #[error("SSH session channel closed before hardware signature completed")]
    Send(#[from] russh::SendError),
    #[error("SSH signature encoding error: {0}")]
    Encoding(#[from] russh::keys::ssh_encoding::Error),
    #[error(transparent)]
    Transport(#[from] TransportError),
}

/// Implements [`russh::client::auth::Signer`] for direct FIDO2/YubiKey signing,
/// emitting [`SshPluginEvent::HardwareKeyTouchRequired`] / [`SshPluginEvent::HardwareKeyTouchCleared`]
/// around the blocking hardware touch/PIN interaction.
pub struct HardwareKeySigner {
    provider: Arc<dyn Fido2Provider>,
    handle: SecurityKeyHandle,
    session_id: SessionId,
    host: String,
    port: u16,
    username: String,
    pin: Option<SecretString>,
    parent_hwnd: Option<isize>,
    prompts: Option<Arc<SshPromptBroker>>,
    control_tx: mpsc::UnboundedSender<SessionControlEvent>,
}

impl HardwareKeySigner {
    #[allow(
        clippy::too_many_arguments,
        reason = "hardware key signer bundles provider, key handle, session context, and control channel"
    )]
    pub fn new(
        provider: Arc<dyn Fido2Provider>,
        handle: SecurityKeyHandle,
        session_id: SessionId,
        host: String,
        pin: Option<SecretString>,
        parent_hwnd: Option<isize>,
        control_tx: mpsc::UnboundedSender<SessionControlEvent>,
    ) -> Self {
        Self {
            provider,
            handle,
            session_id,
            host,
            port: 22,
            username: String::new(),
            pin,
            parent_hwnd,
            prompts: None,
            control_tx,
        }
    }

    /// Attaches Pawsh's [`SshPromptBroker`] and target metadata so pure-Rust CTAP2 HID
    /// authenticators can prompt interactively for FIDO2 PINs and observe cancellation.
    pub fn with_prompt_broker(
        mut self,
        prompts: Arc<SshPromptBroker>,
        port: u16,
        username: String,
    ) -> Self {
        self.prompts = Some(prompts);
        self.port = port;
        self.username = username;
        self
    }
}

/// Appends the OpenSSH `PROTOCOL.u2f` `sk-*` outer signature string onto `to_sign`:
/// `string(string alg || string raw_sig || byte flags || uint32 counter)`.
pub fn append_sk_signature_to_buffer(
    alg: SecurityKeyAlgorithm,
    assertion: &HardwareAssertion,
    buf: &mut Vec<u8>,
) -> Result<(), russh::keys::ssh_encoding::Error> {
    let alg_name = alg.ssh_name();
    let inner_len = 4 + alg_name.len() + 4 + assertion.signature_blob.len() + 1 + 4;
    u32::try_from(inner_len)?.encode(buf)?;
    alg_name.encode(buf)?;
    assertion.signature_blob.as_slice().encode(buf)?;
    assertion.flags.encode(buf)?;
    assertion.counter.encode(buf)?;
    Ok(())
}

impl russh::Signer for HardwareKeySigner {
    type Error = HardwareSignError;

    fn auth_sign(
        &mut self,
        _key: &AgentIdentity,
        _hash_alg: Option<HashAlg>,
        mut to_sign: Vec<u8>,
    ) -> impl Future<Output = Result<Vec<u8>, Self::Error>> + Send {
        let provider = Arc::clone(&self.provider);
        let sk_handle = self.handle.clone();
        let session_id = self.session_id;
        let host = self.host.clone();
        let port = self.port;
        let username = self.username.clone();
        let pin = self.pin.clone();
        let parent_hwnd = self.parent_hwnd;
        let prompts = self.prompts.clone();
        let control_tx = self.control_tx.clone();

        async move {
            let fingerprint = KnownHostsStore::fingerprint_sha256(&sk_handle.public_key);
            let interaction = Fido2InteractionContext {
                session_id,
                host,
                port,
                username,
                fingerprint,
                prompts,
                control_tx,
            };

            let assertion = provider
                .get_assertion_interactive(
                    &sk_handle,
                    &to_sign,
                    pin.as_ref(),
                    parent_hwnd,
                    &interaction,
                )
                .await?;
            append_sk_signature_to_buffer(sk_handle.algorithm, &assertion, &mut to_sign)?;
            Ok(to_sign)
        }
    }
}

/// Converts an ASN.1 DER-encoded ECDSA P-256 signature (`SEQUENCE { INTEGER r, INTEGER s }`)
/// returned by CTAP2 / Windows WebAuthn into SSH wire format (`mpint r || mpint s`).
pub fn der_ecdsa_p256_to_ssh_mpint(der: &[u8]) -> Result<Vec<u8>, TransportError> {
    if der.len() < 8 || der[0] != 0x30 {
        return Err(TransportError::AuthFailed(
            "invalid DER ECDSA signature: missing SEQUENCE tag".to_string(),
        ));
    }
    let (seq_len, mut pos) = parse_der_len(&der[1..])?;
    pos += 1;
    if pos + seq_len > der.len() {
        return Err(TransportError::AuthFailed(
            "invalid DER ECDSA signature: truncated SEQUENCE".to_string(),
        ));
    }
    let (r, next_pos) = parse_der_int(der, pos)?;
    let (s, end_pos) = parse_der_int(der, next_pos)?;
    if end_pos != pos + seq_len {
        return Err(TransportError::AuthFailed(
            "invalid DER ECDSA signature: trailing bytes in SEQUENCE".to_string(),
        ));
    }

    let mut out = Vec::with_capacity(8 + r.len() + s.len() + 2);
    encode_ssh_mpint(r, &mut out);
    encode_ssh_mpint(s, &mut out);
    Ok(out)
}

fn parse_der_len(slice: &[u8]) -> Result<(usize, usize), TransportError> {
    let first = *slice
        .first()
        .ok_or_else(|| TransportError::AuthFailed("truncated DER length".to_string()))?;
    if first & 0x80 == 0 {
        Ok((first as usize, 1))
    } else {
        let count = (first & 0x7F) as usize;
        if count == 0 || count > 2 || slice.len() < 1 + count {
            return Err(TransportError::AuthFailed(
                "unsupported DER length encoding".to_string(),
            ));
        }
        let mut val = 0usize;
        for &b in &slice[1..=count] {
            val = (val << 8) | (b as usize);
        }
        Ok((val, 1 + count))
    }
}

fn parse_der_int(der: &[u8], pos: usize) -> Result<(&[u8], usize), TransportError> {
    if der.get(pos) != Some(&0x02) {
        return Err(TransportError::AuthFailed(
            "invalid DER ECDSA signature: expected INTEGER tag".to_string(),
        ));
    }
    let (len, hdr) = parse_der_len(&der[pos + 1..])?;
    let start = pos + 1 + hdr;
    let end = start + len;
    if len == 0 || end > der.len() {
        return Err(TransportError::AuthFailed(
            "invalid DER ECDSA signature: truncated INTEGER".to_string(),
        ));
    }
    Ok((&der[start..end], end))
}

fn encode_ssh_mpint(raw: &[u8], out: &mut Vec<u8>) {
    // Strip leading zeros, then prepend 0x00 if MSB is set (RFC 4251 positive mpint).
    let trimmed = match raw.iter().position(|&b| b != 0) {
        Some(idx) => &raw[idx..],
        None => &[],
    };
    if trimmed.is_empty() {
        out.extend_from_slice(&0u32.to_be_bytes());
        return;
    }
    let needs_pad = (trimmed[0] & 0x80) != 0;
    let len = u32::try_from(trimmed.len() + usize::from(needs_pad)).unwrap_or(u32::MAX);
    out.extend_from_slice(&len.to_be_bytes());
    if needs_pad {
        out.push(0x00);
    }
    out.extend_from_slice(trimmed);
}

/// Platform-default [`Fido2Provider`]:
/// - Windows: native `webauthn.dll` (`WebAuthNAuthenticatorGetAssertion` dynamic FFI).
/// - macOS / Linux: pure-Rust CTAP2 over USB HID (`IOKit.framework` / `/dev/hidraw*`).
#[derive(Default)]
pub struct SystemFido2Provider;

impl SystemFido2Provider {
    pub fn default_provider() -> Arc<dyn Fido2Provider> {
        Arc::new(Self)
    }
}

#[async_trait]
impl Fido2Provider for SystemFido2Provider {
    fn provider_name(&self) -> &'static str {
        #[cfg(target_os = "windows")]
        {
            "Windows WebAuthn (FIDO2)"
        }
        #[cfg(target_os = "macos")]
        {
            "macOS Pure-Rust CTAP2 HID (IOKit)"
        }
        #[cfg(target_os = "linux")]
        {
            "Linux Pure-Rust CTAP2 HID (hidraw)"
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            "OpenSSH Security Key Helper"
        }
    }

    fn is_available(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            windows_webauthn::is_webauthn_available()
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            true
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            false
        }
    }

    async fn get_assertion(
        &self,
        handle: &SecurityKeyHandle,
        to_sign: &[u8],
        pin: Option<&SecretString>,
        parent_hwnd: Option<isize>,
    ) -> Result<HardwareAssertion, TransportError> {
        #[cfg(target_os = "windows")]
        {
            let _ = pin; // Windows WebAuthn displays its own OS-native PIN / Windows Hello sheet.
            let sk = handle.clone();
            let payload = to_sign.to_vec();
            tokio::task::spawn_blocking(move || {
                windows_webauthn::get_assertion_sync(&sk, &payload, parent_hwnd)
            })
            .await
            .map_err(|err| {
                TransportError::AuthFailed(format!("Windows WebAuthn task failed: {err}"))
            })?
        }

        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let _ = parent_hwnd;
            let sk = handle.clone();
            let payload = to_sign.to_vec();
            let pin_owned = pin.cloned();
            let res = tokio::task::spawn_blocking(move || {
                let hooks = crate::agent::ctap2_hid::Ctap2Hooks::default();
                crate::agent::ctap2_hid::get_assertion_native_blocking(
                    &sk,
                    &payload,
                    pin_owned.as_ref(),
                    &hooks,
                )
            })
            .await
            .map_err(|err| {
                TransportError::AuthFailed(format!("FIDO2 CTAP2 HID task failed: {err}"))
            })?;
            res.map_err(TransportError::from)
        }

        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            let _ = (handle, to_sign, pin, parent_hwnd);
            Err(TransportError::AuthFailed(
                "direct FIDO2 security key signing is not available on this platform; load your sk-* key into ssh-agent (`ssh-add`) or 1Password SSH Agent"
                    .to_string(),
            ))
        }
    }

    async fn get_assertion_interactive(
        &self,
        handle: &SecurityKeyHandle,
        to_sign: &[u8],
        pin: Option<&SecretString>,
        parent_hwnd: Option<isize>,
        interaction: &Fido2InteractionContext,
    ) -> Result<HardwareAssertion, TransportError> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            const MAX_FIDO2_PIN_ATTEMPTS: usize = 3;
            let _ = parent_hwnd;

            let cancel_token = interaction.prompts.as_ref().map_or_else(
                || Arc::new(std::sync::atomic::AtomicBool::new(false)),
                |broker| {
                    broker.reset_hardware_touch_cancel();
                    broker.hardware_touch_cancel_token()
                },
            );

            if cancel_token.load(std::sync::atomic::Ordering::Acquire)
                || interaction
                    .prompts
                    .as_ref()
                    .is_some_and(|broker| broker.is_closed())
            {
                return Err(TransportError::AuthFailed(
                    "FIDO2 security key authentication canceled".to_string(),
                ));
            }

            let mut current_pin = pin.cloned();
            let mut pin_hint: Option<String> = None;

            for attempt in 0..=MAX_FIDO2_PIN_ATTEMPTS {
                if cancel_token.load(std::sync::atomic::Ordering::Acquire) {
                    return Err(TransportError::AuthFailed(
                        "FIDO2 security key authentication canceled".to_string(),
                    ));
                }
                let sk = handle.clone();
                let payload = to_sign.to_vec();
                let pin_try = current_pin.clone();
                let cancel_flag = Arc::clone(&cancel_token);
                let touch_tx = interaction.control_tx.clone();
                let touch_sid = interaction.session_id;
                let touch_host = interaction.host.clone();
                let touch_key_type = handle.algorithm.ssh_name().to_string();
                let touch_app = handle.application.clone();
                let touch_fp = interaction.fingerprint.clone();

                let on_touch: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                    let _ = touch_tx.send(SessionControlEvent::PluginEvent(
                        SshPluginEvent::HardwareKeyTouchRequired {
                            session_id: touch_sid,
                            host: touch_host.clone(),
                            key_type: touch_key_type.clone(),
                            application: touch_app.clone(),
                            fingerprint: touch_fp.clone(),
                        }
                        .into_plugin_event(touch_sid),
                    ));
                });

                let attempt_res = tokio::task::spawn_blocking(move || {
                    let hooks = crate::agent::ctap2_hid::Ctap2Hooks {
                        cancel: cancel_flag,
                        on_touch_required: Some(on_touch),
                        ..crate::agent::ctap2_hid::Ctap2Hooks::default()
                    };
                    crate::agent::ctap2_hid::get_assertion_native_blocking(
                        &sk,
                        &payload,
                        pin_try.as_ref(),
                        &hooks,
                    )
                })
                .await
                .map_err(|err| {
                    TransportError::AuthFailed(format!("FIDO2 CTAP2 HID task failed: {err}"))
                })?;

                // Always clear any touch banner before returning or showing a PIN dialog.
                let _ = interaction
                    .control_tx
                    .send(SessionControlEvent::PluginEvent(
                        SshPluginEvent::HardwareKeyTouchCleared {
                            session_id: interaction.session_id,
                        }
                        .into_plugin_event(interaction.session_id),
                    ));

                match attempt_res {
                    Ok(assertion) => return Ok(assertion),
                    Err(crate::agent::ctap2_hid::Ctap2Error::PinRequired) => {
                        if attempt >= MAX_FIDO2_PIN_ATTEMPTS {
                            return Err(TransportError::AuthFailed(
                                "FIDO2 security key requires a PIN".to_string(),
                            ));
                        }
                    }
                    Err(crate::agent::ctap2_hid::Ctap2Error::PinInvalid) => {
                        if attempt >= MAX_FIDO2_PIN_ATTEMPTS {
                            return Err(TransportError::AuthFailed(
                                "FIDO2 PIN verification failed after maximum attempts".to_string(),
                            ));
                        }
                        pin_hint = Some(
                            pawsh_core::global_i18n()
                                .snapshot()
                                .msg(crate::types::SshNoticeKey::Fido2PinInvalid)
                                .into_owned(),
                        );
                    }
                    Err(err) => return Err(TransportError::from(err)),
                }

                let Some(ref broker) = interaction.prompts else {
                    return Err(TransportError::AuthFailed(
                        "FIDO2 security key requires a PIN but interactive prompting is unavailable"
                            .to_string(),
                    ));
                };

                let response = broker
                    .request_auth_with_options(
                        &interaction.control_tx,
                        interaction.session_id,
                        interaction.host.clone(),
                        interaction.port,
                        interaction.username.clone(),
                        crate::types::AuthPromptKind::Fido2Pin {
                            key_type: handle.algorithm.ssh_name().to_string(),
                            application: handle.application.clone(),
                            fingerprint: interaction.fingerprint.clone(),
                        },
                        false,
                        pin_hint.take(),
                    )
                    .await?;

                let Some((entered_pin, _)) = response.into_secret_and_save() else {
                    return Err(TransportError::AuthFailed(
                        "FIDO2 PIN entry cancelled by user".to_string(),
                    ));
                };
                current_pin = Some(entered_pin);
            }

            Err(TransportError::AuthFailed(
                "FIDO2 PIN verification failed".to_string(),
            ))
        }

        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = interaction
                .control_tx
                .send(SessionControlEvent::PluginEvent(
                    SshPluginEvent::HardwareKeyTouchRequired {
                        session_id: interaction.session_id,
                        host: interaction.host.clone(),
                        key_type: handle.algorithm.ssh_name().to_string(),
                        application: handle.application.clone(),
                        fingerprint: interaction.fingerprint.clone(),
                    }
                    .into_plugin_event(interaction.session_id),
                ));

            let assertion_res = self.get_assertion(handle, to_sign, pin, parent_hwnd).await;

            let _ = interaction
                .control_tx
                .send(SessionControlEvent::PluginEvent(
                    SshPluginEvent::HardwareKeyTouchCleared {
                        session_id: interaction.session_id,
                    }
                    .into_plugin_event(interaction.session_id),
                ));

            assertion_res
        }
    }
}

#[cfg(target_os = "windows")]
mod windows_webauthn {
    use super::{
        HardwareAssertion, SecurityKeyAlgorithm, SecurityKeyHandle, der_ecdsa_p256_to_ssh_mpint,
    };
    use pawsh_core::TransportError;
    use std::ffi::c_void;
    use std::ptr;
    use windows::Win32::Foundation::{FreeLibrary, HMODULE, HWND};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    use windows::core::{PCSTR, PCWSTR};

    // Windows WebAuthn ABI constants (webauthn.h, Windows 10 1903+ / API v2+).
    const WEBAUTHN_CLIENT_DATA_CURRENT_VERSION: u32 = 1;
    const WEBAUTHN_CREDENTIAL_CURRENT_VERSION: u32 = 1;
    const WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS_VERSION_1: u32 = 1;
    const WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM: u32 = 2;
    const WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED: u32 = 1;
    const WEBAUTHN_USER_VERIFICATION_REQUIREMENT_DISCOURAGED: u32 = 3;

    #[repr(C)]
    struct WebAuthnClientData {
        version: u32,
        client_data_json_len: u32,
        client_data_json: *mut u8,
        hash_alg_id: *const u16,
    }

    #[repr(C)]
    struct WebAuthnCredential {
        version: u32,
        id_len: u32,
        id: *mut u8,
        credential_type: *const u16,
    }

    #[repr(C)]
    struct WebAuthnCredentials {
        count: u32,
        credentials: *mut WebAuthnCredential,
    }

    #[repr(C)]
    struct WebAuthnExtensions {
        count: u32,
        extensions: *mut c_void,
    }

    #[repr(C)]
    struct WebAuthnGetAssertionOptions {
        version: u32,
        timeout_ms: u32,
        credential_list: WebAuthnCredentials,
        extensions: WebAuthnExtensions,
        authenticator_attachment: u32,
        user_verification_requirement: u32,
        flags: u32,
        // v1 ends here; compatible with all Windows 10 1903+ / Windows 11 builds.
    }

    #[repr(C)]
    struct WebAuthnAssertion {
        version: u32,
        authenticator_data_len: u32,
        authenticator_data: *mut u8,
        signature_len: u32,
        signature: *mut u8,
        credential: WebAuthnCredential,
        user_id_len: u32,
        user_id: *mut u8,
    }

    type FnGetApiVersion = unsafe extern "system" fn() -> u32;
    type FnGetAssertion = unsafe extern "system" fn(
        hwnd: HWND,
        rp_id: *const u16,
        client_data: *const WebAuthnClientData,
        options: *const WebAuthnGetAssertionOptions,
        assertion_out: *mut *mut WebAuthnAssertion,
    ) -> i32;
    type FnFreeAssertion = unsafe extern "system" fn(assertion: *mut WebAuthnAssertion);

    struct DllGuard(HMODULE);
    impl Drop for DllGuard {
        fn drop(&mut self) {
            // SAFETY: `self.0` is a valid `HMODULE` returned by `LoadLibraryW` and released once on drop.
            unsafe {
                let _ = FreeLibrary(self.0);
            }
        }
    }

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(super) fn is_webauthn_available() -> bool {
        let dll_name = to_wide_nul("webauthn.dll");
        // SAFETY: `dll_name` is a valid NUL-terminated UTF-16 string.
        let load_res = unsafe { LoadLibraryW(PCWSTR::from_raw(dll_name.as_ptr())) };
        let Ok(module) = load_res else {
            return false;
        };
        let _guard = DllGuard(module);
        // SAFETY: `module` is a valid loaded library and the symbol name is a NUL-terminated C string.
        let sym = unsafe {
            GetProcAddress(
                module,
                PCSTR::from_raw(c"WebAuthNGetApiVersionNumber".as_ptr().cast()),
            )
        };
        let Some(func) = sym else {
            return false;
        };
        // SAFETY: `WebAuthNGetApiVersionNumber` in `webauthn.dll` matches the `FnGetApiVersion` ABI.
        let get_ver: FnGetApiVersion = unsafe { std::mem::transmute(func) };
        // SAFETY: `get_ver` is a valid function pointer resolved from `webauthn.dll` with no preconditions.
        unsafe { get_ver() >= 1 }
    }

    pub(super) fn get_assertion_sync(
        handle: &SecurityKeyHandle,
        to_sign: &[u8],
        parent_hwnd: Option<isize>,
    ) -> Result<HardwareAssertion, TransportError> {
        let dll_name = to_wide_nul("webauthn.dll");
        // SAFETY: `dll_name` is a valid NUL-terminated UTF-16 string.
        let module = unsafe { LoadLibraryW(PCWSTR::from_raw(dll_name.as_ptr())) }.map_err(|e| {
            TransportError::AuthFailed(format!("Windows webauthn.dll is unavailable: {e}"))
        })?;
        let _guard = DllGuard(module);

        // SAFETY: `module` is a valid loaded library and the symbol name is a NUL-terminated C string.
        let get_assertion_sym = unsafe {
            GetProcAddress(
                module,
                PCSTR::from_raw(c"WebAuthNAuthenticatorGetAssertion".as_ptr().cast()),
            )
        }
        .ok_or_else(|| {
            TransportError::AuthFailed(
                "WebAuthNAuthenticatorGetAssertion missing in webauthn.dll".to_string(),
            )
        })?;
        // SAFETY: `module` is a valid loaded library and the symbol name is a NUL-terminated C string.
        let free_assertion_sym = unsafe {
            GetProcAddress(
                module,
                PCSTR::from_raw(c"WebAuthNFreeAssertion".as_ptr().cast()),
            )
        }
        .ok_or_else(|| {
            TransportError::AuthFailed("WebAuthNFreeAssertion missing in webauthn.dll".to_string())
        })?;

        // SAFETY: `WebAuthNAuthenticatorGetAssertion` matches the `FnGetAssertion` ABI in `webauthn.h`.
        let get_assertion: FnGetAssertion = unsafe { std::mem::transmute(get_assertion_sym) };
        // SAFETY: `WebAuthNFreeAssertion` matches the `FnFreeAssertion` ABI in `webauthn.h`.
        let free_assertion: FnFreeAssertion = unsafe { std::mem::transmute(free_assertion_sym) };

        let rp_id = to_wide_nul(&handle.application);
        let hash_alg = to_wide_nul("SHA-256");
        let cred_type = to_wide_nul("public-key");
        let mut client_bytes = to_sign.to_vec();
        let mut cred_id = handle.key_handle.clone();

        let client_data_json_len = u32::try_from(client_bytes.len()).map_err(|_| {
            TransportError::AuthFailed("FIDO2 client data payload exceeds u32 length".to_string())
        })?;
        let cred_id_len = u32::try_from(cred_id.len()).map_err(|_| {
            TransportError::AuthFailed("FIDO2 credential handle exceeds u32 length".to_string())
        })?;

        let client_data = WebAuthnClientData {
            version: WEBAUTHN_CLIENT_DATA_CURRENT_VERSION,
            client_data_json_len,
            client_data_json: client_bytes.as_mut_ptr(),
            hash_alg_id: hash_alg.as_ptr(),
        };

        let mut cred = WebAuthnCredential {
            version: WEBAUTHN_CREDENTIAL_CURRENT_VERSION,
            id_len: cred_id_len,
            id: cred_id.as_mut_ptr(),
            credential_type: cred_type.as_ptr(),
        };

        let options = WebAuthnGetAssertionOptions {
            version: WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS_VERSION_1,
            timeout_ms: 60_000,
            credential_list: WebAuthnCredentials {
                count: 1,
                credentials: &raw mut cred,
            },
            extensions: WebAuthnExtensions {
                count: 0,
                extensions: ptr::null_mut(),
            },
            authenticator_attachment: WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM,
            user_verification_requirement: if handle.requires_user_verification() {
                WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED
            } else {
                WEBAUTHN_USER_VERIFICATION_REQUIREMENT_DISCOURAGED
            },
            flags: 0,
        };

        let hwnd = match parent_hwnd {
            Some(raw) if raw != 0 => HWND(raw as *mut c_void),
            _ => {
                // SAFETY: `GetForegroundWindow` requires no special preconditions.
                unsafe { GetForegroundWindow() }
            }
        };

        let mut assertion_ptr: *mut WebAuthnAssertion = ptr::null_mut();
        // SAFETY: All pointers, wide strings, and buffers remain valid for the duration of the FFI call.
        let hr = unsafe {
            get_assertion(
                hwnd,
                rp_id.as_ptr(),
                &raw const client_data,
                &raw const options,
                &raw mut assertion_ptr,
            )
        };
        if hr != 0 || assertion_ptr.is_null() {
            return Err(TransportError::AuthFailed(format!(
                "FIDO2 hardware key assertion failed (HRESULT 0x{:08x})",
                hr.cast_unsigned()
            )));
        }

        // SAFETY: `assertion_ptr` succeeded and is freed immediately before returning.
        unsafe {
            let a = &*assertion_ptr;
            let auth_data = if a.authenticator_data.is_null() {
                &[]
            } else {
                std::slice::from_raw_parts(a.authenticator_data, a.authenticator_data_len as usize)
            };
            let sig_bytes = if a.signature.is_null() {
                &[]
            } else {
                std::slice::from_raw_parts(a.signature, a.signature_len as usize)
            };
            let parsed = parse_webauthn_assertion(handle.algorithm, auth_data, sig_bytes);
            free_assertion(assertion_ptr);
            parsed
        }
    }

    fn parse_webauthn_assertion(
        algorithm: SecurityKeyAlgorithm,
        auth_data: &[u8],
        raw_sig: &[u8],
    ) -> Result<HardwareAssertion, TransportError> {
        if auth_data.len() < 37 {
            return Err(TransportError::AuthFailed(
                "FIDO2 authenticatorData shorter than 37 bytes".to_string(),
            ));
        }
        let flags = auth_data[32];
        let counter =
            u32::from_be_bytes([auth_data[33], auth_data[34], auth_data[35], auth_data[36]]);
        let signature_blob = match algorithm {
            SecurityKeyAlgorithm::Ed25519 => raw_sig.to_vec(),
            SecurityKeyAlgorithm::EcdsaNistP256 => der_ecdsa_p256_to_ssh_mpint(raw_sig)?,
        };
        Ok(HardwareAssertion {
            signature_blob,
            flags,
            counter,
        })
    }
}

/// Deterministic mock [`Fido2Provider`] for unit and loopback SSH tests.
///
/// Can either return a fixed [`HardwareAssertion`] or sign with a real in-memory
/// Ed25519 signing key following OpenSSH `PROTOCOL.u2f` (`SHA-256(app) || flags || counter || SHA-256(to_sign)`).
pub struct MockFido2Provider {
    signing_key_bytes: Option<[u8; 32]>,
    counter: std::sync::atomic::AtomicU32,
    flags: u8,
    fail_error: Option<String>,
}

impl MockFido2Provider {
    /// Creates a real cryptographic Ed25519 FIDO2 mock signer using `seed` (32 bytes)
    /// that produces valid `sk-ssh-ed25519@openssh.com` signatures verifiable by `russh::server`!
    pub fn with_ed25519_seed(seed: [u8; 32], flags: u8) -> Self {
        Self {
            signing_key_bytes: Some(seed),
            counter: std::sync::atomic::AtomicU32::new(1),
            flags,
            fail_error: None,
        }
    }

    /// Generates a deterministic mock FIDO2 `sk-ssh-ed25519@openssh.com` keypair, its matching
    /// [`SecurityKeyHandle`], and OpenSSH private key file contents for end-to-end tests.
    pub fn with_generated_ed25519(application: &str) -> (Self, SecurityKeyHandle, String) {
        let seed = [0x4Au8; 32];
        let kp = ssh_key::private::Ed25519Keypair::from_seed(&seed);
        let pub_sk = ssh_key::public::SkEd25519::new(kp.public, application);
        let priv_sk = ssh_key::private::SkEd25519::new(
            pub_sk,
            SK_FLAG_USER_PRESENCE_REQD,
            vec![0x11, 0x22, 0x33, 0x44],
        )
        .expect("valid mock sk-ed25519 key");
        let priv_key = PrivateKey::new(KeypairData::SkEd25519(priv_sk), "mock-yubikey")
            .expect("valid private key");
        let handle = SecurityKeyHandle::from_private_key(&priv_key).expect("sk handle");
        let pem = priv_key
            .to_openssh(ssh_key::LineEnding::LF)
            .expect("openssh pem")
            .to_string();
        let provider = Self::with_ed25519_seed(seed, SK_FLAG_USER_PRESENCE_REQD);
        (provider, handle, pem)
    }

    pub fn failing(reason: impl Into<String>) -> Self {
        Self {
            signing_key_bytes: None,
            counter: std::sync::atomic::AtomicU32::new(0),
            flags: SK_FLAG_USER_PRESENCE_REQD,
            fail_error: Some(reason.into()),
        }
    }
}

#[async_trait]
impl Fido2Provider for MockFido2Provider {
    fn provider_name(&self) -> &'static str {
        "Mock FIDO2 Provider"
    }

    fn is_available(&self) -> bool {
        true
    }

    async fn get_assertion(
        &self,
        handle: &SecurityKeyHandle,
        to_sign: &[u8],
        _pin: Option<&SecretString>,
        _parent_hwnd: Option<isize>,
    ) -> Result<HardwareAssertion, TransportError> {
        if let Some(ref err) = self.fail_error {
            return Err(TransportError::AuthFailed(err.clone()));
        }
        let counter = self
            .counter
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let flags = self.flags;

        if let Some(seed) = self.signing_key_bytes {
            use sha2::{Digest, Sha256};
            // OpenSSH PROTOCOL.u2f signed payload: SHA256(application) || flags || BE32(counter) || SHA256(to_sign)
            let app_hash = Sha256::digest(handle.application.as_bytes());
            let msg_hash = Sha256::digest(to_sign);
            let mut u2f_blob = Vec::with_capacity(32 + 1 + 4 + 32);
            u2f_blob.extend_from_slice(&app_hash);
            u2f_blob.push(flags);
            u2f_blob.extend_from_slice(&counter.to_be_bytes());
            u2f_blob.extend_from_slice(&msg_hash);

            let kp = ssh_key::private::Ed25519Keypair::from_seed(&seed);
            let priv_key = PrivateKey::new(KeypairData::Ed25519(kp), "")
                .map_err(|e| TransportError::AuthFailed(e.to_string()))?;
            let sig: ssh_key::Signature =
                russh::keys::signature::Signer::try_sign(&priv_key, &u2f_blob)
                    .map_err(|e| TransportError::AuthFailed(e.to_string()))?;
            Ok(HardwareAssertion {
                signature_blob: sig.as_bytes().to_vec(),
                flags,
                counter,
            })
        } else {
            Ok(HardwareAssertion {
                signature_blob: vec![0xAB; 64],
                flags,
                counter,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssh_key::public::SkEd25519 as PublicSkEd25519;

    #[test]
    fn converts_der_ecdsa_p256_signature_to_ssh_mpint() {
        // DER SEQUENCE { INTEGER r (MSB 0x80 => needs 0x00 pad), INTEGER s (0x01, 0x02) }
        let der = [
            0x30, 0x09, // SEQUENCE len 9
            0x02, 0x03, 0x00, 0x80, 0x01, // INTEGER r = 0x8001
            0x02, 0x02, 0x01, 0x02, // INTEGER s = 0x0102
        ];
        let ssh = der_ecdsa_p256_to_ssh_mpint(&der).unwrap();
        assert_eq!(
            ssh,
            vec![
                0, 0, 0, 3, 0x00, 0x80, 0x01, // mpint r
                0, 0, 0, 2, 0x01, 0x02, // mpint s
            ]
        );
    }

    #[test]
    fn extracts_security_key_handle_and_formats_sk_signature_trailer() {
        let seed = [7u8; 32];
        let kp = ssh_key::private::Ed25519Keypair::from_seed(&seed);
        let pub_sk = PublicSkEd25519::new(kp.public, "ssh:");
        let priv_sk = ssh_key::private::SkEd25519::new(
            pub_sk,
            SK_FLAG_USER_PRESENCE_REQD | SK_FLAG_USER_VERIFICATION_REQD,
            vec![1, 2, 3, 4],
        )
        .unwrap();
        let pk = PrivateKey::new(KeypairData::SkEd25519(priv_sk), "yubikey").unwrap();

        let sk_handle = SecurityKeyHandle::from_private_key(&pk).expect("extract SK handle");
        assert_eq!(sk_handle.algorithm, SecurityKeyAlgorithm::Ed25519);
        assert_eq!(sk_handle.application, "ssh:");
        assert!(sk_handle.requires_user_verification());
        assert_eq!(sk_handle.key_handle, vec![1, 2, 3, 4]);

        let assertion = HardwareAssertion {
            signature_blob: vec![0x42; 64],
            flags: 0x05,
            counter: 42,
        };
        let mut buf = b"prefix".to_vec();
        append_sk_signature_to_buffer(SecurityKeyAlgorithm::Ed25519, &assertion, &mut buf).unwrap();
        let suffix = &buf[6..];
        let outer_len = u32::from_be_bytes(suffix[0..4].try_into().unwrap()) as usize;
        assert_eq!(outer_len, suffix.len() - 4);
        assert_eq!(suffix[suffix.len() - 5], 0x05);
        assert_eq!(
            u32::from_be_bytes(suffix[suffix.len() - 4..].try_into().unwrap()),
            42
        );
    }
}
