//! Thin composition root for the `pawsh` binary.
//!
//! Loads user configuration, registers any compiled-in optional plugins via
//! [`pawsh_app::bootstrap`], parses Core + plugin CLI flags, registers SVG assets,
//! opens the GPUI 0.3 window (`app_id: "pawsh"`), and mounts [`PawshWorkbench`].

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, QuitMode, WindowBackgroundAppearance, px, size,
};
use pawsh_app::bootstrap::create_builtin_plugins;
use pawsh_app::cli::{CliLaunchOptions, format_help, parse_cli_args};
use pawsh_app::i18n::init_app_i18n;
use pawsh_app::logging_init::LogRuntime;
use pawsh_app::oobe::{OobeFinishCallback, OobeLaunchConfig, open_oobe_window_async};
use pawsh_app::session_manager::create_shared_io_runtime;
use pawsh_app::workbench::PawshWorkbench;
use pawsh_app::workspace_hub::{AppSharedContext, WorkspaceHubState};
use pawsh_config::{AppConfig, ConfigStore};
use pawsh_core::{BackdropMode, ThemeTone};
use pawsh_plugin_api::{AsyncRuntimeService, PluginHost, WorkspaceHub};
use pawsh_ui::window_chrome::{gpui_background_appearance, pawsh_window_options};
use pawsh_ui::{PawshAssets, UiExtensionRegistry};
use std::sync::Arc;

/// Determines the initial OS window background appearance before the window is created
/// so launching with `pawsh.window_effects` enabled avoids an opaque-to-blurred flash,
/// while pure Core / `--no-plugins` launches cleanly as `WindowBackgroundAppearance::Opaque`.
fn resolve_initial_window_background(
    config: &AppConfig,
    cli_opts: &CliLaunchOptions,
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
                // Includes "opaque", "solid", and unknown values.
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
            "transparent" => gpui_background_appearance(BackdropMode::Transparent),
            "opaque" => WindowBackgroundAppearance::Opaque,
            // Includes "acrylic" and unknown values.
            _ => gpui_background_appearance(BackdropMode::Acrylic),
        };
    }

    gpui_background_appearance(BackdropMode::Acrylic)
}

/// Opens the primary [`PawshWorkbench`] window with the resolved OS backdrop appearance.
///
/// When `close_after_open` is provided (first-run OOBE handoff), the OOBE window is removed
/// ONLY after the main workbench window finishes opening so `QuitMode::LastWindowClosed`
/// never terminates the process mid-transition.
#[allow(clippy::too_many_arguments)]
fn spawn_main_workbench_window(
    config_store: ConfigStore,
    config: AppConfig,
    plugin_host: PluginHost,
    ui_extensions: UiExtensionRegistry,
    cli_opts: CliLaunchOptions,
    has_window_effects: bool,
    close_after_open: Option<AnyWindowHandle>,
    cx: &mut App,
) {
    let window_background =
        resolve_initial_window_background(&config, &cli_opts, has_window_effects);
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

    cx.spawn(async move |cx| match opening.await {
        Ok(main_handle) => {
            let _ = main_handle.update(cx, |_, main_window, _| {
                main_window.activate_window();
            });
            if let Some(oobe_handle) = close_after_open {
                let _ = oobe_handle.update(cx, |_, oobe_window, _| {
                    oobe_window.remove_window();
                });
            }
        }
        Err(err) => {
            tracing::error!(?err, "failed to open Pawsh main window");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();

    cx.activate(true);
}

fn main() {
    let config_store = ConfigStore::default_location();
    let config = config_store.load_config_or_default();

    // 1. Initialize unified Core + plugin i18n registry (`en` & `zh-CN`) before plugin init.
    init_app_i18n(config.ui.locale);

    // 2. Initialize non-blocking rotating file logging runtime (kept alive until exit).
    let log_runtime = LogRuntime::init(&config.logging, config_store.root_dir());

    // 3. Build shared multi-window I/O runtime & cross-window WorkspaceHub service.
    let shared_runtime =
        create_shared_io_runtime().expect("failed to initialize Pawsh Tokio I/O runtime");
    let workspace_hub = Arc::new(WorkspaceHubState::new());

    let mut plugin_host = PluginHost::with_global_i18n();
    plugin_host
        .services()
        .register_core(Arc::new(AsyncRuntimeService(
            shared_runtime.handle().clone(),
        )));
    let hub_trait: Arc<dyn WorkspaceHub> = workspace_hub.clone();
    plugin_host.services().register_core(Arc::new(hub_trait));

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
        log_runtime.flush();
        std::process::exit(0);
    }

    let assets = PawshAssets::new();
    assets.register_plugin_assets(plugin_host.svg_assets());

    let has_window_effects = plugin_host
        .descriptors(&config.plugins)
        .iter()
        .any(|d| d.manifest.id.as_str() == "pawsh.window_effects");

    let shared_config_store = config_store.clone();
    let shared_cli_opts = cli_opts.clone();
    let log_runtime_for_exit = Arc::clone(&log_runtime);

    gpui_platform::application()
        .with_assets(assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            cx.set_global(AppSharedContext {
                revision: 1,
                locale_revision: 1,
                runtime: shared_runtime,
                workspace_hub,
                log_runtime,
                config_store: shared_config_store,
                cli_opts: shared_cli_opts,
            });

            if cli_opts.should_show_oobe(config.is_first_run()) {
                let launch = OobeLaunchConfig::from_app_config(&config, ThemeTone::Dark);
                let available_themes = launch.themes.clone();
                let mut pending = Some((
                    config_store,
                    config,
                    plugin_host,
                    ui_extensions,
                    cli_opts,
                ));

                let on_finish: OobeFinishCallback = Box::new(move |result, oobe_window, cx| {
                    let Some((
                        config_store,
                        mut config,
                        plugin_host,
                        ui_extensions,
                        cli_opts,
                    )) = pending.take()
                    else {
                        return;
                    };

                    result.persist_color_overrides(config_store.root_dir(), &available_themes);
                    result.apply_to_app_config(&mut config);
                    init_app_i18n(config.ui.locale);
                    if let Err(err) = config_store.save_config(&config) {
                        tracing::warn!(?err, "failed to save OOBE configuration");
                    }

                    let oobe_handle = oobe_window.window_handle();
                    spawn_main_workbench_window(
                        config_store,
                        config,
                        plugin_host,
                        ui_extensions,
                        cli_opts,
                        has_window_effects,
                        Some(oobe_handle),
                        cx,
                    );
                });

                let opening = open_oobe_window_async(launch, on_finish, cx);
                cx.spawn(async move |cx| {
                    if let Err(err) = opening.await {
                        tracing::error!(?err, "failed to open Pawsh OOBE setup window");
                        cx.update(|cx| cx.quit());
                    }
                })
                .detach();
            } else {
                spawn_main_workbench_window(
                    config_store,
                    config,
                    plugin_host,
                    ui_extensions,
                    cli_opts,
                    has_window_effects,
                    None,
                    cx,
                );
            }
        });

    // Ensure any remaining buffered log records flush cleanly on process exit.
    log_runtime_for_exit.flush();
}
