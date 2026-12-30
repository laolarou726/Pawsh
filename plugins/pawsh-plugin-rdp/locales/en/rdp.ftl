# Fluent translation catalog `RdpKey` (`rdp.*`) — English (`en`)

# --- Sidebar & Quick Connect ---
rdp-sidebar-section_title = RDP
rdp-sidebar-short_name = RDP
rdp-menu-new_rdp = RDP
rdp-menu-new_rdp_desc = Windows remote desktop session
rdp-qc-badge_rdp = RDP
rdp-qc-connect_rdp = RDP { $endpoint }

# --- Connect / Profile Modal ---
rdp-dialog-title = RDP Connection
rdp-dialog-title_edit = Edit RDP Connection
rdp-dialog-sec_target = TARGET & CREDENTIALS
rdp-dialog-sec_security = SECURITY
rdp-dialog-sec_display = DISPLAY & SCALING
rdp-dialog-sec_perf = PERFORMANCE
rdp-dialog-sec_input = INPUT & REDIRECTION
rdp-dialog-sec_drive = DRIVE REDIRECTION
rdp-dialog-sec_gateway = RD GATEWAY
rdp-dialog-sec_saved = SAVED RDP PROFILES
rdp-dialog-no_saved = No saved RDP profiles yet.
rdp-dialog-field_name = Profile Name
rdp-dialog-placeholder_name = Prod Windows Server
rdp-dialog-field_via_ssh = Via SSH Host
rdp-dialog-via_ssh_direct = Direct (None)
rdp-dialog-via_ssh_unavailable = SSH plugin is disabled — enable SSH in Preferences → Plugins to tunnel RDP via an SSH host.
rdp-dialog-via_ssh_no_hosts = No saved SSH hosts yet — add one in the SSH sidebar.
rdp-dialog-via_ssh_missing_host = Selected SSH host is no longer saved.
rdp-dialog-via_ssh_clear = Switch to Direct
rdp-dialog-via_ssh_badge = via SSH
rdp-notice-tunnel_unavailable = SSH plugin is disabled; cannot open RDP tunnel via SSH host.
rdp-notice-tunnel_timed_out = SSH tunnel setup timed out after { $secs }s.
rdp-notice-tunnel_failed = SSH tunnel failed: { $detail }
rdp-notice-drive_redirect_skipped = RDP drive redirection skipped: { $detail }
rdp-notice-gateway_keychain_load_failed = Failed to load RD Gateway password from OS Keychain: { $detail }
rdp-notice-gateway_keychain_save_failed = Failed to save RD Gateway password to OS Keychain: { $detail }
rdp-dialog-field_host = Hostname / IP *
rdp-dialog-placeholder_host = 10.0.0.10 or win-srv.corp.local
rdp-dialog-field_port = Port *
rdp-dialog-field_username = Username
rdp-dialog-placeholder_username = Administrator
rdp-dialog-field_domain = Domain
rdp-dialog-placeholder_domain = CORP
rdp-dialog-field_password = Password
rdp-dialog-placeholder_password = Prompt on connect
rdp-dialog-field_security = Security Protocol
rdp-dialog-field_cert_policy = TLS Certificate Policy
rdp-dialog-warn_accept_invalid = Certificate validation is disabled. Connections are vulnerable to interception.
rdp-dialog-warn_standard_rdp = Legacy RDP (RC4) lacks TLS and NLA encryption.
rdp-dialog-field_resolution = Resolution Mode
rdp-dialog-field_monitor_layout = Monitor Layout
rdp-dialog-field_width = Width (px)
rdp-dialog-field_height = Height (px)
rdp-dialog-field_dpi_scale = DPI Scale
rdp-dialog-field_color_depth = Color Depth
rdp-dialog-field_network_preset = Network Preset
rdp-dialog-field_graphics = Graphics
rdp-dialog-field_compression = Compression
rdp-dialog-field_target_fps = Target FPS
rdp-dialog-field_clipboard = Clipboard Sync
rdp-dialog-field_audio = Audio Mode
rdp-dialog-field_keyboard = Keyboard Input
rdp-dialog-toggle_view_only = View-Only Mode
rdp-dialog-toggle_drive_enabled = Share Local Folder
rdp-dialog-field_drive_path = Local Folder Path
rdp-dialog-placeholder_drive_path = /Users/you/Shared or C:\Shared
rdp-dialog-field_drive_share_name = Share Name
rdp-dialog-toggle_drive_read_only = Read-Only (Block Remote Writes)
rdp-dialog-drive_sandbox_note = Sandboxed to this folder only; symlinks escaping outside are always blocked.
rdp-dialog-toggle_gateway_enabled = Connect via RD Gateway
rdp-dialog-field_gateway_host = Gateway Host *
rdp-dialog-placeholder_gateway_host = rdg.corp.example.com
rdp-dialog-field_gateway_port = Gateway Port
rdp-dialog-field_gateway_username = Gateway Username
rdp-dialog-field_gateway_domain = Gateway Domain
rdp-dialog-field_gateway_password = Gateway Password (OS Keychain)
rdp-dialog-placeholder_gateway_password = Stored securely in OS Keychain
rdp-dialog-toggle_gateway_same_creds = Reuse RDP Credentials for Gateway
rdp-dialog-toggle_gateway_bypass_local = Bypass Gateway for Local Addresses
rdp-dialog-gateway_keychain_hint = Gateway password is stored strictly in your OS Keychain, never in config.toml.
rdp-dialog-gateway_badge = RDG
rdp-dialog-toggle_bitmap_cache = Bitmap Caching
rdp-dialog-toggle_font_smoothing = Font Smoothing
rdp-dialog-toggle_wallpaper = Desktop Wallpaper
rdp-dialog-toggle_full_window_drag = Full-Window Drag
rdp-dialog-toggle_menu_anim = Menu & Window Animations
rdp-dialog-toggle_themes = Visual Themes
rdp-dialog-toggle_composition = Desktop Composition
rdp-dialog-btn_save = Save Profile
rdp-dialog-btn_update = Save Changes
rdp-dialog-btn_new = New
rdp-dialog-btn_connect = Connect
rdp-dialog-footer_hint = Tab next field · ↵ Connect · Esc Close

