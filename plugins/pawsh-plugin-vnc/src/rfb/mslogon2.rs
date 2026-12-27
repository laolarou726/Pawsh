//! Pure-Rust UltraVNC MS-Logon II authentication (RFB security type `113`).
//!
//! Protocol (UltraVNC MS-Logon II):
//! 1. Server sends three big-endian 64-bit unsigned integers (`24` bytes total):
//!    `generator: u64`, `modulus: u64`, `server_pub: u64`.
//! 2. Client validates parameters (`modulus >= 3`, `2 <= generator < modulus`,
//!    `2 <= server_pub < modulus - 1`, and rejects oversized/invalid moduli above
//!    `MAX_MSLOGON2_MODULUS`).
//! 3. Client chooses a CSPRNG 64-bit private exponent `a` (`2 <= a < modulus - 1`), computes
//!    with overflow-free `u128` modular arithmetic (zero external bignum deps):
//!    - `client_pub = generator^a mod modulus`
//!    - `shared_secret = server_pub^a mod modulus`
//! 4. Using `key_be = shared_secret.to_be_bytes()`:
//!    - DES key = RFB bit-reversed `key_be` (`byte.reverse_bits()` per byte)
//!    - DES-CBC IV = raw (un-reversed) `key_be`
//!
//!    Client encrypts two independent NUL-padded credential buffers with DES-CBC:
//!    - `username` (`256` bytes, max `255` UTF-8 bytes + NUL padding)
//!    - `password` (`64` bytes, max `63` UTF-8 bytes + NUL padding)
//! 5. Client transmits `client_pub (8 bytes BE) || enc_username (256 bytes) || enc_password (64 bytes)`.
//!
//! All secret key, IV, and plaintext credential buffers are wrapped in [`Zeroizing`].

use crate::rfb::RfbError;
use cipher::{Block, BlockCipherEncrypt, KeyInit};
use des::Des;
use pawsh_core::SecretString;
use ring::rand::{SecureRandom, SystemRandom};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::Zeroizing;

/// Fixed byte length of the MS-Logon II username buffer.
pub const MSLOGON2_USERNAME_LEN: usize = 256;

/// Fixed byte length of the MS-Logon II password buffer.
pub const MSLOGON2_PASSWORD_LEN: usize = 64;

/// Maximum permitted MS-Logon II modulus (`i64::MAX`, matching UltraVNC `dh.cpp`'s `MAX_VALUE`).
///
/// UltraVNC's 64-bit DH implementation restricts primes to positive signed 64-bit integers
/// (`<= 0x7FFF_FFFF_FFFF_FFFF`). Rejecting moduli above this cap prevents interoperability
/// failures and rejects malformed/oversized wire values.
pub const MAX_MSLOGON2_MODULUS: u64 = i64::MAX as u64;

/// Validated MS-Logon II 64-bit Diffie-Hellman server parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MsLogon2Params {
    pub generator: u64,
    pub modulus: u64,
    pub server_pub: u64,
}

/// Outbound MS-Logon II wire payload (`8 + 256 + 64 = 328` bytes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MsLogon2Response {
    pub client_pub: u64,
    pub encrypted_username: [u8; MSLOGON2_USERNAME_LEN],
    pub encrypted_password: [u8; MSLOGON2_PASSWORD_LEN],
}

impl MsLogon2Response {
    /// Serializes the 328-byte wire response (`client_pub || encrypted_username || encrypted_password`).
    pub fn to_wire_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + MSLOGON2_USERNAME_LEN + MSLOGON2_PASSWORD_LEN);
        out.extend_from_slice(&self.client_pub.to_be_bytes());
        out.extend_from_slice(&self.encrypted_username);
        out.extend_from_slice(&self.encrypted_password);
        out
    }
}

/// Overflow-free 64-bit modular exponentiation `(base^exp) mod modulus` using `u128` intermediates.
#[inline]
pub fn modpow_u64(base: u64, exp: u64, modulus: u64) -> u64 {
    if modulus <= 1 {
        return 0;
    }
    let m = u128::from(modulus);
    let mut b = u128::from(base) % m;
    let mut e = exp;
    let mut result = 1u128;
    while e > 0 {
        if (e & 1) == 1 {
            result = (result * b) % m;
        }
        b = (b * b) % m;
        e >>= 1;
    }
    u64::try_from(result).unwrap_or(0)
}

