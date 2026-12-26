use super::*;
use std::path::Path;
use std::sync::Arc;
use tempfile::TempDir;

#[test]
fn redb_store_crud_retention_pruning_and_clear_preserving_import_marker() {
    let dir = TempDir::new().expect("temp dir");
    let db_path = dir.path().join("history.redb");
    let mut db = HistoryDatabase::open(&db_path, MIN_HISTORY_ENTRIES).expect("open redb");
    let policy = HistoryPrivacyPolicy::default();

    assert_eq!(db.count().expect("count"), 0);
    assert!(!db.is_shell_history_imported().expect("import marker"));

    let rec1 = db
        .insert_entry(
            &NewHistoryEntry::new(
                "git status",
                "/repo",
                "local",
                "zsh",
                Some(0),
                Some(12),
                1_000,
            ),
            &policy,
        )
        .expect("insert 1")
        .expect("record 1");
    let rec2 = db
        .insert_entry(
            &NewHistoryEntry::new(
                "cargo test -p pawsh-core",
                "/repo",
                "local",
                "zsh",
                Some(101),
                Some(450),
                2_000,
            ),
            &policy,
        )
        .expect("insert 2")
        .expect("record 2");

    assert_eq!(db.count().expect("count 2"), 2);
    let loaded = db.load_all_newest_first().expect("load");
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].id, rec2.id);
    assert_eq!(loaded[0].exit_code, Some(101));
    assert_eq!(loaded[0].duration_ms, Some(450));
    assert_eq!(loaded[1].id, rec1.id);

    // Single-entry delete
    assert!(db.delete_by_id(rec1.id).expect("delete rec1"));
    assert!(
        !db.delete_by_id(rec1.id)
            .expect("delete again returns false")
    );
    assert_eq!(db.count().expect("count after delete"), 1);

    // Retention cap pruning drops oldest timestamps first
    for idx in 0..130usize {
        let ts = 10_000 + i64::try_from(idx).expect("idx") * 1_000;
        let _ = db
            .insert_entry(
                &NewHistoryEntry::new(
                    format!("cmd-{idx}"),
                    "/repo",
                    "local",
                    "zsh",
                    Some(0),
                    Some(5),
                    ts,
                ),
                &policy,
            )
            .expect("insert cap");
    }
    assert_eq!(db.count().expect("capped count"), MIN_HISTORY_ENTRIES);
    let newest = db.load_all_newest_first().expect("load capped");
    assert_eq!(newest[0].command, "cmd-129");
    assert_eq!(newest[MIN_HISTORY_ENTRIES - 1].command, "cmd-30");

    // Mark imported, then clear_all: records cleared, imported marker preserved!
    db.mark_shell_history_imported().expect("mark imported");
    let cleared = db.clear_all().expect("clear");
    assert_eq!(cleared, MIN_HISTORY_ENTRIES);
    assert_eq!(db.count().expect("empty after clear"), 0);
    assert!(
        db.is_shell_history_imported()
            .expect("marker preserved across clear")
    );

    // Reopen database from disk and confirm durability
    let _ = db.set_max_entries(200).expect("set max");
    drop(db);
    let reopened = HistoryDatabase::open(&db_path, 200).expect("reopen");
    assert_eq!(reopened.count().expect("count reopened"), 0);
    assert!(
        reopened
            .is_shell_history_imported()
            .expect("marker persisted")
    );
}

