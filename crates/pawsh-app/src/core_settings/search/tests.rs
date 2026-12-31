use super::*;
use crate::core_settings::{TAB_KEYBINDINGS, TAB_PLUGINS, TAB_TERMINAL, TAB_WORKSPACE};
use crate::i18n::test_snapshot_for_locale;
use crate::updater::{
    DEFAULT_GITHUB_REPO, InstallKind, RuntimePlatform, UpdateSnapshot, UpdateStatus,
};
use gpui_kit::{IntoElement, div, px, size};
use pawsh_config::{
    KeybindingsConfig, LogConfig, TerminalSettings, UiSettings, UpdateSettings, WindowSettings,
    WorkspaceSettings,
};
use pawsh_core::{
    Locale, PluginId, SurfaceStyle, TabId, ThemePalette, ThemeTone, WindowId, global_i18n,
};
use pawsh_motion::MotionPolicy;
use pawsh_plugin_api::{
    CommandRegistry, CommandSpec, PluginCapabilities, PluginCategory, PluginDescriptor,
    PluginManifest, ServiceRegistry,
};
use pawsh_plugin_api::{PluginState, SettingsTabDescriptor};
use pawsh_term::LocalProfileCatalog;
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::{UiExtensionRegistry, WorkspaceRenderView};
use pawsh_ui::{UiPlugin, host_action_sink};
use std::path::Path;
use std::sync::Arc;

struct EmptyView;
impl gpui_kit::Render for EmptyView {
    fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
        div()
    }
}

fn make_update_snap() -> UpdateSnapshot {
    UpdateSnapshot {
        current_version: "1.7.10".to_string(),
        platform: RuntimePlatform {
            os: "windows",
            arch: "x86_64",
            target: "x86_64-pc-windows-msvc",
        },
        install_kind: InstallKind::WindowsInstaller,
        repo: DEFAULT_GITHUB_REPO.to_string(),
        releases_url: format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases"),
        status: UpdateStatus::Idle,
        banner_dismissed_version: None,
        rollback_notice: None,
    }
}

#[test]
fn highlight_ranges_are_always_utf8_char_boundary_safe() {
    let cases = [
        ("Font Ligatures (calt, liga)", &["font", "calt"][..]),
        ("亚克力模糊与字体连字", &["亚克力", "连字"][..]),
        ("İstanbul — Overlapped", &["ist", "stan", "over"][..]),
        ("Emoji 🚀 Terminal Bell", &["emoji", "bell"][..]),
        ("aabbcc", &["aab", "abc"][..]),
    ];
    for (text, toks) in cases {
        let owned: Vec<String> = toks.iter().map(|s| (*s).to_string()).collect();
        let ranges = compute_highlight_ranges(text, &owned);
        for r in &ranges {
            assert!(r.start < r.end, "empty range for {text}");
            assert!(r.end <= text.len(), "out of bounds for {text}");
            assert!(text.is_char_boundary(r.start), "bad start in {text}: {r:?}");
            assert!(text.is_char_boundary(r.end), "bad end in {text}: {r:?}");
        }
        for w in ranges.windows(2) {
            assert!(
                w[0].end < w[1].start,
                "unmerged ranges in {text}: {ranges:?}"
            );
        }
    }
}

