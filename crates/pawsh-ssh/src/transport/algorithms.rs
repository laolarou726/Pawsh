//! OpenSSH algorithm list selection (`Ciphers`, `KexAlgorithms`, `HostKeyAlgorithms`, `MACs`,
//! `PubkeyAcceptedAlgorithms` / `PubkeyAcceptedKeyTypes`) with `+` / `-` / `^` modifier syntax
//! and per-host `legacy_compatibility` crypto negotiation for `russh::Preferred`.

use crate::ssh_config::glob_match_ci;
use crate::types::SshProfile;
use russh::keys::key::ALL_KEY_TYPES;
use russh::{Preferred, cipher, kex, mac};
use ssh_key::{Algorithm, EcdsaCurve, HashAlg};
use std::borrow::Cow;

/// Modern KEX algorithms strictly excluding SHA-1 (`diffie-hellman-*-sha1`).
const MODERN_KEX_ALGORITHMS: &[kex::Name] = &[
    kex::MLKEM768X25519_SHA256,
    kex::CURVE25519,
    kex::CURVE25519_PRE_RFC_8731,
    kex::DH_GEX_SHA256,
    kex::DH_G18_SHA512,
    kex::DH_G17_SHA512,
    kex::DH_G16_SHA512,
    kex::DH_G15_SHA512,
    kex::DH_G14_SHA256,
    kex::ECDH_SHA2_NISTP256,
    kex::ECDH_SHA2_NISTP384,
    kex::ECDH_SHA2_NISTP521,
];

/// Additional legacy SHA-1 KEX algorithms enabled when `legacy_compatibility == true`.
const LEGACY_EXTRA_KEX_ALGORITHMS: &[kex::Name] =
    &[kex::DH_GEX_SHA1, kex::DH_G14_SHA1, kex::DH_G1_SHA1];

/// Client KEX extension pseudo-algorithms preserved so RFC 8308 `server-sig-algs` and
/// OpenSSH strict-KEX mitigation remain active.
const CLIENT_KEX_EXTENSIONS: &[kex::Name] = &[
    kex::EXTENSION_SUPPORT_AS_CLIENT,
    kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT,
];

/// Modern host-key algorithms strictly excluding SHA-1 `ssh-rsa`.
const MODERN_HOST_KEY_ALGORITHMS: &[Algorithm] = &[
    Algorithm::Ed25519,
    Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP256,
    },
    Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP384,
    },
    Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP521,
    },
    Algorithm::Rsa {
        hash: Some(HashAlg::Sha512),
    },
    Algorithm::Rsa {
        hash: Some(HashAlg::Sha256),
    },
    Algorithm::MlDsa44Ed25519,
    Algorithm::MlDsa87P384,
];

/// Modern user public-key authentication algorithms strictly excluding SHA-1 `ssh-rsa`.
const MODERN_PUBKEY_ALGORITHMS: &[Algorithm] = &[
    Algorithm::Ed25519,
    Algorithm::SkEd25519,
    Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP256,
    },
    Algorithm::SkEcdsaSha2NistP256,
    Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP384,
    },
    Algorithm::Ecdsa {
        curve: EcdsaCurve::NistP521,
    },
    Algorithm::Rsa {
        hash: Some(HashAlg::Sha512),
    },
    Algorithm::Rsa {
        hash: Some(HashAlg::Sha256),
    },
    Algorithm::MlDsa44Ed25519,
    Algorithm::MlDsa87P384,
];

/// Legacy SHA-1 RSA algorithm (`ssh-rsa`) enabled when `legacy_compatibility == true`.
const LEGACY_SHA1_RSA: Algorithm = Algorithm::Rsa { hash: None };

/// Modern AEAD and CTR ciphers strictly excluding CBC modes and plaintext (`none`/`clear`).
const MODERN_CIPHERS: &[cipher::Name] = &[
    cipher::CHACHA20_POLY1305,
    cipher::AES_256_GCM,
    cipher::AES_128_GCM,
    cipher::AES_256_CTR,
    cipher::AES_192_CTR,
    cipher::AES_128_CTR,
];

/// Legacy AES-CBC ciphers enabled when `legacy_compatibility == true`.
const LEGACY_EXTRA_CIPHERS: &[cipher::Name] = &[
    cipher::AES_128_CBC,
    cipher::AES_192_CBC,
    cipher::AES_256_CBC,
];

