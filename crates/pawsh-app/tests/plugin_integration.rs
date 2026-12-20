//! End-to-end integration tests for Pawsh's universal plugin lifecycle, individual
//! toggleability, pure Core-Only mode (all plugins disabled), split-pane session
//! preservation, CLI flag composition, and legacy v0 `config.toml` migration.

use pawsh_app::bootstrap::create_builtin_plugins;
use pawsh_app::cli::parse_cli_args;
use pawsh_app::workbench::actions::{CORE_OWNER_ID, register_core_commands};
use pawsh_app::workbench::state::{CoreSessionMeta, CoreState, layout_leaves};
use pawsh_config::{AppConfig, ConfigStore};
use pawsh_core::{
    BackdropMode, PaneId, SessionId, SessionTarget, SplitDirection, TerminalSize, ThemePalette,
};
use pawsh_plugin_api::PluginHost;
use pawsh_ui::{MotionPolicy, ResolvedTheme, UiExtensionRegistry};
use std::path::PathBuf;

fn temp_config_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pawsh-integ-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp config dir");
    dir
}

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
    assert!(host.commands().all().iter().all(|c| c.owner.as_str() == CORE_OWNER_ID));
    assert!(!ui_ext.has_bottom_bar());
    assert!(!ui_ext.has_surface_decorator());
    assert!(ui_ext.settings_tabs().is_empty());

    // Core defaults: opaque surface, static Core theme, instant 0ms motion.
    let resolved = ui_ext.resolve_appearance();
    assert_eq!(resolved.palette.id, ThemePalette::core_default().id);
    assert_eq!(resolved.surface_style.backdrop_mode, BackdropMode::Opaque);
    assert_eq!(resolved.eff_window_opacity, 1.0);
    assert_eq!(resolved.eff_chrome_opacity, 1.0);
    assert_eq!(resolved.palette.colors, ResolvedTheme::core_default().palette.colors);

    let motion = ui_ext.resolve_motion_policy();
    assert!(!motion.enabled);
    assert!(motion.panel_duration.is_zero());
    assert_eq!(motion.cursor_tick_interval, MotionPolicy::instant().cursor_tick_interval);

    // Core CLI `--no-plugins` / `--safe-mode` parsing.
    let cli = parse_cli_args(["--no-plugins", "--settings-tab", "plugins"], host.cli_flags());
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
    assert!(
        state
            .active_tab_mut()
            .unwrap()
            .layout
            .split_pane(p1, SplitDirection::Horizontal, p2, s2)
    );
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
        status_cfg.get("visible").and_then(|v| v.as_bool()),
        Some(false)
    );

    let ssh_cfg = migrated
        .plugins
        .raw_settings("pawsh.ssh")
        .and_then(|v| v.as_table())
        .expect("migrated pawsh.ssh settings");
    assert_eq!(ssh_cfg.get("sidebar_open").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(
        ssh_cfg
            .get("hosts")
            .and_then(|v| v.as_array())
            .map(Vec::len),
        Some(1)
    );

    // If all 7 plugins are compiled in, verify they activate cleanly on the migrated config!
    let (domain, _) = create_builtin_plugins(&root);
    let mut host = PluginHost::new();
    let total = domain.len();
    for p in domain {
        host.register(p).expect("register plugin");
    }
    host.activate_configured(&migrated.plugins, &root);
    assert_eq!(host.active_count(), total);

    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(all(
    feature = "plugin-ssh",
    feature = "plugin-split-panes",
    feature = "plugin-status-bar",
    feature = "plugin-themes",
    feature = "plugin-window-effects",
    feature = "plugin-command-palette",
    feature = "plugin-motion"
))]
mod full_plugin_suite {
    use super::*;
    use pawsh_config::PluginsConfig;
    use pawsh_core::{PluginId, SurfaceStyle};
    use pawsh_plugin_api::PluginState;

    const ALL_PLUGIN_IDS: [&str; 7] = [
        "pawsh.themes",
        "pawsh.window_effects",
        "pawsh.motion",
        "pawsh.split_panes",
        "pawsh.status_bar",
        "pawsh.ssh",
        "pawsh.command_palette",
    ];

