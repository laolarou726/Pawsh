//! Unit tests for dynamic live-context completion providers and Fish flag discovery.

use super::*;
use crate::parser::EnvVarStyle;
use crate::types::EnvVarEntry;
use std::sync::atomic::AtomicUsize;

static DYN_TEST_SEQ: AtomicUsize = AtomicUsize::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let seq = DYN_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("pawsh_dyn_test_{tag}_{pid}_{seq}_{nanos}"));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn str_path(&self) -> &str {
        self.path.to_str().expect("temp dir UTF-8")
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn git_providers_read_regular_repo_packed_refs_remotes_stashes_and_worktree() {
    let root = TempDirGuard::new("git_repo");
    let dot_git = root.path().join(".git");
    fs::create_dir_all(dot_git.join("refs/heads/feature")).expect("mkdir heads");
    fs::create_dir_all(dot_git.join("refs/tags")).expect("mkdir tags");
    fs::create_dir_all(dot_git.join("logs/refs")).expect("mkdir logs");
    fs::create_dir_all(root.path().join("src/nested")).expect("mkdir nested cwd");

    fs::write(dot_git.join("HEAD"), "ref: refs/heads/feature/auth\n").expect("write HEAD");
    fs::write(dot_git.join("refs/heads/main"), "1111\n").expect("write main");
    fs::write(dot_git.join("refs/heads/feature/auth"), "2222\n").expect("write feature/auth");
    fs::write(dot_git.join("refs/tags/v1.2.0"), "3333\n").expect("write tag");
    fs::write(
        dot_git.join("packed-refs"),
        "# pack-refs with: peeled fully-peeled sorted\n\
             4444 refs/heads/release/2.0\n\
             5555 refs/tags/v1.0.0\n\
             ^6666\n",
    )
    .expect("write packed-refs");
    fs::write(
        dot_git.join("config"),
        "[core]\n\trepositoryformatversion = 0\n\
             [remote \"origin\"]\n\turl = git@github.com:pawsh/pawsh.git\n\
             [remote \"upstream\"]\n\turl = https://github.com/upstream/pawsh.git\n",
    )
    .expect("write config");
    fs::write(
        dot_git.join("logs/refs/stash"),
        "0000 1111 Dev <d@e.io> 1700000000 +0000\tWIP on main: older stash\n\
             1111 2222 Dev <d@e.io> 1700000100 +0000\tOn feature/auth: newest stash\n",
    )
    .expect("write stash log");

    let nested_cwd = root.path().join("src/nested");
    let env = SessionEnvSnapshot::local_default();
    let mut reg = DynamicProviderRegistry::new();

    // Branches: HEAD branch first with `HEAD` detail, includes packed-refs.
    let branches = reg.query(
        DynamicProviderKind::GitBranches,
        nested_cwd.to_str(),
        &env,
        true,
        None,
    );
    assert!(!branches.loading);
    assert_eq!(branches.candidates[0].label, "feature/auth");
    assert_eq!(branches.candidates[0].detail.as_deref(), Some("HEAD"));
    assert!(branches.candidates[0].is_primary);
    assert!(branches.candidates.iter().any(|c| c.label == "main"));
    assert!(branches.candidates.iter().any(|c| c.label == "release/2.0"));

    // Tags: loose + packed.
    let tags = collect_git_tags(&nested_cwd);
    assert!(tags.iter().any(|c| c.label == "v1.2.0"));
    assert!(tags.iter().any(|c| c.label == "v1.0.0"));

    // Remotes with URL description.
    let remotes = collect_git_remotes(&nested_cwd);
    let origin = remotes
        .iter()
        .find(|r| r.label == "origin")
        .expect("origin");
    assert_eq!(origin.description, "git@github.com:pawsh/pawsh.git");
    assert!(remotes.iter().any(|r| r.label == "upstream"));

    // Refs union includes HEAD, branches, tags, remotes.
    let refs = collect_git_refs(&nested_cwd);
    assert!(refs.iter().any(|r| r.label == "HEAD"));
    assert!(refs.iter().any(|r| r.label == "feature/auth"));
    assert!(refs.iter().any(|r| r.label == "v1.2.0"));
    assert!(refs.iter().any(|r| r.label == "origin"));

    // Stashes ordered newest-first as stash@{0}, stash@{1}.
    let stashes = collect_git_stashes(&nested_cwd);
    assert_eq!(stashes.len(), 2);
    assert_eq!(stashes[0].label, "stash@{0}");
    assert!(stashes[0].description.contains("newest stash"));
    assert_eq!(stashes[1].label, "stash@{1}");
    assert!(stashes[1].description.contains("older stash"));

    // Worktree `.git` file with `gitdir:` and `commondir`.
    let wt_dir = root.path().join("linked-worktree");
    let wt_meta_dir = dot_git.join("worktrees/linked");
    fs::create_dir_all(&wt_dir).expect("mkdir wt");
    fs::create_dir_all(&wt_meta_dir).expect("mkdir wt_meta");
    fs::write(wt_meta_dir.join("HEAD"), "ref: refs/heads/main\n").expect("wt HEAD");
    fs::write(wt_meta_dir.join("commondir"), "../..\n").expect("wt commondir");
    fs::write(
        wt_dir.join(".git"),
        format!("gitdir: {}\n", wt_meta_dir.display()),
    )
    .expect("wt .git file");

    let wt_branches = collect_git_branches(&wt_dir);
    assert_eq!(wt_branches[0].label, "main");
    assert_eq!(wt_branches[0].detail.as_deref(), Some("HEAD"));
    assert!(wt_branches.iter().any(|b| b.label == "feature/auth"));

    // Porcelain v1 parsing.
    let porcelain = " M src/main.rs\n?? new_file.txt\nR  old.rs -> renamed.rs\nA  staged.rs\n";
    let modified = parse_git_status_porcelain(porcelain);
    assert_eq!(modified.len(), 4);
    assert_eq!(modified[0].label, "src/main.rs");
    assert_eq!(modified[0].detail.as_deref(), Some("M"));
    assert_eq!(modified[1].label, "new_file.txt");
    assert_eq!(modified[1].detail.as_deref(), Some("??"));
    assert_eq!(modified[2].label, "renamed.rs");
    assert_eq!(modified[2].detail.as_deref(), Some("R"));
}

#[test]
fn project_providers_parse_cargo_npm_make_just_and_compose() {
    let proj = TempDirGuard::new("project");

    // Workspace Cargo.toml + member crate + bins/examples/features.
    fs::create_dir_all(proj.path().join("crates/core/src/bin")).expect("mkdir member");
    fs::create_dir_all(proj.path().join("crates/core/examples")).expect("mkdir examples");
    fs::write(
        proj.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\n  \"crates/*\",\n]\n",
    )
    .expect("write root Cargo.toml");
    fs::write(
        proj.path().join("crates/core/Cargo.toml"),
        "[package]\nname = \"my-core\"\nversion = \"0.1.0\"\n\n\
             [[bin]]\nname = \"pawsh-cli\"\n\n\
             [[example]]\nname = \"demo\"\n\n\
             [features]\ndefault = [\"tls\"]\ntls = [\"rustls\"]\nmetrics = []\n",
    )
    .expect("write member Cargo.toml");
    fs::write(
        proj.path().join("crates/core/src/main.rs"),
        "fn main() {}\n",
    )
    .expect("main.rs");
    fs::write(
        proj.path().join("crates/core/src/bin/extra_tool.rs"),
        "fn main() {}\n",
    )
    .expect("extra_tool.rs");
    fs::write(
        proj.path().join("crates/core/examples/bench_ex.rs"),
        "fn main() {}\n",
    )
    .expect("bench_ex.rs");

    let member_dir = proj.path().join("crates/core");
    let pkgs = collect_cargo_packages(&member_dir);
    assert!(pkgs.iter().any(|p| p.label == "my-core"));
    let bins = collect_cargo_bins(&member_dir);
    assert!(bins.iter().any(|b| b.label == "pawsh-cli"));
    assert!(bins.iter().any(|b| b.label == "my-core"));
    assert!(bins.iter().any(|b| b.label == "extra_tool"));
    let examples = collect_cargo_examples(&member_dir);
    assert!(examples.iter().any(|e| e.label == "demo"));
    assert!(examples.iter().any(|e| e.label == "bench_ex"));
    let features = collect_cargo_features(&member_dir);
    assert!(
        features
            .iter()
            .any(|f| f.label == "default" && f.is_primary)
    );
    assert!(features.iter().any(|f| f.label == "tls"));
    assert!(features.iter().any(|f| f.label == "metrics"));

    // package.json (with decoy nested `scripts` inside `dependencies` to verify top-level only).
    fs::write(
        proj.path().join("package.json"),
        r#"{
              "name": "web-app",
              "dependencies": { "scripts": "1.0.0" },
              "scripts": {
                "dev": "vite --port 3000",
                "build": "tsc && vite build",
                "test": "vitest run"
              }
            }"#,
    )
    .expect("write package.json");
    let scripts = collect_npm_scripts(&member_dir);
    assert_eq!(scripts.len(), 3);
    assert!(
        scripts
            .iter()
            .any(|s| s.label == "dev" && s.description == "vite --port 3000")
    );
    assert!(scripts.iter().any(|s| s.label == "build"));

    // Makefile.
    fs::write(
        proj.path().join("Makefile"),
        ".PHONY: build test clean\n\
             CC := gcc\n\
             # Compile all binaries\n\
             build: ## Build release artifacts\n\
             \tcargo build\n\
             test:\n\
             \tcargo test\n\
             %.o: %.c\n\
             \t$(CC) -c $<\n",
    )
    .expect("write Makefile");
    let make_targets = collect_make_targets(proj.path());
    assert!(
        make_targets
            .iter()
            .any(|t| t.label == "build" && t.description == "Build release artifacts")
    );
    assert!(make_targets.iter().any(|t| t.label == "test"));
    assert!(!make_targets.iter().any(|t| t.label == ".PHONY"));
    assert!(!make_targets.iter().any(|t| t.label == "CC"));
    assert!(!make_targets.iter().any(|t| t.label == "%.o"));

    // justfile.
    fs::write(
        proj.path().join("justfile"),
        r#"set shell := ["bash", "-cu"]
alias b := build
# Run full test suite
test filter='':
  cargo test {{filter}}
[private]
internal:
  echo hidden
_helper:
  echo hidden2
@build:
  cargo build
"#,
    )
    .expect("write justfile");
    let just_recipes = collect_just_recipes(proj.path());
    assert!(
        just_recipes
            .iter()
            .any(|r| r.label == "test" && r.description == "Run full test suite")
    );
    assert!(just_recipes.iter().any(|r| r.label == "build"));
    assert!(just_recipes.iter().any(|r| r.label == "b"));
    assert!(!just_recipes.iter().any(|r| r.label == "internal"));
    assert!(!just_recipes.iter().any(|r| r.label == "_helper"));

    // docker-compose.yml.
    fs::write(
        proj.path().join("docker-compose.yml"),
        r"version: '3.9'
services:
  api:
    image: ghcr.io/org/api:latest
    ports:
      - '8080:8080'
  db:
    image: postgres:16-alpine
volumes:
  pgdata:
",
    )
    .expect("write docker-compose.yml");
    let services = collect_docker_compose_services(proj.path());
    assert_eq!(services.len(), 2);
    assert!(
        services
            .iter()
            .any(|s| s.label == "api" && s.description == "ghcr.io/org/api:latest")
    );
    assert!(
        services
            .iter()
            .any(|s| s.label == "db" && s.description == "postgres:16-alpine")
    );
}

