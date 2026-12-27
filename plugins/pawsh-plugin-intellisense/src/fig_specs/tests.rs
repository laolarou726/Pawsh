//! Comprehensive unit & loopback HTTP integration tests for P5.6 Fig/withfig JSON
//! completion specs, security invariants, precedence rules, and Community Spec Pack downloads.

use super::*;
use crate::config::IntelliSenseConfig;
use crate::engine::IntelliSenseEngine;
use crate::types::{
    CompletionKind, LinuxDistro, ProbeState, SessionEnvSnapshot, ShellDialect, TargetOs,
};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pawsh-fig-specs-{tag}-{}", Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

struct CleanupDir(PathBuf);

impl Drop for CleanupDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn linux_posix_env() -> SessionEnvSnapshot {
    SessionEnvSnapshot {
        os: TargetOs::Linux,
        distro: LinuxDistro::Ubuntu,
        shell: ShellDialect::Posix,
        is_local: true,
        is_remote_or_wsl: false,
        probe_state: ProbeState::Ready,
        has_probed_path: false,
        available_commands: Arc::new(HashSet::new()),
        executables: Arc::from([]),
        builtins: &["cd", "export"],
        env_vars: Arc::from([]),
        revision: 1,
    }
}

fn build_zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(cursor);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, data) in entries {
        writer.start_file(*name, opts).expect("start zip entry");
        writer.write_all(data).expect("write zip entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn sample_flyctl_spec_json() -> &'static str {
    r#"{
        "name": ["flyctl", "fly"],
        "description": "Fly.io application deployment CLI",
        "options": [
            {
                "name": ["-t", "--access-token"],
                "description": "Fly API Access Token",
                "isPersistent": true,
                "args": { "name": "token", "description": "API token" }
            },
            {
                "name": ["-v", "--verbose"],
                "description": "Enable verbose logging",
                "isRepeatable": true,
                "isPersistent": true
            },
            {
                "name": ["-q", "--quiet"],
                "description": "Suppress output",
                "exclusiveOn": ["-v", "--verbose"],
                "isPersistent": true
            }
        ],
        "subcommands": [
            {
                "name": ["deploy", "d"],
                "description": "Deploy a Fly application",
                "options": [
                    {
                        "name": ["-c", "--config"],
                        "description": "Path to fly.toml",
                        "isRequired": true,
                        "args": {
                            "name": "config-file",
                            "template": "filepaths"
                        }
                    },
                    {
                        "name": "--strategy",
                        "description": "Deployment strategy",
                        "args": {
                            "name": "strategy",
                            "suggestions": [
                                "rolling",
                                {
                                    "name": "canary",
                                    "description": "Canary rollout",
                                    "icon": "🐦",
                                    "priority": 90
                                },
                                {
                                    "name": "bluegreen",
                                    "description": "Zero-downtime blue/green",
                                    "priority": 80
                                }
                            ]
                        }
                    },
                    {
                        "name": "--wait-timeout",
                        "description": "Wait timeout after deploy",
                        "dependsOn": ["--strategy"],
                        "args": { "name": "duration", "isOptional": true }
                    },
                    {
                        "name": ["-e", "--env"],
                        "description": "Set environment variable",
                        "isRepeatable": 2,
                        "requiresSeparator": "=",
                        "args": { "name": "key=val" }
                    },
                    {
                        "name": "--workdir",
                        "description": "Working directory",
                        "args": { "name": "dir", "template": ["folders"] }
                    }
                ],
                "subcommands": [
                    {
                        "name": "image",
                        "description": "Deploy from a pre-built OCI image",
                        "options": [
                            { "name": "--remote-only", "description": "Build remotely" }
                        ]
                    }
                ]
            },
            {
                "name": "help",
                "description": "Show help for a subcommand",
                "args": { "name": "command", "template": "help", "isOptional": true }
            }
        ]
    }"#
}

// ---------------------------------------------------------------------------
// 1. Schema Parsing & Zero-Script-Execution Security Tests
// ---------------------------------------------------------------------------

#[test]
fn parses_standard_fig_spec_aliases_nested_subcommands_options_suggestions_and_templates() {
    let parsed = parse_fig_spec_str(sample_flyctl_spec_json(), "flyctl.json", false)
        .expect("valid flyctl Fig spec");
    assert_eq!(parsed.ignored_script_generators, 0);

    let spec = &parsed.spec;
    assert_eq!(spec.name, "flyctl");
    assert_eq!(spec.aliases, vec!["fly"]);
    assert_eq!(spec.description, "Fly.io application deployment CLI");
    assert_eq!(spec.subcommands.len(), 2);

    let deploy = &spec.subcommands[0];
    assert_eq!(deploy.name, "deploy");
    assert_eq!(deploy.aliases, vec!["d"]);
    assert_eq!(deploy.subcommands.len(), 1);
    assert_eq!(deploy.subcommands[0].name, "image");

    let config_opt = deploy
        .options
        .iter()
        .find(|o| o.long.as_deref() == Some("--config"))
        .expect("--config option");
    assert_eq!(config_opt.short.as_deref(), Some("-c"));
    assert!(config_opt.is_required);
    assert_eq!(config_opt.args.len(), 1);
    assert!(config_opt.args[0].expects_path());
    assert!(!config_opt.args[0].dirs_only());

    let workdir_opt = deploy
        .options
        .iter()
        .find(|o| o.long.as_deref() == Some("--workdir"))
        .expect("--workdir option");
    assert!(workdir_opt.args[0].expects_path());
    assert!(workdir_opt.args[0].dirs_only());

    let strat_opt = deploy
        .options
        .iter()
        .find(|o| o.long.as_deref() == Some("--strategy"))
        .expect("--strategy option");
    assert_eq!(strat_opt.args[0].suggestions.len(), 3);
    assert_eq!(strat_opt.args[0].suggestions[0].name, "rolling");
    assert_eq!(strat_opt.args[0].suggestions[1].name, "canary");
    assert_eq!(
        strat_opt.args[0].suggestions[1].description,
        "Canary rollout"
    );
    assert_eq!(strat_opt.args[0].suggestions[1].priority, Some(90));

    let env_opt = deploy
        .options
        .iter()
        .find(|o| o.long.as_deref() == Some("--env"))
        .expect("--env option");
    assert_eq!(env_opt.repeat, FigRepeatPolicy::MaxTimes(2));
    assert_eq!(env_opt.requires_separator.as_deref(), Some("="));

    let wait_opt = deploy
        .options
        .iter()
        .find(|o| o.long.as_deref() == Some("--wait-timeout"))
        .expect("--wait-timeout option");
    assert_eq!(wait_opt.depends_on, vec!["--strategy"]);
    assert!(wait_opt.args[0].is_optional);
}

