# Fluent translation catalog `SshTunnelsKey` (`ssh_tunnels.*`) — English (`en`)

# Titles & settings tab
ssh_tunnels-title = SSH Tunnels
ssh_tunnels-settings_tab = SSH Tunnels

# KPIs
ssh_tunnels-kpi-active = Active
ssh_tunnels-kpi-total = Configured
ssh_tunnels-kpi-upload = Upload
ssh_tunnels-kpi-download = Download
ssh_tunnels-kpi-connections = Connections
ssh_tunnels-kpi-conflicts =
    { $count ->
        [one] { $count } port conflict
       *[other] { $count } port conflicts
    }

# Filters
ssh_tunnels-filter-all = All
ssh_tunnels-filter-local = Local -L
ssh_tunnels-filter-remote = Remote -R
ssh_tunnels-filter-dynamic = Dynamic -D
ssh_tunnels-filter-active = Active

# Toolbar & card actions
ssh_tunnels-action-new = New Tunnel
ssh_tunnels-action-import = Import ~/.ssh/config
ssh_tunnels-action-stop_all = Stop All
ssh_tunnels-action-reprobe = Check Ports
ssh_tunnels-action-enable = Enable
ssh_tunnels-action-disable = Disable
ssh_tunnels-action-edit = Edit
ssh_tunnels-action-delete = Delete
ssh_tunnels-action-save = Save Tunnel
ssh_tunnels-action-cancel = Cancel
ssh_tunnels-action-switch_port = Switch to :{ $port }
ssh_tunnels-action-open_page = Open SSH Tunnels Page

# Statuses
ssh_tunnels-status-stopped = Stopped
ssh_tunnels-status-starting = Starting…
ssh_tunnels-status-active = Active
ssh_tunnels-status-active_port = Active :{ $port }
ssh_tunnels-status-reconnecting = Reconnecting…
ssh_tunnels-status-error = Error

# Badges & metadata
ssh_tunnels-badge-live_session = Live Session
ssh_tunnels-badge-standalone = Standalone
ssh_tunnels-badge-auto_start = Auto-start
ssh_tunnels-badge-unassigned_host = No SSH Host
ssh_tunnels-stats-tx = TX
ssh_tunnels-stats-rx = RX
ssh_tunnels-stats-conns = Conns
ssh_tunnels-stats-failed = Failed
ssh_tunnels-conflict-title = Local Port Conflict

# Form fields
ssh_tunnels-form-title_new = New SSH Tunnel
ssh_tunnels-form-title_edit = Edit SSH Tunnel
ssh_tunnels-form-mode = Forwarding Mode
ssh_tunnels-form-name = Tunnel Name
ssh_tunnels-form-name_placeholder = e.g. Prod PostgreSQL
ssh_tunnels-form-host_profile = SSH Host Profile
ssh_tunnels-form-no_hosts = No SSH hosts found. Add one in the SSH sidebar.
ssh_tunnels-form-bind_host = Local Bind Host
ssh_tunnels-form-local_port = Local Port
ssh_tunnels-form-remote_bind_host = Remote Bind Host
ssh_tunnels-form-remote_port = Remote Port (0 = auto)
ssh_tunnels-form-target_host = Target Host
ssh_tunnels-form-target_port = Target Port
ssh_tunnels-form-local_target_host = Local Target Host
ssh_tunnels-form-local_target_port = Local Target Port
ssh_tunnels-form-notes = Notes
ssh_tunnels-form-auto_start = Auto-start when SSH session connects

# Validation & notices
ssh_tunnels-err-name_required = Tunnel name cannot be empty.
ssh_tunnels-err-host_required = Select an SSH host.
ssh_tunnels-err-invalid_local_port = Local port must be between 0 and 65535.
ssh_tunnels-err-invalid_target_host = Target host cannot be empty.
ssh_tunnels-err-invalid_target_port = Target port must be between 1 and 65535.
ssh_tunnels-err-profile_missing = Matching SSH host profile not found.
ssh_tunnels-notice-imported =
    Imported { $count ->
        [one] { $count } tunnel
       *[other] { $count } tunnels
    }.
ssh_tunnels-notice-import_none = No new port forwards found.
ssh_tunnels-notice-port_switched = Switched tunnel port to :{ $port }.
ssh_tunnels-notice-stopped_all = Stopped all tunnels.

# Empty states
ssh_tunnels-empty-title = No SSH Tunnels
ssh_tunnels-empty-filtered = No matching tunnels

# Status bar & settings
ssh_tunnels-status_bar-active = Tunnels: { $count }
ssh_tunnels-status_bar-idle = Tunnels
ssh_tunnels-settings-section_behavior = Tunnel Behavior
ssh_tunnels-settings-auto_start_title = Auto-start Host Tunnels
ssh_tunnels-settings-conflict_title = Port Conflict Detection
ssh_tunnels-settings-conflict_desc = Suggest free ports for -L and -D tunnels
ssh_tunnels-settings-status_bar_title = Show Status Bar Indicator
ssh_tunnels-settings-refresh_title = Stats Refresh Interval
ssh_tunnels-tooltip-close = Close

# Quick DB / Generic Port Forward Templates via SSH Host
ssh_tunnels-quick-section_title = QUICK FORWARD VIA SSH HOST
ssh_tunnels-quick-section_subtitle = Local 127.0.0.1 port forwards
ssh_tunnels-quick-via_ssh_host = Via SSH Host
ssh_tunnels-quick-via_host = via { $host }
ssh_tunnels-quick-ssh_disabled = SSH plugin is disabled — enable SSH in Preferences → Plugins to launch quick forwards.
ssh_tunnels-quick-no_hosts = No saved SSH hosts found — add one in the SSH sidebar.
ssh_tunnels-quick-template-postgres = PostgreSQL
ssh_tunnels-quick-template-mysql = MySQL
ssh_tunnels-quick-template-redis = Redis
ssh_tunnels-quick-template-mongodb = MongoDB
ssh_tunnels-quick-template-custom = Custom Port
ssh_tunnels-quick-customize_target = Customize Target
ssh_tunnels-quick-remote_host = Remote Host
ssh_tunnels-quick-remote_port = Remote Port
ssh_tunnels-quick-launch_custom = Forward Port
ssh_tunnels-quick-copy_endpoint = Copy Endpoint
ssh_tunnels-quick-stop = Stop
ssh_tunnels-quick-active_heading = Active Quick Forwards
ssh_tunnels-quick-toast-ready_title = { $template } Tunnel Ready
ssh_tunnels-quick-toast-ready_body = Copied { $endpoint } to clipboard (via { $host })
ssh_tunnels-quick-toast-copied_title = Endpoint Copied
ssh_tunnels-quick-toast-copied_body = Copied { $endpoint } to clipboard.
ssh_tunnels-quick-toast-error_title = Quick Forward Failed
ssh_tunnels-quick-err-ssh_disabled = SSH plugin is disabled; enable SSH to start quick port forwards.
ssh_tunnels-quick-err-no_host = Select an SSH host first.
ssh_tunnels-quick-err-invalid_target = Enter a valid remote host and port (1–65535).
ssh_tunnels-quick-err-host_not_found = SSH host '{ $host }' was not found.
ssh_tunnels-quick-err-invalid_target_detail = Invalid tunnel target: { $detail }
ssh_tunnels-quick-err-timed_out = SSH tunnel setup timed out after { $secs }s.
ssh_tunnels-quick-err-cancelled = SSH tunnel setup was cancelled.
ssh_tunnels-quick-err-connection_failed = SSH tunnel connection failed: { $detail }
