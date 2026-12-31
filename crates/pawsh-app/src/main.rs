//! Thin composition root for the `pawsh` binary.
//!
//! Loads user configuration, registers any compiled-in optional plugins via
//! [`pawsh_app::bootstrap`], parses Core + plugin CLI flags, registers SVG assets,
//! opens the GPUI 0.3 window (`app_id: "pawsh"`), and mounts [`PawshWorkbench`].

#![cfg_attr(all(not(debug_assertions), not(test)), windows_subsystem = "windows")]

use gpui_kit::{
    AnyWindowHandle, App, AppContext, BorrowAppContext, Entity, QuitMode,
    WindowBackgroundAppearance,
};
use pawsh_app::bootstrap::{create_builtin_plugins, start_app_ipc_server};
use pawsh_app::cli::{
    CliLaunchOptions, env_single_instance_enabled, format_cli_help, format_help, format_mcp_help,
    parse_cli_args,
};
use pawsh_app::i18n::init_app_i18n;
use pawsh_app::ipc::{
    run_cli_subcommand_blocking, try_forward_single_instance_launch, try_wake_hidden_quake_instance,
};
use pawsh_app::logging_init::LogRuntime;
use pawsh_app::mcp_server::run_mcp_stdio_server_blocking;
use pawsh_app::oobe::{OobeFinishCallback, OobeLaunchConfig, open_oobe_window_async};
use pawsh_app::session_manager::create_shared_io_runtime;
use pawsh_app::updater::UpdateManager;
use pawsh_app::workbench::ipc_handler::handle_ipc_request_async_in_app;
use pawsh_app::workbench::quake_hotkey::GlobalQuakeHotkeyManager;
use pawsh_app::workbench::workspace_persistence::{
    gpui_window_bounds_from_persisted, resolve_startup_window_bounds,
};
use pawsh_app::workbench::{
    PawshWorkbench, WorkbenchStartupMode, all_workbench_windows, select_quake_target_window,
};
use pawsh_app::workspace_hub::{AppSharedContext, WorkspaceHubState};
use pawsh_config::{AppConfig, ConfigStore, ConfigWatchOptions, PersistedWindowState};
use pawsh_core::{BackdropMode, ThemeTone};
use pawsh_motion::MotionPolicy;
use pawsh_motion::system::detect_os_reduce_motion_cached;
use pawsh_plugin_api::{
    AsyncRuntimeService, CommandId, HostAction, PluginHost, SessionCwdUpdate, WorkspaceHub,
};
use pawsh_ui::window_chrome::{gpui_background_appearance, pawsh_window_options_with_bounds};
use pawsh_ui::{DispatchPluginCommand, PawshAssets, UiExtensionRegistry};
use std::collections::HashMap;
use std::sync::Arc;

/// Stable OS application identity registered with GPUI 0.3 for native system notifications
/// (WinRT Toast AUMID on Windows, XDG `appname` on Linux).
const PAWSH_APP_IDENTIFIER: &str = "dev.pawsh.terminal";
const PAWSH_APP_NAME: &str = "Pawsh";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NotificationFocusTarget {
    Session {
        window_u64: u64,
        tab_u64: u64,
        pane_u64: u64,
    },
    ActivateApp,
}

/// Parses a Pawsh system notification tag emitted by `pawsh.notifications`:
/// - `pawsh.cmd:<window_u64>:<tab_u64>:<pane_u64>:<block_id>`
/// - `pawsh.bell:<window_u64>:<tab_u64>:<pane_u64>`
/// - `pawsh.test` (or any other `pawsh.*` tag) -> activate app window
fn parse_notification_target(tag: &str) -> Option<NotificationFocusTarget> {
    let mut parts = tag.split(':');
    let prefix = parts.next()?;
    match prefix {
        "pawsh.cmd" => {
            let window_u64 = parts.next()?.parse::<u64>().ok()?;
            let tab_u64 = parts.next()?.parse::<u64>().ok()?;
            let pane_u64 = parts.next()?.parse::<u64>().ok()?;
            let _block_id = parts.next()?.parse::<u64>().ok()?;
            if parts.next().is_some() {
                return None;
            }
            Some(NotificationFocusTarget::Session {
                window_u64,
                tab_u64,
                pane_u64,
            })
        }
        "pawsh.bell" => {
            let window_u64 = parts.next()?.parse::<u64>().ok()?;
            let tab_u64 = parts.next()?.parse::<u64>().ok()?;
            let pane_u64 = parts.next()?.parse::<u64>().ok()?;
            if parts.next().is_some() {
                return None;
            }
            Some(NotificationFocusTarget::Session {
                window_u64,
                tab_u64,
                pane_u64,
            })
        }
        p if p.starts_with("pawsh.") => Some(NotificationFocusTarget::ActivateApp),
        _ => None,
    }
}