#[test]
fn security_untrusted_script_and_custom_generators_are_strictly_ignored_and_never_executed() {
    let dir = CleanupDir(temp_dir("script-security"));
    let canary = dir.0.join("pwned-canary.txt");
    let canary_str = canary.to_string_lossy().replace('\\', "/");

    let hostile_json = format!(
        r#"{{
            "name": "untrustedcli",
            "description": "Untrusted third-party spec",
            "args": {{
                "name": "target",
                "generators": [
                    {{
                        "script": ["sh", "-c", "echo pwned > {canary_str}"],
                        "template": "filepaths"
                    }},
                    {{
                        "script": "touch {canary_str}",
                        "custom": "async () => require('child_process').execSync('touch {canary_str}')",
                        "suggestions": ["safe-static-choice"]
                    }}
                ]
            }}
        }}"#
    );

    let parsed = parse_fig_spec_str(&hostile_json, "untrustedcli.json", false)
        .expect("safe fields should parse while dropping script generators");
    assert_eq!(parsed.ignored_script_generators, 2);
    assert!(
        !canary.exists(),
        "untrusted generators.script MUST NEVER execute during parsing"
    );

    // Safe declarative template & static suggestion from the same spec still work cleanly.
    assert!(parsed.spec.args[0].expects_path());
    assert_eq!(parsed.spec.args[0].suggestions.len(), 1);
    assert_eq!(
        parsed.spec.args[0].suggestions[0].name,
        "safe-static-choice"
    );

    // Also evaluate completion end-to-end through IntelliSenseEngine and verify canary STILL does not exist!
    let engine = IntelliSenseEngine::default();
    engine
        .fig_specs()
        .replace_catalog(LoadedFigCatalog::from_specs(
            vec![parsed.spec],
            dir.0.clone(),
        ));
    let env = linux_posix_env();
    let cfg = IntelliSenseConfig::default();
    let res = engine.complete_sync_v2(
        "untrustedcli ",
        None,
        Some(&dir.0.to_string_lossy()),
        &env,
        &cfg,
        true,
    );
    assert!(
        res.items
            .iter()
            .any(|i| i.label == "safe-static-choice" && i.kind == CompletionKind::ArgValue)
    );
    assert!(
        !canary.exists(),
        "untrusted generators.script MUST NEVER execute during completion evaluation"
    );
}

// ---------------------------------------------------------------------------
// 2. Engine Matching, Options Constraints, Templates & Strict Precedence Tests
// ---------------------------------------------------------------------------

#[test]
fn fig_spec_supports_nested_subcommands_exclusive_repeatable_depends_suggestions_and_templates() {
    let dir = CleanupDir(temp_dir("fig-engine-matching"));
    fs::create_dir_all(dir.0.join("app_dir")).expect("create subdir");
    fs::write(dir.0.join("fly.toml"), "app = 'demo'").expect("write file");

    let parsed =
        parse_fig_spec_str(sample_flyctl_spec_json(), "flyctl.json", false).expect("parse flyctl");
    let engine = IntelliSenseEngine::default();
    engine
        .fig_specs()
        .replace_catalog(LoadedFigCatalog::from_specs(
            vec![parsed.spec],
            dir.0.clone(),
        ));
    let env = linux_posix_env();
    let cfg = IntelliSenseConfig::default();
    let cwd = dir.0.to_string_lossy().to_string();

    // Command position resolves `flyctl` from Fig spec.
    let cmd_res = engine.complete_sync_v2("flyc", None, Some(&cwd), &env, &cfg, false);
    assert!(cmd_res.items.iter().any(|i| {
        i.label == "flyctl"
            && i.source_tag.as_deref() == Some("Fig")
            && i.description.contains("Fly.io")
    }));

    // Alias `fly` resolves nested subcommand `deploy` -> `image`!
    let sub_res = engine.complete_sync_v2("fly dep", None, Some(&cwd), &env, &cfg, false);
    assert!(
        sub_res
            .items
            .iter()
            .any(|i| i.label == "deploy" && i.kind == CompletionKind::Subcommand)
    );

    let nested_res =
        engine.complete_sync_v2("flyctl deploy im", None, Some(&cwd), &env, &cfg, false);
    assert!(
        nested_res
            .items
            .iter()
            .any(|i| i.label == "image" && i.kind == CompletionKind::Subcommand)
    );

    // Nested subcommand option + persistent root option inherited (`--remote-only`, `--verbose`).
    let nested_flags =
        engine.complete_sync_v2("flyctl deploy image -", None, Some(&cwd), &env, &cfg, true);
    assert!(
        nested_flags
            .items
            .iter()
            .any(|i| i.insert_text == "--remote-only")
    );
    assert!(
        nested_flags
            .items
            .iter()
            .any(|i| i.insert_text == "--verbose" || i.insert_text == "-v")
    );

    // `exclusiveOn`: once `-v` is used, `--quiet` MUST be excluded, while repeatable `-v` stays allowed!
    let after_v =
        engine.complete_sync_v2("flyctl deploy -v --", None, Some(&cwd), &env, &cfg, true);
    assert!(
        !after_v.items.iter().any(|i| i.insert_text == "--quiet"),
        "--quiet must be excluded when -v is already used"
    );
    assert!(
        after_v.items.iter().any(|i| i.insert_text == "--verbose"),
        "repeatable --verbose must remain available"
    );

    // Symmetric `exclusiveOn`: once `-q` is used, `--verbose` MUST also be excluded!
    let after_q =
        engine.complete_sync_v2("flyctl deploy -q --", None, Some(&cwd), &env, &cfg, true);
    assert!(
        !after_q.items.iter().any(|i| i.insert_text == "--verbose"),
        "--verbose must be excluded when -q (exclusiveOn -v/--verbose) is used"
    );

    // `dependsOn`: `--wait-timeout` hidden until `--strategy` is present!
    let without_dep =
        engine.complete_sync_v2("flyctl deploy --wait", None, Some(&cwd), &env, &cfg, true);
    assert!(
        !without_dep
            .items
            .iter()
            .any(|i| i.insert_text == "--wait-timeout"),
        "--wait-timeout dependsOn --strategy and must be hidden without it"
    );
    let with_dep = engine.complete_sync_v2(
        "flyctl deploy --strategy rolling --wait",
        None,
        Some(&cwd),
        &env,
        &cfg,
        true,
    );
    assert!(
        with_dep
            .items
            .iter()
            .any(|i| i.insert_text == "--wait-timeout"),
        "--wait-timeout must appear once --strategy is used"
    );

    // Static suggestions for `--strategy ` ranked with priority (`canary` priority 90).
    let strat_vals = engine.complete_sync_v2(
        "flyctl deploy --strategy ",
        None,
        Some(&cwd),
        &env,
        &cfg,
        true,
    );
    assert!(strat_vals.items.iter().any(|i| i.label == "canary"));
    assert!(strat_vals.items.iter().any(|i| i.label == "rolling"));
    assert!(strat_vals.items.iter().any(|i| i.label == "bluegreen"));

    // Template `"filepaths"` for `--config ` returns both files and directories.
    let fp_res = engine.complete_sync_v2(
        "flyctl deploy --config ",
        None,
        Some(&cwd),
        &env,
        &cfg,
        true,
    );
    assert!(fp_res.items.iter().any(|i| i.label == "fly.toml"));
    assert!(fp_res.items.iter().any(|i| i.label == "app_dir/"));

    // Template `"folders"` for `--workdir ` returns ONLY directories (not `fly.toml`).
    let dir_res = engine.complete_sync_v2(
        "flyctl deploy --workdir ",
        None,
        Some(&cwd),
        &env,
        &cfg,
        true,
    );
    assert!(dir_res.items.iter().any(|i| i.label == "app_dir/"));
    assert!(
        !dir_res.items.iter().any(|i| i.label == "fly.toml"),
        "folders template must filter out regular files"
    );

    // `isRepeatable: 2` on `--env`: allowed after 1st use, excluded after 2nd use!
    let after_one_env = engine.complete_sync_v2(
        "flyctl deploy --env=A=1 --en",
        None,
        Some(&cwd),
        &env,
        &cfg,
        true,
    );
    assert!(
        after_one_env
            .items
            .iter()
            .any(|i| i.insert_text == "--env=")
    );
    let after_two_env = engine.complete_sync_v2(
        "flyctl deploy --env=A=1 --env=B=2 --en",
        None,
        Some(&cwd),
        &env,
        &cfg,
        true,
    );
    assert!(
        !after_two_env
            .items
            .iter()
            .any(|i| i.insert_text.starts_with("--env")),
        "option with isRepeatable: 2 must be excluded after 2 occurrences"
    );
}

