//! Automatic zero-rc-edit shell integration injection (`zsh`, `bash`, `fish`, `pwsh`, `nu`)
//! and safe, atomic migration tooling for removing legacy rc-file patches.

pub mod assets;
pub mod migrate;

pub use assets::{
    BASH_INIT_SCRIPT, BASH_RCFILE_SCRIPT, DEFAULT_XDG_DATA_DIRS, FISH_INIT_SCRIPT,
    MaterializedBundle, NU_INIT_SCRIPT, PAWSH_DISABLE_SHELL_INTEGRATION_ENV,
    PAWSH_SHELL_INTEGRATION_ENV, PWSH_INIT_SCRIPT, ShellInjectionPlan, SupportedShell,
    ZSH_INIT_SCRIPT, ZSH_ZLOGIN_SCRIPT, ZSH_ZPROFILE_SCRIPT, ZSH_ZSHENV_SCRIPT, ZSH_ZSHRC_SCRIPT,
    bundle_content_hash, default_runtime_base_dir, ensure_bundle_materialized,
    escape_pwsh_single_quoted, plan_shell_injection,
};
pub use migrate::{
    LEGACY_BLOCK_BEGIN, LEGACY_BLOCK_END, LegacyBlockRemoval, LegacyRcFileResult, LegacyRcMatch,
    LegacyRcRemovalReport, LegacyRcRemovalStatus, LegacyRcScanReport, RcCandidate, RcFileShell,
    RcMigrationEnv, discover_rc_candidates, remove_legacy_rc_patches, remove_pawsh_managed_blocks,
    scan_legacy_rc_patches,
};

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(target_os = "windows"))]
    use crate::pty::LocalPtyTransport;
    #[cfg(not(target_os = "windows"))]
    use pawsh_core::{LocalShellConfig, SessionId, SessionTransport, TerminalSize};
    #[cfg(not(target_os = "windows"))]
    use std::collections::BTreeMap;
    #[cfg(not(target_os = "windows"))]
    use std::path::Path;
    use std::path::PathBuf;
    #[cfg(not(target_os = "windows"))]
    use std::time::Duration;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "pawsh-shell-integ-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn embedded_scripts_are_non_empty_and_contain_required_osc_markers() {
        for (name, script) in [
            ("zsh", ZSH_INIT_SCRIPT),
            ("bash", BASH_INIT_SCRIPT),
            ("fish", FISH_INIT_SCRIPT),
            ("pwsh", PWSH_INIT_SCRIPT),
            ("nu", NU_INIT_SCRIPT),
        ] {
            assert!(
                script.contains("PAWSH_SHELL_INTEGRATION"),
                "{name} missing PAWSH_SHELL_INTEGRATION guard"
            );
            assert!(script.contains("133;A"), "{name} missing OSC 133;A");
            assert!(script.contains("133;B"), "{name} missing OSC 133;B");
            assert!(script.contains("133;C"), "{name} missing OSC 133;C");
            assert!(script.contains("133;D;"), "{name} missing OSC 133;D;");
            assert!(script.contains("7;file://"), "{name} missing OSC 7");
            assert!(
                script.contains("1337;SetUserVar="),
                "{name} missing OSC 1337 SetUserVar"
            );
            assert!(
                script.contains("pawsh_set_user_var"),
                "{name} missing pawsh_set_user_var helper"
            );
        }
        assert!(
            PWSH_INIT_SCRIPT.contains("function global:__pawshInstallReadLineHook"),
            "pwsh_init.ps1 must define lazy __pawshInstallReadLineHook for PSReadLine"
        );
        assert!(
            PWSH_INIT_SCRIPT.contains("if (-not $global:__pawshHasReadLineHook)"),
            "pwsh_init.ps1 prompt must lazily install PSConsoleHostReadLine hook"
        );
    }

    #[test]
    fn bundle_materialization_is_content_hashed_idempotent_and_private() {
        let root = make_temp_dir("bundle-mat");
        let b1 = ensure_bundle_materialized(&root).expect("first materialize");
        let b2 = ensure_bundle_materialized(&root).expect("second materialize");
        assert_eq!(b1, b2);
        assert_eq!(b1.version_hash.len(), 16);
        assert!(b1.zsh_dir.join(".zshenv").is_file());
        assert!(b1.zsh_dir.join(".zprofile").is_file());
        assert!(b1.zsh_dir.join(".zshrc").is_file());
        assert!(b1.zsh_dir.join(".zlogin").is_file());
        assert!(b1.zsh_dir.join("pawsh_init.zsh").is_file());
        assert!(b1.bash_rcfile.is_file());
        assert!(
            b1.fish_xdg_dir
                .join("fish/vendor_conf.d/pawsh_shell_integration.fish")
                .is_file()
        );
        assert!(b1.pwsh_init.is_file());
        assert!(b1.nu_init.is_file());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(&b1.root_dir)
                .expect("dir meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
            let file_mode = std::fs::metadata(&b1.bash_rcfile)
                .expect("file meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600);
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn zsh_plan_handles_unset_and_custom_zdotdir_and_skips_non_interactive() {
        let root = make_temp_dir("plan-zsh");
        let bundle = ensure_bundle_materialized(&root).expect("bundle");

        // Unset ZDOTDIR -> removes PAWSH_ORIG_ZDOTDIR* and sets ZDOTDIR to Pawsh shim dir.
        let p_default = plan_shell_injection("/bin/zsh", &["-l".to_string()], &bundle, |_| None)
            .expect("zsh plan");
        assert_eq!(p_default.shell, SupportedShell::Zsh);
        assert_eq!(p_default.args, vec!["-l".to_string()]);
        assert_eq!(
            p_default.env_set.get("ZDOTDIR").map(String::as_str),
            Some(bundle.zsh_dir.to_string_lossy().as_ref())
        );
        assert!(
            p_default
                .env_remove
                .contains(&"PAWSH_ORIG_ZDOTDIR".to_string())
        );
        assert!(
            p_default
                .env_remove
                .contains(&"PAWSH_ORIG_ZDOTDIR_SET".to_string())
        );

        // Custom ZDOTDIR with spaces -> preserved in PAWSH_ORIG_ZDOTDIR.
        let p_custom = plan_shell_injection("/opt/homebrew/bin/zsh", &[], &bundle, |k| {
            (k == "ZDOTDIR").then_some("/Users/alice/my zsh config")
        })
        .expect("zsh custom zdotdir plan");
        assert_eq!(
            p_custom
                .env_set
                .get("PAWSH_ORIG_ZDOTDIR")
                .map(String::as_str),
            Some("/Users/alice/my zsh config")
        );
        assert_eq!(
            p_custom
                .env_set
                .get("PAWSH_ORIG_ZDOTDIR_SET")
                .map(String::as_str),
            Some("1")
        );

        // Skip non-interactive / -c / -f / script invocations.
        assert!(
            plan_shell_injection(
                "/bin/zsh",
                &["-c".to_string(), "echo hi".to_string()],
                &bundle,
                |_| None
            )
            .is_none()
        );
        assert!(plan_shell_injection("/bin/zsh", &["-f".to_string()], &bundle, |_| None).is_none());
        assert!(
            plan_shell_injection("/bin/zsh", &["script.zsh".to_string()], &bundle, |_| None)
                .is_none()
        );
        assert!(
            plan_shell_injection("/bin/zsh", &["-l".to_string()], &bundle, |k| {
                (k == PAWSH_DISABLE_SHELL_INTEGRATION_ENV).then_some("1")
            })
            .is_none()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bash_plan_handles_login_non_login_spaces_and_skips_non_interactive() {
        let root = make_temp_dir("plan bash with spaces");
        let bundle = ensure_bundle_materialized(&root).expect("bundle");

        // Interactive non-login: `--rcfile <path>`, PAWSH_BASH_LOGIN removed.
        let non_login =
            plan_shell_injection("/bin/bash", &[], &bundle, |_| None).expect("bash non-login");
        assert_eq!(non_login.shell, SupportedShell::Bash);
        assert_eq!(
            non_login.args,
            vec![
                "--rcfile".to_string(),
                bundle.bash_rcfile.to_string_lossy().into_owned()
            ]
        );
        assert!(
            non_login
                .env_remove
                .contains(&"PAWSH_BASH_LOGIN".to_string())
        );

        // Interactive login (`-l` or `--login`): strips `-l`, sets PAWSH_BASH_LOGIN=1, injects `--rcfile`.
        let login = plan_shell_injection("/bin/bash", &["-l".to_string()], &bundle, |_| None)
            .expect("bash login");
        assert_eq!(
            login.args,
            vec![
                "--rcfile".to_string(),
                bundle.bash_rcfile.to_string_lossy().into_owned()
            ]
        );
        assert_eq!(
            login.env_set.get("PAWSH_BASH_LOGIN").map(String::as_str),
            Some("1")
        );

        // Combined `-il`: preserves `-i`, strips `-l`, sets PAWSH_BASH_LOGIN=1.
        let il = plan_shell_injection("/bin/bash", &["-il".to_string()], &bundle, |_| None)
            .expect("bash -il");
        assert_eq!(
            il.args,
            vec![
                "--rcfile".to_string(),
                bundle.bash_rcfile.to_string_lossy().into_owned(),
                "-i".to_string()
            ]
        );
        assert_eq!(
            il.env_set.get("PAWSH_BASH_LOGIN").map(String::as_str),
            Some("1")
        );

        // Skip `-c`, `--norc`, `--rcfile`, script file, non-shell binary.
        assert!(
            plan_shell_injection(
                "/bin/bash",
                &["-c".to_string(), "ls".to_string()],
                &bundle,
                |_| None
            )
            .is_none()
        );
        assert!(
            plan_shell_injection("/bin/bash", &["--norc".to_string()], &bundle, |_| None).is_none()
        );
        assert!(
            plan_shell_injection(
                "/bin/bash",
                &["--rcfile".to_string(), "/tmp/custom".to_string()],
                &bundle,
                |_| None
            )
            .is_none()
        );
        assert!(
            plan_shell_injection("/bin/bash", &["deploy.sh".to_string()], &bundle, |_| None)
                .is_none()
        );
        assert!(plan_shell_injection("/usr/bin/htop", &[], &bundle, |_| None).is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fish_plan_preserves_default_and_custom_xdg_data_dirs_and_skips_commands() {
        let root = make_temp_dir("plan-fish");
        let bundle = ensure_bundle_materialized(&root).expect("bundle");
        let fish_dir = bundle.fish_xdg_dir.to_string_lossy().into_owned();

        // Unset XDG_DATA_DIRS preserves `/usr/local/share:/usr/share`.
        let unset =
            plan_shell_injection("/usr/local/bin/fish", &["-l".to_string()], &bundle, |_| {
                None
            })
            .expect("fish unset xdg");
        assert_eq!(unset.shell, SupportedShell::Fish);
        assert_eq!(
            unset.env_set.get("XDG_DATA_DIRS").map(String::as_str),
            Some(format!("{fish_dir}:{DEFAULT_XDG_DATA_DIRS}").as_str())
        );

        // Custom XDG_DATA_DIRS prepends without losing existing entries or duplicating.
        let custom = plan_shell_injection("fish", &[], &bundle, |k| {
            (k == "XDG_DATA_DIRS").then_some("/opt/custom/share:/usr/share")
        })
        .expect("fish custom xdg");
        assert_eq!(
            custom.env_set.get("XDG_DATA_DIRS").map(String::as_str),
            Some(format!("{fish_dir}:/opt/custom/share:/usr/share").as_str())
        );

        // Skip `-c`, `--no-config`, script file.
        assert!(
            plan_shell_injection(
                "fish",
                &["-c".to_string(), "echo hi".to_string()],
                &bundle,
                |_| None
            )
            .is_none()
        );
        assert!(
            plan_shell_injection("fish", &["--no-config".to_string()], &bundle, |_| None).is_none()
        );
        assert!(
            plan_shell_injection("fish", &["foo.fish".to_string()], &bundle, |_| None).is_none()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pwsh_and_nu_plans_escape_paths_with_spaces_and_quotes_and_skip_explicit_commands() {
        let root = make_temp_dir("plan pwsh's dir");
        let bundle = ensure_bundle_materialized(&root).expect("bundle");

        // PowerShell interactive (with -NoLogo preserved): appends -NoExit -Command ". '<escaped>'".
        let pwsh = plan_shell_injection("pwsh.exe", &["-NoLogo".to_string()], &bundle, |_| None)
            .expect("pwsh plan");
        assert_eq!(pwsh.shell, SupportedShell::PowerShell);
        assert_eq!(pwsh.args[0], "-NoLogo");
        assert_eq!(pwsh.args[1], "-NoExit");
        assert_eq!(pwsh.args[2], "-Command");
        let expected_escaped = escape_pwsh_single_quoted(&bundle.pwsh_init.to_string_lossy());
        assert!(expected_escaped.contains("''"));
        assert_eq!(pwsh.args[3], format!(". '{expected_escaped}'"));

        // Existing -NoExit is not duplicated.
        let pwsh_noexit =
            plan_shell_injection("powershell.exe", &["-NoExit".to_string()], &bundle, |_| {
                None
            })
            .expect("pwsh with existing -NoExit");
        assert_eq!(
            pwsh_noexit
                .args
                .iter()
                .filter(|a| a.eq_ignore_ascii_case("-noexit"))
                .count(),
            1
        );

        // Skip explicit -Command / -File / -NoProfile / -NonInteractive.
        assert!(
            plan_shell_injection(
                "pwsh",
                &["-Command".to_string(), "Get-Date".to_string()],
                &bundle,
                |_| None
            )
            .is_none()
        );
        assert!(
            plan_shell_injection(
                "pwsh",
                &["-File".to_string(), "build.ps1".to_string()],
                &bundle,
                |_| None
            )
            .is_none()
        );
        assert!(
            plan_shell_injection("pwsh", &["-NoProfile".to_string()], &bundle, |_| None).is_none()
        );

        // Nushell: uses double quotes when path contains single quote, skips -c / --commands / script.
        let nu = plan_shell_injection("nu", &[], &bundle, |_| None).expect("nu plan");
        assert_eq!(nu.shell, SupportedShell::Nushell);
        assert_eq!(nu.args[0], "-e");
        assert!(nu.args[1].starts_with("source \""));
        assert!(
            plan_shell_injection("nu", &["-c".to_string(), "ls".to_string()], &bundle, |_| {
                None
            })
            .is_none()
        );
        assert!(
            plan_shell_injection("nu", &["script.nu".to_string()], &bundle, |_| None).is_none()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_rc_migration_scans_previews_and_cleanly_removes_blocks_preserving_user_lines() {
        let root = make_temp_dir("rc-migrate");
        let home = root.join("home");
        let zdot = root.join("custom_zdot");
        let xdg = root.join("xdg");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&zdot).unwrap();
        std::fs::create_dir_all(xdg.join("fish")).unwrap();

        let bashrc_path = home.join(".bashrc");
        let original_bashrc = format!(
            "export PATH=\"$HOME/bin:$PATH\"\n\n{LEGACY_BLOCK_BEGIN}\nif [[ $- == *i* ]]; then\n  printf '\\e]133;A\\a'\nfi\n{LEGACY_BLOCK_END}\n\nalias ll='ls -la'\n"
        );
        std::fs::write(&bashrc_path, &original_bashrc).unwrap();

        let zshrc_path = zdot.join(".zshrc");
        let original_zshrc = format!(
            "# My zshrc\nexport EDITOR=nvim\n\n{LEGACY_BLOCK_BEGIN}\n__pawsh_osc133_loaded=1\n{LEGACY_BLOCK_END}\n"
        );
        std::fs::write(&zshrc_path, &original_zshrc).unwrap();

        // Malformed unclosed marker in fish config must be reported and NEVER mutated.
        let fish_path = xdg.join("fish/config.fish");
        let malformed_fish = format!("set -gx EDITOR vim\n{LEGACY_BLOCK_BEGIN}\n# unclosed\n");
        std::fs::write(&fish_path, &malformed_fish).unwrap();

        let env = RcMigrationEnv {
            home_dir: Some(home),
            documents_dir: None,
            xdg_config_home: Some(xdg),
            zdotdir: Some(zdot),
            is_windows: false,
        };

        let preview = scan_legacy_rc_patches(&env);
        assert_eq!(preview.scanned_files, 3);
        assert_eq!(preview.removable_count(), 2);
        assert_eq!(preview.malformed_count(), 1);
        assert!(preview.has_removable());

        // Preview MUST NOT mutate files on disk.
        assert_eq!(
            std::fs::read_to_string(&bashrc_path).unwrap(),
            original_bashrc
        );
        assert_eq!(
            std::fs::read_to_string(&zshrc_path).unwrap(),
            original_zshrc
        );

        // Apply removal.
        let removal = remove_legacy_rc_patches(&env);
        assert_eq!(removal.removed_count(), 2);
        assert_eq!(removal.malformed_count(), 1);
        assert_eq!(removal.error_count(), 0);

        // Exact user lines preserved, Pawsh block gone!
        assert_eq!(
            std::fs::read_to_string(&bashrc_path).unwrap(),
            "export PATH=\"$HOME/bin:$PATH\"\n\nalias ll='ls -la'\n"
        );
        assert_eq!(
            std::fs::read_to_string(&zshrc_path).unwrap(),
            "# My zshrc\nexport EDITOR=nvim\n"
        );
        // Malformed file left untouched!
        assert_eq!(std::fs::read_to_string(&fish_path).unwrap(), malformed_fish);

        // Re-scan shows 0 removable left.
        let after = scan_legacy_rc_patches(&env);
        assert_eq!(after.removable_count(), 0);
        assert_eq!(after.malformed_count(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(not(target_os = "windows"))]
    fn find_executable_on_path(name: &str) -> Option<String> {
        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
        for fallback in ["/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"] {
            let candidate = Path::new(fallback).join(name);
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
        None
    }

    #[cfg(not(target_os = "windows"))]
    async fn run_real_shell_session(
        program: String,
        args: Vec<String>,
        fake_home: &Path,
        runtime_dir: &Path,
        extra_env: BTreeMap<String, String>,
        commands: &[&str],
    ) -> String {
        let mut env = extra_env;
        env.insert("HOME".to_string(), fake_home.to_string_lossy().into_owned());

        let cfg = LocalShellConfig {
            program: Some(program),
            args,
            working_dir: Some(fake_home.to_path_buf()),
            env,
        };
        let mut transport =
            LocalPtyTransport::new_with_shell_integration(SessionId::new(), cfg, true)
                .with_shell_integration_runtime_dir(runtime_dir.to_path_buf());
        let mut streams = transport
            .start(TerminalSize::new(120, 32))
            .await
            .expect("PTY start should succeed");

        let mut collected = Vec::new();
        let mut cpr_scan_offset = 0usize;
        let wait_until = |buf: &[u8], needle: &str| String::from_utf8_lossy(buf).contains(needle);

        // PowerShell (PSReadLine) emits `CSI 6 n` (DSR cursor position query) before drawing its
        // prompt and blocks waiting for the terminal emulator's `CSI row ; col R` reply.
        let reply_cpr_if_queried = |buf: &[u8], scan_from: &mut usize| -> usize {
            let mut count = 0usize;
            while let Some(rel) = buf[*scan_from..].windows(4).position(|w| w == b"\x1b[6n") {
                count += 1;
                *scan_from += rel + 4;
            }
            // Keep up to 3 trailing bytes in case `\x1b[6n` spans two read chunks.
            if buf.len() > *scan_from + 3 {
                *scan_from = buf.len() - 3;
            }
            count
        };

        // Wait for initial prompt OSC 133;A and 133;B.
        let init_deadline = tokio::time::sleep(Duration::from_secs(15));
        tokio::pin!(init_deadline);
        loop {
            if wait_until(&collected, "\x1b]133;A\x07") && wait_until(&collected, "\x1b]133;B\x07")
            {
                break;
            }
            tokio::select! {
                () = &mut init_deadline => {
                    panic!(
                        "timed out waiting for initial OSC 133 A/B; collected={:?}",
                        String::from_utf8_lossy(&collected)
                    );
                }
                chunk = streams.output_rx.recv() => {
                    if let Some(bytes) = chunk {
                        collected.extend_from_slice(&bytes);
                        for _ in 0..reply_cpr_if_queried(&collected, &mut cpr_scan_offset) {
                            let _ = transport.write(b"\x1b[1;1R").await;
                        }
                    } else {
                        break;
                    }
                }
            }
        }

        // Send commands one by one, waiting for the next prompt (`OSC 133;B`) so fast shells don't
        // stall needlessly and slower shells (e.g. `pwsh` on x86_64 CI) settle cleanly before exit.
        for cmd in commands {
            let prev_prompts = String::from_utf8_lossy(&collected)
                .matches("\x1b]133;B\x07")
                .count();
            transport
                .write(format!("{cmd}\r").as_bytes())
                .await
                .expect("PTY write should succeed");
            let step_deadline = tokio::time::sleep(Duration::from_secs(2));
            tokio::pin!(step_deadline);
            loop {
                let cur_prompts = String::from_utf8_lossy(&collected)
                    .matches("\x1b]133;B\x07")
                    .count();
                if cur_prompts > prev_prompts {
                    break;
                }
                tokio::select! {
                    () = &mut step_deadline => break,
                    chunk = streams.output_rx.recv() => {
                        if let Some(bytes) = chunk {
                            collected.extend_from_slice(&bytes);
                            for _ in 0..reply_cpr_if_queried(&collected, &mut cpr_scan_offset) {
                                let _ = transport.write(b"\x1b[1;1R").await;
                            }
                        } else {
                            break;
                        }
                    }
                }
            }
        }

        // Exit shell cleanly and drain remaining bytes.
        let _ = transport.write(b"exit\r").await;
        let exit_deadline = tokio::time::sleep(Duration::from_secs(6));
        tokio::pin!(exit_deadline);
        loop {
            tokio::select! {
                () = &mut exit_deadline => break,
                chunk = streams.output_rx.recv() => {
                    if let Some(bytes) = chunk {
                        collected.extend_from_slice(&bytes);
                        for _ in 0..reply_cpr_if_queried(&collected, &mut cpr_scan_offset) {
                            let _ = transport.write(b"\x1b[1;1R").await;
                        }
                    } else {
                        break;
                    }
                }
            }
        }

        let _ = transport.close().await;
        String::from_utf8_lossy(&collected).into_owned()
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn real_zsh_auto_injection_emits_osc133_osc7_osc1337_and_never_modifies_zshrc() {
        let Some(zsh_path) = find_executable_on_path("zsh") else {
            return;
        };

        let root = make_temp_dir("real-zsh");
        let fake_home = root.join("home");
        let runtime_dir = root.join("runtime");
        let unicode_sub = fake_home.join("my dir 中文");
        std::fs::create_dir_all(&unicode_sub).unwrap();

        let zshrc_path = fake_home.join(".zshrc");
        let zshrc_content = "export PAWSH_TEST_ZSHRC_MARKER=from_user_zshrc\nPS1='USER_ZSH> '\n";
        std::fs::write(&zshrc_path, zshrc_content).unwrap();
        let before_bytes = std::fs::read(&zshrc_path).unwrap();
        let before_mtime = std::fs::metadata(&zshrc_path).unwrap().modified().unwrap();

        let mut env = BTreeMap::new();
        // Ensure ambient host ZDOTDIR never leaks into this isolated test.
        env.insert("ZDOTDIR".to_string(), String::new());
        let out = run_real_shell_session(
            zsh_path.clone(),
            vec!["-l".to_string()],
            &fake_home,
            &runtime_dir,
            env,
            &[
                "echo \"MARKER:$PAWSH_TEST_ZSHRC_MARKER:INTEG:$PAWSH_SHELL_INTEGRATION:ZDOT:${ZDOTDIR:-UNSET}\"",
                "echo hello",
                "false",
                "echo \"SAVED_EC:$?\"",
                "cd 'my dir 中文'",
            ],
        )
        .await;

        // Assert user .zshrc was sourced, ZDOTDIR restored to unset, AND .zshrc untouched!
        assert!(
            out.contains("MARKER:from_user_zshrc:INTEG:1:ZDOT:UNSET"),
            "expected user .zshrc marker, PAWSH_SHELL_INTEGRATION=1, and restored unset ZDOTDIR in output:\n{out:?}"
        );
        assert_eq!(std::fs::read(&zshrc_path).unwrap(), before_bytes);
        assert_eq!(
            std::fs::metadata(&zshrc_path).unwrap().modified().unwrap(),
            before_mtime
        );

        // Assert OSC 133 A, B, C, D;0, D;1, OSC 7 (URL-encoded spaces + Unicode), OSC 1337, and $? preservation!
        assert!(out.contains("\x1b]133;A\x07"), "missing 133;A in:\n{out:?}");
        assert!(out.contains("\x1b]133;B\x07"), "missing 133;B in:\n{out:?}");
        assert!(out.contains("\x1b]133;C\x07"), "missing 133;C in:\n{out:?}");
        assert!(
            out.contains("\x1b]133;D;0\x07"),
            "missing 133;D;0 in:\n{out:?}"
        );
        assert!(
            out.contains("\x1b]133;D;1\x07"),
            "missing 133;D;1 in:\n{out:?}"
        );
        assert!(
            out.contains("SAVED_EC:1"),
            "expected $? to remain 1 after `false` in:\n{out:?}"
        );
        assert!(
            out.contains("\x1b]7;file://") && out.contains("my%20dir%20%E4%B8%AD%E6%96%87\x07"),
            "expected URL-encoded OSC 7 with spaces and Unicode in:\n{out:?}"
        );
        assert!(
            out.contains("\x1b]1337;SetUserVar=pawsh_shell=enNo\x07"),
            "expected OSC 1337 pawsh_shell=zsh in:\n{out:?}"
        );

        // Also verify custom user ZDOTDIR is preserved & restored cleanly!
        let custom_zdot = root.join("custom zdot dir");
        std::fs::create_dir_all(&custom_zdot).unwrap();
        let custom_zshrc = custom_zdot.join(".zshrc");
        std::fs::write(
            &custom_zshrc,
            "export PAWSH_CUSTOM_ZDOT_OK=yes\nPS1='CUSTOM_ZDOT> '\n",
        )
        .unwrap();
        let custom_before = std::fs::read(&custom_zshrc).unwrap();

        let mut custom_env = BTreeMap::new();
        custom_env.insert(
            "ZDOTDIR".to_string(),
            custom_zdot.to_string_lossy().into_owned(),
        );
        let custom_out = run_real_shell_session(
            zsh_path,
            vec!["-l".to_string()],
            &fake_home,
            &runtime_dir,
            custom_env,
            &["echo \"CUSTOM:$PAWSH_CUSTOM_ZDOT_OK:RESTORED:$ZDOTDIR\""],
        )
        .await;
        assert!(
            custom_out.contains(&format!("CUSTOM:yes:RESTORED:{}", custom_zdot.display())),
            "expected custom ZDOTDIR sourced and restored in:\n{custom_out:?}"
        );
        assert_eq!(std::fs::read(&custom_zshrc).unwrap(), custom_before);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn real_bash_auto_injection_emits_osc133_osc7_osc1337_and_never_modifies_bashrc() {
        let Some(bash_path) = find_executable_on_path("bash") else {
            return;
        };

        let root = make_temp_dir("real-bash");
        let fake_home = root.join("home");
        let runtime_dir = root.join("runtime");
        let unicode_sub = fake_home.join("my dir 中文");
        std::fs::create_dir_all(&unicode_sub).unwrap();

        let bashrc_path = fake_home.join(".bashrc");
        let bashrc_content = "export PAWSH_TEST_BASHRC_MARKER=from_user_bashrc\n\
USER_PC_COUNT=0\n\
user_pc() { USER_PC_COUNT=$((USER_PC_COUNT + 1)); }\n\
PROMPT_COMMAND=\"user_pc\"\n\
PS1='USER_BASH> '\n";
        std::fs::write(&bashrc_path, bashrc_content).unwrap();
        let before_bytes = std::fs::read(&bashrc_path).unwrap();
        let before_mtime = std::fs::metadata(&bashrc_path).unwrap().modified().unwrap();

        let out = run_real_shell_session(
            bash_path,
            Vec::new(),
            &fake_home,
            &runtime_dir,
            BTreeMap::new(),
            &[
                "echo \"MARKER:$PAWSH_TEST_BASHRC_MARKER:INTEG:$PAWSH_SHELL_INTEGRATION:PC:$USER_PC_COUNT\"",
                "echo hello",
                "false",
                "echo \"SAVED_EC:$?\"",
                "cd 'my dir 中文'",
            ],
        )
        .await;

        // Assert user .bashrc was sourced, user PROMPT_COMMAND ran, AND .bashrc untouched!
        assert!(
            out.contains("MARKER:from_user_bashrc:INTEG:1:PC:"),
            "expected user .bashrc marker and PAWSH_SHELL_INTEGRATION=1 in output:\n{out:?}"
        );
        assert!(
            !out.contains(":PC:0"),
            "expected user PROMPT_COMMAND to be preserved and executed in:\n{out:?}"
        );
        assert_eq!(std::fs::read(&bashrc_path).unwrap(), before_bytes);
        assert_eq!(
            std::fs::metadata(&bashrc_path).unwrap().modified().unwrap(),
            before_mtime
        );

        // Assert OSC 133 A, B, C, D;0, D;1, OSC 7 (URL-encoded spaces + Unicode), OSC 1337, and $? preservation!
        assert!(out.contains("\x1b]133;A\x07"), "missing 133;A in:\n{out:?}");
        assert!(out.contains("\x1b]133;B\x07"), "missing 133;B in:\n{out:?}");
        assert!(out.contains("\x1b]133;C\x07"), "missing 133;C in:\n{out:?}");
        assert!(
            out.contains("\x1b]133;D;0\x07"),
            "missing 133;D;0 in:\n{out:?}"
        );
        assert!(
            out.contains("\x1b]133;D;1\x07"),
            "missing 133;D;1 in:\n{out:?}"
        );
        assert!(
            out.contains("SAVED_EC:1"),
            "expected $? to remain 1 after `false` in:\n{out:?}"
        );
        assert!(
            out.contains("\x1b]7;file://") && out.contains("my%20dir%20%E4%B8%AD%E6%96%87\x07"),
            "expected URL-encoded OSC 7 with spaces and Unicode in:\n{out:?}"
        );
        assert!(
            out.contains("\x1b]1337;SetUserVar=pawsh_shell=YmFzaA==\x07"),
            "expected OSC 1337 pawsh_shell=bash in:\n{out:?}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn real_fish_auto_injection_if_installed() {
        let Some(fish_path) = find_executable_on_path("fish") else {
            return;
        };

        let root = make_temp_dir("real-fish");
        let fake_home = root.join("home");
        let runtime_dir = root.join("runtime");
        let fish_cfg_dir = fake_home.join(".config/fish");
        std::fs::create_dir_all(&fish_cfg_dir).unwrap();

        let fish_cfg_path = fish_cfg_dir.join("config.fish");
        let fish_cfg_content = "set -gx PAWSH_TEST_FISH_MARKER from_user_fish\n";
        std::fs::write(&fish_cfg_path, fish_cfg_content).unwrap();
        let before_bytes = std::fs::read(&fish_cfg_path).unwrap();
        let before_mtime = std::fs::metadata(&fish_cfg_path)
            .unwrap()
            .modified()
            .unwrap();

        let out = run_real_shell_session(
            fish_path,
            Vec::new(),
            &fake_home,
            &runtime_dir,
            BTreeMap::new(),
            &[
                "echo MARKER:$PAWSH_TEST_FISH_MARKER:INTEG:$PAWSH_SHELL_INTEGRATION",
                "echo hello",
                "false",
            ],
        )
        .await;

        assert!(out.contains("MARKER:from_user_fish:INTEG:1"));
        assert_eq!(std::fs::read(&fish_cfg_path).unwrap(), before_bytes);
        assert_eq!(
            std::fs::metadata(&fish_cfg_path)
                .unwrap()
                .modified()
                .unwrap(),
            before_mtime
        );
        assert!(out.contains("\x1b]133;A\x07"));
        assert!(out.contains("\x1b]133;B\x07"));
        assert!(out.contains("\x1b]133;C\x07"));
        assert!(out.contains("\x1b]133;D;0\x07"));
        assert!(out.contains("\x1b]133;D;1\x07"));
        assert!(out.contains("\x1b]7;file://"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn real_pwsh_auto_injection_if_installed() {
        let Some(pwsh_path) = find_executable_on_path("pwsh") else {
            return;
        };

        let root = make_temp_dir("real-pwsh");
        let fake_home = root.join("home");
        let runtime_dir = root.join("runtime");
        std::fs::create_dir_all(&fake_home).unwrap();

        let out = run_real_shell_session(
            pwsh_path,
            vec!["-NoLogo".to_string()],
            &fake_home,
            &runtime_dir,
            BTreeMap::new(),
            &["Write-Output hello", "cmd_nonexistent_pawsh_test"],
        )
        .await;

        assert!(out.contains("\x1b]133;A\x07"));
        assert!(out.contains("\x1b]133;B\x07"));
        assert!(out.contains("\x1b]133;D;0\x07"));
        assert!(out.contains("\x1b]7;file://"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_rc_migration_preserves_bom_crlf_symlinks_and_removes_multiple_blocks() {
        let root = make_temp_dir("rc-migrate-edge");
        let home = root.join("home");
        let docs = root.join("docs");
        let dotfiles = root.join("dotfiles");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(docs.join("PowerShell")).unwrap();
        std::fs::create_dir_all(&dotfiles).unwrap();

        // PowerShell profile with UTF-8 BOM and CRLF line endings.
        let ps_profile = docs.join("PowerShell/Microsoft.PowerShell_profile.ps1");
        let ps_raw = format!(
            "\u{feff}Set-Alias ll Get-ChildItem\r\n\r\n{LEGACY_BLOCK_BEGIN}\r\n$global:__pawshOsc133Loaded = $true\r\n{LEGACY_BLOCK_END}\r\n\r\nWrite-Host 'Ready'\r\n"
        );
        std::fs::write(&ps_profile, &ps_raw).unwrap();

        // Bashrc with TWO legacy Pawsh blocks (e.g. from repeated manual paste).
        let bash_target = dotfiles.join("bashrc");
        let bash_raw = format!(
            "export FOO=1\n\n{LEGACY_BLOCK_BEGIN}\nblock1=1\n{LEGACY_BLOCK_END}\n\nexport BAR=2\n\n{LEGACY_BLOCK_BEGIN}\nblock2=2\n{LEGACY_BLOCK_END}\n"
        );
        std::fs::write(&bash_target, &bash_raw).unwrap();

        let bashrc_path = home.join(".bashrc");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&bash_target, &bashrc_path).unwrap();
        #[cfg(not(unix))]
        std::fs::copy(&bash_target, &bashrc_path).unwrap();

        let env = RcMigrationEnv {
            home_dir: Some(home),
            documents_dir: Some(docs),
            xdg_config_home: None,
            zdotdir: None,
            is_windows: true,
        };

        let removal = remove_legacy_rc_patches(&env);
        assert_eq!(removal.removed_count(), 2);
        assert_eq!(removal.error_count(), 0);

        // BOM and CRLF preserved for PowerShell!
        assert_eq!(
            std::fs::read_to_string(&ps_profile).unwrap(),
            "\u{feff}Set-Alias ll Get-ChildItem\r\n\r\nWrite-Host 'Ready'\r\n"
        );

        // Both blocks removed from bashrc AND symlink preserved on Unix!
        #[cfg(unix)]
        let migrated_bashrc = &bash_target;
        #[cfg(not(unix))]
        let migrated_bashrc = &bashrc_path;
        assert_eq!(
            std::fs::read_to_string(migrated_bashrc).unwrap(),
            "export FOO=1\n\nexport BAR=2\n"
        );
        #[cfg(unix)]
        assert!(
            std::fs::symlink_metadata(&bashrc_path)
                .unwrap()
                .file_type()
                .is_symlink()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn real_bash_login_and_terminal_engine_parse_blocks_cwd_and_user_vars() {
        let Some(bash_path) = find_executable_on_path("bash") else {
            return;
        };

        let root = make_temp_dir("real-bash-login");
        let fake_home = root.join("home");
        let runtime_dir = root.join("runtime");
        std::fs::create_dir_all(&fake_home).unwrap();

        // Write a .bash_profile containing both a user marker AND a legacy v1.8 Pawsh block
        // to prove legacy blocks are suppressed without duplicate emission and never edited!
        let bp_path = fake_home.join(".bash_profile");
        let bp_content = format!(
            "export PAWSH_LOGIN_PROFILE_OK=1\n\
PS1='LOGIN_BASH> '\n\
{LEGACY_BLOCK_BEGIN}\n\
if [[ $- == *i* && -z \"${{__pawsh_osc133_loaded:-}}\" ]]; then\n\
  export PAWSH_LEGACY_SHOULD_NOT_RUN=1\n\
fi\n\
{LEGACY_BLOCK_END}\n"
        );
        std::fs::write(&bp_path, &bp_content).unwrap();
        let before_bytes = std::fs::read(&bp_path).unwrap();

        let out = run_real_shell_session(
            bash_path,
            vec!["-l".to_string()],
            &fake_home,
            &runtime_dir,
            BTreeMap::new(),
            &[
                "echo \"LOGIN:$PAWSH_LOGIN_PROFILE_OK:LEGACY:${PAWSH_LEGACY_SHOULD_NOT_RUN:-0}\"",
                "pawsh_set_user_var my_key 'hello world'",
                "echo ok_cmd",
                "false",
            ],
        )
        .await;

        assert!(
            out.contains("LOGIN:1:LEGACY:0"),
            "expected .bash_profile sourced and legacy v1.8 block suppressed in:\n{out:?}"
        );
        assert!(
            out.contains("\x1b]1337;SetUserVar=my_key=aGVsbG8gd29ybGQ=\x07"),
            "expected pawsh_set_user_var base64 output in:\n{out:?}"
        );
        assert_eq!(std::fs::read(&bp_path).unwrap(), before_bytes);

        // Feed raw PTY output into TerminalEngine and verify OSC 133 blocks + OSC 7 CWD parse!
        let mut engine = crate::TerminalEngine::new(TerminalSize::new(120, 32), 2_000);
        engine.process_bytes(out.as_bytes());
        assert!(engine.has_osc133(), "TerminalEngine must detect OSC 133");
        assert!(
            engine.cwd().is_some_and(|cwd| cwd.ends_with("home")),
            "TerminalEngine CWD should be populated from OSC 7, got {:?}",
            engine.cwd()
        );
        let exit_codes: Vec<i32> = engine
            .command_blocks()
            .iter()
            .filter_map(|b| match b.state {
                pawsh_core::CommandBlockState::Finished { exit_code } => exit_code,
                _ => None,
            })
            .collect();
        assert!(
            exit_codes.contains(&0) && exit_codes.contains(&1),
            "expected finished blocks with exit codes 0 and 1, got {exit_codes:?}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(not(target_os = "windows"))]
    #[tokio::test]
    async fn disabled_and_manual_modes_never_inject_shell_integration() {
        let Some(bash_path) = find_executable_on_path("bash") else {
            return;
        };

        let root = make_temp_dir("no-inject");
        let fake_home = root.join("home");
        let runtime_dir = root.join("runtime");
        std::fs::create_dir_all(&fake_home).unwrap();
        std::fs::write(fake_home.join(".bashrc"), "PS1='PLAIN> '\n").unwrap();

        // Case 1: shell_integration_auto = false (Manual / Off mode).
        let mut env1 = BTreeMap::new();
        env1.insert("HOME".to_string(), fake_home.to_string_lossy().into_owned());
        let cfg1 = LocalShellConfig {
            program: Some(bash_path.clone()),
            args: vec![
                "-c".to_string(),
                "echo \"GUARD:${PAWSH_SHELL_INTEGRATION:-UNSET}\"".to_string(),
            ],
            working_dir: Some(fake_home.clone()),
            env: env1,
        };
        let mut t1 = LocalPtyTransport::new_with_shell_integration(SessionId::new(), cfg1, false)
            .with_shell_integration_runtime_dir(runtime_dir.clone());
        let mut s1 = t1.start(TerminalSize::new(80, 24)).await.expect("start t1");
        let mut buf1 = Vec::new();
        while let Ok(Some(bytes)) =
            tokio::time::timeout(Duration::from_secs(4), s1.output_rx.recv()).await
        {
            buf1.extend_from_slice(&bytes);
        }
        let text1 = String::from_utf8_lossy(&buf1);
        assert!(text1.contains("GUARD:UNSET"), "got: {text1:?}");
        assert!(!text1.contains("\x1b]133;A\x07"));
        let _ = t1.close().await;

        // Case 2: PAWSH_DISABLE_SHELL_INTEGRATION=1 (as set by `pawsh -e`) skips injection
        // even when shell_integration_auto = true, and strips the internal marker var!
        let mut env2 = BTreeMap::new();
        env2.insert("HOME".to_string(), fake_home.to_string_lossy().into_owned());
        env2.insert(
            PAWSH_DISABLE_SHELL_INTEGRATION_ENV.to_string(),
            "1".to_string(),
        );
        let cfg2 = LocalShellConfig {
            program: Some(bash_path),
            args: Vec::new(),
            working_dir: Some(fake_home),
            env: env2,
        };
        let mut t2 = LocalPtyTransport::new_with_shell_integration(SessionId::new(), cfg2, true)
            .with_shell_integration_runtime_dir(runtime_dir);
        let mut s2 = t2.start(TerminalSize::new(80, 24)).await.expect("start t2");
        t2.write(b"echo \"INTEG:${PAWSH_SHELL_INTEGRATION:-UNSET}:DIS:${PAWSH_DISABLE_SHELL_INTEGRATION:-STRIPPED}\"\nexit\n")
            .await
            .expect("write t2");
        let mut buf2 = Vec::new();
        let deadline = tokio::time::sleep(Duration::from_secs(4));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                () = &mut deadline => break,
                chunk = s2.output_rx.recv() => {
                    if let Some(bytes) = chunk {
                        buf2.extend_from_slice(&bytes);
                    } else {
                        break;
                    }
                }
            }
        }
        let text2 = String::from_utf8_lossy(&buf2);
        assert!(
            text2.contains("INTEG:UNSET:DIS:STRIPPED"),
            "expected no injection and stripped marker env var, got: {text2:?}"
        );
        assert!(!text2.contains("\x1b]133;A\x07"));
        let _ = t2.close().await;

        let _ = std::fs::remove_dir_all(&root);
    }
}
