//! Pure-Rust RFC 6238 TOTP (Time-Based One-Time Password) generator, RFC 4648 Base32
//! decoder, `otpauth://totp/...` URI parser, OS keychain lookup key derivation, and
//! safely bounded keyboard-interactive MFA prompt matching.
//!
//! Security invariants:
//! - Secrets are NEVER stored in [`TotpConfig`] or [`crate::SshProfile`]; they live
//!   exclusively in the OS keychain via [`totp_credential_key`].
//! - All secret inputs and decoded key bytes are wrapped in [`SecretString`] /
//!   [`Zeroizing<Vec<u8>>`] so backing memory is wiped on drop and redacted from `Debug`.
//! - User-supplied `prompt_regex` patterns are compiled with strict `regex::RegexBuilder`
//!   size and DFA limits to prevent denial-of-service.

use crate::credentials::{CredentialKey, SecretString};
use crate::types::ProfileId;
use regex::RegexBuilder;
use ring::hmac;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use zeroize::Zeroizing;

/// Virtual host namespace isolating per-host TOTP secrets inside [`crate::CredentialStore`].
pub const TOTP_VAULT_NAMESPACE_HOST: &str = "totp.pawsh.local";

/// Virtual port namespace (RFC 6238) isolating per-host TOTP secrets inside [`crate::CredentialStore`].
pub const TOTP_VAULT_NAMESPACE_PORT: u16 = 6238;

/// Default RFC 6238 TOTP code digit count (`6`).
pub const DEFAULT_TOTP_DIGITS: u32 = 6;

/// Default RFC 6238 time-step period in seconds (`30`).
pub const DEFAULT_TOTP_PERIOD_SECS: u64 = 30;

/// Minimum allowed TOTP time-step period in seconds.
pub const MIN_TOTP_PERIOD_SECS: u64 = 5;

/// Maximum allowed TOTP time-step period in seconds.
pub const MAX_TOTP_PERIOD_SECS: u64 = 300;

/// Maximum compiled regex NFA/DFA size (bytes) for user-configured `prompt_regex`.
const MAX_PROMPT_REGEX_BYTES: usize = 64 * 1024;

/// Maximum input length (characters) accepted for a user-configured `prompt_regex`.
pub const MAX_PROMPT_REGEX_LEN: usize = 512;

/// Default case-insensitive regex matching standard SSH keyboard-interactive MFA/OTP prompts
/// without falsely matching plain SSH password or key passphrase prompts.
pub const DEFAULT_TOTP_PROMPT_REGEX: &str = r"(?i)(verification\s*code|authenticator\s*code|one[- ]time\s*(password|passcode|code)|totp(\s*code)?|2fa(\s*code)?|mfa(\s*code)?|otp(\s*code)?|passcode)";

/// Supported RFC 6238 HMAC hash algorithms.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TotpAlgorithm {
    #[default]
    Sha1,
    Sha256,
    Sha512,
}

impl TotpAlgorithm {
    pub const ALL: [Self; 3] = [Self::Sha1, Self::Sha256, Self::Sha512];

    #[inline]
    pub const fn as_label(self) -> &'static str {
        match self {
            Self::Sha1 => "SHA-1",
            Self::Sha256 => "SHA-256",
            Self::Sha512 => "SHA-512",
        }
    }

    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Sha1 => 0,
            Self::Sha256 => 1,
            Self::Sha512 => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Sha256,
            2 => Self::Sha512,
            _ => Self::Sha1,
        }
    }

    /// Parses an `otpauth://` `algorithm` parameter (`SHA1`, `SHA256`, `SHA512`, case-insensitive).
    pub fn parse_otpauth(raw: &str) -> Result<Self, TotpError> {
        let normalized: String = raw
            .trim()
            .chars()
            .filter(|c| !matches!(c, '-' | '_' | ' '))
            .map(|c| c.to_ascii_uppercase())
            .collect();
        match normalized.as_str() {
            "SHA1" => Ok(Self::Sha1),
            "SHA256" => Ok(Self::Sha256),
            "SHA512" => Ok(Self::Sha512),
            _ => Err(TotpError::UnsupportedAlgorithm(raw.trim().to_string())),
        }
    }

    fn ring_algorithm(self) -> hmac::Algorithm {
        match self {
            Self::Sha1 => hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
            Self::Sha256 => hmac::HMAC_SHA256,
            Self::Sha512 => hmac::HMAC_SHA512,
        }
    }
}