/// Validates MS-Logon II DH parameters against subgroup, degenerate, and modulus bounds.
pub fn validate_mslogon2_params(params: MsLogon2Params) -> Result<(), RfbError> {
    if params.modulus > MAX_MSLOGON2_MODULUS {
        return Err(RfbError::Protocol(format!(
            "MS-Logon II modulus {} exceeds maximum allowed 63-bit DH modulus ({MAX_MSLOGON2_MODULUS})",
            params.modulus
        )));
    }
    if params.modulus < 5 {
        return Err(RfbError::Protocol(format!(
            "MS-Logon II modulus {} is too small (must be >= 5)",
            params.modulus
        )));
    }
    if params.generator < 2 || params.generator >= params.modulus {
        return Err(RfbError::Protocol(format!(
            "MS-Logon II generator {} is outside valid range [2, modulus)",
            params.generator
        )));
    }
    if params.server_pub <= 1 || params.server_pub >= params.modulus - 1 {
        return Err(RfbError::Protocol(format!(
            "MS-Logon II server public key {} is outside safe range (1 < pub < modulus - 1)",
            params.server_pub
        )));
    }
    Ok(())
}

/// Reads and validates the 24-byte MS-Logon II Diffie-Hellman server message.
pub async fn read_mslogon2_params<R: AsyncRead + Unpin>(
    stream: &mut R,
) -> Result<MsLogon2Params, RfbError> {
    let mut raw = [0u8; 24];
    stream.read_exact(&mut raw).await?;
    let generator = u64::from_be_bytes([
        raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
    ]);
    let modulus = u64::from_be_bytes([
        raw[8], raw[9], raw[10], raw[11], raw[12], raw[13], raw[14], raw[15],
    ]);
    let server_pub = u64::from_be_bytes([
        raw[16], raw[17], raw[18], raw[19], raw[20], raw[21], raw[22], raw[23],
    ]);
    let params = MsLogon2Params {
        generator,
        modulus,
        server_pub,
    };
    validate_mslogon2_params(params)?;
    Ok(params)
}

/// Encrypts a fixed-size multiple-of-8-bytes buffer using UltraVNC's MS-Logon II DES-CBC scheme:
/// - DES key = RFB bit-reversed `shared_secret.to_be_bytes()`
/// - IV = un-reversed `shared_secret.to_be_bytes()`
pub fn encrypt_mslogon2_des_cbc<const N: usize>(
    shared_secret: u64,
    plaintext: &[u8; N],
) -> [u8; N] {
    let raw_key = Zeroizing::new(shared_secret.to_be_bytes());
    let mut reversed_key = Zeroizing::new([0u8; 8]);
    for (dst, &src) in reversed_key.iter_mut().zip(raw_key.iter()) {
        *dst = src.reverse_bits();
    }

    let key = cipher::Key::<Des>::from(*reversed_key);
    let des = Des::new(&key);

    let mut out = [0u8; N];
    let mut prev = Zeroizing::new(*raw_key);
    let blocks = N / 8;
    for blk_idx in 0..blocks {
        let start = blk_idx * 8;
        let mut block = Block::<Des>::default();
        for i in 0..8 {
            block[i] = plaintext[start + i] ^ prev[i];
        }
        des.encrypt_block(&mut block);
        out[start..start + 8].copy_from_slice(&block);
        prev.copy_from_slice(&block);
    }
    out
}

