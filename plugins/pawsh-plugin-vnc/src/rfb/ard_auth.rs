//! Pure-Rust Apple Remote Desktop (ARD) Diffie-Hellman authentication (RFB security type `30`).
//!
//! Protocol (macOS Screen Sharing / Apple Remote Desktop):
//! 1. Server sends `generator: u16 (BE)`, `key_len: u16 (BE)`, `modulus: [u8; key_len]`,
//!    `server_pub: [u8; key_len]`.
//! 2. Client enforces strict parameter & modulus bounds (`MIN_ARD_KEY_LEN..=MAX_ARD_KEY_LEN`)
//!    to prevent DoS from oversized Diffie-Hellman groups.
//! 3. Client picks a CSPRNG private exponent `a` (`2 <= a < p - 1`), computes:
//!    - `client_pub = g^a mod p` (zero-padded big-endian to `key_len` bytes)
//!    - `shared = server_pub^a mod p` (zero-padded big-endian to `key_len` bytes)
//!    - `aes_key = MD5(shared)` (16 bytes)
//! 4. Client constructs a 128-byte plaintext credential block:
//!    - `[0..64]`: NUL-terminated UTF-8 username (max 63 bytes + `0x00` + CSPRNG padding)
//!    - `[64..128]`: NUL-terminated UTF-8 password (max 63 bytes + `0x00` + CSPRNG padding)
//!
//!    All 8 × 16-byte blocks are encrypted with AES-128-ECB under `aes_key`.
//! 5. Client transmits `ciphertext (128 bytes) || client_pub (key_len bytes)`.
//!
//! All secret material (private key bytes, shared secret bytes, AES key, plaintext credentials)
//! is wrapped in [`Zeroizing`] and wiped on drop.

use crate::rfb::RfbError;
use crate::rfb::wire::read_u16_be;
use aes::Aes128;
use cipher::{Block, BlockCipherEncrypt, KeyInit};
use md5::{Digest, Md5};
use num_bigint::BigUint;
use pawsh_core::SecretString;
use ring::rand::{SecureRandom, SystemRandom};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::Zeroizing;

/// Minimum accepted Diffie-Hellman modulus/key byte length (`16` bytes = `128` bits).
pub const MIN_ARD_KEY_LEN: usize = 16;

/// Maximum accepted Diffie-Hellman modulus/key byte length (`512` bytes = `4096` bits)
/// to protect against CPU/memory DoS from maliciously oversized moduli.
pub const MAX_ARD_KEY_LEN: usize = 512;

/// Fixed byte length of each credential slot (username and password) in the ARD block.
pub const ARD_FIELD_LEN: usize = 64;

/// Total byte length of the AES-128-ECB encrypted ARD credential block (`64 + 64 = 128`).
pub const ARD_CREDENTIAL_BLOCK_LEN: usize = ARD_FIELD_LEN * 2;

/// Validated Apple ARD Diffie-Hellman parameters received from the RFB server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArdDhParams {
    pub generator: u16,
    pub key_len: usize,
    pub modulus: Vec<u8>,
    pub server_pub: Vec<u8>,
}

/// Outbound Apple ARD authentication response (`ciphertext || client_pub`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArdAuthResponse {
    pub ciphertext: [u8; ARD_CREDENTIAL_BLOCK_LEN],
    pub client_pub: Vec<u8>,
}

impl ArdAuthResponse {
    /// Serializes the wire payload (`128`-byte ciphertext followed by `key_len`-byte public key).
    pub fn to_wire_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(ARD_CREDENTIAL_BLOCK_LEN + self.client_pub.len());
        out.extend_from_slice(&self.ciphertext);
        out.extend_from_slice(&self.client_pub);
        out
    }
}