/// Modern SHA-2 MAC algorithms strictly excluding SHA-1 and `none`.
const MODERN_MACS: &[mac::Name] = &[
    mac::HMAC_SHA512_ETM,
    mac::HMAC_SHA256_ETM,
    mac::HMAC_SHA512,
    mac::HMAC_SHA256,
];

/// Legacy SHA-1 MAC algorithms enabled when `legacy_compatibility == true`.
const LEGACY_EXTRA_MACS: &[mac::Name] = &[mac::HMAC_SHA1_ETM, mac::HMAC_SHA1];

/// Applies an OpenSSH algorithm list specification (`+a,b`, `-a,b`, `^a,b`, or explicit `a,b`)
/// onto `base`, returning the deduplicated resolved list.
///
/// - `+list`: appends recognized items not already present in `base`.
/// - `-list`: removes items whose canonical name matches any comma-separated glob pattern.
/// - `^list`: prepends recognized items in order, preserving remaining items from `base`.
/// - `list`: replaces `base` with the recognized items (falling back to `base` if none are
///   supported by `russh` so KEX negotiation never fails due to an empty proposal).
pub fn apply_algorithm_spec<T, P, N>(
    base: Vec<T>,
    spec: Option<&str>,
    kind_label: &str,
    parse_item: P,
    item_name: N,
) -> Vec<T>
where
    T: Clone + PartialEq,
    P: Fn(&str) -> Option<T>,
    N: Fn(&T) -> &str,
{
    let Some(raw) = spec.map(str::trim).filter(|s| !s.is_empty()) else {
        return base;
    };

    if let Some(rest) = raw.strip_prefix('+') {
        let mut out = base;
        for tok in split_algo_tokens(rest) {
            if let Some(item) = parse_item(tok) {
                if !out.contains(&item) {
                    out.push(item);
                }
            } else {
                tracing::debug!(
                    kind = kind_label,
                    algorithm = tok,
                    "ignoring unsupported SSH algorithm in '+' modifier"
                );
            }
        }
        return out;
    }

    if let Some(rest) = raw.strip_prefix('-') {
        let patterns: Vec<&str> = split_algo_tokens(rest).collect();
        if patterns.is_empty() {
            return base;
        }
        let filtered: Vec<T> = base
            .iter()
            .filter(|item| {
                let name = item_name(item);
                !patterns.iter().any(|pat| glob_match_ci(pat, name))
            })
            .cloned()
            .collect();
        if filtered.is_empty() {
            tracing::warn!(
                kind = kind_label,
                spec = raw,
                "OpenSSH '-' algorithm filter removed all supported algorithms; keeping defaults"
            );
            return base;
        }
        return filtered;
    }

    if let Some(rest) = raw.strip_prefix('^') {
        let mut out = Vec::with_capacity(base.len());
        for tok in split_algo_tokens(rest) {
            if let Some(item) = parse_item(tok) {
                if !out.contains(&item) {
                    out.push(item);
                }
            } else {
                tracing::debug!(
                    kind = kind_label,
                    algorithm = tok,
                    "ignoring unsupported SSH algorithm in '^' modifier"
                );
            }
        }
        for item in base {
            if !out.contains(&item) {
                out.push(item);
            }
        }
        return out;
    }

    let mut explicit = Vec::new();
    for tok in split_algo_tokens(raw) {
        if let Some(item) = parse_item(tok) {
            if !explicit.contains(&item) {
                explicit.push(item);
            }
        } else {
            tracing::debug!(
                kind = kind_label,
                algorithm = tok,
                "ignoring unsupported SSH algorithm in explicit list"
            );
        }
    }
    if explicit.is_empty() {
        tracing::warn!(
            kind = kind_label,
            spec = raw,
            "no supported SSH algorithms matched explicit list; falling back to defaults"
        );
        return base;
    }
    explicit
}

fn split_algo_tokens(raw: &str) -> impl Iterator<Item = &str> {
    raw.split(',').map(str::trim).filter(|s| !s.is_empty())
}

/// Parses a supported KEX algorithm name (excluding `"none"` and extension pseudo-names).
pub fn parse_kex_name(token: &str) -> Option<kex::Name> {
    if token.eq_ignore_ascii_case("none") {
        return None;
    }
    kex::ALL_KEX_ALGORITHMS
        .iter()
        .copied()
        .find(|name| name.as_ref().eq_ignore_ascii_case(token))
        .copied()
}

