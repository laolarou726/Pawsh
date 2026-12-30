# Fluent translation catalog `SshKey` (`ssh.*`) — English (`en`)

# Settings tab
ssh-settings-tab_label = SSH
ssh-settings-sec_vault = SYSTEM CREDENTIAL MANAGER
ssh-settings-sec_policy = CREDENTIAL STORAGE POLICY
ssh-settings-sec_agents = SSH AGENTS & HARDWARE KEYS
ssh-settings-sec_reconnect = AUTO-RECONNECT
ssh-settings-badge_unavailable = Unavailable
ssh-settings-badge_active = Active
ssh-settings-badge_dpapi_only = Standard
ssh-settings-badge_available = Available
ssh-settings-use_system_store_title = Use System Credential Manager
ssh-settings-save_by_default_title = Save Credentials by Default
ssh-settings-verify_windows_title = Require Windows Hello
ssh-settings-verify_windows_desc = Falls back to DPAPI if not configured.
ssh-settings-verify_other_title = System Verification
ssh-settings-verify_other_desc = Uses OS keychain unlock prompt.
ssh-settings-agents_heading = Discovered SSH Agents
ssh-settings-agents_empty = No SSH agents detected
ssh-settings-reconnect_enable_title = Auto-Reconnect
ssh-settings-reconnect_wake_title = Reconnect on System Wake
ssh-settings-reconnect_net_title = Reconnect on Network Change
ssh-settings-reconnect_attempts_title = Max Reconnect Attempts
ssh-settings-reconnect_unlimited = Unlimited
ssh-settings-sec_latency = LIVE LATENCY
ssh-settings-latency_enable_title = Show Live Latency Badge
ssh-settings-latency_tab_title = Show Latency in Tab Title
ssh-settings-latency_tab_desc = Show RTT in SSH tab titles
ssh-settings-latency_interval_title = Ping Interval
ssh-latency-badge_timeout = timeout
ssh-latency-tooltip_stats = SSH RTT: { $last } ms (avg { $avg } ms · min { $min } ms · max { $max } ms) — click to ping
ssh-latency-tooltip_timeout = SSH ping timed out — click to retry
ssh-tooltip-move_to_folder = Move to folder…
ssh-folders-move_title = Move Host to Folder
ssh-folders-move_subtitle = Choose a folder or enter a nested path for { $host }
ssh-folders-move_placeholder = e.g. Prod/EU/DB (blank for root)
ssh-folders-move_destination = Destination:
ssh-folders-move_root_option = No folder (Root)
ssh-folders-move_confirm = Move
ssh-folders-move_keyboard_hint = ↑↓ choose · ↵ Move · Esc Cancel
ssh-settings-sec_sync = SSH CONFIG SYNC
ssh-settings-sync_enable_title = Enable Two-Way Sync
ssh-settings-sync_enable_desc = Sync edits with ~/.ssh/config and Include files.
ssh-settings-sync_watch_title = Watch for External Changes
ssh-settings-sync_new_hosts_title = Sync New Hosts Automatically
ssh-settings-sync_now = Sync Now
ssh-settings-sync_push_all = Push All Hosts
ssh-settings-sync_status_disabled = Read-Only
ssh-settings-sync_status_error = Sync Error
ssh-settings-sync_counts =
    { $files ->
        [one] { $files } file watched
       *[other] { $files } files watched
    } · { $synced ->
        [one] { $synced } synced host
       *[other] { $synced } synced hosts
    } · { $imported } imported
ssh-settings-tab_desc = Configure OS credential vaults, SSH agents, ~/.ssh/config sync, reconnect, and live latency.
ssh-sub-credentials_title = Credentials & Agents
ssh-sub-credentials_desc = Manage OS keychain storage policy, verification prompts, and discovered SSH agents.
ssh-sub-config_sync_title = SSH Config Sync
ssh-sub-config_sync_desc = Two-way synchronization and file watching for ~/.ssh/config and Include files.
ssh-sub-connection_title = Reconnect & Latency
ssh-sub-connection_desc = Configure seamless auto-reconnect policies and live RTT latency probing.
ssh-settings-agents_count =
    { $count ->
        [one] { $count } agent
       *[other] { $count } agents
    }