#[test]
fn ssh_kube_systemd_signals_env_and_fish_parsers_work_cleanly() {
    let dir = TempDirGuard::new("cloud_sys");

    // SSH config with Include + cycle + wildcards + known_hosts (with hashed entry).
    let ssh_dir = dir.path().join("ssh");
    let conf_d = ssh_dir.join("conf.d");
    fs::create_dir_all(&conf_d).expect("mkdir conf.d");
    fs::write(
        ssh_dir.join("config"),
        "Include conf.d/*.conf\n\
             Host prod-web prod-api *.internal !excluded\n\
               HostName 10.0.1.5\n\
               User deploy\n\
               Port 2222\n\
             Host *\n\
               ServerAliveInterval 60\n",
    )
    .expect("write ssh config");
    // Include cycle back to main config must terminate cleanly!
    fs::write(
        conf_d.join("extra.conf"),
        "Include ../config\n\
             Host staging\n\
               HostName 192.168.10.20\n\
               User ops\n",
    )
    .expect("write extra.conf");
    fs::write(
        ssh_dir.join("known_hosts"),
        "# comment\n\
             |1|abc123hashed== ssh-ed25519 AAAA\n\
             [bastion.example.com]:2200,10.0.0.9 ssh-ed25519 AAAA\n\
             prod-web ssh-ed25519 AAAA\n",
    )
    .expect("write known_hosts");

    let ssh_hosts =
        parse_ssh_hosts_from_paths(&ssh_dir.join("config"), Some(&ssh_dir.join("known_hosts")));
    let labels: Vec<&str> = ssh_hosts.iter().map(|h| h.label.as_str()).collect();
    assert!(labels.contains(&"staging"));
    assert!(labels.contains(&"prod-web"));
    assert!(labels.contains(&"prod-api"));
    assert!(labels.contains(&"bastion.example.com"));
    assert!(labels.contains(&"10.0.0.9"));
    assert!(
        !labels
            .iter()
            .any(|l| l.contains('*') || l.starts_with('!') || l.starts_with("|1|"))
    );
    let prod = ssh_hosts
        .iter()
        .find(|h| h.label == "prod-web")
        .expect("prod-web");
    assert_eq!(prod.detail.as_deref(), Some("deploy@10.0.1.5:2222"));

    // Kubeconfig YAML.
    let kube_yaml = "\
apiVersion: v1
kind: Config
current-context: prod-cluster
contexts:
- context:
    cluster: aws-prod
    namespace: payments
    user: ops
  name: prod-cluster
- name: dev-local
  context:
    cluster: kind-dev
    namespace: sandbox
";
    let contexts = parse_kubeconfig_contexts(kube_yaml);
    assert_eq!(contexts.len(), 2);
    assert_eq!(contexts[0].label, "prod-cluster");
    assert_eq!(contexts[0].detail.as_deref(), Some("current"));
    assert!(contexts[0].description.contains("aws-prod"));
    assert!(contexts[0].description.contains("payments"));

    let namespaces = parse_kubeconfig_namespaces(kube_yaml);
    assert_eq!(namespaces[0].label, "payments");
    assert_eq!(namespaces[0].detail.as_deref(), Some("current"));
    assert!(namespaces.iter().any(|n| n.label == "sandbox"));
    assert!(namespaces.iter().any(|n| n.label == "kube-system"));

    // Systemd units dir scan (cross-platform testable).
    let sysd_dir = dir.path().join("systemd");
    fs::create_dir_all(&sysd_dir).expect("mkdir systemd");
    fs::write(sysd_dir.join("nginx.service"), "").expect("nginx.service");
    fs::write(sysd_dir.join("certbot.timer"), "").expect("certbot.timer");
    fs::write(sysd_dir.join("docker.socket"), "").expect("docker.socket");
    fs::write(sysd_dir.join("README.txt"), "").expect("README.txt");
    let units = scan_systemd_unit_dirs(&[sysd_dir.as_path()]);
    assert_eq!(units.len(), 3);
    assert!(
        units
            .iter()
            .any(|u| u.label == "nginx.service" && u.detail.as_deref() == Some("service"))
    );
    assert!(
        units
            .iter()
            .any(|u| u.label == "certbot.timer" && u.detail.as_deref() == Some("timer"))
    );
    assert!(
        units
            .iter()
            .any(|u| u.label == "docker.socket" && u.detail.as_deref() == Some("socket"))
    );

    // POSIX signals.
    let signals = static_posix_signals();
    assert!(
        signals
            .iter()
            .any(|s| s.label == "TERM" && s.detail.as_deref() == Some("sig 15"))
    );
    assert!(
        signals
            .iter()
            .any(|s| s.label == "KILL" && s.detail.as_deref() == Some("sig 9"))
    );

    // Env vars formatting per style.
    let mut env = SessionEnvSnapshot::local_default();
    env.env_vars = Arc::from([
        EnvVarEntry {
            name: Arc::from("HOME"),
            preview: Some(Arc::from("/home/dev")),
        },
        EnvVarEntry {
            name: Arc::from("API_TOKEN"),
            preview: None,
        },
    ]);
    let dollar = complete_env_vars(&env, EnvVarStyle::Dollar);
    assert_eq!(dollar[0].insert_text, "$HOME");
    assert_eq!(dollar[0].description, "/home/dev");
    assert_eq!(dollar[1].detail.as_deref(), Some("redacted"));
    assert_eq!(
        complete_env_vars(&env, EnvVarStyle::DollarBrace)[0].insert_text,
        "${HOME}"
    );
    assert_eq!(
        complete_env_vars(&env, EnvVarStyle::PowerShellEnv)[0].insert_text,
        "$env:HOME"
    );
    assert_eq!(
        complete_env_vars(&env, EnvVarStyle::CmdPercent)[0].insert_text,
        "%HOME%"
    );

    // Read-only Fish completion file parsing.
    let fish_script = r"
# Custom tool completions
complete -c rg -s i -l ignore-case -d 'Case insensitive search'
complete -c rg -s g --long-option glob -r -d 'Include/exclude files matching glob'
complete -c rg --long-option=json --description='Print results in JSON Lines format'
complete -c othercmd -s x -l ignore -d 'Different command must be ignored'
complete -c rg -s t \
  -l type -x -d 'Only search files matching TYPE'
";
    let hints = parse_fish_completions("rg", fish_script);
    assert_eq!(hints.len(), 4);
    assert_eq!(hints[0].short.as_deref(), Some("-i"));
    assert_eq!(hints[0].long.as_deref(), Some("--ignore-case"));
    assert!(!hints[0].takes_value);
    assert_eq!(hints[0].description, "Case insensitive search");

    assert_eq!(hints[1].short.as_deref(), Some("-g"));
    assert_eq!(hints[1].long.as_deref(), Some("--glob"));
    assert!(hints[1].takes_value);

    assert_eq!(hints[2].long.as_deref(), Some("--json"));
    assert_eq!(hints[2].description, "Print results in JSON Lines format");

    assert_eq!(hints[3].short.as_deref(), Some("-t"));
    assert_eq!(hints[3].long.as_deref(), Some("--type"));
    assert!(hints[3].takes_value);
}

