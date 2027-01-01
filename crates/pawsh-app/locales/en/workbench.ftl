# Fluent translation catalog `WorkbenchKey` (`core.*`) — English (`en`)

# Terminal right-click context menu
core-context_menu-copy = Copy
core-context_menu-paste = Paste
core-context_menu-select_all = Select All
core-context_menu-find = Find…
core-context_menu-clear_scrollback = Clear Scrollback

# Window close confirmation modal
core-close_confirm-title_window = Close Window?
core-close_confirm-title_quit = Quit Pawsh?
core-close_confirm-subtitle_one = 1 active terminal session is still running
core-close_confirm-subtitle_many = { $count } active terminal sessions are still running
core-close_confirm-subtitle =
    { $count ->
        [one] { $count } running session
       *[other] { $count } running sessions
    }
core-close_confirm-badge_ssh = SSH
core-close_confirm-more_sessions = +{ $count } more active sessions
core-close_confirm-dont_ask_again = Don't ask again
core-close_confirm-cancel = Cancel
core-close_confirm-confirm_window = Close Window
core-close_confirm-confirm_quit = Quit Now

# Workbench chrome & titlebar icon tooltips
core-tooltip-new_local_tab = New Local Tab
core-tooltip-terminal_profiles = Terminal Profiles
core-tooltip-preferences = Preferences
core-tooltip-close_tab = Close Tab
core-tooltip-dismiss = Dismiss
core-tooltip-minimize = Minimize
core-tooltip-maximize = Maximize / Restore
core-tooltip-close_window = Close Window
core-tooltip-refresh_profiles = Refresh Local Profiles
core-tooltip-open_in_split = Open in Split Pane
core-tooltip-always_on_top = Always on Top
core-tooltip-unpin_always_on_top = Unpin Window
core-tooltip-exit_quake_mode = Exit Quake Visor Mode
core-tooltip-quake_keep_open_pin = Keep Visor Open (Pause Auto-Hide)
core-tooltip-quake_keep_open_unpin = Resume Auto-Hide on Blur
core-tooltip-new_window = New Window
core-profiles-new_window = New Window
core-workspace_folders-title = WORKSPACE FOLDERS
core-workspace_folders-empty = No recent folders yet
core-workspace_folders-open_picker = Open Folder…
core-workspace_folders-pin = Pin Folder
core-workspace_folders-unpin = Unpin Folder
core-workspace_folders-missing = Folder not found: { $path }
core-working_folder-label = WORKING FOLDER
core-working_folder-default = Default
core-working_folder-current = Current
core-working_folder-browse = Browse…
core-working_folder-clear = Reset to Default Folder
core-working_folder-current_tooltip = Use active tab folder: { $path }
core-working_folder-current_unavailable = Active tab has no local working folder
core-working_folder-choose_for_profile = Choose Working Folder…
core-working_folder-picker_for_profile = Choose Working Folder — { $profile }
core-working_folder-open_split_picker = Open Folder in Split Pane…
core-working_folder-use_for_profiles = Use as Working Folder
core-working_folder-custom_missing = Configured working folder not found ({ $path }); opened default directory
core-drag-badge_new_window = ↗ New Window
core-drag-badge_move_to_window = ↘ Move Here
core-drop_overlay-move_tab = Drop to move "{ $title }" into this window
core-drop_overlay-move_group = Drop to move group "{ $name }" ({ $count }) into this window
core-split_drop-left = Split Left
core-split_drop-right = Split Right
core-split_drop-top = Split Top
core-split_drop-bottom = Split Bottom

# Plugin tabs & standalone windows
core-plugin_view-unavailable = This plugin view is no longer active.
core-notice-dismiss = Dismiss

# Production dangerous command guard modal (P0.5)
core-cmd_guard-title = Confirm High-Risk Command
core-cmd_guard-title_blocked = Command Blocked by Policy
core-cmd_guard-subtitle = This session belongs to a protected environment
core-cmd_guard-subtitle_blocked = Execution is blocked by an active safety rule
core-cmd_guard-command_label = COMMAND
core-cmd_guard-severity-critical = Critical
core-cmd_guard-severity-high = High Risk
core-cmd_guard-severity-warning = Warning
core-cmd_guard-type_to_confirm = Type "{ $phrase }" to continue:
core-cmd_guard-clear_and_cancel = Clear Line & Cancel
core-cmd_guard-cancel = Cancel
core-cmd_guard-execute = Execute Anyway

