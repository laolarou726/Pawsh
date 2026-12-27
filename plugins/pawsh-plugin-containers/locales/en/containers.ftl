# Fluent translation catalog `ContainersKey` (`containers.*`) — English (`en`)

# Sidebar header & filters
containers-sidebar-title = Containers
containers-sidebar-search_placeholder = Filter containers & pods…
containers-sidebar-filter_all = All
containers-sidebar-filter_docker = Docker
containers-sidebar-filter_podman = Podman
containers-sidebar-filter_nerdctl = nerdctl
containers-sidebar-filter_k8s = Kubernetes
containers-sidebar-refreshing = Refreshing…
containers-sidebar-section_docker = Docker
containers-sidebar-section_podman = Podman
containers-sidebar-section_nerdctl = nerdctl
containers-sidebar-section_k8s = Kubernetes
containers-sidebar-compose_group = Compose: { $project }
containers-sidebar-ungrouped = Standalone
containers-sidebar-kube_context = Context
containers-sidebar-kube_namespace = Namespace
containers-sidebar-all_namespaces = All Namespaces
containers-sidebar-default_namespace = Default
containers-sidebar-action_exec = Exec
containers-sidebar-action_logs = Logs
containers-sidebar-containers_count =
    { $count ->
        [one] { $count } container
       *[other] { $count } containers
    }
containers-sidebar-not_installed = { $cli } not found
containers-sidebar-daemon_offline = { $cli }: { $error }
containers-sidebar-no_containers = No containers found
containers-sidebar-no_contexts = No kubeconfig contexts found
containers-sidebar-no_pods = No pods found in this namespace
containers-sidebar-no_matches = No containers or pods match "{ $query }"
containers-sidebar-empty_title = No container runtimes detected
containers-sidebar-empty_desc = Install Docker, Podman, or kubectl.
containers-sidebar-source_local = Local
containers-sidebar-source_auto = Auto
containers-sidebar-remote_banner = Remote: { $host }
containers-sidebar-remote_not_installed = { $cli } not found on remote host
containers-sidebar-remote_empty_title = No container runtimes on remote host
containers-sidebar-remote_empty_desc = No Docker, Podman, or kubectl found on { $host }.

# States
containers-state-running = Running
containers-state-paused = Paused
containers-state-restarting = Restarting
containers-state-created = Created
containers-state-exited = Exited
containers-state-dead = Dead
containers-state-pending = Pending
containers-state-succeeded = Succeeded
containers-state-failed = Failed
containers-state-unknown = Unknown

# Tooltips
containers-tooltip-toggle_sidebar = Toggle Containers Sidebar
containers-tooltip-refresh = Refresh Containers & Pods
containers-tooltip-close = Close
containers-tooltip-clear = Clear
containers-tooltip-exec_shell = Open Shell
containers-tooltip-switch_exec_shell = Switch to open shell
containers-tooltip-stream_logs = View Logs
containers-tooltip-switch_logs = Switch to open logs
containers-tooltip-exec_split = Open shell in split pane

# Settings tab
containers-settings-tab_label = Containers
containers-settings-sec_runtimes = DETECTED RUNTIMES
containers-settings-sec_exec = INTERACTIVE EXEC & LOGS
containers-settings-sec_discovery = DISCOVERY & FILTERING
containers-settings-badge_available = Detected
containers-settings-badge_missing = Not Found
containers-settings-badge_error = Offline
containers-settings-refresh_now = Refresh Now
containers-settings-default_shell_title = Default Shell
containers-settings-log_tail_title = Log Tail Lines
containers-settings-log_timestamps_title = Show Log Timestamps
containers-settings-auto_refresh_title = Auto-Refresh Interval
containers-settings-auto_refresh_off = Manual
containers-settings-show_stopped_title = Show Stopped Containers
containers-settings-all_namespaces_title = Show All Kubernetes Namespaces
containers-settings-remote_discovery_title = Remote SSH Container Discovery
containers-settings-follow_remote_title = Follow Active Remote Session
containers-menu-open_containers = Container / Kubernetes
containers-menu-open_containers_desc = Shell or logs for Docker, Podman & K8s

# Lifecycle, inspect, stats & port-forward actions
containers-action-start = Start
containers-action-stop = Stop
containers-action-restart = Restart
containers-action-remove = Remove
containers-action-delete_pod = Delete Pod
containers-action-inspect = Inspect
containers-action-stats = Stats
containers-action-ports = Ports
containers-action-port_forward = Port Forward
containers-action-open_browser = Open in Browser
containers-action-copy_url = Copy URL
containers-action-copy_address = Copy Address
containers-action-copy_json = Copy JSON
containers-action-start_forward = Start Forward
containers-action-stop_forward = Stop Forward
containers-action-working = Working…

