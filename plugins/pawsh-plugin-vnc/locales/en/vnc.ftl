# Fluent translation catalog `VncKey` (`vnc.*`) — English (`en`)

# Connect modal
vnc-dialog-title = VNC Connection
vnc-dialog-title_edit = Edit VNC Connection
vnc-dialog-sec_endpoint = Server & Security
vnc-dialog-sec_performance = Encoding & Display
vnc-dialog-sec_saved = Saved VNC Hosts
vnc-dialog-no_saved = No saved VNC hosts yet.
vnc-dialog-field_name = Profile Name
vnc-dialog-placeholder_name = Ubuntu Workstation
vnc-dialog-field_host = Hostname / IP *
vnc-dialog-placeholder_host = 192.168.1.10 or desktop.lan
vnc-dialog-field_port = Port / :Display *
vnc-dialog-field_username = Username
vnc-dialog-field_password = Password
vnc-dialog-placeholder_password = Prompt on connect
vnc-dialog-field_via_ssh = Via SSH Host
vnc-dialog-via_ssh_direct = Direct (None)
vnc-dialog-via_ssh_unavailable = SSH plugin is disabled — enable SSH in Preferences → Plugins to tunnel VNC via an SSH host.
vnc-dialog-via_ssh_no_hosts = No saved SSH hosts yet — add one in the SSH sidebar.
vnc-dialog-via_ssh_missing_host = Selected SSH host is no longer saved.
vnc-dialog-via_ssh_clear = Switch to Direct
vnc-dialog-via_ssh_badge = via SSH
vnc-dialog-via_ssh_host = via { $host }
vnc-notice-tunnel_unavailable = SSH plugin is disabled; cannot open VNC tunnel via SSH host.
vnc-notice-tunnel_timed_out = SSH tunnel setup timed out after { $secs }s.
vnc-notice-tunnel_failed = SSH tunnel failed: { $detail }
vnc-dialog-field_security = Security Mode
vnc-dialog-field_tls_policy = TLS Certificate Policy
vnc-dialog-field_allow_insecure_auth = Allow insecure auth
vnc-dialog-hint_allow_insecure_auth = Permit unencrypted VNC password authentication without prompting (not recommended outside trusted networks).
vnc-dialog-warn_allow_insecure_auth = Password will be sent unencrypted if this server does not support TLS.
vnc-dialog-field_encoding = Encoding Preset
vnc-dialog-field_depth = Color Depth
vnc-dialog-field_shared = Shared Session
vnc-dialog-field_view_only = View-Only Mode
vnc-dialog-field_dynamic_resize = Dynamic Remote Resize
vnc-dialog-field_continuous = Continuous Updates
vnc-dialog-btn_save = Save Host
vnc-dialog-btn_update = Save Changes
vnc-dialog-btn_new = New
vnc-dialog-btn_connect = Connect
vnc-dialog-footer_hint = Tab next field · ↵ Connect · Passwords stay memory-only
vnc-dialog-err_host_required = Hostname or IP address is required.
vnc-dialog-err_host_invalid = Hostname must not contain whitespace.
vnc-dialog-err_port_invalid = Port must be between 1 and 65535 (or display 0–99).

# Interactive Auth & TLS TOFU modals
vnc-auth-title = VNC Authentication
vnc-auth-subtitle = { $endpoint } ({ $scheme })
vnc-auth-btn_submit = Authenticate
vnc-auth-scheme_apple_ard = Apple ARD (Diffie-Hellman)
vnc-auth-scheme_mslogon2 = UltraVNC MS-Logon II
vnc-cert-title = Verify VNC TLS Certificate
vnc-cert-mismatch_title = Certificate Changed
vnc-cert-new_desc = First TLS connection to { $endpoint }. Verify the SHA-256 fingerprint:
vnc-cert-mismatch_desc = Certificate from { $endpoint } does not match the previously trusted fingerprint.
vnc-cert-expected_label = Previously Trusted
vnc-cert-received_label = Presented Fingerprint
vnc-cert-btn_trust_save = Trust & Save
vnc-cert-btn_accept_once = Accept Once
vnc-cert-btn_reject = Disconnect