/// Non-secret per-host TOTP (RFC 6238) metadata persisted on [`crate::SshProfile`].
///
/// The shared TOTP secret is NEVER stored in this struct — it lives exclusively in the OS
/// keychain under [`totp_credential_key`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TotpConfig {
    /// Whether TOTP auto-fill and live code display are enabled for this SSH host.
    pub enabled: bool,
    /// Number of digits in the generated code (`6` or `8`, default `6`).
    pub digits: u32,
    /// Time step in seconds (`5..=300`, default `30`).
    pub period_secs: u64,
    /// HMAC hash algorithm (`SHA-1`, `SHA-256`, `SHA-512`, default `SHA-1`).
    pub algorithm: TotpAlgorithm,
    /// Optional custom regex overriding [`DEFAULT_TOTP_PROMPT_REGEX`] for keyboard-interactive auto-fill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_regex: Option<String>,
    /// Optional non-secret issuer label extracted from an `otpauth://` URI (e.g. `"GitHub"`, `"CorpVPN"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    /// Optional non-secret account label extracted from an `otpauth://` URI (e.g. `"alice@corp.com"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

impl Default for TotpConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            digits: DEFAULT_TOTP_DIGITS,
            period_secs: DEFAULT_TOTP_PERIOD_SECS,
            algorithm: TotpAlgorithm::Sha1,
            prompt_regex: None,
            issuer: None,
            account: None,
        }
    }
}

impl TotpConfig {
    /// Returns the effective normalized digit count (`6` or `8`).
    #[inline]
    pub const fn normalized_digits(&self) -> u32 {
        match self.digits {
            8 => 8,
            _ => DEFAULT_TOTP_DIGITS,
        }
    }

    /// Returns the effective clamped period in seconds (`5..=300`, defaulting to `30` if `0`).
    #[inline]
    pub const fn normalized_period_secs(&self) -> u64 {
        if self.period_secs == 0 {
            DEFAULT_TOTP_PERIOD_SECS
        } else if self.period_secs < MIN_TOTP_PERIOD_SECS {
            MIN_TOTP_PERIOD_SECS
        } else if self.period_secs > MAX_TOTP_PERIOD_SECS {
            MAX_TOTP_PERIOD_SECS
        } else {
            self.period_secs
        }
    }

    /// Returns the effective keyboard-interactive prompt regex pattern.
    #[inline]
    pub fn effective_prompt_regex(&self) -> &str {
        self.prompt_regex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_TOTP_PROMPT_REGEX)
    }

    /// Validates `digits`, `period_secs`, and `prompt_regex` safely.
    pub fn validate(&self) -> Result<(), TotpError> {
        if !matches!(self.digits, 6 | 8) {
            return Err(TotpError::InvalidDigits(self.digits));
        }
        if !(MIN_TOTP_PERIOD_SECS..=MAX_TOTP_PERIOD_SECS).contains(&self.period_secs) {
            return Err(TotpError::InvalidPeriod(self.period_secs));
        }
        self.compile_prompt_regex().map(|_| ())
    }

    /// Compiles the effective prompt matching regex with strict NFA/DFA memory bounds.
    pub fn compile_prompt_regex(&self) -> Result<regex::Regex, TotpError> {
        compile_prompt_regex(self.effective_prompt_regex())
    }

    /// Returns `true` when an SSH keyboard-interactive `(instruction, prompt)` pair matches
    /// this host's configured TOTP prompt regex.
    pub fn matches_kbi_prompt(&self, instruction: &str, prompt: &str) -> bool {
        if !self.enabled {
            return false;
        }
        let Ok(re) = self.compile_prompt_regex() else {
            return false;
        };
        if re.is_match(prompt) {
            return true;
        }
        if !instruction.trim().is_empty() && re.is_match(instruction) {
            // Avoid matching a password prompt that happens to appear alongside a generic
            // multi-step instruction mentioning MFA/2FA unless the prompt itself isn't a password.
            let lower_prompt = prompt.to_ascii_lowercase();
            if lower_prompt.contains("password") && !lower_prompt.contains("one-time") {
                return false;
            }
            return true;
        }
        false
    }
}