fn handle_system_notification_response(tag: &str, cx: &mut App) {
    let Some(target) = parse_notification_target(tag) else {
        tracing::debug!(tag, "ignoring unrecognized system notification tag");
        return;
    };
    tracing::info!(tag, ?target, "system notification activated");
    cx.activate(true);

    let windows: Vec<(AnyWindowHandle, Entity<PawshWorkbench>)> = all_workbench_windows(cx);

    match target {
        NotificationFocusTarget::Session {
            window_u64,
            tab_u64,
            pane_u64,
        } => {
            let mut matched = false;
            for (handle, wb_entity) in &windows {
                let is_target_window = wb_entity.read(cx).state.window_id.as_u64() == window_u64;
                if !is_target_window {
                    continue;
                }
                matched = true;
                let wb_entity = wb_entity.clone();
                let _ = handle.update(cx, |_, window, cx| {
                    wb_entity.update(cx, |wb, cx| {
                        wb.ensure_quake_visible(window, cx);
                        if let Some((tab_id, pane_id)) = wb.state.tabs.iter().find_map(|tab| {
                            if tab.id.as_u64() != tab_u64 {
                                return None;
                            }
                            let pane_id = tab
                                .terminal_leaves()
                                .into_iter()
                                .find_map(|(pid, _)| (pid.as_u64() == pane_u64).then_some(pid))
                                .unwrap_or(tab.focused_pane);
                            Some((tab.id, pane_id))
                        }) {
                            wb.dispatch_host_action(
                                HostAction::FocusSession { tab_id, pane_id },
                                window,
                                cx,
                            );
                        }
                    });
                    window.activate_window();
                });
                break;
            }
            if !matched && let Some((first, wb_entity)) = windows.first() {
                let wb_entity = wb_entity.clone();
                let _ = first.update(cx, |_, window, cx| {
                    wb_entity.update(cx, |wb, cx| {
                        wb.ensure_quake_visible(window, cx);
                    });
                    window.activate_window();
                });
            }
        }
        NotificationFocusTarget::ActivateApp => {
            if let Some((first, wb_entity)) = windows.first() {
                let wb_entity = wb_entity.clone();
                let _ = first.update(cx, |_, window, cx| {
                    wb_entity.update(cx, |wb, cx| {
                        wb.ensure_quake_visible(window, cx);
                    });
                    window.activate_window();
                });
            }
        }
    }
}

fn handle_global_plugin_command(action: &DispatchPluginCommand, cx: &mut App) {
    cx.activate(true);
    let windows = all_workbench_windows(cx);
    let target_window = cx
        .active_window()
        .and_then(|active| {
            windows
                .iter()
                .find(|(handle, _)| *handle == active)
                .cloned()
        })
        .or_else(|| windows.first().cloned());

    if let Some((handle, wb_entity)) = target_window {
        let cmd_id = CommandId::new(action.command_id.clone());
        let _ = handle.update(cx, |_, window, cx| {
            wb_entity.update(cx, |wb, cx| {
                wb.restore_from_tray_if_needed(window);
                wb.ensure_quake_visible(window, cx);
                wb.dispatch_host_action(HostAction::InvokeCommand(cmd_id), window, cx);
            });
            window.activate_window();
        });
    }
}

fn handle_global_quake_hotkey(cx: &mut App) {
    let Some((handle, wb_entity)) = select_quake_target_window(cx) else {
        tracing::debug!("global Quake hotkey fired with no target window");
        return;
    };
    let visible = handle
        .update(cx, |_, window, cx| {
            wb_entity.update(cx, |wb, cx| {
                wb.toggle_quake_window_with_source(true, window, cx)
            })
        })
        .unwrap_or(false);
    tracing::info!(visible, "global Quake hotkey toggled visor");
    // On macOS, `apply_quake_deferred` activates the app right after configuring
    // `MoveToActiveSpace | FullScreenAuxiliary` and positioning the visor on the active screen;
    // calling `cx.activate(true)` earlier can switch macOS back to Pawsh's previous Space.
    #[cfg(not(target_os = "macos"))]
    if visible {
        cx.activate(true);
    }
}

#[cfg(target_os = "macos")]
fn handle_macos_quake_blur_signal(
    reason: pawsh_app::workbench::window_modes::QuakeBlurReason,
    cx: &mut App,
) {
    let windows = all_workbench_windows(cx);
    for (handle, wb_entity) in windows {
        if !wb_entity.read(cx).is_quake_visor_active() {
            continue;
        }
        let _ = handle.update(cx, |_, window, cx| {
            wb_entity.update(cx, |wb, cx| {
                let _ = wb.handle_quake_blur(reason, window, cx);
            });
        });
    }
}

fn handle_app_reopen(cx: &mut App) {
    let Some((handle, wb_entity)) = select_quake_target_window(cx) else {
        return;
    };
    tracing::info!("application reopen event received");
    cx.activate(true);
    let _ = handle.update(cx, |_, window, cx| {
        wb_entity.update(cx, |wb, cx| {
            wb.restore_from_tray_if_needed(window);
            wb.ensure_quake_visible(window, cx);
        });
        window.activate_window();
    });
}

fn parse_file_url_directory(raw_url: &str) -> Option<std::path::PathBuf> {
    let trimmed = raw_url.trim();
    if !trimmed.starts_with("file://") && !trimmed.starts_with("FILE://") {
        return None;
    }
    let parsed = SessionCwdUpdate::parse_osc7(pawsh_core::SessionId::new(), None, trimmed)?;
    let path = std::path::PathBuf::from(parsed.cwd);
    if path.is_dir() {
        Some(path)
    } else if path.is_file() {
        path.parent().map(std::path::Path::to_path_buf)
    } else {
        None
    }
}