#[test]
fn remote_session_never_leaks_local_project_providers() {
    let proj = TempDirGuard::new("remote_iso");
    fs::write(proj.path().join("Makefile"), "build:\n\techo hi\n").expect("Makefile");
    let remote_env = SessionEnvSnapshot::remote_default();
    let mut reg = DynamicProviderRegistry::new();
    for kind in [
        DynamicProviderKind::MakeTargets,
        DynamicProviderKind::SshHosts,
        DynamicProviderKind::GitBranches,
    ] {
        let res = reg.query(kind, Some(proj.str_path()), &remote_env, true, None);
        assert!(
            res.candidates.is_empty(),
            "remote session leaked local provider {kind:?}"
        );
        assert!(!res.loading);
    }

    // Porcelain parser guards against malformed multi-byte UTF-8 lines and relativizes subdirs.
    let weird = parse_git_status_porcelain("中文file\n🚀x\n M src/ui/popup.rs\n?? Cargo.toml\n");
    assert_eq!(weird.len(), 2);
    let root = proj.path();
    let subdir = root.join("src").join("ui");
    fs::create_dir_all(&subdir).expect("mkdir src/ui");
    let rel = parse_git_status_porcelain_for_cwd(
        " M src/ui/popup.rs\n?? Cargo.toml\n M src/engine.rs\n",
        Some((root, &subdir)),
    );
    let labels: Vec<&str> = rel.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(labels, vec!["popup.rs", "../../Cargo.toml", "../engine.rs"]);
}