# External configuration hot-reload toasts (P0.7) & read-only recovery banner (P1.2)
core-config_reload-reloaded = Reloaded external configuration changes
core-config_reload-failed = Config reload failed ({ $file }): { $error }
core-config_recovery-title = Configuration error — read-only recovery mode
core-config_recovery-location = Line { $line }, Col { $col }
core-config_recovery-detail_with_backup = { $error } · Backup saved to { $backup }
core-config_recovery-detail_no_backup = { $error } · Auto-save paused until fixed or reset
core-config_recovery-open_file = Open file
core-config_recovery-reload = Reload
core-config_recovery-reset = Reset to defaults
core-config_recovery-reload_success = Configuration reloaded successfully
core-config_recovery-reload_failed = Config still has errors: { $error }
core-config_recovery-reload_failed_loc = Config error at line { $line }, col { $col }: { $error }
core-config_recovery-reset_success = Configuration reset to defaults
core-config_recovery-reset_success_with_backup = Reset to defaults · Backup preserved as { $backup }
core-config_recovery-reset_failed = Failed to reset configuration: { $error }
core-config_recovery-open_failed = Unable to open config file: { $error }
core-config_recovery-banner_a11y = Configuration recovery alert: { $detail }

# Session recorder export feedback
core-recorder-export-saved = Exported terminal session ({ $format }) to { $path }
core-recorder-export-no_session = No active terminal session to export
core-recorder-export-failed = Session export failed: { $error }

# OSC 133 prompt navigation & command action feedback (P2.1)
core-prompt_nav-no_marks = No shell prompt marks found (enable shell integration)
core-prompt_nav-at_first = Already at first prompt
core-prompt_nav-at_last = Already at latest prompt
core-prompt_nav-no_completed_output = No completed command output found
core-prompt_nav-empty_output = Last command produced no output
core-prompt_nav-selected_output = Selected last command output
core-prompt_nav-copied_output = Copied last command output
core-prompt_nav-no_last_command = No previous command found
core-prompt_nav-copied_command = Copied last command
core-prompt_nav-rerun_alt_screen = Cannot rerun command while in a full-screen terminal app

# Terminal pane hyperlinks (absorbed from terminal_pane/hyperlinks.rs & mod.rs)
core-pane-link-hint_click_open = Click to open
core-pane-link-hint_mod_click_open =
    { PLATFORM() ->
        [macos] ⌘+Click to open
       *[other] Ctrl+Click to open
    }
core-pane-link-open = Open Link
core-pane-link-copy = Copy Link
core-pane-link-open_failed = Cannot open link: { $error }

# Terminal pane Vi / Copy Mode & Quick Select Hints (absorbed from terminal_pane/modes.rs & mod.rs)
core-pane-vi-help = hjkl/gg/G move · v/V/Ctrl+v select · /? search · y yank · Esc/q exit
core-pane-vi-menu_label = Vi / Copy Mode
core-pane-vi-yanked_banner = Copied selection
core-pane-vi-search_matches =
    /{ $query } ({ $count ->
        [one] { $count } match
       *[other] { $count } matches
    })
core-pane-vi-search_position = { $prefix }{ $query } ({ $index }/{ $total })
core-pane-vi-search_not_found = /{ $query } (not found)
core-pane-vi-search_not_found_dir = { $prefix }{ $query } (not found)
core-pane-hints-badge = HINTS
core-pane-hints-help = Type label to copy · Shift+label to open · Esc cancel
core-pane-hints-menu_label = Quick Select Hints
core-pane-hints-none_in_viewport = No selectable items in view
core-pane-hints-opened = Opened: { $target }
core-pane-hints-copied = Copied: { $target }

# Terminal pane OSC 52 clipboard-read prompt (absorbed from terminal_pane/modes.rs)
core-pane-osc52-title = Application requested clipboard read
core-pane-osc52-subtitle = A terminal program asked to read your system clipboard via OSC 52.
core-pane-osc52-allow_once = Allow Once
core-pane-osc52-deny = Deny

# Terminal pane multi-line paste safety modal (absorbed from terminal_pane/paste_guard.rs)
core-pane-paste_guard-title = Confirm Multi-Line Paste
core-pane-paste_guard-subtitle_normal = Multiple lines may run immediately.
core-pane-paste_guard-subtitle_protected = Review carefully before pasting.
core-pane-paste_guard-protected_badge = Protected Env
core-pane-paste_guard-edit_off = Edit
core-pane-paste_guard-edit_on = Done
core-pane-paste_guard-single_line_label = Single-line preview:
core-pane-paste_guard-cancel = Cancel
core-pane-paste_guard-paste_single = Paste Single Line
core-pane-paste_guard-paste = Paste
core-pane-paste_guard-line_count =
    { $count ->
        [one] { $count } line
       *[other] { $count } lines
    }

