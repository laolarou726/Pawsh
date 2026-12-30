//! End-to-end integration tests for Pawsh's universal plugin lifecycle, individual
//! toggleability, pure Core-Only mode (all plugins disabled), split-pane session
//! preservation, CLI flag composition, and legacy v0 `config.toml` migration.

use pawsh_app::bootstrap::create_builtin_plugins;
use pawsh_app::cli::parse_cli_args;
use pawsh_app::workbench::actions::{CORE_OWNER_ID, register_core_commands};
use pawsh_app::workbench::resolve_workbench_motion_policy;
use pawsh_app::workbench::state::{CoreSessionMeta, CoreState, layout_leaves};
use pawsh_config::{AppConfig, ConfigStore};
use pawsh_core::{
    BackdropMode, PaneId, RgbColor, SessionId, SessionTarget, SplitDirection, TerminalSize,
    ThemePalette, ThemeTone, adapt_accent_for_tone, contrast_ratio,
};
use pawsh_plugin_api::PluginHost;
use pawsh_ui::{
    MotionPolicy, ResolvedTheme, UiExtensionRegistry, accent_foreground_rgb, rgb_to_hsla,
};
use std::path::PathBuf;

fn temp_config_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pawsh-integ-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp config dir");
    dir
}

#[cfg(test)]
mod core_tests {
    use super::*;

    #[test]
    fn core_only_mode_has_zero_plugin_overhead_and_preserves_sessions() {
        let root = temp_config_dir("core-only");
        let store = ConfigStore::at_dir(&root);

        let mut host = PluginHost::new();
        register_core_commands(host.commands_mut());
        let ui_ext = UiExtensionRegistry::new();

        // Pure Core mode: zero plugins registered or active.
        assert_eq!(host.active_count(), 0);
        assert!(host.hook_mask().is_empty());
        assert!(host.transport_provider("ssh").is_none());
        assert!(host.quick_connect_providers().is_empty());
        assert!(
            host.commands()
                .all()
                .iter()
                .all(|c| c.owner.as_str() == CORE_OWNER_ID)
        );
        assert!(!ui_ext.has_bottom_bar());
        assert!(!ui_ext.has_surface_decorator());
        assert_eq!(ui_ext.settings_tabs(), []);

        // Core defaults: opaque surface, static Core theme, instant 0ms motion.
        let resolved = ui_ext.resolve_appearance();
        assert_eq!(resolved.palette.id, ThemePalette::core_default().id);
        assert_eq!(resolved.surface_style.backdrop_mode, BackdropMode::Opaque);
        assert_eq!(resolved.eff_window_opacity, 1.0);
        assert_eq!(resolved.eff_chrome_opacity, 1.0);
        assert_eq!(
            resolved.palette.colors,
            ResolvedTheme::core_default().palette.colors
        );

        let motion = ui_ext.resolve_motion_policy();
        assert!(!motion.enabled);
        assert!(motion.panel_duration.is_zero());
        assert_eq!(
            motion.cursor_tick_interval,
            MotionPolicy::instant().cursor_tick_interval
        );
        assert_eq!(
            ui_ext.resolve_motion_policy_for(false),
            MotionPolicy::instant()
        );
        assert_eq!(
            ui_ext.resolve_motion_policy_for(true),
            MotionPolicy::instant()
        );
        assert_eq!(
            resolve_workbench_motion_policy(&ui_ext, false, None),
            MotionPolicy::instant()
        );
        assert_eq!(
            resolve_workbench_motion_policy(&ui_ext, false, Some(false)),
            MotionPolicy::instant()
        );

        // Core CLI `--no-plugins` / `--safe-mode` parsing.
        let cli = parse_cli_args(
            ["--no-plugins", "--settings-tab", "plugins"],
            host.cli_flags(),
        );
        assert!(cli.no_plugins);
        assert!(cli.open_settings);
        assert_eq!(cli.settings_tab.as_deref(), Some("plugins"));

        // Split promotion preserves every running shell when split panes are turned off.
        let (mut state, p1, s1) = CoreState::new(store, AppConfig::default(), false, None);
        let p2 = PaneId::new();
        let s2 = SessionId::new();
        state.sessions.insert(
            s2,
            CoreSessionMeta::new(s2, SessionTarget::local_default(), TerminalSize::default()),
        );
        assert!(state.active_tab_mut().unwrap().layout.split_pane(
            p1,
            SplitDirection::Horizontal,
            p2,
            s2
        ));
        assert!(state.promote_splits_to_tabs());
        assert_eq!(state.tabs.len(), 2);
        let sessions: Vec<SessionId> = state
            .tabs
            .iter()
            .flat_map(|t| layout_leaves(&t.layout).into_iter().map(|(_, s)| s))
            .collect();
        assert!(sessions.contains(&s1));
        assert!(sessions.contains(&s2));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn core_only_resolve_appearance_for_adapts_system_accent_and_accent_fg() {
        let ui_ext = UiExtensionRegistry::new();

        // Bright yellow on Dark stays vibrant with dark ink button text; on Light clamps <= 0.42
        let yellow = RgbColor::from_u32(0xFFCC00);
        let dark_yellow = ui_ext.resolve_appearance_for(ThemeTone::Dark, Some(yellow));
        assert!(!dark_yellow.palette.is_light);
        assert_eq!(dark_yellow.palette.colors.accent, yellow);
        assert_eq!(dark_yellow.accent, rgb_to_hsla(yellow, 1.0));
        assert_eq!(dark_yellow.accent_fg, rgb_to_hsla(RgbColor::BLACK, 1.0));

        let light_yellow = ui_ext.resolve_appearance_for(ThemeTone::Light, Some(yellow));
        let expected_light_yellow = adapt_accent_for_tone(yellow, ThemeTone::Light);
        assert!(light_yellow.palette.is_light);
        assert_eq!(light_yellow.palette.colors.accent, expected_light_yellow);
        assert!(
            contrast_ratio(
                accent_foreground_rgb(light_yellow.palette.colors.accent),
                light_yellow.palette.colors.accent,
            ) >= 4.5
        );

        // Mid-dark Windows blue uses crisp white button text across both tones
        let win_blue = RgbColor::from_u32(0x0078D4);
        let dark_blue = ui_ext.resolve_appearance_for(ThemeTone::Dark, Some(win_blue));
        assert_eq!(dark_blue.palette.colors.accent, win_blue);
        assert_eq!(dark_blue.accent_fg, rgb_to_hsla(RgbColor::WHITE, 1.0));
    }

    #[test]
    fn core_only_resolve_appearance_for_system_applies_and_reverts_high_contrast() {
        let ui_ext = UiExtensionRegistry::new();
        let accent = RgbColor::from_u32(0xFF2D55);

        let hc_dark = ui_ext.resolve_appearance_for_system(
            ThemeTone::Dark,
            Some(accent),
            pawsh_core::SystemHighContrast {
                active: true,
                preferred_tone: Some(ThemeTone::Dark),
            },
        );
        assert_eq!(
            hc_dark.palette.id,
            ThemePalette::core_high_contrast_dark().id
        );
        assert!(hc_dark.palette.high_contrast);
        assert_eq!(hc_dark.surface_style.backdrop_mode, BackdropMode::Opaque);
        assert_eq!(hc_dark.components.shadow_alpha, 0.0);
        assert_ne!(hc_dark.palette.colors.accent, accent);

        let hc_light = ui_ext.resolve_appearance_for_system(
            ThemeTone::Dark,
            Some(accent),
            pawsh_core::SystemHighContrast {
                active: true,
                preferred_tone: Some(ThemeTone::Light),
            },
        );
        assert_eq!(
            hc_light.palette.id,
            ThemePalette::core_high_contrast_light().id
        );
        assert!(hc_light.palette.high_contrast);
        assert!(hc_light.palette.is_light);
        assert_eq!(hc_light.surface_style.backdrop_mode, BackdropMode::Opaque);

        let normal_dark = ui_ext.resolve_appearance_for_system(
            ThemeTone::Dark,
            Some(accent),
            pawsh_core::SystemHighContrast::inactive(),
        );
        assert_eq!(normal_dark.palette.id, ThemePalette::core_default().id);
        assert!(!normal_dark.palette.high_contrast);
        assert_eq!(normal_dark.palette.colors.accent, accent);
    }

    #[test]
    fn legacy_v0_config_auto_migrates_to_namespaced_plugin_settings() {
        let root = temp_config_dir("legacy-v0");
        let store = ConfigStore::at_dir(&root);

        let legacy_toml = r#"
active_theme = "tokyo-night"
sidebar_open = true
sidebar_width = 290.0

[terminal]
font_family = "JetBrains Mono"
font_size = 14.5
line_height = 1.3
scrollback_lines = 20000

[acrylic]
backdrop_mode = "transparent"
window_opacity = 0.82
chrome_opacity = 0.86
terminal_padding = 14.0
focus_glow = false
dim_unfocused_panes = false
show_status_bar = false

[[ssh_hosts]]
id = "prod-web"
name = "Prod Web"
host = "10.0.0.10"
port = 2222
username = "deploy"
"#;
        std::fs::write(store.config_path(), legacy_toml).expect("write legacy config");

        let migrated = store.load_config().expect("load and migrate v0 config");
        assert_eq!(migrated.terminal.font_family, "JetBrains Mono");
        assert!((migrated.terminal.font_size - 14.5).abs() < 0.01);
        assert_eq!(migrated.terminal.scrollback_lines, 20_000);

        // Verify every migrated plugin settings namespace is populated cleanly.
        let themes_cfg = migrated
            .plugins
            .raw_settings("pawsh.themes")
            .and_then(|v| v.as_table())
            .expect("migrated pawsh.themes settings");
        assert_eq!(
            themes_cfg.get("active_theme").and_then(|v| v.as_str()),
            Some("tokyo-night")
        );

        let fx_cfg = migrated
            .plugins
            .raw_settings("pawsh.window_effects")
            .and_then(|v| v.as_table())
            .expect("migrated pawsh.window_effects settings");
        assert_eq!(
            fx_cfg.get("backdrop_mode").and_then(|v| v.as_str()),
            Some("transparent")
        );

        let status_cfg = migrated
            .plugins
            .raw_settings("pawsh.status_bar")
            .and_then(|v| v.as_table())
            .expect("migrated pawsh.status_bar settings");
        assert_eq!(
            status_cfg.get("visible").and_then(toml::Value::as_bool),
            Some(false)
        );

        let ssh_cfg = migrated
            .plugins
            .raw_settings("pawsh.ssh")
            .and_then(|v| v.as_table())
            .expect("migrated pawsh.ssh settings");
        assert_eq!(
            ssh_cfg.get("sidebar_open").and_then(toml::Value::as_bool),
            Some(true)
        );
        assert_eq!(
            ssh_cfg
                .get("hosts")
                .and_then(|v| v.as_array())
                .map(Vec::len),
            Some(1)
        );

        // Verify all compiled-in default-enabled plugins activate cleanly on the migrated config
        // while opt-in plugins (`pawsh.ai` with `enabled_by_default == false`) stay inactive!
        let (domain, _) = create_builtin_plugins(&root);
        let mut host = PluginHost::new();
        let expected_default_active = domain
            .iter()
            .filter(|p| p.manifest().enabled_by_default)
            .count();
        for p in domain {
            host.register(p).expect("register plugin");
        }
        host.activate_configured(&migrated.plugins, &root);
        assert_eq!(host.active_count(), expected_default_active);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn p55_synced_keybindings_and_launch_configs_reload_preserving_workspace_trust() {
        use pawsh_app::workbench::launch_configs::WorkbenchLaunchConfigService;
        use pawsh_config::{
            KeybindingOverride, LaunchConfig, LaunchConfigStore, LaunchConfigsFile, LaunchTabSpec,
            WorkspaceTrustFile, WorkspaceTrustStore,
        };
        use pawsh_plugin_api::LaunchConfigService;
        use std::path::Path;

        let root = temp_config_dir("p55-sync-reload");

        // 1. Seed a local workspace_trust.json sentinel that Cloud Sync MUST NEVER alter.
        let trust_store = WorkspaceTrustStore::in_config_dir(&root);
        let mut trust_file = WorkspaceTrustFile::default();
        trust_file.grant_trust(
            Path::new("/Users/alice/trusted-repo"),
            "deadbeef00112233",
            1_735_000_000_000,
        );
        trust_store.save(&trust_file).expect("save local trust");
        let trust_before =
            std::fs::read_to_string(root.join("workspace_trust.json")).expect("read trust");

        // 2. Simulate Cloud Sync atomically updating `<config_root>/launch_configs.toml` and
        //    persisting synced `[keybindings]` into `config.toml`.
        let lc_store = LaunchConfigStore::in_config_dir(&root);
        let mut synced_lc = LaunchConfigsFile::default();
        synced_lc
            .upsert(&LaunchConfig {
                name: "synced-sre-stack".to_string(),
                description: "Synced across machines".to_string(),
                tabs: vec![LaunchTabSpec::default()],
            })
            .expect("upsert synced launch config");
        lc_store
            .save(&synced_lc)
            .expect("save synced launch_configs");

        let svc = WorkbenchLaunchConfigService::new(
            LaunchConfigsFile::default(),
            trust_store.load().expect("load trust"),
        );
        assert_eq!(svc.list_configs().len(), 0);
        let reloaded = lc_store.load().expect("reload launch_configs.toml");
        svc.state.write().user_file = reloaded;
        let summaries = svc.list_configs();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].name, "synced-sre-stack");

        // Verify synced `[keybindings]` round-trips through ConfigStore cleanly.
        let store = ConfigStore::at_dir(&root);
        let mut cfg = AppConfig::default();
        cfg.keybindings.bindings.insert(
            "core.copy_selection".to_string(),
            KeybindingOverride::Single("cmd-shift-c".to_string()),
        );
        store.save_config(&cfg).expect("save synced config.toml");
        let loaded_cfg = store.load_config().expect("reload config.toml");
        assert_eq!(
            loaded_cfg.keybindings.bindings.get("core.copy_selection"),
            Some(&KeybindingOverride::Single("cmd-shift-c".to_string()))
        );

        // Verify `workspace_trust.json` stayed 100% untouched byte-for-byte!
        let trust_after =
            std::fs::read_to_string(root.join("workspace_trust.json")).expect("re-read trust");
        assert_eq!(trust_after, trust_before);

        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
#[cfg(all(
    feature = "plugin-ssh",
    feature = "plugin-split-panes",
    feature = "plugin-status-bar",
    feature = "plugin-themes",
    feature = "plugin-window-effects",
    feature = "plugin-command-palette",
    feature = "plugin-motion",
    feature = "plugin-telemetry",
    feature = "plugin-broadcast",
    feature = "plugin-command-blocks",
    feature = "plugin-intellisense",
    feature = "plugin-highlighter",
    feature = "plugin-ssh-tunnels",
    feature = "plugin-sftp",
    feature = "plugin-scp",
    feature = "plugin-env-isolation",
    feature = "plugin-tabs",
    feature = "plugin-search",
    feature = "plugin-minimap",
    feature = "plugin-notifications",
    feature = "plugin-cloud-sync",
    feature = "plugin-shortcuts-hud",
    feature = "plugin-snippets",
    feature = "plugin-runbooks",
    feature = "plugin-triggers",
    feature = "plugin-recorder",
    feature = "plugin-ai",
    feature = "plugin-serial",
    feature = "plugin-telnet",
    feature = "plugin-containers",
    feature = "plugin-mosh",
    feature = "plugin-mux",
    feature = "plugin-quick-launch",
    feature = "plugin-vnc",
    feature = "plugin-rdp"
))]
mod full_plugin_suite {
    use super::*;
    use pawsh_app::core_settings::{SettingsNavGroup, classify_settings_tab_group};
    use pawsh_app::i18n::{APP_BUNDLES, APP_I18N_OWNER};
    use pawsh_app::session_manager::create_shared_io_runtime;
    use pawsh_app::terminal_pane::prep::CachedRowVisual;
    use pawsh_app::terminal_pane::prep::bench_prep::HeadlessPanePrep;
    use pawsh_app::workbench::actions::core_default_keybinding_entries;
    use pawsh_app::workspace_hub::WorkspaceHubState;
    use pawsh_config::{KeybindingPlatform, KeybindingsConfig, PluginsConfig};
    use pawsh_core::{
        CommandBlockState, CompactCell, CursorBlinkStyle, CursorState, I18nRegistry, Locale,
        LogRotationConfig, NonBlockingLogSink, PluginId, RowFlags, SurfaceStyle, TerminalModeFlags,
        TerminalRow, TerminalSnapshot,
    };
    use pawsh_plugin_api::{
        AsyncRuntimeService, CommandId, HostEvent, PluginState, RemoteCommandRunner,
        RunbooksSyncProvider, SnippetProvider, WorkspaceHub,
    };
    use pawsh_term::{ExportFormat, TerminalEngine};
    use rustc_hash::FxHasher;
    use std::hash::{Hash, Hasher};
    use std::sync::Arc;