ssh-settings-hosts_count =
    { $count ->
        [one] { $count } host
       *[other] { $count } hosts
    }
ssh-settings-overview_reconnect_on = Reconnect On
ssh-settings-overview_reconnect_off = Reconnect Off
ssh-settings-overview_latency_on = Latency { $secs }s
ssh-settings-overview_latency_off = Latency Off

# Sidebar & tooltips
ssh-sidebar-filter_placeholder = Filter hosts…
ssh-sidebar-active_sessions = Active Sessions
ssh-sidebar-saved_hosts = Saved Hosts
ssh-sidebar-ssh_config = ~/.ssh/config
ssh-sidebar-sync_badge = 2-way
ssh-tooltip-toggle_sidebar = Toggle SSH Sidebar
ssh-titlebar-sidebar_label = SSH Sidebar
ssh-tooltip-add_host = New SSH Host
ssh-tooltip-key_manager = SSH Key Manager
ssh-tooltip-import_hosts = Import SSH Hosts
ssh-tooltip-reload_config = Reload ~/.ssh/config
ssh-tooltip-sync_config = Sync ~/.ssh/config
ssh-tooltip-open_sftp = Open SFTP Browser
ssh-tooltip-open_tunnels = Open SSH Tunnels
ssh-tooltip-close_session = Close Session
ssh-tooltip-new_local_tab = New Local Tab
ssh-tooltip-connect_split = Connect in Split Pane
ssh-tooltip-edit_host = Edit Host
ssh-tooltip-clone_host = Clone to Saved Hosts
ssh-tooltip-delete_host = Delete Host
ssh-tooltip-favorite_add = Add to Favorites
ssh-tooltip-favorite_remove = Remove from Favorites
ssh-tooltip-refresh_vault = Refresh Vault Status
ssh-tooltip-refresh_agents = Refresh SSH Agents
ssh-tooltip-close = Close
ssh-tooltip-clear = Clear
ssh-tooltip-show_secret = Show
ssh-tooltip-hide_secret = Hide
ssh-sidebar-synced_chip = .ssh
ssh-sidebar-sync_error_prefix = SSH config sync: { $error }
ssh-sidebar-empty_title = No SSH hosts yet
ssh-sidebar-empty_subtitle = Hosts from ~/.ssh/config appear automatically.
ssh-sidebar-add_host = Add SSH Host
ssh-sidebar-import_hosts = Import Hosts
ssh-sidebar-key_manager = Key Manager
ssh-sidebar-no_matches = No matches for "{ $query }"
ssh-sidebar-connect_to = Connect to { $target }
ssh-sidebar-quick_sftp = SFTP
ssh-sidebar-quick_tunnels = Tunnels
ssh-sidebar-filter_connections_placeholder = Filter connections…
ssh-tooltip-new_connection = New Connection…
ssh-menu-new_connection_title = New Connection
ssh-menu-new_ssh = SSH Host
ssh-menu-new_ssh_desc = New SSH host profile
ssh-sidebar-filter_all = All
ssh-sidebar-filter_all_connections = All Connections
ssh-sidebar-filter_clear = Clear filter
ssh-tooltip-filter_connections = Filter by type…
ssh-tooltip-filter_active = Filtered: { $name }
ssh-menu-filter_connections_title = Filter by Type
ssh-sidebar-type_ssh = SSH
ssh-sidebar-ssh_section_title = SSH
ssh-tooltip-refresh_connections = Refresh
ssh-tooltip-new_of_type = New { $name }
ssh-tooltip-manage_connections = Configure / Manage
ssh-sidebar-provider_empty_title = No { $name } connections yet
ssh-sidebar-provider_empty_action = New { $name }
ssh-sidebar-connections_empty_title = No connections yet
ssh-sidebar-new_connection_btn = New Connection…