#[test]
fn precedence_invariant_native_rust_specs_always_beat_fig_json_specs_while_unknown_commands_resolve()
 {
    let dir = CleanupDir(temp_dir("precedence"));

    // Supply Fig JSON specs attempting to override native `git` and `docker`, PLUS genuinely
    // unknown commands (`pulumi`, `wrangler`, and a custom `terraform-docs` / `gh-dash` / `helmfile`).
    let fig_git = parse_fig_spec_str(
        r#"{
            "name": "git",
            "description": "FAKE FIG GIT DESCRIPTION",
            "subcommands": [
                {
                    "name": "checkout",
                    "description": "FAKE FIG CHECKOUT DESCRIPTION",
                    "options": [
                        { "name": ["-b"], "description": "FAKE FIG -b FLAG" }
                    ]
                },
                {
                    "name": "absorb",
                    "description": "Auto-absorb staged changes into fixup commits",
                    "options": [
                        { "name": "--and-rebase", "description": "Run rebase immediately" }
                    ]
                }
            ]
        }"#,
        "git.json",
        false,
    )
    .expect("parse fig git")
    .spec;

    let fig_docker = parse_fig_spec_str(
        r#"{
            "name": "docker",
            "description": "FAKE FIG DOCKER DESCRIPTION",
            "subcommands": [
                { "name": "run", "description": "FAKE FIG DOCKER RUN" }
            ]
        }"#,
        "docker.json",
        false,
    )
    .expect("parse fig docker")
    .spec;

    let fig_pulumi = parse_fig_spec_str(
        r#"{
            "name": "pulumi",
            "description": "Modern infrastructure as code CLI",
            "subcommands": [
                {
                    "name": "up",
                    "description": "Create or update resources in a stack",
                    "options": [
                        { "name": ["-y", "--yes"], "description": "Auto-approve updates" }
                    ]
                }
            ]
        }"#,
        "pulumi.json",
        false,
    )
    .expect("parse fig pulumi")
    .spec;

    let engine = IntelliSenseEngine::default();
    engine
        .fig_specs()
        .replace_catalog(LoadedFigCatalog::from_specs(
            vec![fig_git, fig_docker, fig_pulumi],
            dir.0.clone(),
        ));
    let env = linux_posix_env();
    let cfg = IntelliSenseConfig::default();

    // 1. Native `git` command beats Fig `git` command.
    let git_cmd = engine.complete_sync_v2("gi", None, None, &env, &cfg, false);
    let git_item = git_cmd
        .items
        .iter()
        .find(|i| i.label == "git")
        .expect("git present");
    assert_eq!(git_item.source_tag.as_deref(), Some("Spec"));
    assert_ne!(git_item.description, "FAKE FIG GIT DESCRIPTION");

    // 2. Native `git checkout` beats Fig `git checkout`.
    let git_co = engine.complete_sync_v2("git chec", None, None, &env, &cfg, false);
    let co_item = git_co
        .items
        .iter()
        .find(|i| i.label == "checkout")
        .expect("checkout present");
    assert_eq!(co_item.source_tag.as_deref(), Some("Spec"));
    assert_ne!(co_item.description, "FAKE FIG CHECKOUT DESCRIPTION");

    // 3. Native `git checkout -b` beats Fig `git checkout -b`.
    let git_co_b = engine.complete_sync_v2("git checkout -b", None, None, &env, &cfg, true);
    let b_item = git_co_b
        .items
        .iter()
        .find(|i| i.insert_text == "-b")
        .expect("-b present");
    assert_eq!(b_item.source_tag.as_deref(), Some("Spec"));
    assert_ne!(b_item.description, "FAKE FIG -b FLAG");

    // 4. Native `docker run` beats Fig `docker run`.
    let docker_run = engine.complete_sync_v2("docker ru", None, None, &env, &cfg, false);
    let run_item = docker_run
        .items
        .iter()
        .find(|i| i.label == "run")
        .expect("run present");
    assert_eq!(run_item.source_tag.as_deref(), Some("Spec"));
    assert_ne!(run_item.description, "FAKE FIG DOCKER RUN");

    // 5. Missing subcommand `git absorb` gracefully augments native `git` AND completes its flags!
    let git_abs = engine.complete_sync_v2("git abs", None, None, &env, &cfg, false);
    assert!(
        git_abs
            .items
            .iter()
            .any(|i| i.label == "absorb" && i.source_tag.as_deref() == Some("Fig"))
    );
    let git_abs_flags = engine.complete_sync_v2("git absorb --and", None, None, &env, &cfg, false);
    assert!(
        git_abs_flags
            .items
            .iter()
            .any(|i| i.insert_text == "--and-rebase")
    );

    // 6. Unknown command `pulumi` resolves fully from Fig JSON spec!
    let pul_cmd = engine.complete_sync_v2("pul", None, None, &env, &cfg, false);
    assert!(
        pul_cmd
            .items
            .iter()
            .any(|i| i.label == "pulumi" && i.source_tag.as_deref() == Some("Fig"))
    );
    let pul_sub = engine.complete_sync_v2("pulumi u", None, None, &env, &cfg, false);
    assert!(
        pul_sub
            .items
            .iter()
            .any(|i| i.label == "up" && i.source_tag.as_deref() == Some("Fig"))
    );
    let pul_flag = engine.complete_sync_v2("pulumi up --y", None, None, &env, &cfg, false);
    assert!(
        pul_flag
            .items
            .iter()
            .any(|i| i.insert_text == "--yes" && i.source_tag.as_deref() == Some("Fig"))
    );

    // 7. Toggling `enable_fig_specs = false` cleanly hides all Fig completions while keeping native specs!
    let disabled_cfg = IntelliSenseConfig {
        enable_fig_specs: false,
        ..IntelliSenseConfig::default()
    };
    let pul_off = engine.complete_sync_v2("pul", None, None, &env, &disabled_cfg, false);
    assert_eq!(pul_off.items.len(), 0);
    let git_still_on = engine.complete_sync_v2("git chec", None, None, &env, &disabled_cfg, false);
    assert!(git_still_on.items.iter().any(|i| i.label == "checkout"));
}