    const ALL_PLUGIN_IDS: [&str; 36] = [
        "pawsh.themes",
        "pawsh.window_effects",
        "pawsh.motion",
        "pawsh.split_panes",
        "pawsh.status_bar",
        "pawsh.ssh",
        "pawsh.command_palette",
        "pawsh.telemetry",
        "pawsh.broadcast",
        "pawsh.command_blocks",
        "pawsh.intellisense",
        "pawsh.highlighter",
        "pawsh.ssh_tunnels",
        "pawsh.sftp",
        "pawsh.scp",
        "pawsh.env_isolation",
        "pawsh.tabs",
        "pawsh.search",
        "pawsh.minimap",
        "pawsh.notifications",
        "pawsh.cloud_sync",
        "pawsh.shortcuts_hud",
        "pawsh.snippets",
        "pawsh.runbooks",
        "pawsh.triggers",
        "pawsh.recorder",
        "pawsh.ai",
        "pawsh.serial",
        "pawsh.telnet",
        "pawsh.containers",
        "pawsh.mosh",
        "pawsh.mux",
        "pawsh.quick_launch",
        "pawsh.history",
        "pawsh.vnc",
        "pawsh.rdp",
    ];

    fn make_ascii_test_row(text: &str, cols: usize, generation: u64) -> Arc<TerminalRow> {
        let mut cells = vec![CompactCell::blank(); cols];
        let mut hasher = FxHasher::default();
        let mut last_vis = None;
        for (i, ch) in text.chars().enumerate() {
            if i < cols {
                cells[i].ch = ch;
            }
        }
        for (col, cell) in cells.iter().enumerate() {
            cell.ch.hash(&mut hasher);
            cell.fg.raw_bits().hash(&mut hasher);
            cell.bg.raw_bits().hash(&mut hasher);
            cell.flags.bits().hash(&mut hasher);
            if cell.ch != ' ' {
                last_vis = Some(u16::try_from(col).unwrap_or(u16::MAX));
            }
        }
        Arc::new(TerminalRow {
            generation,
            content_hash: hasher.finish(),
            cells: cells.into_boxed_slice(),
            extras: None,
            last_visible_col: last_vis,
            row_flags: RowFlags::ASCII_ONLY,
            timestamp_unix_ms: 0,
        })
    }

    #[test]
    fn all_thirty_six_plugins_register_activate_toggle_individually_and_enter_core_only_mode() {
        let root = temp_config_dir("full-suite-36");
        let (domain_plugins, ui_plugins) = create_builtin_plugins(&root);
        assert_eq!(domain_plugins.len(), 36);
        assert_eq!(ui_plugins.len(), 36);

        let i18n = Arc::new(I18nRegistry::with_core_bundles(Locale::En));
        i18n.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES);
        let mut host = PluginHost::with_i18n(Arc::clone(&i18n));
        register_core_commands(host.commands_mut());
        let core_cmd_count = host.commands().all().len();

        // Register Core runtime services before activating plugins.
        let rt = create_shared_io_runtime().expect("create io runtime");
        let hub = Arc::new(WorkspaceHubState::new());
        let hub_trait: Arc<dyn WorkspaceHub> = hub;
        host.services()
            .register_core(Arc::new(AsyncRuntimeService(rt.handle().clone())));
        host.services().register_core(Arc::new(hub_trait));

        for plugin in domain_plugins {
            host.register(plugin).expect("register built-in plugin");
        }
        assert_eq!(host.total_count(), 36);
        assert_eq!(host.active_count(), 0);

        // Verify History side-panel docking metadata & full-tab SSH Tunnels exclusion.
        assert!(ui_plugins.iter().any(|u| {
            u.id().as_str() == "pawsh.history"
                && u.supports_panel_dock_switch()
                && u.default_panel_dock() == Some(pawsh_config::SidePanelDock::Right)
                && u.provides_own_panel_dock_control()
        }));
        assert!(ui_plugins.iter().any(|u| {
            u.id().as_str() == "pawsh.ssh_tunnels" && u.default_panel_dock().is_none()
        }));

        // Verify paired UI plugins expose expected extension points.
        assert!(
            ui_plugins
                .iter()
                .any(|u| u.id().as_str() == "pawsh.status_bar" && u.provides_bottom_bar_shell())
        );
        assert!(
            ui_plugins
                .iter()
                .any(|u| u.id().as_str() == "pawsh.themes" && u.settings_tabs().len() == 2)
        );
        assert!(
            ui_plugins
                .iter()
                .any(|u| u.id().as_str() == "pawsh.window_effects" && u.settings_tabs().len() == 1)
        );
        assert!(ui_plugins.iter().any(|u| {
            u.id().as_str() == "pawsh.motion"
                && u.settings_tabs().len() == 1
                && u.settings_tabs()[0].id == "motion"
                && classify_settings_tab_group(&u.settings_tabs()[0])
                    == SettingsNavGroup::Appearance
        }));
        assert!(
            ui_plugins
                .iter()
                .any(|u| u.id().as_str() == "pawsh.highlighter")
        );
        assert!(
            ui_plugins
                .iter()
                .any(|u| u.id().as_str() == "pawsh.env_isolation")
        );
        assert!(ui_plugins.iter().any(|u| u.id().as_str() == "pawsh.sftp"));
        assert!(
            ui_plugins
                .iter()
                .any(|u| u.id().as_str() == "pawsh.ssh_tunnels")
        );
        assert!(ui_plugins.iter().any(|u| {
            u.id().as_str() == "pawsh.tabs"
                && u.settings_tabs().len() == 1
                && u.settings_tabs()[0].id == "tabs"
                && classify_settings_tab_group(&u.settings_tabs()[0]) == SettingsNavGroup::Workflow
        }));
        assert!(ui_plugins.iter().any(|u| {
            u.id().as_str() == "pawsh.search"
                && u.settings_tabs().len() == 1
                && u.settings_tabs()[0].id == "search"
                && classify_settings_tab_group(&u.settings_tabs()[0])
                    == SettingsNavGroup::TerminalTools
        }));
        assert!(ui_plugins.iter().any(|u| {
            u.id().as_str() == "pawsh.minimap"
                && u.settings_tabs().len() == 1
                && u.settings_tabs()[0].id == "minimap"
                && classify_settings_tab_group(&u.settings_tabs()[0])
                    == SettingsNavGroup::Appearance
        }));
        assert!(ui_plugins.iter().any(|u| {
            u.id().as_str() == "pawsh.notifications"
                && u.settings_tabs().len() == 1
                && u.settings_tabs()[0].id == "notifications"
                && classify_settings_tab_group(&u.settings_tabs()[0]) == SettingsNavGroup::Workflow
        }));
        assert!(ui_plugins.iter().any(|u| {
            u.id().as_str() == "pawsh.quick_launch"
                && u.settings_tabs().len() == 1
                && u.settings_tabs()[0].id == "quick_launch"
                && classify_settings_tab_group(&u.settings_tabs()[0]) == SettingsNavGroup::Workflow
        }));
        assert!(ui_plugins.iter().any(|u| {
            u.id().as_str() == "pawsh.cloud_sync"
                && u.settings_tabs().len() == 1
                && u.settings_tabs()[0].id == "cloud_sync"
                && classify_settings_tab_group(&u.settings_tabs()[0]) == SettingsNavGroup::Workflow
        }));
        assert!(ui_plugins.iter().any(|u| {
            u.id().as_str() == "pawsh.shortcuts_hud"
                && u.settings_tabs().len() == 1
                && u.settings_tabs()[0].id == "shortcuts_hud"
                && classify_settings_tab_group(&u.settings_tabs()[0]) == SettingsNavGroup::Workflow
        }));
        assert!(ui_plugins.iter().any(|u| {
            u.id().as_str() == "pawsh.triggers"
                && u.settings_tabs().len() == 1
                && u.settings_tabs()[0].id == "triggers"
                && classify_settings_tab_group(&u.settings_tabs()[0]) == SettingsNavGroup::Workflow
        }));
        assert!(ui_plugins.iter().any(|u| {
            u.id().as_str() == "pawsh.recorder"
                && u.settings_tabs().len() == 1
                && u.settings_tabs()[0].id == "recorder"
                && classify_settings_tab_group(&u.settings_tabs()[0])
                    == SettingsNavGroup::TerminalTools
        }));
        assert!(ui_plugins.iter().any(|u| {
            u.id().as_str() == "pawsh.ai"
                && u.settings_tabs().len() == 1
                && u.settings_tabs()[0].id == "ai"
                && classify_settings_tab_group(&u.settings_tabs()[0]) == SettingsNavGroup::AiAgents
        }));
        assert!(
            ui_plugins
                .iter()
                .any(|u| u.id().as_str() == "pawsh.snippets")
        );
        for remote_id in [
            "pawsh.serial",
            "pawsh.telnet",
            "pawsh.containers",
            "pawsh.mosh",
            "pawsh.mux",
            "pawsh.vnc",
            "pawsh.rdp",
        ] {
            assert!(
                ui_plugins.iter().any(|u| u.id().as_str() == remote_id),
                "missing remote UI plugin {remote_id}"
            );
        }
        for (plugin_id, tab_slug, expected_group) in [
            ("pawsh.mux", "mux", SettingsNavGroup::TerminalTools),
            ("pawsh.vnc", "vnc", SettingsNavGroup::ProtocolsSecurity),
            ("pawsh.rdp", "rdp", SettingsNavGroup::ProtocolsSecurity),
        ] {
            assert!(
                ui_plugins.iter().any(|u| {
                    u.id().as_str() == plugin_id
                        && u.settings_tabs().len() == 1
                        && u.settings_tabs()[0].id == tab_slug
                        && classify_settings_tab_group(&u.settings_tabs()[0]) == expected_group
                }),
                "expected {plugin_id} to contribute {expected_group:?} settings tab `{tab_slug}`"
            );
        }
        assert!(
            ui_plugins
                .iter()
                .any(|u| { u.id().as_str() == "pawsh.vnc" && u.provides_desktop_controls() })
        );
        assert!(
            ui_plugins
                .iter()
                .any(|u| { u.id().as_str() == "pawsh.rdp" && u.provides_desktop_controls() })
        );

        // Verify CLI flags registered at init() cover all plugin switches.
        let registered_flags: Vec<&str> = host.cli_flags().iter().map(|f| f.flag).collect();
        for expected in [
            "--theme",
            "--backdrop",
            "--opacity",
            "--reduce-motion",
            "--motion-preset",
            "--open-sidebar",
            "--no-sidebar",
            "--open-quick-connect",
            "--open-history",
        ] {
            assert!(
                registered_flags.contains(&expected),
                "missing expected CLI flag {expected}"
            );
        }

        // 1. Default activation activates 35 default-enabled plugins and keeps `pawsh.ai`
        //    strictly INACTIVE (`enabled_by_default: false`, zero runtime overhead!).
        let default_cfg = PluginsConfig::default();
        host.activate_configured(&default_cfg, &root);
        assert_eq!(host.active_count(), 35);
        assert_eq!(
            host.state_of(&PluginId::new("pawsh.ai")),
            Some(PluginState::Inactive),
            "pawsh.ai MUST remain disabled by default at runtime"
        );
        assert!(
            host.services()
                .get::<pawsh_plugin_ai::AiAssistantService>()
                .is_none(),
            "disabled pawsh.ai must not register AiAssistantService"
        );
        assert!(
            host.commands()
                .get(&CommandId::from("pawsh.ai.explain_failed_command"))
                .is_none(),
            "disabled pawsh.ai must not register AI commands"
        );