fn dispatch_platform_open_dirs(dirs: &[std::path::PathBuf], cx: &mut App) -> bool {
    let windows = all_workbench_windows(cx);
    let target_window = cx
        .active_window()
        .and_then(|active| {
            windows
                .iter()
                .find(|(handle, _)| *handle == active)
                .cloned()
        })
        .or_else(|| windows.first().cloned());

    let Some((handle, wb_entity)) = target_window else {
        return false;
    };
    cx.activate(true);
    let _ = handle.update(cx, |_, window, cx| {
        wb_entity.update(cx, |wb, cx| {
            wb.restore_from_tray_if_needed(window);
            wb.ensure_quake_visible(window, cx);
            for dir in dirs {
                wb.open_workspace_folder(dir, false, window, cx);
            }
        });
        window.activate_window();
    });
    true
}

fn handle_platform_open_urls(urls: &[String], cx: &mut App) {
    let dirs: Vec<std::path::PathBuf> = urls
        .iter()
        .filter_map(|u| parse_file_url_directory(u))
        .collect();
    if dirs.is_empty() {
        tracing::debug!(
            url_count = urls.len(),
            "ignoring platform open URLs with no local directories"
        );
        return;
    }
    tracing::info!(
        dir_count = dirs.len(),
        "handling platform open URL directories"
    );
    if dispatch_platform_open_dirs(&dirs, cx) {
        return;
    }
    // Cold-launch handoff (e.g. macOS Dock Recent Document click): wait briefly for the initial
    // workbench window to finish opening before dispatching.
    cx.spawn(async move |cx| {
        for _ in 0..20 {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(50))
                .await;
            let delivered = cx.update(|cx| dispatch_platform_open_dirs(&dirs, cx));
            if delivered {
                break;
            }
        }
    })
    .detach();
}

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

