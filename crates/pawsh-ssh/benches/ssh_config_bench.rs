//! Criterion benchmarks for OpenSSH `~/.ssh/config` parsing & resolution (`ssh_config_parse`).

use std::fmt::Write as _;
use std::hint::black_box;
use std::path::Path;
use std::time::Duration;

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use pawsh_ssh::{SshConfigContext, SshConfigLoader};

fn generate_ssh_config(host_count: usize) -> String {
    let mut cfg = String::with_capacity(host_count * 260 + 512);
    cfg.push_str(
        "# Synthetic enterprise OpenSSH configuration\n\
         Host *\n\
             ServerAliveInterval 30\n\
             ServerAliveCountMax 3\n\
             Compression yes\n\
             StrictHostKeyChecking accept-new\n\
             IdentityFile ~/.ssh/id_ed25519\n\n",
    );
    for i in 0..host_count {
        let env = match i % 3 {
            0 => "prod",
            1 => "staging",
            _ => "dev",
        };
        let port = 2200 + (i % 500);
        let _ = write!(
            cfg,
            "Host {env}-svc-{i:04} {env}-alias-{i:04}\n\
                 HostName 10.{}.{}.{}\n\
                 User deploy_{env}\n\
                 Port {port}\n\
                 ProxyJump bastion-{env}.internal:2222\n\
                 LocalForward 127.0.0.1:{} 10.0.0.1:5432\n\
                 ForwardAgent yes\n\
                 SetEnv PAWSH_ENV={env} SERVICE_ID={i}\n\n",
            (i / 65025) % 250 + 1,
            (i / 250) % 250 + 1,
            (i % 250) + 1,
            10000 + (i % 20000),
        );
    }
    cfg.push_str(
        "Match host prod-* user deploy_prod\n\
             ForwardAgent no\n\
             StrictHostKeyChecking yes\n\
             Tag production-hardened\n",
    );
    cfg
}

fn bench_ssh_config_parse(c: &mut Criterion) {
    let mut group = c.benchmark_group("ssh_config_parse");
    group.warm_up_time(Duration::from_millis(300));
    group.measurement_time(Duration::from_millis(900));
    group.sample_size(20);

    let home = Path::new("/home/bench");
    let ctx = SshConfigContext::with_home_and_local_user(Some(home.to_path_buf()), "bench");

    for (label, count) in [("50_hosts", 50usize), ("250_hosts", 250)] {
        let config_text = generate_ssh_config(count);
        group.throughput(Throughput::Bytes(config_text.len() as u64));
        group.bench_with_input(
            BenchmarkId::new("parse_str", label),
            &config_text,
            |b, text| {
                b.iter(|| {
                    let profiles = SshConfigLoader::parse_str_with_context(black_box(text), &ctx);
                    black_box(profiles.len())
                });
            },
        );
    }

    let large = generate_ssh_config(250);
    group.bench_function("resolve_single_alias_250_hosts", |b| {
        b.iter(|| {
            let resolved = SshConfigLoader::resolve_host_config(
                black_box(&large),
                black_box("prod-svc-0120"),
                &ctx,
            );
            black_box(resolved.map(|p| p.port))
        });
    });

    group.finish();
}

criterion_group!(ssh_config_benches, bench_ssh_config_parse);
criterion_main!(ssh_config_benches);