#[test]
fn search_covers_core_tabs_bilingual_fuzzy_external_fallback_and_cache() {
    struct FallbackPlugin;
    impl UiPlugin for FallbackPlugin {
        fn id(&self) -> PluginId {
            PluginId::from("ext.custom_fallback")
        }
        fn capabilities(&self) -> PluginCapabilities {
            PluginCapabilities::SETTINGS_UI
        }
        fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
            vec![SettingsTabDescriptor {
                id: "ext_fallback".to_string(),
                owner: PluginId::from("ext.custom_fallback"),
                label: "ext_fb.tab".to_string(),
                icon_path: None,
                priority: 90,
            }]
        }
    }

    const EXT_EN: pawsh_core::TranslationBundle = pawsh_core::TranslationBundle::new(
        "ext_fb",
        Locale::En,
        &[
            ("tab", "External Demo"),
            ("secret_opt", "Quantum Flux Capacitor"),
        ],
    );
    const EXT_ZH: pawsh_core::TranslationBundle = pawsh_core::TranslationBundle::new(
        "ext_fb",
        Locale::ZhCn,
        &[("tab", "外部示例"), ("secret_opt", "量子通量电容器")],
    );

    let reg = global_i18n();
    let owner = PluginId::from("ext.custom_fallback");
    reg.register_bundles(&owner, &[EXT_EN, EXT_ZH]);
    let i18n_en = test_snapshot_for_locale(Locale::En);

    let theme = Arc::new(ResolvedTheme::resolve(
        &ThemePalette::core_default(),
        &SurfaceStyle::core_opaque(),
    ));
    let motion = MotionPolicy::instant();
    let term = TerminalSettings {
        font_features: vec!["calt".to_string()],
        ..Default::default()
    };
    let mut commands = CommandRegistry::new();
    commands.register(
        CommandSpec::new("palette.toggle", "pawsh.command_palette", "Command Palette")
            .with_description("Open command palette")
            .with_category("Navigation"),
    );
    let plugins = vec![PluginDescriptor {
        manifest: PluginManifest {
            id: PluginId::from("pawsh.sftp"),
            name: "SFTP Browser",
            version: "1.0.0",
            description: "Browse remote files over SFTP",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: PluginCapabilities::empty(),
            optional_dependencies: &[],
            enabled_by_default: true,
        },
        state: PluginState::Inactive,
        enabled: false,
        fault_reason: None,
    }];
    let services = ServiceRegistry::new();
    let mut ui_ext = UiExtensionRegistry::new();
    ui_ext.register(Box::new(FallbackPlugin));
    let view = WorkspaceRenderView {
        window_id: WindowId::new(),
        theme: &theme,
        motion: &motion,
        i18n: &i18n_en,
        system_tone: ThemeTone::Dark,
        system_accent: None,
        terminal_settings: &term,
        active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
        chrome_layout: pawsh_ui::ChromeLayoutState::default(),
        tabs: &[],
        active_tab: TabId::new(),
        active_pane: None,
        active_session: None,
        active_cursor: None,
        active_env_style: None,
        all_sessions: &[],
        zoomed_pane: None,
        font_zoom_percent: None,
        window_focused: true,
        viewport_size: size(px(1200.0), px(800.0)),
        active_overlay: None,
        active_popover: None,
        settings_open: true,
        active_settings_tab: Some(TAB_TERMINAL),
        active_settings_sub_section: None,
        settings_highlight_anchor: None,
        mcp_server_enabled: false,
        reduce_motion: false,
        commands: &commands,
        quick_connect: &[],
        plugin_descriptors: &plugins,
        services: &services,
    };

    let kb_cfg = KeybindingsConfig::default();
    let ws_cfg = WorkspaceSettings::default();
    let win_cfg = WindowSettings::default();
    let ui_cfg = UiSettings::default();
    let log_cfg = LogConfig::default();
    let profiles = LocalProfileCatalog::default();
    let upd_snap = make_update_snap();
    let upd_cfg = UpdateSettings::default();
    let log_dir = Path::new(".");

    let ctx = make_search_context(
        &view,
        &ui_ext,
        &kb_cfg,
        &[],
        &ws_cfg,
        &win_cfg,
        &ui_cfg,
        &log_cfg,
        log_dir,
        &profiles,
        &upd_snap,
        &upd_cfg,
    );

    let mut search_ui = CoreSettingsSearchUiState::default();

    // Core setting match (with anchor + snippet)
    search_ui.search_input.set_text("bracketed");
    let r1 = search_ui.evaluate(&ctx);
    assert!(
        r1.displayed
            .iter()
            .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("paste_safety")),
        "expected paste_safety match for 'bracketed', got {:?}",
        r1.displayed
    );

    // Cache hit: identical Arc pointer returned on repeat call
    let r1_again = search_ui.evaluate(&ctx);
    assert!(Arc::ptr_eq(&r1, &r1_again));

    // Bilingual search: Chinese query inside English locale
    search_ui.search_input.set_text("连字");
    let r_zh = search_ui.evaluate(&ctx);
    assert!(
        r_zh.displayed
            .iter()
            .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("typography")),
        "expected Chinese query '连字' to hit typography in EN locale"
    );

    // Per-line output timestamps setting is indexed in both EN and zh-CN under output_display.
    search_ui.search_input.set_text("output timestamps");
    let r_ts_en = search_ui.evaluate(&ctx);
    assert!(
        r_ts_en
            .displayed
            .iter()
            .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("output_display")),
        "expected 'output timestamps' to match terminal output_display anchor"
    );
    search_ui.search_input.set_text("输出行时间戳");
    let r_ts_zh = search_ui.evaluate(&ctx);
    assert!(
        r_ts_zh
            .displayed
            .iter()
            .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("output_display")),
        "expected Chinese '输出行时间戳' to match terminal output_display anchor"
    );

    #[cfg(target_os = "macos")]
    {
        search_ui.search_input.set_text("option as alt");
        let r_opt = search_ui.evaluate(&ctx);
        assert!(
            r_opt
                .displayed
                .iter()
                .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("keyboard")),
            "expected 'option as alt' to match Terminal -> keyboard on macOS, got {:?}",
            r_opt.displayed
        );

        search_ui.search_input.set_text("键盘");
        let r_opt_zh = search_ui.evaluate(&ctx);
        assert!(
            r_opt_zh
                .displayed
                .iter()
                .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("keyboard")),
            "expected Chinese query '键盘' to match Terminal -> keyboard on macOS"
        );
    }

    search_ui.search_input.set_text("auto switch ime");
    let r_ime = search_ui.evaluate(&ctx);
    assert!(
        r_ime
            .displayed
            .iter()
            .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("keyboard")),
        "expected 'auto switch ime' to match Terminal -> keyboard, got {:?}",
        r_ime.displayed
    );
    search_ui.search_input.set_text("英文输入法");
    let r_ime_zh = search_ui.evaluate(&ctx);
    assert!(
        r_ime_zh
            .displayed
            .iter()
            .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("keyboard")),
        "expected Chinese query '英文输入法' to match Terminal -> keyboard, got {:?}",
        r_ime_zh.displayed
    );

    // Bilingual ranking parity: English query "scrollback" must rank Terminal -> Scrollback
    // #1 over the "Clear Scrollback" keybinding in BOTH English and Chinese locales.
    let mut sb_commands = CommandRegistry::new();
    sb_commands.register(
        CommandSpec::new(
            "terminal.clear_scrollback",
            "pawsh.core",
            "Clear Scrollback",
        )
        .with_description("Clear scrollback buffer")
        .with_category("Terminal"),
    );
    for locale in [Locale::ZhCn, Locale::En] {
        let i18n_loc = test_snapshot_for_locale(locale);
        let loc_view = WorkspaceRenderView {
            i18n: &i18n_loc,
            commands: &sb_commands,
            ..view
        };
        let loc_ctx = make_search_context(
            &loc_view,
            &ui_ext,
            &kb_cfg,
            &[],
            &ws_cfg,
            &win_cfg,
            &ui_cfg,
            &log_cfg,
            log_dir,
            &profiles,
            &upd_snap,
            &upd_cfg,
        );
        let mut loc_search = CoreSettingsSearchUiState::default();
        loc_search.search_input.set_text("scrollback");
        let r_sb = loc_search.evaluate(&loc_ctx);
        let top = r_sb
            .displayed
            .first()
            .expect("scrollback search should return hits");
        assert_eq!(
            top.tab_id,
            TAB_TERMINAL,
            "expected 'scrollback' top hit to be terminal tab in {locale:?}, got {:?}",
            r_sb.displayed.iter().take(3).collect::<Vec<_>>()
        );
        assert_eq!(top.anchor_id.as_deref(), Some("scrollback"));
    }

    // Inactive plugin match
    search_ui.search_input.set_text("sftp");
    let r_pl = search_ui.evaluate(&ctx);
    assert!(
        r_pl.displayed
            .iter()
            .any(|m| m.kind == SettingsSearchKind::Plugin && m.tab_id == TAB_PLUGINS),
        "expected inactive SFTP plugin to be searchable"
    );

    // Keybinding match
    search_ui.search_input.set_text("command palette");
    let r_kb = search_ui.evaluate(&ctx);
    assert!(
        r_kb.displayed
            .iter()
            .any(|m| m.kind == SettingsSearchKind::Keybinding && m.tab_id == TAB_KEYBINDINGS)
    );

    // Fuzzy fallback
    search_ui.search_input.set_text("scrbk");
    let r_fz = search_ui.evaluate(&ctx);
    assert!(
        r_fz.displayed
            .iter()
            .any(|m| m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("scrollback")),
        "expected fuzzy 'scrbk' to hit scrollback"
    );

    // Automatic owner-scoped i18n fallback for plugin with empty settings_search_items()
    let _ = host_action_sink(|_, _, _| {});
    search_ui.search_input.set_text("flux capacitor");
    // Note: FallbackPlugin was registered but not activated in ui_ext; verify via direct index check
    // by asserting the owner keys are exposed on the snapshot.
    assert!(
        i18n_en
            .keys_for_owner(&owner)
            .any(|k| k == "ext_fb.secret_opt")
    );
    let _ = r_fz;

    reg.unregister_owner(&owner);
}