/// Deterministic MS-Logon II response builder with explicit private exponent `raw_private_key`.
pub fn compute_mslogon2_response_deterministic(
    params: MsLogon2Params,
    raw_private_key: u64,
    username: &str,
    password: &SecretString,
) -> Result<MsLogon2Response, RfbError> {
    validate_mslogon2_params(params)?;

    // Reduce into safe range [2, modulus - 2]
    let range = params.modulus - 3;
    let priv_exp = (raw_private_key % range) + 2;

    let client_pub = modpow_u64(params.generator, priv_exp, params.modulus);
    let shared_secret = Zeroizing::new(modpow_u64(params.server_pub, priv_exp, params.modulus));

    let mut user_buf = Zeroizing::new([0u8; MSLOGON2_USERNAME_LEN]);
    let user_bytes = username.as_bytes();
    let user_len = user_bytes.len().min(MSLOGON2_USERNAME_LEN - 1);
    user_buf[..user_len].copy_from_slice(&user_bytes[..user_len]);

    let mut pass_buf = Zeroizing::new([0u8; MSLOGON2_PASSWORD_LEN]);
    let pass_bytes = password.expose().as_bytes();
    let pass_len = pass_bytes.len().min(MSLOGON2_PASSWORD_LEN - 1);
    pass_buf[..pass_len].copy_from_slice(&pass_bytes[..pass_len]);

    let encrypted_username = encrypt_mslogon2_des_cbc(*shared_secret, &user_buf);
    let encrypted_password = encrypt_mslogon2_des_cbc(*shared_secret, &pass_buf);

    Ok(MsLogon2Response {
        client_pub,
        encrypted_username,
        encrypted_password,
    })
}

/// Computes an MS-Logon II response using `ring::rand::SystemRandom` for the private DH exponent.
pub fn compute_mslogon2_response(
    params: MsLogon2Params,
    username: &str,
    password: &SecretString,
) -> Result<MsLogon2Response, RfbError> {
    validate_mslogon2_params(params)?;
    let rng = SystemRandom::new();
    let mut raw = Zeroizing::new([0u8; 8]);
    rng.fill(&mut *raw).map_err(|_| {
        RfbError::Protocol("CSPRNG failed generating MS-Logon II DH private key".to_string())
    })?;
    let priv_seed = u64::from_be_bytes(*raw);
    compute_mslogon2_response_deterministic(params, priv_seed, username, password)
}