# Ctrl+R Pawsh Command History fuzzy search overlay (P2.4)
core-history-overlay-title = Command History
core-history-overlay-placeholder = Fuzzy search commands…
core-history-overlay-match_count =
    { $count ->
        [one] { $count } match
       *[other] { $count } matches
    }
core-history-filter-this_dir = This directory
core-history-filter-this_host = This host
core-history-filter-failed_only = Failed only
core-history-filter-date-all = All time
core-history-filter-date-today = Today
core-history-filter-date-7d = Last 7 days
core-history-filter-date-30d = Last 30 days
core-history-empty-title = No matching commands
core-history-detail-command = COMMAND
core-history-detail-exit_ok = Exit 0
core-history-detail-exit_code = Exit { $code }
core-history-detail-exit_unknown = Exit —
core-history-action-insert = Insert (Enter)
core-history-action-run = Run (Alt+Enter)
core-history-action-delete = Delete Entry
core-history-action-close = Close
core-history-clear_modal-title = Clear Command History?
core-history-clear_modal-body = This will permanently delete all recorded commands from Pawsh's local history database. Your shell's own history files will not be modified.
core-history-clear_modal-cancel = Cancel
core-history-clear_modal-confirm = Clear History
core-history-cleared-toast = Command history cleared
core-history-delete-failed_toast = Failed to delete history entry: { $error }
core-history-clear-failed_toast = Failed to clear command history: { $error }
core-history-ctrl_r_mode-intercept_toast = Ctrl+R now opens Pawsh Command History
core-history-ctrl_r_mode-off_toast = Ctrl+R now passes directly to the shell

# External Pawsh MCP Server approval modal (P3.4)
core-mcp-approval-title = External MCP Tool Request
core-mcp-approval-subtitle = External MCP client requesting terminal access. Unattended requests auto-deny.
core-mcp-approval-target_session = Target Session
core-mcp-approval-params = Parameters / Exact Payload Preview
core-mcp-approval-send_enter_warn = Warning: This request includes Enter (CR) and will submit the command to the terminal.
core-mcp-approval-confirm_checkbox = I reviewed the exact text and target session above
core-mcp-approval-countdown = Auto-denies in { $secs }s
core-mcp-approval-hazard-low = Low Risk · Metadata
core-mcp-approval-hazard-moderate = Moderate · Redacted Read
core-mcp-approval-hazard-high = High Risk · Write Input
core-mcp-approval-hazard-critical = Critical · Elevated / Execute
core-mcp-approval-deny = Deny
core-mcp-approval-approve = Approve
core-mcp-approval-preview_list_sessions = Read session metadata (ID, title, CWD, env tag) for open tabs.
core-mcp-approval-preview_read_scrollback = Read up to { $lines } recent scrollback lines (secret redaction enforced).
core-mcp-approval-preview_send_enter = [+ Enter / CR will be sent]
core-mcp-approval-preview_send_embedded_newline = [Contains embedded newline / CR — will submit command(s)]
core-mcp-approval-preview_send_text_only = [No Enter appended — text only]

# In-band terminal file transfer progress modal (P4.1: ZMODEM & trzsz)
core-transfer-title_upload = Uploading Files
core-transfer-title_download = Downloading Files
core-transfer-subtitle_upload = Terminal stream paused while sending files
core-transfer-subtitle_download = Terminal stream paused while receiving files
core-transfer-badge_resumed = Resumed
core-transfer-stage_selecting = Waiting for file selection…
core-transfer-stage_negotiating = Negotiating transfer…
core-transfer-stage_transferring = Transferring…
core-transfer-drop_hint = Drop files or folders here to upload, or choose from disk
core-transfer-choose_files = Choose Files…
core-transfer-picker_upload_prompt = Select file(s) to upload
core-transfer-picker_upload_dir_prompt = Select files or folders to upload (trzsz)
core-transfer-picker_download_dir_prompt = Select destination folder for download
core-transfer-metric_transferred = Transferred
core-transfer-metric_speed = Speed
core-transfer-metric_eta = ETA
core-transfer-eta_unknown = Calculating…
core-transfer-file_count = File { $current } of { $total }
core-transfer-cancel = Cancel Transfer
core-transfer-toast_completed =
    { $proto } transfer completed: { $files ->
        [one] { $files } file
       *[other] { $files } files
    }, { $size }
