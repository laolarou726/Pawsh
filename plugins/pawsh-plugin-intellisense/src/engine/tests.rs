//! Unit tests for the v2 IntelliSense engine, ranking, isolation, and dynamic providers.

use super::ranking::MAX_SECONDARY_HISTORY_ITEMS;
use super::*;
use crate::env::{builtins_for_dialect, parse_remote_env_probe_output};
use crate::types::{EnvVarEntry, PathExecutable};
use crate::types::{LinuxDistro, ProbeState, ShellDialect, TargetOs};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::Duration;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("pawsh_engine_v2_{tag}_{ts}_{n}"));
        fs::create_dir_all(&dir).expect("create temp test dir");
        Self(dir)
    }

    fn str_path(&self) -> &str {
        self.0.to_str().expect("utf8 temp dir")
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn make_env(
    os: TargetOs,
    distro: LinuxDistro,
    shell: ShellDialect,
    bins: &[&str],
) -> SessionEnvSnapshot {
    let ci = os.is_case_insensitive_commands();
    let mut avail = HashSet::new();
    let mut execs = Vec::new();
    for &b in bins {
        let key = if ci {
            b.to_ascii_lowercase()
        } else {
            b.to_string()
        };
        avail.insert(key);
        execs.push(PathExecutable {
            name: Arc::from(b),
            full_path: Some(Arc::from(format!("/usr/bin/{b}").as_str())),
        });
    }
    SessionEnvSnapshot {
        os,
        distro,
        shell,
        is_local: true,
        is_remote_or_wsl: false,
        probe_state: ProbeState::Ready,
        has_probed_path: !bins.is_empty(),
        available_commands: Arc::new(avail),
        executables: Arc::from(execs),
        builtins: builtins_for_dialect(shell),
        env_vars: Arc::from([
            EnvVarEntry {
                name: Arc::from("HOME"),
                preview: Some(Arc::from("/home/alice")),
            },
            EnvVarEntry {
                name: Arc::from("HOSTNAME"),
                preview: Some(Arc::from("archbox")),
            },
            EnvVarEntry {
                name: Arc::from("API_TOKEN"),
                preview: None,
            },
        ]),
        revision: 1,
    }
}

#[test]
fn cd_space_always_ranks_live_cwd_folders_and_symlinks_ahead_of_heavy_history() {
    let temp = TempDirGuard::new("cd_live");
    fs::create_dir_all(temp.0.join("alpha_folder")).expect("mkdir alpha");
    fs::create_dir_all(temp.0.join("src")).expect("mkdir src");
    fs::write(temp.0.join("README.md"), b"readme").expect("write readme");

    // Optional symlink-to-directory when OS permits symlink creation.
    let target_dir = temp.0.join("real_target");
    fs::create_dir_all(&target_dir).expect("mkdir target");
    let link_path = temp.0.join("linked_dir");
    #[cfg(unix)]
    let symlink_created = std::os::unix::fs::symlink(&target_dir, &link_path).is_ok();
    #[cfg(windows)]
    let symlink_created = std::os::windows::fs::symlink_dir(&target_dir, &link_path).is_ok();

    let store = Arc::new(RwLock::new(HistoryStore::default()));
    {
        let mut g = store.write();
        for _ in 0..20 {
            g.record("cd /var/log/old-history-1");
            g.record("cd /opt/stale-project-2");
            g.record("cd /srv/archived-app-3");
            g.record("cd /tmp/old-build-4");
        }
    }
    let engine = IntelliSenseEngine::new(store);
    let env = make_env(
        TargetOs::Linux,
        LinuxDistro::Arch,
        ShellDialect::Posix,
        &["git", "pacman"],
    );
    let cfg = IntelliSenseConfig::default();

    let res = engine.complete_sync_v2("cd ", None, Some(temp.str_path()), &env, &cfg, false);
    assert!(
        !res.items.is_empty(),
        "cd <space> must suggest live directories"
    );
    // Live directories MUST sit at the top, strictly ahead of every history item!
    assert_eq!(res.items[0].kind, CompletionKind::Directory);
    assert_eq!(res.items[1].kind, CompletionKind::Directory);
    assert!(
        res.items
            .iter()
            .any(|i| i.label == "src/" && i.kind == CompletionKind::Directory)
    );
    assert!(
        res.items
            .iter()
            .any(|i| i.label == "alpha_folder/" && i.kind == CompletionKind::Directory)
    );
    assert!(
        !res.items.iter().any(|i| i.label == "README.md"),
        "cd must be dirs_only"
    );
    if symlink_created {
        assert!(
            res.items
                .iter()
                .any(|i| i.label == "linked_dir/" && i.kind == CompletionKind::Directory)
        );
    }

    // Every live Directory must strictly outscore every History item.
    let min_dir_score = res
        .items
        .iter()
        .filter(|i| i.kind == CompletionKind::Directory)
        .map(|i| i.score)
        .min()
        .expect("at least one dir");
    for hist in res
        .items
        .iter()
        .filter(|i| i.kind == CompletionKind::History)
    {
        assert!(
            min_dir_score > hist.score,
            "live dir score ({min_dir_score}) must beat history ({})",
            hist.score
        );
    }
    assert!(
        res.items
            .iter()
            .filter(|i| i.kind == CompletionKind::History)
            .count()
            <= MAX_SECONDARY_HISTORY_ITEMS
    );

    // Signature header includes `cd` syntax + CWD context label.
    let sig = res.signature.expect("cd signature header");
    assert_eq!(sig.command_path, "cd");
    assert!(sig.context_label.is_some());
}

#[test]
fn arch_debian_macos_windows_and_remote_ssh_environments_are_strictly_isolated() {
    let store = Arc::new(RwLock::new(HistoryStore::default()));
    {
        let mut g = store.write();
        g.record_with_dialect("apt install neovim", Some(ShellDialect::Posix));
        g.record_with_dialect("pacman -Syu", Some(ShellDialect::Posix));
        g.record_with_dialect("winget install ripgrep", Some(ShellDialect::PowerShell));
        g.record_with_dialect("brew install fd", Some(ShellDialect::Posix));
        g.record_with_dialect("git status", Some(ShellDialect::Posix));
    }
    let engine = IntelliSenseEngine::new(store);
    let cfg = IntelliSenseConfig::default();

    // 1. Arch Linux: `ap` NEVER suggests `apt`/`apt-get`/`dpkg` (specs OR history!); `pac` suggests `pacman`.
    let arch = make_env(
        TargetOs::Linux,
        LinuxDistro::Arch,
        ShellDialect::Posix,
        &["pacman", "git", "rg", "systemctl", "custom-arch-tool"],
    );
    let arch_ap = engine.complete_sync_v2("ap", None, None, &arch, &cfg, false);
    assert!(
        !arch_ap
            .items
            .iter()
            .any(|i| i.label.starts_with("apt") || i.label.starts_with("dpkg")),
        "Arch must never suggest apt/dpkg: {:?}",
        arch_ap.items
    );
    let arch_pac = engine.complete_sync_v2("pac", None, None, &arch, &cfg, false);
    assert!(
        arch_pac
            .items
            .iter()
            .any(|i| i.label == "pacman" && i.kind == CompletionKind::Command)
    );
    let arch_pac_space = engine.complete_sync_v2("pacman ", None, None, &arch, &cfg, false);
    assert!(
        arch_pac_space
            .items
            .iter()
            .any(|i| i.kind == CompletionKind::Flag && i.insert_text.starts_with("-S"))
    );
    // Installed `$PATH` binary without static spec (`custom-arch-tool`) appears too!
    let arch_custom = engine.complete_sync_v2("custom-a", None, None, &arch, &cfg, false);
    assert!(
        arch_custom
            .items
            .iter()
            .any(|i| i.label == "custom-arch-tool" && i.source_tag.as_deref() == Some("PATH"))
    );

    // 2. Debian/Ubuntu: `ap` suggests `apt` + subcommands, `pac` NEVER suggests `pacman`.
    let ubuntu = make_env(
        TargetOs::Linux,
        LinuxDistro::Ubuntu,
        ShellDialect::Posix,
        &["apt", "apt-get", "dpkg", "git"],
    );
    let ub_ap = engine.complete_sync_v2("ap", None, None, &ubuntu, &cfg, false);
    assert!(ub_ap.items.iter().any(|i| i.label == "apt"));
    let ub_apt_space = engine.complete_sync_v2("apt ", None, None, &ubuntu, &cfg, false);
    assert!(
        ub_apt_space
            .items
            .iter()
            .any(|i| i.label == "install" && i.kind == CompletionKind::Subcommand)
    );
    let ub_pac = engine.complete_sync_v2("pac", None, None, &ubuntu, &cfg, false);
    assert!(!ub_pac.items.iter().any(|i| i.label.starts_with("pacman")));

    // 3. Windows PowerShell: no `apt`/`pacman`/`brew`; `Set-Location`/`winget` work; `cd .\src` preserves backslashes!
    let win_temp = TempDirGuard::new("win_ps");
    fs::create_dir_all(win_temp.0.join("src").join("nested")).expect("mkdir src/nested");
    let win = make_env(
        TargetOs::Windows,
        LinuxDistro::Unknown,
        ShellDialect::PowerShell,
        &["winget", "git", "wsl"],
    );
    assert!(
        !engine
            .complete_sync_v2("ap", None, None, &win, &cfg, false)
            .items
            .iter()
            .any(|i| i.label.starts_with("apt"))
    );
    assert!(
        engine
            .complete_sync_v2("wing", None, None, &win, &cfg, false)
            .items
            .iter()
            .any(|i| i.label == "winget")
    );
    assert!(
        engine
            .complete_sync_v2("Set-Lo", None, None, &win, &cfg, false)
            .items
            .iter()
            .any(|i| i.label == "Set-Location" && i.kind == CompletionKind::Builtin)
    );
    let win_cd = engine.complete_sync_v2(
        r"cd .\sr",
        None,
        Some(win_temp.str_path()),
        &win,
        &cfg,
        false,
    );
    assert!(
        win_cd
            .items
            .iter()
            .any(|i| i.kind == CompletionKind::Directory && i.insert_text == r".\src\"),
        "Windows PowerShell backslash path failed: {:?}",
        win_cd.items
    );

    // 4. macOS: `brew` works; `apt`/`pacman`/`winget`/`systemctl` do NOT!
    let macos = make_env(
        TargetOs::MacOs,
        LinuxDistro::Unknown,
        ShellDialect::Posix,
        &["brew", "open", "git"],
    );
    assert!(
        engine
            .complete_sync_v2("br", None, None, &macos, &cfg, false)
            .items
            .iter()
            .any(|i| i.label == "brew")
    );
    for forbidden in ["ap", "pac", "wing", "systemc"] {
        let items = engine.complete_sync_v2(forbidden, None, None, &macos, &cfg, false);
        assert!(
            !items
                .items
                .iter()
                .any(|i| { matches!(i.label.as_str(), "apt" | "pacman" | "winget" | "systemctl") }),
            "macOS leaked forbidden tool on {forbidden}: {:?}",
            items.items
        );
    }

    // 5. Remote SSH Arch session from Windows host: NEVER leaks local Windows history (`winget`)!
    let sid = SessionId::new();
    let remote_arch = parse_remote_env_probe_output(
        "Linux\nID=arch\n__PAWSH_SHELL__=/bin/zsh\n__PAWSH_HOME__=/home/ops\n__PAWSH_BINS__\npacman\ngit\n",
        0,
    );
    engine.remote().seed_dir_entries(
        sid,
        "/srv/app",
        vec![pawsh_ssh::RemoteCompletionEntry {
            name: "releases".to_string(),
            full_path: "/srv/app/releases".to_string(),
            is_dir: true,
            is_symlink: false,
            is_hidden: false,
            size: 0,
            permissions: 0o755,
        }],
        Duration::from_secs(8),
    );
    engine.remote().seed_remote_git_refs(
        sid,
        "/srv/app",
        vec![crate::remote::RemoteGitRef {
            name: "release/v2".to_string(),
            is_tag: false,
            is_head: true,
        }],
    );
    let rem_wing = engine.complete_sync_v2(
        "wing",
        Some(sid),
        Some("/srv/app"),
        &remote_arch,
        &cfg,
        false,
    );
    assert!(
        rem_wing.items.is_empty(),
        "remote SSH must never leak local Windows history/tools: {:?}",
        rem_wing.items
    );
    let rem_pac = engine.complete_sync_v2(
        "pac",
        Some(sid),
        Some("/srv/app"),
        &remote_arch,
        &cfg,
        false,
    );
    assert!(rem_pac.items.iter().any(|i| i.label == "pacman"));
    let rem_cd = engine.complete_sync_v2(
        "cd ",
        Some(sid),
        Some("/srv/app"),
        &remote_arch,
        &cfg,
        false,
    );
    assert!(
        rem_cd
            .items
            .iter()
            .any(|i| i.label == "releases/" && i.kind == CompletionKind::Directory)
    );
    let rem_git = engine.complete_sync_v2(
        "git checkout ",
        Some(sid),
        Some("/srv/app"),
        &remote_arch,
        &cfg,
        false,
    );
    assert!(
        rem_git
            .items
            .iter()
            .any(|i| i.label == "release/v2" && i.kind == CompletionKind::GitRef)
    );
}

#[test]
fn flags_parameters_arguments_and_dynamic_live_providers_work_end_to_end() {
    let temp = TempDirGuard::new("flags_live");
    // Build synthetic git repo, Cargo.toml, package.json, Makefile, and files!
    fs::create_dir_all(temp.0.join(".git/refs/heads")).expect("mkdir git heads");
    fs::create_dir_all(temp.0.join(".git/refs/tags")).expect("mkdir git tags");
    fs::write(temp.0.join(".git/HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
    fs::write(temp.0.join(".git/refs/heads/main"), "1111\n").expect("write main");
    fs::write(temp.0.join(".git/refs/heads/feature-auth"), "2222\n").expect("write feat");
    fs::write(temp.0.join(".git/refs/tags/v1.0.0"), "3333\n").expect("write tag");
    fs::write(
        temp.0.join("Cargo.toml"),
        "[package]\nname = \"demo\"\n[[bin]]\nname = \"demo-cli\"\n",
    )
    .expect("write Cargo.toml");
    fs::write(
        temp.0.join("package.json"),
        r#"{"scripts":{"dev":"vite","test":"vitest"}}"#,
    )
    .expect("write package.json");
    fs::write(
        temp.0.join("Makefile"),
        "build:\n\tcargo build\ndeploy:\n\techo ok\n",
    )
    .expect("write Makefile");
    fs::write(temp.0.join("archive.tar.gz"), b"tar").expect("write archive");
    fs::write(temp.0.join("notes.txt"), b"txt").expect("write notes");

    let engine = IntelliSenseEngine::default();
    let env = make_env(
        TargetOs::Linux,
        LinuxDistro::Arch,
        ShellDialect::Posix,
        &[
            "git", "rm", "kubectl", "tar", "cargo", "npm", "make", "echo",
        ],
    );
    let cfg = IntelliSenseConfig::default();

    // 1. `git commit ` proactively shows common flags (`-m, --message`, `--amend`, `-a`) + signature.
    let commit_space = engine.complete_sync_v2(
        "git commit ",
        None,
        Some(temp.str_path()),
        &env,
        &cfg,
        false,
    );
    assert!(
        commit_space
            .items
            .iter()
            .any(|i| i.kind == CompletionKind::Flag && i.label.contains("--message"))
    );
    assert!(
        commit_space
            .items
            .iter()
            .any(|i| i.kind == CompletionKind::Flag && i.label.contains("--amend"))
    );
    assert!(commit_space.signature.is_some());

    // 2. `git commit -m ` returns `is_signature_only() == true` with ActiveParamHint!
    let commit_m = engine.complete_sync_v2(
        "git commit -m ",
        None,
        Some(temp.str_path()),
        &env,
        &cfg,
        false,
    );
    assert!(
        commit_m.is_signature_only(),
        "expected signature-only pill: {commit_m:?}"
    );
    let param = commit_m
        .signature
        .as_ref()
        .and_then(|s| s.active_param.as_ref())
        .expect("active_param for -m");
    assert!(
        param
            .flag_label
            .as_deref()
            .is_some_and(|l| l.contains("-m"))
    );

    // 3. `git checkout ` shows live git branches/tags + common `-b` flag.
    let checkout_space = engine.complete_sync_v2(
        "git checkout ",
        None,
        Some(temp.str_path()),
        &env,
        &cfg,
        false,
    );
    assert!(
        checkout_space
            .items
            .iter()
            .any(|i| i.label == "main" && i.kind == CompletionKind::GitRef)
    );
    assert!(
        checkout_space
            .items
            .iter()
            .any(|i| i.label == "feature-auth" && i.kind == CompletionKind::GitRef)
    );
    assert!(
        checkout_space
            .items
            .iter()
            .any(|i| i.kind == CompletionKind::Flag && i.insert_text == "-b")
    );

    // 4. `git checkout -b ` shows freeform param hint pill (NEVER file paths!).
    let checkout_b = engine.complete_sync_v2(
        "git checkout -b ",
        None,
        Some(temp.str_path()),
        &env,
        &cfg,
        false,
    );
    assert!(checkout_b.is_signature_only());
    assert!(!checkout_b.items.iter().any(|i| i.kind.is_path()));

    // 5. `rm -f ` recognizes `-f` is boolean and suggests files/dirs!
    let rm_f = engine.complete_sync_v2("rm -f ", None, Some(temp.str_path()), &env, &cfg, false);
    assert!(
        rm_f.items
            .iter()
            .any(|i| i.label == "notes.txt" && i.kind == CompletionKind::File)
    );

    // 6. `kubectl get pods -o ` & `kubectl get pods --output=ya` suggest enum values with exact `--output=` replacement!
    let kube_o = engine.complete_sync_v2(
        "kubectl get pods -o ",
        None,
        Some(temp.str_path()),
        &env,
        &cfg,
        false,
    );
    assert!(
        kube_o
            .items
            .iter()
            .any(|i| i.label == "yaml" && i.kind == CompletionKind::ArgValue)
    );
    assert!(
        kube_o
            .items
            .iter()
            .any(|i| i.label == "wide" && i.kind == CompletionKind::ArgValue)
    );
    assert!(
        kube_o
            .items
            .iter()
            .any(|i| i.label == "json" && i.kind == CompletionKind::ArgValue)
    );

    let kube_eq = engine.complete_sync_v2(
        "kubectl get pods --output=ya",
        None,
        Some(temp.str_path()),
        &env,
        &cfg,
        false,
    );
    let yaml_item = kube_eq
        .items
        .iter()
        .find(|i| i.label == "yaml")
        .expect("yaml enum match");
    assert_eq!(
        compute_replacement_bytes(
            "kubectl get pods --output=ya",
            ShellDialect::Posix,
            yaml_item
        ),
        b"ml ".to_vec()
    );

    // 7. `tar -xzf ` recognizes combined short cluster ending in `-f` and suggests archive path!
    let tar_xzf =
        engine.complete_sync_v2("tar -xzf ", None, Some(temp.str_path()), &env, &cfg, false);
    assert!(
        tar_xzf
            .items
            .iter()
            .any(|i| i.label == "archive.tar.gz" && i.kind == CompletionKind::File)
    );

    // 8. `git checkout -- -file` treats everything after `--` as positional, NOT flags!
    let after_dd = engine.complete_sync_v2(
        "git checkout -- -",
        None,
        Some(temp.str_path()),
        &env,
        &cfg,
        false,
    );
    assert!(
        !after_dd
            .items
            .iter()
            .any(|i| i.kind == CompletionKind::Flag)
    );

    // 9. Dynamic project/env providers (`cargo run --bin `, `npm run `, `make `, `echo $HO`)!
    let cargo_bin = engine.complete_sync_v2(
        "cargo run --bin ",
        None,
        Some(temp.str_path()),
        &env,
        &cfg,
        false,
    );
    assert!(
        cargo_bin
            .items
            .iter()
            .any(|i| i.label == "demo-cli" && i.kind == CompletionKind::Target)
    );

    let npm_run =
        engine.complete_sync_v2("npm run ", None, Some(temp.str_path()), &env, &cfg, false);
    assert!(
        npm_run
            .items
            .iter()
            .any(|i| i.label == "dev" && i.kind == CompletionKind::Target)
    );

    let make_t = engine.complete_sync_v2("make ", None, Some(temp.str_path()), &env, &cfg, false);
    assert!(
        make_t
            .items
            .iter()
            .any(|i| i.label == "deploy" && i.kind == CompletionKind::Target)
    );

    let env_ho =
        engine.complete_sync_v2("echo $HO", None, Some(temp.str_path()), &env, &cfg, false);
    let home_item = env_ho
        .items
        .iter()
        .find(|i| i.label == "$HOME" && i.kind == CompletionKind::EnvVar)
        .expect("$HOME env var");
    assert_eq!(
        compute_replacement_bytes("echo $HO", ShellDialect::Posix, home_item),
        b"ME".to_vec()
    );

    // 10. Highlight index fix: typing `git commit -m` highlights `-m` at tail of `--message, -m`!
    let commit_flag = engine.complete_sync_v2(
        "git commit -m",
        None,
        Some(temp.str_path()),
        &env,
        &cfg,
        false,
    );
    let m_item = commit_flag
        .items
        .iter()
        .find(|i| i.label == "--message, -m")
        .expect("--message, -m flag");
    assert_eq!(m_item.match_indices, vec![11, 12]);
    assert!(should_chain_after_accept(m_item));

    // 11. Quoted inline flag value (`--output="ya`) preserves open quote and replaces only value!
    let kube_quoted = engine.complete_sync_v2(
        "kubectl get pods --output=\"ya",
        None,
        Some(temp.str_path()),
        &env,
        &cfg,
        false,
    );
    let q_yaml = kube_quoted
        .items
        .iter()
        .find(|i| i.label == "yaml")
        .expect("quoted yaml enum match");
    assert_eq!(
        compute_replacement_bytes(
            "kubectl get pods --output=\"ya",
            ShellDialect::Posix,
            q_yaml
        ),
        b"ml\" ".to_vec()
    );

    // 12. Post-`--` dash-prefixed filenames work for BOTH `rm -- -weird` and `git checkout -- -weird`!
    fs::write(temp.0.join("-weird.txt"), b"x").expect("write -weird.txt");
    engine.clear_path_cache();
    let rm_dash =
        engine.complete_sync_v2("rm -- -wei", None, Some(temp.str_path()), &env, &cfg, false);
    assert!(
        rm_dash
            .items
            .iter()
            .any(|i| i.label == "-weird.txt" && i.kind == CompletionKind::File),
        "rm -- -wei must suggest -weird.txt: {:?}",
        rm_dash.items
    );
    let co_dash = engine.complete_sync_v2(
        "git checkout -- -wei",
        None,
        Some(temp.str_path()),
        &env,
        &cfg,
        false,
    );
    assert!(
        co_dash
            .items
            .iter()
            .any(|i| i.label == "-weird.txt" && i.kind == CompletionKind::File),
        "git checkout -- -wei must suggest -weird.txt (not branches): {:?}",
        co_dash.items
    );

    // 13. PowerShell `mkdir`, `md`, `pushd`, `Push-Location` resolve dirs_only cleanly!
    let ps_env = make_env(
        TargetOs::Windows,
        LinuxDistro::Unknown,
        ShellDialect::PowerShell,
        &["git"],
    );
    fs::create_dir_all(temp.0.join("ps_dir")).expect("mkdir ps_dir");
    engine.clear_path_cache();
    for ps_cmd in ["mkdir ", "md ", "pushd ", "Push-Location "] {
        let res =
            engine.complete_sync_v2(ps_cmd, None, Some(temp.str_path()), &ps_env, &cfg, false);
        assert!(
            res.items
                .iter()
                .any(|i| i.kind == CompletionKind::Directory && i.label.starts_with("ps_dir")),
            "PowerShell `{ps_cmd}` must suggest live directories: {:?}",
            res.items
        );
    }

    // 14. Non-SSH transport badges label Docker / K8s honestly (never hardcoded as "SSH")!
    let docker_env = SessionEnvSnapshot {
        os: TargetOs::Linux,
        distro: LinuxDistro::Alpine,
        shell: ShellDialect::Posix,
        is_local: false,
        is_remote_or_wsl: true,
        probe_state: ProbeState::Ready,
        has_probed_path: false,
        available_commands: Arc::new(HashSet::new()),
        executables: Arc::from([]),
        builtins: crate::env::POSIX_BUILTINS,
        env_vars: Arc::from([]),
        revision: 1,
    };
    let docker_res = engine.complete_result(&CompletionRequest {
        line_before_cursor: "git commit ",
        session_id: None,
        cwd: Some("/app"),
        transport_id: Some("docker"),
        env: &docker_env,
        config: &cfg,
        manual_trigger: false,
        allow_sync_fs: true,
        allow_fast_sync_fallback: true,
        allow_remote_bg_fetch: false,
        bg_ready_notify: None,
    });
    let ctx_label = docker_res
        .signature
        .and_then(|s| s.context_label)
        .expect("docker context label");
    assert!(
        ctx_label.starts_with("Docker"),
        "expected Docker badge, got {ctx_label:?}"
    );
}

#[test]
fn spinner_comments_empty_lines_and_exact_unknown_commands_stay_silent() {
    let store = Arc::new(RwLock::new(HistoryStore::default()));
    {
        let mut g = store.write();
        g.record("whoami");
        g.record("ls /nix/store/v5shc8nbgg7nkb3hmlm9a1w7glr54x8g-home-manager-cli");
    }
    let engine = IntelliSenseEngine::new(store);
    let env = make_env(
        TargetOs::Linux,
        LinuxDistro::Arch,
        ShellDialect::Posix,
        &["ls"],
    );
    let cfg = IntelliSenseConfig::default();

    for silent in [
        "",
        "   ",
        "# git st",
        "  |",
        "  | ",
        "  /",
        "ls | ",
        "echo hi && ",
        "whoami",
    ] {
        let res = engine.complete_sync_v2(silent, None, None, &env, &cfg, false);
        assert!(
            res.is_empty(),
            "expected silent auto-trigger for {silent:?}, got {res:?}"
        );
    }
}