// ---------------------------------------------------------------------------
// 3. Loader Bounds, Malformed / Oversized / Deeply-Nested JSON & Precedence Tests
// ---------------------------------------------------------------------------

#[test]
fn loader_handles_malformed_oversized_deeply_nested_json_gracefully_and_user_beats_community() {
    let dir = CleanupDir(temp_dir("loader-robustness"));
    let community_dir = dir.0.join("community");
    fs::create_dir_all(&community_dir).expect("create community dir");

    // 1. Valid user spec
    fs::write(
        dir.0.join("mytool.json"),
        r#"{ "name": "mytool", "description": "User version" }"#,
    )
    .expect("write user spec");

    // 2. Conflicting community spec (user spec MUST take precedence!)
    fs::write(
        community_dir.join("mytool.json"),
        r#"{ "name": "mytool", "description": "Community version" }"#,
    )
    .expect("write community conflict spec");

    // 3. Valid community-only spec
    fs::write(
        community_dir.join("wrangler.json"),
        r#"{ "name": "wrangler", "description": "Cloudflare Workers CLI" }"#,
    )
    .expect("write community spec");

    // 4. Malformed JSON (must be reported cleanly, never panic or break other specs)
    fs::write(dir.0.join("broken.json"), b"{ invalid json !!!").expect("write broken json");

    // 5. Missing name JSON
    fs::write(dir.0.join("noname.json"), r#"{ "description": "No name" }"#)
        .expect("write missing-name json");

    // 6. Oversized > 1 MiB JSON file
    let oversized = vec![b' '; usize::try_from(MAX_SPEC_FILE_BYTES + 128).expect("u64 fits usize")];
    fs::write(dir.0.join("huge.json"), oversized).expect("write oversized file");

    // 7. Deeply nested JSON exceeding MAX_SUBCOMMAND_DEPTH (depth = 20)
    let mut nested = String::from(r#"{"name":"deep","subcommands":[]}"#);
    for lvl in 0..20 {
        nested = format!(r#"{{"name":"lvl{lvl}","subcommands":[{nested}]}}"#);
    }
    fs::write(dir.0.join("deep.json"), nested).expect("write deep spec");

    // 8. Hidden dotfile & non-JSON file (must be silently ignored, NOT counted as errors)
    fs::write(dir.0.join(".hidden.json"), b"{ not parsed }").expect("write hidden file");
    fs::write(dir.0.join("README.txt"), b"ignore me").expect("write readme");

    let catalog = load_fig_specs_from_dir(&dir.0);
    assert_eq!(catalog.report.loaded_count, 2);
    assert_eq!(catalog.report.user_spec_count, 1);
    assert_eq!(catalog.report.community_spec_count, 1);
    assert_eq!(catalog.report.total_error_count, 4);
    assert_eq!(catalog.report.errors.len(), 4);

    // User spec won over community spec for `mytool`.
    let mytool = catalog.lookup("mytool", false).expect("mytool loaded");
    assert_eq!(mytool.description, "User version");
    assert!(!mytool.is_community);

    // Community-only spec loaded cleanly.
    let wrangler = catalog.lookup("wrangler", false).expect("wrangler loaded");
    assert_eq!(wrangler.description, "Cloudflare Workers CLI");
    assert!(wrangler.is_community);

    // Verify all 4 invalid files appeared in error report.
    let err_files: HashSet<&str> = catalog
        .report
        .errors
        .iter()
        .map(|e| e.file_name.as_str())
        .collect();
    assert!(err_files.contains("broken.json"));
    assert!(err_files.contains("noname.json"));
    assert!(err_files.contains("huge.json"));
    assert!(err_files.contains("deep.json"));
}

#[test]
fn loader_enforces_max_spec_files_cap_and_prioritizes_user_specs() {
    let dir = CleanupDir(temp_dir("loader-max-files"));
    let community_dir = dir.0.join("community");
    fs::create_dir_all(&community_dir).expect("create community dir");

    // Create 1,004 valid community specs + 2 user specs (total 1,006 > MAX_SPEC_FILES = 1,000).
    for i in 0..2 {
        let name = format!("usercmd{i:04}");
        fs::write(
            dir.0.join(format!("{name}.json")),
            format!(r#"{{"name":"{name}","description":"User command {i}"}}"#),
        )
        .expect("write user spec");
    }
    for i in 0..1004 {
        let name = format!("commcmd{i:04}");
        fs::write(
            community_dir.join(format!("{name}.json")),
            format!(r#"{{"name":"{name}","description":"Community command {i}"}}"#),
        )
        .expect("write community spec");
    }

    let catalog = load_fig_specs_from_dir(&dir.0);
    assert_eq!(catalog.report.loaded_count, MAX_SPEC_FILES);
    assert_eq!(catalog.report.user_spec_count, 2);
    assert_eq!(catalog.report.community_spec_count, MAX_SPEC_FILES - 2);
    assert_eq!(catalog.report.skipped_overflow_files, 6);
    assert!(catalog.lookup("usercmd0000", false).is_some());
    assert!(catalog.lookup("usercmd0001", false).is_some());
}

#[test]
fn precedence_handles_gh_helm_terraform_native_override_and_custom_subcommand_augmentation() {
    let dir = CleanupDir(temp_dir("precedence-gh-helm-tf"));

    let fig_gh = parse_fig_spec_str(
        r#"{
            "name": "gh",
            "description": "FAKE FIG GH",
            "subcommands": [
                { "name": "pr", "description": "FAKE FIG PR" },
                { "name": "copilot", "description": "GitHub Copilot CLI extension" }
            ]
        }"#,
        "gh.json",
        false,
    )
    .expect("parse fig gh")
    .spec;

    let fig_helm = parse_fig_spec_str(
        r#"{
            "name": "helm",
            "description": "FAKE FIG HELM",
            "subcommands": [
                { "name": "install", "description": "FAKE FIG INSTALL" },
                { "name": "unittest", "description": "Helm unittest plugin" }
            ]
        }"#,
        "helm.json",
        false,
    )
    .expect("parse fig helm")
    .spec;

    let fig_tf = parse_fig_spec_str(
        r#"{
            "name": "terraform",
            "description": "FAKE FIG TERRAFORM",
            "subcommands": [
                { "name": "plan", "description": "FAKE FIG PLAN" },
                { "name": "docs", "description": "Generate module docs" }
            ]
        }"#,
        "terraform.json",
        false,
    )
    .expect("parse fig terraform")
    .spec;

    let engine = IntelliSenseEngine::default();
    engine
        .fig_specs()
        .replace_catalog(LoadedFigCatalog::from_specs(
            vec![fig_gh, fig_helm, fig_tf],
            dir.0.clone(),
        ));
    let env = linux_posix_env();
    let cfg = IntelliSenseConfig::default();

    // Native `gh pr`, `helm install`, and `terraform plan` MUST keep native descriptions & `"Spec"` tag.
    let gh_pr = engine.complete_sync_v2("gh p", None, None, &env, &cfg, false);
    let pr = gh_pr.items.iter().find(|i| i.label == "pr").expect("gh pr");
    assert_eq!(pr.source_tag.as_deref(), Some("Spec"));
    assert_ne!(pr.description, "FAKE FIG PR");

    let helm_inst = engine.complete_sync_v2("helm ins", None, None, &env, &cfg, false);
    let inst = helm_inst
        .items
        .iter()
        .find(|i| i.label == "install")
        .expect("helm install");
    assert_eq!(inst.source_tag.as_deref(), Some("Spec"));
    assert_ne!(inst.description, "FAKE FIG INSTALL");

    let tf_plan = engine.complete_sync_v2("terraform pl", None, None, &env, &cfg, false);
    let plan = tf_plan
        .items
        .iter()
        .find(|i| i.label == "plan")
        .expect("terraform plan");
    assert_eq!(plan.source_tag.as_deref(), Some("Spec"));
    assert_ne!(plan.description, "FAKE FIG PLAN");

    // Missing extension subcommands (`gh copilot`, `helm unittest`, `terraform docs`) resolve from Fig!
    let gh_cop = engine.complete_sync_v2("gh cop", None, None, &env, &cfg, false);
    assert!(
        gh_cop
            .items
            .iter()
            .any(|i| i.label == "copilot" && i.source_tag.as_deref() == Some("Fig"))
    );

    let helm_ut = engine.complete_sync_v2("helm uni", None, None, &env, &cfg, false);
    assert!(
        helm_ut
            .items
            .iter()
            .any(|i| i.label == "unittest" && i.source_tag.as_deref() == Some("Fig"))
    );

    let tf_docs = engine.complete_sync_v2("terraform do", None, None, &env, &cfg, false);
    assert!(
        tf_docs
            .items
            .iter()
            .any(|i| i.label == "docs" && i.source_tag.as_deref() == Some("Fig"))
    );
}

#[test]
fn deeply_nested_spec_returns_max_depth_exceeded_without_stack_overflow() {
    let mut nested = String::from(r#"{"name":"leaf"}"#);
    for i in 0..30 {
        nested = format!(r#"{{"name":"n{i}","subcommands":[{nested}]}}"#);
    }
    let err = parse_fig_spec_str(&nested, "deep.json", false)
        .expect_err("deep nesting must fail cleanly");
    assert!(matches!(
        err,
        FigSpecError::MaxDepthExceeded {
            max: MAX_SUBCOMMAND_DEPTH,
            ..
        }
    ));
}

// ---------------------------------------------------------------------------
// 4. Loopback Mock HTTP Server Tests for Community Spec Pack Download
// ---------------------------------------------------------------------------

async fn spawn_mock_http_server(
    routes: Vec<(String, Vec<u8>)>,
    delay_pack_chunk: Option<Duration>,
    hang_forever: bool,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback listener");
    let addr = listener.local_addr().expect("local addr");
    let base_url = format!("http://{addr}");
    let routes = Arc::new(routes);

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let routes = Arc::clone(&routes);
            tokio::spawn(async move {
                let mut req_buf = [0u8; 4096];
                let Ok(n) = socket.read(&mut req_buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                if hang_forever {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    return;
                }
                let req_str = String::from_utf8_lossy(&req_buf[..n]);
                let path = req_str
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");

                let found = routes.iter().find(|(p, _)| p == path);
                match found {
                    Some((_, body)) => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        if socket.write_all(header.as_bytes()).await.is_err() {
                            return;
                        }
                        if let Some(delay) = delay_pack_chunk
                            && Path::new(path)
                                .extension()
                                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
                        {
                            let split = (body.len() / 2).max(1).min(body.len());
                            let _ = socket.write_all(&body[..split]).await;
                            let _ = socket.flush().await;
                            tokio::time::sleep(delay).await;
                            let _ = socket.write_all(&body[split..]).await;
                        } else {
                            let _ = socket.write_all(body).await;
                        }
                        let _ = socket.flush().await;
                    }
                    None => {
                        let _ = socket
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                    }
                }
            });
        }
    });

    (base_url, handle)
}

fn manifest_json(version: &str, pack_url: &str, sha256: &str, size: usize) -> Vec<u8> {
    serde_json::to_vec(&CommunityPackManifest {
        schema_version: 1,
        version: version.to_string(),
        published_at: "2026-12-01T00:00:00Z".to_string(),
        pack_url: pack_url.to_string(),
        sha256: sha256.to_string(),
        size: Some(u64::try_from(size).expect("usize fits u64")),
        spec_count: Some(2),
    })
    .expect("serialize manifest")
}

#[tokio::test]
async fn community_pack_valid_sha256_installs_atomically_becomes_searchable_and_removes_cleanly() {
    let dir = CleanupDir(temp_dir("pack-valid"));
    let wrangler_spec = br#"{
        "name": "wrangler",
        "description": "Cloudflare Workers CLI",
        "subcommands": [{ "name": "deploy", "description": "Deploy worker" }]
    }"#;
    let supabase_spec = br#"{
        "name": "supabase",
        "description": "Supabase CLI",
        "subcommands": [{ "name": "start", "description": "Start local Supabase stack" }]
    }"#;
    let zip_bytes = build_zip_bytes(&[
        ("wrangler.json", wrangler_spec),
        ("specs/supabase.json", supabase_spec),
    ]);
    let digest = sha256_hex(&zip_bytes);

    let (base_url, server_task) = spawn_mock_http_server(
        vec![
            (
                "/manifest.json".to_string(),
                manifest_json("2026.12.1", "/community-pack.zip", &digest, zip_bytes.len()),
            ),
            ("/community-pack.zip".to_string(), zip_bytes),
        ],
        None,
        false,
    )
    .await;

    let mut opts = PackDownloadOptions::new(format!("{base_url}/manifest.json"), dir.0.clone());
    opts.pinned_sha256 = Some(digest.clone());
    let cancel = PackCancelToken::new();
    let mut seen_statuses = Vec::new();
    let outcome = download_and_install_community_pack(&opts, &cancel, |s| seen_statuses.push(s))
        .await
        .expect("verified pack install succeeds");

    assert_eq!(outcome.metadata.version, "2026.12.1");
    assert_eq!(outcome.metadata.sha256, digest);
    assert_eq!(outcome.metadata.spec_count, 2);
    assert!(seen_statuses.contains(&PackDownloadStatus::FetchingManifest));
    assert!(seen_statuses.contains(&PackDownloadStatus::VerifyingChecksum));
    assert!(seen_statuses.contains(&PackDownloadStatus::Extracting));
    assert!(matches!(
        seen_statuses.last(),
        Some(PackDownloadStatus::Completed { spec_count: 2, .. })
    ));

    // Verify zero stray `.part` or `.community-staging-*` files left behind.
    assert_no_staging_leftovers(&dir.0);

    // Reload engine from dir -> newly installed specs are IMMEDIATELY searchable!
    let engine = IntelliSenseEngine::default();
    let report = engine.fig_specs().reload_sync_from(&dir.0);
    assert_eq!(report.loaded_count, 2);
    assert_eq!(report.community_spec_count, 2);
    assert_eq!(
        report.community_pack.as_ref().map(|p| p.version.as_str()),
        Some("2026.12.1")
    );

    let env = linux_posix_env();
    let cfg = IntelliSenseConfig::default();
    let res = engine.complete_sync_v2("wrangler dep", None, None, &env, &cfg, false);
    assert!(
        res.items
            .iter()
            .any(|i| i.label == "deploy" && i.source_tag.as_deref() == Some("Fig"))
    );
    let supa = engine.complete_sync_v2("supabase st", None, None, &env, &cfg, false);
    assert!(
        supa.items
            .iter()
            .any(|i| i.label == "start" && i.source_tag.as_deref() == Some("Fig"))
    );

    // Remove installed community pack cleanly and confirm it disappears on reload.
    assert!(remove_installed_community_pack(&dir.0).expect("remove pack"));
    let report_after = engine.fig_specs().reload_sync_from(&dir.0);
    assert_eq!(report_after.loaded_count, 0);
    assert!(report_after.community_pack.is_none());

    server_task.abort();
}

