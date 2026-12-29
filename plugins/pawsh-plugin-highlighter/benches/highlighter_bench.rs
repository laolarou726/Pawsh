use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use pawsh_core::{HighlightSpan, RgbColor, RowHighlighter};
use pawsh_plugin_highlighter::{
    CompiledRuleSet, HighlightRule, HighlighterEngine, RuleKind, default_preset_rules,
};
use std::hint::black_box;

fn build_50_keyword_rules() -> Vec<HighlightRule> {
    const WORDS: &[&str] = &[
        "ERROR",
        "FATAL",
        "PANIC",
        "CRITICAL",
        "WARN",
        "WARNING",
        "INFO",
        "DEBUG",
        "TRACE",
        "SUCCESS",
        "FAILED",
        "TIMEOUT",
        "REFUSED",
        "DENIED",
        "ABORTED",
        "RETRY",
        "CONNECTED",
        "DISCONNECTED",
        "AUTH",
        "TOKEN",
        "EXPIRED",
        "INVALID",
        "MISSING",
        "CORRUPT",
        "OVERFLOW",
        "DEADLOCK",
        "CRASH",
        "SEGFAULT",
        "EXCEPTION",
        "STACKTRACE",
        "DEPRECATION",
        "DEPRECATED",
        "MIGRATION",
        "DEPLOYED",
        "ROLLBACK",
        "HEALTHY",
        "UNHEALTHY",
        "DEGRADED",
        "THROTTLED",
        "RATELIMIT",
        "CACHEHIT",
        "CACHEMISS",
        "COMMITTED",
        "REVERTED",
        "MERGED",
        "CONFLICT",
        "BLOCKED",
        "LOCKED",
        "UNLOCKED",
        "COMPLETED",
    ];
    WORDS
        .iter()
        .enumerate()
        .map(|(i, &word)| HighlightRule {
            id: format!("bench.kw.{i}"),
            name: word.to_string(),
            pattern: word.to_string(),
            kind: RuleKind::Keyword,
            case_insensitive: i % 2 == 0,
            whole_word: true,
            fg: Some(RgbColor::new(248, 113, 113)),
            bg: None,
            bold: true,
            italic: false,
            underline: false,
            priority: u16::try_from(i + 1).unwrap_or(u16::MAX),
            enabled: true,
            group_styles: Vec::new(),
        })
        .collect()
}

fn build_20_regex_rules() -> Vec<HighlightRule> {
    const PATTERNS: &[&str] = &[
        r"\b5[0-9]{2}\b",
        r"\b4[0-9]{2}\b",
        r"\b2[0-9]{2}\b",
        r#"https?://[^\s"'<>)\]]+"#,
        r"\b(?:(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)\.){3}(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]?)\b",
        r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b",
        r"\b\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:\.\d+)?Z?\b",
        r"^@@\s+-\d+(?:,\d+)?\s+\+\d+(?:,\d+)?\s+@@.*$",
        r"\b0x[0-9a-fA-F]{4,16}\b",
        r"\bsha256:[0-9a-f]{64}\b",
        r"\b[A-Z]{2,5}-\d{3,6}\b",
        r"\b[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}\b",
        r"\b(?:[0-9a-fA-F]{2}:){5}[0-9a-fA-F]{2}\b",
        r"\b\d+(?:\.\d+)?(?:ms|us|ns|s|KiB|MiB|GiB)\b",
        r"\bpid=\d+\b",
        r"\btid=\d+\b",
        r"\bexit_code=[1-9]\d*\b",
        r"\bport=(?:[1-9]\d{0,4})\b",
        r"\bregion=[a-z]{2}-[a-z]+-\d\b",
        r"\btrace_id=[0-9a-f]{16,32}\b",
    ];
    PATTERNS
        .iter()
        .enumerate()
        .map(|(i, &pat)| HighlightRule {
            id: format!("bench.re.{i}"),
            name: format!("Regex {i}"),
            pattern: pat.to_string(),
            kind: RuleKind::Regex,
            case_insensitive: false,
            whole_word: false,
            fg: Some(RgbColor::new(56, 189, 248)),
            bg: None,
            bold: false,
            italic: false,
            underline: false,
            priority: u16::try_from(50 + i).unwrap_or(u16::MAX),
            enabled: true,
            group_styles: Vec::new(),
        })
        .collect()
}

fn build_mixed_30_rules() -> Vec<HighlightRule> {
    let mut rules = default_preset_rules();
    let extra_kw = build_50_keyword_rules();
    for r in extra_kw.into_iter().skip(10) {
        if rules.len() >= 30 {
            break;
        }
        rules.push(r);
    }
    rules.truncate(30);
    rules
}

fn build_1000_realistic_lines() -> Vec<String> {
    let templates = [
        "2026-06-15T12:34:56.123Z INFO  worker=4 handling request from 10.24.0.15 GET https://api.internal/v2/sessions -> 200 ok in 4ms",
        "2026-06-15T12:34:56.250Z WARN  upstream pool saturated on node 10.24.0.88 retrying batch 550e8400-e29b-41d4-a716-446655440000",
        "2026-06-15T12:34:56.391Z ERROR gateway returned 502 bad gateway while dialing 192.168.10.44:8443 after TIMEOUT",
        "plain stdout payload line without any special keywords or patterns just normal compiler diagnostics and file paths src/main.rs",
        "    compiling pawsh-core v0.1.0 (/workspace/crates/pawsh-core) with optimizations enabled target x86_64-pc-windows-msvc",
        "+    let compiled = Arc::new(CompiledRuleSet::compile(master_enabled, rules)); // added zero-alloc hot swap",
        "-    let legacy = slow_linear_scan(row_text); // removed deprecated per-rule regex loop",
        "@@ -128,6 +128,12 @@ impl RowHighlighter for HighlighterEngine",
        "2026-06-15T12:34:57.001Z DEBUG cache hit ratio steady across all terminal panes with zero allocations per dirty row",
        "normal shell prompt output listing files readme.md cargo.toml cargo.lock docs/architecture.md docs/benchmarks.md",
    ];
    (0..1000)
        .map(|i| templates[i % templates.len()].to_string())
        .collect()
}