/// Compiles a user-provided TOTP keyboard-interactive prompt regex with bounded NFA/DFA size.
pub fn compile_prompt_regex(pattern: &str) -> Result<regex::Regex, TotpError> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Err(TotpError::InvalidPromptRegex(
            "prompt regex cannot be empty".to_string(),
        ));
    }
    if trimmed.len() > MAX_PROMPT_REGEX_LEN {
        return Err(TotpError::InvalidPromptRegex(format!(
            "prompt regex exceeds maximum length of {MAX_PROMPT_REGEX_LEN} bytes"
        )));
    }
    RegexBuilder::new(trimmed)
        .size_limit(MAX_PROMPT_REGEX_BYTES)
        .dfa_size_limit(MAX_PROMPT_REGEX_BYTES)
        .build()
        .map_err(|err| TotpError::InvalidPromptRegex(err.to_string()))
}

/// Builds the deterministic OS keychain [`CredentialKey`] for a host profile's TOTP secret.
///
/// Isolated in the `totp.pawsh.local:6238` virtual namespace so it never collides with SSH
/// passwords, key passphrases, or proxy credentials.
pub fn totp_credential_key(profile_id: &ProfileId) -> CredentialKey {
    let clean: String = profile_id
        .as_str()
        .trim()
        .chars()
        .filter(|c| !c.is_control() && !c.is_whitespace())
        .take(128)
        .collect();
    CredentialKey::password(
        TOTP_VAULT_NAMESPACE_HOST,
        TOTP_VAULT_NAMESPACE_PORT,
        &format!("totp-{clean}"),
    )
}

/// Errors produced by TOTP secret parsing, `otpauth://` URI parsing, or RFC 6238 generation.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum TotpError {
    #[error("TOTP secret is empty")]
    EmptySecret,
    #[error("invalid Base32 character '{0}' in TOTP secret")]
    InvalidBase32Char(char),
    #[error("invalid Base32 padding or length in TOTP secret")]
    InvalidBase32Padding,
    #[error("invalid otpauth URI: {0}")]
    InvalidOtpAuthUri(String),
    #[error("unsupported otpauth type '{0}' (only 'totp' is supported)")]
    UnsupportedOtpType(String),
    #[error("unsupported TOTP algorithm '{0}' (expected SHA1, SHA256, or SHA512)")]
    UnsupportedAlgorithm(String),
    #[error("invalid TOTP digit count {0} (supported: 6 or 8)")]
    InvalidDigits(u32),
    #[error("invalid TOTP period {0}s (supported: 5..=300 seconds)")]
    InvalidPeriod(u64),
    #[error("invalid TOTP prompt regex: {0}")]
    InvalidPromptRegex(String),
    #[error("system clock precedes Unix epoch")]
    SystemClockBeforeEpoch,
}

/// Result of parsing either a raw Base32 secret or an `otpauth://totp/...` provisioning URI.
#[derive(Clone, PartialEq, Eq)]
pub struct ParsedTotpInput {
    /// Canonical uppercase unpadded Base32 secret stored exclusively in the OS keychain.
    pub secret_base32: SecretString,
    /// Non-secret TOTP metadata extracted from the URI (or defaults when a raw secret was supplied).
    pub config: TotpConfig,
    /// `true` when input was parsed from an `otpauth://totp/...` URI rather than a raw Base32 string.
    pub from_otpauth_uri: bool,
}

impl fmt::Debug for ParsedTotpInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParsedTotpInput")
            .field("secret_base32", &"[REDACTED]")
            .field("config", &self.config)
            .field("from_otpauth_uri", &self.from_otpauth_uri)
            .finish()
    }
}

/// Generated RFC 6238 TOTP code snapshot with remaining validity countdown.
#[derive(Clone, PartialEq, Eq)]
pub struct TotpCode {
    /// Raw zero-padded digit string (e.g. `"123456"` or `"12345678"`).
    pub code: Zeroizing<String>,
    /// Human-readable grouped digit string (e.g. `"123 456"` or `"1234 5678"`).
    pub formatted: Zeroizing<String>,
    /// Seconds remaining until the next rotation (`1..=period_secs`).
    pub remaining_secs: u64,
    /// Active rotation period in seconds.
    pub period_secs: u64,
    /// RFC 6238 time-step counter (`floor(unix_secs / period_secs)`).
    pub counter: u64,
}

