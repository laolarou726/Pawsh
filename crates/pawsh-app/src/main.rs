//! Thin composition root for the `pawsh` binary.
//!
//! Loads user configuration, registers any compiled-in optional plugins via
//! [`pawsh_app::bootstrap`], parses Core + plugin CLI flags, registers SVG assets,
//! opens the GPUI 0.3 window (`app_id: "pawsh"`), and mounts [`PawshWorkbench`].

use gpui::{App, AppContext, Bounds, QuitMode, WindowBackgroundAppearance, px, size};
use pawsh_app::bootstrap::create_builtin_plugins;
use pawsh_app::cli::{format_help, parse_cli_args};
use pawsh_app::workbench::PawshWorkbench;
use pawsh_config::{AppConfig, ConfigStore};
use pawsh_core::BackdropMode;
use pawsh_plugin_api::PluginHost;
use pawsh_ui::window_chrome::{gpui_background_appearance, pawsh_window_options};
use pawsh_ui::{PawshAssets, UiExtensionRegistry};

/// Determines the initial OS window background appearance before the window is created
/// so launching with `pawsh.window_effects` enabled avoids an opaque-to-blurred flash,
/// while pure Core / `--no-plugins` launches cleanly as `WindowBackgroundAppearance::Opaque`.
fn resolve_initial_window_background(
    config: &AppConfig,
    cli_opts: &pawsh_app::cli::CliLaunchOptions,
    has_window_effects_plugin: bool,
) -> WindowBackgroundAppearance {
    if cli_opts.no_plugins || !has_window_effects_plugin {
        return WindowBackgroundAppearance::Opaque;
    }

    let explicitly_disabled = cli_opts
        .disable_plugins
        .iter()
        .any(|id| id == "pawsh.window_effects");
    let explicitly_enabled = cli_opts
        .enable_plugins
        .iter()
        .any(|id| id == "pawsh.window_effects");
    let enabled = if explicitly_disabled {
        false
    } else if explicitly_enabled {
        true
    } else {
        config.plugins.is_enabled("pawsh.window_effects", true)
    };
    if !enabled {
        return WindowBackgroundAppearance::Opaque;
    }

    // Honor `--backdrop` CLI override if present.
    for (flag, val) in &cli_opts.plugin_flags {
        if flag == "--backdrop"
            && let Some(raw) = val
        {
            return match raw.to_ascii_lowercase().as_str() {
                "acrylic" | "blur" | "blurred" => gpui_background_appearance(BackdropMode::Acrylic),
                "transparent" | "glass" => gpui_background_appearance(BackdropMode::Transparent),
                "opaque" | "solid" => WindowBackgroundAppearance::Opaque,
                _ => WindowBackgroundAppearance::Opaque,
            };
        }
    }

    // Peek persisted `[plugins.settings."pawsh.window_effects"].backdrop_mode`.
    if let Some(table) = config
        .plugins
        .raw_settings("pawsh.window_effects")
        .and_then(|v| v.as_table())
        && let Some(mode_str) = table.get("backdrop_mode").and_then(|v| v.as_str())
    {
        return match mode_str.to_ascii_lowercase().as_str() {
            "acrylic" => gpui_background_appearance(BackdropMode::Acrylic),
            "transparent" => gpui_background_appearance(BackdropMode::Transparent),
            "opaque" => WindowBackgroundAppearance::Opaque,
            _ => gpui_background_appearance(BackdropMode::Acrylic),
        };
    }

    gpui_background_appearance(BackdropMode::Acrylic)
}

fn main() {
    let config_store = ConfigStore::default_location();
    let config = config_store.load_config_or_default();

    let mut plugin_host = PluginHost::new();
    let mut ui_extensions = UiExtensionRegistry::new();

    let (domain_plugins, ui_plugins) = create_builtin_plugins(config_store.root_dir());
    for plugin in domain_plugins {
        if let Err(err) = plugin_host.register(plugin) {
            tracing::warn!(%err, "failed to register built-in domain plugin");
        }
    }
    for ui_plugin in ui_plugins {
        ui_extensions.register(ui_plugin);
    }

    let cli_opts = parse_cli_args(std::env::args().skip(1), plugin_host.cli_flags());
    if cli_opts.show_help {
        print!("{}", format_help(plugin_host.cli_flags()));
        std::process::exit(0);
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let assets = PawshAssets::new();
    assets.register_plugin_assets(plugin_host.svg_assets());

    let has_window_effects = plugin_host
        .descriptors(&config.plugins)
        .iter()
        .any(|d| d.manifest.id.as_str() == "pawsh.window_effects");
    let window_background =
        resolve_initial_window_background(&config, &cli_opts, has_window_effects);

    gpui_platform::application()
        .with_assets(assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(1240.0), px(780.0)), cx);
            let options = pawsh_window_options(bounds, window_background);

            let opening = cx.open_window(options, move |window, cx| {
                cx.new(|cx| {
                    PawshWorkbench::new(
                        config_store,
                        config,
                        plugin_host,
                        ui_extensions,
                        cli_opts,
                        window,
                        cx,
                    )
                })
            });

            cx.spawn(async move |cx| {
                if let Err(err) = opening.await {
                    tracing::error!(?err, "failed to open Pawsh main window");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();

            cx.activate(true);
        });
}
