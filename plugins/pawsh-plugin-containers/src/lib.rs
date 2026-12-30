//! Toggleable Docker, Podman, and Kubernetes container discovery, interactive `exec`, and
//! streaming `logs` transport plugin (`"pawsh.containers"`) for Pawsh.
//!
//! Exports both the zero-UI domain plugin ([`ContainersPlugin`]) and GPUI foreground-thread UI
//! plugin ([`ContainersUiPlugin`]) backed by a shared `Arc<RwLock<ContainersSharedState>>` via
//! [`create_plugin`].

pub mod actions;
pub mod argv;
pub(crate) mod cli_env;
pub mod discovery;
pub mod i18n;
pub mod inspect;
pub mod model;
pub mod plugin;
pub mod port_forward;
pub mod port_forward_modal;
pub mod quick_connect;
pub mod settings_tab;
pub mod sidebar;
pub mod stats;
pub mod transport;
pub mod ui_plugin;

pub use actions::{
    ACTION_TIMEOUT, ActionFeedback, ActionResult, ContainerAction, FeedbackTone, ManagedTarget,
    REMOTE_ACTION_TIMEOUT, RemoveConfirmState, build_lifecycle_command,
    build_remote_lifecycle_command, execute_lifecycle_action, parse_remote_action_output,
};
pub use argv::{
    ContainerCommandSpec, build_container_command, build_remote_shell_command, remote_binary_name,
    shell_quote_posix, validate_identifier, validate_shell_path, validate_user_spec,
};
pub use discovery::{
    DiscoverySnapshot, ParsedRemoteOciProbe, build_remote_kube_contexts_command,
    build_remote_kube_pods_command, build_remote_oci_probe_command,
    build_remote_oci_probe_command_all, detect_binary_on_path, discover_all, discover_remote_all,
    parse_containers_json, parse_kubectl_config_json, parse_kubectl_contexts,
    parse_kubectl_pods_json, parse_remote_kube_contexts_probe, parse_remote_kube_pods_probe,
    parse_remote_oci_probe,
};
pub use i18n::{ContainersCmdKey, ContainersKey, localize, localize_fmt};
pub use inspect::{
    INSPECT_TIMEOUT, InspectDocument, InspectModalState, InspectSummary, MAX_INSPECT_OUTPUT_BYTES,
    build_inspect_command, build_remote_inspect_command, fetch_inspect, filter_inspect_lines,
    parse_inspect_output, parse_remote_inspect_output,
};
pub use model::{
    ContainerInfo, ContainerRuntime, ContainerSessionMode, ContainerState, ContainerTargetSpec,
    ContainersPluginConfig, DEFAULT_LOG_TAIL_LINES, DiscoverySource, KubeContainerStatus,
    KubeContext, KubePodInfo, KubePodPhase, RemoteKubeSelection, RemoteSessionRef,
    parse_container_uri,
};
pub use plugin::{
    ContainersPlugin, ContainersSharedState, DiscoveryRefreshMode, RemoteSessionCandidate,
    containers_capabilities, resolve_remote_runner, spawn_background_discovery,
    spawn_background_discovery_for_source, spawn_background_discovery_for_source_with_mode,
    spawn_background_discovery_with_mode,
};
pub use port_forward::{
    PORT_FORWARD_STARTUP_TIMEOUT, PortForwardEntry, PortForwardField, PortForwardManager,
    PortForwardModalState, PortForwardRequest, PortForwardState, PublishedPort,
    build_kubectl_port_forward_command, open_url_in_browser, parse_port_forward_ready_line,
    parse_published_port, parse_published_ports, validate_bind_address, validate_browser_url,
};
pub use quick_connect::ContainersQuickConnectProvider;
pub use stats::{
    ContainerStatsSample, MAX_STATS_OUTPUT_BYTES, STATS_POLL_INTERVAL, STATS_TIMEOUT,
    StatsModalState, StatsPollDirective, build_remote_stats_command, build_stats_command,
    fetch_stats_once, fetch_stats_once_cancellable, next_stats_poll_directive,
    parse_kubectl_top_pod, parse_oci_stats_json, parse_remote_stats_output,
};
pub use transport::{ContainerPtyTransport, ContainerTransportProvider};
pub use ui_plugin::{
    ContainersRuntimeFilter, ContainersUiMsg, ContainersUiPlugin, ContainersUiState,
};

use parking_lot::RwLock;
use pawsh_plugin_api::PawshPlugin;
use pawsh_ui::UiPlugin;
use std::sync::Arc;

/// Stable plugin identifier registered with `PluginHost` and `UiExtensionRegistry`.
pub const PLUGIN_ID: &str = "pawsh.containers";

/// Transport scheme registered for Docker containers (`docker://`).
pub const SCHEME_DOCKER: &str = "docker";

/// Transport scheme registered for Podman containers (`podman://`).
pub const SCHEME_PODMAN: &str = "podman";

/// Transport scheme registered for nerdctl containers (`nerdctl://`).
pub const SCHEME_NERDCTL: &str = "nerdctl";

/// Transport scheme registered for Kubernetes pods (`k8s://`).
pub const SCHEME_K8S: &str = "k8s";

/// Preferences drawer tab slug contributed by `"pawsh.containers"`.
pub const TAB_CONTAINERS: &str = "containers";

/// Overlay ID for the fail-safe Remove Container / Delete Pod confirmation modal.
pub const OVERLAY_REMOVE_CONFIRM: &str = "pawsh.containers.remove_confirm";

/// Overlay ID for the searchable Inspect JSON modal.
pub const OVERLAY_INSPECT: &str = "pawsh.containers.inspect";

/// Overlay ID for the live resource stats modal.
pub const OVERLAY_STATS: &str = "pawsh.containers.stats";

/// Overlay ID for the Published Ports / Kubernetes Port Forward modal.
pub const OVERLAY_PORT_FORWARD: &str = "pawsh.containers.port_forward";

/// Command ID toggling the Containers sidebar (`Cmd+Alt+D` / `Ctrl+Alt+D`).
pub const CMD_TOGGLE_SIDEBAR: &str = "pawsh.containers.toggle_sidebar";

/// Command ID triggering an immediate container & Kubernetes pod refresh.
pub const CMD_REFRESH: &str = "pawsh.containers.refresh";

/// Creates the paired boxed domain ([`PawshPlugin`]) and UI ([`UiPlugin`]) plugins for
/// `"pawsh.containers"` sharing a single thread-safe [`ContainersSharedState`].
///
/// Performs zero disk, subprocess, or network I/O at construction time; discovery runs lazily
/// in the background only after [`PawshPlugin::activate`].
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let (domain, ui) = create_plugin_pair();
    (Box::new(domain), Box::new(ui))
}

/// Creates the concrete paired `(`[`ContainersPlugin`]`, `[`ContainersUiPlugin`]`)`.
pub fn create_plugin_pair() -> (ContainersPlugin, ContainersUiPlugin) {
    let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
    create_plugin_with_state(shared)
}

/// Creates the concrete paired plugins backed by an explicit shared state (useful for tests).
pub fn create_plugin_with_state(
    shared: Arc<RwLock<ContainersSharedState>>,
) -> (ContainersPlugin, ContainersUiPlugin) {
    (
        ContainersPlugin::new(Arc::clone(&shared)),
        ContainersUiPlugin::new(shared),
    )
}
