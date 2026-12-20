use criterion::{Criterion, criterion_group, criterion_main};
use pawsh_plugin_intellisense::engine::{FuzzyMatcher, IntelliSenseConfig, IntelliSenseEngine};
use pawsh_plugin_intellisense::history::{HistoryEntry, HistoryStore};
use pawsh_plugin_intellisense::specs::COMMAND_SPECS;
use std::hint::black_box;

fn bench_fuzzy_rank_500_commands(c: &mut Criterion) {
    let matcher = FuzzyMatcher;
    let mut commands: Vec<String> = COMMAND_SPECS.iter().map(|s| s.name.to_string()).collect();
    let prefixes = [
        "git-", "docker-", "kubectl-", "cargo-", "systemd-", "aws-", "gcloud-", "az-", "kube-",
        "helm-",
    ];
    let suffixes = [
        "status", "deploy", "build", "check", "apply", "logs", "exec", "restart", "sync",
        "inspect", "prune", "config", "verify", "diff", "rollback", "scale", "trace", "bench",
        "lint", "fmt", "publish", "watch", "serve", "proxy", "tunnel", "forward", "upload",
        "download", "export", "import", "archive", "extract", "search", "replace", "monitor",
        "stats", "top", "debug", "profile", "clean", "init", "update", "upgrade", "remove",
        "create", "list", "show", "describe", "edit",
    ];
    'outer: for p in prefixes {
        for s in suffixes {
            if commands.len() >= 500 {
                break 'outer;
            }
            commands.push(format!("{p}{s}"));
        }
    }
    let refs: Vec<&str> = commands.iter().map(String::as_str).collect();

    c.bench_function("intellisense/fuzzy_rank_500_commands", |b| {
        b.iter(|| {
            let res = matcher.rank_str_slice(black_box("kcd"), black_box(&refs), 8);
            black_box(res)
        });
    });
}

fn bench_fuzzy_rank_5000_history(c: &mut Criterion) {
    let matcher = FuzzyMatcher;
    let templates = [
        "git checkout -b feature/auth-v",
        "kubectl get pods -n prod-cluster-",
        "cargo test --workspace -p pawsh-plugin-",
        "docker compose -f compose.prod.yml logs -f service-",
        "ssh -J bastion.internal ops@app-node-",
        "rg --hidden --glob '*.rs' SessionTransport src/mod_",
        "systemctl restart nginx-worker-",
        "curl -sS -H 'Accept: application/json' https://api.internal/v1/health/",
        "tar -czvf /tmp/backup-2026-",
        "rsync -avzP ./dist/ deploy@edge-",
    ];
    let entries: Vec<HistoryEntry> = (0..5000usize)
        .map(|i| HistoryEntry {
            command: format!("{}{}", templates[i % templates.len()], i),
            frequency: ((i % 17) + 1) as u32,
            last_used_seq: (i + 1) as u64,
        })
        .collect();

    c.bench_function("intellisense/fuzzy_rank_5000_history", |b| {
        b.iter(|| {
            let res =
                matcher.rank_history_entries(black_box("kget prod"), black_box(&entries), 5000, 8);
            black_box(res)
        });
    });
}

fn bench_prefix_subcommand_flags(c: &mut Criterion) {
    let store = std::sync::Arc::new(parking_lot::RwLock::new(HistoryStore::new(64)));
    let engine = IntelliSenseEngine::new(store);
    let cfg = IntelliSenseConfig {
        enable_history: false,
        enable_paths: false,
        ..IntelliSenseConfig::default()
    };

    c.bench_function("intellisense/prefix_subcommand_flags", |b| {
        b.iter(|| {
            let r1 = engine.complete(black_box("git commit --a"), None, &cfg, false);
            let r2 = engine.complete(black_box("docker compose u"), None, &cfg, false);
            black_box((r1, r2))
        });
    });
}

criterion_group!(
    intellisense_benches,
    bench_fuzzy_rank_500_commands,
    bench_fuzzy_rank_5000_history,
    bench_prefix_subcommand_flags
);
criterion_main!(intellisense_benches);