/// Parses a supported encrypted cipher name (strictly excluding plaintext `"none"` / `"clear"`).
pub fn parse_cipher_name(token: &str) -> Option<cipher::Name> {
    if token.eq_ignore_ascii_case("none") || token.eq_ignore_ascii_case("clear") {
        return None;
    }
    cipher::ALL_CIPHERS
        .iter()
        .copied()
        .find(|name| name.as_ref().eq_ignore_ascii_case(token))
        .copied()
}

/// Parses a supported MAC algorithm name (strictly excluding `"none"`).
pub fn parse_mac_name(token: &str) -> Option<mac::Name> {
    if token.eq_ignore_ascii_case("none") {
        return None;
    }
    mac::ALL_MAC_ALGORITHMS
        .iter()
        .copied()
        .find(|name| name.as_ref().eq_ignore_ascii_case(token))
        .copied()
}

/// Parses a supported SSH key algorithm name (plain algorithm, e.g. `ssh-ed25519`, `rsa-sha2-512`, `ssh-rsa`).
pub fn parse_key_algorithm(token: &str) -> Option<Algorithm> {
    ALL_KEY_TYPES
        .iter()
        .find(|alg| alg.as_str().eq_ignore_ascii_case(token))
        .cloned()
}

/// Parses a supported SSH host-key certificate algorithm name (e.g. `ssh-ed25519-cert-v01@openssh.com`)
/// into its underlying [`Algorithm`].
pub fn parse_cert_key_algorithm(token: &str) -> Option<Algorithm> {
    ALL_KEY_TYPES
        .iter()
        .find(|alg| alg.to_certificate_type().eq_ignore_ascii_case(token))
        .cloned()
}

/// Builds a [`russh::Preferred`] algorithm preference table for `profile`, honoring:
/// - `profile.legacy_compatibility`: when `false` (default), strictly enforces modern crypto
///   (excluding SHA-1 `ssh-rsa`, `diffie-hellman-*-sha1`, AES-CBC, and `hmac-sha1*`); when `true`,
///   appends legacy algorithms supported by `russh` alongside modern defaults.
/// - Explicit OpenSSH `KexAlgorithms`, `HostKeyAlgorithms`, `Ciphers`, and `MACs` specifications
///   (including `+`, `-`, `^`, and explicit comma-separated lists).
/// - `@cert-authority` host-certificate advertising when `has_cert_authority` is `true` or when
///   `HostKeyAlgorithms` explicitly references `*-cert-v01@openssh.com` algorithms.
pub fn build_preferred_algorithms(profile: &SshProfile, has_cert_authority: bool) -> Preferred {
    let mut base_kex = MODERN_KEX_ALGORITHMS.to_vec();
    let mut base_keys = MODERN_HOST_KEY_ALGORITHMS.to_vec();
    let mut base_ciphers = MODERN_CIPHERS.to_vec();
    let mut base_macs = MODERN_MACS.to_vec();

    if profile.legacy_compatibility {
        for &alg in LEGACY_EXTRA_KEX_ALGORITHMS {
            if !base_kex.contains(&alg) {
                base_kex.push(alg);
            }
        }
        if !base_keys.contains(&LEGACY_SHA1_RSA) {
            base_keys.push(LEGACY_SHA1_RSA);
        }
        for &alg in LEGACY_EXTRA_CIPHERS {
            if !base_ciphers.contains(&alg) {
                base_ciphers.push(alg);
            }
        }
        for &alg in LEGACY_EXTRA_MACS {
            if !base_macs.contains(&alg) {
                base_macs.push(alg);
            }
        }
    }

    let mut resolved_kex = apply_algorithm_spec(
        base_kex,
        profile.kex_algorithms.as_deref(),
        "KexAlgorithms",
        parse_kex_name,
        |name| name.as_ref(),
    );
    for &ext in CLIENT_KEX_EXTENSIONS {
        if !resolved_kex.contains(&ext) {
            resolved_kex.push(ext);
        }
    }

    let resolved_ciphers = apply_algorithm_spec(
        base_ciphers,
        profile.ciphers.as_deref(),
        "Ciphers",
        parse_cipher_name,
        |name| name.as_ref(),
    );

    let resolved_macs = apply_algorithm_spec(
        base_macs,
        profile.macs.as_deref(),
        "MACs",
        parse_mac_name,
        |name| name.as_ref(),
    );

    let resolved_keys = apply_algorithm_spec(
        base_keys,
        profile.host_key_algorithms.as_deref(),
        "HostKeyAlgorithms",
        parse_key_algorithm,
        Algorithm::as_str,
    );

    // Collect any explicit certificate algorithms mentioned in HostKeyAlgorithms, or mirror
    // `resolved_keys` when `@cert-authority` exists in known_hosts.
    let explicit_cert_algs: Vec<Algorithm> =
        profile
            .host_key_algorithms
            .as_deref()
            .map_or_default(|spec| {
                let trimmed = spec.trim().trim_start_matches(['+', '-', '^']);
                let mut certs = Vec::new();
                if !spec.trim().starts_with('-') {
                    for tok in split_algo_tokens(trimmed) {
                        if let Some(alg) = parse_cert_key_algorithm(tok)
                            && !certs.contains(&alg)
                        {
                            certs.push(alg);
                        }
                    }
                }
                certs
            });

    let host_key_certificates = if !explicit_cert_algs.is_empty() {
        Cow::Owned(explicit_cert_algs)
    } else if has_cert_authority {
        Cow::Owned(resolved_keys.clone())
    } else {
        Cow::Borrowed(&[] as &[Algorithm])
    };

    Preferred {
        kex: Cow::Owned(resolved_kex),
        key: Cow::Owned(resolved_keys),
        host_key_certificates,
        cipher: Cow::Owned(resolved_ciphers),
        mac: Cow::Owned(resolved_macs),
        compression: Preferred::DEFAULT.compression,
    }
}

