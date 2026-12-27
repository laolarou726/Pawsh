#![no_main]

use std::path::PathBuf;
use std::str::FromStr as _;

use libfuzzer_sys::fuzz_target;
use pawsh_ssh::{
    ImportSourceFormat, MatchExecPolicy, SshConfigContext, SshConfigLoader, detect_import_format,
    import_from_str, parse_jump_chain, parse_telemetry_line, parse_totp_input, parse_x11_display,
    parse_xauthority_bytes,
};

const MAX_FUZZ_INPUT: usize = 64 * 1024;

const TEXT_FORMATS: [ImportSourceFormat; 7] = [
    ImportSourceFormat::TermiusJson,
    ImportSourceFormat::TermiusCsv,
    ImportSourceFormat::TabbyYaml,
    ImportSourceFormat::MobaXterm,
    ImportSourceFormat::Xshell,
    ImportSourceFormat::PuttyReg,
    ImportSourceFormat::FinalShell,
];

fuzz_target!(|data: &[u8]| {
    if data.len() > MAX_FUZZ_INPUT {
        return;
    }

    // Binary Xauthority parser.
    let _ = parse_xauthority_bytes(data);

    let text = String::from_utf8_lossy(data);

    // 1. OpenSSH config parser & single-alias resolver (Match exec strictly disabled!).
    let ctx =
        SshConfigContext::with_home_and_local_user(Some(PathBuf::from("/home/fuzz")), "fuzzuser")
            .with_match_exec(MatchExecPolicy::Disabled);
    let _ = SshConfigLoader::parse_str_with_context(&text, &ctx);
    let _ = SshConfigLoader::resolve_host_config(&text, "fuzz-target", &ctx);

    // 2. known_hosts line parser.
    for line in text.lines().take(64) {
        let _ = ssh_key::known_hosts::Entry::from_str(line);
    }

    // 3. Competitor SSH importers (auto-detect + explicit format parsers).
    if let Some(detected) = detect_import_format(None, &text) {
        let _ = import_from_str(Some(detected), &text, None);
    }
    for fmt in TEXT_FORMATS {
        let _ = import_from_str(Some(fmt), &text, None);
    }

    // 4. Auxiliary SSH parsers (jump chain, TOTP, X11 display, telemetry wire line).
    let _ = parse_jump_chain(&text);
    let _ = parse_totp_input(&text);
    let _ = parse_x11_display(&text);
    for line in text.lines().take(16) {
        let _ = parse_telemetry_line(line);
    }
});