impl TotpCode {
    /// Exposes the raw digit string for clipboard copy or SSH KBI submission.
    #[inline]
    pub fn expose_code(&self) -> &str {
        self.code.as_str()
    }

    /// Exposes the display-formatted digit string (`123 456` / `1234 5678`).
    #[inline]
    pub fn expose_formatted(&self) -> &str {
        self.formatted.as_str()
    }

    /// Remaining fraction in `(0.0, 1.0]` suitable for a live countdown progress bar.
    #[inline]
    pub fn remaining_fraction(&self) -> f32 {
        if self.period_secs == 0 {
            return 0.0;
        }
        (self.remaining_secs as f32 / self.period_secs as f32).clamp(0.0, 1.0)
    }
}

impl fmt::Debug for TotpCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TotpCode")
            .field("code", &"[REDACTED]")
            .field("formatted", &"[REDACTED]")
            .field("remaining_secs", &self.remaining_secs)
            .field("period_secs", &self.period_secs)
            .field("counter", &self.counter)
            .finish()
    }
}

/// Decodes an RFC 4648 Base32 TOTP secret (case-insensitive, ignoring ASCII spaces and hyphens,
/// accepting optional `=` padding) into a zeroizing byte vector.
pub fn decode_base32_secret(input: &str) -> Result<Zeroizing<Vec<u8>>, TotpError> {
    let mut cleaned = Zeroizing::new(Vec::with_capacity(input.len()));
    let mut saw_pad = false;

    for ch in input.chars() {
        if ch.is_ascii_whitespace() || ch == '-' {
            continue;
        }
        if ch == '=' {
            saw_pad = true;
            continue;
        }
        if saw_pad {
            return Err(TotpError::InvalidBase32Padding);
        }
        let val = match ch.to_ascii_uppercase() {
            'A'..='Z' => (ch.to_ascii_uppercase() as u8) - b'A',
            '2'..='7' => (ch.to_ascii_uppercase() as u8) - b'2' + 26,
            other => return Err(TotpError::InvalidBase32Char(other)),
        };
        cleaned.push(val);
    }

    if cleaned.is_empty() {
        return Err(TotpError::EmptySecret);
    }

    // Valid unpadded Base32 lengths mod 8 are 0, 2, 4, 5, 7 (1, 3, 6 leave impossible bits).
    if matches!(cleaned.len() % 8, 1 | 3 | 6) {
        return Err(TotpError::InvalidBase32Padding);
    }

    let mut out = Zeroizing::new(Vec::with_capacity((cleaned.len() * 5) / 8));
    let mut buffer: u32 = 0;
    let mut bits_left: u32 = 0;

    for &val in cleaned.iter() {
        buffer = (buffer << 5) | u32::from(val);
        bits_left += 5;
        if bits_left >= 8 {
            bits_left -= 8;
            let byte = ((buffer >> bits_left) & 0xFF) as u8;
            out.push(byte);
        }
    }

    // Non-zero trailing padding bits indicate malformed Base32 input.
    if bits_left > 0 {
        let mask = (1u32 << bits_left) - 1;
        if (buffer & mask) != 0 {
            return Err(TotpError::InvalidBase32Padding);
        }
    }

    if out.is_empty() {
        return Err(TotpError::EmptySecret);
    }
    Ok(out)
}

/// Normalizes a valid Base32 secret string into canonical uppercase unpadded form (zeroized).
pub fn normalize_base32_secret(input: &str) -> Result<SecretString, TotpError> {
    let _ = decode_base32_secret(input)?;
    let normalized: String = input
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != '-' && *c != '=')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    Ok(SecretString::new(normalized))
}