/// Resolves the ordered list of accepted client public-key authentication algorithms from
/// `profile.legacy_compatibility` and `profile.pubkey_accepted_algorithms`.
pub fn resolve_pubkey_accepted_algorithms(profile: &SshProfile) -> Vec<Algorithm> {
    let mut base = MODERN_PUBKEY_ALGORITHMS.to_vec();
    if profile.legacy_compatibility && !base.contains(&LEGACY_SHA1_RSA) {
        base.push(LEGACY_SHA1_RSA);
    }

    // Support both plain key names (`ssh-rsa`) and cert names (`ssh-ed25519-cert-v01@openssh.com`).
    apply_algorithm_spec(
        base,
        profile.pubkey_accepted_algorithms.as_deref(),
        "PubkeyAcceptedAlgorithms",
        |tok| parse_key_algorithm(tok).or_else(|| parse_cert_key_algorithm(tok)),
        Algorithm::as_str,
    )
}

/// Extracts the ordered RSA signature hash algorithms permitted by `accepted`
/// (`Some(Sha512)`, `Some(Sha256)`, and `None` for legacy `ssh-rsa` SHA-1).
pub fn resolve_allowed_rsa_hashes(accepted: &[Algorithm]) -> Vec<Option<HashAlg>> {
    let mut hashes = Vec::new();
    for alg in accepted {
        if let Algorithm::Rsa { hash } = alg
            && !hashes.contains(hash)
        {
            hashes.push(*hash);
        }
    }
    hashes
}