fn bench_highlighter(c: &mut Criterion) {
    let mut group = c.benchmark_group("highlighter");

    // 1. Aho-Corasick 50 keywords across a 200-column row (target: < 1 us, 0 B alloc w/ reused Vec)
    let kw_rules = build_50_keyword_rules();
    let kw_engine = HighlighterEngine::new(true, &kw_rules);
    let row_200_kw = "service-gateway-01 [2026] cluster=prod-east-1 node=alpha-09 status=running ERROR upstream connection TIMEOUT while processing session payload buffer queue depth nominal WARN retry scheduled next window ok";
    debug_assert!(row_200_kw.len() >= 195);
    let mut out_buf: Vec<HighlightSpan> = Vec::with_capacity(32);

    group.throughput(Throughput::Bytes(row_200_kw.len() as u64));
    group.bench_function("aho_corasick_50_keywords_200col", |b| {
        b.iter(|| {
            out_buf.clear();
            kw_engine.highlight_row(black_box(row_200_kw), None, black_box(&mut out_buf));
            black_box(out_buf.len())
        });
    });

    // 2. RegexSet 20 rules on a 200-column non-matching row (single DFA pass, 0 individual regexes)
    let re_rules = build_20_regex_rules();
    let re_engine = HighlighterEngine::new(true, &re_rules);
    let row_200_nomatch = "compiling workspace crates with standard rustc optimization passes across modular architecture layers without emitting warnings or matching numeric addresses timestamps identifiers or protocol prefixes";
    debug_assert!(row_200_nomatch.len() >= 195);

    group.throughput(Throughput::Bytes(row_200_nomatch.len() as u64));
    group.bench_function("regexset_20_rules_no_match_200col", |b| {
        b.iter(|| {
            out_buf.clear();
            re_engine.highlight_row(black_box(row_200_nomatch), None, black_box(&mut out_buf));
            black_box(out_buf.len())
        });
    });

    // 3. Mixed 30 rules across 1,000 realistic terminal lines (target: > 100k lines/s)
    let mixed_rules = build_mixed_30_rules();
    let mixed_engine = HighlighterEngine::new(true, &mixed_rules);
    let lines_1000 = build_1000_realistic_lines();

    group.throughput(Throughput::Elements(lines_1000.len() as u64));
    group.bench_function("mixed_30_rules_1000_lines", |b| {
        b.iter(|| {
            let mut total_spans = 0usize;
            for line in &lines_1000 {
                out_buf.clear();
                mixed_engine.highlight_row(black_box(line.as_str()), None, black_box(&mut out_buf));
                total_spans += out_buf.len();
            }
            black_box(total_spans)
        });
    });

    // 4. Section-colored Linux & PowerShell permission listings (1,000 lines)
    let perm_rules = pawsh_plugin_highlighter::preset_rules(
        pawsh_plugin_highlighter::PresetGroup::FilePermissions,
    );
    let perm_engine = HighlighterEngine::new(true, &perm_rules);
    let perm_templates = [
        "drwxr-xr-x+ 4 root root 4096 Dec 28 20:45 release_20261228.tar.gz",
        "-rw-r--r-- 1 root root 1024 Dec 28 20:45 config.toml",
        "lrwxrwxrwx 1 root root 11 Dec 28 20:45 python -> python3",
        "dar--l         2025/02/24     10:30                Links",
        "-a-h--         2025/02/24     10:30            256 .gitignore",
        "normal stdout line without file permissions or mode columns at all",
    ];
    let perm_lines_1000: Vec<String> = (0..1000)
        .map(|i| perm_templates[i % perm_templates.len()].to_string())
        .collect();

    group.throughput(Throughput::Elements(perm_lines_1000.len() as u64));
    group.bench_function("section_colored_permissions_1000_lines", |b| {
        b.iter(|| {
            let mut total_spans = 0usize;
            for line in &perm_lines_1000 {
                out_buf.clear();
                perm_engine.highlight_row(black_box(line.as_str()), None, black_box(&mut out_buf));
                total_spans += out_buf.len();
            }
            black_box(total_spans)
        });
    });

    // 5. Rule compilation cost for 50 rules (30 keywords + 20 regexes)
    let mut rules_50 = build_50_keyword_rules();
    rules_50.truncate(30);
    rules_50.extend(build_20_regex_rules());
    assert_eq!(rules_50.len(), 50);

    group.throughput(Throughput::Elements(rules_50.len() as u64));
    group.bench_function("compile_50_rules", |b| {
        b.iter(|| {
            let compiled = CompiledRuleSet::compile(true, black_box(&rules_50));
            black_box(compiled.active_rule_count())
        });
    });

    group.finish();
}

criterion_group!(benches, bench_highlighter);
criterion_main!(benches);
