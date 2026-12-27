//! Property-based parser tests (`proptest`) and stable-Rust replay smoke tests for
//! `fuzz/corpus/ssh_config_known_hosts_importers`.

use std::path::{Path, PathBuf};
use std::str::FromStr as _;

use pawsh_ssh::{
    ImportSourceFormat, MatchExecPolicy, SshConfigContext, SshConfigLoader, detect_import_format,
    import_from_str, parse_jump_chain, parse_telemetry_line, parse_totp_input, parse_x11_display,
    parse_xauthority_bytes,
};
use proptest::prelude::*;

const TEXT_FORMATS: [ImportSourceFormat; 7] = [
    ImportSourceFormat::TermiusJson,
    ImportSourceFormat::TermiusCsv,
    ImportSourceFormat::TabbyYaml,
    ImportSourceFormat::MobaXterm,
    ImportSourceFormat::Xshell,
    ImportSourceFormat::PuttyReg,
    ImportSourceFormat::FinalShell,
];

fn corpus_files(target: &str) -> Vec<(PathBuf, Vec<u8>)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fuzz/corpus")
        .join(target);
    let entries = std::fs::read_dir(&dir).expect("fuzz corpus dir must exist");
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_file() {
            let bytes = std::fs::read(&path).expect("fuzz corpus seed must be readable");
            files.push((path, bytes));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    assert_ne!(
        files.len(),
        0,
        "fuzz corpus for '{target}' must contain deterministic seed files"
    );
    files
}

fn replay_ssh_seed(data: &[u8]) {
    let _ = parse_xauthority_bytes(data);
    let text = String::from_utf8_lossy(data);
    let ctx =
        SshConfigContext::with_home_and_local_user(Some(PathBuf::from("/home/fuzz")), "fuzzuser")
            .with_match_exec(MatchExecPolicy::Disabled);
    let _ = SshConfigLoader::parse_str_with_context(&text, &ctx);
    let _ = SshConfigLoader::resolve_host_config(&text, "fuzz-target", &ctx);

    for line in text.lines().take(64) {
        let _ = ssh_key::known_hosts::Entry::from_str(line);
    }

    if let Some(detected) = detect_import_format(None, &text) {
        let _ = import_from_str(Some(detected), &text, None);
    }
    for fmt in TEXT_FORMATS {
        let _ = import_from_str(Some(fmt), &text, None);
    }

    let _ = parse_jump_chain(&text);
    let _ = parse_totp_input(&text);
    let _ = parse_x11_display(&text);
    for line in text.lines().take(16) {
        let _ = parse_telemetry_line(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzz_corpus_smoke_ssh_config_known_hosts_importers() {
        for (_path, bytes) in corpus_files("ssh_config_known_hosts_importers") {
            replay_ssh_seed(&bytes);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 64,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn prop_ssh_config_arbitrary_text_never_panics(
            input in "\\PC{0,1024}",
            alias in "[a-zA-Z0-9._-]{0,32}",
        ) {
            let ctx = SshConfigContext::with_home_and_local_user(
                Some(PathBuf::from("/home/prop")),
                "propuser",
            )
            .with_match_exec(MatchExecPolicy::Disabled);

            let profiles = SshConfigLoader::parse_str_with_context(&input, &ctx);
            for profile in &profiles {
                prop_assert!(!profile.host.is_empty());
            }
            let _ = SshConfigLoader::resolve_host_config(&input, &alias, &ctx);
        }

        #[test]
        fn prop_ssh_config_structured_host_roundtrip(
            alias in "[a-z][a-z0-9-]{1,18}",
            hostname in "[a-z0-9]{1,10}\\.[a-z]{2,5}",
            user in "[a-z][a-z0-9_]{1,12}",
            port in 1u16..=65535u16,
        ) {
            let cfg = format!(
                "Host {alias}\n  HostName {hostname}\n  User {user}\n  Port {port}\n"
            );
            let ctx = SshConfigContext::with_home_and_local_user(
                Some(PathBuf::from("/home/prop")),
                "defaultuser",
            )
            .with_match_exec(MatchExecPolicy::Disabled);

            let profiles = SshConfigLoader::parse_str_with_context(&cfg, &ctx);
            prop_assert_eq!(profiles.len(), 1);
            let p = &profiles[0];
            prop_assert_eq!(&p.name, &alias);
            prop_assert_eq!(&p.host, &hostname);
            prop_assert_eq!(&p.username, &user);
            prop_assert_eq!(p.port, port);
        }

        #[test]
        fn prop_importers_and_known_hosts_never_panic(
            data in proptest::collection::vec(any::<u8>(), 0..1024),
        ) {
            replay_ssh_seed(&data);
        }

        #[test]
        fn prop_termius_json_importer_preserves_valid_host_fields(
            label in "[a-zA-Z0-9_-]{1,20}",
            address in "[a-z0-9]{1,10}\\.example\\.com",
            user in "[a-z][a-z0-9_]{1,12}",
            port in 1u16..=65535u16,
        ) {
            let json = format!(
                r#"{{"hosts":[{{"label":"{label}","address":"{address}","port":{port},"username":"{user}"}}]}}"#
            );
            let report = import_from_str(Some(ImportSourceFormat::TermiusJson), &json, None)
                .expect("valid Termius JSON must import");
            prop_assert_eq!(report.hosts.len(), 1);
            let host = &report.hosts[0];
            prop_assert_eq!(&host.name, &label);
            prop_assert_eq!(&host.host, &address);
            prop_assert_eq!(host.port, port);
            prop_assert_eq!(host.username.as_deref(), Some(user.as_str()));
        }
    }
}