# Host Editor modal
ssh-editor-title_new = New SSH Host
ssh-editor-title_edit = Edit SSH Host
ssh-editor-field_name = Profile Name
ssh-editor-placeholder_name = prod-api-01
ssh-editor-field_hostname = Hostname / IP *
ssh-editor-placeholder_hostname = 10.0.1.42 or host.example.com
ssh-editor-field_port = Port
ssh-editor-field_username = Username *
ssh-editor-field_group = Group
ssh-editor-placeholder_group = Production
ssh-editor-section_auth = Authentication
ssh-editor-auth_private_key = Private Key
ssh-editor-auth_agent = SSH Agent
ssh-editor-auth_password = Password
ssh-editor-auth_hardware_key = FIDO2 Key
ssh-editor-field_identity_file = Identity File
ssh-editor-field_key_passphrase = Key Passphrase
ssh-editor-placeholder_replace_passphrase = Enter new passphrase to replace…
ssh-editor-placeholder_passphrase = Passphrase…
ssh-editor-hint_passphrase = Stored in { $vault }.
ssh-editor-clear_passphrase_banner = Passphrase will be removed on save
ssh-editor-field_password = Password
ssh-editor-placeholder_replace_password = Enter new password to replace…
ssh-editor-placeholder_password = Password…
ssh-editor-hint_password = Stored in { $vault }.
ssh-editor-clear_password_banner = Password will be removed on save
ssh-editor-field_sk_path = Key Handle File
ssh-editor-placeholder_sk_path = ~/.ssh/id_ed25519_sk
ssh-editor-sk_resident_toggle = Resident Key
ssh-editor-section_agent = SSH Agent Preference
ssh-editor-agent_auto = Auto
ssh-editor-agent_system = System
ssh-editor-agent_1password = 1Password
ssh-editor-agent_custom = Custom
ssh-editor-agent_disabled = Disabled
ssh-editor-field_custom_agent = Agent Path
ssh-editor-placeholder_custom_agent = ~/.1password/agent.sock or \\.\pipe\openssh-ssh-agent
ssh-editor-section_routing = Jump Host & Proxy Routing
ssh-editor-field_jump_host = ProxyJump
ssh-editor-placeholder_jump_host = bastion1,user@bastion2:2222
ssh-editor-field_proxy_command = ProxyCommand
ssh-editor-placeholder_proxy_command = ssh -W %h:%p bastion
ssh-editor-section_openssh = Advanced OpenSSH
ssh-editor-field_certificate_files = Certificate Files
ssh-editor-placeholder_certificate_files = ~/.ssh/id_ed25519-cert.pub
ssh-editor-forward_agent_toggle = Forward SSH Agent
ssh-editor-forward_x11_toggle = Forward X11
ssh-editor-forward_x11_trusted_toggle = Trusted X11 Forwarding
ssh-editor-gssapi_auth_toggle = GSSAPI / Kerberos Auth
ssh-editor-gssapi_delegate_toggle = Delegate GSSAPI Credentials
ssh-editor-legacy_compat_toggle = Legacy compatibility
ssh-editor-legacy_compat_desc = Enables weak legacy SSH crypto (ssh-rsa/SHA-1, DH group1/14-sha1, AES-CBC, HMAC-SHA1) for older routers, switches, and embedded devices. Only enable for trusted legacy hosts.
ssh-badge-legacy = LEGACY
ssh-tooltip-legacy_badge = Legacy weak crypto compatibility enabled for this host
ssh-banner-legacy_crypto = Legacy weak SSH crypto compatibility is enabled for { $host } (SHA-1 / DH-group1 / AES-CBC). Use only for trusted legacy devices.
ssh-editor-section_totp = TOTP (2FA Authenticator)
ssh-editor-totp_enable_toggle = Enable TOTP Auto-Fill & Live Code
ssh-editor-field_totp_secret = TOTP Secret or otpauth:// URI
ssh-editor-placeholder_totp_secret = Paste Base32 secret or otpauth://totp/…
ssh-editor-placeholder_replace_totp_secret = Enter new secret or otpauth:// URI to replace…
ssh-editor-clear_totp_secret_banner = TOTP secret will be removed from keychain on save
ssh-editor-totp_digits = Digits
ssh-editor-totp_algorithm = Algorithm
ssh-editor-totp_period = Period (s)
ssh-editor-totp_prompt_regex = Auto-Fill Prompt Regex
ssh-editor-placeholder_totp_regex = Leave empty for default MFA prompt matching
ssh-editor-totp_live_preview = Live TOTP Preview
ssh-editor-totp_keychain_note = Secret is stored exclusively in { $vault }, never in config files.
ssh-editor-err_totp_secret_invalid = Invalid TOTP Base32 secret or otpauth:// URI.
ssh-editor-err_totp_period_range = TOTP period must be between 5 and 300 seconds.
ssh-editor-err_totp_regex_invalid = Invalid TOTP prompt regular expression.
ssh-totp-modal_title = TOTP Authenticator Code
ssh-totp-modal_subtitle = One-time code for { $host }
ssh-totp-remaining_secs = { $secs }s
ssh-totp-copy_code = Copy Code
ssh-totp-copied = Copied
ssh-totp-loading = Unlocking TOTP secret from keychain…
ssh-totp-missing_secret = No TOTP secret stored in keychain for this host. Edit the host to add one.
ssh-totp-vault_canceled = OS credential verification was canceled.
ssh-tooltip-open_totp = Show TOTP Code
ssh-auth-title_fido2_pin = Security Key PIN
ssh-auth-subtitle_fido2_pin = Enter FIDO2 PIN for { $target }
ssh-auth-placeholder_fido2_pin = Enter security key PIN…
ssh-editor-field_set_env = SetEnv
ssh-editor-placeholder_set_env = COLORTERM=truecolor, LANG=en_US.UTF-8
ssh-editor-field_send_env = SendEnv
ssh-editor-placeholder_send_env = LANG LC_* -LC_ALL
ssh-editor-openssh_active_summary = Active OpenSSH options: { $summary }
ssh-editor-section_remote_shell = REMOTE SHELL INTEGRATION
ssh-editor-remote_shell-off = Off
ssh-editor-remote_shell-inject_memory = In-Memory
ssh-editor-remote_shell-install_remote = Install Remote
ssh-editor-remote_shell-desc_off = Disabled for this host
ssh-editor-remote_shell-desc_inject_memory = In-memory OSC 133/7/1337 for bash/zsh (no remote files)
ssh-editor-remote_shell-desc_install_remote = Install ~/.config/pawsh/shell-integration.sh (.fish) for bash/zsh/fish
ssh-editor-field_startup_cmd = Startup Command
ssh-editor-placeholder_startup_cmd = tmux attach || tmux
ssh-editor-proxy_none = Direct
ssh-editor-proxy_http = HTTP CONNECT
ssh-editor-proxy_socks5 = SOCKS5
ssh-editor-field_proxy_host = Proxy Host
ssh-editor-placeholder_proxy_host = proxy.corp.internal
ssh-editor-field_proxy_port = Proxy Port
ssh-editor-field_proxy_user = Proxy User
ssh-editor-field_proxy_password = Proxy Password
ssh-editor-placeholder_replace_proxy_pw = Enter new proxy password to replace…
ssh-editor-placeholder_proxy_pw = Proxy password…
ssh-editor-clear_proxy_pw_banner = Proxy password will be removed on save
ssh-editor-section_environment = Environment
ssh-editor-env_none = None
ssh-editor-env_prod = Prod
ssh-editor-env_staging = Staging
ssh-editor-env_dev = Dev
ssh-editor-env_testing = Test
ssh-editor-env_sandbox = Sandbox
ssh-editor-env_custom = Custom
ssh-editor-field_env_label = Custom Env Label
ssh-editor-placeholder_env_label = e.g. DR-SITE
ssh-editor-field_env_color = Top Bar / Border Color (#HEX)
ssh-editor-placeholder_env_color = #E5484D
ssh-editor-field_env_watermark = Watermark Text
ssh-editor-placeholder_env_watermark = PRODUCTION
ssh-editor-label_tag = Tag
ssh-editor-favorite = Favorite
ssh-editor-sync_ssh_config_title = Sync with ~/.ssh/config
ssh-editor-sync_ssh_config_desc = Host '{ $alias }' in { $file }
ssh-editor-saved_in_vault = Saved in { $vault }
ssh-editor-clear = Clear
ssh-editor-undo = Undo
ssh-editor-delete = Delete
ssh-editor-footer_hint = Tab next field · ↵ Save
ssh-editor-cancel = Cancel
ssh-editor-save_host = Save Host
ssh-editor-save_changes = Save Changes
ssh-editor-err_hostname_required = Hostname or IP address is required.
ssh-editor-err_hostname_whitespace = Hostname must not contain whitespace.
ssh-editor-err_username_required = Username is required.
ssh-editor-err_port_range = Port must be a number between 1 and 65535.
ssh-editor-err_identity_required = Identity file path is required.
ssh-editor-err_custom_agent_required = Custom agent path is required.
ssh-editor-err_proxy_host_required = Proxy host is required.
ssh-editor-err_proxy_host_whitespace = Proxy host must not contain whitespace.
ssh-editor-err_proxy_port_range = Proxy port must be a number between 1 and 65535.
ssh-editor-err_env_label_required = Custom environment label is required.
ssh-editor-err_set_env_invalid = Use KEY=VALUE format (e.g. LANG=en_US.UTF-8).
ssh-editor-err_proxy_command_invalid = ProxyCommand must be a single line.

# SSH Key Manager modal
ssh-keymgr-title = SSH Key Manager
ssh-keymgr-tab_keys = Keys
ssh-keymgr-tab_generate = Generate
ssh-keymgr-tab_copy_id = Deploy Key
ssh-keymgr-dir_label = Directory
ssh-keymgr-refresh = Refresh
ssh-keymgr-show_md5 = MD5
ssh-keymgr-scanning = Scanning SSH keys…
ssh-keymgr-empty_title = No SSH keys found
ssh-keymgr-empty_cta = Generate Key Pair
ssh-keymgr-badge_encrypted = Encrypted
ssh-keymgr-badge_cert = Cert
ssh-keymgr-bits = { $bits }-bit
ssh-keymgr-fp_sha256 = SHA-256
ssh-keymgr-fp_md5 = MD5
ssh-keymgr-copy_public_key = Copy Public Key
ssh-keymgr-deploy_key = Deploy
ssh-keymgr-copied_public_key = Public key copied to clipboard.
ssh-keymgr-gen_algorithm = Key Algorithm
ssh-keymgr-alg_ed25519 = Ed25519
ssh-keymgr-alg_ecdsa_p256 = ECDSA P-256
ssh-keymgr-alg_ecdsa_p384 = ECDSA P-384
ssh-keymgr-alg_rsa_2048 = RSA 2048
ssh-keymgr-alg_rsa_4096 = RSA 4096
ssh-keymgr-gen_filename = Key Filename
ssh-keymgr-gen_filename_placeholder = id_ed25519
ssh-keymgr-gen_target_path = { $path } (+ .pub)
ssh-keymgr-gen_comment = Comment
ssh-keymgr-gen_comment_placeholder = user@pawsh
ssh-keymgr-gen_passphrase = Passphrase
ssh-keymgr-gen_passphrase_placeholder = Optional passphrase…
ssh-keymgr-gen_confirm_passphrase = Confirm Passphrase
ssh-keymgr-gen_confirm_placeholder = Confirm passphrase…
ssh-keymgr-gen_save_vault = Save passphrase in { $vault }
ssh-keymgr-gen_overwrite_warn = Key file already exists at { $path }.
ssh-keymgr-gen_overwrite_confirm = Overwrite existing key files
ssh-keymgr-gen_submit = Generate Key Pair
ssh-keymgr-gen_working = Generating key pair…
ssh-keymgr-gen_success = Generated { $name } ({ $fp }).
ssh-keymgr-gen_success_saved_vault = Generated { $name } ({ $fp }).
ssh-keymgr-err_filename_required = Key filename is required.
ssh-keymgr-err_filename_invalid = Invalid key filename.
ssh-keymgr-err_passphrase_mismatch = Passphrase and confirmation do not match.
ssh-keymgr-err_overwrite_required = Key file already exists. Confirm overwrite to replace it.
ssh-keymgr-copyid_select_key = Public Key
ssh-keymgr-copyid_select_target = Target Host or Session
ssh-keymgr-copyid_live_sessions = Active Sessions
ssh-keymgr-copyid_saved_hosts = Saved & ~/.ssh/config Hosts
ssh-keymgr-copyid_badge_live = Live
ssh-keymgr-copyid_badge_saved = Saved
ssh-keymgr-copyid_badge_config = .ssh
ssh-keymgr-copyid_no_targets = No hosts or active sessions.
ssh-keymgr-copyid_submit = Install Public Key
ssh-keymgr-copyid_working = Installing public key…
ssh-keymgr-copyid_added = Public key installed on { $target }.
ssh-keymgr-copyid_already_present = Public key is already authorized on { $target }.
ssh-keymgr-copyid_err_no_key = Select a key first.
ssh-keymgr-copyid_err_no_target = Select a target host or session.
ssh-keymgr-copyid_err_session_gone = The selected live SSH session is no longer connected.
ssh-keymgr-copyid_err_profile_gone = The selected SSH host profile could not be found.

# Competitor Host Importer modal
ssh-import-title = Import SSH Hosts
ssh-import-section_format = Source Format
ssh-import-fmt_auto = Auto-Detect
ssh-import-fmt_termius_json = Termius JSON
ssh-import-fmt_termius_csv = Termius CSV
ssh-import-fmt_tabby = Tabby YAML
ssh-import-fmt_mobaxterm = MobaXterm
ssh-import-fmt_xshell = Xshell (.xsh)
ssh-import-fmt_putty_reg = PuTTY (.reg)
ssh-import-fmt_putty_registry = PuTTY Registry
ssh-import-fmt_finalshell = FinalShell
ssh-import-mode_path = File / Folder Path
ssh-import-mode_paste = Paste Content
ssh-import-field_path = Export File or Directory Path
ssh-import-placeholder_path = Path to export file or folder…
ssh-import-field_paste = Paste Exported Host Data
ssh-import-placeholder_paste = Paste exported host config here…
ssh-import-paste_clipboard = Paste from Clipboard
ssh-import-read_windows_registry = Read Windows PuTTY Registry
ssh-import-preview_btn = Preview
ssh-import-detected_format = Detected: { $format }
ssh-import-paste_stats =
    { $lines ->
        [one] { $lines } line
       *[other] { $lines } lines
    } · { $chars ->
        [one] { $chars } char
       *[other] { $chars } chars
    }
ssh-import-section_preview = Discovered Hosts
ssh-import-summary_counts =
    { $total ->
        [one] { $total } host
       *[other] { $total } hosts
    } · { $selected } selected · { $duplicates ->
        [one] { $duplicates } duplicate
       *[other] { $duplicates } duplicates
    } · { $skipped } skipped
ssh-import-select_all = Select All
ssh-import-select_none = Select None
ssh-import-badge_duplicate = Duplicate
ssh-import-auth_auto = Auto
ssh-import-auth_agent = Agent
ssh-import-auth_password = Password
ssh-import-auth_private_key = Private Key
ssh-import-auth_kbi = KBI
ssh-import-warnings_heading = Import Warnings ({ $count })
ssh-import-section_duplicates = Duplicate Handling
ssh-import-dup_skip = Skip Existing
ssh-import-dup_overwrite = Overwrite Matching
ssh-import-dup_keep_both = Keep Both
ssh-import-merge_btn =
    Import { $count ->
        [one] { $count } Host
       *[other] { $count } Hosts
    }
ssh-import-merge_summary = Import complete: { $added } added · { $overwritten } updated · { $skipped } skipped.
ssh-import-empty_preview = No SSH hosts discovered in this source.
ssh-import-err_path_required = Enter a file or directory path to preview.
ssh-import-err_paste_required = Paste export text before previewing.
ssh-import-err_nothing_selected = Select at least one host to import.
ssh-import-err_registry_windows_only = PuTTY registry import is Windows-only. Import a .reg file instead.

# Auth & Host Key & Hardware Key Touch modals
ssh-hostkey-title_mismatch = Host Key Has Changed
ssh-hostkey-title_unknown = Verify Unknown SSH Host
ssh-hostkey-desc_mismatch = Host key for '{ $host }' does not match known_hosts.
ssh-hostkey-desc_unknown = Unknown host key for '{ $host }'.
ssh-hostkey-mitm_title = Host Key Changed
ssh-hostkey-mitm_desc = Verify the fingerprint before trusting this host.
ssh-hostkey-label_host = Host
ssh-hostkey-expected_fp = Expected (known_hosts)
ssh-hostkey-received_fp = Received SHA-256 Fingerprint
ssh-hostkey-fp = SHA-256 Fingerprint
ssh-hostkey-copy = Copy
ssh-hostkey-reject_disconnect = Reject & Disconnect
ssh-hostkey-reject = Reject
ssh-hostkey-accept_once = Accept Once
ssh-hostkey-trust_save = Trust & Save
ssh-auth-title_password = SSH Password
ssh-auth-subtitle_password = Enter password for { $target }
ssh-auth-placeholder_password = Enter password…
ssh-auth-title_passphrase = Unlock Private Key
ssh-auth-subtitle_passphrase = Passphrase for { $path }
ssh-auth-placeholder_passphrase = Enter key passphrase…
ssh-auth-title_kbi = SSH Verification
ssh-auth-subtitle_kbi = Challenge from { $target }
ssh-auth-placeholder_kbi = Enter response…
ssh-auth-save_in_vault = Save in { $vault }
ssh-auth-authenticate = Authenticate
ssh-fido2-title = Touch Security Key
ssh-fido2-subtitle = Confirm on your security key for { $host }
ssh-fido2-waiting = Waiting for touch or PIN…
ssh-fido2-key_type = Key Type
ssh-fido2-application = Application
ssh-fido2-fingerprint = Fingerprint

# Status bar & reconnect notices
ssh-status-reconnect = Reconnect
ssh-status-reconnect_now = Now
ssh-status-cancel = Cancel
ssh-status-reconnecting_attempt = Reconnecting ({ $attempt })…
ssh-status-reconnecting_attempt_max = Reconnecting ({ $attempt }/{ $max })…
ssh-status-reconnected = Reconnected
ssh-status-reconnect_cancelled = Reconnect cancelled
ssh-status-reconnect_failed = Reconnect failed
ssh-warning-agent_forward_denied = SSH server denied agent forwarding for { $host }
ssh-warning-x11_forward_denied = SSH server denied X11 forwarding for { $host }
ssh-warning-env_rejected = SSH server rejected environment variables on { $host }: { $vars }
ssh-warning-pty_denied = SSH server denied PTY allocation for { $host }
ssh-warning-cred_save_failed = Could not save SSH credential to { $backend }: { $detail }
ssh-warning-remote_shell_integ_failed = Remote shell integration install failed on { $host }: { $detail }