/// Parses either an `otpauth://totp/...` provisioning URI OR a raw Base32 secret string.
pub fn parse_totp_input(raw: &str) -> Result<ParsedTotpInput, TotpError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(TotpError::EmptySecret);
    }
    if trimmed
        .get(..10)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("otpauth://"))
    {
        return parse_otpauth_uri(trimmed);
    }
    let secret_base32 = normalize_base32_secret(trimmed)?;
    Ok(ParsedTotpInput {
        secret_base32,
        config: TotpConfig {
            enabled: true,
            ..TotpConfig::default()
        },
        from_otpauth_uri: false,
    })
}

/// Parses a standard `otpauth://totp/<label>?secret=...&issuer=...&algorithm=...&digits=...&period=...` URI.
pub fn parse_otpauth_uri(uri: &str) -> Result<ParsedTotpInput, TotpError> {
    let trimmed = uri.trim();
    let rest = if trimmed
        .get(..10)
        .is_some_and(|p| p.eq_ignore_ascii_case("otpauth://"))
    {
        &trimmed[10..]
    } else {
        return Err(TotpError::InvalidOtpAuthUri(
            "URI must start with otpauth://".to_string(),
        ));
    };

    let (otp_type, after_type) = rest.split_once('/').ok_or_else(|| {
        TotpError::InvalidOtpAuthUri("missing path after otpauth:// type".to_string())
    })?;

    if !otp_type.eq_ignore_ascii_case("totp") {
        return Err(TotpError::UnsupportedOtpType(otp_type.to_string()));
    }

    let (raw_label, raw_query) = after_type.split_once('?').ok_or_else(|| {
        TotpError::InvalidOtpAuthUri("missing query parameters (secret required)".to_string())
    })?;

    let decoded_label = percent_decode(raw_label)?;
    let (label_issuer, label_account) = match decoded_label.split_once(':') {
        Some((iss, acct)) => (
            non_empty_trimmed(iss),
            non_empty_trimmed(acct).or_else(|| non_empty_trimmed(&decoded_label)),
        ),
        None => (None, non_empty_trimmed(&decoded_label)),
    };

    let mut secret_raw: Option<Zeroizing<String>> = None;
    let mut query_issuer: Option<String> = None;
    let mut algorithm = TotpAlgorithm::Sha1;
    let mut digits = DEFAULT_TOTP_DIGITS;
    let mut period_secs = DEFAULT_TOTP_PERIOD_SECS;

    for pair in raw_query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (raw_k, raw_v) = pair.split_once('=').unwrap_or((pair, ""));
        let key = percent_decode(raw_k)?.to_ascii_lowercase();
        let val = Zeroizing::new(percent_decode(raw_v)?);
        match key.as_str() {
            "secret" => {
                secret_raw = Some(val);
            }
            "issuer" => {
                query_issuer = non_empty_trimmed(val.as_str());
            }
            "algorithm" if !val.trim().is_empty() => {
                algorithm = TotpAlgorithm::parse_otpauth(val.as_str())?;
            }
            "digits" if !val.trim().is_empty() => {
                let parsed = val
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| TotpError::InvalidDigits(0))?;
                if !matches!(parsed, 6 | 8) {
                    return Err(TotpError::InvalidDigits(parsed));
                }
                digits = parsed;
            }
            "period" if !val.trim().is_empty() => {
                let parsed = val
                    .trim()
                    .parse::<u64>()
                    .map_err(|_| TotpError::InvalidPeriod(0))?;
                if !(MIN_TOTP_PERIOD_SECS..=MAX_TOTP_PERIOD_SECS).contains(&parsed) {
                    return Err(TotpError::InvalidPeriod(parsed));
                }
                period_secs = parsed;
            }
            _ => {}
        }
    }

    let raw_secret = secret_raw.ok_or_else(|| {
        TotpError::InvalidOtpAuthUri("missing required 'secret' query parameter".to_string())
    })?;
    let secret_base32 = normalize_base32_secret(raw_secret.as_str())?;

    let config = TotpConfig {
        enabled: true,
        digits,
        period_secs,
        algorithm,
        prompt_regex: None,
        issuer: query_issuer.or(label_issuer),
        account: label_account,
    };

    Ok(ParsedTotpInput {
        secret_base32,
        config,
        from_otpauth_uri: true,
    })
}