        // Explicitly enable `pawsh.ai` so all 36 plugins are active for full-suite checks.
        let mut all_cfg = default_cfg.clone();
        all_cfg.set_enabled("pawsh.ai", true);
        host.activate_plugin(&PluginId::new("pawsh.ai"), &all_cfg, &root)
            .expect("activate opt-in pawsh.ai plugin");
        assert_eq!(host.active_count(), 36);
        for id in ALL_PLUGIN_IDS {
            assert_eq!(
                host.state_of(&PluginId::new(id)),
                Some(PluginState::Active),
                "plugin {id} failed to activate"
            );
        }

        // Verify cross-plugin ServiceRegistry & transport wiring across all 36 plugins.
        assert!(host.services().get::<AsyncRuntimeService>().is_some());
        assert!(host.services().get::<Arc<dyn WorkspaceHub>>().is_some());
        assert!(
            host.services()
                .get::<Arc<dyn RemoteCommandRunner>>()
                .is_some()
        );
        assert!(host.services().get::<Arc<dyn SnippetProvider>>().is_some());
        assert!(
            host.services()
                .get::<Arc<dyn RunbooksSyncProvider>>()
                .is_some()
        );
        assert!(
            host.services()
                .get::<pawsh_plugin_recorder::RecorderService>()
                .is_some()
        );
        assert!(
            host.services()
                .get::<pawsh_plugin_ai::AiAssistantService>()
                .is_some()
        );
        assert!(
            host.services()
                .get::<pawsh_plugin_window_effects::WindowEffectsDescriptorHandle>()
                .is_some()
        );
        assert!(!host.output_observers().is_empty());
        for transport_id in [
            "ssh", "serial", "telnet", "tcp", "docker", "podman", "k8s", "mosh", "tmux-cc", "mux",
        ] {
            assert!(
                host.transport_provider(transport_id).is_some(),
                "missing registered transport provider `{transport_id}`"
            );
        }
        for desktop_scheme in ["vnc", "vncs", "rdp"] {
            assert!(
                host.desktop_provider(desktop_scheme).is_some(),
                "missing registered desktop provider `{desktop_scheme}`"
            );
        }
        assert!(!host.quick_connect_providers().is_empty());
        assert!(host.commands().all().len() > core_cmd_count + 36);
        assert!(!host.hook_mask().is_empty());

        // Verify Themes, Window Effects, and Motion UI providers return rich non-core defaults when active.
        let themes_ui = ui_plugins
            .iter()
            .find(|u| u.id().as_str() == "pawsh.themes")
            .unwrap();
        assert!(themes_ui.provide_theme_palette().is_some());
        let fx_ui = ui_plugins
            .iter()
            .find(|u| u.id().as_str() == "pawsh.window_effects")
            .unwrap();
        let mut decorated = SurfaceStyle::core_opaque();
        fx_ui.decorate_surface(&mut decorated);
        assert_eq!(decorated.backdrop_mode, BackdropMode::Acrylic);

        // 2. Toggle EACH of the 36 plugins OFF individually and verify exact purge + zero blast radius.
        for target_id in ALL_PLUGIN_IDS {
            let pid = PluginId::new(target_id);
            host.deactivate_plugin(&pid)
                .expect("deactivate individual plugin");
            assert_eq!(host.state_of(&pid), Some(PluginState::Inactive));
            assert_eq!(host.active_count(), 35);

            if target_id == "pawsh.ssh" {
                assert!(host.transport_provider("ssh").is_none());
                assert!(
                    host.services()
                        .get::<Arc<dyn RemoteCommandRunner>>()
                        .is_none(),
                    "deactivating pawsh.ssh must auto-purge RemoteCommandRunner"
                );
                // Core services remain untouched.
                assert!(host.services().get::<Arc<dyn WorkspaceHub>>().is_some());
                assert!(host.services().get::<AsyncRuntimeService>().is_some());
            } else {
                assert!(host.transport_provider("ssh").is_some());
                assert!(
                    host.services()
                        .get::<Arc<dyn RemoteCommandRunner>>()
                        .is_some()
                );
            }
            if target_id == "pawsh.snippets" {
                assert!(host.services().get::<Arc<dyn SnippetProvider>>().is_none());
            }
            if target_id == "pawsh.runbooks" {
                assert!(
                    host.services()
                        .get::<Arc<dyn RunbooksSyncProvider>>()
                        .is_none()
                );
            }
            if target_id == "pawsh.ai" {
                assert!(
                    host.services()
                        .get::<pawsh_plugin_ai::AiAssistantService>()
                        .is_none()
                );
            }
            if target_id == "pawsh.mux" {
                assert!(host.transport_provider("tmux-cc").is_none());
                assert!(host.transport_provider("mux").is_none());
            }
            if target_id == "pawsh.vnc" {
                assert!(host.desktop_provider("vnc").is_none());
                assert!(host.desktop_provider("vncs").is_none());
                assert!(host.desktop_provider("rdp").is_some());
            }
            if target_id == "pawsh.rdp" {
                assert!(host.desktop_provider("rdp").is_none());
                assert!(host.desktop_provider("vnc").is_some());
            }

            assert!(
                host.commands().all().iter().all(|c| c.owner != pid),
                "disabled plugin {target_id} left stale commands"
            );

            host.activate_plugin(&pid, &all_cfg, &root)
                .expect("reactivate individual plugin");
            assert_eq!(host.state_of(&pid), Some(PluginState::Active));
            assert_eq!(host.active_count(), 36);
        }

        // 3. Disable ALL 36 plugins -> pure Core-Only Mode!
        host.deactivate_all();
        assert_eq!(host.active_count(), 0);
        assert!(host.hook_mask().is_empty());
        assert!(host.output_observers().is_empty());
        assert!(host.transport_provider("ssh").is_none());
        assert!(host.transport_provider("serial").is_none());
        assert!(host.transport_provider("telnet").is_none());
        assert!(host.transport_provider("docker").is_none());
        assert!(host.transport_provider("mosh").is_none());
        assert!(host.transport_provider("tmux-cc").is_none());
        assert!(host.transport_provider("mux").is_none());
        assert!(host.desktop_provider("vnc").is_none());
        assert!(host.desktop_provider("vncs").is_none());
        assert!(host.desktop_provider("rdp").is_none());
        assert!(host.quick_connect_providers().is_empty());
        assert!(
            host.services()
                .get::<Arc<dyn RemoteCommandRunner>>()
                .is_none()
        );
        assert!(host.services().get::<Arc<dyn SnippetProvider>>().is_none());
        assert!(
            host.services()
                .get::<Arc<dyn RunbooksSyncProvider>>()
                .is_none()
        );
        assert!(host.services().get::<Arc<dyn WorkspaceHub>>().is_some());
        assert_eq!(host.commands().all().len(), core_cmd_count);
        for id in ALL_PLUGIN_IDS {
            assert_eq!(
                host.state_of(&PluginId::new(id)),
                Some(PluginState::Inactive)
            );
        }

        // 4. Re-enable default plugins live -> 35 active (with pawsh.ai still opt-in).
        host.activate_configured(&default_cfg, &root);
        assert_eq!(host.active_count(), 35);
        assert_eq!(
            host.state_of(&PluginId::new("pawsh.ai")),
            Some(PluginState::Inactive)
        );
        assert!(host.transport_provider("ssh").is_some());
        assert!(
            host.services()
                .get::<Arc<dyn RemoteCommandRunner>>()
                .is_some()
        );

