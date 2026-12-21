//! Plugin bootstrap composition root.
//!
//! Core `pawsh-app` has zero compile-time coupling to any plugin crate when built with
//! `--no-default-features`. Each of the 30 built-in workspace plugins is wired behind its
//! own Cargo feature flag so plugins can be excluded at compile time OR toggled live at
//! runtime via Preferences -> Plugins or `--no-plugins`.

use pawsh_plugin_api::PawshPlugin;
use pawsh_ui::UiPlugin;
use std::path::Path;

/// Paired domain + GPUI UI plugin lists returned by [`create_builtin_plugins`].
pub type BuiltinPluginBundle = (Vec<Box<dyn PawshPlugin>>, Vec<Box<dyn UiPlugin>>);

/// Instantiates all compiled-in optional plugins paired with their GPUI [`UiPlugin`] delegates.
///
/// Construction performs **zero** disk, network, or OS backdrop I/O; plugins load external
/// resources lazily only inside `activate()` / `on_activate()` when enabled.
pub fn create_builtin_plugins(config_root: &Path) -> BuiltinPluginBundle {
    #[allow(unused_mut)]
    let mut domain: Vec<Box<dyn PawshPlugin>> = Vec::new();
    #[allow(unused_mut)]
    let mut ui: Vec<Box<dyn UiPlugin>> = Vec::new();
    let _ = config_root;

    #[cfg(feature = "plugin-themes")]
    {
        let themes_dir = pawsh_plugin_themes::default_themes_dir(config_root);
        let (p, u) = pawsh_plugin_themes::create_plugin(themes_dir);
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-window-effects")]
    {
        let (p, u) = pawsh_plugin_window_effects::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-motion")]
    {
        let (p, u) = pawsh_plugin_motion::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-split-panes")]
    {
        let (p, u) = pawsh_plugin_split_panes::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-status-bar")]
    {
        let (p, u) = pawsh_plugin_status_bar::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-ssh")]
    {
        let (p, u) = pawsh_plugin_ssh::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-command-palette")]
    {
        let (p, u) = pawsh_plugin_command_palette::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-telemetry")]
    {
        let (p, u) = pawsh_plugin_telemetry::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-broadcast")]
    {
        let (p, u) = pawsh_plugin_broadcast::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-command-blocks")]
    {
        let (p, u) = pawsh_plugin_command_blocks::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-intellisense")]
    {
        let (p, u) = pawsh_plugin_intellisense::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-highlighter")]
    {
        let (p, u) = pawsh_plugin_highlighter::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-ssh-tunnels")]
    {
        let (p, u) = pawsh_plugin_ssh_tunnels::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-sftp")]
    {
        let (p, u) = pawsh_plugin_sftp::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-scp")]
    {
        let (p, u) = pawsh_plugin_scp::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-env-isolation")]
    {
        let (p, u) = pawsh_plugin_env_isolation::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-tabs")]
    {
        let (p, u) = pawsh_plugin_tabs::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-search")]
    {
        let (p, u) = pawsh_plugin_search::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-minimap")]
    {
        let (p, u) = pawsh_plugin_minimap::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-notifications")]
    {
        let (p, u) = pawsh_plugin_notifications::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-cloud-sync")]
    {
        let (p, u) = pawsh_plugin_cloud_sync::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-shortcuts-hud")]
    {
        let (p, u) = pawsh_plugin_shortcuts_hud::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-snippets")]
    {
        let (p, u) = pawsh_plugin_snippets::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-triggers")]
    {
        let (p, u) = pawsh_plugin_triggers::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-recorder")]
    {
        let (p, u) = pawsh_plugin_recorder::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-ai")]
    {
        let (p, u) = pawsh_plugin_ai::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-serial")]
    {
        let (p, u) = pawsh_plugin_serial::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-telnet")]
    {
        let (p, u) = pawsh_plugin_telnet::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-containers")]
    {
        let (p, u) = pawsh_plugin_containers::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-mosh")]
    {
        let (p, u) = pawsh_plugin_mosh::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    (domain, ui)
}