/// Validates Apple ARD DH parameters and enforces strict generator, subgroup, and DoS bounds.
pub fn validate_ard_params(params: &ArdDhParams) -> Result<(BigUint, BigUint, BigUint), RfbError> {
    if params.key_len > MAX_ARD_KEY_LEN {
        return Err(RfbError::PayloadLimitExceeded {
            size: params.key_len,
            limit: MAX_ARD_KEY_LEN,
        });
    }
    if params.key_len < MIN_ARD_KEY_LEN {
        return Err(RfbError::Protocol(format!(
            "Apple ARD DH key_len {} is below minimum {} bytes",
            params.key_len, MIN_ARD_KEY_LEN
        )));
    }
    if params.modulus.len() != params.key_len || params.server_pub.len() != params.key_len {
        return Err(RfbError::Protocol(format!(
            "Apple ARD DH parameter length mismatch (expected {} bytes, got modulus={}, server_pub={})",
            params.key_len,
            params.modulus.len(),
            params.server_pub.len()
        )));
    }
    if params.generator < 2 {
        return Err(RfbError::Protocol(format!(
            "Apple ARD DH generator {} must be >= 2",
            params.generator
        )));
    }

    let p = BigUint::from_bytes_be(&params.modulus);
    let g = BigUint::from(params.generator);
    let server_pub = BigUint::from_bytes_be(&params.server_pub);

    let three = BigUint::from(3u8);
    if p <= three {
        return Err(RfbError::Protocol(
            "Apple ARD DH modulus must be greater than 3".to_string(),
        ));
    }
    if g >= p {
        return Err(RfbError::Protocol(
            "Apple ARD DH generator must be strictly less than modulus".to_string(),
        ));
    }
    let one = BigUint::from(1u8);
    let p_minus_one = &p - &one;
    if server_pub <= one || server_pub >= p_minus_one {
        return Err(RfbError::Protocol(
            "Apple ARD DH server public key is outside safe range (1 < pub < p - 1)".to_string(),
        ));
    }

    Ok((g, p, server_pub))
}

/// Reads and validates Apple ARD Diffie-Hellman server parameters from `stream`.
pub async fn read_ard_params<R: AsyncRead + Unpin>(
    stream: &mut R,
) -> Result<ArdDhParams, RfbError> {
    let generator = read_u16_be(stream).await?;
    let key_len = usize::from(read_u16_be(stream).await?);

    // Enforce bounds BEFORE allocating modulus / server_pub buffers.
    if key_len > MAX_ARD_KEY_LEN {
        return Err(RfbError::PayloadLimitExceeded {
            size: key_len,
            limit: MAX_ARD_KEY_LEN,
        });
    }
    if key_len < MIN_ARD_KEY_LEN {
        return Err(RfbError::Protocol(format!(
            "Apple ARD DH key_len {key_len} is below minimum {MIN_ARD_KEY_LEN} bytes"
        )));
    }

    let mut modulus = vec![0u8; key_len];
    let mut server_pub = vec![0u8; key_len];
    stream.read_exact(&mut modulus).await?;
    stream.read_exact(&mut server_pub).await?;

    let params = ArdDhParams {
        generator,
        key_len,
        modulus,
        server_pub,
    };
    let _ = validate_ard_params(&params)?;
    Ok(params)
}

/// Encodes `value` as big-endian unsigned bytes left-padded with zeros to exactly `width` bytes.
pub fn encode_fixed_be(value: &BigUint, width: usize) -> Result<Zeroizing<Vec<u8>>, RfbError> {
    let raw = Zeroizing::new(value.to_bytes_be());
    if raw.len() > width {
        return Err(RfbError::Protocol(format!(
            "Apple ARD DH value ({} bytes) exceeds modulus length ({width} bytes)",
            raw.len()
        )));
    }
    let mut padded = Zeroizing::new(vec![0u8; width]);
    let offset = width - raw.len();
    padded[offset..].copy_from_slice(&raw);
    Ok(padded)
}

/// Derives the 16-byte AES-128 key from the zero-padded big-endian shared secret via MD5
/// (matching Apple Remote Desktop / macOS Screen Sharing specification).
pub fn derive_ard_aes_key(shared_secret_be: &[u8]) -> Zeroizing<[u8; 16]> {
    let digest = Md5::digest(shared_secret_be);
    let mut key = Zeroizing::new([0u8; 16]);
    key.copy_from_slice(&digest);
    key
}