        // 5. Clean shutdown.
        host.shutdown_all();
        assert_eq!(host.active_count(), 0);
        assert!(host.hook_mask().is_empty());
        assert!(host.output_observers().is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn all_thirty_six_builtin_plugins_and_core_have_zero_default_keybinding_conflicts_on_both_platforms()
     {
        let root = temp_config_dir("keybinding-conflicts-36");
        let (domain_plugins, _) = create_builtin_plugins(&root);
        assert_eq!(domain_plugins.len(), 36);

        let mut host = PluginHost::new();
        register_core_commands(host.commands_mut());
        let rt = create_shared_io_runtime().expect("create io runtime");
        let hub: Arc<dyn WorkspaceHub> = Arc::new(WorkspaceHubState::new());
        host.services()
            .register_core(Arc::new(AsyncRuntimeService(rt.handle().clone())));
        host.services().register_core(Arc::new(hub));

        for plugin in domain_plugins {
            host.register(plugin).expect("register built-in plugin");
        }
        // Enable ALL 36 plugins (including opt-in `pawsh.ai`) to test worst-case conflict surface!
        let mut all_cfg = PluginsConfig::default();
        all_cfg.set_enabled("pawsh.ai", true);
        host.activate_configured(&all_cfg, &root);
        assert_eq!(host.active_count(), 36);

        let overrides = KeybindingsConfig::new();
        for platform in [KeybindingPlatform::MacOs, KeybindingPlatform::Other] {
            let core_entries = core_default_keybinding_entries(true, platform);
            let conflicts =
                host.commands()
                    .detect_keybinding_conflicts(&overrides, &core_entries, platform);
            assert!(
                conflicts.is_empty(),
                "expected ZERO default keybinding conflicts across Core + all 31 plugins on {platform:?}, got: {conflicts:#?}"
            );
        }

        host.shutdown_all();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wave3_runtime_bridges_connect_snippets_recorder_and_command_blocks_ai() {
        let root = temp_config_dir("wave3-bridges");
        let (domain_plugins, _) = create_builtin_plugins(&root);

        let mut host = PluginHost::new();
        register_core_commands(host.commands_mut());
        let rt = create_shared_io_runtime().expect("create io runtime");
        let hub: Arc<dyn WorkspaceHub> = Arc::new(WorkspaceHubState::new());
        host.services()
            .register_core(Arc::new(AsyncRuntimeService(rt.handle().clone())));
        host.services().register_core(Arc::new(hub));

        for plugin in domain_plugins {
            host.register(plugin).expect("register built-in plugin");
        }
        let default_cfg = PluginsConfig::default();
        host.activate_configured(&default_cfg, &root);

        // 1. Snippets -> Command Palette fuzzy search bridge via `ServiceRegistry`.
        let snippet_provider =
            pawsh_plugin_command_palette::search::resolve_snippet_provider(host.services())
                .expect("pawsh.snippets registers SnippetProvider");
        let palette_items = pawsh_plugin_command_palette::search::build_palette_items_with_snippets(
            "",
            host.commands(),
            host.quick_connect_providers(),
            Some(snippet_provider.as_ref()),
            None,
        );
        assert!(
            palette_items.iter().any(|item| matches!(
                item,
                pawsh_plugin_command_palette::search::PaletteItem::Snippet(_)
            )),
            "expected seeded snippets to surface in Command Palette"
        );

        // 2. Recorder -> TerminalEngine live scrollback export bridge (TXT / ANSI / HTML).
        let recorder = host
            .services()
            .get::<pawsh_plugin_recorder::RecorderService>()
            .expect("pawsh.recorder registers RecorderService");
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 500);
        engine.process_bytes(b"hello \x1b[32mpawsh\x1b[0m export\r\nsecond line\r\n");
        let palette = ThemePalette::core_default();
        let target = SessionTarget::local_default();
        for (fmt, ext) in [
            (ExportFormat::PlainText, "txt"),
            (ExportFormat::RawAnsi, "ans"),
            (ExportFormat::StyledHtml, "html"),
        ] {
            let exported = recorder
                .export_engine(&engine, fmt, None, &palette, &target)
                .expect("export_engine succeeds");
            assert!(
                exported.is_file(),
                "expected exported {ext} file at {}",
                exported.display()
            );
            let content = std::fs::read_to_string(&exported).expect("read exported file");
            assert!(
                content.contains("pawsh") && content.contains("second line"),
                "exported {ext} content missing terminal lines"
            );
        }

        // 3. Command Blocks -> AI "Explain & Fix" visibility strictly gated on `pawsh.ai` active state!
        let failed = CommandBlockState::Finished { exit_code: Some(2) };
        assert!(
            !pawsh_plugin_command_blocks::overlay::should_show_explain_fix_button(
                failed,
                host.commands()
            ),
            "Explain & Fix MUST be hidden when pawsh.ai is disabled by default"
        );

        let mut ai_cfg = default_cfg;
        ai_cfg.set_enabled("pawsh.ai", true);
        host.activate_plugin(&PluginId::new("pawsh.ai"), &ai_cfg, &root)
            .expect("enable pawsh.ai");
        assert!(
            pawsh_plugin_command_blocks::overlay::should_show_explain_fix_button(
                failed,
                host.commands()
            ),
            "Explain & Fix MUST appear on failed OSC 133 blocks when pawsh.ai is active"
        );
        assert!(
            !pawsh_plugin_command_blocks::overlay::should_show_explain_fix_button(
                CommandBlockState::Finished { exit_code: Some(0) },
                host.commands()
            ),
            "Explain & Fix MUST stay hidden on successful blocks"
        );

        host.shutdown_all();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unified_i18n_en_and_zh_cn_live_switching_covers_core_and_plugins() {
        let root = temp_config_dir("i18n-all-30");
        let i18n = Arc::new(I18nRegistry::with_core_bundles(Locale::En));
        i18n.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES);
        let mut host = PluginHost::with_i18n(Arc::clone(&i18n));

        let (domain_plugins, _) = create_builtin_plugins(&root);
        for plugin in domain_plugins {
            host.register(plugin).expect("register plugin");
        }
        let mut all_cfg = PluginsConfig::default();
        all_cfg.set_enabled("pawsh.ai", true);
        host.activate_configured(&all_cfg, &root);

        // Verify representative EN keys resolve cleanly across Core + ALL 30 plugins.
        let probe_keys = [
            "core.preferences",
            "core.language.section",
            "core.clipboard.section",
            "core.window.section",
            "core.close_confirm.title_window",
            "core.context_menu.copy",
            "core.cursor.blink.smooth_fade",
            "core.logging.open_dir",
            "core.plugins.meta.pawsh.snippets.name",
            "core.plugins.meta.pawsh.triggers.name",
            "core.plugins.meta.pawsh.recorder.name",
            "core.plugins.meta.pawsh.ai.name",
            "core.plugins.meta.pawsh.serial.name",
            "core.plugins.meta.pawsh.telnet.name",
            "core.plugins.meta.pawsh.containers.name",
            "core.plugins.meta.pawsh.mosh.name",
            "core.plugins.meta.pawsh.mux.name",
            "core.plugins.meta.pawsh.vnc.name",
            "core.plugins.meta.pawsh.rdp.name",
            "core.plugins.meta.pawsh.external_runtime.name",
            "desktop.drawer.title",
            "cmd.core.new_window.title",
            "cmd.core.next_tab.title",
            "cmd.core.quit.title",
            "themes.tab.themes",
            "window_effects.tab.acrylic",
            "motion.plugin.name",
            "split_panes.zoomed",
            "status_bar.no_session",
            "palette.section.commands",
            "palette.section.snippets",
            "ssh.settings.sec_reconnect",
            "telemetry.tab.title",
            "broadcast.titlebar.label",
            "command_blocks.tab.title",
            "command_blocks.action.explain_fix",
            "intellisense.settings.tab_label",
            "highlighter.tab.title",
            "cmd.pawsh.highlighter.toggle.title",
            "cmd.intellisense.trigger.title",
            "ssh_tunnels.title",
            "sftp.title",
            "scp.tab.title",
            "env_isolation.tab.title",
            "tabs.settings.tab_label",
            "search.tab.label",
            "minimap.tab.label",
            "notifications.tab.title",
            "quick_launch.tab.title",
            "core.plugins.meta.pawsh.quick_launch.name",
            "history_panel.panel.title",
            "core.plugins.meta.pawsh.history.name",
            "core.panel_dock.move_left",
            "core.workspace.section.panel_positions",
            "cloud_sync.tab.label",
            "shortcuts_hud.settings.tab_label",
            "triggers.tab.title",
            "recorder.tab.label",
            "ai.tab.label",
            "mux.settings.tab_label",
            "mux.panel.title",
        ];

        let en_snap = i18n.snapshot();
        for key in probe_keys {
            let val = en_snap.t(key);
            assert_ne!(
                val.as_ref(),
                key,
                "missing English translation for key `{key}`"
            );
        }

        // Switch live to Simplified Chinese (`zh-CN`) and verify translations update!
        let rev_before = i18n.revision();
        let rev_after = i18n.set_locale(Locale::ZhCn);
        assert!(rev_after > rev_before);

        let zh_snap = i18n.snapshot();
        assert_eq!(zh_snap.locale(), Locale::ZhCn);
        for key in probe_keys {
            let en_val = en_snap.t(key);
            let zh_val = zh_snap.t(key);
            assert_ne!(
                zh_val.as_ref(),
                key,
                "missing zh-CN translation for key `{key}`"
            );
            assert_ne!(
                zh_val.as_ref(),
                en_val.as_ref(),
                "expected localized zh-CN translation to differ from EN for `{key}`"
            );
        }

        // Fallback to key itself when missing.
        assert_eq!(zh_snap.t("nonexistent.demo.key"), "nonexistent.demo.key");

        host.shutdown_all();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn follow_system_light_dark_theme_and_cursor_blink_invariants() {
        let root = temp_config_dir("follow-system-theme");

        // Core-only light & dark palettes are distinct.
        let dark_core = ThemePalette::core_default();
        let light_core = ThemePalette::core_light_default();
        assert!(!dark_core.is_light);
        assert!(light_core.is_light);
        assert_ne!(dark_core.colors.term_bg, light_core.colors.term_bg);

        // `pawsh-plugin-themes` resolves distinct Light vs Dark palettes when activated in FollowSystem mode.
        let themes_dir = pawsh_plugin_themes::default_themes_dir(&root);
        let (themes_domain, themes_ui) = pawsh_plugin_themes::create_plugin(themes_dir);
        let mut host = PluginHost::new();
        host.register(themes_domain).expect("register themes");
        let mut cfg = PluginsConfig::default();
        cfg.set_raw(
            "pawsh.themes",
            toml::toml! {
                follow_system = true
                light_theme_id = "pawsh-porcelain"
                dark_theme_id = "pawsh-obsidian"
            }
            .into(),
        );
        host.activate_configured(&cfg, &root);

        let dark_p = themes_ui
            .provide_theme_palette_for_tone(ThemeTone::Dark)
            .expect("dark theme palette");
        let light_p = themes_ui
            .provide_theme_palette_for_tone(ThemeTone::Light)
            .expect("light theme palette");
        assert!(!dark_p.is_light);
        assert!(light_p.is_light);
        assert_ne!(dark_p.id, light_p.id);

        // CursorBlinkStyle invariants: Solid schedules ZERO timers; blinking styles schedule timers.
        assert!(CursorBlinkStyle::Solid.tick_interval(530).is_none());
        assert_eq!(CursorBlinkStyle::Solid.opacity_at(0.75, 530, false), 1.0);
        assert!(CursorBlinkStyle::StepBlink.tick_interval(530).is_some());
        assert!(CursorBlinkStyle::SmoothFade.tick_interval(530).is_some());
        assert!(CursorBlinkStyle::Pulse.tick_interval(530).is_some());
        // Reduced motion keeps cursor steady at 1.0 across all styles.
        for style in CursorBlinkStyle::ALL {
            assert_eq!(style.opacity_at(0.6, 530, true), 1.0);
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn system_accent_plugin_integration_updates_resolved_accent_and_fg_across_tones() {
        let root = temp_config_dir("system-accent-themes");
        let themes_dir = pawsh_plugin_themes::default_themes_dir(&root);
        let (themes_domain, themes_ui) = pawsh_plugin_themes::create_plugin(themes_dir);

        let mut host = PluginHost::new();
        host.register(themes_domain).expect("register themes");
        let mut cfg = PluginsConfig::default();
        cfg.set_raw(
            "pawsh.themes",
            toml::toml! {
                follow_system = true
                use_system_accent = true
                light_theme_id = "pawsh-porcelain"
                dark_theme_id = "pawsh-obsidian"
            }
            .into(),
        );
        host.activate_configured(&cfg, &root);

        // 1. Dispatch bright yellow OS accent -> Dark keeps vibrant yellow + dark accent_fg,
        //    Light adapts luminance <= 0.42 while maintaining >= 4.5:1 accent_fg contrast.
        let bright_yellow = RgbColor::from_u32(0xFFCC00);
        let actions = host.dispatch_host_event(&HostEvent::SystemAccentChanged {
            accent: Some(bright_yellow),
        });
        assert!(
            !actions.is_empty(),
            "SystemAccentChanged should trigger appearance refresh when use_system_accent = true"
        );

        let dark_yellow_palette = themes_ui
            .provide_theme_palette_for_appearance(ThemeTone::Dark, None)
            .expect("dark palette with cached OS accent");
        let dark_yellow_theme =
            ResolvedTheme::resolve(&dark_yellow_palette, &SurfaceStyle::core_opaque());
        assert!(!dark_yellow_theme.palette.is_light);
        assert_eq!(dark_yellow_theme.palette.colors.accent, bright_yellow);
        assert_eq!(dark_yellow_theme.accent, rgb_to_hsla(bright_yellow, 1.0));
        assert_eq!(
            dark_yellow_theme.accent_fg,
            rgb_to_hsla(RgbColor::BLACK, 1.0)
        );

        let light_yellow_palette = themes_ui
            .provide_theme_palette_for_appearance(ThemeTone::Light, Some(bright_yellow))
            .expect("light palette with adapted OS accent");
        let light_yellow_theme =
            ResolvedTheme::resolve(&light_yellow_palette, &SurfaceStyle::core_opaque());
        let expected_light_yellow = adapt_accent_for_tone(bright_yellow, ThemeTone::Light);
        assert!(light_yellow_theme.palette.is_light);
        assert_eq!(
            light_yellow_theme.palette.colors.accent,
            expected_light_yellow
        );
        assert_eq!(
            light_yellow_theme.accent,
            rgb_to_hsla(expected_light_yellow, 1.0)
        );
        assert!(
            contrast_ratio(
                accent_foreground_rgb(light_yellow_theme.palette.colors.accent),
                light_yellow_theme.palette.colors.accent,
            ) >= 4.5
        );

        // 2. Dispatch mid-dark Windows blue -> both Dark & Light apply #0078D4 with white accent_fg.
        let win_blue = RgbColor::from_u32(0x0078D4);
        let _ = host.dispatch_host_event(&HostEvent::SystemAccentChanged {
            accent: Some(win_blue),
        });
        for tone in [ThemeTone::Dark, ThemeTone::Light] {
            let palette = themes_ui
                .provide_theme_palette_for_appearance(tone, None)
                .expect("palette after live SystemAccentChanged");
            let resolved = ResolvedTheme::resolve(&palette, &SurfaceStyle::core_opaque());
            assert_eq!(resolved.palette.colors.accent, win_blue);
            assert_eq!(resolved.accent, rgb_to_hsla(win_blue, 1.0));
            assert_eq!(resolved.accent_fg, rgb_to_hsla(RgbColor::WHITE, 1.0));
        }

        // 3. Dispatch extreme dark navy -> Dark tone lifts luminance >= 0.16; Light keeps raw navy.
        let deep_navy = RgbColor::from_u32(0x001133);
        let _ = host.dispatch_host_event(&HostEvent::SystemAccentChanged {
            accent: Some(deep_navy),
        });
        let dark_navy_palette = themes_ui
            .provide_theme_palette_for_appearance(ThemeTone::Dark, None)
            .expect("dark palette with lifted navy");
        let dark_navy_theme =
            ResolvedTheme::resolve(&dark_navy_palette, &SurfaceStyle::core_opaque());
        assert_eq!(
            dark_navy_theme.palette.colors.accent,
            adapt_accent_for_tone(deep_navy, ThemeTone::Dark)
        );
        assert!(
            contrast_ratio(
                accent_foreground_rgb(dark_navy_theme.palette.colors.accent),
                dark_navy_theme.palette.colors.accent,
            ) >= 4.5
        );

        let light_navy_palette = themes_ui
            .provide_theme_palette_for_appearance(ThemeTone::Light, None)
            .expect("light palette with raw deep navy");
        let light_navy_theme =
            ResolvedTheme::resolve(&light_navy_palette, &SurfaceStyle::core_opaque());
        assert_eq!(light_navy_theme.palette.colors.accent, deep_navy);
        assert_eq!(
            light_navy_theme.accent_fg,
            rgb_to_hsla(RgbColor::WHITE, 1.0)
        );

        host.shutdown_all();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn row_highlighter_and_env_isolation_integrate_cleanly_with_canvas_prep() {
        let root = temp_config_dir("hl-env-prep");
        let theme = ResolvedTheme::core_default();
        let mut prep = HeadlessPanePrep::new();

        // Construct and activate real `pawsh.highlighter` & `pawsh.env_isolation` plugins.
        let (hl_domain, hl_ui) = pawsh_plugin_highlighter::create_plugin();
        let (env_domain, env_ui) = pawsh_plugin_env_isolation::create_plugin();
        let mut host = PluginHost::new();
        host.register(hl_domain).expect("register highlighter");
        host.register(env_domain).expect("register env isolation");
        host.activate_configured(&PluginsConfig::default(), &root);

        let highlighter = hl_ui
            .provide_row_highlighter()
            .expect("highlighter provides RowHighlighter when active");

        let rows = vec![
            make_ascii_test_row("2026-12-20 ERROR failed to connect to 10.0.0.1", 80, 1),
            make_ascii_test_row("2026-12-20 WARN retrying handshake", 80, 2),
            make_ascii_test_row("2026-12-20 INFO session ready", 80, 3),
        ];
        let snap = TerminalSnapshot {
            size: TerminalSize::new(80, 3),
            rows: rows.into(),
            cursor: CursorState::default(),
            mode: TerminalModeFlags::empty(),
            display_offset: 0,
            history_size: 0,
            title: None,
            selection: None,
            generation: 1,
            damaged_rows_hint: 0b111,
            abs_top_line: 0,
            cwd: None,
            visible_blocks: pawsh_core::empty_visible_blocks(),
            prompt_marks: pawsh_core::empty_prompt_marks(),
        };

        let s1 =
            prep.prepare_frame_with_highlighter(&snap, &theme, true, Some(highlighter.as_ref()));
        assert_eq!(s1.tier1_builds, 3);
        assert_eq!(s1.shape_calls, 0);
        // Ensure row 0 stayed in Tier 1 AsciiDirect and received styled glyphs.
        assert!(matches!(
            prep.cache.prepared_rows()[0].as_ref(),
            CachedRowVisual::AsciiDirect { .. }
        ));

        // Second frame with identical snapshot hits row slot cache 100% (0 builds).
        let s2 =
            prep.prepare_frame_with_highlighter(&snap, &theme, true, Some(highlighter.as_ref()));
        assert_eq!(s2.slot_hits, 3);
        assert_eq!(s2.tier1_builds, 0);

        // Verify `pawsh.env_isolation` resolves Prod / Staging / Dev styles cleanly.
        let mut prod_target = SessionTarget::local_default();
        prod_target.env_tag = Some("prod".to_string());
        let prod_style = env_ui
            .resolve_environment_style(&prod_target)
            .expect("prod environment visual style");
        assert_eq!(prod_style.id, "prod");
        assert!(prod_style.require_broadcast_confirm);
        assert!(prod_style.titlebar_tint.is_some());
        assert!(prod_style.border_color.is_some());
        assert!(prod_style.watermark_text.is_some());

        let mut dev_target = SessionTarget::local_default();
        dev_target.env_tag = Some("dev".to_string());
        let dev_style = env_ui
            .resolve_environment_style(&dev_target)
            .expect("dev environment visual style");
        assert_eq!(dev_style.id, "dev");
        assert!(!dev_style.require_broadcast_confirm);

        host.shutdown_all();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn osc133_command_blocks_end_to_end_track_collapse_and_extract() {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 1000);
        let stream = concat!(
            "\x1b]7;file://localhost/workspace/pawsh\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07echo hello-pawsh\r\n",
            "\x1b]133;C\x07line 1\r\nline 2\r\nline 3\r\n",
            "\x1b]133;D;0\x07",
            "\x1b]133;A\x07$ \x1b]133;B\x07git st"
        );
        engine.process_bytes(stream.as_bytes());

        assert_eq!(engine.cwd(), Some("/workspace/pawsh"));
        assert_eq!(engine.active_line_before_cursor(), "git st");
        assert!(engine.command_blocks().len() >= 2);

        let first_id = engine.command_blocks()[0].id;
        let cmd = engine
            .extract_block_command(first_id)
            .expect("extract command");
        assert!(cmd.contains("echo hello-pawsh"), "got cmd: {cmd:?}");
        let output = engine
            .extract_block_output(first_id)
            .expect("extract output");
        assert!(output.contains("line 1") && output.contains("line 3"));

        // Collapse block -> snapshot reflects collapsed summary span without mutating grid.
        assert!(engine.toggle_block_collapsed(first_id));
        let snap_collapsed = engine.sync_snapshot();
        assert!(
            snap_collapsed
                .visible_blocks
                .iter()
                .any(|b| b.id == first_id && b.collapsed)
        );

        // Expand block -> original output intact.
        assert!(engine.toggle_block_collapsed(first_id));
        let output_after = engine.extract_block_output(first_id).unwrap();
        assert_eq!(output_after, output);
    }

    #[test]
    fn non_blocking_rotating_file_logging_writes_rotates_and_flushes() {
        let dir = temp_config_dir("logging-rotation");
        let (sink, guard) = NonBlockingLogSink::new(LogRotationConfig {
            dir: dir.clone(),
            file_prefix: "pawsh".to_string(),
            max_file_bytes: 512,
            max_files: 3,
            channel_capacity: 256,
        })
        .expect("init non-blocking log sink");

        for i in 0..40 {
            let line =
                format!("2026-12-20T12:00:00Z INFO pawsh::test record={i:03} payload=abcdefghij\n");
            assert!(sink.try_enqueue_bytes(line.as_bytes()));
        }
        guard.flush();

        let stats = sink.stats().snapshot();
        assert_eq!(stats.records_written, 40);
        assert!(stats.bytes_written > 1500);
        assert!(stats.rotations >= 1, "expected at least one size rotation");

        let log_files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".log"))
            .collect();
        assert!(!log_files.is_empty());
        assert!(
            log_files.len() <= 3,
            "expected <= max_files (3) retained log files"
        );

        drop(guard);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn motion_plugin_contributes_settings_tab_cli_flags_and_instant_fallback() {
        let root = temp_config_dir("motion-integration");
        let (motion_domain, motion_ui) = pawsh_plugin_motion::create_plugin();

        let mut host = PluginHost::new();
        host.register(motion_domain)
            .expect("register pawsh.motion domain plugin");

        // Verify CLI flags registered at init().
        let flags: Vec<&str> = host.cli_flags().iter().map(|f| f.flag).collect();
        assert!(flags.contains(&"--reduce-motion"));
        assert!(flags.contains(&"--motion-preset"));

        let parsed = parse_cli_args(
            ["--motion-preset", "low_end", "--reduce-motion"],
            host.cli_flags(),
        );
        assert!(
            parsed
                .plugin_flags
                .iter()
                .any(|(f, v)| f == "--motion-preset" && v.as_deref() == Some("low_end"))
        );
        assert!(
            parsed
                .plugin_flags
                .iter()
                .any(|(f, _)| f == "--reduce-motion")
        );

        // Verify `"motion"` settings tab metadata & Appearance group classification.
        let tabs = motion_ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].id, "motion");
        assert_eq!(
            classify_settings_tab_group(&tabs[0]),
            SettingsNavGroup::Appearance
        );

        // Activate domain plugin and verify OS reduce-motion-aware policy resolution.
        host.activate_configured(&PluginsConfig::default(), &root);
        let active_policy = motion_ui
            .provide_motion_policy_for(false)
            .expect("active motion plugin provides MotionPolicy");
        assert!(active_policy.enabled);
        assert!(!active_policy.effective_reduced_motion);

        let os_reduced_policy = motion_ui
            .provide_motion_policy_for(true)
            .expect("FollowSystem + OS reduce_motion resolves policy");
        assert!(!os_reduced_policy.enabled);
        assert!(os_reduced_policy.effective_reduced_motion);

        // When `pawsh.motion` is deactivated / not active in UiExtensionRegistry, fallback is instant.
        host.deactivate_plugin(&PluginId::new("pawsh.motion"))
            .expect("deactivate motion plugin");
        assert!(
            host.commands()
                .all()
                .iter()
                .all(|c| c.owner.as_str() != "pawsh.motion")
        );
        let empty_ui = UiExtensionRegistry::new();
        assert_eq!(
            empty_ui.resolve_motion_policy_for(false),
            MotionPolicy::instant()
        );
        assert_eq!(
            resolve_workbench_motion_policy(&empty_ui, false, None),
            MotionPolicy::instant()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn oobe_compiled_plugin_catalog_matches_registered_plugins_and_defaults() {
        use pawsh_app::oobe::{
            OobeLaunchConfig, OobePresetBundle, OobeState, compiled_plugin_options,
        };
        use std::collections::BTreeMap;

        let root = temp_config_dir("oobe-catalog-parity");
        let (mut domain_plugins, _) = create_builtin_plugins(&root);
        #[cfg(feature = "external-plugins")]
        {
            let ext_host = pawsh_app::bootstrap::create_external_plugin_host(&root);
            domain_plugins.push(ext_host.as_pawsh_plugin());
        }

        let mut registered: BTreeMap<String, bool> = BTreeMap::new();
        for plugin in &domain_plugins {
            let manifest = plugin.manifest();
            registered.insert(manifest.id.to_string(), manifest.enabled_by_default);
        }

        let oobe_options = compiled_plugin_options();
        let oobe_map: BTreeMap<String, bool> = oobe_options
            .iter()
            .map(|opt| (opt.id.clone(), opt.default_enabled))
            .collect();

        assert_eq!(
            oobe_options.len(),
            oobe_map.len(),
            "duplicate plugin IDs in OOBE compiled_plugin_options()"
        );
        assert_eq!(
            oobe_map.keys().collect::<Vec<_>>(),
            registered.keys().collect::<Vec<_>>(),
            "OOBE compiled plugin IDs must match registered plugins"
        );
        assert_eq!(
            oobe_map, registered,
            "OOBE default_enabled flags must match plugin manifests"
        );

        // Verify Minimal preset disables all plugins except pawsh.themes when activated on PluginHost.
        let mut state = OobeState::new(OobeLaunchConfig::default());
        state.apply_preset(OobePresetBundle::Minimal);
        let result = state.build_result(false);
        let mut cfg = AppConfig::default();
        result.apply_to_app_config(&mut cfg);

        let mut host = PluginHost::new();
        let rt = create_shared_io_runtime().expect("create io runtime");
        let hub = Arc::new(WorkspaceHubState::new());
        let hub_trait: Arc<dyn WorkspaceHub> = hub;
        host.services()
            .register_core(Arc::new(AsyncRuntimeService(rt.handle().clone())));
        host.services().register_core(Arc::new(hub_trait));
        for plugin in domain_plugins {
            host.register(plugin).expect("register plugin");
        }
        host.activate_configured(&cfg.plugins, &root);
        assert_eq!(host.active_count(), 1);
        assert!(host.is_active(&PluginId::new("pawsh.themes")));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn multi_protocol_connection_submenu_and_providers_reflect_live_plugin_toggle() {
        let root = temp_config_dir("multi-proto-submenu");
        let i18n = Arc::new(I18nRegistry::with_core_bundles(Locale::En));
        i18n.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES);

        let mut host = PluginHost::with_i18n(Arc::clone(&i18n));
        register_core_commands(host.commands_mut());
        let rt = create_shared_io_runtime().expect("create io runtime");
        let hub: Arc<dyn WorkspaceHub> = Arc::new(WorkspaceHubState::new());
        host.services()
            .register_core(Arc::new(AsyncRuntimeService(rt.handle().clone())));
        host.services().register_core(Arc::new(hub));

        let (domain_plugins, _) = create_builtin_plugins(&root);
        for plugin in domain_plugins {
            host.register(plugin).expect("register plugin");
        }
        let cfg = PluginsConfig::default();
        host.activate_configured(&cfg, &root);

        let collect_action_ids = |h: &PluginHost| -> Vec<String> {
            let mut actions: Vec<_> = h
                .quick_connect_providers()
                .iter()
                .flat_map(|p| p.create_actions())
                .collect();
            actions.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.id.cmp(&b.id)));
            actions.into_iter().map(|a| a.id).collect()
        };

        // 1. All 8 built-in transport plugins publish connection metadata & valid registered commands.
        let initial_actions = collect_action_ids(&host);
        for expected_cmd in [
            "ssh.new_host",
            "pawsh.telnet.connect",
            "pawsh.telnet.connect_raw_tcp",
            "pawsh.serial.open_panel",
            "pawsh.mosh.connect",
            "pawsh.containers.toggle_sidebar",
            "pawsh.mux.open_panel",
            "pawsh.vnc.open_connect",
            "pawsh.rdp.open_connect",
        ] {
            assert!(
                initial_actions.iter().any(|id| id == expected_cmd),
                "missing submenu create action `{expected_cmd}` in {initial_actions:?}"
            );
            assert!(
                host.commands().get(&CommandId::new(expected_cmd)).is_some(),
                "submenu command `{expected_cmd}` is not registered in CommandRegistry"
            );
        }

        // 2. Every provider_meta and create_action i18n key resolves cleanly in BOTH en & zh-CN.
        for locale in [Locale::En, Locale::ZhCn] {
            i18n.set_locale(locale);
            let snap = i18n.snapshot();
            for provider in host.quick_connect_providers() {
                let meta = provider.provider_meta();
                assert!(
                    !meta.transport_schemes.is_empty(),
                    "provider `{}` must declare transport_schemes",
                    meta.provider_id
                );
                if pawsh_ui::looks_like_i18n_key(&meta.display_name) {
                    assert_ne!(
                        snap.t(&meta.display_name).as_ref(),
                        meta.display_name.as_str(),
                        "missing {locale:?} translation for provider display_name `{}`",
                        meta.display_name
                    );
                }
                if pawsh_ui::looks_like_i18n_key(&meta.short_name) {
                    assert_ne!(
                        snap.t(&meta.short_name).as_ref(),
                        meta.short_name.as_str(),
                        "missing {locale:?} translation for provider short_name `{}`",
                        meta.short_name
                    );
                }
                for action in provider.create_actions() {
                    if pawsh_ui::looks_like_i18n_key(&action.label) {
                        assert_ne!(
                            snap.t(&action.label).as_ref(),
                            action.label.as_str(),
                            "missing {locale:?} translation for action label `{}`",
                            action.label
                        );
                    }
                    if let Some(ref desc) = action.description
                        && pawsh_ui::looks_like_i18n_key(desc)
                    {
                        assert_ne!(
                            snap.t(desc).as_ref(),
                            desc.as_str(),
                            "missing {locale:?} translation for action desc `{desc}`"
                        );
                    }
                }
            }
        }

        // 3. Disabling Telnet and Serial live immediately removes them from submenu & provider list.
        host.deactivate_plugin(&PluginId::new("pawsh.telnet"))
            .expect("deactivate telnet");
        host.deactivate_plugin(&PluginId::new("pawsh.serial"))
            .expect("deactivate serial");

        let after_disable = collect_action_ids(&host);
        assert!(
            !after_disable
                .iter()
                .any(|id| id.starts_with("pawsh.telnet."))
        );
        assert!(
            !after_disable
                .iter()
                .any(|id| id == "pawsh.serial.open_panel")
        );
        assert!(after_disable.iter().any(|id| id == "ssh.new_host"));
        assert!(after_disable.iter().any(|id| id == "pawsh.mosh.connect"));
        assert!(
            after_disable
                .iter()
                .any(|id| id == "pawsh.containers.toggle_sidebar")
        );
        assert!(after_disable.iter().any(|id| id == "pawsh.mux.open_panel"));

        let active_provider_ids: Vec<&str> = host
            .quick_connect_providers()
            .iter()
            .map(|p| p.provider_id())
            .collect();
        assert!(!active_provider_ids.contains(&"telnet"));
        assert!(!active_provider_ids.contains(&"serial"));
        assert!(active_provider_ids.contains(&"ssh"));

        // 4. Re-enabling Telnet and Serial live restores both in submenu & provider list.
        host.activate_plugin(&PluginId::new("pawsh.telnet"), &cfg, &root)
            .expect("reactivate telnet");
        host.activate_plugin(&PluginId::new("pawsh.serial"), &cfg, &root)
            .expect("reactivate serial");
        let after_reenable = collect_action_ids(&host);
        assert_eq!(after_reenable, initial_actions);

        host.shutdown_all();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[gpui_kit::test]
    fn multi_protocol_sidebar_and_submenu_popover_render_with_real_transport_plugins(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{
            Context, IntoElement, ParentElement, Render, Styled, Window, div, px, size,
        };
        use pawsh_plugin_api::{OverlayId, QuickConnectProvider};
        use pawsh_plugin_ssh::{
            OVERLAY_NEW_CONNECTION_MENU, OVERLAY_TYPE_FILTER_MENU, SidebarFilterCache, SshUiState,
            sidebar::{
                render_new_connection_menu_popover, render_ssh_sidebar, render_type_filter_popover,
            },
        };
        use pawsh_ui::{ActiveSessionSummary, WorkspaceRenderView, host_action_sink};

        struct MultiProtocolSidebarHarness {
            theme: Arc<ResolvedTheme>,
            i18n: Arc<pawsh_core::I18nSnapshot>,
            ui_state: SshUiState,
            cache: SidebarFilterCache,
            providers: Vec<Arc<dyn QuickConnectProvider>>,
            sessions: Vec<ActiveSessionSummary>,
            active_popover_id: Option<&'static str>,
        }

        impl Render for MultiProtocolSidebarHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let motion = MotionPolicy::instant();
                let term_settings = pawsh_config::TerminalSettings::default();
                let commands = pawsh_plugin_api::CommandRegistry::new();
                let services = pawsh_plugin_api::ServiceRegistry::new();
                let pop_id = self.active_popover_id.map(OverlayId::new);
                let view = WorkspaceRenderView {
                    window_id: pawsh_core::WindowId::new(),
                    theme: &self.theme,
                    motion: &motion,
                    i18n: &self.i18n,
                    system_tone: if self.theme.components.is_light {
                        ThemeTone::Light
                    } else {
                        ThemeTone::Dark
                    },
                    system_accent: None,
                    terminal_settings: &term_settings,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::Both,
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: pawsh_core::TabId::new(),
                    active_pane: None,
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &self.sessions,
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(960.0), px(680.0)),
                    active_overlay: None,
                    active_popover: pop_id.as_ref(),
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: &commands,
                    quick_connect: &self.providers,
                    plugin_descriptors: &[],
                    services: &services,
                };
                let sink = host_action_sink(|_, _, _| {});
                let empty_latency = pawsh_plugin_ssh::LatencyUiSnapshot::default();
                let mut root =
                    div()
                        .size_full()
                        .relative()
                        .child(div().w(px(264.0)).h_full().child(render_ssh_sidebar(
                            264.0,
                            &[],
                            &[],
                            &self.cache,
                            &self.ui_state,
                            &empty_latency,
                            false,
                            None,
                            &view,
                            &sink,
                        )));
                if self.active_popover_id == Some(OVERLAY_NEW_CONNECTION_MENU) {
                    root = root.child(render_new_connection_menu_popover(264.0, &view, &sink));
                } else if self.active_popover_id == Some(OVERLAY_TYPE_FILTER_MENU) {
                    root = root.child(render_type_filter_popover(
                        264.0,
                        2,
                        &self.ui_state,
                        &view,
                        &sink,
                    ));
                }
                root
            }
        }

        let root = temp_config_dir("multi-proto-gpui-render");
        let i18n = Arc::new(I18nRegistry::with_core_bundles(Locale::En));
        i18n.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES);
        let mut host = PluginHost::with_i18n(Arc::clone(&i18n));
        let rt = create_shared_io_runtime().expect("create io runtime");
        let hub: Arc<dyn WorkspaceHub> = Arc::new(WorkspaceHubState::new());
        host.services()
            .register_core(Arc::new(AsyncRuntimeService(rt.handle().clone())));
        host.services().register_core(Arc::new(hub));