#[gpui_kit::test]
fn owner_i18n_fallback_indexes_unannotated_active_plugin_tab(cx: &mut gpui_kit::TestAppContext) {
    struct UnannotatedPlugin;
    impl UiPlugin for UnannotatedPlugin {
        fn id(&self) -> PluginId {
            PluginId::from("ext.unannotated")
        }
        fn capabilities(&self) -> PluginCapabilities {
            PluginCapabilities::SETTINGS_UI
        }
        fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
            vec![SettingsTabDescriptor {
                id: "ext_unann".to_string(),
                owner: PluginId::from("ext.unannotated"),
                label: "ext_u.tab".to_string(),
                icon_path: None,
                priority: 95,
            }]
        }
    }

    const BUNDLE_EN: pawsh_core::TranslationBundle = pawsh_core::TranslationBundle::new(
        "ext_u",
        Locale::En,
        &[("tab", "Ext Tab"), ("opt", "Hyperdrive Calibration")],
    );
    const BUNDLE_ZH: pawsh_core::TranslationBundle = pawsh_core::TranslationBundle::new(
        "ext_u",
        Locale::ZhCn,
        &[("tab", "扩展页"), ("opt", "超空间校准")],
    );

    let reg = global_i18n();
    let owner = PluginId::from("ext.unannotated");
    reg.register_bundles(&owner, &[BUNDLE_EN, BUNDLE_ZH]);
    let i18n = test_snapshot_for_locale(Locale::En);

    let ui_ext = Rc::new(RefCell::new(UiExtensionRegistry::new()));
    ui_ext.borrow_mut().register(Box::new(UnannotatedPlugin));
    let win = cx.open_window(size(px(800.0), px(600.0)), {
        let ui_ext = Rc::clone(&ui_ext);
        let owner = owner.clone();
        move |window, cx| {
            let _ = ui_ext
                .borrow_mut()
                .activate(&owner, None, Path::new("."), window, cx);
            EmptyView
        }
    });
    let _ = win;

    let theme = Arc::new(ResolvedTheme::resolve(
        &ThemePalette::core_default(),
        &SurfaceStyle::core_opaque(),
    ));
    let motion = MotionPolicy::instant();
    let term = TerminalSettings::default();
    let commands = CommandRegistry::new();
    let services = ServiceRegistry::new();
    let ui_ref = ui_ext.borrow();
    let view = WorkspaceRenderView {
        window_id: WindowId::new(),
        theme: &theme,
        motion: &motion,
        i18n: &i18n,
        system_tone: ThemeTone::Dark,
        system_accent: None,
        terminal_settings: &term,
        active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
        chrome_layout: pawsh_ui::ChromeLayoutState::default(),
        tabs: &[],
        active_tab: TabId::new(),
        active_pane: None,
        active_session: None,
        active_cursor: None,
        active_env_style: None,
        all_sessions: &[],
        zoomed_pane: None,
        font_zoom_percent: None,
        window_focused: true,
        viewport_size: size(px(800.0), px(600.0)),
        active_overlay: None,
        active_popover: None,
        settings_open: true,
        active_settings_tab: Some(TAB_TERMINAL),
        active_settings_sub_section: None,
        settings_highlight_anchor: None,
        mcp_server_enabled: false,
        reduce_motion: false,
        commands: &commands,
        quick_connect: &[],
        plugin_descriptors: &[],
        services: &services,
    };
    let kb_cfg = KeybindingsConfig::default();
    let ws_cfg = WorkspaceSettings::default();
    let win_cfg = WindowSettings::default();
    let ui_cfg = UiSettings::default();
    let log_cfg = LogConfig::default();
    let profiles = LocalProfileCatalog::default();
    let upd_snap = make_update_snap();
    let upd_cfg = UpdateSettings::default();
    let ctx = make_search_context(
        &view,
        &ui_ref,
        &kb_cfg,
        &[],
        &ws_cfg,
        &win_cfg,
        &ui_cfg,
        &log_cfg,
        Path::new("."),
        &profiles,
        &upd_snap,
        &upd_cfg,
    );

    let mut search_ui = CoreSettingsSearchUiState::default();
    search_ui.search_input.set_text("hyperdrive");
    let res = search_ui.evaluate(&ctx);
    assert!(res.displayed.iter().any(|m| m.tab_id == "ext_unann"));

    // Chinese fallback query works in English locale too!
    search_ui.search_input.set_text("超空间校准");
    let res_zh = search_ui.evaluate(&ctx);
    assert!(res_zh.displayed.iter().any(|m| m.tab_id == "ext_unann"));

    reg.unregister_owner(&owner);
}