/// Returns `true` if a public key algorithm is allowed by `accepted`.
pub fn is_pubkey_algorithm_accepted(alg: &Algorithm, accepted: &[Algorithm]) -> bool {
    if matches!(alg, Algorithm::Rsa { .. }) {
        accepted.iter().any(|a| matches!(a, Algorithm::Rsa { .. }))
    } else {
        accepted.contains(alg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modern_default_strictly_excludes_weak_legacy_algorithms() {
        let profile = SshProfile::new("modern", "10.0.0.1", "ops");
        assert!(!profile.legacy_compatibility);

        let pref = build_preferred_algorithms(&profile, false);

        // No SHA-1 KEX (DH group1/14/gex-sha1)
        assert!(!pref.kex.contains(&kex::DH_G1_SHA1));
        assert!(!pref.kex.contains(&kex::DH_G14_SHA1));
        assert!(!pref.kex.contains(&kex::DH_GEX_SHA1));
        assert!(pref.kex.contains(&kex::CURVE25519));
        assert!(pref.kex.contains(&kex::EXTENSION_SUPPORT_AS_CLIENT));
        assert!(
            pref.kex
                .contains(&kex::EXTENSION_OPENSSH_STRICT_KEX_AS_CLIENT)
        );

        // No ssh-rsa (SHA-1) host key
        assert!(!pref.key.contains(&Algorithm::Rsa { hash: None }));
        assert!(pref.key.contains(&Algorithm::Ed25519));
        assert!(pref.key.contains(&Algorithm::Rsa {
            hash: Some(HashAlg::Sha256),
        }));

        // No AES-CBC ciphers or none/clear
        assert!(!pref.cipher.contains(&cipher::AES_128_CBC));
        assert!(!pref.cipher.contains(&cipher::AES_192_CBC));
        assert!(!pref.cipher.contains(&cipher::AES_256_CBC));
        assert!(!pref.cipher.contains(&cipher::NONE));
        assert!(!pref.cipher.contains(&cipher::CLEAR));
        assert!(pref.cipher.contains(&cipher::CHACHA20_POLY1305));
        assert!(pref.cipher.contains(&cipher::AES_256_GCM));

        // No SHA-1 MACs
        assert!(!pref.mac.contains(&mac::HMAC_SHA1));
        assert!(!pref.mac.contains(&mac::HMAC_SHA1_ETM));
        assert!(pref.mac.contains(&mac::HMAC_SHA256_ETM));

        // No ssh-rsa (SHA-1) in accepted pubkey algorithms
        let pubkeys = resolve_pubkey_accepted_algorithms(&profile);
        assert!(!pubkeys.contains(&Algorithm::Rsa { hash: None }));
        assert_eq!(
            resolve_allowed_rsa_hashes(&pubkeys),
            vec![Some(HashAlg::Sha512), Some(HashAlg::Sha256)]
        );
    }

    #[test]
    fn legacy_compatibility_enables_sha1_dh_group1_cbc_and_hmac_sha1_alongside_modern() {
        let mut profile = SshProfile::new("cisco-ios", "192.168.1.1", "admin");
        profile.legacy_compatibility = true;

        let pref = build_preferred_algorithms(&profile, false);

        // Modern algorithms stay preferred first, legacy appended
        assert!(pref.kex.contains(&kex::CURVE25519));
        assert!(pref.kex.contains(&kex::DH_G1_SHA1));
        assert!(pref.kex.contains(&kex::DH_G14_SHA1));
        assert!(pref.kex.contains(&kex::DH_GEX_SHA1));

        assert!(pref.key.contains(&Algorithm::Ed25519));
        assert!(pref.key.contains(&Algorithm::Rsa { hash: None }));

        assert!(pref.cipher.contains(&cipher::CHACHA20_POLY1305));
        assert!(pref.cipher.contains(&cipher::AES_128_CBC));
        assert!(pref.cipher.contains(&cipher::AES_192_CBC));
        assert!(pref.cipher.contains(&cipher::AES_256_CBC));

        assert!(pref.mac.contains(&mac::HMAC_SHA512_ETM));
        assert!(pref.mac.contains(&mac::HMAC_SHA1));
        assert!(pref.mac.contains(&mac::HMAC_SHA1_ETM));

        let pubkeys = resolve_pubkey_accepted_algorithms(&profile);
        assert!(pubkeys.contains(&Algorithm::Rsa { hash: None }));
        assert_eq!(
            resolve_allowed_rsa_hashes(&pubkeys),
            vec![Some(HashAlg::Sha512), Some(HashAlg::Sha256), None]
        );
    }

    #[test]
    fn algorithm_modifiers_plus_minus_caret_and_explicit_work_across_all_five_lists() {
        // 1. `+` appends legacy algorithms to modern defaults without duplicates
        let mut p_plus = SshProfile::new("plus", "h", "u");
        p_plus.ciphers = Some("+aes128-cbc,aes256-ctr".into());
        p_plus.kex_algorithms = Some("+diffie-hellman-group1-sha1".into());
        p_plus.host_key_algorithms = Some("+ssh-rsa".into());
        p_plus.macs = Some("+hmac-sha1".into());
        p_plus.pubkey_accepted_algorithms = Some("+ssh-rsa".into());

        let pref = build_preferred_algorithms(&p_plus, false);
        assert_eq!(pref.cipher.last(), Some(&cipher::AES_128_CBC));
        assert_eq!(
            pref.cipher
                .iter()
                .filter(|&&c| c == cipher::AES_256_CTR)
                .count(),
            1
        );
        assert!(pref.kex.contains(&kex::DH_G1_SHA1));
        assert_eq!(pref.key.last(), Some(&Algorithm::Rsa { hash: None }));
        assert_eq!(pref.mac.last(), Some(&mac::HMAC_SHA1));
        assert!(
            resolve_pubkey_accepted_algorithms(&p_plus).contains(&Algorithm::Rsa { hash: None })
        );

        // 2. `-` removes matching entries (including glob wildcards!)
        let mut p_minus = SshProfile::new("minus", "h", "u");
        p_minus.legacy_compatibility = true;
        p_minus.ciphers = Some("-*cbc".into());
        p_minus.kex_algorithms = Some("-*sha1*".into());
        p_minus.host_key_algorithms = Some("-ssh-rsa,ecdsa-*".into());
        p_minus.macs = Some("-hmac-sha1*".into());
        p_minus.pubkey_accepted_algorithms = Some("-ssh-rsa".into());

        let pref_m = build_preferred_algorithms(&p_minus, false);
        assert!(!pref_m.cipher.contains(&cipher::AES_128_CBC));
        assert!(!pref_m.cipher.contains(&cipher::AES_256_CBC));
        assert!(!pref_m.kex.contains(&kex::DH_G1_SHA1));
        assert!(!pref_m.kex.contains(&kex::DH_G14_SHA1));
        assert!(!pref_m.key.contains(&Algorithm::Rsa { hash: None }));
        assert!(!pref_m.key.contains(&Algorithm::Ecdsa {
            curve: EcdsaCurve::NistP256,
        }));
        assert!(!pref_m.mac.contains(&mac::HMAC_SHA1));
        assert!(!pref_m.mac.contains(&mac::HMAC_SHA1_ETM));
        assert!(
            !resolve_pubkey_accepted_algorithms(&p_minus).contains(&Algorithm::Rsa { hash: None })
        );

        // 3. `^` prepends chosen algorithms to the front
        let mut p_caret = SshProfile::new("caret", "h", "u");
        p_caret.ciphers = Some("^aes128-ctr,aes256-cbc".into());
        p_caret.kex_algorithms = Some("^diffie-hellman-group14-sha256".into());
        p_caret.host_key_algorithms = Some("^rsa-sha2-256".into());
        p_caret.macs = Some("^hmac-sha2-256".into());
        p_caret.pubkey_accepted_algorithms = Some("^ssh-rsa".into());

        let pref_c = build_preferred_algorithms(&p_caret, false);
        assert_eq!(pref_c.cipher[0], cipher::AES_128_CTR);
        assert_eq!(pref_c.cipher[1], cipher::AES_256_CBC);
        assert_eq!(pref_c.kex[0], kex::DH_G14_SHA256);
        assert_eq!(
            pref_c.key[0],
            Algorithm::Rsa {
                hash: Some(HashAlg::Sha256)
            }
        );
        assert_eq!(pref_c.mac[0], mac::HMAC_SHA256);
        assert_eq!(
            resolve_pubkey_accepted_algorithms(&p_caret)[0],
            Algorithm::Rsa { hash: None }
        );

        // 4. Explicit comma list replaces defaults cleanly and blocks plaintext none/clear
        let mut p_exp = SshProfile::new("explicit", "h", "u");
        p_exp.ciphers = Some("aes256-ctr,none,clear".into());
        p_exp.kex_algorithms = Some("curve25519-sha256".into());
        p_exp.host_key_algorithms = Some("ssh-ed25519,ssh-ed25519-cert-v01@openssh.com".into());
        p_exp.macs = Some("hmac-sha2-256,none".into());
        p_exp.pubkey_accepted_algorithms = Some("ssh-ed25519".into());

        let pref_e = build_preferred_algorithms(&p_exp, false);
        assert_eq!(pref_e.cipher.as_ref(), &[cipher::AES_256_CTR]);
        assert_eq!(pref_e.kex[0], kex::CURVE25519);
        assert_eq!(pref_e.key.as_ref(), &[Algorithm::Ed25519]);
        assert_eq!(pref_e.host_key_certificates.as_ref(), &[Algorithm::Ed25519]);
        assert_eq!(pref_e.mac.as_ref(), &[mac::HMAC_SHA256]);
        assert_eq!(
            resolve_pubkey_accepted_algorithms(&p_exp),
            vec![Algorithm::Ed25519]
        );
    }
}