        let (domain_plugins, _) = create_builtin_plugins(&root);
        for plugin in domain_plugins {
            host.register(plugin).expect("register plugin");
        }
        host.activate_configured(&PluginsConfig::default(), &root);

        let providers: Vec<Arc<dyn QuickConnectProvider>> = host.quick_connect_providers().to_vec();
        let tab_id = pawsh_core::TabId::new();
        let sessions = vec![
            ActiveSessionSummary {
                tab_id,
                pane_id: PaneId::new(),
                session_id: SessionId::new(),
                transport_id: pawsh_core::LOCAL_TRANSPORT_ID.to_string(),
                icon_path: None,
                title: "Local Shell".to_string(),
                subtitle: "local".to_string(),
                connection_state: pawsh_core::ConnectionState::Connected,
                is_active: false,
            },
            ActiveSessionSummary {
                tab_id,
                pane_id: PaneId::new(),
                session_id: SessionId::new(),
                transport_id: "telnet".to_string(),
                icon_path: Some(pawsh_plugin_telnet::ICON_TELNET_PATH.to_string()),
                title: "Core Switch".to_string(),
                subtitle: "10.0.0.1:23".to_string(),
                connection_state: pawsh_core::ConnectionState::Connected,
                is_active: true,
            },
            ActiveSessionSummary {
                tab_id,
                pane_id: PaneId::new(),
                session_id: SessionId::new(),
                transport_id: "serial".to_string(),
                icon_path: Some(pawsh_plugin_serial::ICON_SERIAL_PATH.to_string()),
                title: "COM3".to_string(),
                subtitle: "115200 8N1".to_string(),
                connection_state: pawsh_core::ConnectionState::Connected,
                is_active: false,
            },
        ];