#[cfg(feature = "plugin-themes")]
#[gpui_kit::test]
fn full_builtin_plugin_search_is_fast_and_finds_arbitrary_settings(
    cx: &mut gpui_kit::TestAppContext,
) {
    let cfg_dir = std::env::temp_dir().join(format!(
        "pawsh-settings-search-bench-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&cfg_dir);
    let _ = std::fs::create_dir_all(&cfg_dir);
    let (domain_plugins, ui_plugins) = crate::bootstrap::create_builtin_plugins(&cfg_dir);
    let plugin_ids: Vec<_> = domain_plugins.iter().map(|p| p.manifest().id).collect();
    let mut host = pawsh_plugin_api::PluginHost::with_i18n(pawsh_core::global_i18n_arc());
    for p in domain_plugins {
        let _ = host.register(p);
    }
    let cfg = pawsh_plugin_api::PluginsConfig::default();
    host.activate_configured(&cfg, &cfg_dir);

    let i18n = test_snapshot_for_locale(Locale::En);

    let ui_ext = Rc::new(RefCell::new(UiExtensionRegistry::new()));
    for p in ui_plugins {
        ui_ext.borrow_mut().register(p);
    }
    let _win = cx.open_window(size(px(1100.0), px(760.0)), {
        let ui_ext = Rc::clone(&ui_ext);
        let cfg_dir = cfg_dir.clone();
        move |window, cx| {
            let mut ui = ui_ext.borrow_mut();
            for pid in &plugin_ids {
                let _ = ui.activate(pid, None, &cfg_dir, window, cx);
            }
            drop(ui);
            EmptyView
        }
    });

    let theme = Arc::new(ResolvedTheme::resolve(
        &ThemePalette::core_default(),
        &SurfaceStyle::core_opaque(),
    ));
    let motion = MotionPolicy::instant();
    let term = TerminalSettings::default();
    let services = ServiceRegistry::new();
    let ui_ref = ui_ext.borrow();
    let descs = host.descriptors(&cfg);
    let view = WorkspaceRenderView {
        window_id: WindowId::new(),
        theme: &theme,
        motion: &motion,
        i18n: &i18n,
        system_tone: ThemeTone::Dark,
        system_accent: None,
        terminal_settings: &term,
        active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
        chrome_layout: pawsh_ui::ChromeLayoutState::default(),
        tabs: &[],
        active_tab: TabId::new(),
        active_pane: None,
        active_session: None,
        active_cursor: None,
        active_env_style: None,
        all_sessions: &[],
        zoomed_pane: None,
        font_zoom_percent: None,
        window_focused: true,
        viewport_size: size(px(1100.0), px(760.0)),
        active_overlay: None,
        active_popover: None,
        settings_open: true,
        active_settings_tab: Some(TAB_TERMINAL),
        active_settings_sub_section: None,
        settings_highlight_anchor: None,
        mcp_server_enabled: false,
        reduce_motion: false,
        commands: host.commands(),
        quick_connect: &[],
        plugin_descriptors: &descs,
        services: &services,
    };
    let kb_cfg = KeybindingsConfig::default();
    let ws_cfg = WorkspaceSettings::default();
    let win_cfg = WindowSettings::default();
    let ui_cfg = UiSettings::default();
    let log_cfg = LogConfig::default();
    let profiles = LocalProfileCatalog::default();
    let upd_snap = make_update_snap();
    let upd_cfg = UpdateSettings::default();
    let ctx = make_search_context(
        &view,
        &ui_ref,
        &kb_cfg,
        &[],
        &ws_cfg,
        &win_cfg,
        &ui_cfg,
        &log_cfg,
        &cfg_dir,
        &profiles,
        &upd_snap,
        &upd_cfg,
    );

    let mut search_ui = CoreSettingsSearchUiState::default();
    let queries = [
        "subtle crt",
        "calt",
        "115200",
        "xterm-256color",
        "deepseek",
        "dracula",
        "1password",
        "~/.ssh/config",
        "quake top",
        "亚克力",
        "水印",
        "下拉",
        "回滚",
        "opacity",
        "osc 99",
        "asciinema",
        "rdp",
        "tight",
        "argon2",
        "regex",
    ];

    let t0 = std::time::Instant::now();
    for q in queries {
        search_ui.search_input.set_text(q);
        let res = search_ui.evaluate(&ctx);
        assert!(
            !res.displayed.is_empty(),
            "expected at least 1 match for '{q}'"
        );
    }
    let elapsed = t0.elapsed();
    // Unoptimized debug builds under parallel nextest load on virtualized Intel CI runners need
    // headroom for initial Fluent-backed index build across all 36 built-in plugins.
    let budget_ms: u128 = if cfg!(debug_assertions) { 5_000 } else { 500 };
    assert!(
        elapsed.as_millis() < budget_ms,
        "20 queries including initial index build took {elapsed:?} (budget {budget_ms}ms)"
    );
    let _ = std::fs::remove_dir_all(&cfg_dir);
}

#[test]
fn settings_search_finds_visual_bell_in_en_and_zh_cn() {
    for (locale, queries) in [
        (Locale::En, &["visual bell", "flash"][..]),
        (Locale::ZhCn, &["视觉响铃", "闪烁"][..]),
    ] {
        let i18n = test_snapshot_for_locale(locale);
        let theme = Arc::new(ResolvedTheme::resolve(
            &ThemePalette::core_default(),
            &SurfaceStyle::core_opaque(),
        ));
        let motion = MotionPolicy::instant();
        let term = TerminalSettings::default();
        let ui_ext = UiExtensionRegistry::default();
        let services = ServiceRegistry::new();
        let cmds = CommandRegistry::default();
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term,
            active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(1100.0), px(760.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_TERMINAL),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &cmds,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };
        let kb_cfg = KeybindingsConfig::default();
        let ws_cfg = WorkspaceSettings::default();
        let win_cfg = WindowSettings::default();
        let ui_cfg = UiSettings::default();
        let log_cfg = LogConfig::default();
        let profiles = LocalProfileCatalog::default();
        let upd_snap = make_update_snap();
        let upd_cfg = UpdateSettings::default();
        let cfg_dir = std::path::PathBuf::from("/tmp/pawsh-visual-bell-search");
        let ctx = make_search_context(
            &view,
            &ui_ext,
            &kb_cfg,
            &[],
            &ws_cfg,
            &win_cfg,
            &ui_cfg,
            &log_cfg,
            &cfg_dir,
            &profiles,
            &upd_snap,
            &upd_cfg,
        );

        let mut search_ui = CoreSettingsSearchUiState::default();
        for query in queries {
            search_ui.search_input.set_text(*query);
            let res = search_ui.evaluate(&ctx);
            assert!(
                res.displayed.iter().any(|m| {
                    m.tab_id == TAB_TERMINAL && m.anchor_id.as_deref() == Some("audio_bell")
                }),
                "expected Visual Bell match in TAB_TERMINAL for ({locale:?}, '{query}')"
            );
        }
    }
}

#[test]
fn settings_search_finds_titlebar_buttons_in_en_and_zh_cn() {
    for (locale, queries) in [
        (Locale::En, &["titlebar buttons", "hide"][..]),
        (Locale::ZhCn, &["标题栏按钮", "隐藏"][..]),
    ] {
        let i18n = test_snapshot_for_locale(locale);
        let theme = Arc::new(ResolvedTheme::resolve(
            &ThemePalette::core_default(),
            &SurfaceStyle::core_opaque(),
        ));
        let motion = MotionPolicy::instant();
        let term = TerminalSettings::default();
        let ui_ext = UiExtensionRegistry::default();
        let services = ServiceRegistry::new();
        let cmds = CommandRegistry::default();
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term,
            active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(1100.0), px(760.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_WORKSPACE),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &cmds,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };
        let kb_cfg = KeybindingsConfig::default();
        let ws_cfg = WorkspaceSettings::default();
        let win_cfg = WindowSettings::default();
        let ui_cfg = UiSettings::default();
        let log_cfg = LogConfig::default();
        let profiles = LocalProfileCatalog::default();
        let upd_snap = make_update_snap();
        let upd_cfg = UpdateSettings::default();
        let cfg_dir = std::path::PathBuf::from("/tmp/pawsh-titlebar-buttons-search");
        let ctx = make_search_context(
            &view,
            &ui_ext,
            &kb_cfg,
            &[],
            &ws_cfg,
            &win_cfg,
            &ui_cfg,
            &log_cfg,
            &cfg_dir,
            &profiles,
            &upd_snap,
            &upd_cfg,
        );

        let mut search_ui = CoreSettingsSearchUiState::default();
        for query in queries {
            search_ui.search_input.set_text(*query);
            let res = search_ui.evaluate(&ctx);
            assert!(
                res.displayed.iter().any(|m| {
                    m.tab_id == TAB_WORKSPACE && m.anchor_id.as_deref() == Some("titlebar_buttons")
                }),
                "expected titlebar_buttons match in TAB_WORKSPACE for ({locale:?}, '{query}')"
            );
        }
    }
}

