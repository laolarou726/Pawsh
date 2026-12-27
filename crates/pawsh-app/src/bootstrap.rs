//! Plugin, external runtime, and local IPC bootstrap composition root.
//!
//! Core `pawsh-app` has zero compile-time coupling to any plugin crate or external plugin
//! runtime when built with `--no-default-features`. Each of the 32 built-in workspace plugins
//! and the optional sandboxed WASM/Lua external plugin runtime is wired behind its own Cargo
//! feature flag so plugins can be excluded at compile time OR toggled live at runtime via
//! Preferences -> Plugins or `--no-plugins`.

use crate::ipc::{IpcRequest, IpcResponse, IpcServer, IpcServerHandle};
use pawsh_plugin_api::PawshPlugin;
use pawsh_ui::UiPlugin;
use std::path::Path;
use std::sync::Arc;
use tokio::runtime::Handle as TokioHandle;
use tokio::sync::{mpsc, oneshot};

/// Paired domain + GPUI UI plugin lists returned by [`create_builtin_plugins`].
pub type BuiltinPluginBundle = (Vec<Box<dyn PawshPlugin>>, Vec<Box<dyn UiPlugin>>);

/// Pending authenticated IPC RPC dispatched from the background Tokio [`IpcServer`] onto the
/// GPUI main application thread.
pub type PendingIpcCommand = (IpcRequest, oneshot::Sender<IpcResponse>);

/// Instantiates all compiled-in optional plugins paired with their GPUI [`UiPlugin`] delegates.
///
/// Construction performs **zero** disk, network, or OS backdrop I/O; plugins load external
/// resources lazily only inside `activate()` / `on_activate()` when enabled.
pub fn create_builtin_plugins(config_root: &Path) -> BuiltinPluginBundle {
    #[allow(
        unused_mut,
        reason = "vectors are populated only when plugin features are enabled"
    )]
    let mut domain: Vec<Box<dyn PawshPlugin>> = Vec::new();
    #[allow(
        unused_mut,
        reason = "vectors are populated only when plugin features are enabled"
    )]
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

    #[cfg(feature = "plugin-runbooks")]
    {
        let (p, u) = pawsh_plugin_runbooks::create_plugin(config_root);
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

    #[cfg(feature = "plugin-mux")]
    {
        let (p, u) = pawsh_plugin_mux::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-quick-launch")]
    {
        let (p, u) = pawsh_plugin_quick_launch::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-history")]
    {
        let (p, u) = pawsh_plugin_history::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-vnc")]
    {
        let (p, u) = pawsh_plugin_vnc::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    #[cfg(feature = "plugin-rdp")]
    {
        let (p, u) = pawsh_plugin_rdp::create_plugin();
        domain.push(p);
        ui.push(u);
    }

    (domain, ui)
}

/// Starts the authenticated local IPC server (`P2.2`) for `config_root`, returning its lifecycle
/// handle and an unbounded channel of authenticated RPC requests to service on GPUI's main loop.
pub fn start_app_ipc_server(
    runtime: &TokioHandle,
    config_root: &Path,
) -> std::io::Result<(IpcServerHandle, mpsc::UnboundedReceiver<PendingIpcCommand>)> {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<PendingIpcCommand>();
    let handler = Arc::new(move |req: IpcRequest| {
        let tx = cmd_tx.clone();
        async move {
            let (reply_tx, reply_rx) = oneshot::channel();
            if tx.send((req, reply_tx)).is_err() {
                return IpcResponse::err(crate::ipc::IpcError::unavailable(
                    "Pawsh UI loop is shutting down",
                ));
            }
            match reply_rx.await {
                Ok(resp) => resp,
                Err(_) => IpcResponse::err(crate::ipc::IpcError::internal(
                    "Pawsh UI loop dropped IPC response channel",
                )),
            }
        }
    });

    let handle = IpcServer::start_for_config_dir(runtime, config_root, handler)?;
    Ok((handle, cmd_rx))
}

/// Creates a process-wide [`pawsh_plugin_runtime::ExternalPluginHost`] scanning
/// `<config_root>/plugins/external/` (zero overhead when the directory is empty or absent).
#[cfg(feature = "external-plugins")]
pub fn create_external_plugin_host(config_root: &Path) -> pawsh_plugin_runtime::ExternalPluginHost {
    pawsh_plugin_runtime::ExternalPluginHost::for_config_dir(config_root)
}

/// Registers `ext_host`'s [`PawshPlugin`] bridge (`"pawsh.external_runtime"`) into `plugin_host`.
#[cfg(feature = "external-plugins")]
pub fn register_external_plugin_host(
    plugin_host: &mut pawsh_plugin_api::PluginHost,
    ext_host: &pawsh_plugin_runtime::ExternalPluginHost,
) -> Result<pawsh_core::PluginId, pawsh_plugin_api::PluginError> {
    plugin_host.register(ext_host.as_pawsh_plugin())
}

/// Starts the pure-std debounced hot-reload watcher for `<config_root>/plugins/external/`,
/// pushing reload event batches directly into a Tokio unbounded channel from the watcher callback
/// (zero extra bridge OS thread).
#[cfg(feature = "external-plugins")]
pub fn start_external_plugin_watcher(
    ext_host: &pawsh_plugin_runtime::ExternalPluginHost,
) -> std::io::Result<(
    pawsh_plugin_runtime::ExternalPluginWatcherHandle,
    mpsc::UnboundedReceiver<Vec<pawsh_plugin_runtime::ExternalReloadEvent>>,
)> {
    let (tokio_tx, tokio_rx) = mpsc::unbounded_channel();
    let handle = ext_host.start_hot_reload_watcher_with_callback(
        pawsh_plugin_runtime::ExternalWatchOptions::default(),
        move |events| tokio_tx.send(events).is_ok(),
    )?;
    Ok((handle, tokio_rx))
}