/// Generates an RFC 6238 TOTP code at an explicit Unix timestamp (in seconds) using raw key bytes.
pub fn generate_totp_at(
    secret_bytes: &[u8],
    config: &TotpConfig,
    unix_secs: u64,
) -> Result<TotpCode, TotpError> {
    if secret_bytes.is_empty() {
        return Err(TotpError::EmptySecret);
    }
    let digits = config.digits;
    if !matches!(digits, 6 | 8) {
        return Err(TotpError::InvalidDigits(digits));
    }
    let period_secs = config.period_secs;
    if !(MIN_TOTP_PERIOD_SECS..=MAX_TOTP_PERIOD_SECS).contains(&period_secs) {
        return Err(TotpError::InvalidPeriod(period_secs));
    }

    let counter = unix_secs / period_secs;
    let remaining_secs = period_secs - (unix_secs % period_secs);

    let key = hmac::Key::new(config.algorithm.ring_algorithm(), secret_bytes);
    let tag = hmac::sign(&key, &counter.to_be_bytes());
    let hash = tag.as_ref();

    let last_byte = *hash.last().ok_or(TotpError::EmptySecret)?;
    let offset = usize::from(last_byte & 0x0F);
    if offset + 4 > hash.len() {
        return Err(TotpError::EmptySecret);
    }
    let binary = u32::from_be_bytes([
        hash[offset] & 0x7F,
        hash[offset + 1],
        hash[offset + 2],
        hash[offset + 3],
    ]);

    let modulo: u32 = if digits == 8 { 100_000_000 } else { 1_000_000 };
    let otp = binary % modulo;
    let code_str = if digits == 8 {
        format!("{otp:08}")
    } else {
        format!("{otp:06}")
    };
    let formatted_str = format_totp_digits(&code_str);

    Ok(TotpCode {
        code: Zeroizing::new(code_str),
        formatted: Zeroizing::new(formatted_str),
        remaining_secs,
        period_secs,
        counter,
    })
}

/// Generates an RFC 6238 TOTP code for the current wall-clock Unix time from a Base32 secret.
pub fn generate_totp_now_from_base32(
    secret_base32: &SecretString,
    config: &TotpConfig,
) -> Result<TotpCode, TotpError> {
    let secret_bytes = decode_base32_secret(secret_base32.expose())?;
    generate_totp_now(&secret_bytes, config)
}

/// Generates an RFC 6238 TOTP code for the current wall-clock Unix time from decoded key bytes.
pub fn generate_totp_now(secret_bytes: &[u8], config: &TotpConfig) -> Result<TotpCode, TotpError> {
    let unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| TotpError::SystemClockBeforeEpoch)?
        .as_secs();
    generate_totp_at(secret_bytes, config, unix_secs)
}

/// Formats a 6-digit (`"123 456"`) or 8-digit (`"1234 5678"`) TOTP code with a center space.
pub fn format_totp_digits(code: &str) -> String {
    if code.len() == 6 {
        format!("{} {}", &code[..3], &code[3..])
    } else if code.len() == 8 {
        format!("{} {}", &code[..4], &code[4..])
    } else {
        code.to_string()
    }
}