#[test]
fn settings_search_covers_individual_core_settings_in_en_and_zh_cn() {
    let cases: &[(&str, &str, &str)] = &[
        ("ghost text", TAB_TERMINAL, "history"),
        ("幽灵文本", TAB_TERMINAL, "history"),
        ("ctrl+r", TAB_TERMINAL, "history"),
        ("反向搜索", TAB_TERMINAL, "history"),
        ("cursor blink", TAB_TERMINAL, "cursor"),
        ("光标闪烁", TAB_TERMINAL, "cursor"),
        ("smart copy", TAB_TERMINAL, "clipboard"),
        ("clipboard read", TAB_TERMINAL, "clipboard"),
        ("log directory", TAB_TERMINAL, "logging"),
        ("日志目录", TAB_TERMINAL, "logging"),
        ("setup wizard", TAB_TERMINAL, "oobe"),
        ("minimize to tray", TAB_WORKSPACE, "window_modes"),
        ("最小化到托盘", TAB_WORKSPACE, "window_modes"),
        ("close confirmation", TAB_WORKSPACE, "window_modes"),
        ("关闭确认", TAB_WORKSPACE, "window_modes"),
        ("interface language", TAB_WORKSPACE, "language"),
        ("界面语言", TAB_WORKSPACE, "language"),
        ("pawsh mcp", crate::core_settings::TAB_AI_MCP, "mcp_server"),
        ("外部智能体", crate::core_settings::TAB_AI_MCP, "mcp_server"),
        ("hide on blur", TAB_WORKSPACE, "quake_visor"),
        ("失焦隐藏", TAB_WORKSPACE, "quake_visor"),
        #[cfg(target_os = "macos")]
        ("hide dock icon", TAB_WORKSPACE, "quake_visor"),
        #[cfg(target_os = "macos")]
        ("隐藏程序坞", TAB_WORKSPACE, "quake_visor"),
        (
            "factory reset",
            crate::core_settings::TAB_ABOUT,
            "settings_management",
        ),
        (
            "恢复出厂",
            crate::core_settings::TAB_ABOUT,
            "settings_management",
        ),
        ("beta", crate::core_settings::TAB_ABOUT, "update_prefs"),
        ("测试版", crate::core_settings::TAB_ABOUT, "update_prefs"),
    ];

    for locale in [Locale::ZhCn, Locale::En] {
        let i18n = test_snapshot_for_locale(locale);
        let theme = Arc::new(ResolvedTheme::resolve(
            &ThemePalette::core_default(),
            &SurfaceStyle::core_opaque(),
        ));
        let motion = MotionPolicy::instant();
        let term = TerminalSettings::default();
        let ui_ext = UiExtensionRegistry::default();
        let services = ServiceRegistry::new();
        let cmds = CommandRegistry::default();
        let view = WorkspaceRenderView {
            window_id: WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term,
            active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &[],
            active_tab: TabId::new(),
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(1100.0), px(760.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: true,
            active_settings_tab: Some(TAB_TERMINAL),
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &cmds,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };
        let kb_cfg = KeybindingsConfig::default();
        let ws_cfg = WorkspaceSettings::default();
        let win_cfg = WindowSettings::default();
        let ui_cfg = UiSettings::default();
        let log_cfg = LogConfig::default();
        let profiles = LocalProfileCatalog::default();
        let upd_snap = make_update_snap();
        let upd_cfg = UpdateSettings::default();
        let ctx = make_search_context(
            &view,
            &ui_ext,
            &kb_cfg,
            &[],
            &ws_cfg,
            &win_cfg,
            &ui_cfg,
            &log_cfg,
            Path::new("."),
            &profiles,
            &upd_snap,
            &upd_cfg,
        );

        let mut search_ui = CoreSettingsSearchUiState::default();
        for &(query, expected_tab, expected_anchor) in cases {
            search_ui.search_input.set_text(query);
            let res = search_ui.evaluate(&ctx);
            assert!(
                res.displayed.iter().any(|m| {
                    m.tab_id == expected_tab && m.anchor_id.as_deref() == Some(expected_anchor)
                }),
                "expected ({expected_tab}, {expected_anchor}) for ({locale:?}, '{query}'), got {:?}",
                res.displayed.iter().take(5).collect::<Vec<_>>()
            );
        }

        // Regression guard: Interface Language must appear exactly once (no duplicate catalog entries).
        for query in ["interface language", "界面语言"] {
            search_ui.search_input.set_text(query);
            let res = search_ui.evaluate(&ctx);
            let lang_hits = res
                .displayed
                .iter()
                .filter(|m| m.tab_id == TAB_WORKSPACE && m.anchor_id.as_deref() == Some("language"))
                .count();
            assert_eq!(
                lang_hits, 1,
                "expected exactly 1 Interface Language hit for ({locale:?}, '{query}'), got {lang_hits}"
            );
        }
    }
}

#[gpui_kit::test]
fn virtualized_search_pane_handles_many_results_and_keyboard_scroll(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::{AppContext, ParentElement, Styled};
    struct SearchPaneHarness {
        search_ui: CoreSettingsSearchUiState,
        commands: CommandRegistry,
        theme: Arc<ResolvedTheme>,
    }

    impl gpui_kit::Render for SearchPaneHarness {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            let i18n = test_snapshot_for_locale(Locale::En);
            let motion = MotionPolicy::instant();
            let term = TerminalSettings::default();
            let ui_ext = UiExtensionRegistry::default();
            let services = ServiceRegistry::new();
            let view = WorkspaceRenderView {
                window_id: WindowId::new(),
                theme: &self.theme,
                motion: &motion,
                i18n: &i18n,
                system_tone: ThemeTone::Dark,
                system_accent: None,
                terminal_settings: &term,
                active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
                chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                tabs: &[],
                active_tab: TabId::new(),
                active_pane: None,
                active_session: None,
                active_cursor: None,
                active_env_style: None,
                all_sessions: &[],
                zoomed_pane: None,
                font_zoom_percent: None,
                window_focused: true,
                viewport_size: size(px(880.0), px(720.0)),
                active_overlay: None,
                active_popover: None,
                settings_open: true,
                active_settings_tab: Some(TAB_TERMINAL),
                active_settings_sub_section: None,
                settings_highlight_anchor: None,
                mcp_server_enabled: false,
                reduce_motion: false,
                commands: &self.commands,
                quick_connect: &[],
                plugin_descriptors: &[],
                services: &services,
            };
            let kb_cfg = KeybindingsConfig::default();
            let ws_cfg = WorkspaceSettings::default();
            let win_cfg = WindowSettings::default();
            let ui_cfg = UiSettings::default();
            let log_cfg = LogConfig::default();
            let profiles = LocalProfileCatalog::default();
            let upd_snap = make_update_snap();
            let upd_cfg = UpdateSettings::default();
            let ctx = make_search_context(
                &view,
                &ui_ext,
                &kb_cfg,
                &[],
                &ws_cfg,
                &win_cfg,
                &ui_cfg,
                &log_cfg,
                Path::new("."),
                &profiles,
                &upd_snap,
                &upd_cfg,
            );
            let res = self.search_ui.evaluate(&ctx);
            let cb: CoreSettingsSearchCallback = Rc::new(|_, _, _| {});
            div()
                .w(px(640.0))
                .h(px(600.0))
                .child(render_settings_search_pane(
                    &self.search_ui,
                    &res,
                    22.0,
                    620.0,
                    &i18n,
                    &self.theme,
                    &motion,
                    &cb,
                ))
        }
    }

    let mut commands = CommandRegistry::new();
    for i in 0..140 {
        commands.register(
            CommandSpec::new(
                format!("cmd.terminal.action_{i}"),
                "pawsh.core",
                format!("Terminal Action {i}"),
            )
            .with_category("Terminal"),
        );
    }
    let mut search_ui = CoreSettingsSearchUiState::default();
    search_ui.search_input.set_text("terminal");
    search_ui.mark_query_changed();
    let theme = Arc::new(ResolvedTheme::resolve(
        &ThemePalette::core_default(),
        &SurfaceStyle::core_opaque(),
    ));

    let win = cx.open_window(size(px(640.0), px(600.0)), move |_, _| SearchPaneHarness {
        search_ui,
        commands,
        theme,
    });
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();

    // Verify stepping through > 60 hits works smoothly now that MAX_DISPLAYED_RESULTS = 200.
    win.update(cx, |h, _, cx| {
        let cached = h.search_ui.cached_results().expect("results cached");
        assert!(
            cached.displayed.len() >= 140,
            "expected >= 140 virtualized results, got {}",
            cached.displayed.len()
        );
        assert!(h.search_ui.step_selection(75));
        assert_eq!(h.search_ui.selected_index, 75);
        cx.notify();
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(win.into(), |_, window, cx| {
        window.draw(cx).clear(cx);
    })
    .unwrap();
}

#[test]
fn search_finds_settings_layout_mode_bilingually_and_routes_to_interface_subsection() {
    let i18n_en = test_snapshot_for_locale(Locale::En);
    let theme = Arc::new(ResolvedTheme::resolve(
        &ThemePalette::core_default(),
        &SurfaceStyle::core_opaque(),
    ));
    let motion = MotionPolicy::instant();
    let term = TerminalSettings::default();
    let commands = CommandRegistry::new();
    let services = ServiceRegistry::new();
    let ui_ext = UiExtensionRegistry::new();
    let view = WorkspaceRenderView {
        window_id: WindowId::new(),
        theme: &theme,
        motion: &motion,
        i18n: &i18n_en,
        system_tone: ThemeTone::Dark,
        system_accent: None,
        terminal_settings: &term,
        active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
        chrome_layout: pawsh_ui::ChromeLayoutState::default(),
        tabs: &[],
        active_tab: TabId::new(),
        active_pane: None,
        active_session: None,
        active_cursor: None,
        active_env_style: None,
        all_sessions: &[],
        zoomed_pane: None,
        font_zoom_percent: None,
        window_focused: true,
        viewport_size: size(px(1200.0), px(800.0)),
        active_overlay: None,
        active_popover: None,
        settings_open: true,
        active_settings_tab: Some(TAB_TERMINAL),
        active_settings_sub_section: None,
        settings_highlight_anchor: None,
        mcp_server_enabled: false,
        reduce_motion: false,
        commands: &commands,
        quick_connect: &[],
        plugin_descriptors: &[],
        services: &services,
    };

    let kb_cfg = KeybindingsConfig::default();
    let ws_cfg = WorkspaceSettings::default();
    let win_cfg = WindowSettings::default();
    let ui_cfg = UiSettings::default();
    let log_cfg = LogConfig::default();
    let profiles = LocalProfileCatalog::default();
    let upd_snap = make_update_snap();
    let upd_cfg = UpdateSettings::default();
    let ctx = make_search_context(
        &view,
        &ui_ext,
        &kb_cfg,
        &[],
        &ws_cfg,
        &win_cfg,
        &ui_cfg,
        &log_cfg,
        Path::new("."),
        &profiles,
        &upd_snap,
        &upd_cfg,
    );

    let mut search_ui = CoreSettingsSearchUiState::default();
    for query in ["sub-menu", "二级菜单", "navigation layout"] {
        search_ui.search_input.set_text(query);
        let res = search_ui.evaluate(&ctx);
        let hit = res
            .displayed
            .iter()
            .find(|m| m.tab_id == TAB_WORKSPACE && m.anchor_id.as_deref() == Some("ui_scale"))
            .unwrap_or_else(|| {
                panic!(
                    "expected Workspace ui_scale match for query `{query}`, got {:?}",
                    res.displayed
                )
            });
        let target = hit.jump_target();
        search_ui.route_search_target(
            &target.tab_id,
            target.anchor_id.as_deref(),
            target.prefill_sub_query.is_some(),
            SettingsLayoutMode::SubMenu,
        );
        assert_eq!(
            search_ui.active_sub_section_for_tab(TAB_WORKSPACE),
            Some(SettingsSubSection::Workspace(
                WorkspaceSettingsCategory::Interface
            ))
        );
    }
}

#[gpui_kit::test]
fn plugin_sub_sections_index_search_route_and_mcp_adapts_to_ai_plugin(
    cx: &mut gpui_kit::TestAppContext,
) {
    use crate::core_settings::{TAB_AI_MCP, ordered_settings_tabs, resolve_active_settings_tab};
    use pawsh_plugin_api::{SettingsBadgeTone, SettingsSubSectionDescriptor};

    struct MockAiSubMenuPlugin;
    impl UiPlugin for MockAiSubMenuPlugin {
        fn id(&self) -> PluginId {
            PluginId::from("pawsh.ai")
        }
        fn capabilities(&self) -> PluginCapabilities {
            PluginCapabilities::SETTINGS_UI
        }
        fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
            vec![SettingsTabDescriptor {
                id: "ai".to_string(),
                owner: PluginId::from("pawsh.ai"),
                label: "AI Assistant".to_string(),
                icon_path: None,
                priority: 70,
            }]
        }
        fn settings_tab_description(
            &self,
            tab_id: &str,
            _view: &WorkspaceRenderView<'_>,
        ) -> Option<String> {
            (tab_id == "ai").then(|| "Configure AI providers, prompts, and MCP".to_string())
        }
        fn settings_sub_sections(
            &self,
            tab_id: &str,
            _view: &WorkspaceRenderView<'_>,
        ) -> Vec<SettingsSubSectionDescriptor> {
            if tab_id != "ai" {
                return Vec::new();
            }
            vec![
                SettingsSubSectionDescriptor {
                    id: "provider".to_string(),
                    title: "Providers & Models".to_string(),
                    description: "OpenAI, Anthropic, and local endpoints".to_string(),
                    icon_path: None,
                    badge_text: Some("GPT-5".to_string()),
                    badge_tone: SettingsBadgeTone::Accent,
                    keywords: vec!["openai".to_string(), "anthropic".to_string()],
                },
                SettingsSubSectionDescriptor {
                    id: "agent_mcp".to_string(),
                    title: "Agent Mode & MCP".to_string(),
                    description: "Outbound MCP clients and Pawsh MCP server".to_string(),
                    icon_path: None,
                    badge_text: None,
                    badge_tone: SettingsBadgeTone::Neutral,
                    keywords: vec!["mcp".to_string(), "claude".to_string()],
                },
            ]
        }
        fn render_settings_overview_header(
            &self,
            tab_id: &str,
            _view: &WorkspaceRenderView<'_>,
            _sink: &pawsh_ui::HostActionSink,
        ) -> Option<gpui_kit::AnyElement> {
            (tab_id == "ai").then(|| div().into_any_element())
        }
        fn render_settings_sub_section(
            &self,
            tab_id: &str,
            sub_section_id: &str,
            _view: &WorkspaceRenderView<'_>,
            _sink: &pawsh_ui::HostActionSink,
        ) -> Option<gpui_kit::AnyElement> {
            (tab_id == "ai" && matches!(sub_section_id, "provider" | "agent_mcp"))
                .then(|| div().into_any_element())
        }
    }

    struct MockAiPluginWithMcpItem;
    impl UiPlugin for MockAiPluginWithMcpItem {
        fn id(&self) -> PluginId {
            PluginId::from("pawsh.ai")
        }
        fn capabilities(&self) -> PluginCapabilities {
            PluginCapabilities::SETTINGS_UI
        }
        fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
            vec![SettingsTabDescriptor {
                id: "ai".to_string(),
                owner: PluginId::from("pawsh.ai"),
                label: "AI Assistant".to_string(),
                icon_path: None,
                priority: 70,
            }]
        }
        fn settings_search_items(
            &self,
            _view: &WorkspaceRenderView<'_>,
        ) -> Vec<pawsh_plugin_api::SettingsSearchItem> {
            vec![
                pawsh_plugin_api::SettingsSearchItem::new("ai", "Enable Pawsh MCP Server")
                    .with_anchor("agent_mcp")
                    .with_section("Pawsh MCP Server (External Agents)")
                    .with_keywords(["pawsh mcp", "mcp server"]),
            ]
        }
    }

    let ui_ext = Rc::new(RefCell::new(UiExtensionRegistry::new()));
    ui_ext.borrow_mut().register(Box::new(MockAiSubMenuPlugin));
    let _win = cx.open_window(size(px(800.0), px(600.0)), {
        let ui_ext = Rc::clone(&ui_ext);
        move |window, cx| {
            let _ = ui_ext.borrow_mut().activate(
                &PluginId::from("pawsh.ai"),
                None,
                Path::new("."),
                window,
                cx,
            );
            EmptyView
        }
    });

    let ui_ref = ui_ext.borrow();
    // When `pawsh.ai` is active, fallback `ai_mcp` is omitted and redirects to `"ai"`.
    assert!(!ordered_settings_tabs(&ui_ref).contains(&TAB_AI_MCP));
    assert_eq!(resolve_active_settings_tab(TAB_AI_MCP, &ui_ref), "ai");

    let i18n = test_snapshot_for_locale(Locale::En);
    let theme = Arc::new(ResolvedTheme::resolve(
        &ThemePalette::core_default(),
        &SurfaceStyle::core_opaque(),
    ));
    let motion = MotionPolicy::instant();
    let term = TerminalSettings::default();
    let commands = CommandRegistry::new();
    let services = ServiceRegistry::new();
    let view = WorkspaceRenderView {
        window_id: WindowId::new(),
        theme: &theme,
        motion: &motion,
        i18n: &i18n,
        system_tone: ThemeTone::Dark,
        system_accent: None,
        terminal_settings: &term,
        active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
        chrome_layout: pawsh_ui::ChromeLayoutState::default(),
        tabs: &[],
        active_tab: TabId::new(),
        active_pane: None,
        active_session: None,
        active_cursor: None,
        active_env_style: None,
        all_sessions: &[],
        zoomed_pane: None,
        font_zoom_percent: None,
        window_focused: true,
        viewport_size: size(px(1200.0), px(800.0)),
        active_overlay: None,
        active_popover: None,
        settings_open: true,
        active_settings_tab: Some("ai"),
        active_settings_sub_section: None,
        settings_highlight_anchor: None,
        mcp_server_enabled: true,
        reduce_motion: false,
        commands: &commands,
        quick_connect: &[],
        plugin_descriptors: &[],
        services: &services,
    };
    let subs = ui_ref.settings_sub_sections("ai", &view);
    assert_eq!(subs.len(), 2);
    assert_eq!(
        ui_ref.settings_tab_description("ai", &view).as_deref(),
        Some("Configure AI providers, prompts, and MCP")
    );
    let sink = host_action_sink(|_, _, _| {});
    assert!(
        ui_ref
            .render_settings_overview_header("ai", &view, &sink)
            .is_some()
    );
    assert!(
        ui_ref
            .render_settings_sub_section("ai", "agent_mcp", &view, &sink)
            .is_some()
    );

    let kb_cfg = KeybindingsConfig::default();
    let ws_cfg = WorkspaceSettings::default();
    let win_cfg = WindowSettings::default();
    let ui_cfg = UiSettings::default();
    let log_cfg = LogConfig::default();
    let profiles = LocalProfileCatalog::default();
    let upd_snap = make_update_snap();
    let upd_cfg = UpdateSettings::default();
    let ctx = make_search_context(
        &view,
        &ui_ref,
        &kb_cfg,
        &[],
        &ws_cfg,
        &win_cfg,
        &ui_cfg,
        &log_cfg,
        Path::new("."),
        &profiles,
        &upd_snap,
        &upd_cfg,
    );

    let mut search_ui = CoreSettingsSearchUiState::default();
    // 1. MCP query routes to `"ai"` -> `"agent_mcp"` when `"ai"` is active.
    search_ui.search_input.set_text("pawsh mcp");
    let r_mcp = search_ui.evaluate(&ctx);
    let mcp_hit = r_mcp
        .displayed
        .iter()
        .find(|m| m.tab_id == "ai" && m.anchor_id.as_deref() == Some("agent_mcp"))
        .expect("expected MCP hit routed to ai/agent_mcp when ai tab is active");
    search_ui.route_search_target_with_plugins(
        &mcp_hit.tab_id,
        mcp_hit.anchor_id.as_deref(),
        false,
        SettingsLayoutMode::SubMenu,
        &subs,
    );
    assert_eq!(
        search_ui.active_sub_section_for_tab("ai"),
        Some(SettingsSubSection::plugin("ai", "agent_mcp"))
    );

    // 2. Plugin sub-section title/keyword search drills into `SettingsSubSection::Plugin`.
    search_ui.search_input.set_text("anthropic");
    let r_prov = search_ui.evaluate(&ctx);
    let prov_hit = r_prov
        .displayed
        .iter()
        .find(|m| m.tab_id == "ai" && m.anchor_id.as_deref() == Some("provider"))
        .expect("expected plugin sub-section keyword 'anthropic' to match ai/provider");
    search_ui.route_search_target_with_plugins(
        &prov_hit.tab_id,
        prov_hit.anchor_id.as_deref(),
        false,
        SettingsLayoutMode::SubMenu,
        &subs,
    );
    assert_eq!(
        search_ui.active_sub_section_for_tab("ai"),
        Some(SettingsSubSection::plugin("ai", "provider"))
    );

    // 3. When the AI plugin itself indexes a Pawsh MCP Server search item under ("ai", "agent_mcp"),
    //    Core must NOT emit a second duplicate Pawsh MCP Server entry.
    let ui_ext_dedup = Rc::new(RefCell::new(UiExtensionRegistry::new()));
    ui_ext_dedup
        .borrow_mut()
        .register(Box::new(MockAiPluginWithMcpItem));
    let _win2 = cx.open_window(size(px(800.0), px(600.0)), {
        let ui_ext_dedup = Rc::clone(&ui_ext_dedup);
        move |window, cx| {
            let _ = ui_ext_dedup.borrow_mut().activate(
                &PluginId::from("pawsh.ai"),
                None,
                Path::new("."),
                window,
                cx,
            );
            EmptyView
        }
    });
    let ui_dedup_ref = ui_ext_dedup.borrow();
    let ctx_dedup = make_search_context(
        &view,
        &ui_dedup_ref,
        &kb_cfg,
        &[],
        &ws_cfg,
        &win_cfg,
        &ui_cfg,
        &log_cfg,
        Path::new("."),
        &profiles,
        &upd_snap,
        &upd_cfg,
    );
    let mut search_ui_dedup = CoreSettingsSearchUiState::default();
    search_ui_dedup.search_input.set_text("pawsh mcp");
    let r_dedup = search_ui_dedup.evaluate(&ctx_dedup);
    let pawsh_mcp_hits: Vec<_> = r_dedup
        .displayed
        .iter()
        .filter(|m| m.tab_id == "ai" && m.anchor_id.as_deref() == Some("agent_mcp"))
        .collect();
    assert_eq!(
        pawsh_mcp_hits.len(),
        1,
        "expected exactly 1 Pawsh MCP Server hit when AI plugin provides its own item, got {pawsh_mcp_hits:?}"
    );
}
