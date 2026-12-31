use super::*;
use pawsh_config::SidePanelDock;
use pawsh_core::{
    HistoryDateFilter, HistoryPrivacyPolicy, HistoryRecord, HistoryService, Locale, SessionId,
    SessionTarget, TransportError,
};
use pawsh_plugin_api::{
    CommandRegistry, HostAction, PanelDockRegistry, PluginHost, PluginsConfig, RemoteCommandRunner,
    ServiceRegistry,
};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

fn rec(
    id: u64,
    command: &str,
    cwd: &str,
    host: &str,
    shell: &str,
    exit_code: Option<i32>,
    timestamp_ms: i64,
) -> HistoryRecord {
    HistoryRecord {
        id,
        command: command.to_string(),
        cwd: cwd.to_string(),
        host: host.to_string(),
        shell: shell.to_string(),
        exit_code,
        duration_ms: Some(120),
        timestamp_ms,
    }
}

struct MockRemoteRunner {
    supported: SessionId,
    output: Result<String, String>,
}

impl RemoteCommandRunner for MockRemoteRunner {
    fn supports_session(&self, session_id: SessionId) -> bool {
        session_id == self.supported
    }

    fn exec<'a>(
        &'a self,
        session_id: SessionId,
        _command: &'a str,
        _timeout: Duration,
    ) -> Pin<Box<dyn Future<Output = Result<String, TransportError>> + Send + 'a>> {
        let supported = session_id == self.supported;
        let out = self.output.clone();
        Box::pin(async move {
            if !supported {
                return Err(TransportError::Unsupported("not connected".to_string()));
            }
            out.map_err(TransportError::Other)
        })
    }
}

#[test]
fn i18n_en_and_zh_cn_catalogs_are_valid_and_complete() {
    pawsh_core::assert_catalog_valid!(HistoryPanelKey);
    pawsh_core::assert_catalog_valid!(HistoryPanelCmdKey);

    let reg = pawsh_core::I18nRegistry::with_core_bundles(Locale::En);
    reg.register_bundles(&PluginId::new(PLUGIN_ID), HISTORY_PANEL_BUNDLES);
    assert_eq!(reg.msg(HistoryPanelKey::PanelTitle), "History");
    assert_eq!(
        reg.msg(HistoryPanelKey::TooltipMoveLeft),
        "Move panel to Left"
    );
    assert_eq!(
        reg.msg(HistoryPanelKey::TooltipMoveRight),
        "Move panel to Right"
    );

    reg.set_locale(Locale::ZhCn);
    assert_eq!(reg.msg(HistoryPanelKey::PanelTitle), "命令历史");
    assert_eq!(reg.msg(HistoryPanelKey::TooltipMoveLeft), "移至左侧边栏");
    assert_eq!(reg.msg(HistoryPanelKey::TooltipMoveRight), "移至右侧边栏");
}

#[test]
fn config_roundtrips_and_clamps_bounds() {
    let raw: toml::Value = toml::from_str(
        r#"
default_dock = "left"
default_scope = "remote"
max_visible_rows = 50000
allow_remote_fetch = false
panel_width_px = 999.0
"#,
    )
    .unwrap();
    let cfg = HistoryPanelConfig::from_toml(Some(&raw));
    assert_eq!(cfg.default_dock, SidePanelDock::Left);
    assert_eq!(cfg.default_scope, HistoryScopeFilter::Remote);
    assert_eq!(cfg.max_visible_rows, MAX_VISIBLE_ROWS);
    assert!(!cfg.allow_remote_fetch);
    assert_eq!(cfg.panel_width_px, MAX_PANEL_WIDTH_PX);

    let encoded = cfg.to_toml();
    let decoded = HistoryPanelConfig::from_toml(Some(&encoded));
    assert_eq!(decoded, cfg);
}