# --- Validation Errors ---
rdp-err-host_required = Hostname or IP address is required.
rdp-err-host_invalid = Hostname must not contain whitespace or control characters.
rdp-err-port_invalid = Port must be between 1 and 65535.
rdp-err-dimensions_invalid = Custom resolution must be between 200×200 and 8192×4320.
rdp-err-drive_path_required = Shared folder path is required when drive redirection is enabled.
rdp-err-gateway_host_required = RD Gateway hostname is required when gateway is enabled.
rdp-err-gateway_port_invalid = RD Gateway port must be between 1 and 65535.
rdp-err-monitor_layout_invalid = Invalid multi-monitor layout configuration.

# --- Enum Labels ---
rdp-sec-auto = Auto (NLA / TLS)
rdp-sec-nla = NLA (CredSSP)
rdp-sec-tls = TLS
rdp-sec-standard = Legacy RDP
rdp-clip-both = Both
rdp-clip-send = Send
rdp-clip-recv = Receive
rdp-clip-off = Off
rdp-cert-tofu = TOFU
rdp-cert-strict = Strict CA
rdp-cert-accept_invalid = Accept Invalid
rdp-res-dynamic = Auto Resize
rdp-res-custom = Custom
rdp-preset-auto = Auto
rdp-preset-lan = LAN
rdp-preset-broadband = Broadband
rdp-preset-low_bandwidth = Low Bandwidth
rdp-preset-custom = Custom
rdp-gfx-auto_egfx = Auto (EGFX)
rdp-gfx-fastpath_rfx = FastPath RemoteFX
rdp-gfx-fastpath_legacy = FastPath RLE / Bitmap
rdp-audio-disabled = Disabled
rdp-audio-play_local = Play Locally
rdp-audio-play_on_server = Play on Server
rdp-monitor-single = Single
rdp-monitor-dual_horizontal = Dual Side-by-Side
rdp-monitor-dual_vertical = Dual Stacked
rdp-monitor-custom = Custom
rdp-kb-auto = Auto
rdp-kb-scancode = Scancode
rdp-kb-unicode = Unicode
rdp-reconnect-auto = Auto
rdp-reconnect-manual = Manual
rdp-reconnect-off = Off