#[test]
fn privacy_policy_enforces_space_prefix_exclude_regexes_and_mandatory_p15_redaction() {
    // Validation rejects empty and broken regexes cleanly without panicking
    assert!(matches!(
        validate_exclude_pattern("   "),
        Err(HistoryPatternError::EmptyPattern)
    ));
    assert!(matches!(
        validate_exclude_pattern("[unclosed"),
        Err(HistoryPatternError::InvalidRegex { .. })
    ));
    validate_exclude_pattern(r"^secret\s+").expect("valid exclude regex");

    let policy = HistoryPrivacyPolicy::new_lossy(
        true,
        true,
        &[
            r"^mysql\s+-p".to_string(),
            "[broken-regex".to_string(), // skipped safely without panic
            r"vault\s+kv\s+put".to_string(),
        ],
    );
    assert_eq!(policy.exclude_rule_count(), 2);

    // 1. Leading ASCII space skipped when ignore_space_prefix = true
    let spaced = NewHistoryEntry::new(" echo super-private", "/", "local", "zsh", Some(0), None, 1);
    assert!(policy.prepare_command(&spaced).is_none());

    // Even when raw_command was trimmed upstream, started_with_space flag skips it
    let mut trimmed_with_flag =
        NewHistoryEntry::new("echo super-private", "/", "local", "zsh", Some(0), None, 1);
    trimmed_with_flag.started_with_space = true;
    assert!(policy.prepare_command(&trimmed_with_flag).is_none());

    // Leading space recorded when ignore_space_prefix = false
    let allow_space = HistoryPrivacyPolicy::new_lossy(true, false, &[]);
    assert_eq!(
        allow_space.prepare_command(&spaced).as_deref(),
        Some("echo super-private")
    );

    // 2. User exclude regex patterns drop matching commands
    let excluded_mysql = NewHistoryEntry::new(
        "mysql -pSuperSecret prod",
        "/",
        "local",
        "zsh",
        Some(0),
        None,
        2,
    );
    assert!(policy.prepare_command(&excluded_mysql).is_none());
    let excluded_vault = NewHistoryEntry::new(
        "vault kv put secret/api key=123",
        "/",
        "local",
        "zsh",
        Some(0),
        None,
        3,
    );
    assert!(policy.prepare_command(&excluded_vault).is_none());

    // 3. Mandatory P1.5 secret redaction scrubs every secret class before writing to redb!
    let dir = TempDir::new().expect("temp dir");
    let db = HistoryDatabase::open(dir.path().join("secrets.redb"), 1_000).expect("open");

    let secret_commands = [
        "export AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE aws_secret_access_key=wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        "curl -H 'Authorization: Bearer super_secret_bearer_token_999' https://api.example.com",
        "GH_TOKEN=ghp_1234567890abcdefghijklmnopqrstuv gh repo view",
        "SLACK_TOKEN=xoxb-1234567890-abcdefghij post-msg",
        "OPENAI_API_KEY=sk-proj-1234567890abcdefghijklmnop run-ai",
        "psql postgres://admin:Hunter2Secret@db.internal:5432/prod",
        "curl -d 'eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U' https://example.com",
        "deploy --password=TopSecretPassword123",
    ];
    for (i, raw) in secret_commands.iter().enumerate() {
        let ts = 1_000 + i64::try_from(i).expect("idx") * 100;
        let _ = db
            .insert_entry(
                &NewHistoryEntry::new(*raw, "/app", "local", "zsh", Some(0), None, ts),
                &policy,
            )
            .expect("insert secret cmd");
    }

    let stored = db.load_all_newest_first().expect("load stored");
    assert_eq!(stored.len(), secret_commands.len());
    let combined: String = stored
        .iter()
        .map(|r| r.command.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    for forbidden in [
        "AKIAIOSFODNN7EXAMPLE",
        "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        "super_secret_bearer_token_999",
        "ghp_1234567890abcdefghijklmnopqrstuv",
        "xoxb-1234567890-abcdefghij",
        "sk-proj-1234567890abcdefghijklmnop",
        "Hunter2Secret",
        "dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
        "TopSecretPassword123",
    ] {
        assert!(
            !combined.contains(forbidden),
            "plaintext secret `{forbidden}` leaked into history store:\n{combined}"
        );
    }
    assert!(combined.contains("[REDACTED"));
}

#[test]
fn shell_history_importers_parse_zsh_bash_fish_pwsh_and_redact_idempotently() {
    // 1. Zsh: extended format + duration + multiline backslash + metafied UTF-8 bytes
    // Metafied `é` (UTF-8: 0xC3 0xA9): 0x83 (0xC3^0x20=0xE3) 0x83 (0xA9^0x20=0x89)
    let mut zsh_bytes = Vec::new();
    zsh_bytes.extend_from_slice(b": 1700000100:3;git commit -m \"caf");
    zsh_bytes.extend_from_slice(&[0x83, 0xC3 ^ 0x20, 0x83, 0xA9 ^ 0x20]);
    zsh_bytes.extend_from_slice(
        b"\"\n: 1700000200:0;docker run \\\n  -it alpine\n: 1700000300:0; private_space_cmd\n: 1700000400:0;export KEY=ghp_1234567890abcdefghijklmnopqrstuv\n",
    );
    let zsh_decoded = unmeta_zsh_bytes(&zsh_bytes);
    let zsh_text = String::from_utf8(zsh_decoded).expect("valid utf8 after unmeta");
    let zsh_entries = parse_zsh_history(&zsh_text);
    assert_eq!(zsh_entries.len(), 4);
    assert_eq!(zsh_entries[0].raw_command, "git commit -m \"café\"");
    assert_eq!(zsh_entries[0].timestamp_ms, Some(1_700_000_100_000));
    assert_eq!(zsh_entries[0].duration_ms, Some(3_000));
    assert_eq!(zsh_entries[1].raw_command, "docker run \n  -it alpine");
    assert_eq!(zsh_entries[2].raw_command, " private_space_cmd");

    // 2. Bash: `#timestamp` lines + plain commands
    let bash_sample =
        "#1700000500\ncargo build --release\n#1700000600\n secret_bash_cmd\nplain_ls\n";
    let bash_entries = parse_bash_history(bash_sample);
    assert_eq!(bash_entries.len(), 3);
    assert_eq!(bash_entries[0].raw_command, "cargo build --release");
    assert_eq!(bash_entries[0].timestamp_ms, Some(1_700_000_500_000));
    assert_eq!(bash_entries[1].raw_command, " secret_bash_cmd");
    assert_eq!(bash_entries[2].raw_command, "plain_ls");
    assert_eq!(bash_entries[2].timestamp_ms, None);

    // 3. Fish: YAML-like `- cmd:` / `when:` + unescaping
    let fish_sample = "- cmd: git log --oneline\n  when: 1700000700\n- cmd: echo a\\\\b\\nline2\n  when: 1700000800\n  paths:\n    - /tmp\nmalformed_line_ignored\n";
    let fish_entries = parse_fish_history(fish_sample);
    assert_eq!(fish_entries.len(), 2);
    assert_eq!(fish_entries[0].raw_command, "git log --oneline");
    assert_eq!(fish_entries[0].timestamp_ms, Some(1_700_000_700_000));
    assert_eq!(fish_entries[1].raw_command, "echo a\\b\nline2");
    assert_eq!(fish_entries[1].timestamp_ms, Some(1_700_000_800_000));

    // 4. PowerShell: backtick continuations
    let pwsh_sample = "Get-Process\r\ncargo test `\r\n  --workspace\r\n";
    let pwsh_entries = parse_powershell_history(pwsh_sample);
    assert_eq!(pwsh_entries.len(), 2);
    assert_eq!(pwsh_entries[0].raw_command, "Get-Process");
    assert_eq!(pwsh_entries[1].raw_command, "cargo test --workspace");

    // End-to-end first-run import on disk (with missing file tolerance + redaction + idempotency)
    let dir = TempDir::new().expect("temp dir");
    let zsh_path = dir.path().join(".zsh_history");
    let bash_path = dir.path().join(".bash_history");
    let fish_path = dir.path().join("fish_history");
    let pwsh_path = dir.path().join("ConsoleHost_history.txt");
    let missing_path = dir.path().join("does_not_exist_history");

    std::fs::write(&zsh_path, &zsh_bytes).expect("write zsh");
    std::fs::write(&bash_path, bash_sample).expect("write bash");
    std::fs::write(&fish_path, fish_sample).expect("write fish");
    std::fs::write(&pwsh_path, pwsh_sample).expect("write pwsh");

    let sources = vec![
        (ShellHistoryKind::Zsh, zsh_path),
        (ShellHistoryKind::Bash, bash_path),
        (ShellHistoryKind::Fish, fish_path),
        (ShellHistoryKind::PowerShell, pwsh_path),
        (ShellHistoryKind::Bash, missing_path),
    ];

    let db = HistoryDatabase::open(dir.path().join("history.redb"), 10_000).expect("open db");
    let policy = HistoryPrivacyPolicy::default();

    let report1 = db
        .run_first_run_import_from(&sources, &policy)
        .expect("first import");
    assert!(report1.performed);
    assert_eq!(report1.files_read, 4);
    // 4 zsh + 3 bash + 2 fish + 2 pwsh = 11 scanned; 2 space-prefixed skipped -> 9 imported!
    assert_eq!(report1.entries_scanned, 11);
    assert_eq!(report1.entries_imported, 9);
    assert_eq!(report1.entries_skipped, 2);

    let all = db.load_all_newest_first().expect("load imported");
    assert_eq!(all.len(), 9);
    assert!(!all.iter().any(|r| r.command.contains("private_space_cmd")));
    assert!(!all.iter().any(|r| r.command.contains("secret_bash_cmd")));
    assert!(
        !all.iter()
            .any(|r| r.command.contains("ghp_1234567890abcdefghijklmnopqrstuv"))
    );
    assert!(
        all.iter()
            .any(|r| r.command.contains("[REDACTED_GITHUB_TOKEN]"))
    );

    // Second invocation MUST be an idempotent no-op!
    let report2 = db
        .run_first_run_import_from(&sources, &policy)
        .expect("second import");
    assert!(!report2.performed);
    assert_eq!(db.count().expect("unchanged count"), 9);

    // Path discovery includes all 4 shells + env overrides cleanly deduplicated
    let discovered = discover_shell_history_paths_from(
        Some(Path::new("/home/dev")),
        Some("/custom/.zsh_history"),
        Some("/home/dev/.config/zsh"),
        Some("/home/dev/.xdg"),
        Some(Path::new("C:\\Users\\dev\\AppData\\Roaming")),
    );
    assert!(discovered.iter().any(|(k, _)| *k == ShellHistoryKind::Zsh));
    assert!(discovered.iter().any(|(k, _)| *k == ShellHistoryKind::Bash));
    assert!(discovered.iter().any(|(k, _)| *k == ShellHistoryKind::Fish));
    assert!(
        discovered
            .iter()
            .any(|(k, _)| *k == ShellHistoryKind::PowerShell)
    );
}

#[test]
fn ghost_text_ranking_prefers_prefix_cwd_boost_frecency_skips_failed_and_alt_screen() {
    let now_ms = 1_700_100_000_000i64;
    let records = vec![
        // Failed command in same CWD must NEVER be suggested
        HistoryRecord {
            id: 1,
            command: "git push --force-broken".to_string(),
            cwd: "/work/pawsh".to_string(),
            host: "local".to_string(),
            shell: "zsh".to_string(),
            exit_code: Some(128),
            duration_ms: Some(40),
            timestamp_ms: now_ms - 1_000,
        },
        // Newer command in ANOTHER directory
        HistoryRecord {
            id: 2,
            command: "git push origin staging".to_string(),
            cwd: "/other/repo".to_string(),
            host: "local".to_string(),
            shell: "zsh".to_string(),
            exit_code: Some(0),
            duration_ms: Some(120),
            timestamp_ms: now_ms - 5_000,
        },
        // Slightly older command in CURRENT directory -> CWD boost wins!
        HistoryRecord {
            id: 3,
            command: "git push origin main".to_string(),
            cwd: "/work/pawsh".to_string(),
            host: "local".to_string(),
            shell: "zsh".to_string(),
            exit_code: Some(0),
            duration_ms: Some(110),
            timestamp_ms: now_ms - 3_600_000,
        },
        // Frequently run command vs one-off older command in same CWD
        HistoryRecord {
            id: 4,
            command: "cargo test --workspace".to_string(),
            cwd: "/work/pawsh".to_string(),
            host: "local".to_string(),
            shell: "zsh".to_string(),
            exit_code: Some(0),
            duration_ms: Some(5_000),
            timestamp_ms: now_ms - 60_000,
        },
        HistoryRecord {
            id: 5,
            command: "cargo test --workspace".to_string(),
            cwd: "/work/pawsh".to_string(),
            host: "local".to_string(),
            shell: "zsh".to_string(),
            exit_code: Some(0),
            duration_ms: Some(4_800),
            timestamp_ms: now_ms - 30_000,
        },
        HistoryRecord {
            id: 6,
            command: "cargo test --doc".to_string(),
            cwd: "/work/pawsh".to_string(),
            host: "local".to_string(),
            shell: "zsh".to_string(),
            exit_code: Some(0),
            duration_ms: Some(2_000),
            timestamp_ms: now_ms - 86_400_000 * 20,
        },
    ];

    // 1. CWD boost wins over newer command from another directory, and failed command is skipped!
    let suggestion = compute_ghost_suggestion(
        &records,
        &GhostTextContext {
            prompt_input: "git push",
            cursor_at_end: true,
            in_alt_screen: false,
            cwd: Some("/work/pawsh"),
            host: Some("local"),
            now_ms,
        },
    )
    .expect("ghost suggestion");
    assert_eq!(suggestion.full_command, "git push origin main");
    assert_eq!(suggestion.suffix, " origin main");
    assert!(suggestion.matched_cwd);

    // 2. Prefix that ONLY matches a failed command returns None!
    assert!(
        compute_ghost_suggestion(
            &records,
            &GhostTextContext {
                prompt_input: "git push --force",
                cursor_at_end: true,
                in_alt_screen: false,
                cwd: Some("/work/pawsh"),
                host: Some("local"),
                now_ms,
            },
        )
        .is_none()
    );

    // 3. Frecency prefers frequent + recent `cargo test --workspace` over old `cargo test --doc`
    let cargo_sugg = compute_ghost_suggestion(
        &records,
        &GhostTextContext {
            prompt_input: "cargo t",
            cursor_at_end: true,
            in_alt_screen: false,
            cwd: Some("/work/pawsh"),
            host: Some("local"),
            now_ms,
        },
    )
    .expect("cargo suggestion");
    assert_eq!(cargo_sugg.full_command, "cargo test --workspace");
    assert_eq!(cargo_sugg.suffix, "est --workspace");

    // 4. Alt-screen and mid-line cursor suppress ghost text completely!
    assert!(
        compute_ghost_suggestion(
            &records,
            &GhostTextContext {
                prompt_input: "git push",
                cursor_at_end: true,
                in_alt_screen: true,
                cwd: Some("/work/pawsh"),
                host: Some("local"),
                now_ms,
            },
        )
        .is_none()
    );
    assert!(
        compute_ghost_suggestion(
            &records,
            &GhostTextContext {
                prompt_input: "git push",
                cursor_at_end: false,
                in_alt_screen: false,
                cwd: Some("/work/pawsh"),
                host: Some("local"),
                now_ms,
            },
        )
        .is_none()
    );

    // 5. Word-by-word acceptance helper (`Alt+Right`)
    assert_eq!(next_ghost_word(" origin main"), " origin");
    assert_eq!(next_ghost_word(" main"), " main");
    assert_eq!(next_ghost_word("est --workspace"), "est");
    assert_eq!(next_ghost_word(" /usr/local/bin"), " /");
    assert_eq!(next_ghost_word("usr/local/bin"), "usr/");
    assert_eq!(next_ghost_word(""), "");
}

#[test]
fn ctrl_r_fuzzy_search_supports_all_four_filters_and_utf8_highlights() {
    let day = 86_400_000i64;
    let now_ms = 1_700_000_000_000i64 - (1_700_000_000_000i64 % day) + 12 * 3_600_000;

    let records = vec![
        HistoryRecord {
            id: 1,
            command: "kubectl get pods -n prod".to_string(),
            cwd: "/srv/k8s".to_string(),
            host: "prod-bastion".to_string(),
            shell: "bash".to_string(),
            exit_code: Some(0),
            duration_ms: Some(320),
            timestamp_ms: now_ms - 60_000, // Today
        },
        HistoryRecord {
            id: 2,
            command: "kubectl delete pod bad-api".to_string(),
            cwd: "/srv/k8s".to_string(),
            host: "prod-bastion".to_string(),
            shell: "bash".to_string(),
            exit_code: Some(1),
            duration_ms: Some(90),
            timestamp_ms: now_ms - 3 * day, // Last 7 days
        },
        HistoryRecord {
            id: 3,
            command: "cargo test -p pawsh-core".to_string(),
            cwd: "/home/dev/pawsh".to_string(),
            host: "local".to_string(),
            shell: "zsh".to_string(),
            exit_code: Some(101),
            duration_ms: Some(4_200),
            timestamp_ms: now_ms - 15 * day, // Last 30 days
        },
        HistoryRecord {
            id: 4,
            command: "echo 你好世界 pawsh".to_string(),
            cwd: "/home/dev/pawsh".to_string(),
            host: "local".to_string(),
            shell: "zsh".to_string(),
            exit_code: Some(0),
            duration_ms: Some(5),
            timestamp_ms: now_ms - 45 * day, // Older than 30 days
        },
    ];

    // 1. Multi-token fuzzy match + valid UTF-8 highlight byte slices
    let fuzzy = search_history(
        &records,
        "kctl prod",
        &HistoryFilter {
            now_ms,
            ..HistoryFilter::default()
        },
        20,
    );
    assert_eq!(fuzzy.len(), 1);
    assert_eq!(fuzzy[0].record.id, 1);
    assert_ne!(fuzzy[0].match_ranges, [] as [std::ops::Range<usize>; 0]);
    for range in &fuzzy[0].match_ranges {
        assert!(fuzzy[0].record.command.is_char_boundary(range.start));
        assert!(fuzzy[0].record.command.is_char_boundary(range.end));
    }

    // CJK UTF-8 highlighting safety
    let cjk = search_history(
        &records,
        "你好",
        &HistoryFilter {
            now_ms,
            ..HistoryFilter::default()
        },
        20,
    );
    assert_eq!(cjk.len(), 1);
    assert_eq!(
        &cjk[0].record.command[cjk[0].match_ranges[0].clone()],
        "你好"
    );

    // 2. Directory filter ("This directory")
    let by_cwd = search_history(
        &records,
        "",
        &HistoryFilter {
            cwd: Some("/srv/k8s/".to_string()),
            now_ms,
            ..HistoryFilter::default()
        },
        20,
    );
    assert_eq!(by_cwd.len(), 2);

    // 3. Host filter ("This host")
    let by_host = search_history(
        &records,
        "",
        &HistoryFilter {
            host: Some("local".to_string()),
            now_ms,
            ..HistoryFilter::default()
        },
        20,
    );
    assert_eq!(by_host.len(), 2);
    assert!(by_host.iter().all(|m| m.record.host == "local"));

    // 4. Failed only filter (`exit_code != Some(0)`)
    let failed = search_history(
        &records,
        "",
        &HistoryFilter {
            failed_only: true,
            now_ms,
            ..HistoryFilter::default()
        },
        20,
    );
    assert_eq!(failed.len(), 2);
    assert!(failed.iter().all(|m| m.record.is_failed()));

    // 5. Date filters: Today / Last7Days / Last30Days / All
    let today = search_history(
        &records,
        "",
        &HistoryFilter {
            date: HistoryDateFilter::Today,
            now_ms,
            ..HistoryFilter::default()
        },
        20,
    );
    assert_eq!(today.len(), 1);
    assert_eq!(today[0].record.id, 1);

    let week = search_history(
        &records,
        "",
        &HistoryFilter {
            date: HistoryDateFilter::Last7Days,
            now_ms,
            ..HistoryFilter::default()
        },
        20,
    );
    assert_eq!(week.len(), 2);

    let month = search_history(
        &records,
        "",
        &HistoryFilter {
            date: HistoryDateFilter::Last30Days,
            now_ms,
            ..HistoryFilter::default()
        },
        20,
    );
    assert_eq!(month.len(), 3);
}

#[tokio::test]
async fn history_service_handles_concurrent_background_access_and_idempotent_sync_merge() {
    let dir_a = TempDir::new().expect("temp dir A");
    let dir_b = TempDir::new().expect("temp dir B");
    let handle = tokio::runtime::Handle::current();

    let mut cfg_a = HistoryServiceConfig::new(
        dir_a.path().join("history.redb"),
        1_000,
        HistoryPrivacyPolicy::default(),
    );
    cfg_a.import_shell_history_on_first_run = false;

    let mut cfg_b = HistoryServiceConfig::new(
        dir_b.path().join("history.redb"),
        1_000,
        HistoryPrivacyPolicy::default(),
    );
    cfg_b.import_shell_history_on_first_run = false;

    let svc_a = HistoryService::start(cfg_a, &handle);
    let svc_b = HistoryService::start(cfg_b, &handle);
    svc_a.wait_ready().await;
    svc_b.wait_ready().await;

    // Concurrent background writes + concurrent reads on machine A
    let mut tasks = Vec::new();
    for t in 0..4usize {
        let svc = Arc::clone(&svc_a);
        tasks.push(tokio::spawn(async move {
            for i in 0..10usize {
                let ts = 1_700_000_000_000 + i64::try_from(t * 100 + i).expect("idx") * 1_000;
                assert!(svc.record_async(NewHistoryEntry::new(
                    format!("worker-{t} step-{i}"),
                    "/proj",
                    "machine-a",
                    "zsh",
                    Some(0),
                    Some(10),
                    ts,
                )));
                let _ = svc.search("worker", &HistoryFilter::default(), 5);
            }
        }));
    }
    for task in tasks {
        task.await.expect("join worker task");
    }
    svc_a.flush().await.expect("flush A");
    assert_eq!(svc_a.cached_len(), 40);

    // Record a distinct command on machine B
    assert!(svc_b.record_async(NewHistoryEntry::new(
        "deploy-b --env staging",
        "/srv",
        "machine-b",
        "bash",
        Some(0),
        Some(200),
        1_700_000_500_000,
    )));
    svc_b.flush().await.expect("flush B");
    assert_eq!(svc_b.cached_len(), 1);

    // Export from A -> merge into B (first time inserts 40, second time deduplicates all 40!)
    let snap_a = svc_a
        .export_sync_snapshot(MAX_SYNC_HISTORY_RECORDS, 1_700_001_000_000)
        .await
        .expect("export A");
    assert_eq!(snap_a.records.len(), 40);

    let merge1 = svc_b
        .merge_sync_snapshot(snap_a.clone())
        .await
        .expect("merge 1");
    assert_eq!(merge1.inserted, 40);
    assert_eq!(merge1.deduplicated, 0);
    assert_eq!(svc_b.cached_len(), 41);

    let merge2 = svc_b.merge_sync_snapshot(snap_a).await.expect("merge 2");
    assert_eq!(merge2.inserted, 0);
    assert_eq!(merge2.deduplicated, 40);
    assert_eq!(svc_b.cached_len(), 41);

    // Corrupted sync snapshot is rejected explicitly
    let bad_snap = HistorySyncSnapshot {
        schema_version: 99,
        exported_at_ms: 0,
        records: Vec::new(),
    };
    assert!(matches!(
        svc_b.merge_sync_snapshot(bad_snap).await,
        Err(HistoryStoreError::InvalidSyncPayload(_))
    ));
}

#[tokio::test]
async fn wait_ready_never_misses_wakeup_under_concurrent_startup() {
    let dir = TempDir::new().expect("tempdir");
    let handle = tokio::runtime::Handle::current();

    for i in 0..24 {
        let mut cfg = HistoryServiceConfig::new(
            dir.path().join(format!("race-{i}.redb")),
            1_000,
            HistoryPrivacyPolicy::default(),
        );
        cfg.import_shell_history_on_first_run = false;
        let svc = HistoryService::start(cfg, &handle);

        let mut waiters = Vec::with_capacity(4);
        for _ in 0..4 {
            let s = Arc::clone(&svc);
            waiters.push(tokio::spawn(async move {
                s.wait_ready().await;
            }));
        }
        for w in waiters {
            tokio::time::timeout(std::time::Duration::from_secs(5), w)
                .await
                .expect("wait_ready must never hang on lost wakeup")
                .expect("waiter task must not panic");
        }
        assert!(svc.is_ready());
    }

    // When HistoryDatabase::open fails (e.g., target path is an existing directory),
    // wait_ready still finishes and delete_entry/clear_all surface WorkerClosed explicitly.
    let mut bad_cfg = HistoryServiceConfig::new(
        dir.path().to_path_buf(),
        1_000,
        HistoryPrivacyPolicy::default(),
    );
    bad_cfg.import_shell_history_on_first_run = false;
    let bad_svc = HistoryService::start(bad_cfg, &handle);
    tokio::time::timeout(std::time::Duration::from_secs(5), bad_svc.wait_ready())
        .await
        .expect("wait_ready must settle even if DB open fails");
    assert!(matches!(
        bad_svc.delete_entry(1).await,
        Err(HistoryStoreError::WorkerClosed)
    ));
    assert!(matches!(
        bad_svc.clear_all().await,
        Err(HistoryStoreError::WorkerClosed)
    ));
}