#[test]
fn local_remote_host_cwd_failed_date_and_fuzzy_filtering_work() {
    let now_ms = 1_750_000_000_000_i64;
    let day_ms = 86_400_000_i64;
    let records = vec![
        rec(
            1,
            "cargo test --workspace",
            "/Users/dev/pawsh",
            "local",
            "zsh",
            Some(0),
            now_ms - 60_000,
        ),
        rec(
            2,
            "git status -sb",
            "/Users/dev/pawsh",
            "",
            "bash",
            Some(0),
            now_ms - 2 * day_ms,
        ),
        rec(
            3,
            "systemctl status nginx",
            "/etc/nginx",
            "prod-api-01",
            "bash",
            Some(0),
            now_ms - 30_000,
        ),
        rec(
            4,
            "kubectl rollout status deploy/api",
            "/srv/app",
            "prod-api-01",
            "zsh",
            Some(1),
            now_ms - 10 * day_ms,
        ),
        rec(
            5,
            "docker ps -a",
            "/opt/work",
            "staging-box",
            "fish",
            Some(127),
            now_ms - 40 * day_ms,
        ),
    ];

    let remote_ctx = ActiveSessionContext {
        session_id: Some(SessionId::new()),
        is_local: false,
        is_remote: true,
        host_label: Some("prod-api-01".to_string()),
        transport_id: Some("ssh".to_string()),
        shell_name: Some("bash".to_string()),
        cwd: Some("/etc/nginx".to_string()),
        can_fetch_remote: true,
    };

    // Local only
    let local = query_history_panel_records(
        &records,
        "",
        HistoryScopeFilter::Local,
        HistoryDateFilter::All,
        &remote_ctx,
        now_ms,
        50,
    );
    assert_eq!(
        local.iter().map(|m| m.record.id).collect::<Vec<_>>(),
        vec![1, 2]
    );

    // Remote only
    let remote = query_history_panel_records(
        &records,
        "",
        HistoryScopeFilter::Remote,
        HistoryDateFilter::All,
        &remote_ctx,
        now_ms,
        50,
    );
    assert_eq!(
        remote.iter().map(|m| m.record.id).collect::<Vec<_>>(),
        vec![3, 4, 5]
    );

    // This Host (prod-api-01)
    let this_host = query_history_panel_records(
        &records,
        "",
        HistoryScopeFilter::ThisHost,
        HistoryDateFilter::All,
        &remote_ctx,
        now_ms,
        50,
    );
    assert_eq!(
        this_host.iter().map(|m| m.record.id).collect::<Vec<_>>(),
        vec![3, 4]
    );

    // This CWD (/etc/nginx)
    let this_cwd = query_history_panel_records(
        &records,
        "",
        HistoryScopeFilter::ThisCwd,
        HistoryDateFilter::All,
        &remote_ctx,
        now_ms,
        50,
    );
    assert_eq!(
        this_cwd.iter().map(|m| m.record.id).collect::<Vec<_>>(),
        vec![3]
    );

    // Failed only
    let failed = query_history_panel_records(
        &records,
        "",
        HistoryScopeFilter::FailedOnly,
        HistoryDateFilter::All,
        &remote_ctx,
        now_ms,
        50,
    );
    assert_eq!(
        failed.iter().map(|m| m.record.id).collect::<Vec<_>>(),
        vec![4, 5]
    );

    // Date filter (Last7Days) + fuzzy query
    let recent_fuzzy = query_history_panel_records(
        &records,
        "sys nginx",
        HistoryScopeFilter::All,
        HistoryDateFilter::Last7Days,
        &remote_ctx,
        now_ms,
        50,
    );
    assert_eq!(
        recent_fuzzy.iter().map(|m| m.record.id).collect::<Vec<_>>(),
        vec![3]
    );
    assert_ne!(recent_fuzzy[0].match_ranges.len(), 0);

    // Local active session with ThisHost matches local records (including empty-host imports)
    let local_ctx = ActiveSessionContext {
        session_id: Some(SessionId::new()),
        is_local: true,
        is_remote: false,
        host_label: Some("local".to_string()),
        transport_id: Some("local".to_string()),
        shell_name: Some("zsh".to_string()),
        cwd: Some("/Users/dev/pawsh".to_string()),
        can_fetch_remote: false,
    };
    let this_local = query_history_panel_records(
        &records,
        "",
        HistoryScopeFilter::ThisHost,
        HistoryDateFilter::All,
        &local_ctx,
        now_ms,
        50,
    );
    assert_eq!(
        this_local.iter().map(|m| m.record.id).collect::<Vec<_>>(),
        vec![1, 2]
    );
}

#[test]
fn remote_fetch_script_is_read_only_and_bounded_to_2_mib() {
    let cmd = build_remote_history_fetch_command();
    assert!(cmd.contains("2097152"));
    assert!(cmd.contains(".zsh_history"));
    assert!(cmd.contains(".bash_history"));
    assert!(cmd.contains("fish_history"));
    assert!(cmd.contains("HISTFILE"));
    assert!(!cmd.contains("rm "));
    assert!(!cmd.contains("chmod "));
    assert!(!cmd.contains("tee "));

    // Verify defensive 2 MiB tail truncation drops leading partial line safely.
    let mut big = vec![b'a'; MAX_REMOTE_FETCH_BYTES + 1024];
    big[1050] = b'\n';
    let (tail, truncated) = truncate_remote_payload_tail(&big, MAX_REMOTE_FETCH_BYTES);
    assert!(truncated);
    assert!(tail.len() <= MAX_REMOTE_FETCH_BYTES);
    assert_eq!(tail.len(), big.len() - 1051);
}