/// Writes the 328-byte MS-Logon II authentication payload to `stream` and flushes.
pub async fn write_mslogon2_response<W: AsyncWrite + Unpin>(
    stream: &mut W,
    response: &MsLogon2Response,
) -> Result<(), RfbError> {
    stream.write_all(&response.client_pub.to_be_bytes()).await?;
    stream.write_all(&response.encrypted_username).await?;
    stream.write_all(&response.encrypted_password).await?;
    stream.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cipher::BlockCipherDecrypt;

    fn decrypt_mslogon2_des_cbc<const N: usize>(
        shared_secret: u64,
        ciphertext: &[u8; N],
    ) -> [u8; N] {
        let raw_key = shared_secret.to_be_bytes();
        let reversed_key = raw_key.map(u8::reverse_bits);
        let key = cipher::Key::<Des>::from(reversed_key);
        let des = Des::new(&key);

        let mut out = [0u8; N];
        let mut prev = raw_key;
        for blk_idx in 0..(N / 8) {
            let start = blk_idx * 8;
            let mut block = Block::<Des>::default();
            block.copy_from_slice(&ciphertext[start..start + 8]);
            let saved_ct: [u8; 8] = ciphertext[start..start + 8].try_into().unwrap();
            des.decrypt_block(&mut block);
            for i in 0..8 {
                out[start + i] = block[i] ^ prev[i];
            }
            prev = saved_ct;
        }
        out
    }

    #[test]
    fn modpow_u64_handles_63bit_primes_without_overflow() {
        // 2^61 - 1 is a Mersenne prime (2_305_843_009_213_693_951)
        let p: u64 = (1u64 << 61) - 1;
        let g: u64 = 5;
        let a: u64 = 0x1234_5678_9ABC_DEF1;
        let b: u64 = 0x0FED_CBA9_8765_4321;

        let pub_a = modpow_u64(g, a, p);
        let pub_b = modpow_u64(g, b, p);
        let shared_a = modpow_u64(pub_b, a, p);
        let shared_b = modpow_u64(pub_a, b, p);
        assert_eq!(shared_a, shared_b);
        assert_ne!(shared_a, 0);

        // Classic small DH vector: g=5, p=23, a=6 -> 8, b=15 -> 19, shared=2
        assert_eq!(modpow_u64(5, 6, 23), 8);
        assert_eq!(modpow_u64(5, 15, 23), 19);
        assert_eq!(modpow_u64(19, 6, 23), 2);
        assert_eq!(modpow_u64(8, 15, 23), 2);
    }

    #[test]
    fn mslogon2_dh_and_des_cbc_roundtrip_matches_server_and_zero_iv_vector() {
        // 1. Verify DES-CBC with shared_secret = 0 against NIST FIPS 46-3 DES zero vector:
        //    First block (0 ^ 0) -> 0x8CA64DE9C1B123A7;
        //    Second block (0 ^ C0) -> DES_ENC(0, C0) must differ from C0 (proves CBC chaining, not ECB!).
        let ct_zero = encrypt_mslogon2_des_cbc(0, &[0u8; 16]);
        assert_eq!(
            &ct_zero[0..8],
            &[0x8C, 0xA6, 0x4D, 0xE9, 0xC1, 0xB1, 0x23, 0xA7]
        );
        assert_ne!(&ct_zero[8..16], &ct_zero[0..8]);
        assert_eq!(decrypt_mslogon2_des_cbc(0, &ct_zero), [0u8; 16]);

        // 2. Full 63-bit DH + DES-CBC credential roundtrip with server key derivation.
        let p: u64 = (1u64 << 61) - 1;
        let g: u64 = 7;
        let server_priv: u64 = 0x0543_2109_8765_4321;
        let server_pub = modpow_u64(g, server_priv, p);
        let params = MsLogon2Params {
            generator: g,
            modulus: p,
            server_pub,
        };

        let resp = compute_mslogon2_response_deterministic(
            params,
            0x0123_4567_89AB_CDEF,
            "CORP\\alice",
            &SecretString::new("WinPass#2026"),
        )
        .unwrap();
        assert_eq!(resp.to_wire_bytes().len(), 328);

        let server_shared = modpow_u64(resp.client_pub, server_priv, p);
        let dec_user = decrypt_mslogon2_des_cbc(server_shared, &resp.encrypted_username);
        let dec_pass = decrypt_mslogon2_des_cbc(server_shared, &resp.encrypted_password);

        let user_end = dec_user.iter().position(|&b| b == 0).unwrap();
        let pass_end = dec_pass.iter().position(|&b| b == 0).unwrap();
        assert_eq!(&dec_user[..user_end], b"CORP\\alice");
        assert_eq!(&dec_pass[..pass_end], b"WinPass#2026");
        // Verify all remaining bytes are NUL-padded
        assert!(dec_user[user_end..].iter().all(|&b| b == 0));
        assert!(dec_pass[pass_end..].iter().all(|&b| b == 0));
    }

    #[test]
    fn mslogon2_rejects_oversized_and_invalid_dh_parameters() {
        // Oversized modulus (> i64::MAX / UltraVNC MAX_VALUE)
        let oversized = MsLogon2Params {
            generator: 5,
            modulus: MAX_MSLOGON2_MODULUS + 1,
            server_pub: 12345,
        };
        assert!(matches!(
            validate_mslogon2_params(oversized),
            Err(RfbError::Protocol(_))
        ));

        // Too-small modulus
        assert!(
            validate_mslogon2_params(MsLogon2Params {
                generator: 2,
                modulus: 3,
                server_pub: 2,
            })
            .is_err()
        );

        // Degenerate generator
        assert!(
            validate_mslogon2_params(MsLogon2Params {
                generator: 1,
                modulus: 23,
                server_pub: 8,
            })
            .is_err()
        );

        // Trivial server_pub == 1 or p - 1
        assert!(
            validate_mslogon2_params(MsLogon2Params {
                generator: 5,
                modulus: 23,
                server_pub: 1,
            })
            .is_err()
        );
        assert!(
            validate_mslogon2_params(MsLogon2Params {
                generator: 5,
                modulus: 23,
                server_pub: 22,
            })
            .is_err()
        );
    }
}
