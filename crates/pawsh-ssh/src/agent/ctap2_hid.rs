//! Pure-Rust FIDO2 CTAP2 over USB HID (`CTAPHID`) framing, protocol engine, and native OS
//! HID transports for macOS (`IOKit.framework` `IOHIDManager` direct FFI) and Linux
//! (`/dev/hidraw*` + sysfs USB HID Report Descriptor parser).
//!
//! Zero C/C++/CMake/libhidapi build dependencies:
//! - CTAPHID packet segmentation & reassembly (`INIT`, `CBOR`, `KEEPALIVE`, `CANCEL`, `ERROR`)
//! - CTAP2 canonical CBOR commands (`authenticatorGetInfo`, `authenticatorClientPin` Protocol 1 & 2,
//!   `authenticatorGetAssertion`) using `ring` (ECDH P-256, SHA-256, HMAC-SHA-256, HKDF-SHA-256)
//!   and pure-Rust `aes` (AES-256-CBC with zeroized key/scratch buffers)
//! - Live touch (`KEEPALIVE(UPNEEDED)`) callback & mid-flight cancellation (`CTAPHID_CANCEL`)
//! - Strict packet length, sequence number, CID, and timeout validation.

use crate::agent::ctap2_cbor::{
    CborError, CborValue, decode as cbor_decode, encode_canonical, encode_cose_p256_key,
    parse_cose_p256_key,
};
use crate::agent::fido2::{
    HardwareAssertion, SecurityKeyAlgorithm, SecurityKeyHandle, der_ecdsa_p256_to_ssh_mpint,
};
use crate::credentials::SecretString;
use aes::Aes256;
use aes::cipher::{Array, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use pawsh_core::TransportError;
use ring::agreement::{self, ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey};
use ring::digest;
use ring::hkdf;
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use thiserror::Error;
use zeroize::{Zeroize, Zeroizing};

/// Standard USB HID packet size for FIDO CTAPHID (64 bytes).
pub const HID_REPORT_LEN: usize = 64;

/// Maximum CTAPHID payload bytes per FIDO CTAP 2.1 §11.2.4 (`57 + 128 * 59 = 7609`).
pub const MAX_CTAPHID_PAYLOAD: usize = 7609;

/// Broadcast Channel ID used for `CTAPHID_INIT`.
pub const CTAPHID_BROADCAST_CID: u32 = 0xFFFF_FFFF;

/// FIDO Alliance HID Usage Page (`0xF1D0`).
pub const FIDO_USAGE_PAGE: u16 = 0xF1D0;

/// FIDO U2F/CTAP2 HID Usage (`0x01`).
pub const FIDO_USAGE_U2F: u16 = 0x01;

// CTAPHID commands (without the 0x80 init bit).
pub const CTAPHID_PING: u8 = 0x01;
pub const CTAPHID_INIT: u8 = 0x06;
pub const CTAPHID_WINK: u8 = 0x08;
pub const CTAPHID_CBOR: u8 = 0x10;
pub const CTAPHID_CANCEL: u8 = 0x11;
pub const CTAPHID_KEEPALIVE: u8 = 0x3B;
pub const CTAPHID_ERROR: u8 = 0x3F;

// CTAPHID_KEEPALIVE status codes.
pub const KEEPALIVE_STATUS_PROCESSING: u8 = 0x01;
pub const KEEPALIVE_STATUS_UPNEEDED: u8 = 0x02;

// CTAPHID_ERROR codes.
pub const ERR_INVALID_CMD: u8 = 0x01;
pub const ERR_INVALID_PAR: u8 = 0x02;
pub const ERR_INVALID_LEN: u8 = 0x03;
pub const ERR_INVALID_SEQ: u8 = 0x04;
pub const ERR_MSG_TIMEOUT: u8 = 0x05;
pub const ERR_CHANNEL_BUSY: u8 = 0x06;
pub const ERR_LOCK_REQUIRED: u8 = 0x0A;
pub const ERR_INVALID_CHANNEL: u8 = 0x0B;
pub const ERR_OTHER: u8 = 0x7F;

// CTAP2 command bytes.
pub const CTAP2_CMD_GET_ASSERTION: u8 = 0x02;
pub const CTAP2_CMD_GET_INFO: u8 = 0x04;
pub const CTAP2_CMD_CLIENT_PIN: u8 = 0x06;

// CTAP2 status codes.
pub const CTAP2_OK: u8 = 0x00;
pub const CTAP2_ERR_OPERATION_DENIED: u8 = 0x27;
pub const CTAP2_ERR_KEEPALIVE_CANCEL: u8 = 0x2D;
pub const CTAP2_ERR_NO_CREDENTIALS: u8 = 0x2E;
pub const CTAP2_ERR_PIN_INVALID: u8 = 0x31;
pub const CTAP2_ERR_PIN_BLOCKED: u8 = 0x32;
pub const CTAP2_ERR_PIN_AUTH_INVALID: u8 = 0x33;
pub const CTAP2_ERR_PIN_AUTH_BLOCKED: u8 = 0x34;
pub const CTAP2_ERR_PIN_NOT_SET: u8 = 0x35;
pub const CTAP2_ERR_PIN_REQUIRED: u8 = 0x36;
pub const CTAP2_ERR_UV_INVALID: u8 = 0x3F;

// CTAP2 ClientPin subCommands.
const CLIENT_PIN_GET_KEY_AGREEMENT: u64 = 0x02;
const CLIENT_PIN_GET_PIN_TOKEN: u64 = 0x05;
const CLIENT_PIN_GET_PIN_UV_AUTH_TOKEN_WITH_PERMISSIONS: u64 = 0x09;
const CLIENT_PIN_PERMISSION_GET_ASSERTION: u64 = 0x02;

/// Default total timeout waiting for a CTAP2 assertion (including user touch).
pub const DEFAULT_ASSERTION_TIMEOUT: Duration = Duration::from_secs(60);

/// Default timeout for non-interactive CTAP2 control commands (`INIT`, `GetInfo`, `ClientPin`).
pub const DEFAULT_CONTROL_TIMEOUT: Duration = Duration::from_secs(5);

/// Per-poll read slice so cancellation flags are checked promptly while waiting for touch.
const READ_POLL_SLICE: Duration = Duration::from_millis(100);

/// Structured errors returned by the pure-Rust CTAP2 HID protocol stack.
#[derive(Debug, Error)]
pub enum Ctap2Error {
    #[error("no FIDO2 USB security key found")]
    NoDevice,
    #[error("FIDO2 HID I/O error: {0}")]
    Io(String),
    #[error("FIDO2 operation timed out")]
    Timeout,
    #[error("FIDO2 operation cancelled by user")]
    Cancelled,
    #[error("corrupted CTAPHID packet: {0}")]
    CorruptedPacket(String),
    #[error("CTAPHID transport error 0x{0:02x}")]
    HidError(u8),
    #[error("CTAP2 CBOR error: {0}")]
    Cbor(#[from] CborError),
    #[error("FIDO2 authenticator requires a PIN")]
    PinRequired,
    #[error("FIDO2 PIN is incorrect")]
    PinInvalid,
    #[error("FIDO2 PIN is blocked (reinsert security key or reset PIN)")]
    PinBlocked,
    #[error("FIDO2 PIN authentication temporarily blocked (reinsert security key)")]
    PinAuthBlocked,
    #[error("FIDO2 credential not found on this security key")]
    NoCredentials,
    #[error("FIDO2 operation denied on security key")]
    OperationDenied,
    #[error("CTAP2 authenticator returned status 0x{0:02x}")]
    CtapStatus(u8),
    #[error("FIDO2 cryptographic error: {0}")]
    Crypto(String),
}

impl From<Ctap2Error> for TransportError {
    fn from(err: Ctap2Error) -> Self {
        Self::AuthFailed(err.to_string())
    }
}

/// Low-level 64-byte HID packet transport abstraction implemented by Linux `hidraw`,
/// macOS `IOHIDDevice`, and deterministic unit-test mocks.
pub trait CtapHidTransport: Send {
    fn device_name(&self) -> &str;
    fn write_packet(&mut self, packet: &[u8; HID_REPORT_LEN]) -> Result<(), Ctap2Error>;
    /// Reads the next 64-byte HID input report within `timeout`, or returns `Ok(None)` on timeout.
    fn read_packet(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<[u8; HID_REPORT_LEN]>, Ctap2Error>;
}

/// Runtime callbacks & cancellation hooks passed into a CTAP2 assertion exchange.
pub struct Ctap2Hooks {
    /// Set to `true` by the UI/transport to cancel an in-flight assertion (sends `CTAPHID_CANCEL`).
    pub cancel: Arc<AtomicBool>,
    /// Invoked once when the security key reports `CTAPHID_KEEPALIVE(UPNEEDED)`.
    pub on_touch_required: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Total timeout for the assertion exchange (including waiting for physical touch).
    pub assertion_timeout: Duration,
    /// Timeout for non-interactive control exchanges (`INIT`, `GetInfo`, `ClientPin`).
    pub control_timeout: Duration,
}

impl Default for Ctap2Hooks {
    fn default() -> Self {
        Self {
            cancel: Arc::new(AtomicBool::new(false)),
            on_touch_required: None,
            assertion_timeout: DEFAULT_ASSERTION_TIMEOUT,
            control_timeout: DEFAULT_CONTROL_TIMEOUT,
        }
    }
}

/// Decoded subset of `authenticatorGetInfo` capabilities needed for SSH `GetAssertion` & PIN auth.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthenticatorInfo {
    pub versions: Vec<String>,
    pub client_pin: Option<bool>,
    pub pin_uv_auth_token: bool,
    pub built_in_uv: Option<bool>,
    pub pin_uv_auth_protocols: Vec<u64>,
}

impl AuthenticatorInfo {
    /// Selects the highest mutually supported CTAP2 PIN/UV auth protocol (`2` or `1`).
    pub fn preferred_pin_protocol(&self) -> PinProtocolVersion {
        if self.pin_uv_auth_protocols.contains(&2) {
            PinProtocolVersion::V2
        } else {
            PinProtocolVersion::V1
        }
    }
}

/// Supported FIDO CTAP2 PIN/UV authentication protocol versions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinProtocolVersion {
    V1,
    V2,
}

impl PinProtocolVersion {
    #[inline]
    pub const fn wire_id(self) -> u64 {
        match self {
            Self::V1 => 1,
            Self::V2 => 2,
        }
    }
}

/// Pure-Rust CTAP2 HID session speaking CTAPHID + CTAP2 CBOR over any [`CtapHidTransport`].
pub struct Ctap2Client<T: CtapHidTransport> {
    transport: T,
    cid: u32,
    rng: SystemRandom,
}

impl<T: CtapHidTransport> Ctap2Client<T> {
    /// Allocates a CTAPHID channel via `CTAPHID_INIT` and returns a ready [`Ctap2Client`].
    pub fn open(mut transport: T, timeout: Duration) -> Result<Self, Ctap2Error> {
        let rng = SystemRandom::new();
        let mut nonce = [0u8; 8];
        rng.fill(&mut nonce).map_err(|_| {
            Ctap2Error::Crypto("OS CSPRNG unavailable for CTAPHID nonce".to_string())
        })?;

        write_ctaphid_message(&mut transport, CTAPHID_BROADCAST_CID, CTAPHID_INIT, &nonce)?;

        let deadline = Instant::now() + timeout;
        let cancel = AtomicBool::new(false);
        loop {
            let (cmd, payload) = read_ctaphid_message(
                &mut transport,
                CTAPHID_BROADCAST_CID,
                deadline,
                &cancel,
                None,
            )?;
            if cmd != CTAPHID_INIT {
                return Err(Ctap2Error::CorruptedPacket(format!(
                    "expected CTAPHID_INIT response (0x{CTAPHID_INIT:02x}), got 0x{cmd:02x}"
                )));
            }
            if payload.len() < 17 {
                return Err(Ctap2Error::CorruptedPacket(format!(
                    "CTAPHID_INIT response too short ({} bytes, expected >= 17)",
                    payload.len()
                )));
            }
            if payload[0..8] != nonce {
                // Another application's INIT response on the broadcast channel; ignore until deadline.
                continue;
            }
            let cid = u32::from_be_bytes([payload[8], payload[9], payload[10], payload[11]]);
            if cid == 0 || cid == CTAPHID_BROADCAST_CID {
                return Err(Ctap2Error::CorruptedPacket(format!(
                    "authenticator returned invalid CID 0x{cid:08x}"
                )));
            }
            return Ok(Self {
                transport,
                cid,
                rng,
            });
        }
    }

    #[inline]
    pub const fn channel_id(&self) -> u32 {
        self.cid
    }

    #[inline]
    pub fn device_name(&self) -> &str {
        self.transport.device_name()
    }

    /// Queries `authenticatorGetInfo (0x04)` to discover CTAP2 versions and PIN/UV capabilities.
    pub fn get_info(
        &mut self,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<AuthenticatorInfo, Ctap2Error> {
        let resp = self.cbor_exchange(&[CTAP2_CMD_GET_INFO], timeout, cancel, None)?;
        if resp.is_empty() {
            return Ok(AuthenticatorInfo::default());
        }
        let val = cbor_decode(&resp)?;
        let versions = val
            .map_get_int(1)
            .and_then(CborValue::as_array)
            .map_or_default(|arr| {
                arr.iter()
                    .filter_map(CborValue::as_text)
                    .map(ToString::to_string)
                    .collect()
            });

        let options = val.map_get_int(4);
        let client_pin = options
            .and_then(|o| o.map_get_text("clientPin"))
            .and_then(CborValue::as_bool);
        let pin_uv_auth_token = options
            .and_then(|o| o.map_get_text("pinUvAuthToken"))
            .and_then(CborValue::as_bool)
            .unwrap_or(false);
        let built_in_uv = options
            .and_then(|o| o.map_get_text("uv"))
            .and_then(CborValue::as_bool);

        let pin_uv_auth_protocols = val
            .map_get_int(6)
            .and_then(CborValue::as_array)
            .map_or_default(|arr| arr.iter().filter_map(CborValue::as_u64).collect());

        Ok(AuthenticatorInfo {
            versions,
            client_pin,
            pin_uv_auth_token,
            built_in_uv,
            pin_uv_auth_protocols,
        })
    }

    /// Performs `authenticatorClientPin` (`getKeyAgreement` + `getPinToken` / `getPinUvAuthToken`)
    /// using ephemeral P-256 ECDH, AES-256-CBC, and HMAC-SHA-256, returning `(pinUvAuthParam, proto)`.
    pub fn obtain_pin_uv_auth_param(
        &mut self,
        info: &AuthenticatorInfo,
        rp_id: &str,
        client_data_hash: &[u8; 32],
        pin: &SecretString,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<(Vec<u8>, PinProtocolVersion), Ctap2Error> {
        let proto = info.preferred_pin_protocol();

        // 1. authenticatorClientPin(getKeyAgreement = 0x02)
        let ka_req = encode_canonical(&CborValue::Map(vec![
            (CborValue::int(1), CborValue::Unsigned(proto.wire_id())),
            (
                CborValue::int(2),
                CborValue::Unsigned(CLIENT_PIN_GET_KEY_AGREEMENT),
            ),
        ]));
        let mut ka_cmd = Vec::with_capacity(1 + ka_req.len());
        ka_cmd.push(CTAP2_CMD_CLIENT_PIN);
        ka_cmd.extend_from_slice(&ka_req);
        let ka_resp_bytes = self.cbor_exchange(&ka_cmd, timeout, cancel, None)?;
        let ka_resp = cbor_decode(&ka_resp_bytes)?;
        let peer_cose = ka_resp.map_get_int(1).ok_or_else(|| {
            Ctap2Error::CorruptedPacket("ClientPin getKeyAgreement missing keyAgreement".into())
        })?;
        let peer_sec1 = parse_cose_p256_key(peer_cose)
            .map_err(|msg| Ctap2Error::CorruptedPacket(msg.to_string()))?;

        // 2. Ephemeral P-256 ECDH keypair + shared secret derivation (ring)
        let ephemeral = EphemeralPrivateKey::generate(&ECDH_P256, &self.rng).map_err(|_| {
            Ctap2Error::Crypto("failed to generate ephemeral P-256 ECDH keypair".to_string())
        })?;
        let our_pub = ephemeral.compute_public_key().map_err(|_| {
            Ctap2Error::Crypto("failed to compute ephemeral P-256 public key".to_string())
        })?;
        let our_cose = encode_cose_p256_key(our_pub.as_ref())
            .map_err(|msg| Ctap2Error::Crypto(msg.to_string()))?;

        let shared_z: Zeroizing<Vec<u8>> = agreement::agree_ephemeral(
            ephemeral,
            &UnparsedPublicKey::new(&ECDH_P256, &peer_sec1),
            |z| Zeroizing::new(z.to_vec()),
        )
        .map_err(|_| Ctap2Error::Crypto("P-256 ECDH shared secret agreement failed".to_string()))?;

        let keys = PinProtocolKeys::derive(proto, &shared_z)?;

        // 3. pinHash = LEFT(SHA-256(pin_utf8), 16), encrypted with shared AES-256-CBC key
        let pin_digest = digest::digest(&digest::SHA256, pin.expose().as_bytes());
        let mut pin_hash_16 = Zeroizing::new([0u8; 16]);
        pin_hash_16.copy_from_slice(&pin_digest.as_ref()[..16]);
        let pin_hash_enc = keys.encrypt(&self.rng, pin_hash_16.as_slice())?;

        let use_permissions = info.pin_uv_auth_token;
        let sub_cmd = if use_permissions {
            CLIENT_PIN_GET_PIN_UV_AUTH_TOKEN_WITH_PERMISSIONS
        } else {
            CLIENT_PIN_GET_PIN_TOKEN
        };

        let mut token_map = vec![
            (CborValue::int(1), CborValue::Unsigned(proto.wire_id())),
            (CborValue::int(2), CborValue::Unsigned(sub_cmd)),
            (CborValue::int(3), our_cose),
            (CborValue::int(6), CborValue::Bytes(pin_hash_enc)),
        ];
        if use_permissions {
            token_map.push((
                CborValue::int(9),
                CborValue::Unsigned(CLIENT_PIN_PERMISSION_GET_ASSERTION),
            ));
            token_map.push((CborValue::int(10), CborValue::Text(rp_id.to_string())));
        }

        let token_req = encode_canonical(&CborValue::Map(token_map));
        let mut token_cmd = Vec::with_capacity(1 + token_req.len());
        token_cmd.push(CTAP2_CMD_CLIENT_PIN);
        token_cmd.extend_from_slice(&token_req);

        let token_resp_bytes = self.cbor_exchange(&token_cmd, timeout, cancel, None)?;
        let token_resp = cbor_decode(&token_resp_bytes)?;
        let enc_token = token_resp
            .map_get_int(2)
            .and_then(CborValue::as_bytes)
            .ok_or_else(|| {
                Ctap2Error::CorruptedPacket("ClientPin response missing pinToken".into())
            })?;

        let pin_token = keys.decrypt(enc_token)?;
        let pin_uv_auth_param = authenticate_pin_token(proto, &pin_token, client_data_hash);
        Ok((pin_uv_auth_param, proto))
    }

    /// Executes `authenticatorGetAssertion (0x02)` for an OpenSSH `sk-*` security key handle.
    ///
    /// Computes `clientDataHash = SHA-256(to_sign)` per OpenSSH `PROTOCOL.u2f`, handles
    /// `KEEPALIVE(UPNEEDED)` touch notifications, mid-flight `CTAPHID_CANCEL`, and optional
    /// `pinUvAuthParam` authentication.
    pub fn get_assertion(
        &mut self,
        handle: &SecurityKeyHandle,
        to_sign: &[u8],
        pin: Option<&SecretString>,
        hooks: &Ctap2Hooks,
    ) -> Result<HardwareAssertion, Ctap2Error> {
        if hooks.cancel.load(Ordering::Acquire) {
            return Err(Ctap2Error::Cancelled);
        }
        let info = self.get_info(hooks.control_timeout, &hooks.cancel)?;
        let client_data_digest = digest::digest(&digest::SHA256, to_sign);
        let mut client_data_hash = [0u8; 32];
        client_data_hash.copy_from_slice(client_data_digest.as_ref());

        // If a PIN was provided (or handle requires UV and device uses clientPin), authenticate first.
        let pin_auth = if let Some(pin_secret) = pin {
            Some(self.obtain_pin_uv_auth_param(
                &info,
                &handle.application,
                &client_data_hash,
                pin_secret,
                hooks.control_timeout,
                &hooks.cancel,
            )?)
        } else if handle.requires_user_verification()
            && info.client_pin == Some(true)
            && info.built_in_uv != Some(true)
        {
            return Err(Ctap2Error::PinRequired);
        } else {
            None
        };

        let mut options_entries = vec![(CborValue::Text("up".into()), CborValue::Bool(true))];
        // CTAP2 spec: only set `uv: true` when using built-in UV (biometric), NEVER alongside pinUvAuthParam.
        if handle.requires_user_verification()
            && pin_auth.is_none()
            && info.built_in_uv == Some(true)
        {
            options_entries.push((CborValue::Text("uv".into()), CborValue::Bool(true)));
        }

        let allow_entry = CborValue::Map(vec![
            (
                CborValue::Text("id".into()),
                CborValue::Bytes(handle.key_handle.clone()),
            ),
            (
                CborValue::Text("type".into()),
                CborValue::Text("public-key".into()),
            ),
        ]);

        let mut req_map = vec![
            (
                CborValue::int(1),
                CborValue::Text(handle.application.clone()),
            ),
            (
                CborValue::int(2),
                CborValue::Bytes(client_data_hash.to_vec()),
            ),
            (CborValue::int(3), CborValue::Array(vec![allow_entry])),
            (CborValue::int(5), CborValue::Map(options_entries)),
        ];

        if let Some((param, proto)) = pin_auth {
            req_map.push((CborValue::int(6), CborValue::Bytes(param)));
            req_map.push((CborValue::int(7), CborValue::Unsigned(proto.wire_id())));
        }

        let encoded = encode_canonical(&CborValue::Map(req_map));
        let mut cbor_cmd = Vec::with_capacity(1 + encoded.len());
        cbor_cmd.push(CTAP2_CMD_GET_ASSERTION);
        cbor_cmd.extend_from_slice(&encoded);

        let resp_bytes = self.cbor_exchange(
            &cbor_cmd,
            hooks.assertion_timeout,
            &hooks.cancel,
            hooks.on_touch_required.as_deref(),
        )?;
        parse_get_assertion_response(handle.algorithm, &resp_bytes)
    }

    fn cbor_exchange(
        &mut self,
        cbor_payload: &[u8],
        timeout: Duration,
        cancel: &AtomicBool,
        on_touch_required: Option<&(dyn Fn() + Send + Sync)>,
    ) -> Result<Vec<u8>, Ctap2Error> {
        if cancel.load(Ordering::Acquire) {
            return Err(Ctap2Error::Cancelled);
        }
        write_ctaphid_message(&mut self.transport, self.cid, CTAPHID_CBOR, cbor_payload)?;

        let deadline = Instant::now() + timeout;
        let (cmd, payload) = match read_ctaphid_message(
            &mut self.transport,
            self.cid,
            deadline,
            cancel,
            on_touch_required,
        ) {
            Ok(pair) => pair,
            Err(Ctap2Error::Cancelled) => {
                // Best-effort CTAPHID_CANCEL so the security key stops blinking immediately.
                let _ = write_ctaphid_message(&mut self.transport, self.cid, CTAPHID_CANCEL, &[]);
                return Err(Ctap2Error::Cancelled);
            }
            Err(err) => return Err(err),
        };

        if cmd != CTAPHID_CBOR {
            return Err(Ctap2Error::CorruptedPacket(format!(
                "expected CTAPHID_CBOR response (0x{CTAPHID_CBOR:02x}), got 0x{cmd:02x}"
            )));
        }
        let (&status, body) = payload.split_first().ok_or_else(|| {
            Ctap2Error::CorruptedPacket("empty CTAPHID_CBOR response payload".to_string())
        })?;
        if status != CTAP2_OK {
            return Err(map_ctap2_status(status));
        }
        Ok(body.to_vec())
    }
}

fn map_ctap2_status(status: u8) -> Ctap2Error {
    match status {
        CTAP2_ERR_PIN_REQUIRED | CTAP2_ERR_PIN_AUTH_INVALID => Ctap2Error::PinRequired,
        CTAP2_ERR_PIN_INVALID | CTAP2_ERR_UV_INVALID => Ctap2Error::PinInvalid,
        CTAP2_ERR_PIN_BLOCKED => Ctap2Error::PinBlocked,
        CTAP2_ERR_PIN_AUTH_BLOCKED => Ctap2Error::PinAuthBlocked,
        CTAP2_ERR_NO_CREDENTIALS => Ctap2Error::NoCredentials,
        CTAP2_ERR_OPERATION_DENIED => Ctap2Error::OperationDenied,
        CTAP2_ERR_KEEPALIVE_CANCEL => Ctap2Error::Cancelled,
        other => Ctap2Error::CtapStatus(other),
    }
}

/// Parses a CTAP2 `authenticatorGetAssertion` CBOR response map (`2: authData`, `3: signature`)
/// into a Pawsh [`HardwareAssertion`] formatted for OpenSSH `PROTOCOL.u2f`.
pub fn parse_get_assertion_response(
    algorithm: SecurityKeyAlgorithm,
    cbor_bytes: &[u8],
) -> Result<HardwareAssertion, Ctap2Error> {
    let val = cbor_decode(cbor_bytes)?;
    let auth_data = val
        .map_get_int(2)
        .and_then(CborValue::as_bytes)
        .ok_or_else(|| {
            Ctap2Error::CorruptedPacket("GetAssertion response missing authData".to_string())
        })?;
    let raw_sig = val
        .map_get_int(3)
        .and_then(CborValue::as_bytes)
        .ok_or_else(|| {
            Ctap2Error::CorruptedPacket("GetAssertion response missing signature".to_string())
        })?;

    if auth_data.len() < 37 {
        return Err(Ctap2Error::CorruptedPacket(format!(
            "GetAssertion authData shorter than 37 bytes ({} bytes)",
            auth_data.len()
        )));
    }
    let flags = auth_data[32];
    let counter = u32::from_be_bytes([auth_data[33], auth_data[34], auth_data[35], auth_data[36]]);
    let signature_blob = match algorithm {
        SecurityKeyAlgorithm::Ed25519 => {
            if raw_sig.len() != 64 {
                return Err(Ctap2Error::CorruptedPacket(format!(
                    "expected 64-byte Ed25519 signature, got {} bytes",
                    raw_sig.len()
                )));
            }
            raw_sig.to_vec()
        }
        SecurityKeyAlgorithm::EcdsaNistP256 => der_ecdsa_p256_to_ssh_mpint(raw_sig)
            .map_err(|e| Ctap2Error::CorruptedPacket(e.to_string()))?,
    };

    Ok(HardwareAssertion {
        signature_blob,
        flags,
        counter,
    })
}

/// Segments `payload` into 64-byte CTAPHID initialization + continuation packets and writes them.
pub fn write_ctaphid_message<T: CtapHidTransport>(
    transport: &mut T,
    cid: u32,
    cmd: u8,
    payload: &[u8],
) -> Result<(), Ctap2Error> {
    if payload.len() > MAX_CTAPHID_PAYLOAD {
        return Err(Ctap2Error::CorruptedPacket(format!(
            "CTAPHID outgoing payload {} exceeds limit {MAX_CTAPHID_PAYLOAD}",
            payload.len()
        )));
    }
    let bcnt = u16::try_from(payload.len()).map_err(|_| {
        Ctap2Error::CorruptedPacket("CTAPHID outgoing payload exceeds u16 length".to_string())
    })?;

    let mut init_pkt = [0u8; HID_REPORT_LEN];
    init_pkt[0..4].copy_from_slice(&cid.to_be_bytes());
    init_pkt[4] = 0x80 | (cmd & 0x7F);
    init_pkt[5..7].copy_from_slice(&bcnt.to_be_bytes());
    let first_chunk = payload.len().min(HID_REPORT_LEN - 7);
    init_pkt[7..7 + first_chunk].copy_from_slice(&payload[..first_chunk]);
    transport.write_packet(&init_pkt)?;

    let mut offset = first_chunk;
    let mut seq: u8 = 0;
    while offset < payload.len() {
        if seq > 0x7F {
            return Err(Ctap2Error::CorruptedPacket(
                "CTAPHID outgoing packet sequence overflow".to_string(),
            ));
        }
        let mut cont_pkt = [0u8; HID_REPORT_LEN];
        cont_pkt[0..4].copy_from_slice(&cid.to_be_bytes());
        cont_pkt[4] = seq;
        let chunk = (payload.len() - offset).min(HID_REPORT_LEN - 5);
        cont_pkt[5..5 + chunk].copy_from_slice(&payload[offset..offset + chunk]);
        transport.write_packet(&cont_pkt)?;
        offset += chunk;
        seq = seq.wrapping_add(1);
    }
    Ok(())
}

/// Reads and reassembles a complete CTAPHID response message for `expected_cid`,
/// transparently handling `CTAPHID_KEEPALIVE` (`UPNEEDED`), `CTAPHID_ERROR`, cancellation, and timeouts.
pub fn read_ctaphid_message<T: CtapHidTransport>(
    transport: &mut T,
    expected_cid: u32,
    deadline: Instant,
    cancel: &AtomicBool,
    on_touch_required: Option<&(dyn Fn() + Send + Sync)>,
) -> Result<(u8, Vec<u8>), Ctap2Error> {
    let mut touch_notified = false;

    loop {
        // 1. Wait for initialization packet matching `expected_cid`.
        let init_pkt = loop {
            if cancel.load(Ordering::Acquire) {
                return Err(Ctap2Error::Cancelled);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(Ctap2Error::Timeout);
            }
            let wait = (deadline - now).min(READ_POLL_SLICE);
            let Some(pkt) = transport.read_packet(wait)? else {
                continue;
            };
            let pkt_cid = u32::from_be_bytes([pkt[0], pkt[1], pkt[2], pkt[3]]);
            if pkt_cid != expected_cid {
                // Packet addressed to another channel; ignore per FIDO CTAPHID spec.
                continue;
            }
            if (pkt[4] & 0x80) == 0 {
                return Err(Ctap2Error::CorruptedPacket(format!(
                    "expected CTAPHID init packet, got unexpected continuation seq 0x{:02x}",
                    pkt[4]
                )));
            }
            break pkt;
        };

        let cmd = init_pkt[4] & 0x7F;
        let bcnt = usize::from(u16::from_be_bytes([init_pkt[5], init_pkt[6]]));
        if bcnt > MAX_CTAPHID_PAYLOAD {
            return Err(Ctap2Error::CorruptedPacket(format!(
                "CTAPHID response length {bcnt} exceeds maximum {MAX_CTAPHID_PAYLOAD}"
            )));
        }

        let mut payload = Vec::with_capacity(bcnt);
        let first_len = bcnt.min(HID_REPORT_LEN - 7);
        payload.extend_from_slice(&init_pkt[7..7 + first_len]);

        // 2. Reassemble continuation packets (strictly increasing SEQ starting at 0).
        let mut expected_seq: u8 = 0;
        while payload.len() < bcnt {
            if cancel.load(Ordering::Acquire) {
                return Err(Ctap2Error::Cancelled);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(Ctap2Error::Timeout);
            }
            let wait = (deadline - now).min(READ_POLL_SLICE);
            let Some(cont_pkt) = transport.read_packet(wait)? else {
                continue;
            };
            let pkt_cid = u32::from_be_bytes([cont_pkt[0], cont_pkt[1], cont_pkt[2], cont_pkt[3]]);
            if pkt_cid != expected_cid {
                continue;
            }
            if (cont_pkt[4] & 0x80) != 0 {
                return Err(Ctap2Error::CorruptedPacket(format!(
                    "unexpected init packet 0x{:02x} while expecting continuation seq {expected_seq}",
                    cont_pkt[4]
                )));
            }
            if cont_pkt[4] != expected_seq {
                return Err(Ctap2Error::CorruptedPacket(format!(
                    "out-of-order CTAPHID sequence: expected {expected_seq}, got {}",
                    cont_pkt[4]
                )));
            }
            let remaining = bcnt - payload.len();
            let take = remaining.min(HID_REPORT_LEN - 5);
            payload.extend_from_slice(&cont_pkt[5..5 + take]);
            expected_seq = expected_seq.checked_add(1).ok_or_else(|| {
                Ctap2Error::CorruptedPacket("CTAPHID continuation sequence overflow".to_string())
            })?;
        }

        // 3. Dispatch keepalive / transport error frames.
        if cmd == CTAPHID_KEEPALIVE {
            let status = payload.first().copied().unwrap_or(0);
            if status == KEEPALIVE_STATUS_UPNEEDED && !touch_notified {
                touch_notified = true;
                if let Some(cb) = on_touch_required {
                    cb();
                }
            }
            continue;
        }
        if cmd == CTAPHID_ERROR {
            let code = payload.first().copied().unwrap_or(ERR_OTHER);
            return Err(Ctap2Error::HidError(code));
        }

        return Ok((cmd, payload));
    }
}

// ---------------------------------------------------------------------------
// CTAP2 PIN/UV Protocol 1 & 2 Cryptography (ring + pure-Rust AES-256-CBC)
// ---------------------------------------------------------------------------

struct PinProtocolKeys {
    proto: PinProtocolVersion,
    aes_key: Zeroizing<[u8; 32]>,
}

impl PinProtocolKeys {
    fn derive(proto: PinProtocolVersion, shared_z: &[u8]) -> Result<Self, Ctap2Error> {
        match proto {
            PinProtocolVersion::V1 => {
                let d = digest::digest(&digest::SHA256, shared_z);
                let mut key = Zeroizing::new([0u8; 32]);
                key.copy_from_slice(d.as_ref());
                Ok(Self {
                    proto,
                    aes_key: key,
                })
            }
            PinProtocolVersion::V2 => {
                let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, &[0u8; 32]);
                let prk = salt.extract(shared_z);
                let aes_key = hkdf_expand_32(&prk, b"CTAP2 AES key")?;
                Ok(Self { proto, aes_key })
            }
        }
    }

    fn encrypt(&self, rng: &SystemRandom, plaintext: &[u8]) -> Result<Vec<u8>, Ctap2Error> {
        if plaintext.is_empty() || !plaintext.len().is_multiple_of(16) {
            return Err(Ctap2Error::Crypto(
                "CTAP2 AES-256-CBC plaintext must be a non-empty multiple of 16 bytes".to_string(),
            ));
        }
        match self.proto {
            PinProtocolVersion::V1 => Ok(aes256_cbc_encrypt(&self.aes_key, &[0u8; 16], plaintext)),
            PinProtocolVersion::V2 => {
                let mut iv = [0u8; 16];
                rng.fill(&mut iv)
                    .map_err(|_| Ctap2Error::Crypto("OS CSPRNG failed for AES IV".to_string()))?;
                let ct = aes256_cbc_encrypt(&self.aes_key, &iv, plaintext);
                let mut out = Vec::with_capacity(16 + ct.len());
                out.extend_from_slice(&iv);
                out.extend_from_slice(&ct);
                Ok(out)
            }
        }
    }

    fn decrypt(&self, ciphertext: &[u8]) -> Result<Zeroizing<Vec<u8>>, Ctap2Error> {
        match self.proto {
            PinProtocolVersion::V1 => {
                if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
                    return Err(Ctap2Error::Crypto(
                        "CTAP2 v1 ciphertext length must be a non-empty multiple of 16 bytes"
                            .to_string(),
                    ));
                }
                Ok(aes256_cbc_decrypt(&self.aes_key, &[0u8; 16], ciphertext))
            }
            PinProtocolVersion::V2 => {
                if ciphertext.len() < 32 || !ciphertext.len().is_multiple_of(16) {
                    return Err(Ctap2Error::Crypto(
                        "CTAP2 v2 ciphertext length must be >= 32 bytes and multiple of 16"
                            .to_string(),
                    ));
                }
                let mut iv = [0u8; 16];
                iv.copy_from_slice(&ciphertext[..16]);
                Ok(aes256_cbc_decrypt(&self.aes_key, &iv, &ciphertext[16..]))
            }
        }
    }
}

struct HkdfLen32;
impl hkdf::KeyType for HkdfLen32 {
    fn len(&self) -> usize {
        32
    }
}

fn hkdf_expand_32(prk: &hkdf::Prk, info: &[u8]) -> Result<Zeroizing<[u8; 32]>, Ctap2Error> {
    let info_slices = [info];
    let okm = prk
        .expand(&info_slices, HkdfLen32)
        .map_err(|_| Ctap2Error::Crypto("CTAP2 HKDF-SHA-256 expand failed".to_string()))?;
    let mut out = Zeroizing::new([0u8; 32]);
    okm.fill(out.as_mut_slice())
        .map_err(|_| Ctap2Error::Crypto("CTAP2 HKDF-SHA-256 fill failed".to_string()))?;
    Ok(out)
}

fn authenticate_pin_token(proto: PinProtocolVersion, pin_token: &[u8], msg: &[u8]) -> Vec<u8> {
    let key = hmac::Key::new(hmac::HMAC_SHA256, pin_token);
    let tag = hmac::sign(&key, msg);
    match proto {
        PinProtocolVersion::V1 => tag.as_ref()[..16].to_vec(),
        PinProtocolVersion::V2 => tag.as_ref().to_vec(),
    }
}

/// Pure-Rust AES-256-CBC encryption (no padding; caller guarantees `plaintext.len() % 16 == 0`).
pub(crate) fn aes256_cbc_encrypt(key: &[u8; 32], iv: &[u8; 16], plaintext: &[u8]) -> Vec<u8> {
    let cipher = Aes256::new(&Array::from(*key));
    let mut out = Vec::with_capacity(plaintext.len());
    let mut prev = *iv;
    for chunk in plaintext.as_chunks::<16>().0 {
        let mut block = [0u8; 16];
        for (idx, dst) in block.iter_mut().enumerate() {
            *dst = chunk[idx] ^ prev[idx];
        }
        let mut arr = Array::from(block);
        cipher.encrypt_block(&mut arr);
        let enc: [u8; 16] = arr.into();
        out.extend_from_slice(&enc);
        prev = enc;
        block.zeroize();
    }
    prev.zeroize();
    out
}

/// Pure-Rust AES-256-CBC decryption (no padding; caller guarantees `ciphertext.len() % 16 == 0`).
pub(crate) fn aes256_cbc_decrypt(
    key: &[u8; 32],
    iv: &[u8; 16],
    ciphertext: &[u8],
) -> Zeroizing<Vec<u8>> {
    let cipher = Aes256::new(&Array::from(*key));
    let mut out = Zeroizing::new(Vec::with_capacity(ciphertext.len()));
    let mut prev = *iv;
    for chunk in ciphertext.as_chunks::<16>().0 {
        let mut ct_block = *chunk;
        let mut arr = Array::from(ct_block);
        cipher.decrypt_block(&mut arr);
        let mut plain: [u8; 16] = arr.into();
        for (idx, dst) in plain.iter_mut().enumerate() {
            *dst ^= prev[idx];
        }
        out.extend_from_slice(&plain);
        prev = ct_block;
        ct_block.zeroize();
        plain.zeroize();
    }
    prev.zeroize();
    out
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use crate::agent::ctap2_os::get_assertion_native_blocking;
pub use crate::agent::ctap2_os::hid_report_descriptor_is_fido;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::fido2::{SK_FLAG_USER_PRESENCE_REQD, SK_FLAG_USER_VERIFICATION_REQD};
    use std::collections::VecDeque;

    /// Deterministic in-memory CTAPHID device simulator implementing `CTAPHID_INIT`,
    /// `CTAP2 GetInfo`, `ClientPin` (Protocol 1 & 2 with real ECDH P-256 + AES-256-CBC),
    /// `GetAssertion` (Ed25519 & ECDSA P-256), `KEEPALIVE(UPNEEDED)`, `CTAPHID_CANCEL`,
    /// timeout simulation, and corrupted packet injection.
    struct MockCtapHidDevice {
        allocated_cid: u32,
        pin_required: Option<String>,
        pin_protocol: PinProtocolVersion,
        emit_upneeded_count: usize,
        hang_forever: bool,
        corrupt_next_response: bool,
        saw_cancel: Arc<AtomicBool>,
        algorithm: SecurityKeyAlgorithm,
        ed25519_seed: [u8; 32],
        counter: u32,
        // Server-side ClientPin state
        auth_pin_token: [u8; 32],
        // Queued outgoing HID packets waiting to be read by Ctap2Client
        rx_packets: VecDeque<[u8; HID_REPORT_LEN]>,
        // Reassembly buffer for incoming host packets
        in_cid: u32,
        in_cmd: u8,
        in_bcnt: usize,
        in_buf: Vec<u8>,
    }

    impl MockCtapHidDevice {
        fn new(algorithm: SecurityKeyAlgorithm) -> Self {
            Self {
                allocated_cid: 0x1122_3344,
                pin_required: None,
                pin_protocol: PinProtocolVersion::V1,
                emit_upneeded_count: 1,
                hang_forever: false,
                corrupt_next_response: false,
                saw_cancel: Arc::new(AtomicBool::new(false)),
                algorithm,
                ed25519_seed: [0x5Au8; 32],
                counter: 7,
                auth_pin_token: [0x99u8; 32],
                rx_packets: VecDeque::new(),
                in_cid: 0,
                in_cmd: 0,
                in_bcnt: 0,
                in_buf: Vec::new(),
            }
        }

        fn enqueue_ctaphid(&mut self, cid: u32, cmd: u8, payload: &[u8]) {
            let bcnt = u16::try_from(payload.len()).unwrap();
            let mut init = [0u8; HID_REPORT_LEN];
            init[0..4].copy_from_slice(&cid.to_be_bytes());
            init[4] = 0x80 | cmd;
            init[5..7].copy_from_slice(&bcnt.to_be_bytes());
            let first = payload.len().min(HID_REPORT_LEN - 7);
            init[7..7 + first].copy_from_slice(&payload[..first]);
            self.rx_packets.push_back(init);

            let mut offset = first;
            let mut seq: u8 = 0;
            while offset < payload.len() {
                let mut cont = [0u8; HID_REPORT_LEN];
                cont[0..4].copy_from_slice(&cid.to_be_bytes());
                cont[4] = seq;
                let take = (payload.len() - offset).min(HID_REPORT_LEN - 5);
                cont[5..5 + take].copy_from_slice(&payload[offset..offset + take]);
                self.rx_packets.push_back(cont);
                offset += take;
                seq += 1;
            }
        }

        fn handle_message(&mut self, cid: u32, cmd: u8, payload: &[u8]) {
            if self.corrupt_next_response {
                // Inject an invalid out-of-order continuation packet for a 100-byte init header.
                let mut init = [0u8; HID_REPORT_LEN];
                init[0..4].copy_from_slice(&cid.to_be_bytes());
                init[4] = 0x80 | CTAPHID_CBOR;
                init[5..7].copy_from_slice(&100u16.to_be_bytes());
                self.rx_packets.push_back(init);
                let mut bad_cont = [0u8; HID_REPORT_LEN];
                bad_cont[0..4].copy_from_slice(&cid.to_be_bytes());
                bad_cont[4] = 0x05; // Invalid seq (expected 0!)
                self.rx_packets.push_back(bad_cont);
                return;
            }

            match cmd {
                CTAPHID_INIT => {
                    let mut resp = Vec::with_capacity(17);
                    resp.extend_from_slice(&payload[..8]);
                    resp.extend_from_slice(&self.allocated_cid.to_be_bytes());
                    resp.extend_from_slice(&[2, 1, 0, 0, 0x04]); // protocol v2, CBOR cap
                    self.enqueue_ctaphid(CTAPHID_BROADCAST_CID, CTAPHID_INIT, &resp);
                }
                CTAPHID_CANCEL => {
                    self.saw_cancel.store(true, Ordering::Release);
                }
                CTAPHID_CBOR => {
                    let (&ctap_cmd, body) = payload.split_first().unwrap();
                    match ctap_cmd {
                        CTAP2_CMD_GET_INFO => {
                            let info_map = CborValue::Map(vec![
                                (
                                    CborValue::int(1),
                                    CborValue::Array(vec![
                                        CborValue::Text("FIDO_2_0".into()),
                                        CborValue::Text("FIDO_2_1".into()),
                                    ]),
                                ),
                                (
                                    CborValue::int(4),
                                    CborValue::Map(vec![
                                        (
                                            CborValue::Text("clientPin".into()),
                                            CborValue::Bool(self.pin_required.is_some()),
                                        ),
                                        (
                                            CborValue::Text("pinUvAuthToken".into()),
                                            CborValue::Bool(
                                                self.pin_protocol == PinProtocolVersion::V2,
                                            ),
                                        ),
                                    ]),
                                ),
                                (
                                    CborValue::int(6),
                                    CborValue::Array(vec![CborValue::Unsigned(
                                        self.pin_protocol.wire_id(),
                                    )]),
                                ),
                            ]);
                            let mut out = vec![CTAP2_OK];
                            out.extend_from_slice(&encode_canonical(&info_map));
                            self.enqueue_ctaphid(cid, CTAPHID_CBOR, &out);
                        }
                        CTAP2_CMD_GET_ASSERTION => self.handle_get_assertion(cid, body),
                        _ => self.enqueue_ctaphid(cid, CTAPHID_CBOR, &[0x01]),
                    }
                }
                _ => self.enqueue_ctaphid(cid, CTAPHID_ERROR, &[ERR_INVALID_CMD]),
            }
        }

        fn handle_get_assertion(&mut self, cid: u32, body: &[u8]) {
            if self.hang_forever {
                self.enqueue_ctaphid(cid, CTAPHID_KEEPALIVE, &[KEEPALIVE_STATUS_UPNEEDED]);
                return;
            }
            let req = cbor_decode(body).unwrap();
            let rp_id = req.map_get_int(1).unwrap().as_text().unwrap();
            let client_data_hash = req.map_get_int(2).unwrap().as_bytes().unwrap();

            if self.pin_required.is_some() {
                let Some(param) = req.map_get_int(6).and_then(CborValue::as_bytes) else {
                    self.enqueue_ctaphid(cid, CTAPHID_CBOR, &[CTAP2_ERR_PIN_REQUIRED]);
                    return;
                };
                let expected = authenticate_pin_token(
                    self.pin_protocol,
                    &self.auth_pin_token,
                    client_data_hash,
                );
                if param != expected.as_slice() {
                    self.enqueue_ctaphid(cid, CTAPHID_CBOR, &[CTAP2_ERR_PIN_AUTH_INVALID]);
                    return;
                }
            }

            for _ in 0..self.emit_upneeded_count {
                self.enqueue_ctaphid(cid, CTAPHID_KEEPALIVE, &[KEEPALIVE_STATUS_UPNEEDED]);
            }

            let mut flags = SK_FLAG_USER_PRESENCE_REQD;
            if self.pin_required.is_some() {
                flags |= SK_FLAG_USER_VERIFICATION_REQD;
            }
            let rp_hash = digest::digest(&digest::SHA256, rp_id.as_bytes());
            let mut auth_data = Vec::with_capacity(37);
            auth_data.extend_from_slice(rp_hash.as_ref());
            auth_data.push(flags);
            auth_data.extend_from_slice(&self.counter.to_be_bytes());
            self.counter += 1;

            let raw_sig = match self.algorithm {
                SecurityKeyAlgorithm::Ed25519 => {
                    let mut u2f_msg = Vec::with_capacity(auth_data.len() + client_data_hash.len());
                    u2f_msg.extend_from_slice(&auth_data);
                    u2f_msg.extend_from_slice(client_data_hash);
                    let kp = ssh_key::private::Ed25519Keypair::from_seed(&self.ed25519_seed);
                    let pk =
                        ssh_key::PrivateKey::new(ssh_key::private::KeypairData::Ed25519(kp), "")
                            .unwrap();
                    let sig: ssh_key::Signature =
                        russh::keys::signature::Signer::try_sign(&pk, &u2f_msg).unwrap();
                    sig.as_bytes().to_vec()
                }
                SecurityKeyAlgorithm::EcdsaNistP256 => {
                    // Valid ASN.1 DER ECDSA signature (r with MSB set, s positive)
                    vec![
                        0x30, 0x0B, 0x02, 0x04, 0x00, 0xAA, 0xBB, 0xCC, 0x02, 0x03, 0x01, 0x02,
                        0x03,
                    ]
                }
            };

            let resp_map = CborValue::Map(vec![
                (CborValue::int(2), CborValue::Bytes(auth_data)),
                (CborValue::int(3), CborValue::Bytes(raw_sig)),
            ]);
            let mut out = vec![CTAP2_OK];
            out.extend_from_slice(&encode_canonical(&resp_map));
            self.enqueue_ctaphid(cid, CTAPHID_CBOR, &out);
        }
    }

    struct StatefulMockDevice {
        inner: MockCtapHidDevice,
        ka_priv: Option<EphemeralPrivateKey>,
    }

    impl StatefulMockDevice {
        fn new(algorithm: SecurityKeyAlgorithm) -> Self {
            Self {
                inner: MockCtapHidDevice::new(algorithm),
                ka_priv: None,
            }
        }

        fn process_complete_message(&mut self, cid: u32, cmd: u8, payload: &[u8]) {
            if !self.inner.corrupt_next_response
                && cmd == CTAPHID_CBOR
                && payload.first() == Some(&CTAP2_CMD_CLIENT_PIN)
            {
                let body = &payload[1..];
                let req = cbor_decode(body).unwrap();
                let sub = req.map_get_int(2).unwrap().as_u64().unwrap();
                let rng = SystemRandom::new();
                match sub {
                    CLIENT_PIN_GET_KEY_AGREEMENT => {
                        let priv_key = EphemeralPrivateKey::generate(&ECDH_P256, &rng).unwrap();
                        let pub_key = priv_key.compute_public_key().unwrap();
                        let cose = encode_cose_p256_key(pub_key.as_ref()).unwrap();
                        self.ka_priv = Some(priv_key);
                        let resp_map = CborValue::Map(vec![(CborValue::int(1), cose)]);
                        let mut out = vec![CTAP2_OK];
                        out.extend_from_slice(&encode_canonical(&resp_map));
                        self.inner.enqueue_ctaphid(cid, CTAPHID_CBOR, &out);
                        return;
                    }
                    CLIENT_PIN_GET_PIN_TOKEN
                    | CLIENT_PIN_GET_PIN_UV_AUTH_TOKEN_WITH_PERMISSIONS => {
                        let peer_cose = req.map_get_int(3).unwrap();
                        let peer_sec1 = parse_cose_p256_key(peer_cose).unwrap();
                        let pin_hash_enc = req.map_get_int(6).unwrap().as_bytes().unwrap();
                        let priv_key = self.ka_priv.take().unwrap();
                        let shared_z: Zeroizing<Vec<u8>> = agreement::agree_ephemeral(
                            priv_key,
                            &UnparsedPublicKey::new(&ECDH_P256, &peer_sec1),
                            |z| Zeroizing::new(z.to_vec()),
                        )
                        .unwrap();
                        let keys =
                            PinProtocolKeys::derive(self.inner.pin_protocol, &shared_z).unwrap();
                        let decrypted_pin_hash = keys.decrypt(pin_hash_enc).unwrap();
                        let expected_pin = self.inner.pin_required.as_deref().unwrap();
                        let expected_hash =
                            digest::digest(&digest::SHA256, expected_pin.as_bytes());
                        if decrypted_pin_hash.as_slice() != &expected_hash.as_ref()[..16] {
                            self.inner
                                .enqueue_ctaphid(cid, CTAPHID_CBOR, &[CTAP2_ERR_PIN_INVALID]);
                            return;
                        }
                        let enc_token = keys.encrypt(&rng, &self.inner.auth_pin_token).unwrap();
                        let resp_map =
                            CborValue::Map(vec![(CborValue::int(2), CborValue::Bytes(enc_token))]);
                        let mut out = vec![CTAP2_OK];
                        out.extend_from_slice(&encode_canonical(&resp_map));
                        self.inner.enqueue_ctaphid(cid, CTAPHID_CBOR, &out);
                        return;
                    }
                    _ => {}
                }
            }
            self.inner.handle_message(cid, cmd, payload);
        }
    }

    impl CtapHidTransport for StatefulMockDevice {
        fn device_name(&self) -> &'static str {
            "Mock CTAP2 USB Key"
        }

        fn write_packet(&mut self, pkt: &[u8; HID_REPORT_LEN]) -> Result<(), Ctap2Error> {
            let cid = u32::from_be_bytes([pkt[0], pkt[1], pkt[2], pkt[3]]);
            if (pkt[4] & 0x80) != 0 {
                self.inner.in_cid = cid;
                self.inner.in_cmd = pkt[4] & 0x7F;
                self.inner.in_bcnt = usize::from(u16::from_be_bytes([pkt[5], pkt[6]]));
                self.inner.in_buf.clear();
                let take = self.inner.in_bcnt.min(HID_REPORT_LEN - 7);
                self.inner.in_buf.extend_from_slice(&pkt[7..7 + take]);
            } else {
                let rem = self.inner.in_bcnt.saturating_sub(self.inner.in_buf.len());
                let take = rem.min(HID_REPORT_LEN - 5);
                self.inner.in_buf.extend_from_slice(&pkt[5..5 + take]);
            }

            if self.inner.in_buf.len() >= self.inner.in_bcnt {
                let msg_cid = self.inner.in_cid;
                let msg_cmd = self.inner.in_cmd;
                let msg_payload = std::mem::take(&mut self.inner.in_buf);
                self.process_complete_message(msg_cid, msg_cmd, &msg_payload);
            }
            Ok(())
        }

        fn read_packet(
            &mut self,
            timeout: Duration,
        ) -> Result<Option<[u8; HID_REPORT_LEN]>, Ctap2Error> {
            if let Some(pkt) = self.inner.rx_packets.pop_front() {
                return Ok(Some(pkt));
            }
            std::thread::sleep(timeout.min(Duration::from_millis(5)));
            Ok(None)
        }
    }

    fn make_handle(
        alg: SecurityKeyAlgorithm,
        flags: u8,
        key_handle_len: usize,
    ) -> SecurityKeyHandle {
        let kp = ssh_key::private::Ed25519Keypair::from_seed(&[0x5Au8; 32]);
        let pub_sk = ssh_key::public::SkEd25519::new(kp.public, "ssh:");
        let pk = ssh_key::PublicKey::new(ssh_key::public::KeyData::SkEd25519(pub_sk), "test");
        SecurityKeyHandle {
            algorithm: alg,
            public_key: pk,
            application: "ssh:".to_string(),
            flags,
            key_handle: vec![0x42u8; key_handle_len],
        }
    }

    #[test]
    fn ctaphid_init_and_fragmented_ed25519_assertion_with_upneeded_touch_callback() {
        let dev = StatefulMockDevice::new(SecurityKeyAlgorithm::Ed25519);
        let mut client = Ctap2Client::open(dev, Duration::from_secs(2)).unwrap();
        assert_eq!(client.channel_id(), 0x1122_3344);

        let touch_fired = Arc::new(AtomicBool::new(false));
        let touch_clone = Arc::clone(&touch_fired);
        let hooks = Ctap2Hooks {
            on_touch_required: Some(Arc::new(move || {
                touch_clone.store(true, Ordering::Release);
            })),
            ..Ctap2Hooks::default()
        };

        // 200-byte key handle forces multi-packet CTAPHID segmentation & reassembly!
        let handle = make_handle(
            SecurityKeyAlgorithm::Ed25519,
            SK_FLAG_USER_PRESENCE_REQD,
            200,
        );
        let assertion = client
            .get_assertion(&handle, b"ssh-userauth-challenge-bytes", None, &hooks)
            .unwrap();
        assert!(
            touch_fired.load(Ordering::Acquire),
            "UPNEEDED must invoke touch callback"
        );
        assert_eq!(assertion.signature_blob.len(), 64);
        assert_eq!(assertion.flags, SK_FLAG_USER_PRESENCE_REQD);
        assert_eq!(assertion.counter, 7);
    }

    #[test]
    fn ctaphid_ecdsa_p256_assertion_converts_der_to_ssh_mpint() {
        let dev = StatefulMockDevice::new(SecurityKeyAlgorithm::EcdsaNistP256);
        let mut client = Ctap2Client::open(dev, Duration::from_secs(2)).unwrap();
        let handle = make_handle(
            SecurityKeyAlgorithm::EcdsaNistP256,
            SK_FLAG_USER_PRESENCE_REQD,
            64,
        );
        let assertion = client
            .get_assertion(&handle, b"ecdsa-challenge", None, &Ctap2Hooks::default())
            .unwrap();
        assert_eq!(
            assertion.signature_blob,
            vec![
                0, 0, 0, 4, 0x00, 0xAA, 0xBB, 0xCC, // mpint r
                0, 0, 0, 3, 0x01, 0x02, 0x03, // mpint s
            ]
        );
    }

    #[test]
    fn client_pin_protocol_v1_and_v2_pin_required_invalid_and_retry_succeeds() {
        for proto in [PinProtocolVersion::V1, PinProtocolVersion::V2] {
            let mut dev = StatefulMockDevice::new(SecurityKeyAlgorithm::Ed25519);
            dev.inner.pin_required = Some("123456".to_string());
            dev.inner.pin_protocol = proto;
            let mut client = Ctap2Client::open(dev, Duration::from_secs(2)).unwrap();
            let handle = make_handle(
                SecurityKeyAlgorithm::Ed25519,
                SK_FLAG_USER_PRESENCE_REQD | SK_FLAG_USER_VERIFICATION_REQD,
                48,
            );

            // 1. Without PIN -> PinRequired
            let err = client
                .get_assertion(&handle, b"challenge", None, &Ctap2Hooks::default())
                .unwrap_err();
            assert!(matches!(err, Ctap2Error::PinRequired), "proto={proto:?}");

            // 2. Wrong PIN -> PinInvalid
            let wrong_pin = SecretString::new("000000");
            let err = client
                .get_assertion(
                    &handle,
                    b"challenge",
                    Some(&wrong_pin),
                    &Ctap2Hooks::default(),
                )
                .unwrap_err();
            assert!(matches!(err, Ctap2Error::PinInvalid), "proto={proto:?}");

            // 3. Correct PIN -> succeeds with UV flag set
            let good_pin = SecretString::new("123456");
            let assertion = client
                .get_assertion(
                    &handle,
                    b"challenge",
                    Some(&good_pin),
                    &Ctap2Hooks::default(),
                )
                .unwrap();
            assert_eq!(
                assertion.flags,
                SK_FLAG_USER_PRESENCE_REQD | SK_FLAG_USER_VERIFICATION_REQD
            );
            assert_eq!(assertion.signature_blob.len(), 64);
        }
    }

    #[test]
    fn ctaphid_cancel_and_timeout_and_corrupted_packet_handling() {
        // 1. Cancellation sends CTAPHID_CANCEL during UPNEEDED wait
        let mut dev = StatefulMockDevice::new(SecurityKeyAlgorithm::Ed25519);
        dev.inner.hang_forever = true;
        let saw_cancel = Arc::clone(&dev.inner.saw_cancel);
        let mut client = Ctap2Client::open(dev, Duration::from_secs(2)).unwrap();

        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_from_touch = Arc::clone(&cancel);
        let hooks = Ctap2Hooks {
            cancel,
            on_touch_required: Some(Arc::new(move || {
                cancel_from_touch.store(true, Ordering::Release);
            })),
            assertion_timeout: Duration::from_secs(5),
            control_timeout: Duration::from_secs(2),
        };
        let handle = make_handle(
            SecurityKeyAlgorithm::Ed25519,
            SK_FLAG_USER_PRESENCE_REQD,
            32,
        );
        let err = client
            .get_assertion(&handle, b"cancel-me", None, &hooks)
            .unwrap_err();
        assert!(matches!(err, Ctap2Error::Cancelled));
        assert!(
            saw_cancel.load(Ordering::Acquire),
            "client must transmit CTAPHID_CANCEL to device on cancellation"
        );

        // 2. Timeout aborts cleanly
        let mut dev_timeout = StatefulMockDevice::new(SecurityKeyAlgorithm::Ed25519);
        dev_timeout.inner.hang_forever = true;
        let mut client_to = Ctap2Client::open(dev_timeout, Duration::from_secs(2)).unwrap();
        let hooks_to = Ctap2Hooks {
            assertion_timeout: Duration::from_millis(40),
            ..Ctap2Hooks::default()
        };
        let err_to = client_to
            .get_assertion(&handle, b"timeout-me", None, &hooks_to)
            .unwrap_err();
        assert!(matches!(err_to, Ctap2Error::Timeout));

        // 3. Corrupted out-of-order continuation packet is rejected cleanly
        let dev_corrupt = StatefulMockDevice::new(SecurityKeyAlgorithm::Ed25519);
        let mut client_bad = Ctap2Client::open(dev_corrupt, Duration::from_secs(2)).unwrap();
        client_bad.transport.inner.corrupt_next_response = true;
        let err_bad = client_bad
            .get_info(Duration::from_secs(1), &AtomicBool::new(false))
            .unwrap_err();
        assert!(matches!(err_bad, Ctap2Error::CorruptedPacket(_)));

        // 4. Pre-cancelled token aborts get_info and obtain_pin_uv_auth_param immediately
        let dev_pre = StatefulMockDevice::new(SecurityKeyAlgorithm::Ed25519);
        let mut client_pre = Ctap2Client::open(dev_pre, Duration::from_secs(2)).unwrap();
        let pre_cancel = AtomicBool::new(true);
        assert!(matches!(
            client_pre.get_info(Duration::from_secs(2), &pre_cancel),
            Err(Ctap2Error::Cancelled)
        ));
        let info = client_pre
            .get_info(Duration::from_secs(2), &AtomicBool::new(false))
            .unwrap();
        assert!(matches!(
            client_pre.obtain_pin_uv_auth_param(
                &info,
                "ssh:",
                &[0u8; 32],
                &SecretString::new("1234"),
                Duration::from_secs(2),
                &pre_cancel,
            ),
            Err(Ctap2Error::Cancelled)
        ));
    }
}