#[test]
fn remote_fetch_parser_scrubs_secrets_skips_space_tags_host_and_dedups_idempotently() {
    let raw_output = concat!(
        "===PAWSH_HIST:zsh===\n",
        ": 1750000100:2;export GITHUB_TOKEN=ghp_1234567890abcdef1234567890abcdef1234\n",
        ": 1750000110:0; secret_leading_space_cmd\n",
        ": 1750000120:0;sudo systemctl restart api\n",
        ": 1750000130:0;mysql -psecretpassword prod\n",
        "===PAWSH_HIST:bash===\n",
        "#1750000200\n",
        "curl -H 'Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U' https://api.internal\n",
        "ls -la /var/log\n",
        "===PAWSH_HIST:fish===\n",
        "- cmd: journalctl -u nginx -n 50\n",
        "  when: 1750000300\n",
    );

    let policy = HistoryPrivacyPolicy::new_lossy(true, true, &[r"^mysql\s+-p".to_string()]);
    let now_ms = 1_750_000_500_000_i64;
    let parsed =
        parse_and_redact_remote_output(raw_output.as_bytes(), "prod-api-01", &policy, &[], now_ms);

    assert!(!parsed.truncated);
    assert_eq!(parsed.scanned, 7);
    // Leading-space cmd + mysql exclude regex skipped
    assert_eq!(parsed.skipped_privacy, 2);
    assert_eq!(parsed.records.len(), 5);

    // Every record must be tagged with `prod-api-01` and contain zero raw secret tokens.
    for r in &parsed.records {
        assert_eq!(r.host, "prod-api-01");
        assert!(
            !r.command.contains("ghp_1234567890"),
            "GitHub token must be redacted: {}",
            r.command
        );
        assert!(
            !r.command.contains("dozjgNryP4J3jVmNHl0w5N"),
            "JWT bearer token must be redacted: {}",
            r.command
        );
        assert!(
            !r.command.contains("secret_leading_space_cmd"),
            "leading-space command must be excluded"
        );
        assert!(
            !r.command.contains("mysql -p"),
            "exclude regex must filter mysql -p"
        );
    }

    assert!(
        parsed
            .records
            .iter()
            .any(|r| r.shell == "zsh" && r.command == "sudo systemctl restart api")
    );
    assert!(
        parsed
            .records
            .iter()
            .any(|r| r.shell == "bash" && r.command == "ls -la /var/log")
    );
    assert!(
        parsed
            .records
            .iter()
            .any(|r| r.shell == "fish" && r.command == "journalctl -u nginx -n 50")
    );

    // End-to-end idempotent merge into HistoryService + error surfacing check.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let sid = SessionId::new();
    let history_svc = HistoryService::in_memory_seeded(Vec::new());
    let runner: Arc<dyn RemoteCommandRunner> = Arc::new(MockRemoteRunner {
        supported: sid,
        output: Ok(raw_output.to_string()),
    });

    let first = rt
        .block_on(fetch_and_merge_remote_history(
            Arc::clone(&runner),
            Arc::clone(&history_svc),
            sid,
            "prod-api-01".to_string(),
            policy.clone(),
            now_ms,
        ))
        .expect("first remote fetch");
    assert_eq!(first.inserted, 5);
    assert_eq!(history_svc.cached_len(), 5);

    // Second fetch (even at a later timestamp!) must insert ZERO duplicates (100% idempotent,
    // including un-timestamped bash lines!).
    let second = rt
        .block_on(fetch_and_merge_remote_history(
            Arc::clone(&runner),
            Arc::clone(&history_svc),
            sid,
            "prod-api-01".to_string(),
            policy.clone(),
            now_ms + 60_000,
        ))
        .expect("second remote fetch");
    assert_eq!(second.inserted, 0);
    assert_eq!(second.deduplicated, 5);
    assert_eq!(history_svc.cached_len(), 5);

    // Failing runner must surface a clear error (never silently swallowed).
    let failing_runner: Arc<dyn RemoteCommandRunner> = Arc::new(MockRemoteRunner {
        supported: sid,
        output: Err("channel open timeout".to_string()),
    });
    let err = rt
        .block_on(fetch_and_merge_remote_history(
            failing_runner,
            Arc::clone(&history_svc),
            sid,
            "prod-api-01".to_string(),
            policy,
            now_ms,
        ))
        .expect_err("expected error on exec failure");
    assert!(err.to_string().contains("channel open timeout"));
}

#[test]
fn insert_and_run_actions_strip_newlines_and_route_through_command_guard() {
    let sid = SessionId::new();
    let insert = build_insert_action(sid, "echo hello\r\n").expect("insert action");
    match insert {
        HostAction::InsertTerminalCommand {
            session_id,
            command,
        } => {
            assert_eq!(session_id, sid);
            assert_eq!(command, "echo hello");
        }
        other => panic!("expected InsertTerminalCommand, got {other:?}"),
    }

    // Multiline command strips trailing CR/LF so Insert never auto-executes!
    let multiline = build_insert_action(sid, "for i in 1 2; do\necho $i\ndone\n").unwrap();
    match multiline {
        HostAction::InsertTerminalCommand { command, .. } => {
            assert!(!command.ends_with('\n'));
            assert!(!command.ends_with('\r'));
        }
        other => panic!("expected InsertTerminalCommand, got {other:?}"),
    }

    // Run MUST ALWAYS emit `ExecuteGuardedCommand` so env-isolation guard evaluates it.
    let run = build_guarded_run_action(sid, "rm -rf /tmp/staging\n").expect("run action");
    match run {
        HostAction::ExecuteGuardedCommand {
            session_id,
            command,
        } => {
            assert_eq!(session_id, sid);
            assert_eq!(command, "rm -rf /tmp/staging");
        }
        other => panic!("expected ExecuteGuardedCommand, got {other:?}"),
    }
}