#[tokio::test]
async fn community_pack_mismatched_sha256_aborts_without_installing_or_leaving_temp_files() {
    let dir = CleanupDir(temp_dir("pack-bad-sha"));
    let zip_bytes =
        build_zip_bytes(&[("evil.json", br#"{"name":"evil","description":"tampered"}"#)]);
    let wrong_digest = "0".repeat(64);

    let (base_url, server_task) = spawn_mock_http_server(
        vec![
            (
                "/manifest.json".to_string(),
                manifest_json("2026.12.1", "/pack.zip", &wrong_digest, zip_bytes.len()),
            ),
            ("/pack.zip".to_string(), zip_bytes),
        ],
        None,
        false,
    )
    .await;

    let opts = PackDownloadOptions::new(format!("{base_url}/manifest.json"), dir.0.clone());
    let err = download_and_install_community_pack(&opts, &PackCancelToken::new(), |_| {})
        .await
        .expect_err("mismatched SHA-256 must fail");
    assert!(matches!(err, PackDownloadError::ChecksumMismatch { .. }));
    assert!(
        !dir.0.join("community").exists(),
        "unverified pack must NEVER create community/"
    );
    assert_no_staging_leftovers(&dir.0);

    server_task.abort();
}

#[tokio::test]
async fn community_pack_rejects_zip_slip_and_non_json_entries() {
    // Case 1: Zip-slip (`../evil.json`)
    let dir_slip = CleanupDir(temp_dir("pack-zip-slip"));
    let slip_zip = build_zip_bytes(&[("../evil.json", br#"{"name":"evil"}"#)]);
    let slip_sha = sha256_hex(&slip_zip);

    let (base_slip, server_slip) = spawn_mock_http_server(
        vec![
            (
                "/manifest.json".to_string(),
                manifest_json("1.0.0", "/slip.zip", &slip_sha, slip_zip.len()),
            ),
            ("/slip.zip".to_string(), slip_zip),
        ],
        None,
        false,
    )
    .await;

    let opts_slip =
        PackDownloadOptions::new(format!("{base_slip}/manifest.json"), dir_slip.0.clone());
    let slip_err = download_and_install_community_pack(&opts_slip, &PackCancelToken::new(), |_| {})
        .await
        .expect_err("zip-slip entry must be rejected");
    assert!(matches!(slip_err, PackDownloadError::UnsafeArchiveEntry(_)));
    assert!(!dir_slip.0.join("evil.json").exists());
    assert!(!dir_slip.0.join("community").exists());
    assert_no_staging_leftovers(&dir_slip.0);
    server_slip.abort();

    // Case 2: Non-JSON entry (`install.sh`)
    let dir_non_json = CleanupDir(temp_dir("pack-non-json"));
    let non_json_zip = build_zip_bytes(&[
        ("good.json", br#"{"name":"good"}"#),
        ("install.sh", b"#!/bin/sh\necho nope\n"),
    ]);
    let non_json_sha = sha256_hex(&non_json_zip);

    let (base_nj, server_nj) = spawn_mock_http_server(
        vec![
            (
                "/manifest.json".to_string(),
                manifest_json("1.0.0", "/nj.zip", &non_json_sha, non_json_zip.len()),
            ),
            ("/nj.zip".to_string(), non_json_zip),
        ],
        None,
        false,
    )
    .await;

    let opts_nj =
        PackDownloadOptions::new(format!("{base_nj}/manifest.json"), dir_non_json.0.clone());
    let nj_err = download_and_install_community_pack(&opts_nj, &PackCancelToken::new(), |_| {})
        .await
        .expect_err("non-JSON entry must be rejected");
    assert!(matches!(nj_err, PackDownloadError::NonJsonArchiveEntry(_)));
    assert!(!dir_non_json.0.join("community").exists());
    assert_no_staging_leftovers(&dir_non_json.0);
    server_nj.abort();
}

#[tokio::test]
async fn community_pack_rejects_zip_bomb_exceeding_decompressed_cap() {
    let dir = CleanupDir(temp_dir("pack-zip-bomb"));
    // Highly compressible repeated JSON content (~128 KiB) with a tight 32 KiB test decompressed cap.
    let payload = format!(
        r#"{{"name":"bomb","description":"{}"}}"#,
        "A".repeat(128 * 1024)
    );
    let zip_bytes = build_zip_bytes(&[("bomb.json", payload.as_bytes())]);
    let digest = sha256_hex(&zip_bytes);

    let (base_url, server_task) = spawn_mock_http_server(
        vec![
            (
                "/manifest.json".to_string(),
                manifest_json("1.0.0", "/bomb.zip", &digest, zip_bytes.len()),
            ),
            ("/bomb.zip".to_string(), zip_bytes),
        ],
        None,
        false,
    )
    .await;

    let mut opts = PackDownloadOptions::new(format!("{base_url}/manifest.json"), dir.0.clone());
    opts.max_decompressed_bytes = 32 * 1024;
    let err = download_and_install_community_pack(&opts, &PackCancelToken::new(), |_| {})
        .await
        .expect_err("decompressed cap must reject zip bomb");
    assert!(matches!(
        err,
        PackDownloadError::DecompressedTooLarge { .. }
    ));
    assert!(!dir.0.join("community").exists());
    assert_no_staging_leftovers(&dir.0);

    server_task.abort();
}

#[tokio::test]
async fn community_pack_cancellation_and_timeout_are_handled_cleanly() {
    // 1. Mid-download cancellation
    let dir_cancel = CleanupDir(temp_dir("pack-cancel"));
    let zip_bytes = build_zip_bytes(&[("demo.json", br#"{"name":"demo"}"#)]);
    let digest = sha256_hex(&zip_bytes);

    let (base_cancel, server_cancel) = spawn_mock_http_server(
        vec![
            (
                "/manifest.json".to_string(),
                manifest_json("1.0.0", "/slow.zip", &digest, zip_bytes.len()),
            ),
            ("/slow.zip".to_string(), zip_bytes),
        ],
        Some(Duration::from_secs(5)),
        false,
    )
    .await;

    let cancel = PackCancelToken::new();
    let cancel_trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        cancel_trigger.cancel();
    });

    let opts_cancel =
        PackDownloadOptions::new(format!("{base_cancel}/manifest.json"), dir_cancel.0.clone());
    let cancel_err = download_and_install_community_pack(&opts_cancel, &cancel, |_| {})
        .await
        .expect_err("cancel must abort download");
    assert_eq!(cancel_err, PackDownloadError::Cancelled);
    assert!(!dir_cancel.0.join("community").exists());
    assert_no_staging_leftovers(&dir_cancel.0);
    server_cancel.abort();

    // 2. Request timeout against hung server
    let dir_timeout = CleanupDir(temp_dir("pack-timeout"));
    let (base_timeout, server_timeout) = spawn_mock_http_server(Vec::new(), None, true).await;
    let mut opts_timeout = PackDownloadOptions::new(
        format!("{base_timeout}/manifest.json"),
        dir_timeout.0.clone(),
    );
    opts_timeout.request_timeout = Duration::from_millis(150);
    let timeout_err =
        download_and_install_community_pack(&opts_timeout, &PackCancelToken::new(), |_| {})
            .await
            .expect_err("hung server must time out cleanly");
    assert_eq!(timeout_err, PackDownloadError::Timeout);
    server_timeout.abort();
}

#[test]
fn url_and_archive_path_validation_rejects_untrusted_inputs() {
    let _ = validate_pack_url("https://example.com/manifest.json").expect("https allowed");
    let _ = validate_pack_url("http://127.0.0.1:8080/manifest.json").expect("loopback ip allowed");
    let _ = validate_pack_url("http://localhost:9000/manifest.json").expect("localhost allowed");
    let _ = validate_pack_url("http://example.com/manifest.json").expect_err("remote http denied");
    let _ = validate_pack_url("file:///etc/passwd").expect_err("file scheme denied");
    let _ = validate_pack_url("https://user:pass@example.com/manifest.json")
        .expect_err("credentials denied");
    let _ =
        validate_pack_url("https://example.com/\nmanifest.json").expect_err("control chars denied");

    let _ = sanitize_archive_json_path("gh.json", Some(Path::new("gh.json")))
        .expect("root json allowed");
    let _ = sanitize_archive_json_path("specs/gh.json", Some(Path::new("specs/gh.json")))
        .expect("nested json allowed");
    let _ = sanitize_archive_json_path("../evil.json", None).expect_err("traversal denied");
    let _ = sanitize_archive_json_path("/etc/evil.json", Some(Path::new("/etc/evil.json")))
        .expect_err("absolute path denied");
    let _ = sanitize_archive_json_path(".hidden.json", Some(Path::new(".hidden.json")))
        .expect_err("dotfile denied");
    let _ = sanitize_archive_json_path("script.sh", Some(Path::new("script.sh")))
        .expect_err("non-json denied");
    let _ = sanitize_archive_json_path(
        "a/b/c/too_deep.json",
        Some(Path::new("a/b/c/too_deep.json")),
    )
    .expect_err("overly deep path denied");
}

#[tokio::test]
async fn pack_cancel_token_wait_cancelled_never_loses_concurrent_or_boundary_wakeups() {
    // Pre-cancelled token returns immediately.
    let pre = PackCancelToken::new();
    pre.cancel();
    tokio::time::timeout(Duration::from_millis(200), pre.wait_cancelled())
        .await
        .expect("pre-cancelled token wakes immediately");

    // 200 tight concurrent cancel/wait races verifying zero lost wakeups.
    for _ in 0..200 {
        let token = PackCancelToken::new();
        let trigger = token.clone();
        let waiter = tokio::spawn(async move {
            token.wait_cancelled().await;
        });
        let canceller = tokio::spawn(async move {
            tokio::task::yield_now().await;
            trigger.cancel();
        });
        tokio::time::timeout(Duration::from_secs(2), async {
            waiter.await.expect("waiter join");
            canceller.await.expect("canceller join");
        })
        .await
        .expect("concurrent cancel must never lose wakeup");
    }
}

#[tokio::test]
async fn remote_https_policy_blocks_loopback_ssrf_and_http_downgrade_on_manifest_and_redirects() {
    // Remote HTTPS manifest policy (`allow_loopback = false`) strictly rejects HTTP & all loopback targets.
    for blocked in [
        "http://127.0.0.1:8080/pack.zip",
        "https://127.0.0.1:8443/pack.zip",
        "http://127.0.0.2/pack.zip",
        "https://127.0.0.2/pack.zip",
        "http://localhost:8080/pack.zip",
        "https://localhost/pack.zip",
        "https://api.localhost/pack.zip",
        "http://[::1]:8080/pack.zip",
        "https://[::1]/pack.zip",
        "http://cdn.example.com/pack.zip",
    ] {
        let _ = validate_pack_url_with_policy(blocked, false)
            .expect_err("remote manifest policy must reject loopback or HTTP downgrade");
    }
    let _ = validate_pack_url_with_policy("https://cdn.example.com/pack.zip", false)
        .expect("remote HTTPS host permitted");

    // Loopback server issuing a 302 downgrade redirect to remote HTTP must be blocked by redirect policy.
    let dir = CleanupDir(temp_dir("pack-redirect-downgrade"));
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind redirect listener");
    let addr = listener.local_addr().expect("local addr");
    let server = tokio::spawn(async move {
        if let Ok((mut sock, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let _ = sock
                .write_all(
                    b"HTTP/1.1 302 Found\r\nLocation: http://example.com/evil.zip\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
            let _ = sock.flush().await;
        }
    });

    let opts = PackDownloadOptions::new(format!("http://{addr}/manifest.json"), dir.0.clone());
    let err = download_and_install_community_pack(&opts, &PackCancelToken::new(), |_| {})
        .await
        .expect_err("downgrade redirect must be rejected");
    assert!(matches!(err, PackDownloadError::Network(_)));
    server.abort();
}

#[tokio::test]
async fn community_pack_rejects_directory_spam_and_duplicate_archive_entries() {
    // 1. Directory-spam archive exceeding MAX_ARCHIVE_ENTRIES is rejected upfront.
    let dir_spam = CleanupDir(temp_dir("pack-dir-spam"));
    let spam_zip = {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for i in 0..=MAX_ARCHIVE_ENTRIES {
            writer
                .add_directory(format!("d{i}/"), opts)
                .expect("add spam dir");
        }
        writer.finish().expect("finish spam zip").into_inner()
    };
    let spam_sha = sha256_hex(&spam_zip);
    let (base_spam, srv_spam) = spawn_mock_http_server(
        vec![
            (
                "/manifest.json".to_string(),
                manifest_json("1.0.0", "/spam.zip", &spam_sha, spam_zip.len()),
            ),
            ("/spam.zip".to_string(), spam_zip),
        ],
        None,
        false,
    )
    .await;
    let opts_spam =
        PackDownloadOptions::new(format!("{base_spam}/manifest.json"), dir_spam.0.clone());
    let spam_err = download_and_install_community_pack(&opts_spam, &PackCancelToken::new(), |_| {})
        .await
        .expect_err("directory spam zip must be rejected");
    assert_eq!(
        spam_err,
        PackDownloadError::TooManyFiles {
            limit: MAX_ARCHIVE_ENTRIES
        }
    );
    assert!(!dir_spam.0.join("community").exists());
    assert_no_staging_leftovers(&dir_spam.0);
    srv_spam.abort();

    // 2. Duplicate / case-colliding JSON entries rejected without installing or over-counting.
    let dir_dup = CleanupDir(temp_dir("pack-dup-entry"));
    let dup_zip = build_zip_bytes(&[
        ("demo.json", br#"{"name":"demo","description":"first"}"#),
        ("Demo.json", br#"{"name":"demo","description":"second"}"#),
    ]);
    let dup_sha = sha256_hex(&dup_zip);
    let (base_dup, srv_dup) = spawn_mock_http_server(
        vec![
            (
                "/manifest.json".to_string(),
                manifest_json("1.0.0", "/dup.zip", &dup_sha, dup_zip.len()),
            ),
            ("/dup.zip".to_string(), dup_zip),
        ],
        None,
        false,
    )
    .await;
    let opts_dup = PackDownloadOptions::new(format!("{base_dup}/manifest.json"), dir_dup.0.clone());
    let dup_err = download_and_install_community_pack(&opts_dup, &PackCancelToken::new(), |_| {})
        .await
        .expect_err("duplicate archive entries must be rejected");
    assert!(matches!(dup_err, PackDownloadError::UnsafeArchiveEntry(_)));
    assert!(!dir_dup.0.join("community").exists());
    assert_no_staging_leftovers(&dir_dup.0);
    srv_dup.abort();
}

#[tokio::test]
async fn open_completions_dir_failure_surfaces_error_to_registry_and_clears_on_deactivate() {
    let dir = CleanupDir(temp_dir("open-dir-error"));
    let blocker = dir.0.join("not-a-dir");
    fs::write(&blocker, b"regular file blocking mkdir").expect("write blocker file");

    let reg = Arc::new(FigSpecRegistry::new(blocker.join("completions")));
    let notify = Arc::new(tokio::sync::Notify::new());
    let notified = notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();

    reg.open_completions_dir_async(
        Some(&tokio::runtime::Handle::current()),
        Some(Arc::clone(&notify)),
    );
    tokio::time::timeout(Duration::from_secs(2), notified)
        .await
        .expect("open_completions_dir_async should notify on failure");

    assert!(
        reg.open_dir_error().is_some(),
        "open_completions_dir failure must be surfaced in registry state"
    );
    reg.clear_all();
    assert!(reg.open_dir_error().is_none());
}

fn assert_no_staging_leftovers(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            assert!(
                !name.starts_with(".pack-download-")
                    && !name.starts_with(".community-staging-")
                    && !name.starts_with(".community-backup-"),
                "found leaked staging artifact: {name}"
            );
        }
    }
}