# Cleartext / Unencrypted Authentication Warning Modal
vnc-insecure_auth-title = Password will be sent unencrypted
vnc-insecure_auth-banner = Server { $endpoint } only offered unencrypted authentication ({ $scheme }). Your password and session data can be intercepted on the network.
vnc-insecure_auth-server_label = Server
vnc-insecure_auth-scheme_label = Authentication
vnc-insecure_auth-advice = Enable VeNCrypt TLS (X509Vnc/X509Plain) on the VNC server or tunnel VNC over SSH to protect credentials.
vnc-insecure_auth-keyboard_hint = Tab / ← → switch action · ↵ Confirm · Esc Cancel
vnc-insecure_auth-btn_once = Connect once
vnc-insecure_auth-btn_allow_profile = Connect & allow for this profile
vnc-insecure_auth-err_rejected = Connection aborted: unencrypted authentication ({ $scheme }) was declined.
vnc-insecure_auth-err_timeout = Connection aborted: timed out after { $seconds }s waiting to confirm unencrypted authentication ({ $scheme }).

# Live Session Controls (rendered inside DesktopPaneView live drawer)
vnc-live-sec_protocol = VNC Protocol
vnc-live-encoding = Encoding Order
vnc-live-color_depth = Pixel Depth
vnc-live-tight_jpeg = Tight JPEG Compression
vnc-live-continuous = Continuous Updates
vnc-live-keyboard_mode = Keyboard Input
vnc-live-kb_auto = Auto
vnc-live-kb_keysym = Keysym
vnc-live-cap_continuous = Continuous
vnc-live-cap_resize = Resize
vnc-live-cap_ext_keys = Ext Keys
vnc-cert_policy-tofu = Trust on First Use
vnc-cert_policy-strict = Strict CA
vnc-cert_policy-accept_invalid = Accept Invalid

# Quick-Connect & Sidebar
vnc-sidebar-section_title = VNC Remote Desktop
vnc-sidebar-short_name = VNC
vnc-scale-fit = Fit
vnc-scale-fill = Fill
vnc-clip-both = Both
vnc-clip-send = Send
vnc-clip-recv = Receive
vnc-clip-off = Off
vnc-menu-new_vnc = VNC
vnc-menu-new_vnc_desc = VNC remote desktop session
vnc-qc-badge_vnc = VNC
vnc-qc-badge_vncs = VNC+TLS
vnc-qc-connect_vnc = VNC { $endpoint }

# Global Preferences tab
vnc-settings-tab_label = VNC
vnc-settings-sec_security = Security & Connection
vnc-settings-sec_codec = Encoding & Performance
vnc-settings-sec_display = Display & Input
vnc-settings-sec_certs = Trusted Certificates
vnc-settings-sec_actions = Quick Actions
vnc-settings-no_certs = No trusted certificates.
vnc-settings-compression = Tight Compression Level
vnc-settings-jpeg_quality = Tight JPEG Quality
vnc-settings-target_fps = Target FPS
vnc-settings-fps_unlimited = Unlimited
vnc-settings-scaling = Scaling Mode
vnc-settings-clipboard = Clipboard Sync
vnc-settings-auto_reconnect = Auto Reconnect
vnc-settings-telemetry_hud = Show Performance Overlay
vnc-settings-open_connect = New VNC Connection
vnc-settings-clear_certs = Clear All Trusted Certs
vnc-settings-insecure_warning = Certificate validation is disabled. Connections are vulnerable to interception.
vnc-settings-tab_desc = Saved hosts, TLS defaults, encodings, and display scaling.
vnc-sub-hosts_desc = Manage saved VNC host connections.
vnc-sub-security_desc = Auth security, TLS policy, reconnect, and trusted certs.
vnc-sub-display_desc = Encodings, color depth, frame rate, and clipboard.
vnc-settings-saved_count =
    { $count ->
        [one] { $count } saved host
       *[other] { $count } saved hosts
    }
vnc-settings-certs_count =
    { $count ->
        [one] { $count } trusted cert
       *[other] { $count } trusted certs
    }