/// Packs username (64 bytes) and password (64 bytes) with NUL terminators and random padding,
/// then encrypts all 128 bytes using AES-128-ECB under `aes_key`.
pub fn encrypt_ard_credentials(
    aes_key: &[u8; 16],
    username: &str,
    password: &SecretString,
    username_pad: &[u8; ARD_FIELD_LEN],
    password_pad: &[u8; ARD_FIELD_LEN],
) -> [u8; ARD_CREDENTIAL_BLOCK_LEN] {
    let mut plaintext = Zeroizing::new([0u8; ARD_CREDENTIAL_BLOCK_LEN]);

    // First 64 bytes: username (max 63 bytes + NUL + random pad)
    plaintext[..ARD_FIELD_LEN].copy_from_slice(username_pad);
    let user_bytes = username.as_bytes();
    let user_len = user_bytes.len().min(ARD_FIELD_LEN - 1);
    plaintext[..user_len].copy_from_slice(&user_bytes[..user_len]);
    plaintext[user_len] = 0;

    // Second 64 bytes: password (max 63 bytes + NUL + random pad)
    plaintext[ARD_FIELD_LEN..].copy_from_slice(password_pad);
    let pass_bytes = password.expose().as_bytes();
    let pass_len = pass_bytes.len().min(ARD_FIELD_LEN - 1);
    plaintext[ARD_FIELD_LEN..ARD_FIELD_LEN + pass_len].copy_from_slice(&pass_bytes[..pass_len]);
    plaintext[ARD_FIELD_LEN + pass_len] = 0;

    let key = cipher::Key::<Aes128>::from(*aes_key);
    let aes = Aes128::new(&key);

    let mut ciphertext = [0u8; ARD_CREDENTIAL_BLOCK_LEN];
    for chunk_idx in 0..(ARD_CREDENTIAL_BLOCK_LEN / 16) {
        let start = chunk_idx * 16;
        let mut block = Block::<Aes128>::default();
        block.copy_from_slice(&plaintext[start..start + 16]);
        aes.encrypt_block(&mut block);
        ciphertext[start..start + 16].copy_from_slice(&block);
    }
    ciphertext
}

/// Deterministic Apple ARD response builder for explicit private-exponent and padding inputs
/// (used by both production CSPRNG flow and cryptographic test vectors).
pub fn compute_ard_response_deterministic(
    params: &ArdDhParams,
    private_key_be: &[u8],
    username: &str,
    password: &SecretString,
    username_pad: &[u8; ARD_FIELD_LEN],
    password_pad: &[u8; ARD_FIELD_LEN],
) -> Result<ArdAuthResponse, RfbError> {
    let (g, p, server_pub) = validate_ard_params(params)?;
    let two = BigUint::from(2u8);
    let range = &p - BigUint::from(3u8);
    let raw_priv = BigUint::from_bytes_be(private_key_be);
    // Reduce into safe range [2, p - 2] so private exponent is never 0, 1, or p - 1.
    let priv_exp = (&raw_priv % &range) + &two;

    let client_pub_int = g.modpow(&priv_exp, &p);
    let shared_int = server_pub.modpow(&priv_exp, &p);

    let client_pub_padded = encode_fixed_be(&client_pub_int, params.key_len)?;
    let shared_padded = encode_fixed_be(&shared_int, params.key_len)?;

    let aes_key = derive_ard_aes_key(&shared_padded);
    let ciphertext =
        encrypt_ard_credentials(&aes_key, username, password, username_pad, password_pad);

    Ok(ArdAuthResponse {
        ciphertext,
        client_pub: (*client_pub_padded).clone(),
    })
}

/// Computes an Apple ARD authentication response using `ring::rand::SystemRandom` for the
/// ephemeral Diffie-Hellman private key and credential padding bytes.
pub fn compute_ard_response(
    params: &ArdDhParams,
    username: &str,
    password: &SecretString,
) -> Result<ArdAuthResponse, RfbError> {
    let _ = validate_ard_params(params)?;
    let rng = SystemRandom::new();

    let mut priv_bytes = Zeroizing::new(vec![0u8; params.key_len]);
    rng.fill(&mut priv_bytes).map_err(|_| {
        RfbError::Protocol("CSPRNG failed generating ARD DH private key".to_string())
    })?;

    let mut user_pad = Zeroizing::new([0u8; ARD_FIELD_LEN]);
    let mut pass_pad = Zeroizing::new([0u8; ARD_FIELD_LEN]);
    rng.fill(&mut *user_pad).map_err(|_| {
        RfbError::Protocol("CSPRNG failed generating ARD username padding".to_string())
    })?;
    rng.fill(&mut *pass_pad).map_err(|_| {
        RfbError::Protocol("CSPRNG failed generating ARD password padding".to_string())
    })?;

    compute_ard_response_deterministic(
        params,
        &priv_bytes,
        username,
        password,
        &user_pad,
        &pass_pad,
    )
}