# --- Interactive Prompts (Credentials & TLS TOFU) ---
rdp-prompt-cred_title = RDP Authentication
rdp-prompt-cred_subtitle = Sign in to { $endpoint }
rdp-prompt-tls_title = Verify RDP Server Certificate
rdp-prompt-tls_mismatch_title = Server Certificate Changed
rdp-prompt-tls_first_seen = First connection to { $endpoint }. Certificate is not signed by a trusted CA.
rdp-prompt-tls_mismatch_warning = Certificate from { $endpoint } does not match the previously trusted fingerprint.
rdp-prompt-tls_fingerprint = SHA-256 Fingerprint
rdp-prompt-tls_expected_fingerprint = Previously Trusted
rdp-prompt-tls_reason = Validation Detail
rdp-prompt-btn_trust_once = Trust Once
rdp-prompt-btn_trust_save = Trust & Save
rdp-prompt-btn_reject = Reject
rdp-prompt-tls_timed_out = RDP certificate verification prompt timed out after { $secs }s
rdp-prompt-cred_timed_out = RDP authentication prompt timed out after { $secs }s

# --- Live Session Controls (Drawer) ---
rdp-live-sec_rdp = RDP PROTOCOL CONTROLS
rdp-live-badge_live = LIVE
rdp-live-badge_reconnect = RECONNECT
rdp-live-dpi_scale = Remote DPI Scale
rdp-live-dpi_unavailable = Applies on reconnect
rdp-live-super_passthrough = Super / Windows Key Passthrough
rdp-live-server_cursor = Server Pointer Shapes
rdp-live-suppress_hidden = Pause When Tab Hidden
rdp-live-audio_muted = Mute Remote Audio
rdp-live-reconnect_policy = Auto-Reconnect Policy
rdp-live-quick_actions = RDP QUICK KEYS
rdp-live-reconnect_notice = Security protocol, color depth, codecs, and experience flags require reconnecting.
rdp-live-session_diag = SESSION DIAGNOSTICS
rdp-live-disp_ready = DISP Ready
rdp-live-clip_ready = Clipboard Ready
rdp-live-egfx_active = EGFX Active
rdp-live-audio_ready = Audio Ready
rdp-live-audio_muted_badge = Muted
rdp-live-drive_ready = Drive Ready

# --- Global Settings Tab ---
rdp-settings-tab_label = RDP
rdp-settings-sec_defaults = DEFAULTS
rdp-settings-sec_experience = VISUAL EXPERIENCE
rdp-settings-sec_trusted_certs = TRUSTED CERTIFICATES
rdp-settings-no_trusted_certs = No trusted certificates.
rdp-settings-saved_count =
    { $count ->
        [one] { $count } saved RDP profile
       *[other] { $count } saved RDP profiles
    }
rdp-settings-open_connect = New RDP Connection
rdp-settings-clear_certs = Clear All
rdp-settings-revoke_cert = Revoke
rdp-settings-tab_desc = Manage saved RDP profiles, NLA/TLS certificate policy, graphics pipeline, and desktop experience.
rdp-sub-profiles_desc = Browse, edit, or delete saved Remote Desktop connection profiles.
rdp-sub-security_title = Security & Certificates
rdp-sub-security_desc = Configure default security protocol, TLS certificate verification, and trusted TOFU hosts.
rdp-sub-display_title = Display, Performance & Experience
rdp-sub-display_desc = Configure network preset, graphics codec, frame rate, DPI scaling, audio, and visual flags.
rdp-settings-certs_count =
    { $count ->
        [one] { $count } trusted cert
       *[other] { $count } trusted certs
    }