        for (palette, locale) in [
            (ThemePalette::core_default(), Locale::En),
            (ThemePalette::core_light_default(), Locale::ZhCn),
        ] {
            i18n.set_locale(locale);
            let theme = Arc::new(ResolvedTheme::resolve(
                &palette,
                &SurfaceStyle::core_opaque(),
            ));
            let snap = i18n.snapshot();
            let win = cx.open_window(size(px(960.0), px(680.0)), {
                let providers = providers.clone();
                let sessions = sessions.clone();
                move |_, _| MultiProtocolSidebarHarness {
                    theme,
                    i18n: snap,
                    ui_state: SshUiState::new(),
                    cache: SidebarFilterCache::new(),
                    providers,
                    sessions,
                    active_popover_id: Some(OVERLAY_NEW_CONNECTION_MENU),
                }
            });
            cx.run_until_parked();

            // Open Type Filter popover, then filter to Telnet (empty provider state), Serial, and zero-match direct target
            for (popover, filter, query) in [
                (Some(OVERLAY_TYPE_FILTER_MENU), None, String::new()),
                (None, Some("telnet".to_string()), String::new()),
                (None, Some("serial".to_string()), String::new()),
                (None, None, "telnet://192.168.1.9:2323".to_string()),
            ] {
                win.update(cx, |v, _, cx| {
                    v.active_popover_id = popover;
                    v.ui_state.sidebar_type_filter = filter;
                    v.ui_state.sidebar_filter = query;
                    cx.notify();
                })
                .expect("update sidebar harness");
                cx.run_until_parked();
            }
        }

        host.shutdown_all();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn all_settings_tabs_commands_providers_and_oobe_have_valid_unique_icons() {
        use gpui_kit::AssetSource as _;
        use pawsh_app::oobe::full_catalog_plugin_options;
        use pawsh_term::LocalProfileKind;
        use pawsh_ui::{IconName, PawshAssets};
        use std::collections::HashSet;

        let root = temp_config_dir("icon-audit");
        let (domain_plugins, ui_plugins) = create_builtin_plugins(&root);
        assert_eq!(domain_plugins.len(), 36);
        assert_eq!(ui_plugins.len(), 36);

        let i18n = Arc::new(I18nRegistry::with_core_bundles(Locale::En));
        i18n.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES);
        let mut host = PluginHost::with_i18n(Arc::clone(&i18n));
        register_core_commands(host.commands_mut());

        let rt = create_shared_io_runtime().expect("create io runtime");
        let hub = Arc::new(WorkspaceHubState::new());
        let hub_trait: Arc<dyn WorkspaceHub> = hub;
        host.services()
            .register_core(Arc::new(AsyncRuntimeService(rt.handle().clone())));
        host.services().register_core(Arc::new(hub_trait));

        for plugin in domain_plugins {
            host.register(plugin).expect("register built-in plugin");
        }
        let mut all_cfg = PluginsConfig::default();
        all_cfg.set_enabled("pawsh.ai", true);
        host.activate_configured(&all_cfg, &root);
        assert_eq!(host.active_count(), 36);

        let assets = PawshAssets::new();
        assets.register_plugin_assets(host.svg_assets());

        let assert_resolves = |label: &str, path: &str| {
            let loaded = assets
                .load(path)
                .unwrap_or_else(|e| panic!("failed loading icon {path} for {label}: {e}"))
                .unwrap_or_else(|| panic!("missing icon asset {path} for {label}"));
            assert!(!loaded.is_empty(), "empty icon asset {path} for {label}");
        };

        // 1. Core + all built-in plugin settings tabs must resolve and be 100% unique.
        let mut seen_tab_icons: HashSet<String> = HashSet::new();
        for (tab_id, icon) in [
            ("core.terminal", IconName::Terminal),
            ("core.keybindings", IconName::Command),
            ("core.workspace", IconName::AppWindow),
            ("core.plugins", IconName::Puzzle),
            ("core.about", IconName::Pawsh),
        ] {
            let path = icon.asset_path().to_string();
            assert_resolves(tab_id, &path);
            assert!(
                seen_tab_icons.insert(path.clone()),
                "duplicate Core settings tab icon {path} for {tab_id}"
            );
        }

        let mut plugin_tab_count = 0usize;
        for ui_plugin in &ui_plugins {
            for tab in ui_plugin.settings_tabs() {
                plugin_tab_count += 1;
                let path = tab.icon_path.as_deref().unwrap_or_else(|| {
                    panic!(
                        "settings tab {} (owner {}) missing icon_path",
                        tab.id,
                        tab.owner.as_str()
                    )
                });
                assert_resolves(&format!("settings_tab:{}", tab.id), path);
                assert!(
                    seen_tab_icons.insert(path.to_string()),
                    "duplicate settings tab icon {path} for tab {} (owner {})",
                    tab.id,
                    tab.owner.as_str()
                );
            }
        }
        assert!(plugin_tab_count > 0);
        assert_eq!(seen_tab_icons.len(), 5 + plugin_tab_count);

        // 2. Every Core & plugin CommandSpec icon_path must resolve cleanly.
        for cmd in host.commands().all() {
            if let Some(ref path) = cmd.icon_path {
                assert_resolves(&format!("command:{}", cmd.id.as_str()), path);
            }
        }

        // 3. Every QuickConnectProvider metadata icon_path must resolve cleanly.
        for provider in host.quick_connect_providers() {
            let meta = provider.provider_meta();
            if let Some(ref path) = meta.icon_path {
                assert_resolves(&format!("quick_connect:{}", provider.provider_id()), path);
            }
        }

        // 4. Every OOBE catalog plugin option must map to a unique resolvable icon.
        let oobe_options = full_catalog_plugin_options();
        let mut seen_oobe_icons: HashSet<IconName> = HashSet::new();
        for opt in &oobe_options {
            let icon = opt.icon();
            assert_resolves(&format!("oobe:{}", opt.id.as_str()), icon.asset_path());
            assert!(
                seen_oobe_icons.insert(icon),
                "duplicate OOBE plugin icon {icon:?} for {}",
                opt.id.as_str()
            );
        }
        assert_eq!(seen_oobe_icons.len(), oobe_options.len());

        // 5. Every LocalProfileKind icon asset path must resolve cleanly.
        for kind in [
            LocalProfileKind::PowerShell,
            LocalProfileKind::CommandPrompt,
            LocalProfileKind::Wsl,
            LocalProfileKind::VisualStudio,
            LocalProfileKind::Conda,
            LocalProfileKind::GitBash,
            LocalProfileKind::UnixShell,
            LocalProfileKind::Custom,
        ] {
            assert_resolves(&format!("local_profile:{kind:?}"), kind.icon_asset_path());
        }