core-transfer-toast_cancelled = { $proto } transfer cancelled
core-transfer-toast_failed = { $proto } transfer failed: { $error }

# Launch Configs & Project Workspaces (P5.1)
core-launch-section-header = Launch Configs
core-launch-save_current_btn = Save Layout…
core-launch-manage_btn = Manage…
core-launch-source-user = Saved
core-launch-source-repo = Project
core-launch-badge-trusted = Trusted
core-launch-badge-untrusted = Untrusted
core-launch-badge-digest_changed = Modified
core-launch-tabs_panes_summary =
    { $tabs ->
        [one] { $tabs } tab
       *[other] { $tabs } tabs
    } · { $panes ->
        [one] { $panes } pane
       *[other] { $panes } panes
    }
core-launch-save-title = Save Current Layout as Launch Config
core-launch-save-subtitle = Save open tabs, split panes, working folders, and SSH targets.
core-launch-save-name_label = Configuration Name
core-launch-save-name_placeholder = e.g. dev, ops-cluster, backend
core-launch-save-desc_label = Description (Optional)
core-launch-save-desc_placeholder = Short summary of this workspace layout…
core-launch-save-preview_label = Captured Layout Snapshot
core-launch-save-overwrite_warn = A launch config named '{ $name }' already exists and will be updated.
core-launch-save-empty_error = Please enter a non-empty configuration name.
core-launch-save-cancel = Cancel
core-launch-save-submit = Save Launch Config
core-launch-save-success_toast = Saved launch config '{ $name }'
core-launch-manage-title = Launch Configs & Project Workspaces
core-launch-manage-subtitle = Launch saved layouts or manage trusted project workspaces.
core-launch-manage-empty = No saved launch configs.
core-launch-manage-trusted_title = Trusted Project Workspaces
core-launch-manage-no_trusted = No repositories have been trusted yet.
core-launch-manage-open_btn = Launch
core-launch-manage-delete_btn = Delete
core-launch-manage-revoke_btn = Revoke Trust
core-launch-manage-close_btn = Close
core-workspace_trust-title = Trust Project Workspace?
core-workspace_trust-subtitle = This folder contains `.pawsh/workspace.toml`. Review the layout, environment overrides, and startup commands before trusting.
core-workspace_trust-digest_changed = Security Alert: `.pawsh/workspace.toml` was modified since you last trusted this repository. Re-approval is required before running startup commands or environment overrides.
core-workspace_trust-repo_label = Repository Path
core-workspace_trust-sha_label = SHA-256: { $sha }
core-workspace_trust-tabs_section = Tabs & Targets
core-workspace_trust-ssh_targets = SSH targets: { $targets }
core-workspace_trust-env_section = Environment Overrides
core-workspace_trust-env_redacted = Sensitive values redacted
core-workspace_trust-commands_section = Startup Commands to Execute
core-workspace_trust-no_commands = No startup commands or environment overrides declared.
core-workspace_trust-cancel_btn = Cancel
core-workspace_trust-restricted_btn = Open Without Commands/Env
core-workspace_trust-approve_btn = Trust & Open
core-launch-opened_toast = Launched '{ $name }' ({ $tabs } tabs, { $panes } panes)
core-launch-restricted_toast = Opened '{ $name }' in Restricted Mode (skipped startup commands and env overrides)
core-launch-not_found_toast = Launch config '{ $name }' was not found
core-launch-deleted_toast = Deleted launch config '{ $name }'
core-launch-ssh_disabled_toast = Skipped SSH pane '{ $target }': SSH plugin is disabled
core-launch-ssh_not_found_toast = Could not resolve SSH target '{ $target }'
core-launch-trust_revoked_toast = Revoked workspace trust for { $repo }
core-launch-workspace_error_toast = Skipped `.pawsh/workspace.toml`: { $err }
core-launch-persist_error_toast = Failed to save launch configs: { $err }
core-launch-trust_persist_error_toast = Failed to save workspace trust registry: { $err }
core-launch-startup_guard_busy_toast = Paused guarded startup command while another confirmation dialog is open: { $cmd }
core-launch-palette-title = Launch: { $name }
core-launch-palette-repo_title = Launch: { $name } ({ $folder })
core-launch-palette-desc_with_summary = { $desc } ({ $summary })
core-launch-save-tab_fallback = Tab { $index }
core-launch-save-panes_short = { $panes }p

