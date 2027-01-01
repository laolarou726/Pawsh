# Fluent translation catalog `MoshKey` (`mosh.*`) — English (`en`)

# Predict modes
mosh-predict-adaptive = Adaptive
mosh-predict-always = Always
mosh-predict-never = Never
mosh-predict-experimental = Experimental

# Roaming states
mosh-roaming-connected = Connected
mosh-roaming-roaming = Roaming
mosh-roaming-reconnecting = Reconnecting
mosh-roaming-disconnected = Disconnected
mosh-roaming-unavailable = Unavailable

# Errors & installation guidance
mosh-error-not_installed = Mosh CLI not found. Install mosh locally or enable WSL fallback on Windows.
mosh-error-host_required = Hostname or IP address is required.
mosh-error-host_invalid = Hostname must not contain whitespace or start with '-'.
mosh-error-ssh_port_range = SSH port must be between 1 and 65535.
mosh-error-udp_range_invalid = UDP port range must be N or START:END (e.g. 60000:61000).

# Modal
mosh-modal-title = Mosh Connection
mosh-modal-env_native = Found: { $path }
mosh-modal-env_wsl = WSL ready: { $path }
mosh-modal-env_missing = mosh not found on this system.
mosh-modal-section_saved = Saved Mosh Profiles
mosh-modal-no_saved = No saved Mosh profiles yet.
mosh-modal-section_editor_new = Quick Connect / New Profile
mosh-modal-section_editor_edit = Edit Mosh Profile
mosh-modal-field_name = Profile Name
mosh-modal-placeholder_name = prod-roam-01
mosh-modal-field_host = Hostname / IP *
mosh-modal-placeholder_host = 10.0.1.42 or host.example.com
mosh-modal-field_username = Username
mosh-modal-placeholder_username = ubuntu
mosh-modal-field_ssh_port = SSH Port
mosh-modal-field_udp_range = UDP Port Range
mosh-modal-field_server_path = Remote mosh-server Path
mosh-modal-placeholder_server_path = /usr/local/bin/mosh-server
mosh-modal-field_predict = Predictive Echo Mode
mosh-modal-field_identity = SSH Identity File
mosh-modal-placeholder_identity = ~/.ssh/id_ed25519
mosh-modal-field_proxy_jump = ProxyJump
mosh-modal-placeholder_proxy_jump = bastion.corp
mosh-modal-field_use_wsl = Launch via Windows WSL
mosh-modal-field_wsl_distro = WSL Distribution
mosh-modal-placeholder_wsl_distro = Ubuntu
mosh-modal-btn_connect = Connect
mosh-modal-btn_save_connect = Save & Connect
mosh-modal-btn_save = Save Profile
mosh-modal-btn_new = New
mosh-modal-btn_cancel = Cancel
mosh-modal-tooltip_edit = Edit Profile
mosh-modal-tooltip_delete = Delete Profile
mosh-modal-tooltip_favorite = Toggle Favorite
mosh-modal-tooltip_close = Close
mosh-modal-footer_hint = Tab next field · ↵ Connect

# Status bar
mosh-status-badge_rtt = Mosh · { $state } · { $rtt }ms
mosh-status-badge_no_rtt = Mosh · { $state }
mosh-status-pending = { $count } pending

# Settings tab
mosh-settings-tab_label = Mosh
mosh-settings-sec_environment = Environment
mosh-settings-sec_defaults = Defaults
mosh-settings-badge_native = Native Ready
mosh-settings-badge_wsl = WSL Fallback
mosh-settings-badge_missing = Not Installed
mosh-settings-refresh_env = Re-detect
mosh-settings-open_connect = New Mosh Connection
mosh-settings-default_predict_title = Predictive Echo
mosh-settings-wsl_fallback_title = Enable Windows WSL Fallback
mosh-settings-wsl_fallback_desc = Use WSL when native mosh is unavailable on Windows.
mosh-settings-adaptive_ms_title = Adaptive Prediction Threshold
mosh-settings-adaptive_ms_desc = Minimum RTT to enable adaptive echo
mosh-settings-underline_ms_title = Underline Latency Threshold
mosh-settings-underline_ms_desc = RTT threshold to underline unconfirmed input
mosh-settings-saved_count =
    { $count ->
        [one] { $count } saved Mosh profile
       *[other] { $count } saved Mosh profiles
    }
mosh-sidebar-section_title = Mosh Hosts
mosh-sidebar-short_name = Mosh
mosh-menu-new_mosh = Mosh Connection
mosh-menu-new_mosh_desc = UDP roaming shell with predictive echo