        host.shutdown_all();
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod runtime_and_ui_tests {
    use super::*;

    #[cfg(feature = "external-plugins")]
    #[test]
    fn external_plugin_host_loads_lua_plugin_and_isolates_faulting_plugin_from_core() {
        use pawsh_app::bootstrap::{create_external_plugin_host, register_external_plugin_host};
        use pawsh_config::PluginsConfig;
        use pawsh_core::PluginId;
        use pawsh_plugin_api::{CommandId, PluginState};

        let root = temp_config_dir("external-runtime-smoke");

        // 1. Empty/absent `<config_dir>/plugins/external/` has zero overhead (zero highlighters / items).
        let empty_ext = create_external_plugin_host(&root);
        assert_eq!(empty_ext.descriptors().len(), 0);
        assert!(!empty_ext.row_highlighter().is_enabled());
        assert_eq!(
            empty_ext.quick_connect_provider().search_entries("").len(),
            0
        );

        // 2. Stage a healthy `.lua` plugin alongside a fuel-exhausting faulting `.lua` plugin.
        let ext_root = pawsh_plugin_runtime::external_plugins_dir(&root);
        let good_dir = ext_root.join("hello-lua");
        std::fs::create_dir_all(&good_dir).expect("create good lua dir");
        std::fs::write(
            good_dir.join("plugin.toml"),
            r#"
id = "com.example.hello_lua"
name = "Hello Lua"
version = "0.1.0"
description = "Integration smoke test Lua plugin"
author = "Pawsh"
entry = "init.lua"
capabilities = ["COMMANDS", "STATUS_BAR", "ROW_HIGHLIGHTER", "QUICK_CONNECT"]
"#,
        )
        .expect("write good manifest");
        std::fs::write(
        good_dir.join("init.lua"),
        r##"
pawsh.register_command({
    id = "ext.hello.greet",
    title = "Hello From Lua",
    handler = function(args)
        return { greeting = "hi " .. (args.target or "pawsh") }
    end,
})
pawsh.add_highlight_rule({ id = "ext_ok", pattern = "SUCCESS", fg = "#22c55e", bold = true })
pawsh.register_quick_connect({ id = "ext_shell", title = "Lua Local", subtitle = "external", transport_id = "local" })
"##,
    )
    .expect("write good lua script");

        let bad_dir = ext_root.join("faulty-lua");
        std::fs::create_dir_all(&bad_dir).expect("create faulty lua dir");
        std::fs::write(
            bad_dir.join("plugin.toml"),
            r#"
id = "com.example.faulty_lua"
name = "Faulty Lua"
version = "0.1.0"
entry = "spin.lua"
capabilities = []
max_fuel = 1000
"#,
        )
        .expect("write faulty manifest");
        std::fs::write(bad_dir.join("spin.lua"), "while true do end").expect("write spin script");

        // 3. Register ExternalPluginHost bridge into Core's PluginHost and activate it!
        let ext_host = create_external_plugin_host(&root);
        let mut core_host = PluginHost::new();
        register_core_commands(core_host.commands_mut());
        let bridge_id = register_external_plugin_host(&mut core_host, &ext_host)
            .expect("register external plugin runtime bridge");
        core_host
            .activate_plugin(&bridge_id, &PluginsConfig::default(), &root)
            .expect("activate external runtime bridge");

        // Healthy Lua plugin works seamlessly while faulting plugin is strictly isolated!
        assert_eq!(
            ext_host.state_of(&PluginId::from("com.example.hello_lua")),
            Some(PluginState::Active)
        );
        assert_eq!(
            ext_host.state_of(&PluginId::from("com.example.faulty_lua")),
            Some(PluginState::Faulted)
        );
        assert!(
            core_host
                .commands()
                .get(&CommandId::from("ext.hello.greet"))
                .is_some()
        );
        let cmd_out = ext_host
            .invoke_command(&CommandId::from("ext.hello.greet"), r#"{"target":"world"}"#)
            .expect("invoke lua command")
            .expect("lua return json");
        let parsed: serde_json::Value = serde_json::from_str(&cmd_out).expect("parse lua json");
        assert_eq!(parsed["greeting"], serde_json::json!("hi world"));

        let hl = ext_host.row_highlighter();
        assert!(hl.is_enabled());
        let mut spans = Vec::new();
        hl.highlight_row("deploy SUCCESS", None, &mut spans);
        assert_eq!(spans.len(), 1);

        let qc_count = core_host
            .quick_connect_providers()
            .iter()
            .flat_map(|p| p.search_entries("Lua"))
            .count();
        assert_eq!(qc_count, 1);

        // Deactivating the runtime bridge purges everything cleanly with zero residue!
        core_host
            .deactivate_plugin(&bridge_id)
            .expect("deactivate external runtime bridge");
        assert!(!ext_host.row_highlighter().is_enabled());
        assert!(core_host.quick_connect_providers().is_empty());
        assert!(
            core_host
                .commands()
                .get(&CommandId::from("ext.hello.greet"))
                .is_none()
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn single_instance_ipc_server_bootstrap_and_forwarding_roundtrip() {
        use pawsh_app::bootstrap::start_app_ipc_server;
        use pawsh_app::ipc::{
            IpcRequest, IpcResponse, IpcResponseData, try_forward_single_instance_launch,
        };
        use pawsh_app::session_manager::create_shared_io_runtime;

        let root = temp_config_dir("ipc-single-instance");
        let rt = create_shared_io_runtime().expect("create io runtime");
        let (server, mut cmd_rx) =
            start_app_ipc_server(rt.handle(), &root).expect("start app IPC server");

        let received = std::sync::Arc::new(parking_lot::Mutex::new(Vec::<IpcRequest>::new()));
        let received_bg = std::sync::Arc::clone(&received);
        rt.handle().spawn(async move {
            while let Some((req, reply_tx)) = cmd_rx.recv().await {
                received_bg.lock().push(req);
                let _ = reply_tx.send(IpcResponse::ok(IpcResponseData::TabOpened {
                    window_id: "w-1".to_string(),
                    tab_id: "t-1".to_string(),
                    pane_id: "p-1".to_string(),
                    session_id: "s-1".to_string(),
                }));
            }
        });

        let expected_cwd = if cfg!(windows) {
            r"C:\srv\project"
        } else {
            "/srv/project"
        };
        let cli_opts = parse_cli_args(["--reuse-instance", "--cwd", expected_cwd], &[]);
        assert!(cli_opts.should_try_single_instance_reuse(false));
        assert!(try_forward_single_instance_launch(&root, &cli_opts));

        let captured = received.lock().clone();
        assert_eq!(captured.len(), 1);
        assert_eq!(
            captured[0],
            IpcRequest::NewTab {
                cwd: Some(expected_cwd.to_string()),
                profile: None,
                command: None,
                exec: None,
                title: None,
                hold: false,
            }
        );

        let ql_flag = pawsh_plugin_api::CliFlagSpec {
            flag: "--open-history",
            takes_value: true,
            help: "Open a persisted quick-launch history entry by ID",
            owner: pawsh_core::PluginId::new("pawsh.quick_launch"),
        };
        let ql_opts = parse_cli_args(
            ["--reuse-instance", "--open-history", "0123456789abcdef"],
            &[ql_flag],
        );
        assert!(try_forward_single_instance_launch(&root, &ql_opts));
        let captured_after = received.lock().clone();
        assert_eq!(captured_after.len(), 2);
        assert_eq!(
            captured_after[1],
            IpcRequest::DispatchCliFlags {
                flags: vec![(
                    "--open-history".to_string(),
                    Some("0123456789abcdef".to_string())
                )],
            }
        );

        server.shutdown();
        assert!(!try_forward_single_instance_launch(&root, &cli_opts));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(all(feature = "plugin-ssh", feature = "plugin-tabs"))]
    #[gpui_kit::test]
    fn active_sessions_display_controls_top_tabs_and_left_sidebar_with_grouping_and_context_menu(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{
            AppContext, Context, IntoElement, ParentElement, Render, Styled, Window, div, px, size,
        };
        use pawsh_app::i18n::{APP_BUNDLES, APP_I18N_OWNER};
        use pawsh_app::workbench::titlebar::{
            render_core_titlebar_with_drag, should_show_top_tabs,
        };
        use pawsh_config::{ActiveSessionsDisplay, PluginsConfig, UiSettings};
        use pawsh_core::{I18nRegistry, Locale, PluginId, SurfaceStyle};
        use pawsh_plugin_api::{CommandId, TabDropIndicator, TabOrganizationProvider};
        use pawsh_plugin_ssh::{SidebarFilterCache, SshUiState, sidebar::render_ssh_sidebar};
        use pawsh_ui::{
            ActiveSessionSummary, TabSummary, UiExtensionRegistry, WorkspaceRenderView,
            host_action_sink,
        };
        use std::collections::HashMap;
        use std::sync::Arc;

        struct DisplayModeHarness {
            theme: Arc<ResolvedTheme>,
            i18n: Arc<pawsh_core::I18nSnapshot>,
            ui_ext: UiExtensionRegistry,
            host: PluginHost,
            display: ActiveSessionsDisplay,
            tabs: Vec<TabSummary>,
            sessions: Vec<ActiveSessionSummary>,
            ssh_state: SshUiState,
            ssh_cache: SidebarFilterCache,
        }

        impl Render for DisplayModeHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                let motion = MotionPolicy::instant();
                let term_settings = pawsh_config::TerminalSettings::default();
                let view = WorkspaceRenderView {
                    window_id: pawsh_core::WindowId::new(),
                    theme: &self.theme,
                    motion: &motion,
                    i18n: &self.i18n,
                    system_tone: ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &term_settings,
                    active_sessions_display: self.display,
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &self.tabs,
                    active_tab: self.tabs[0].id,
                    active_pane: Some(self.sessions[0].pane_id),
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &self.sessions,
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: size(px(1100.0), px(720.0)),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: false,
                    active_settings_tab: None,
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: false,
                    commands: self.host.commands(),
                    quick_connect: self.host.quick_connect_providers(),
                    plugin_descriptors: &[],
                    services: self.host.services(),
                };
                let sink = host_action_sink(|_, _, _| {});
                let empty_prog = HashMap::new();
                let titlebar = render_core_titlebar_with_drag(
                    &view,
                    &mut self.ui_ext,
                    window,
                    false,
                    false,
                    false,
                    false,
                    &empty_prog,
                    None,
                    None,
                    &[],
                    &sink,
                );
                let empty_latency = pawsh_plugin_ssh::LatencyUiSnapshot::default();
                let sidebar = render_ssh_sidebar(
                    264.0,
                    &[],
                    &[],
                    &self.ssh_cache,
                    &self.ssh_state,
                    &empty_latency,
                    false,
                    None,
                    &view,
                    &sink,
                );
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(titlebar)
                    .child(div().flex_1().w(px(264.0)).child(sidebar))
            }
        }

        // Default must be TopTab only (no duplication in left list by default)
        let default_ui = UiSettings::default();
        assert_eq!(
            default_ui.active_sessions_display,
            ActiveSessionsDisplay::TopTab
        );
        assert!(default_ui.active_sessions_display.shows_top_tabs());
        assert!(!default_ui.active_sessions_display.shows_left_list());

        let root = temp_config_dir("active-sessions-display");
        let i18n = Arc::new(I18nRegistry::with_core_bundles(Locale::En));
        i18n.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES);
        let mut host = PluginHost::with_i18n(Arc::clone(&i18n));
        let (ssh_p, ssh_ui) = pawsh_plugin_ssh::create_plugin();
        let (tabs_p, tabs_ui) = pawsh_plugin_tabs::create_plugin();
        host.register(ssh_p).expect("register ssh");
        host.register(tabs_p).expect("register tabs");
        host.activate_configured(&PluginsConfig::default(), &root);

        let tab1 = pawsh_core::TabId::new();
        let tab2 = pawsh_core::TabId::new();
        let tab3 = pawsh_core::TabId::new();
        let tab_plugin = pawsh_core::TabId::new();
        let p1 = PaneId::new();
        let p2a = PaneId::new();
        let p2b = PaneId::new();
        let p3 = PaneId::new();
        let s1 = SessionId::new();
        let s2a = SessionId::new();
        let s2b = SessionId::new();
        let s3 = SessionId::new();

        let tabs = vec![
            TabSummary {
                id: tab1,
                title: "Pinned Shell".to_string(),
                transport_id: pawsh_core::LOCAL_TRANSPORT_ID.to_string(),
                icon_path: None,
                color_tag: Some("#3B82F6".to_string()),
                connection_state: pawsh_core::ConnectionState::Connected,
                pane_count: 1,
                is_active: true,
                focused_session_id: Some(s1),
                has_custom_title: true,
                is_plugin_view: false,
                running_command: None,
            },
            TabSummary {
                id: tab2,
                title: "Prod Split".to_string(),
                transport_id: "ssh".to_string(),
                icon_path: None,
                color_tag: Some("#F43F5E".to_string()),
                connection_state: pawsh_core::ConnectionState::Connected,
                pane_count: 2,
                is_active: false,
                focused_session_id: Some(s2a),
                has_custom_title: false,
                is_plugin_view: false,
                running_command: None,
            },
            TabSummary {
                id: tab3,
                title: "Local Dev".to_string(),
                transport_id: pawsh_core::LOCAL_TRANSPORT_ID.to_string(),
                icon_path: None,
                color_tag: None,
                connection_state: pawsh_core::ConnectionState::Connected,
                pane_count: 1,
                is_active: false,
                focused_session_id: Some(s3),
                has_custom_title: false,
                is_plugin_view: false,
                running_command: None,
            },
            TabSummary {
                id: tab_plugin,
                title: "SFTP · prod".to_string(),
                transport_id: "pawsh.sftp".to_string(),
                icon_path: None,
                color_tag: None,
                connection_state: pawsh_core::ConnectionState::Connected,
                pane_count: 1,
                is_active: false,
                focused_session_id: Some(s2a),
                has_custom_title: false,
                is_plugin_view: true,
                running_command: None,
            },
        ];
        let sessions = vec![
            ActiveSessionSummary {
                tab_id: tab1,
                pane_id: p1,
                session_id: s1,
                transport_id: pawsh_core::LOCAL_TRANSPORT_ID.to_string(),
                icon_path: None,
                title: "Pinned Shell".to_string(),
                subtitle: "local".to_string(),
                connection_state: pawsh_core::ConnectionState::Connected,
                is_active: true,
            },
            ActiveSessionSummary {
                tab_id: tab2,
                pane_id: p2a,
                session_id: s2a,
                transport_id: "ssh".to_string(),
                icon_path: None,
                title: "prod-web-1".to_string(),
                subtitle: "10.0.0.1:22".to_string(),
                connection_state: pawsh_core::ConnectionState::Connected,
                is_active: false,
            },
            ActiveSessionSummary {
                tab_id: tab2,
                pane_id: p2b,
                session_id: s2b,
                transport_id: "ssh".to_string(),
                icon_path: None,
                title: "prod-web-2".to_string(),
                subtitle: "10.0.0.2:22".to_string(),
                connection_state: pawsh_core::ConnectionState::Connected,
                is_active: false,
            },
            ActiveSessionSummary {
                tab_id: tab3,
                pane_id: p3,
                session_id: s3,
                transport_id: pawsh_core::LOCAL_TRANSPORT_ID.to_string(),
                icon_path: None,
                title: "Local Dev".to_string(),
                subtitle: "local".to_string(),
                connection_state: pawsh_core::ConnectionState::Connected,
                is_active: false,
            },
        ];

        let theme = Arc::new(ResolvedTheme::resolve(
            &ThemePalette::core_default(),
            &SurfaceStyle::core_opaque(),
        ));
        let snap = i18n.snapshot();

        let mut ui_ext = UiExtensionRegistry::new();
        ui_ext.register(ssh_ui);
        ui_ext.register(tabs_ui);

        let win = cx.open_window(size(px(1100.0), px(720.0)), move |window, cx| {
            ui_ext.activate(&PluginId::from("pawsh.ssh"), None, &root, window, cx);
            ui_ext.activate(&PluginId::from("pawsh.tabs"), None, &root, window, cx);
            DisplayModeHarness {
                theme,
                i18n: snap,
                ui_ext,
                host,
                display: ActiveSessionsDisplay::TopTab,
                tabs,
                sessions,
                ssh_state: SshUiState::new(),
                ssh_cache: SidebarFilterCache::new(),
            }
        });
        cx.run_until_parked();

        // Verify `should_show_top_tabs` rules + populate pin/group/drag indicator via provider
        win.update(cx, |h, window, cx| {
        let motion = MotionPolicy::instant();
        let term_settings = pawsh_config::TerminalSettings::default();
        let make_view = |display: ActiveSessionsDisplay| WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &h.theme,
            motion: &motion,
            i18n: &h.i18n,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term_settings,
            active_sessions_display: display,
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &h.tabs,
            active_tab: tab1,
            active_pane: Some(p1),
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &h.sessions,
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: size(px(1100.0), px(720.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: h.host.commands(),
            quick_connect: h.host.quick_connect_providers(),
            plugin_descriptors: &[],
            services: h.host.services(),
        };

        assert!(should_show_top_tabs(
            &make_view(ActiveSessionsDisplay::TopTab),
            &h.ui_ext
        ));
        assert!(should_show_top_tabs(
            &make_view(ActiveSessionsDisplay::Both),
            &h.ui_ext
        ));
        assert!(
            !should_show_top_tabs(&make_view(ActiveSessionsDisplay::LeftList), &h.ui_ext),
            "top tabs must hide in LeftList mode when pawsh.ssh / pawsh.tabs is active"
        );

        let pure_core_ext = UiExtensionRegistry::new();
        assert!(
            should_show_top_tabs(&make_view(ActiveSessionsDisplay::LeftList), &pure_core_ext),
            "Pure Core fallback must preserve top tabs when no left session sidebar plugin is active"
        );

        // Pin tab1, group tab2 + tab_plugin, and set a drag indicator via TabOrganizationProvider
        let provider = h
            .host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>()
            .expect("TabOrganizationProvider registered");
        let mut actions = provider.toggle_pin_tab(tab1);
        actions.extend(provider.create_group_for_tab(tab2));
        actions.extend(provider.set_drag_indicator(Some(TabDropIndicator::AfterTab(tab3))));
        for action in actions {
            if let pawsh_plugin_api::HostAction::PluginMessage { plugin_id, payload } = action {
                let _ = h.ui_ext.handle_message(&plugin_id, payload, window, cx);
            }
        }
        assert!(provider.is_pinned(tab1));
        assert_eq!(provider.snapshot().groups.len(), 1);
        assert_eq!(
            provider.drag_indicator(),
            Some(TabDropIndicator::AfterTab(tab3))
        );

        // Toggle SSH sidebar closed, then verify idempotent `ssh.open_sidebar` opens it
        let _ = h.ui_ext.handle_command(
            &PluginId::from("pawsh.ssh"),
            &CommandId::new(pawsh_plugin_ssh::CMD_TOGGLE_SIDEBAR),
            &make_view(ActiveSessionsDisplay::LeftList),
            window,
            cx,
        );
        let opened = h.ui_ext.handle_command(
            &PluginId::from("pawsh.ssh"),
            &CommandId::new(pawsh_plugin_ssh::CMD_OPEN_SIDEBAR),
            &make_view(ActiveSessionsDisplay::LeftList),
            window,
            cx,
        );
        assert!(
            !opened.is_empty(),
            "ssh.open_sidebar must open closed sidebar"
        );
        let already_open = h.ui_ext.handle_command(
            &PluginId::from("pawsh.ssh"),
            &CommandId::new(pawsh_plugin_ssh::CMD_OPEN_SIDEBAR),
            &make_view(ActiveSessionsDisplay::LeftList),
            window,
            cx,
        );
        assert!(
            already_open.is_empty(),
            "ssh.open_sidebar must be idempotent when already open"
        );
    })
    .unwrap();

        // Render all 3 display modes end-to-end with real GPUI draw
        for mode in [
            ActiveSessionsDisplay::TopTab,
            ActiveSessionsDisplay::LeftList,
            ActiveSessionsDisplay::Both,
        ] {
            win.update(cx, |h, _, cx| {
                h.display = mode;
                cx.notify();
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
                .unwrap();
        }
    }
}

#[cfg(test)]
#[cfg(all(feature = "plugin-themes", feature = "plugin-window-effects"))]
mod high_contrast_integration_tests {
    use super::*;
    use pawsh_core::{PluginId, SystemHighContrast};
    use pawsh_plugin_api::HostEvent;

    #[gpui_kit::test]
    fn system_high_contrast_overrides_acrylic_and_accent_and_reverts_cleanly(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{px, size};

        let root = temp_config_dir("auto-hc-acrylic");
        let mut config = AppConfig::default();
        config.plugins.set_enabled("pawsh.themes", true);
        config.plugins.set_enabled("pawsh.window_effects", true);
        config.plugins.set_raw(
            "pawsh.themes",
            toml::from_str(
                r#"
active_theme = "pawsh-obsidian"
follow_system = true
use_system_accent = true
auto_high_contrast = true
"#,
            )
            .unwrap(),
        );
        config.plugins.set_raw(
            "pawsh.window_effects",
            toml::from_str(
                r#"
backdrop_mode = "acrylic"
window_opacity = 0.72
chrome_opacity = 0.65
"#,
            )
            .unwrap(),
        );

        let (domain_plugins, ui_plugins) = create_builtin_plugins(&root);
        let mut host = PluginHost::new();
        for p in domain_plugins {
            let _ = host.register(p);
        }
        let mut ui_ext = UiExtensionRegistry::new();
        for p in ui_plugins {
            ui_ext.register(p);
        }

        let win = cx.open_window(size(px(800.0), px(600.0)), |_, _| gpui_kit::Empty);
        win.update(cx, |_, window, cx| {
            let themes_id = PluginId::from("pawsh.themes");
            let fx_id = PluginId::from("pawsh.window_effects");
            host.activate_plugin(&themes_id, &config.plugins, &root)
                .unwrap();
            host.activate_plugin(&fx_id, &config.plugins, &root)
                .unwrap();
            ui_ext.activate(
                &themes_id,
                config.plugins.raw_settings("pawsh.themes"),
                &root,
                window,
                cx,
            );
            ui_ext.activate(
                &fx_id,
                config.plugins.raw_settings("pawsh.window_effects"),
                &root,
                window,
                cx,
            );

            let sys_accent = RgbColor::from_u32(0xFF2D55);
            let _ = host.dispatch_host_event(&HostEvent::SystemAccentChanged {
                accent: Some(sys_accent),
            });

            // Before OS HC: Acrylic active & OS accent applied
            let normal = ui_ext.resolve_appearance_for_system(
                ThemeTone::Dark,
                Some(sys_accent),
                SystemHighContrast::inactive(),
            );
            assert_eq!(normal.palette.id, "pawsh-obsidian");
            assert_eq!(normal.surface_style.backdrop_mode, BackdropMode::Acrylic);
            assert_eq!(normal.palette.colors.accent, sys_accent);

            // OS HC Dark: auto-switches to pawsh-hc-dark, forces Opaque, zero shadows, ignores OS accent
            let hc_dark_state = SystemHighContrast {
                active: true,
                preferred_tone: Some(ThemeTone::Dark),
            };
            let _ = host.dispatch_host_event(&HostEvent::SystemHighContrastChanged {
                state: hc_dark_state,
            });
            let hc_dark = ui_ext.resolve_appearance_for_system(
                ThemeTone::Dark,
                Some(sys_accent),
                hc_dark_state,
            );
            assert_eq!(hc_dark.palette.id, "pawsh-hc-dark");
            assert!(hc_dark.palette.high_contrast);
            assert_eq!(hc_dark.surface_style.backdrop_mode, BackdropMode::Opaque);
            assert_eq!(hc_dark.components.shadow_alpha, 0.0);
            assert_ne!(hc_dark.palette.colors.accent, sys_accent);

            // OS HC Light: switches to pawsh-hc-light
            let hc_light_state = SystemHighContrast {
                active: true,
                preferred_tone: Some(ThemeTone::Light),
            };
            let _ = host.dispatch_host_event(&HostEvent::SystemHighContrastChanged {
                state: hc_light_state,
            });
            let hc_light = ui_ext.resolve_appearance_for_system(
                ThemeTone::Dark,
                Some(sys_accent),
                hc_light_state,
            );
            assert_eq!(hc_light.palette.id, "pawsh-hc-light");
            assert!(hc_light.palette.is_light);
            assert!(hc_light.palette.high_contrast);
            assert_eq!(hc_light.surface_style.backdrop_mode, BackdropMode::Opaque);

            // Turning OS HC off cleanly restores prior theme, Acrylic backdrop, and OS accent
            let _ = host.dispatch_host_event(&HostEvent::SystemHighContrastChanged {
                state: SystemHighContrast::inactive(),
            });
            let restored = ui_ext.resolve_appearance_for_system(
                ThemeTone::Dark,
                Some(sys_accent),
                SystemHighContrast::inactive(),
            );
            assert_eq!(restored.palette.id, "pawsh-obsidian");
            assert_eq!(restored.surface_style.backdrop_mode, BackdropMode::Acrylic);
            assert_eq!(restored.palette.colors.accent, sys_accent);
        })
        .unwrap();

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(feature = "external-plugins")]
    #[test]
    fn external_plugin_runtime_wasmi_lua_permissions_and_declarative_ui_bridge_end_to_end() {
        use pawsh_app::bootstrap::{create_external_plugin_host, register_external_plugin_host};
        use pawsh_app::workbench::external_ui::{
            collect_external_status_items, map_declarative_panel,
        };
        use pawsh_config::PluginsConfig;
        use pawsh_plugin_api::CommandId;
        use pawsh_plugin_runtime::{ExternalCapabilities, PluginPermissionGrant, SignatureStatus};

        let root = temp_config_dir("p61-external-e2e");
        let ext_dir = root.join("plugins").join("external");
        let notes_dst = ext_dir.join("lua-quick-notes");
        std::fs::create_dir_all(&notes_dst).expect("create external plugin dir");

        // Copy real example Lua plugin from `examples/plugins/lua-quick-notes/` into temp config dir.
        let example_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("examples")
            .join("plugins")
            .join("lua-quick-notes");
        std::fs::copy(
            example_dir.join("plugin.toml"),
            notes_dst.join("plugin.toml"),
        )
        .expect("copy example plugin.toml");
        std::fs::copy(example_dir.join("init.lua"), notes_dst.join("init.lua"))
            .expect("copy example init.lua");

        let ext_host = create_external_plugin_host(&root);
        let mut host = PluginHost::new();
        register_external_plugin_host(&mut host, &ext_host)
            .expect("register external plugin runtime bridge");
        host.activate_configured(&PluginsConfig::default(), &root);

        let pid = PluginId::from("com.pawsh.example.lua_quick_notes");
        let grant = PluginPermissionGrant::allow_all(
            &pid,
            ExternalCapabilities::COMMAND_PALETTE
                | ExternalCapabilities::STATUS_BAR
                | ExternalCapabilities::SESSION_EVENTS
                | ExternalCapabilities::DECLARATIVE_UI
                | ExternalCapabilities::OVERLAY_UI,
            Vec::new(),
            Vec::new(),
            SignatureStatus::Unsigned,
        );
        ext_host
            .approve_and_load_plugin(&notes_dst, grant)
            .expect("approve and load example Lua plugin");
        ext_host.sync_into_command_registry(host.commands_mut());

        assert!(
            host.commands()
                .get(&CommandId::from("ext.notes.add"))
                .is_some(),
            "external plugin command should register into CommandRegistry"
        );
        let panels = ext_host.declarative_panels();
        assert_eq!(panels.len(), 1);
        let ui_panel = map_declarative_panel(&panels[0]);
        assert_eq!(ui_panel.id, "quick_notes_drawer");
        assert!(ui_panel.children.len() >= 3);

        let status_items = collect_external_status_items(&ext_host);
        assert_eq!(status_items.len(), 1);
        assert_eq!(status_items[0].text, "Notes: 0");

        // Invoke command -> status pill & declarative panel update live!
        let _ = ext_host
            .invoke_command(
                &CommandId::from("ext.notes.add"),
                r#"{"text":"Ship v2.0.0"}"#,
            )
            .expect("invoke ext.notes.add");
        let status_after = collect_external_status_items(&ext_host);
        assert_eq!(status_after[0].text, "Notes: 1");

        // Live permission toggle: revoke STATUS_BAR -> status pill cleared; re-grant -> restored.
        ext_host
            .set_plugin_capability(&pid, ExternalCapabilities::STATUS_BAR, false)
            .expect("revoke STATUS_BAR live");
        assert_eq!(collect_external_status_items(&ext_host).len(), 0);
        ext_host
            .set_plugin_capability(&pid, ExternalCapabilities::STATUS_BAR, true)
            .expect("re-grant STATUS_BAR live");
        assert_eq!(collect_external_status_items(&ext_host).len(), 1);

        host.deactivate_all();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(feature = "external-plugins")]
    #[test]
    fn external_terminal_bridge_refuses_write_on_env_isolation_guarded_sessions() {
        use parking_lot::RwLock;
        use pawsh_app::workbench::external_ui::{
            ExternalSessionBridgeMeta, ExternalTerminalSessionSnapshot,
            WorkbenchExternalTerminalBridge,
        };
        use pawsh_core::SessionId;
        use pawsh_plugin_runtime::{RuntimeError, TerminalBridge};
        use std::collections::HashMap;
        use std::sync::Arc;

        let sid_guarded_no_tag = SessionId::new();
        let sid_prod_tag = SessionId::new();
        let sid_staging_tag = SessionId::new();

        let mut sessions = HashMap::new();
        sessions.insert(
            sid_guarded_no_tag,
            ExternalSessionBridgeMeta {
                title: "ssh prod-api-01".to_string(),
                transport_id: "ssh".to_string(),
                cwd: None,
                // Simulates a session matched by `pawsh.env_isolation` rules with `target.env_tag == None`
                env_tag: None,
                protected_env_guard: true,
            },
        );
        sessions.insert(
            sid_prod_tag,
            ExternalSessionBridgeMeta {
                title: "prod".to_string(),
                transport_id: "ssh".to_string(),
                cwd: None,
                env_tag: Some("prod".to_string()),
                protected_env_guard: false,
            },
        );
        sessions.insert(
            sid_staging_tag,
            ExternalSessionBridgeMeta {
                title: "staging".to_string(),
                transport_id: "ssh".to_string(),
                cwd: None,
                env_tag: Some("staging".to_string()),
                protected_env_guard: false,
            },
        );

        let bridge = WorkbenchExternalTerminalBridge {
            workers: Arc::new(RwLock::new(HashMap::new())),
            snapshot: Arc::new(RwLock::new(ExternalTerminalSessionSnapshot {
                active_session_id: Some(sid_guarded_no_tag),
                sessions,
            })),
        };

        // Active session guarded via env-isolation rule (even with env_tag == None) MUST be denied!
        let err_active = bridge.write_text(None, "echo hi\n").unwrap_err();
        assert!(matches!(err_active, RuntimeError::TerminalDenied { .. }));

        // Explicit PROD and STAGING sessions MUST be denied!
        let err_prod = bridge
            .write_text(Some(&sid_prod_tag.to_string()), "echo hi\n")
            .unwrap_err();
        assert!(matches!(err_prod, RuntimeError::TerminalDenied { .. }));

        let err_stg = bridge
            .write_text(Some(&sid_staging_tag.to_string()), "echo hi\n")
            .unwrap_err();
        assert!(matches!(err_stg, RuntimeError::TerminalDenied { .. }));
    }
}