# Configurable Left / Right side-panel docking chrome & Command Palette labels (P5.7)
core-panel_dock-move_left = Move panel to Left
core-panel_dock-move_right = Move panel to Right
core-panel_dock-move_named_left = Move { $panel } to Left Side Panel
core-panel_dock-move_named_right = Move { $panel } to Right Side Panel
core-panel_dock-toggle_named = Toggle { $panel } Side Panel Position
core-panel_dock-move_left_desc = Dock this plugin panel on the left side of the workspace
core-panel_dock-move_right_desc = Dock this plugin panel on the right side of the workspace
core-panel_dock-toggle_desc = Switch this plugin panel between the left and right edges of the workspace

# Post-update automatic rollback notice banner (P6.2)
core-update_rollback-title = Update Rolled Back Automatically
core-update_rollback-body = Update to v{ $failed } did not start cleanly. Pawsh automatically restored v{ $restored }.
core-update_rollback-banner_a11y = Automatic update rollback notice: { $detail }
core-update_rollback-view_releases = View Releases
core-update_rollback-dismiss = Dismiss

# Unknown-keys & future-config-version non-fatal warning banner (P6.4)
core-config_unknown_keys-title = Unknown keys in config.toml
core-config_unknown_keys-future_title = config.toml was saved by a newer version of Pawsh
core-config_unknown_keys-count_badge =
    { $count ->
        [one] { $count } unknown key
       *[other] { $count } unknown keys
    }
core-config_unknown_keys-future_badge = v{ $file_ver } > v{ $supported_ver }
core-config_unknown_keys-detail = Ignored for compatibility: { $keys }
core-config_unknown_keys-detail_more = Ignored for compatibility: { $keys } (+{ $remaining } more)
core-config_unknown_keys-future_detail = Settings format v{ $file_ver } is newer than supported v{ $supported_ver }; loaded without downgrading.
core-config_unknown_keys-open_config = Open config.toml
core-config_unknown_keys-dismiss = Dismiss
core-config_unknown_keys-banner_a11y = Configuration warning: { $detail }

# Settings bundle Export / Import / Reset feedback & file picker prompts (P6.4)
core-settings_bundle-export-success = Settings exported to { $path } (secrets excluded)
core-settings_bundle-export-success_redacted =
    Settings exported to { $path } ({ $count ->
        [one] { $count } secret scrubbed
       *[other] { $count } secrets scrubbed
    })
core-settings_bundle-export-failed = Failed to export settings: { $error }
core-settings_bundle-import-picker_prompt = Select a Pawsh settings bundle (.zip) to import
core-settings_bundle-import-inspect_failed = Invalid settings bundle: { $error }
core-settings_bundle-import-success =
    Imported { $count ->
        [one] { $count } file
       *[other] { $count } files
    } · Backup saved to { $backup }
core-settings_bundle-import-failed = Failed to import settings: { $error }
core-settings_bundle-reset-success_with_backup = All settings reset to defaults · Backup saved to { $backup }
core-settings_bundle-reset-success = All settings reset to defaults
core-settings_bundle-reset-failed = Failed to reset settings: { $error }

# Terminal pane connection & auto-reconnect status overlay
core-pane-conn-connecting = Connecting…
core-pane-conn-authenticating = Authenticating…
core-pane-conn-reconnecting = Reconnecting…
core-pane-conn-reconnecting_attempt = Connection lost — Reconnecting (attempt { $attempt })…
core-pane-conn-reconnecting_attempt_max = Connection lost — Reconnecting (attempt { $attempt }/{ $max })…
core-pane-conn-reconnecting_attempt_in = Connection lost — Reconnecting (attempt { $attempt } in { $secs }s)…
core-pane-conn-reconnecting_attempt_max_in = Connection lost — Reconnecting (attempt { $attempt }/{ $max } in { $secs }s)…
core-pane-conn-disconnected = Session disconnected
core-pane-conn-exited = Session exited
core-pane-conn-cancelled = Auto-reconnect cancelled
core-pane-conn-failed = Connection failed
core-pane-conn-reconnect_failed_attempts = Reconnect failed (after { $attempts } attempts)
core-pane-conn-reconnect_failed_attempts_max = Reconnect failed (after { $attempts }/{ $max } attempts)
core-pane-conn-reconnected = Reconnected
core-pane-conn-reconnected_after = Reconnected (after { $secs }s)
core-pane-conn-reconnect_now = Reconnect Now
core-pane-conn-reconnect = Reconnect
core-pane-conn-restart = Restart
core-pane-conn-cancel = Cancel
core-pane-conn-dismiss = Dismiss