fn non_empty_trimmed(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

fn percent_decode(input: &str) -> Result<String, TotpError> {
    let bytes = input.as_bytes();
    let mut out = Zeroizing::new(Vec::with_capacity(bytes.len()));
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err(TotpError::InvalidOtpAuthUri(
                        "truncated percent-encoding".to_string(),
                    ));
                }
                let hi = hex_nibble(bytes[i + 1]).ok_or_else(|| {
                    TotpError::InvalidOtpAuthUri("invalid hex escape".to_string())
                })?;
                let lo = hex_nibble(bytes[i + 2]).ok_or_else(|| {
                    TotpError::InvalidOtpAuthUri("invalid hex escape".to_string())
                })?;
                out.push((hi << 4) | lo);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out.to_vec())
        .map_err(|_| TotpError::InvalidOtpAuthUri("non-UTF-8 percent-encoded text".to_string()))
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Official RFC 6238 Appendix B test vectors across SHA-1, SHA-256, and SHA-512 (8 digits, 30s).
    #[test]
    fn rfc_6238_appendix_b_official_test_vectors() {
        // RFC 6238 seed strings (ASCII "12345678901234567890" repeated per hash block length):
        let seed_sha1 = b"12345678901234567890";
        let seed_sha256 = b"12345678901234567890123456789012";
        let seed_sha512 = b"1234567890123456789012345678901234567890123456789012345678901234";

        let vectors: &[(u64, &str, &str, &str)] = &[
            (59, "94287082", "46119246", "90693936"),
            (1_111_111_109, "07081804", "68084774", "25091201"),
            (1_111_111_111, "14050471", "67062674", "99943326"),
            (1_234_567_890, "89005924", "91819424", "93441116"),
            (2_000_000_000, "69279037", "90698825", "38618901"),
            (20_000_000_000, "65353130", "77737706", "47863826"),
        ];

        for &(timestamp, exp_sha1, exp_sha256, exp_sha512) in vectors {
            let cfg1 = TotpConfig {
                enabled: true,
                digits: 8,
                period_secs: 30,
                algorithm: TotpAlgorithm::Sha1,
                ..TotpConfig::default()
            };
            let c1 = generate_totp_at(seed_sha1, &cfg1, timestamp).unwrap();
            assert_eq!(c1.expose_code(), exp_sha1, "SHA1 mismatch at t={timestamp}");
            assert_eq!(
                c1.expose_formatted(),
                format!("{} {}", &exp_sha1[..4], &exp_sha1[4..])
            );

            let cfg256 = TotpConfig {
                algorithm: TotpAlgorithm::Sha256,
                ..cfg1.clone()
            };
            let c256 = generate_totp_at(seed_sha256, &cfg256, timestamp).unwrap();
            assert_eq!(
                c256.expose_code(),
                exp_sha256,
                "SHA256 mismatch at t={timestamp}"
            );

            let cfg512 = TotpConfig {
                algorithm: TotpAlgorithm::Sha512,
                ..cfg1
            };
            let c512 = generate_totp_at(seed_sha512, &cfg512, timestamp).unwrap();
            assert_eq!(
                c512.expose_code(),
                exp_sha512,
                "SHA512 mismatch at t={timestamp}"
            );
        }

        // Verify 6-digit truncation & remaining seconds calculation at t = 59 (mod 30 = 29 => 1s left).
        let cfg6 = TotpConfig {
            enabled: true,
            digits: 6,
            period_secs: 30,
            algorithm: TotpAlgorithm::Sha1,
            ..TotpConfig::default()
        };
        let c6 = generate_totp_at(seed_sha1, &cfg6, 59).unwrap();
        assert_eq!(c6.expose_code(), "287082");
        assert_eq!(c6.expose_formatted(), "287 082");
        assert_eq!(c6.remaining_secs, 1);
        assert_eq!(c6.counter, 1);
    }

    #[test]
    fn base32_decoder_handles_whitespace_hyphens_case_and_rejects_corrupt_input() {
        // "Hello!" in Base32 is "JBSWY3DPEE======"
        let decoded = decode_base32_secret("jbsw-y3dp ee==").unwrap();
        assert_eq!(decoded.as_slice(), b"Hello!");

        let unpadded = decode_base32_secret("JBSWY3DPEE").unwrap();
        assert_eq!(unpadded.as_slice(), b"Hello!");

        assert_eq!(decode_base32_secret("   "), Err(TotpError::EmptySecret));
        assert!(matches!(
            decode_base32_secret("JBSWY3DP1"),
            Err(TotpError::InvalidBase32Char('1'))
        ));
        assert_eq!(
            decode_base32_secret("A"),
            Err(TotpError::InvalidBase32Padding)
        );
        assert_eq!(
            decode_base32_secret("JBSW=Y3DP"),
            Err(TotpError::InvalidBase32Padding)
        );
    }

    #[test]
    fn otpauth_uri_and_raw_secret_parsing_extract_metadata_and_redact_debug() {
        let uri = "otpauth://totp/Corp%20Bastion:alice%40corp.example?secret=jbswy3dpehpk3pxp&issuer=Corp%20Bastion&algorithm=SHA256&digits=8&period=60";
        let parsed = parse_totp_input(uri).unwrap();
        assert!(parsed.from_otpauth_uri);
        assert_eq!(parsed.secret_base32.expose(), "JBSWY3DPEHPK3PXP");
        assert!(parsed.config.enabled);
        assert_eq!(parsed.config.digits, 8);
        assert_eq!(parsed.config.period_secs, 60);
        assert_eq!(parsed.config.algorithm, TotpAlgorithm::Sha256);
        assert_eq!(parsed.config.issuer.as_deref(), Some("Corp Bastion"));
        assert_eq!(parsed.config.account.as_deref(), Some("alice@corp.example"));

        let dbg = format!("{parsed:?}");
        assert!(!dbg.contains("JBSWY3DPEHPK3PXP"));
        assert!(dbg.contains("[REDACTED]"));

        // Raw Base32 secret fallback
        let raw = parse_totp_input("JBSW Y3DP EHPK 3PXP").unwrap();
        assert!(!raw.from_otpauth_uri);
        assert_eq!(raw.secret_base32.expose(), "JBSWY3DPEHPK3PXP");
        assert_eq!(raw.config.digits, 6);
        assert_eq!(raw.config.period_secs, 30);
        assert_eq!(raw.config.algorithm, TotpAlgorithm::Sha1);

        // HOTP rejected cleanly
        let hotp = parse_totp_input("otpauth://hotp/Test:a?secret=JBSWY3DPEHPK3PXP&counter=1");
        assert!(matches!(hotp, Err(TotpError::UnsupportedOtpType(_))));

        // Missing secret rejected cleanly
        let missing = parse_totp_input("otpauth://totp/Test:a?issuer=Test");
        assert!(matches!(missing, Err(TotpError::InvalidOtpAuthUri(_))));
    }

    #[test]
    fn prompt_regex_matches_mfa_prompts_and_ignores_plain_passwords() {
        let cfg = TotpConfig {
            enabled: true,
            ..TotpConfig::default()
        };
        cfg.validate().unwrap();

        for prompt in [
            "Verification code: ",
            "Enter Google Authenticator code:",
            "One-time password:",
            "One time code: ",
            "TOTP code:",
            "Enter 2FA code: ",
            "MFA token: ",
            "OTP: ",
            "Enter passcode: ",
        ] {
            assert!(
                cfg.matches_kbi_prompt("", prompt),
                "expected TOTP regex to match prompt '{prompt}'"
            );
        }

        for non_totp in [
            "Password: ",
            "alice@prod.example.com's password: ",
            "Enter passphrase for key '/home/alice/.ssh/id_ed25519': ",
        ] {
            assert!(
                !cfg.matches_kbi_prompt("", non_totp),
                "TOTP regex must NOT falsely match '{non_totp}'"
            );
        }

        // Password prompt inside an MFA-labeled instruction still must not auto-fill TOTP!
        assert!(!cfg.matches_kbi_prompt("2FA Login", "Password: "));
        // Non-password prompt inside an MFA-labeled instruction does match.
        assert!(cfg.matches_kbi_prompt("Duo 2FA", "Code: "));

        // Invalid or oversized custom regex rejected safely.
        let bad = TotpConfig {
            enabled: true,
            prompt_regex: Some("(?i)(unclosed".to_string()),
            ..TotpConfig::default()
        };
        assert!(matches!(
            bad.validate(),
            Err(TotpError::InvalidPromptRegex(_))
        ));

        let huge = TotpConfig {
            enabled: true,
            prompt_regex: Some("a".repeat(MAX_PROMPT_REGEX_LEN + 1)),
            ..TotpConfig::default()
        };
        assert!(matches!(
            huge.validate(),
            Err(TotpError::InvalidPromptRegex(_))
        ));
    }

    #[test]
    fn totp_config_never_contains_secret_when_serialized_to_json_or_toml() {
        let parsed = parse_totp_input(
            "otpauth://totp/Prod:ops@prod?secret=JBSWY3DPEHPK3PXP&algorithm=SHA256&digits=6&period=30",
        )
        .unwrap();
        let json = serde_json::to_string(&parsed.config).unwrap();
        assert!(!json.contains("JBSWY3DPEHPK3PXP"));
        assert!(!json.to_ascii_lowercase().contains("secret"));

        let decoded: TotpConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, parsed.config);
    }
}