#[gpui_kit::test]
fn dock_toggle_message_dispatches_toggle_and_set_plugin_panel_dock(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (domain, mut ui) = create_plugin();
    let mut host = PluginHost::new();
    let pid = host.register(domain).unwrap();
    host.activate_plugin(&pid, &PluginsConfig::default(), &PathBuf::from("/tmp"))
        .unwrap();

    assert!(ui.supports_panel_dock_switch());
    assert_eq!(ui.default_panel_dock(), Some(SidePanelDock::Right));
    assert!(ui.provides_own_panel_dock_control());

    let win = cx.add_window(|_, _| gpui_kit::EmptyView);
    gpui_kit::AppContext::update_window(cx, win.into(), |_, window, cx| {
        let _ = ui.on_activate(None, &PathBuf::from("/tmp"), window, cx);

        let toggle_actions =
            ui.handle_message(Box::new(HistoryPanelMessage::ToggleDockSide), window, cx);
        assert!(toggle_actions.iter().any(|a| matches!(
            a,
            HostAction::TogglePluginPanelDock(id) if id.as_str() == PLUGIN_ID
        )));

        let left_actions = ui.handle_message(
            Box::new(HistoryPanelMessage::SetDockSide(SidePanelDock::Left)),
            window,
            cx,
        );
        assert!(left_actions.iter().any(|a| matches!(
            a,
            HostAction::SetPluginPanelDock { plugin_id, dock }
                if plugin_id.as_str() == PLUGIN_ID && *dock == SidePanelDock::Left
        )));

        let settings_actions = ui.handle_message(
            Box::new(HistoryPanelMessage::SetDefaultDock(SidePanelDock::Left)),
            window,
            cx,
        );
        assert!(settings_actions.iter().any(|a| matches!(
            a,
            HostAction::SetPluginPanelDock { plugin_id, dock }
                if plugin_id.as_str() == PLUGIN_ID && *dock == SidePanelDock::Left
        )));
        // Core's `ui.plugin_panel_docks` is the single source of truth; static default stays Right.
        assert_eq!(ui.default_panel_dock(), Some(SidePanelDock::Right));

        // Verify hot-disable clears UI state cleanly.
        let _ = ui.handle_message(Box::new(HistoryPanelMessage::OpenPanel), window, cx);
        let deact = ui.on_deactivate(window, cx);
        assert!(
            deact
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
    })
    .unwrap();

    // Verify PanelDockRegistry integrates cleanly with WorkspaceRenderView::effective_panel_dock.
    let services = ServiceRegistry::new();
    let dock_reg = Arc::new(PanelDockRegistry::new());
    dock_reg.set(PLUGIN_ID, SidePanelDock::Left);
    services.register_core(dock_reg);
    let commands = CommandRegistry::new();
    let theme = Arc::new(pawsh_ui::ResolvedTheme::resolve(
        &pawsh_core::ThemePalette::core_default(),
        &pawsh_core::SurfaceStyle::core_opaque(),
    ));
    let motion = MotionPolicy::instant();
    let i18n = Arc::new(pawsh_core::I18nRegistry::new().snapshot());
    let term = pawsh_config::TerminalSettings::default();
    let view = WorkspaceRenderView {
        window_id: pawsh_core::WindowId::new(),
        theme: &theme,
        motion: &motion,
        i18n: &i18n,
        system_tone: pawsh_core::ThemeTone::Dark,
        system_accent: None,
        terminal_settings: &term,
        active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
        chrome_layout: pawsh_ui::ChromeLayoutState::default(),
        tabs: &[],
        active_tab: pawsh_core::TabId::new(),
        active_pane: None,
        active_session: None,
        active_cursor: None,
        active_env_style: None,
        all_sessions: &[],
        zoomed_pane: None,
        font_zoom_percent: Some(100),
        window_focused: true,
        viewport_size: gpui_kit::size(gpui_kit::px(1000.0), gpui_kit::px(700.0)),
        active_overlay: None,
        active_popover: None,
        settings_open: false,
        active_settings_tab: None,
        active_settings_sub_section: None,
        settings_highlight_anchor: None,
        mcp_server_enabled: false,
        reduce_motion: false,
        commands: &commands,
        quick_connect: &[],
        plugin_descriptors: &[],
        services: &services,
    };
    assert_eq!(
        view.effective_panel_dock(PLUGIN_ID, SidePanelDock::Right),
        SidePanelDock::Left
    );

    // Verify local vs remote target host label helper.
    let local_t = SessionTarget::local_default();
    assert_eq!(host_label_for_target(&local_t), "local");
    let mut remote_t = SessionTarget::custom("ssh", "prod-api-01", &serde_json::Value::Null)
        .expect("custom target");
    remote_t.env_tag = Some("prod".to_string());
    assert_eq!(host_label_for_target(&remote_t), "prod-api-01");
}

#[test]
fn remote_fetch_leading_markerless_zsh_tail_does_not_contaminate_bash_section() {
    let now_ms = 1_750_000_000_000_i64;
    let policy = HistoryPrivacyPolicy::default();

    // Simulate a 2 MiB tail truncation that sliced off `===PAWSH_HIST:zsh===`, leaving
    // marker-less Zsh extended-history entries immediately before `===PAWSH_HIST:bash===`.
    let raw = concat!(
        ": 1710000001:0;git status\n",
        ": 1710000002:0;cargo test\n",
        "===PAWSH_HIST:bash===\n",
        "ls -la\n",
        "pwd\n",
    );

    let parsed =
        parse_and_redact_remote_output(raw.as_bytes(), "prod-api-01", &policy, &[], now_ms);
    let zsh_cmds: Vec<(&str, i64)> = parsed
        .records
        .iter()
        .filter(|r| r.shell == "zsh")
        .map(|r| (r.command.as_str(), r.timestamp_ms))
        .collect();
    let bash_cmds: Vec<&str> = parsed
        .records
        .iter()
        .filter(|r| r.shell == "bash")
        .map(|r| r.command.as_str())
        .collect();

    assert!(
        zsh_cmds.contains(&("git status", 1_710_000_001_000)),
        "marker-less leading Zsh entry should be parsed with Zsh parser and timestamp: {zsh_cmds:?}"
    );
    assert!(
        zsh_cmds.contains(&("cargo test", 1_710_000_002_000)),
        "second marker-less leading Zsh entry should be parsed with Zsh parser: {zsh_cmds:?}"
    );
    assert!(bash_cmds.contains(&"ls -la"));
    assert!(bash_cmds.contains(&"pwd"));
    assert!(
        !bash_cmds.iter().any(|c| c.contains(": 171000000")),
        "leading Zsh bytes must never leak into the following Bash section: {bash_cmds:?}"
    );
}

#[gpui_kit::test]
fn search_focus_releases_on_pane_tab_change_insert_run_and_enter_keys(
    cx: &mut gpui_kit::TestAppContext,
) {
    let (domain, mut ui) = create_plugin();
    let mut host = PluginHost::new();
    let now_ms = 1_750_000_000_000_i64;
    let svc = HistoryService::in_memory_seeded(vec![rec(
        1,
        "kubectl get pods -n prod",
        "/srv/app",
        "local",
        "zsh",
        Some(0),
        now_ms - 5_000,
    )]);
    host.services().register_core(svc);
    let pid = host.register(domain).unwrap();
    host.activate_plugin(&pid, &PluginsConfig::default(), &PathBuf::from("/tmp"))
        .unwrap();

    let sid = SessionId::new();
    let pane_id = pawsh_core::PaneId::new();
    let tab_id = pawsh_core::TabId::new();
    let commands = CommandRegistry::new();
    let theme = Arc::new(pawsh_ui::ResolvedTheme::resolve(
        &pawsh_core::ThemePalette::core_default(),
        &pawsh_core::SurfaceStyle::core_opaque(),
    ));
    let motion = MotionPolicy::instant();
    let i18n = Arc::new(pawsh_core::I18nRegistry::new().snapshot());
    let term = pawsh_config::TerminalSettings::default();
    let active_summary = pawsh_ui::SessionSummary {
        id: sid,
        target: SessionTarget::local_default(),
        title: "zsh".to_string(),
        detail_text: Some("/srv/app".to_string()),
        connection_state: pawsh_core::ConnectionState::Connected,
        size: pawsh_core::TerminalSize::default(),
    };

    let win = cx.add_window(|_, _| gpui_kit::EmptyView);
    gpui_kit::AppContext::update_window(cx, win.into(), |_, window, cx| {
        let _ = ui.on_activate(None, &PathBuf::from("/tmp"), window, cx);
        macro_rules! view_for {
            ($services:expr) => {
                WorkspaceRenderView {
                    window_id: pawsh_core::WindowId::new(),
                    theme: &theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: pawsh_core::ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &term,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: tab_id,
                    active_pane: Some(pane_id),
                    active_session: Some(&active_summary),
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: Some(100),
                    window_focused: true,
                    viewport_size: gpui_kit::size(gpui_kit::px(1000.0), gpui_kit::px(700.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: $services,
                }
            };
        }

        // Opening the History panel focuses the search input.
        let _ = ui.handle_message(Box::new(HistoryPanelMessage::OpenPanel), window, cx);
        assert!(ui.wants_input(&view_for!(host.services())));

        // 1. Clicking back into the terminal pane (`ActivePaneChanged`) releases search focus.
        let _ = host.dispatch_host_event(&HostEvent::ActivePaneChanged(pane_id));
        assert!(
            !ui.wants_input(&view_for!(host.services())),
            "ActivePaneChanged must release History search focus"
        );

        // 2. Switching tabs (`ActiveTabChanged`) releases search focus.
        let _ = ui.handle_message(Box::new(HistoryPanelMessage::FocusSearch(true)), window, cx);
        assert!(ui.wants_input(&view_for!(host.services())));
        let _ = host.dispatch_host_event(&HostEvent::ActiveTabChanged(tab_id));
        assert!(
            !ui.wants_input(&view_for!(host.services())),
            "ActiveTabChanged must release History search focus"
        );

        // 3. Clicking Insert (`InsertCommand`) emits InsertTerminalCommand and releases focus.
        let _ = ui.handle_message(Box::new(HistoryPanelMessage::FocusSearch(true)), window, cx);
        assert!(ui.wants_input(&view_for!(host.services())));
        let ins_actions = ui.handle_message(
            Box::new(HistoryPanelMessage::InsertCommand {
                session_id: sid,
                command: "kubectl get pods -n prod".to_string(),
            }),
            window,
            cx,
        );
        assert!(ins_actions.iter().any(|a| matches!(
            a,
            HostAction::InsertTerminalCommand { session_id, command }
                if *session_id == sid && command == "kubectl get pods -n prod"
        )));
        assert!(
            !ui.wants_input(&view_for!(host.services())),
            "InsertCommand must release History search focus"
        );

        // 4. Clicking Run (`RunCommand`) emits ExecuteGuardedCommand and releases focus.
        let _ = ui.handle_message(Box::new(HistoryPanelMessage::FocusSearch(true)), window, cx);
        assert!(ui.wants_input(&view_for!(host.services())));
        let run_actions = ui.handle_message(
            Box::new(HistoryPanelMessage::RunCommand {
                session_id: sid,
                command: "kubectl get pods -n prod".to_string(),
            }),
            window,
            cx,
        );
        assert!(run_actions.iter().any(|a| matches!(
            a,
            HostAction::ExecuteGuardedCommand { session_id, command }
                if *session_id == sid && command == "kubectl get pods -n prod"
        )));
        assert!(
            !ui.wants_input(&view_for!(host.services())),
            "RunCommand must release History search focus"
        );

        // 5. Pressing Enter in search input inserts command and releases focus.
        let _ = ui.handle_message(Box::new(HistoryPanelMessage::FocusSearch(true)), window, cx);
        assert!(ui.wants_input(&view_for!(host.services())));
        let enter_ks = Keystroke::parse("enter").unwrap();
        let enter_actions = ui
            .handle_key_down(&enter_ks, &view_for!(host.services()), window, cx)
            .expect("Enter should be handled");
        assert!(enter_actions.iter().any(|a| matches!(
            a,
            HostAction::InsertTerminalCommand { session_id, command }
                if *session_id == sid && command == "kubectl get pods -n prod"
        )));
        assert!(
            !ui.wants_input(&view_for!(host.services())),
            "Enter key must release History search focus after inserting command"
        );

        // 6. Pressing Alt+Enter in search input executes guarded command and releases focus.
        let _ = ui.handle_message(Box::new(HistoryPanelMessage::FocusSearch(true)), window, cx);
        assert!(ui.wants_input(&view_for!(host.services())));
        let alt_enter_ks = Keystroke::parse("alt-enter").unwrap();
        let alt_enter_actions = ui
            .handle_key_down(&alt_enter_ks, &view_for!(host.services()), window, cx)
            .expect("Alt+Enter should be handled");
        assert!(alt_enter_actions.iter().any(|a| matches!(
            a,
            HostAction::ExecuteGuardedCommand { session_id, command }
                if *session_id == sid && command == "kubectl get pods -n prod"
        )));
        assert!(
            !ui.wants_input(&view_for!(host.services())),
            "Alt+Enter key must release History search focus after running command"
        );

        // 7. Scroll-frame results cache reuses identical Rc without re-querying/cloning,
        //    and invalidates cleanly when search query or HistoryService revision changes.
        let coord = Arc::new(HistoryPanelCoordinator::new());
        let direct_ui = HistorySidePanelUiPlugin::new(Arc::clone(&coord));
        let view_now = view_for!(host.services());
        let active_ctx = ActiveSessionContext::default();
        let r1 = direct_ui.resolve_results(&view_now, &active_ctx);
        let r2 = direct_ui.resolve_results(&view_now, &active_ctx);
        assert!(
            Rc::ptr_eq(&r1, &r2),
            "repeated render frames with unchanged query/revision must hit results_cache"
        );
        coord.ui.write().search.set_text("kubectl");
        let r3 = direct_ui.resolve_results(&view_now, &active_ctx);
        assert!(
            !Rc::ptr_eq(&r1, &r3),
            "mutating search query must invalidate results_cache"
        );
        assert_eq!(r3.len(), 1);
    })
    .unwrap();
}

#[gpui_kit::test]
fn live_remote_commands_invalidate_cache_and_surface_first_across_filters(
    cx: &mut gpui_kit::TestAppContext,
) {
    use pawsh_core::NewHistoryEntry;

    let now_ms = 1_750_000_000_000_i64;
    // Seed 150 older remote entries for host `"雨见"` (exact panel cap in the bug screenshot).
    let seeded: Vec<HistoryRecord> = (0..150u64)
        .map(|i| {
            rec(
                i + 1,
                &format!("older-cmd-{i}"),
                "/root",
                "雨见",
                "bash",
                Some(0),
                now_ms - 60_000 - (i64::try_from(i).unwrap() * 1_000),
            )
        })
        .collect();
    let svc = HistoryService::in_memory_seeded(seeded);
    let host = PluginHost::new();
    host.services().register_core(Arc::clone(&svc));

    let coord = Arc::new(HistoryPanelCoordinator::new());
    coord.sync_services(host.services());
    coord.ui.write().scope = HistoryScopeFilter::ThisHost;
    let direct_ui = HistorySidePanelUiPlugin::new(Arc::clone(&coord));

    let sid = SessionId::new();
    let tab_id = pawsh_core::TabId::new();
    let commands = CommandRegistry::new();
    let theme = Arc::new(pawsh_ui::ResolvedTheme::resolve(
        &pawsh_core::ThemePalette::core_default(),
        &pawsh_core::SurfaceStyle::core_opaque(),
    ));
    let motion = MotionPolicy::instant();
    let i18n = Arc::new(pawsh_core::I18nRegistry::new().snapshot());
    let term = pawsh_config::TerminalSettings::default();
    let remote_target = SessionTarget::custom("ssh", "雨见", &serde_json::json!({})).unwrap();
    let active_summary = pawsh_ui::SessionSummary {
        id: sid,
        target: remote_target,
        title: "雨见".to_string(),
        detail_text: Some("/opt".to_string()),
        connection_state: pawsh_core::ConnectionState::Connected,
        size: pawsh_core::TerminalSize::default(),
    };
    let active_ctx = ActiveSessionContext {
        session_id: Some(sid),
        is_local: false,
        is_remote: true,
        host_label: Some("雨见".to_string()),
        transport_id: Some("ssh".to_string()),
        shell_name: Some("ssh".to_string()),
        cwd: Some("/opt".to_string()),
        can_fetch_remote: true,
    };

    let win = cx.add_window(|_, _| gpui_kit::EmptyView);
    gpui_kit::AppContext::update_window(cx, win.into(), |_, _, _| {
        let view_now = WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term,
            active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: tab_id,
            active_pane: None,
            active_session: Some(&active_summary),
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: Some(100),
            window_focused: true,
            viewport_size: gpui_kit::size(gpui_kit::px(1000.0), gpui_kit::px(700.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: host.services(),
        };

        // Prime cache under ThisHost (150 older records).
        let before = direct_ui.resolve_results(&view_now, &active_ctx);
        assert_eq!(before.len(), DEFAULT_MAX_VISIBLE_ROWS);
        assert_eq!(before[0].record.command, "older-cmd-0");

        // Record freshly executed remote commands (`cd /opt/`, `ll`, `ls`, `pwd`).
        for (offset, (cmd, cwd)) in [
            ("cd /opt/", "~"),
            ("ll", "/opt"),
            ("ls", "/opt"),
            ("pwd", "/opt"),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(svc.record_async(NewHistoryEntry::new(
                cmd,
                cwd,
                "雨见",
                "ssh",
                None,
                None,
                now_ms + (i64::try_from(offset).unwrap() * 1_000),
            )));
        }

        // 1. ThisHost immediately invalidates results_cache and surfaces newest commands first.
        let after_host = direct_ui.resolve_results(&view_now, &active_ctx);
        assert!(!Rc::ptr_eq(&before, &after_host));
        assert_eq!(after_host.len(), DEFAULT_MAX_VISIBLE_ROWS);
        let top4: Vec<&str> = after_host
            .iter()
            .take(4)
            .map(|m| m.record.command.as_str())
            .collect();
        assert_eq!(top4, vec!["pwd", "ls", "ll", "cd /opt/"]);

        // 2. Remote filter also shows newest commands first.
        coord.ui.write().scope = HistoryScopeFilter::Remote;
        let after_remote = direct_ui.resolve_results(&view_now, &active_ctx);
        let top4_remote: Vec<&str> = after_remote
            .iter()
            .take(4)
            .map(|m| m.record.command.as_str())
            .collect();
        assert_eq!(top4_remote, vec!["pwd", "ls", "ll", "cd /opt/"]);

        // 3. ThisCwd (`/opt`) immediately shows commands executed in `/opt` (`pwd`, `ls`, `ll`).
        coord.ui.write().scope = HistoryScopeFilter::ThisCwd;
        let after_cwd = direct_ui.resolve_results(&view_now, &active_ctx);
        let cwd_cmds: Vec<&str> = after_cwd
            .iter()
            .map(|m| m.record.command.as_str())
            .collect();
        assert_eq!(cwd_cmds, vec!["pwd", "ls", "ll"]);
    })
    .unwrap();
}

#[test]
fn remote_fetch_dedups_un_timestamped_bash_history_against_live_ssh_entries() {
    let now_ms = 1_750_000_000_000_i64;
    let sid = SessionId::new();
    // Live-captured commands recorded under `shell = "ssh"` on host `"雨见"`.
    let existing = vec![
        rec(1, "pwd", "/opt", "雨见", "ssh", None, now_ms - 1_000),
        rec(2, "ls", "/opt", "雨见", "ssh", None, now_ms - 2_000),
        rec(3, "cd /opt/", "~", "雨见", "ssh", None, now_ms - 3_000),
    ];
    let history_svc = HistoryService::in_memory_seeded(existing);
    let raw_output = concat!(
        "===PAWSH_HIST:bash===\n",
        "cd /opt/\n",
        "ls\n",
        "pwd\n",
        "df -h\n",
    );
    let runner: Arc<dyn RemoteCommandRunner> = Arc::new(MockRemoteRunner {
        supported: sid,
        output: Ok(raw_output.to_string()),
    });
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    let outcome = rt
        .block_on(fetch_and_merge_remote_history(
            runner,
            Arc::clone(&history_svc),
            sid,
            "雨见".to_string(),
            HistoryPrivacyPolicy::default(),
            now_ms,
        ))
        .expect("remote fetch succeeds");

    assert_eq!(outcome.inserted, 1, "only df -h should be newly inserted");
    assert_eq!(
        outcome.deduplicated, 3,
        "live ssh-recorded cd/ls/pwd must deduplicate against un-timestamped bash history"
    );
    assert_eq!(history_svc.cached_len(), 4);
}

#[test]
fn wakeup_loop_yields_when_events_arrive_before_sink_attaches() {
    use crate::state::PendingBgEvent;
    use pawsh_core::SessionNotice;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    rt.block_on(async {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                let coord = Arc::new(HistoryPanelCoordinator::new());
                *coord.active.write() = true;
                let sink_attached = Rc::new(Cell::new(false));
                let refreshes = Arc::new(AtomicUsize::new(0));
                let delivered = Arc::new(AtomicUsize::new(0));

                let c = Arc::clone(&coord);
                let c_disp = Arc::clone(&coord);
                let has_sink_flag = Rc::clone(&sink_attached);
                let disp_sink_flag = Rc::clone(&sink_attached);
                let refreshes_c = Arc::clone(&refreshes);
                let delivered_c = Arc::clone(&delivered);

                let handle = tokio::task::spawn_local(async move {
                    run_history_wakeup_loop(
                        c,
                        move || has_sink_flag.get(),
                        move || {
                            refreshes_c.fetch_add(1, Ordering::AcqRel);
                            if disp_sink_flag.get() {
                                let events = c_disp.drain_pending_events();
                                delivered_c.fetch_add(events.len(), Ordering::AcqRel);
                                HistoryWakeupOutcome::Progressed
                            } else {
                                let _ = c_disp.drain_notify_only_events();
                                if c_disp.has_pending_events() {
                                    HistoryWakeupOutcome::AwaitingSink
                                } else {
                                    HistoryWakeupOutcome::Progressed
                                }
                            }
                        },
                    )
                    .await;
                });

                // 1. Refresh-only event before sink attaches refreshes once and drains.
                coord.enqueue_event(PendingBgEvent::NotifyUi);
                tokio::time::timeout(Duration::from_secs(1), async {
                    for _ in 0..5 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .expect("NotifyUi before sink attach must not spin");
                assert_eq!(refreshes.load(Ordering::Acquire), 1);
                assert!(!coord.has_pending_events());

                // 2. Notice event before sink attaches must be preserved without spinning, then
                //    delivered once `attach_sink()` runs and notifies `result_notify`.
                coord.enqueue_event(PendingBgEvent::ShowNotice {
                    session_id: None,
                    notice: SessionNotice::info("imported", 2_000),
                });
                tokio::time::timeout(Duration::from_secs(1), async {
                    for _ in 0..5 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .expect("ShowNotice before sink attach must yield instead of spinning");
                assert_eq!(refreshes.load(Ordering::Acquire), 2);
                assert!(coord.has_pending_events());
                assert_eq!(delivered.load(Ordering::Acquire), 0);

                sink_attached.set(true);
                coord.result_notify.notify_one();
                tokio::time::timeout(Duration::from_secs(1), async {
                    for _ in 0..5 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .expect("ShowNotice must deliver once sink attaches");
                assert_eq!(delivered.load(Ordering::Acquire), 1);
                assert!(!coord.has_pending_events());

                *coord.active.write() = false;
                coord.result_notify.notify_waiters();
                tokio::time::timeout(Duration::from_secs(1), handle)
                    .await
                    .expect("wakeup loop exits cleanly")
                    .expect("no panic");
            })
            .await;
    });
}