# Action & operation feedback banners
containers-feedback-started = Started { $name }
containers-feedback-stopped = Stopped { $name }
containers-feedback-restarted = Restarted { $name }
containers-feedback-removed = Removed { $name }
containers-feedback-deleted_pod = Deleted pod { $name }
containers-feedback-action_failed = { $action } { $name } failed: { $error }
containers-feedback-copied = Copied { $value }
containers-feedback-copied_inspect_json = Copied inspect JSON
containers-feedback-browser_failed = Failed to open browser: { $error }
containers-feedback-forward_started = Forwarding 127.0.0.1:{ $local } -> { $remote }
containers-feedback-forward_stopped = Stopped port-forward for { $pod }
containers-feedback-forward_stopped_all =
    { $count ->
        [one] Stopped { $count } port-forward
       *[other] Stopped { $count } port-forwards
    }
containers-feedback-forward_failed = Port-forward failed: { $error }

# Remove confirmation modal
containers-remove_modal-title_container = Remove Container
containers-remove_modal-title_pod = Delete Kubernetes Pod
containers-remove_modal-warn_container = Remove container "{ $name }"? This action cannot be undone.
containers-remove_modal-warn_pod = Delete pod "{ $name }" in namespace "{ $namespace }"? Managing controllers may recreate it.
containers-remove_modal-force_label = Force remove (kill if running)
containers-remove_modal-force_pod_label = Force delete immediately (grace-period=0)
containers-remove_modal-target_label = Target
containers-remove_modal-runtime_label = Runtime
containers-remove_modal-scope_label = Host
containers-remove_modal-state_label = State

# Inspect modal
containers-inspect_modal-title = Inspect · { $name }
containers-inspect_modal-search_placeholder = Filter JSON keys or values…
containers-inspect_modal-loading = Loading inspect metadata…
containers-inspect_modal-truncated_banner = Output exceeded the { $mb } MiB safety cap and was truncated.
containers-inspect_modal-lines_count = { $matched } / { $total } lines
containers-inspect_modal-render_capped = Showing first { $shown } of { $total } matching lines. Refine search or copy full JSON.
containers-inspect_modal-no_matches = No lines match the current filter
containers-inspect_modal-meta_image = Image
containers-inspect_modal-meta_status = Status
containers-inspect_modal-meta_ip = IP
containers-inspect_modal-meta_created = Created
containers-inspect_modal-meta_restarts = Restarts
containers-inspect_modal-meta_env_mounts = { $env } env · { $mounts } mounts

# Live stats modal
containers-stats_modal-title = Live Stats · { $name }
containers-stats_modal-live_badge = Live · 2s
containers-stats_modal-loading = Collecting resource metrics…
containers-stats_modal-cpu_label = CPU
containers-stats_modal-memory_label = Memory
containers-stats_modal-net_io_label = Network I/O
containers-stats_modal-block_io_label = Block I/O
containers-stats_modal-pids_label = PIDs
containers-stats_modal-kube_hint = Metrics via kubectl top pod (requires cluster metrics-server).
containers-stats_modal-polling_stopped_hint = Polling stops automatically when this dialog closes.

# Published ports & kubectl port-forward modal
containers-ports_modal-title = Ports · { $name }
containers-port_forward-title = Port Forward · { $name }
containers-ports_modal-empty = No published host ports on this container.
containers-ports_modal-published_header = PUBLISHED PORTS
containers-port_forward-active_header = ACTIVE PORT FORWARDS
containers-port_forward-new_header = NEW KUBECTL PORT-FORWARD
containers-port_forward-local_port = Local Port
containers-port_forward-remote_port = Pod Port
containers-port_forward-local_placeholder = 8080 (0 = auto)
containers-port_forward-remote_placeholder = 80
containers-port_forward-state_starting = Starting…
containers-port_forward-state_active = Forwarding
containers-port_forward-state_failed = Failed
containers-port_forward-state_stopped = Stopped
containers-port_forward-no_active = No active port-forward tunnels for this pod.
containers-port_forward-remote_unsupported = Managed kubectl port-forward binds local loopback ports and is only available for Local kubeconfig sessions.
containers-port_forward-invalid_remote_port = Enter a valid pod port (1–65535).
containers-port_forward-invalid_local_port = Enter a valid local port (0–65535).
containers-port_forward-startup_timeout = Port-forward timed out after { $secs }s waiting to become ready
containers-port_forward-startup_timeout_detail = Port-forward timed out after { $secs }s: { $detail }
containers-port_forward-err_kubectl_missing = '{ $binary }' was not found on PATH; install kubectl or configure its path in Preferences -> Containers
containers-url-err_empty = URL must not be empty
containers-url-err_scheme = Only http:// and https:// URLs can be opened in browser
containers-url-err_invalid_chars = URL contains invalid control, whitespace, quote, or path characters
containers-url-err_invalid_authority = URL must include a valid host
containers-error-binary_missing = '{ $binary }' was not found on PATH; install it or configure its path in Preferences -> Containers
containers-error-command_timeout = '{ $command }' timed out after { $secs }s
containers-error-remote_runner_unavailable = Remote SSH command runner is unavailable; enable the SSH plugin
containers-error-remote_session_disconnected = Remote SSH session is not connected
containers-error-pod_lifecycle_unsupported = { $action } is not supported for Kubernetes pods; only Delete Pod is available
containers-sidebar-active_forwards_title = Active Port Forwards
containers-sidebar-stop_all_forwards = Stop All