/// Writes the Apple ARD response (`ciphertext || client_pub`) to `stream` and flushes.
pub async fn write_ard_response<W: AsyncWrite + Unpin>(
    stream: &mut W,
    response: &ArdAuthResponse,
) -> Result<(), RfbError> {
    stream.write_all(&response.ciphertext).await?;
    stream.write_all(&response.client_pub).await?;
    stream.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cipher::BlockCipherDecrypt;

    /// Standard 1024-bit MODP Group 2 prime (RFC 2409, 128 bytes — standard Apple ARD size).
    const OAKLEY_GROUP_2_PRIME_HEX: &str = "\
FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD1\
29024E088A67CC74020BBEA63B139B22514A08798E3404DD\
EF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245\
E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED\
EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE65381\
FFFFFFFFFFFFFFFF";

    fn decrypt_ard_block(aes_key: &[u8; 16], ciphertext: &[u8; 128]) -> [u8; 128] {
        let key = cipher::Key::<Aes128>::from(*aes_key);
        let aes = Aes128::new(&key);
        let mut out = [0u8; 128];
        for idx in 0..8 {
            let start = idx * 16;
            let mut block = Block::<Aes128>::default();
            block.copy_from_slice(&ciphertext[start..start + 16]);
            aes.decrypt_block(&mut block);
            out[start..start + 16].copy_from_slice(&block);
        }
        out
    }

    #[test]
    fn apple_ard_1024bit_dh_and_aes128_roundtrip_matches_server_derivation() {
        let p_bytes = hex::decode(OAKLEY_GROUP_2_PRIME_HEX).unwrap();
        assert_eq!(p_bytes.len(), 128);
        let p = BigUint::from_bytes_be(&p_bytes);
        let g = BigUint::from(2u16);

        // Server chooses private exponent b and computes server_pub = g^b mod p.
        let server_priv = BigUint::from_bytes_be(&[0x3Au8; 32]);
        let server_pub_int = g.modpow(&server_priv, &p);
        let server_pub_bytes = (*encode_fixed_be(&server_pub_int, 128).unwrap()).clone();

        let params = ArdDhParams {
            generator: 2,
            key_len: 128,
            modulus: p_bytes,
            server_pub: server_pub_bytes,
        };

        let client_priv = [0x5Cu8; 32];
        let user_pad = [0xAAu8; 64];
        let pass_pad = [0xBBu8; 64];
        let password = SecretString::new("apple-s3cr3t!");

        let resp = compute_ard_response_deterministic(
            &params,
            &client_priv,
            "macadmin",
            &password,
            &user_pad,
            &pass_pad,
        )
        .unwrap();
        assert_eq!(resp.client_pub.len(), 128);

        // Server derives shared secret = client_pub^b mod p, pads to 128 bytes, hashes via MD5.
        let client_pub_int = BigUint::from_bytes_be(&resp.client_pub);
        let server_shared = client_pub_int.modpow(&server_priv, &p);
        let server_shared_padded = encode_fixed_be(&server_shared, 128).unwrap();
        let server_aes_key = derive_ard_aes_key(&server_shared_padded);

        let plaintext = decrypt_ard_block(&server_aes_key, &resp.ciphertext);
        assert_eq!(&plaintext[..8], b"macadmin");
        assert_eq!(plaintext[8], 0);
        assert_eq!(&plaintext[9..64], &[0xAAu8; 55]);

        assert_eq!(&plaintext[64..77], b"apple-s3cr3t!");
        assert_eq!(plaintext[77], 0);
        assert_eq!(&plaintext[78..128], &[0xBBu8; 50]);
    }

    #[test]
    fn apple_ard_aes128_ecb_matches_nist_fips_197_test_vector() {
        // Verify AES-128-ECB primitive against NIST FIPS 197 Appendix B:
        // Key: 2b7e151628aed2a6abf7158809cf4f3c
        // Plaintext block 0: 3243f6a8885a308d313198a2e0370734
        // Expected ciphertext: 3925841d02dc09fbdc118597196a0b32
        let key: [u8; 16] = hex::decode("2b7e151628aed2a6abf7158809cf4f3c")
            .unwrap()
            .try_into()
            .unwrap();
        let pt_block: [u8; 16] = hex::decode("3243f6a8885a308d313198a2e0370734")
            .unwrap()
            .try_into()
            .unwrap();
        let expected_ct: [u8; 16] = hex::decode("3925841d02dc09fbdc118597196a0b32")
            .unwrap()
            .try_into()
            .unwrap();

        // Place pt_block into bytes 16..32 via username_pad with empty username (byte 0 = 0x00).
        let mut user_pad = [0u8; 64];
        user_pad[16..32].copy_from_slice(&pt_block);
        let ct = encrypt_ard_credentials(&key, "", &SecretString::new(""), &user_pad, &[0u8; 64]);
        assert_eq!(&ct[16..32], &expected_ct);
    }

    #[test]
    fn apple_ard_truncates_overlong_credentials_with_nul_terminator() {
        let long_user = "u".repeat(100);
        let long_pass = SecretString::new("p".repeat(100));
        let key = [0x11u8; 16];
        let ct = encrypt_ard_credentials(&key, &long_user, &long_pass, &[0xFF; 64], &[0xEE; 64]);
        let pt = decrypt_ard_block(&key, &ct);
        assert_eq!(&pt[..63], vec![b'u'; 63].as_slice());
        assert_eq!(pt[63], 0);
        assert_eq!(&pt[64..127], vec![b'p'; 63].as_slice());
        assert_eq!(pt[127], 0);
    }

    #[test]
    fn apple_ard_rejects_oversized_undersized_and_invalid_dh_parameters() {
        // Oversized key_len > MAX_ARD_KEY_LEN (DoS guard)
        let oversized = ArdDhParams {
            generator: 2,
            key_len: MAX_ARD_KEY_LEN + 1,
            modulus: vec![0xFF; MAX_ARD_KEY_LEN + 1],
            server_pub: vec![0x02; MAX_ARD_KEY_LEN + 1],
        };
        assert!(matches!(
            validate_ard_params(&oversized),
            Err(RfbError::PayloadLimitExceeded { size, limit })
                if size == MAX_ARD_KEY_LEN + 1 && limit == MAX_ARD_KEY_LEN
        ));

        // Undersized key_len < MIN_ARD_KEY_LEN
        let tiny = ArdDhParams {
            generator: 2,
            key_len: 8,
            modulus: vec![0xFF; 8],
            server_pub: vec![0x02; 8],
        };
        assert!(matches!(
            validate_ard_params(&tiny),
            Err(RfbError::Protocol(_))
        ));

        // Degenerate generator < 2
        let bad_gen = ArdDhParams {
            generator: 1,
            key_len: 16,
            modulus: vec![0xFF; 16],
            server_pub: vec![0x02; 16],
        };
        assert!(matches!(
            validate_ard_params(&bad_gen),
            Err(RfbError::Protocol(_))
        ));

        // Trivial server_pub == 1
        let mut pub_one = vec![0u8; 16];
        pub_one[15] = 1;
        let bad_pub = ArdDhParams {
            generator: 2,
            key_len: 16,
            modulus: vec![0xFF; 16],
            server_pub: pub_one,
        };
        assert!(matches!(
            validate_ard_params(&bad_pub),
            Err(RfbError::Protocol(_))
        ));

        // Trivial server_pub == p - 1
        let mut p_minus_1 = vec![0xFF; 16];
        p_minus_1[15] = 0xFE;
        let bad_pub_hi = ArdDhParams {
            generator: 2,
            key_len: 16,
            modulus: vec![0xFF; 16],
            server_pub: p_minus_1,
        };
        assert!(matches!(
            validate_ard_params(&bad_pub_hi),
            Err(RfbError::Protocol(_))
        ));
    }

    #[tokio::test]
    async fn read_ard_params_rejects_oversized_wire_key_len_before_reading_body() {
        let mut wire = Vec::new();
        wire.extend_from_slice(&2u16.to_be_bytes());
        wire.extend_from_slice(&u16::try_from(MAX_ARD_KEY_LEN + 128).unwrap().to_be_bytes());
        let mut cursor = std::io::Cursor::new(wire);
        let err = read_ard_params(&mut cursor).await.unwrap_err();
        assert!(matches!(
            err,
            RfbError::PayloadLimitExceeded { size, limit }
                if size == MAX_ARD_KEY_LEN + 128 && limit == MAX_ARD_KEY_LEN
        ));
    }
}