    #[test]
    fn all_seven_plugins_register_activate_toggle_individually_and_enter_core_only_mode() {
        let root = temp_config_dir("full-suite");
        let (domain_plugins, ui_plugins) = create_builtin_plugins(&root);
        assert_eq!(domain_plugins.len(), 7);
        assert_eq!(ui_plugins.len(), 7);

        let mut host = PluginHost::new();
        register_core_commands(host.commands_mut());
        let core_cmd_count = host.commands().all().len();

        for plugin in domain_plugins {
            host.register(plugin).expect("register built-in plugin");
        }
        assert_eq!(host.total_count(), 7);
        assert_eq!(host.active_count(), 0);

        // Verify paired UI plugins expose expected extension points before/after activation.
        assert!(ui_plugins.iter().any(|u| u.id().as_str() == "pawsh.status_bar" && u.provides_bottom_bar_shell()));
        assert!(ui_plugins.iter().any(|u| u.id().as_str() == "pawsh.themes" && u.settings_tabs().len() == 2));
        assert!(ui_plugins.iter().any(|u| u.id().as_str() == "pawsh.window_effects" && u.settings_tabs().len() == 1));

        // Verify CLI flags registered at init() cover all plugin switches.
        let registered_flags: Vec<&str> = host.cli_flags().iter().map(|f| f.flag).collect();
        for expected in [
            "--theme",
            "--backdrop",
            "--opacity",
            "--open-sidebar",
            "--no-sidebar",
            "--open-quick-connect",
        ] {
            assert!(
                registered_flags.contains(&expected),
                "missing expected CLI flag {expected}"
            );
        }

        // 1. Activate all 7 plugins.
        let cfg = PluginsConfig::default();
        host.activate_configured(&cfg, &root);
        assert_eq!(host.active_count(), 7);
        for id in ALL_PLUGIN_IDS {
            assert_eq!(host.state_of(&PluginId::new(id)), Some(PluginState::Active));
        }

        // Verify key domain contributions are live.
        assert!(host.transport_provider("ssh").is_some());
        assert!(!host.quick_connect_providers().is_empty());
        assert!(host.commands().all().len() > core_cmd_count + 10);
        assert!(!host.hook_mask().is_empty());

        // Verify Themes, Window Effects, and Motion UI providers return rich non-core defaults when active.
        let themes_ui = ui_plugins.iter().find(|u| u.id().as_str() == "pawsh.themes").unwrap();
        assert!(themes_ui.provide_theme_palette().is_some());
        let fx_ui = ui_plugins
            .iter()
            .find(|u| u.id().as_str() == "pawsh.window_effects")
            .unwrap();
        let mut decorated = SurfaceStyle::core_opaque();
        fx_ui.decorate_surface(&mut decorated);
        assert_eq!(decorated.backdrop_mode, BackdropMode::Acrylic);

        // 2. Toggle EACH plugin OFF individually and verify exact purge + zero blast radius.
        for target_id in ALL_PLUGIN_IDS {
            let pid = PluginId::new(target_id);
            host.deactivate_plugin(&pid)
                .expect("deactivate individual plugin");
            assert_eq!(host.state_of(&pid), Some(PluginState::Inactive));
            assert_eq!(host.active_count(), 6);

            // Specific contribution checks while target_id is OFF:
            if target_id == "pawsh.ssh" {
                assert!(host.transport_provider("ssh").is_none());
                assert!(host.quick_connect_providers().is_empty());
            } else {
                // Every non-SSH toggle leaves SSH transport intact!
                assert!(host.transport_provider("ssh").is_some());
            }

            // No commands owned by the disabled plugin remain in CommandRegistry.
            assert!(
                host.commands().all().iter().all(|c| c.owner != pid),
                "disabled plugin {target_id} left stale commands"
            );

            // Re-enable target plugin live and confirm clean recovery.
            host.activate_plugin(&pid, &cfg, &root)
                .expect("reactivate individual plugin");
            assert_eq!(host.state_of(&pid), Some(PluginState::Active));
            assert_eq!(host.active_count(), 7);
        }

        // 3. Disable ALL 7 plugins -> pure Core-Only Mode!
        host.deactivate_all();
        assert_eq!(host.active_count(), 0);
        assert!(host.hook_mask().is_empty());
        assert!(host.transport_provider("ssh").is_none());
        assert!(host.quick_connect_providers().is_empty());
        assert_eq!(host.commands().all().len(), core_cmd_count);
        for id in ALL_PLUGIN_IDS {
            assert_eq!(host.state_of(&PluginId::new(id)), Some(PluginState::Inactive));
        }

        // 4. Re-enable all 7 plugins live -> full functionality returns cleanly.
        host.activate_configured(&cfg, &root);
        assert_eq!(host.active_count(), 7);
        assert!(host.transport_provider("ssh").is_some());

        // 5. Clean shutdown.
        host.shutdown_all();
        assert_eq!(host.active_count(), 0);
        assert!(host.hook_mask().is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }
}