/// Opens the primary [`PawshWorkbench`] window(s) with the resolved OS backdrop appearance,
/// restoring persisted workspace layout and window bounds when `config.workspace.restore_workspace`
/// is enabled (`P0.6`).
///
/// When `close_after_open` is provided (first-run OOBE handoff), the OOBE window is removed
/// ONLY after the main workbench window finishes opening so `QuitMode::LastWindowClosed`
/// never terminates the process mid-transition.
#[allow(
    clippy::too_many_arguments,
    reason = "window bootstrap threads owned config, plugin host, CLI options, and handoff state"
)]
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

    // Load persisted workspace state if opt-in restoration is enabled (P0.6).
    // Skip restoring unrelated saved workspace tabs for direct `-e` / `--execute` launches.
    let mut restored_windows: Vec<PersistedWindowState> =
        if config.workspace.restore_workspace && cli_opts.exec_command.is_none() {
            config_store
                .load_workspace_state()
                .ok()
                .flatten()
                .map_or_default(|ws| {
                    ws.windows
                        .into_iter()
                        .filter(|w| !w.tabs.is_empty())
                        .collect()
                })
        } else {
            Vec::new()
        };

    let primary_restored = if restored_windows.is_empty() {
        None
    } else {
        Some(restored_windows.remove(0))
    };

    let primary_window_bounds = primary_restored
        .as_ref()
        .filter(|_| config.workspace.restore_window_bounds)
        .and_then(|w| w.bounds.as_ref())
        .map_or_else(
            || resolve_startup_window_bounds(&config.window, cx),
            gpui_window_bounds_from_persisted,
        );
    let options = pawsh_window_options_with_bounds(primary_window_bounds, None, window_background);
    let has_primary_restore = primary_restored.is_some();
    let primary_mode = primary_restored.map_or(
        WorkbenchStartupMode::Default,
        WorkbenchStartupMode::RestoreWindow,
    );

    let config_store_extra = config_store.clone();
    let config_extra = config.clone();
    let cli_extra = cli_opts.clone();
    let restored_count = restored_windows.len();
    tracing::info!(
        has_primary_restore,
        secondary_restored = restored_count,
        restore_workspace = config.workspace.restore_workspace,
        background = ?window_background,
        "opening Pawsh main workbench window"
    );

    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| {
            PawshWorkbench::new_with_startup(
                config_store,
                config,
                plugin_host,
                ui_extensions,
                cli_opts,
                primary_mode,
                window,
                cx,
            )
        })
    });

    cx.spawn(async move |cx| match opening.await {
        Ok((main_handle, _)) => {
            tracing::info!("Pawsh main workbench window opened");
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

    // Open any additional restored workspace windows (multi-window restoration).
    for extra_win in restored_windows {
        let extra_window_bounds = if config_extra.workspace.restore_window_bounds {
            extra_win.bounds.as_ref().map_or_else(
                || resolve_startup_window_bounds(&config_extra.window, cx),
                gpui_window_bounds_from_persisted,
            )
        } else {
            resolve_startup_window_bounds(&config_extra.window, cx)
        };
        let extra_options =
            pawsh_window_options_with_bounds(extra_window_bounds, None, window_background);
        let store_clone = config_store_extra.clone();
        let cfg_clone = config_extra.clone();
        let opts_clone = cli_extra.for_secondary_window();

        let mut extra_host = PluginHost::with_global_i18n();
        let mut extra_ui = UiExtensionRegistry::new();
        let (domain_plugins, ui_plugins) = create_builtin_plugins(store_clone.root_dir());
        let _ = extra_host.register_batch(domain_plugins);
        #[cfg(feature = "external-plugins")]
        if let Some(ext_host) = cx
            .try_global::<AppSharedContext>()
            .and_then(|s| s.external_plugin_host.clone())
        {
            let _ = pawsh_app::bootstrap::register_external_plugin_host(&mut extra_host, &ext_host);
        }
        extra_ui.register_batch(ui_plugins);

        let extra_opening = gpui_kit::open_window(extra_options, cx, move |window, cx| {
            cx.new(|cx| {
                PawshWorkbench::new_with_startup(
                    store_clone,
                    cfg_clone,
                    extra_host,
                    extra_ui,
                    opts_clone,
                    WorkbenchStartupMode::RestoreWindow(extra_win),
                    window,
                    cx,
                )
            })
        });
        cx.spawn(async move |_cx| match extra_opening.await {
            Ok(_) => tracing::info!("opened restored secondary Pawsh window"),
            Err(err) => tracing::warn!(?err, "failed to open restored secondary Pawsh window"),
        })
        .detach();
    }

    cx.activate(true);
}

#[cfg(target_os = "windows")]
fn attach_parent_console_if_needed() {
    const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5;
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(n_std_handle: u32) -> isize;
        fn AttachConsole(dw_process_id: u32) -> i32;
    }

    // SAFETY: `GetStdHandle` and `AttachConsole` accept scalar parameters and do not borrow
    // Rust memory; we only attach when stdout has no valid redirected or inherited handle.
    unsafe {
        let handle = GetStdHandle(STD_OUTPUT_HANDLE);
        if handle == 0 || handle == -1 {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn main() {
    let config_store = ConfigStore::default_location();

    // 0. Fast headless `pawsh cli <subcommand>` remote-control path (zero GPUI / plugin init!).
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    if raw_args.first().map(String::as_str) == Some("cli") {
        use std::io::Write as _;

        #[cfg(target_os = "windows")]
        attach_parent_console_if_needed();

        let cli_parsed = parse_cli_args(&raw_args, &[]);
        if cli_parsed.cli_help {
            let help = format_cli_help();
            let mut stdout = std::io::stdout().lock();
            let _ = stdout.write_all(help.as_bytes());
            let _ = stdout.flush();
            std::process::exit(0);
        }
        if let Some(err) = cli_parsed.cli_error {
            let mut stderr = std::io::stderr().lock();
            let _ = writeln!(stderr, "error: {err}");
            let _ = stderr.flush();
            std::process::exit(2);
        }
        if let Some(subcmd) = cli_parsed.cli_command {
            match run_cli_subcommand_blocking(config_store.root_dir(), &subcmd) {
                Ok(output) => {
                    let mut stdout = std::io::stdout().lock();
                    if !output.is_empty() {
                        let _ = stdout.write_all(output.as_bytes());
                        if !output.ends_with('\n') {
                            let _ = stdout.write_all(b"\n");
                        }
                    }
                    let _ = stdout.flush();
                    std::process::exit(0);
                }
                Err(err) => {
                    let mut stderr = std::io::stderr().lock();
                    let _ = writeln!(stderr, "error: {err}");
                    let _ = stderr.flush();
                    std::process::exit(1);
                }
            }
        }
        std::process::exit(0);
    }

    // 0a. Fast headless `pawsh mcp` stdio MCP server bridge over local IPC (zero GPUI / plugin init!).
    if raw_args.first().map(String::as_str) == Some("mcp") {
        use std::io::Write as _;

        #[cfg(target_os = "windows")]
        attach_parent_console_if_needed();

        let mcp_parsed = parse_cli_args(&raw_args, &[]);
        if mcp_parsed.mcp_help {
            let help = format_mcp_help();
            let mut stdout = std::io::stdout().lock();
            let _ = stdout.write_all(help.as_bytes());
            let _ = stdout.flush();
            std::process::exit(0);
        }
        if let Some(err) = mcp_parsed.cli_error {
            let mut stderr = std::io::stderr().lock();
            let _ = writeln!(stderr, "error: {err}");
            let _ = stderr.flush();
            std::process::exit(2);
        }
        if let Err(err) = run_mcp_stdio_server_blocking(config_store.root_dir()) {
            let mut stderr = std::io::stderr().lock();
            let _ = writeln!(stderr, "error: {err}");
            let _ = stderr.flush();
            std::process::exit(1);
        }
        std::process::exit(0);
    }

    // 0b. Fast-path `--version` and single-instance forwarding BEFORE constructing Tokio runtime
    //     or instantiating 31 domain + 31 UI plugins (`--help` still loads plugins to print their flags).
    let pre_cli_opts = parse_cli_args(&raw_args, &[]);
    if pre_cli_opts.show_version && !pre_cli_opts.show_help {
        use std::io::Write as _;

        #[cfg(target_os = "windows")]
        attach_parent_console_if_needed();

        let ver = format!("pawsh {}\n", env!("CARGO_PKG_VERSION"));
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(ver.as_bytes());
        let _ = stdout.flush();
        std::process::exit(0);
    }
    if pre_cli_opts.should_try_single_instance_reuse(env_single_instance_enabled())
        && try_forward_single_instance_launch(config_store.root_dir(), &pre_cli_opts)
    {
        std::process::exit(0);
    }
    let is_plain_relaunch = !pre_cli_opts.new_instance
        && !pre_cli_opts.show_help
        && !pre_cli_opts.show_version
        && pre_cli_opts.cli_command.is_none()
        && pre_cli_opts.initial_cwd.is_none()
        && pre_cli_opts.initial_command.is_none()
        && pre_cli_opts.exec_command.is_none()
        && !pre_cli_opts.open_settings
        && !pre_cli_opts.force_oobe
        && pre_cli_opts.plugin_flags.is_empty();
    if is_plain_relaunch && try_wake_hidden_quake_instance(config_store.root_dir()) {
        std::process::exit(0);
    }

    let (config, config_load_err) = match config_store.load_config() {
        Ok(cfg) => (cfg, None),
        Err(err) => (AppConfig::default(), Some(err)),
    };

    // 1. Initialize unified Core + plugin i18n registry (`en` & `zh-CN`) before plugin init.
    init_app_i18n(config.ui.locale);

    // 2. Initialize non-blocking rotating file logging runtime, panic hook, and native OS crash handler.
    let log_runtime = LogRuntime::init(&config.logging, config_store.root_dir());
    LogRuntime::install_panic_hook(&log_runtime);
    pawsh_app::crash_handler::install_native_crash_handler(&log_runtime.log_dir(), "pawsh");

    if let Some(err) = config_load_err {
        let recovery = config_store.recovery_state();
        tracing::error!(
            path = %config_store.config_path().display(),
            backup = ?recovery.as_ref().and_then(|r| r.backup_path.as_ref()),
            line = ?recovery.as_ref().and_then(|r| r.error_line),
            column = ?recovery.as_ref().and_then(|r| r.error_column),
            %err,
            "failed to load config.toml on startup; entered read-only recovery mode with default configuration"
        );
    } else {
        tracing::info!(
            path = %config_store.config_path().display(),
            locale = ?config.ui.locale,
            "loaded Pawsh configuration"
        );
    }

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
    let domain_count = domain_plugins.len();
    let ui_count = ui_plugins.len();
    for res in plugin_host.register_batch(domain_plugins) {
        if let Err(err) = res {
            tracing::warn!(%err, "failed to register built-in domain plugin");
        }
    }
    ui_extensions.register_batch(ui_plugins);

    let cli_opts = parse_cli_args(&raw_args, plugin_host.cli_flags());
    tracing::info!(
        domain_plugins = domain_count,
        ui_plugins = ui_count,
        no_plugins = cli_opts.no_plugins,
        open_settings = cli_opts.open_settings,
        has_cwd = cli_opts.initial_cwd.is_some(),
        has_exec = cli_opts.exec_command.is_some(),
        plugin_flag_count = cli_opts.plugin_flags.len(),
        "registered built-in plugins and parsed CLI arguments"
    );
    if cli_opts.show_help {
        use std::io::Write as _;

        #[cfg(target_os = "windows")]
        attach_parent_console_if_needed();

        let help = format_help(plugin_host.cli_flags());
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(help.as_bytes());
        let _ = stdout.flush();
        log_runtime.flush();
        std::process::exit(0);
    }
    if cli_opts.show_version {
        use std::io::Write as _;

        #[cfg(target_os = "windows")]
        attach_parent_console_if_needed();

        let ver = format!("pawsh {}\n", env!("CARGO_PKG_VERSION"));
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(ver.as_bytes());
        let _ = stdout.flush();
        log_runtime.flush();
        std::process::exit(0);
    }

    // Pre-warm full local profile discovery (`vswhere.exe`/`wsl.exe`) off the UI thread.
    shared_runtime.handle().spawn(async {
        let _ = pawsh_term::discover_local_profiles_async().await;
    });

    // 3b. Initialize sandboxed external WASM/Lua plugin runtime & debounced hot-reload watcher (`P3.1`).
    //     Zero overhead when `<config_dir>/plugins/external/` is absent/empty or `--no-plugins` is set.
    #[cfg(feature = "external-plugins")]
    let (external_plugin_host, external_plugin_watcher, external_watch_rx) = if cli_opts.no_plugins
    {
        (None, None, None)
    } else {
        let ext_host = pawsh_app::bootstrap::create_external_plugin_host(config_store.root_dir());
        if let Err(err) =
            pawsh_app::bootstrap::register_external_plugin_host(&mut plugin_host, &ext_host)
        {
            tracing::warn!(%err, "failed to register external plugin runtime host");
        }
        let (watcher_handle, watch_rx) =
            match pawsh_app::bootstrap::start_external_plugin_watcher(&ext_host) {
                Ok((h, rx)) => {
                    tracing::info!("external plugin runtime and hot-reload watcher initialized");
                    (Some(Arc::new(h)), Some(rx))
                }
                Err(err) => {
                    tracing::warn!(%err, "failed to start external plugins hot-reload watcher");
                    (None, None)
                }
            };
        (Some(ext_host), watcher_handle, watch_rx)
    };

    // 3c. Start authenticated local IPC server (`P2.2`) so `pawsh cli` & single-instance reuse work.
    let (ipc_server_handle, ipc_cmd_rx) =
        match start_app_ipc_server(shared_runtime.handle(), config_store.root_dir()) {
            Ok((handle, rx)) => {
                tracing::info!(
                    ipc_dir = %handle.ipc_dir().display(),
                    transport = ?handle.transport(),
                    "Pawsh local IPC server ready"
                );
                (Some(Arc::new(handle)), Some(rx))
            }
            Err(err) => {
                tracing::warn!(%err, "failed to start Pawsh local IPC server");
                (None, None)
            }
        };
    let ipc_server_for_exit = ipc_server_handle.clone();

    let updater = UpdateManager::new(
        Arc::clone(&shared_runtime),
        config_store.root_dir(),
        &config.update,
        cli_opts.no_update_check,
    );
    match updater.evaluate_startup_health_on_boot() {
        pawsh_app::updater::StartupHealthOutcome::RolledBack {
            notice,
            relaunch_path: Some(restored_path),
        } => {
            tracing::warn!(
                failed = %notice.failed_version,
                restored = %notice.restored_version,
                path = %restored_path.display(),
                "automatic rollback restored previous version; relaunching restored binary"
            );
            #[cfg(target_os = "macos")]
            let relaunch_ok = if restored_path.extension().is_some_and(|e| e == "app") {
                std::process::Command::new("open")
                    .args(["-n"])
                    .arg(&restored_path)
                    .spawn()
                    .is_ok()
            } else {
                std::process::Command::new(&restored_path).spawn().is_ok()
            };
            #[cfg(not(target_os = "macos"))]
            let relaunch_ok = std::process::Command::new(&restored_path).spawn().is_ok();
            if relaunch_ok {
                log_runtime.log_shutdown_summary();
                return;
            }
        }
        pawsh_app::updater::StartupHealthOutcome::RolledBack { notice, .. } => {
            tracing::warn!(
                failed = %notice.failed_version,
                restored = %notice.restored_version,
                "previous version restored after failed update"
            );
        }
        pawsh_app::updater::StartupHealthOutcome::PendingConfirmation { sentinel, window } => {
            tracing::info!(
                target = %sentinel.target_version,
                previous = %sentinel.previous_version,
                attempt = sentinel.attempt_count,
                window_secs = window.as_secs(),
                "armed post-update health confirmation window"
            );
        }
        pawsh_app::updater::StartupHealthOutcome::RecoveredCorruptSentinel { reason } => {
            tracing::warn!(%reason, "recovered from corrupt post-update sentinel");
        }
        pawsh_app::updater::StartupHealthOutcome::NoPendingUpdate => {}
    }
    updater.start_background_scheduler();
    let updater_for_quit = Arc::clone(&updater);

    let assets = PawshAssets::new();
    assets.register_plugin_assets(plugin_host.svg_assets());

    let has_window_effects = plugin_host
        .descriptors(&config.plugins)
        .iter()
        .any(|d| d.manifest.id.as_str() == "pawsh.window_effects");

    // 4. Launch external configuration & themes hot-reload watcher (`P0.7`), sending events
    //    directly into the Tokio channel from the watcher callback (zero extra bridge thread).
    let (config_watcher_handle, config_watch_rx) = {
        let (tokio_tx, tokio_rx) = tokio::sync::mpsc::unbounded_channel();
        match config_store.watch_config_with_callback(
            &config,
            ConfigWatchOptions::default(),
            move |ev| tokio_tx.send(ev).is_ok(),
        ) {
            Ok(handle) => {
                tracing::info!(
                    config_dir = %config_store.root_dir().display(),
                    "external config.toml hot-reload watcher started"
                );
                (Some(Arc::new(handle)), Some(tokio_rx))
            }
            Err(err) => {
                tracing::warn!(%err, "failed to start external config.toml hot-reload watcher");
                (None, None)
            }
        }
    };

    let shared_config_store = config_store.clone();
    let shared_cli_opts = cli_opts.clone();
    let log_runtime_for_exit = Arc::clone(&log_runtime);

    let (open_urls_tx, mut open_urls_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<String>>();
    let (quake_hotkey_manager, mut quake_hotkey_rx) = GlobalQuakeHotkeyManager::new();
    let quake_hotkey_for_exit = Arc::clone(&quake_hotkey_manager);

    let application = gpui_kit::application()
        .with_assets(assets)
        .with_quit_mode(QuitMode::LastWindowClosed);
    #[cfg(target_os = "macos")]
    let should_start_without_dock_icon = !cli_opts
        .should_show_oobe(config.is_first_run() && !config_store.is_in_recovery())
        && config.window.quake.enabled
        && config.window.quake.hide_dock_icon;
    #[cfg(target_os = "macos")]
    let application = if should_start_without_dock_icon {
        pawsh_app::workbench::window_modes::mark_macos_dock_icon_hidden_initial(true);
        application.with_windowing(gpui_kit::WindowingRequest::Headless)
    } else {
        application
    };
    application.on_open_urls(move |urls| {
        if !urls.is_empty() {
            let _ = open_urls_tx.send(urls);
        }
    });
    application.on_reopen(|cx| {
        handle_app_reopen(cx);
    });
    application.run(move |cx: &mut App| {
        // Initialize gpui-kit layers FIRST (registers component notification handler),
        // then register Pawsh's own system notification click handler so it takes precedence.
        gpui_kit::init(cx);
        pawsh_app::workbench::actions::capture_kit_baseline_keybindings(cx);
        cx.set_app_identity(PAWSH_APP_IDENTIFIER, PAWSH_APP_NAME);
        cx.on_action::<DispatchPluginCommand>(|action, cx| {
            handle_global_plugin_command(action, cx);
        });
        cx.on_system_notification_response(|response, cx| {
            handle_system_notification_response(&response.tag, cx);
        });

        #[cfg(target_os = "macos")]
        let (macos_quake_blur_monitor, mut macos_quake_blur_rx) =
            pawsh_app::workbench::window_modes::MacosQuakeBlurMonitor::start();
        #[cfg(target_os = "macos")]
        let macos_quake_blur_for_quit = Arc::clone(&macos_quake_blur_monitor);

        let log_runtime_for_quit = Arc::clone(&log_runtime);
        cx.on_app_quit(move |_cx| {
            #[cfg(target_os = "macos")]
            macos_quake_blur_for_quit.shutdown();
            updater_for_quit.mark_clean_shutdown_healthy();
            log_runtime_for_quit.log_shutdown_summary();
            async {}
        })
        .detach();

        #[cfg(target_os = "macos")]
        cx.spawn(async move |cx| {
            let _keep_monitor_alive = macos_quake_blur_monitor;
            loop {
                let next = std::future::poll_fn(|wcx| macos_quake_blur_rx.poll_recv(wcx)).await;
                let Some(reason) = next else {
                    break;
                };
                cx.update(|cx| {
                    handle_macos_quake_blur_signal(reason, cx);
                });
            }
        })
        .detach();

        // Handle OS file/folder open URLs (e.g. macOS Dock Recent Documents or folder drag).
        cx.spawn(async move |cx| {
            loop {
                let next = std::future::poll_fn(|wcx| open_urls_rx.poll_recv(wcx)).await;
                let Some(urls) = next else {
                    break;
                };
                cx.update(|cx| {
                    handle_platform_open_urls(&urls, cx);
                });
            }
        })
        .detach();
        pawsh_ui::sync_gpui_kit_theme(
            &pawsh_ui::ResolvedTheme::core_default(),
            Some(MotionPolicy::instant()),
            cx,
        );
        gpui_kit::component::set_locale(pawsh_core::global_i18n().snapshot().locale().code());

        let startup_os_reduce = detect_os_reduce_motion_cached();
        let startup_reduce = config.ui.reduce_motion.unwrap_or(startup_os_reduce);
        cx.set_global(MotionPolicy::instant());
        cx.set_reduce_motion(startup_reduce);

        #[cfg(feature = "external-plugins")]
        let ext_host_for_watch = external_plugin_host.clone();

        let history_cfg = pawsh_core::HistoryServiceConfig::new(
            pawsh_core::history::store::default_history_db_path(shared_config_store.root_dir()),
            config.history.max_entries,
            config.history.to_privacy_policy(),
        );
        let history_service =
            pawsh_core::HistoryService::start(history_cfg, shared_runtime.handle());

        cx.set_global(AppSharedContext {
            revision: 1,
            locale_revision: 1,
            appearance_revision: 1,
            plugin_config_revision: 0,
            config_watch_revision: 0,
            last_config_watch_event: None,
            tab_transfer_revision: 0,
            recent_workspaces_revision: 0,
            #[cfg(feature = "external-plugins")]
            external_plugins_revision: 0,
            shared_motion_policy: None,
            ui_reduce_motion: config.ui.reduce_motion,
            shared_ui_scale: config.ui.resolved_ui_scale(),
            shared_ui_density: config.ui.ui_density,
            titlebar_buttons_revision: 1,
            shared_hidden_titlebar_buttons: config.ui.hidden_titlebar_buttons.clone(),
            panel_docks_revision: 1,
            shared_plugin_panel_docks: config.ui.plugin_panel_docks.clone(),
            shared_system_accent: None,
            shared_system_high_contrast: pawsh_ui::detect_system_high_contrast_cached(),
            shared_plugin_configs: HashMap::new(),
            runtime: shared_runtime,
            workspace_hub,
            log_runtime,
            updater,
            history_service,
            config_store: shared_config_store,
            cli_opts: shared_cli_opts,
            config_watcher: config_watcher_handle,
            ipc_server: ipc_server_handle,
            quake_hotkey_manager: Some(quake_hotkey_manager),
            #[cfg(feature = "external-plugins")]
            external_plugin_host,
            #[cfg(feature = "external-plugins")]
            external_plugin_watcher,
        });

        // Pump OS global Quake hotkey triggers onto GPUI's main loop outside any window borrow.
        cx.spawn(async move |cx| {
            loop {
                let next = std::future::poll_fn(|wcx| quake_hotkey_rx.poll_recv(wcx)).await;
                if next.is_none() {
                    break;
                }
                cx.update(|cx| {
                    handle_global_quake_hotkey(cx);
                });
            }
        })
        .detach();

        // Pump authenticated local IPC commands (`pawsh cli` & single-instance reuse) onto
        // GPUI's main thread so remote-control commands manipulate live windows safely (`P2.2`).
        if let Some(mut ipc_rx) = ipc_cmd_rx {
            cx.spawn(async move |cx| {
                loop {
                    let next = std::future::poll_fn(|wcx| ipc_rx.poll_recv(wcx)).await;
                    let Some((req, reply_tx)) = next else {
                        break;
                    };
                    cx.update(|cx| {
                        handle_ipc_request_async_in_app(req, reply_tx, cx);
                    });
                }
            })
            .detach();
        }

        // Pump debounced external WASM/Lua plugin hot-reload events onto GPUI's main loop (`P3.1`).
        #[cfg(feature = "external-plugins")]
        if let (Some(ext_host), Some(mut ext_rx)) = (ext_host_for_watch, external_watch_rx) {
            cx.spawn(async move |cx| {
                loop {
                    let next = std::future::poll_fn(|wcx| ext_rx.poll_recv(wcx)).await;
                    let Some(events) = next else {
                        break;
                    };
                    let outcomes = ext_host.apply_watch_events(&events);
                    if !outcomes.is_empty() {
                        cx.update(|cx| {
                            cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                                shared.bump_external_plugins_revision();
                            });
                        });
                    }
                }
            })
            .detach();
        }

        // Pump external config hot-reload events onto GPUI's main loop so ALL open windows
        // update live (`P0.7`).
        if let Some(mut watch_rx) = config_watch_rx {
            cx.spawn(async move |cx| {
                loop {
                    let next = std::future::poll_fn(|wcx| watch_rx.poll_recv(wcx)).await;
                    let Some(ev) = next else {
                        break;
                    };
                    cx.update(|cx| {
                        cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                            shared.publish_config_watch_event(ev);
                        });
                    });
                }
            })
            .detach();
        }

        if cli_opts.should_show_oobe(config.is_first_run() && !config_store.is_in_recovery()) {
            tracing::info!("launching first-run OOBE setup wizard");
            let launch = OobeLaunchConfig::from_app_config(&config, ThemeTone::Dark);
            let available_themes = launch.themes.clone();
            let mut pending = Some((config_store, config, plugin_host, ui_extensions, cli_opts));

            let on_finish: OobeFinishCallback = Box::new(move |result, oobe_window, cx| {
                let Some((config_store, mut config, plugin_host, ui_extensions, cli_opts)) =
                    pending.take()
                else {
                    return;
                };

                result.persist_color_overrides(config_store.root_dir(), &available_themes);
                result.apply_to_app_config(&mut config);
                tracing::info!(
                    locale = ?config.ui.locale,
                    theme = %result.active_theme_id,
                    "OOBE setup wizard completed"
                );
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

    // Unregister any OS global Quake hotkey cleanly before process exit.
    quake_hotkey_for_exit.shutdown();

    // Shut down local IPC server and clean up endpoint/token/socket files on exit.
    if let Some(ipc) = ipc_server_for_exit {
        ipc.shutdown();
    }

    // Emit shutdown summary (idempotent) and flush any remaining buffered log records.
    log_runtime_for_exit.log_shutdown_summary();
}

#[cfg(test)]
mod notification_response_tests {
    use super::{NotificationFocusTarget, parse_notification_target};

    #[test]
    fn parses_command_bell_and_test_notification_tags() {
        assert_eq!(
            parse_notification_target("pawsh.cmd:11:22:33:44"),
            Some(NotificationFocusTarget::Session {
                window_u64: 11,
                tab_u64: 22,
                pane_u64: 33,
            })
        );
        assert_eq!(
            parse_notification_target("pawsh.bell:99:100:101"),
            Some(NotificationFocusTarget::Session {
                window_u64: 99,
                tab_u64: 100,
                pane_u64: 101,
            })
        );
        assert_eq!(
            parse_notification_target("pawsh.test"),
            Some(NotificationFocusTarget::ActivateApp)
        );
        assert_eq!(parse_notification_target("pawsh.cmd:11:22"), None);
        assert_eq!(
            parse_notification_target("pawsh.cmd:11:22:33:44:extra"),
            None
        );
        assert_eq!(parse_notification_target("pawsh.cmd:bad:22:33:44"), None);
        assert_eq!(parse_notification_target("other.app:1:2:3"), None);
    }
}
