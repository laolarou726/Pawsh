use super::*;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

const KEY_A_OPENSSH: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ";
const KEY_B_OPENSSH: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF";

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "pawsh-known-hosts-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn unknown_trust_trusted_and_mismatch_flow() {
    let dir = unique_temp_dir("flow");
    let ssh_dir = dir.join(".ssh");
    let kh_path = ssh_dir.join("known_hosts");
    let store = KnownHostsStore::at_path(&kh_path);

    let key_a = PublicKey::from_openssh(KEY_A_OPENSSH).unwrap();
    let key_b = PublicKey::from_openssh(KEY_B_OPENSSH).unwrap();
    let fp_a = KnownHostsStore::fingerprint_sha256(&key_a);
    let fp_b = KnownHostsStore::fingerprint_sha256(&key_b);
    assert_ne!(fp_a, fp_b);
    assert!(fp_a.starts_with("SHA256:"));

    assert_eq!(
        store
            .verify_public_key("server.example.com", 22, &key_a)
            .unwrap(),
        HostKeyVerification::Unknown {
            fingerprint: fp_a.clone(),
            key_type: "ssh-ed25519".to_string(),
        }
    );

    store
        .trust_and_append("server.example.com", 22, &key_a)
        .unwrap();
    assert!(kh_path.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&ssh_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }

    assert_eq!(
        store
            .verify_public_key("server.example.com", 22, &key_a)
            .unwrap(),
        HostKeyVerification::Trusted
    );

    assert_eq!(
        store
            .verify_public_key("server.example.com", 22, &key_b)
            .unwrap(),
        HostKeyVerification::Mismatch {
            expected_fingerprint: fp_a,
            actual_fingerprint: fp_b,
            key_type: "ssh-ed25519".to_string(),
        }
    );

    store
        .replace_host_key("server.example.com", 22, &key_b)
        .unwrap();
    assert_eq!(
        store
            .verify_public_key("server.example.com", 22, &key_b)
            .unwrap(),
        HostKeyVerification::Trusted
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn non_standard_port_bracket_format_and_isolation() {
    let dir = unique_temp_dir("port");
    let kh_path = dir.join("known_hosts");
    let store = KnownHostsStore::at_path(&kh_path);

    let key_a = PublicKey::from_openssh(KEY_A_OPENSSH).unwrap();
    store
        .trust_and_append("bastion.local", 2222, &key_a)
        .unwrap();

    let contents = fs::read_to_string(&kh_path).unwrap();
    assert!(contents.starts_with("[bastion.local]:2222 ssh-ed25519 "));

    assert_eq!(
        store
            .verify_public_key("bastion.local", 2222, &key_a)
            .unwrap(),
        HostKeyVerification::Trusted
    );
    assert!(matches!(
        store
            .verify_public_key("bastion.local", 22, &key_a)
            .unwrap(),
        HostKeyVerification::Unknown { .. }
    ));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn supports_comma_lists_markers_skip_and_hashed_hostnames() {
    let dir = unique_temp_dir("hashed");
    let kh_path = dir.join("known_hosts");
    let key_a = PublicKey::from_openssh(KEY_A_OPENSSH).unwrap();
    let key_b = PublicKey::from_openssh(KEY_B_OPENSSH).unwrap();

    let file_content = format!(
        "# comment line\n\
         @cert-authority *.ca.example {KEY_A_OPENSSH}\n\
         @revoked revoked.example {KEY_A_OPENSSH}\n\
         web.example.org,10.0.0.5 {KEY_A_OPENSSH}\n\
         |1|O33ESRMWPVkMYIwJ1Uw+n877jTo=|nuuC5vEqXlEZ/8BXQR7m619W6Ak= {KEY_B_OPENSSH}\n"
    );
    fs::write(&kh_path, file_content).unwrap();

    let store = KnownHostsStore::at_path(&kh_path);

    assert_eq!(
        store
            .verify_public_key("web.example.org", 22, &key_a)
            .unwrap(),
        HostKeyVerification::Trusted
    );
    assert_eq!(
        store.verify_public_key("10.0.0.5", 22, &key_a).unwrap(),
        HostKeyVerification::Trusted
    );

    assert_eq!(
        store.verify_public_key("example.com", 22, &key_b).unwrap(),
        HostKeyVerification::Trusted
    );
    assert!(matches!(
        store.verify_public_key("example.com", 22, &key_a).unwrap(),
        HostKeyVerification::Mismatch { .. }
    ));

    assert!(matches!(
        store
            .verify_public_key("app.ca.example", 22, &key_a)
            .unwrap(),
        HostKeyVerification::Unknown { .. }
    ));
    assert!(matches!(
        store
            .verify_public_key("revoked.example", 22, &key_a)
            .unwrap(),
        HostKeyVerification::Revoked { .. }
    ));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn verifies_cert_authority_host_certificates_and_revoked_markers() {
    use ssh_key::{Algorithm, PrivateKey, certificate};

    let dir = unique_temp_dir("cert-auth");
    let kh_path = dir.join("known_hosts");
    let mut rng = russh::keys::key::safe_rng();

    let ca_priv = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
    let other_ca_priv = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
    let host_priv = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();

    let now = 1_700_000_500u64;
    let mut builder = certificate::Builder::new_with_random_nonce(
        &mut rng,
        host_priv.public_key(),
        1_700_000_000,
        1_700_010_000,
    )
    .unwrap();
    builder.serial(1).unwrap();
    builder.key_id("app.ca.example-host").unwrap();
    builder.cert_type(CertType::Host).unwrap();
    builder.valid_principal("app.ca.example").unwrap();
    let host_cert = builder.sign(&ca_priv).unwrap();

    let ca_pub_str = ca_priv.public_key().to_openssh().unwrap();
    let content = format!("@cert-authority *.ca.example {ca_pub_str}\n");
    fs::write(&kh_path, &content).unwrap();

    let store = KnownHostsStore::at_path(&kh_path);

    assert_eq!(
        store
            .verify_certificate("app.ca.example", 22, &host_cert, Some(now))
            .unwrap(),
        HostKeyVerification::Trusted
    );
    assert!(matches!(
        store
            .verify_certificate("app.ca.example", 22, &host_cert, Some(1_800_000_000))
            .unwrap(),
        HostKeyVerification::CertificateInvalid { .. }
    ));
    assert!(matches!(
        store
            .verify_certificate("other.ca.example", 22, &host_cert, Some(now))
            .unwrap(),
        HostKeyVerification::CertificateInvalid { .. }
    ));

    let mut bad_builder = certificate::Builder::new_with_random_nonce(
        &mut rng,
        host_priv.public_key(),
        1_700_000_000,
        1_700_010_000,
    )
    .unwrap();
    bad_builder.cert_type(CertType::Host).unwrap();
    bad_builder.valid_principal("app.ca.example").unwrap();
    let untrusted_cert = bad_builder.sign(&other_ca_priv).unwrap();
    assert!(matches!(
        store
            .verify_certificate("app.ca.example", 22, &untrusted_cert, Some(now))
            .unwrap(),
        HostKeyVerification::Unknown { .. }
    ));

    let host_pub_str = host_priv.public_key().to_openssh().unwrap();
    fs::write(
        &kh_path,
        format!("{content}@revoked *.ca.example {host_pub_str}\n"),
    )
    .unwrap();
    assert!(matches!(
        store
            .verify_certificate("app.ca.example", 22, &host_cert, Some(now))
            .unwrap(),
        HostKeyVerification::Revoked { .. }
    ));

    fs::write(&kh_path, format!("{content}@revoked * {ca_pub_str}\n")).unwrap();
    assert!(matches!(
        store
            .verify_certificate("app.ca.example", 22, &host_cert, Some(now))
            .unwrap(),
        HostKeyVerification::Revoked { .. }
    ));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_record_and_verify_string_api_works() {
    let dir = unique_temp_dir("legacy");
    let kh_path = dir.join("known_hosts");
    let store = KnownHostsStore::at_path(&kh_path);

    let key_a = PublicKey::from_openssh(KEY_A_OPENSSH).unwrap();
    let fp_a = KnownHostsStore::fingerprint_sha256(&key_a);
    let b64_a = KEY_A_OPENSSH.split_whitespace().nth(1).unwrap();

    assert_eq!(
        store
            .verify("legacy.local", 22, "ssh-ed25519", &fp_a)
            .unwrap(),
        KnownHostMatch::Unknown
    );
    store
        .record("legacy.local", 22, "ssh-ed25519", b64_a)
        .unwrap();
    assert_eq!(
        store
            .verify("legacy.local", 22, "ssh-ed25519", &fp_a)
            .unwrap(),
        KnownHostMatch::Matched
    );
    assert_eq!(
        store
            .verify("legacy.local", 22, "ssh-ed25519", "SHA256:wrong")
            .unwrap(),
        KnownHostMatch::Mismatch {
            expected_fingerprint: fp_a,
        }
    );

    assert!(matches!(
        store.record("legacy.local", 22, "ssh-ed25519", "not-valid-base64!!!"),
        Err(KnownHostsError::InvalidKey(_))
    ));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rfc2202_hmac_sha1_vector() {
    let digest = hmac_sha1(b"Jefe", b"what do ya want for nothing?");
    let hex: String = digest.iter().fold(String::new(), |mut acc, b| {
        let _ = std::fmt::Write::write_fmt(&mut acc, format_args!("{b:02x}"));
        acc
    });
    assert_eq!(hex, "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79");
}

#[test]
fn cache_reuses_parsed_entries_and_prefilters_before_key_decoding() {
    use std::fmt::Write as _;

    let dir = unique_temp_dir("cache-prefilter");
    let kh_path = dir.join("known_hosts");

    let mut content = String::new();
    for i in 0..200 {
        let _ = writeln!(content, "other-{i}.example.net {KEY_A_OPENSSH}");
    }
    for i in 0..48 {
        let _ = writeln!(
            content,
            "corrupt-{i}.example.net ssh-ed25519 NOT_VALID_BASE64!!!"
        );
    }
    let _ = writeln!(content, "@cert-authority *.ca.corp {KEY_B_OPENSSH}");
    let _ = writeln!(content, "target.prod.internal\t{KEY_A_OPENSSH} comment");
    fs::write(&kh_path, &content).unwrap();

    let store = KnownHostsStore::at_path(&kh_path);
    let key_a = PublicKey::from_openssh(KEY_A_OPENSSH).unwrap();
    let key_b = PublicKey::from_openssh(KEY_B_OPENSSH).unwrap();

    TEST_CACHE_MISSES.with(|c| c.set(0));
    TEST_KEY_DECODES.with(|c| c.set(0));

    assert!(!store.has_cert_authority_for("target.prod.internal", 22));
    assert_eq!(TEST_CACHE_MISSES.with(std::cell::Cell::get), 1);
    assert_eq!(TEST_KEY_DECODES.with(std::cell::Cell::get), 0);

    assert_eq!(
        store
            .verify_public_key("target.prod.internal", 22, &key_a)
            .unwrap(),
        HostKeyVerification::Trusted
    );
    assert_eq!(TEST_CACHE_MISSES.with(std::cell::Cell::get), 1);
    assert_eq!(TEST_KEY_DECODES.with(std::cell::Cell::get), 1);

    assert_eq!(
        store
            .verify_public_key("target.prod.internal", 22, &key_a)
            .unwrap(),
        HostKeyVerification::Trusted
    );
    assert_eq!(TEST_CACHE_MISSES.with(std::cell::Cell::get), 1);
    assert_eq!(TEST_KEY_DECODES.with(std::cell::Cell::get), 1);

    assert!(matches!(
        store
            .verify_public_key("unknown.prod.internal", 22, &key_a)
            .unwrap(),
        HostKeyVerification::Unknown { .. }
    ));
    assert_eq!(TEST_CACHE_MISSES.with(std::cell::Cell::get), 1);
    assert_eq!(TEST_KEY_DECODES.with(std::cell::Cell::get), 1);

    assert!(store.has_cert_authority_for("app.ca.corp", 22));
    assert_eq!(TEST_CACHE_MISSES.with(std::cell::Cell::get), 1);
    assert_eq!(TEST_KEY_DECODES.with(std::cell::Cell::get), 2);

    store
        .trust_and_append("fresh.prod.internal", 2222, &key_b)
        .unwrap();
    assert_eq!(
        store
            .verify_public_key("fresh.prod.internal", 2222, &key_b)
            .unwrap(),
        HostKeyVerification::Trusted
    );
    assert_eq!(TEST_CACHE_MISSES.with(std::cell::Cell::get), 2);
    assert_eq!(TEST_KEY_DECODES.with(std::cell::Cell::get), 3);

    fs::write(&kh_path, format!("only.host {KEY_B_OPENSSH}\n")).unwrap();
    assert_eq!(
        store.verify_public_key("only.host", 22, &key_b).unwrap(),
        HostKeyVerification::Trusted
    );
    assert!(matches!(
        store
            .verify_public_key("target.prod.internal", 22, &key_a)
            .unwrap(),
        HostKeyVerification::Unknown { .. }
    ));
    assert_eq!(TEST_CACHE_MISSES.with(std::cell::Cell::get), 3);

    fs::remove_file(&kh_path).unwrap();
    assert!(matches!(
        store.verify_public_key("only.host", 22, &key_b).unwrap(),
        HostKeyVerification::Unknown { .. }
    ));

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn async_known_hosts_wrappers_offload_verify_ca_append_and_replace() {
    let dir = unique_temp_dir("async-wrappers");
    let kh_path = dir.join("known_hosts");
    let store = KnownHostsStore::at_path(&kh_path);

    let key_a = PublicKey::from_openssh(KEY_A_OPENSSH).unwrap();
    let key_b = PublicKey::from_openssh(KEY_B_OPENSSH).unwrap();
    let server_a = PublicKeyOrCertificate::PublicKey {
        key: key_a.clone(),
        hash_alg: None,
    };
    let server_b = PublicKeyOrCertificate::PublicKey {
        key: key_b.clone(),
        hash_alg: None,
    };

    assert!(
        !store
            .has_cert_authority_for_async("srv.async.local", 22)
            .await
    );
    assert!(matches!(
        store
            .verify_server_key_async("srv.async.local", 22, &server_a)
            .await
            .unwrap(),
        HostKeyVerification::Unknown { .. }
    ));

    store
        .trust_and_append_async("srv.async.local", 22, &key_a)
        .await
        .unwrap();
    assert_eq!(
        store
            .verify_server_key_async("srv.async.local", 22, &server_a)
            .await
            .unwrap(),
        HostKeyVerification::Trusted
    );

    store
        .replace_host_key_async("srv.async.local", 22, &key_b)
        .await
        .unwrap();
    assert_eq!(
        store
            .verify_server_key_async("srv.async.local", 22, &server_b)
            .await
            .unwrap(),
        HostKeyVerification::Trusted
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn strict_host_key_checking_all_four_modes_behave_per_openssh_spec() {
    let dir = unique_temp_dir("strict-modes");
    let kh_path = dir.join("known_hosts");
    let key_a = PublicKey::from_openssh(KEY_A_OPENSSH).unwrap();
    let key_b = PublicKey::from_openssh(KEY_B_OPENSSH).unwrap();
    let srv_a = PublicKeyOrCertificate::PublicKey {
        key: key_a.clone(),
        hash_alg: None,
    };
    let srv_b = PublicKeyOrCertificate::PublicKey {
        key: key_b,
        hash_alg: None,
    };

    // 1. Unknown key across all 4 modes
    let ask = KnownHostsStore::at_path(&kh_path).with_strict_checking(StrictHostKeyChecking::Ask);
    assert!(matches!(
        ask.evaluate_server_key_policy("box.internal", 22, &srv_a)
            .unwrap(),
        HostKeyPolicyOutcome::Prompt {
            status: HostKeyStatus::Unknown,
            ..
        }
    ));

    let yes = KnownHostsStore::at_path(&kh_path).with_strict_checking(StrictHostKeyChecking::Yes);
    assert!(matches!(
        yes.evaluate_server_key_policy("box.internal", 22, &srv_a)
            .unwrap(),
        HostKeyPolicyOutcome::Reject { .. }
    ));

    let accept_new =
        KnownHostsStore::at_path(&kh_path).with_strict_checking(StrictHostKeyChecking::AcceptNew);
    assert_eq!(
        accept_new
            .evaluate_server_key_policy("box.internal", 22, &srv_a)
            .unwrap(),
        HostKeyPolicyOutcome::AcceptAndSaveNew
    );

    let no = KnownHostsStore::at_path(&kh_path).with_strict_checking(StrictHostKeyChecking::No);
    assert!(matches!(
        no.evaluate_server_key_policy("box.internal", 22, &srv_a)
            .unwrap(),
        HostKeyPolicyOutcome::BypassWithWarning { .. }
    ));

    // Record key_a, then check trusted + mismatch across all 4 modes
    accept_new
        .trust_and_append("box.internal", 22, &key_a)
        .unwrap();
    assert_eq!(
        yes.evaluate_server_key_policy("box.internal", 22, &srv_a)
            .unwrap(),
        HostKeyPolicyOutcome::Accept
    );
    assert_eq!(
        accept_new
            .evaluate_server_key_policy("box.internal", 22, &srv_a)
            .unwrap(),
        HostKeyPolicyOutcome::Accept
    );

    // Changed key (key_b): Yes and AcceptNew refuse, Ask prompts MITM, No bypasses with warning
    assert!(matches!(
        yes.evaluate_server_key_policy("box.internal", 22, &srv_b)
            .unwrap(),
        HostKeyPolicyOutcome::Reject { .. }
    ));
    assert!(matches!(
        accept_new
            .evaluate_server_key_policy("box.internal", 22, &srv_b)
            .unwrap(),
        HostKeyPolicyOutcome::Reject { .. }
    ));
    assert!(matches!(
        ask.evaluate_server_key_policy("box.internal", 22, &srv_b)
            .unwrap(),
        HostKeyPolicyOutcome::Prompt {
            status: HostKeyStatus::Mismatch { .. },
            ..
        }
    ));
    assert!(matches!(
        no.evaluate_server_key_policy("box.internal", 22, &srv_b)
            .unwrap(),
        HostKeyPolicyOutcome::BypassWithWarning { .. }
    ));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn multi_file_user_global_known_hosts_none_and_host_key_alias() {
    let dir = unique_temp_dir("multi-files-alias");
    let user1 = dir.join("user_kh_1");
    let user2 = dir.join("user_kh_2");
    let global1 = dir.join("global_kh");

    let key_a = PublicKey::from_openssh(KEY_A_OPENSSH).unwrap();
    let key_b = PublicKey::from_openssh(KEY_B_OPENSSH).unwrap();

    fs::write(&user2, format!("from-user2.local {KEY_A_OPENSSH}\n")).unwrap();
    fs::write(&global1, format!("from-global.local {KEY_B_OPENSSH}\n")).unwrap();

    let store = KnownHostsStore::with_files(vec![user1.clone(), user2], vec![global1.clone()]);

    // Reads from secondary user file and read-only global file
    assert_eq!(
        store
            .verify_public_key("from-user2.local", 22, &key_a)
            .unwrap(),
        HostKeyVerification::Trusted
    );
    assert_eq!(
        store
            .verify_public_key("from-global.local", 22, &key_b)
            .unwrap(),
        HostKeyVerification::Trusted
    );

    // Revocation in global file overrides trust in user file
    fs::write(
        &global1,
        format!("from-global.local {KEY_B_OPENSSH}\n@revoked from-user2.local {KEY_A_OPENSSH}\n"),
    )
    .unwrap();
    assert!(matches!(
        store
            .verify_public_key("from-user2.local", 22, &key_a)
            .unwrap(),
        HostKeyVerification::Revoked { .. }
    ));

    // HostKeyAlias stores and verifies under the bare alias regardless of TCP port
    let aliased = KnownHostsStore::with_files(vec![user1.clone()], vec![global1.clone()])
        .with_host_key_alias(Some("corp-bastion-alias"));
    aliased
        .trust_and_append("127.0.0.1", 22222, &key_a)
        .unwrap();
    let written = fs::read_to_string(&user1).unwrap();
    assert!(
        written.starts_with("corp-bastion-alias ssh-ed25519 "),
        "HostKeyAlias must write bare alias token, got: {written}"
    );
    assert_eq!(
        aliased
            .verify_public_key("10.99.0.1", 9999, &key_a)
            .unwrap(),
        HostKeyVerification::Trusted
    );

    // UserKnownHostsFile=none skips writes and never mutates GlobalKnownHostsFile
    let global_before = fs::read_to_string(&global1).unwrap();
    let none_store = KnownHostsStore::with_files(Vec::new(), vec![global1.clone()]);
    none_store
        .trust_and_append("ephemeral.local", 22, &key_a)
        .unwrap();
    assert_eq!(fs::read_to_string(&global1).unwrap(), global_before);
    assert_eq!(
        none_store
            .verify_public_key("from-global.local", 22, &key_b)
            .unwrap(),
        HostKeyVerification::Trusted
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn strict_host_key_checking_no_still_rejects_revoked_keys_while_bypassing_unknown_and_mismatch() {
    use ssh_key::{Algorithm, PrivateKey};

    let dir = unique_temp_dir("strict-no-revoked");
    let user_kh = dir.join("user_known_hosts");
    let global_kh = dir.join("global_known_hosts");

    let key_a = PublicKey::from_openssh(KEY_A_OPENSSH).unwrap();
    let key_b = PublicKey::from_openssh(KEY_B_OPENSSH).unwrap();
    let srv_a = PublicKeyOrCertificate::PublicKey {
        key: key_a,
        hash_alg: None,
    };
    let srv_b = PublicKeyOrCertificate::PublicKey {
        key: key_b,
        hash_alg: None,
    };

    // User known_hosts trusts key_a for known.local; global known_hosts revokes key_a for revoked.local.
    fs::write(&user_kh, format!("known.local {KEY_A_OPENSSH}\n")).unwrap();
    fs::write(
        &global_kh,
        format!("@revoked revoked.local {KEY_A_OPENSSH}\n"),
    )
    .unwrap();

    let store_no = KnownHostsStore::with_files(vec![user_kh], vec![global_kh.clone()])
        .with_strict_checking(StrictHostKeyChecking::No);

    // @revoked MUST be rejected unconditionally even under StrictHostKeyChecking=no!
    assert!(matches!(
        store_no
            .evaluate_server_key_policy("revoked.local", 22, &srv_a)
            .unwrap(),
        HostKeyPolicyOutcome::Reject { reason } if reason.contains("@revoked")
    ));

    // Unknown host & mismatched host key still bypass with warning under StrictHostKeyChecking=no.
    assert!(matches!(
        store_no
            .evaluate_server_key_policy("unknown.local", 22, &srv_b)
            .unwrap(),
        HostKeyPolicyOutcome::BypassWithWarning { .. }
    ));
    assert!(matches!(
        store_no
            .evaluate_server_key_policy("known.local", 22, &srv_b)
            .unwrap(),
        HostKeyPolicyOutcome::BypassWithWarning { .. }
    ));

    // Trusted host key returns Accept cleanly.
    assert!(matches!(
        store_no
            .evaluate_server_key_policy("known.local", 22, &srv_a)
            .unwrap(),
        HostKeyPolicyOutcome::Accept
    ));

    // Invalid host certificate under StrictHostKeyChecking=no bypasses with warning, while
    // StrictHostKeyChecking=ask rejects it.
    let ca_priv =
        PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
    let host_priv =
        PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap();
    let mut builder = ssh_key::certificate::Builder::new_with_random_nonce(
        &mut russh::keys::key::safe_rng(),
        host_priv.public_key(),
        0,
        u64::MAX,
    )
    .unwrap();
    builder.cert_type(CertType::Host).unwrap();
    builder.valid_principal("other-host.local").unwrap();
    let cert = builder.sign(&ca_priv).unwrap();
    let ca_pub = ca_priv.public_key().to_openssh().unwrap();
    fs::write(
        &global_kh,
        format!("@cert-authority *.local {ca_pub}\n@revoked revoked.local {KEY_A_OPENSSH}\n"),
    )
    .unwrap();
    let srv_cert = PublicKeyOrCertificate::Certificate(cert);
    assert!(matches!(
        store_no
            .evaluate_server_key_policy("wrong-principal.local", 22, &srv_cert)
            .unwrap(),
        HostKeyPolicyOutcome::BypassWithWarning { .. }
    ));
    let store_ask = store_no.with_strict_checking(StrictHostKeyChecking::Ask);
    assert!(matches!(
        store_ask
            .evaluate_server_key_policy("wrong-principal.local", 22, &srv_cert)
            .unwrap(),
        HostKeyPolicyOutcome::Reject { .. }
    ));

    let _ = fs::remove_dir_all(&dir);
}
