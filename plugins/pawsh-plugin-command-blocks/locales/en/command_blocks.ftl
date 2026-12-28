# Fluent translation catalog `CommandBlocksKey` (`command_blocks.*`) — English (`en`)
command_blocks-plugin-name = Command Blocks
command_blocks-plugin-description = Command gutters, exit codes, duration, collapse, and copy actions.
command_blocks-tab-title = Command Blocks
command_blocks-cmd-toggle = Toggle Command Blocks
command_blocks-cmd-toggle_desc = Show or hide command blocks
command_blocks-cmd-open_settings = Open Command Blocks Settings
command_blocks-cmd-open_settings_desc = Configure command blocks and shell integration
command_blocks-cmd-auto_configure = Auto-Configure Shell Integration
command_blocks-cmd-auto_configure_desc = Install shell integration for local shells
command_blocks-badge-running = Running
command_blocks-badge-collapsed_lines =
    { $count ->
        [one] +{ $count } line
       *[other] +{ $count } lines
    }
command_blocks-action-collapse = Collapse
command_blocks-action-expand = Expand
command_blocks-action-copy_cmd = Cmd
command_blocks-action-copy_output = Output
command_blocks-action-rerun = Rerun
command_blocks-action-explain_fix = Explain & Fix
command_blocks-settings-section-general = Command Block Display
command_blocks-settings-enabled-title = Enable Command Blocks
command_blocks-settings-gutter-title = Left Status Stripe
command_blocks-settings-exit_code-title = Show Exit Code Badge
command_blocks-settings-duration-title = Show Execution Duration
command_blocks-settings-timestamp-title = Show Start Timestamp
command_blocks-settings-copy_actions-title = Show Copy Buttons
command_blocks-settings-running-title = Show Running Indicator
command_blocks-settings-section-shell = Shell Integration
command_blocks-settings-shell-copy = Copy Snippet
command_blocks-settings-shell-copied = Copied
command_blocks-settings-shell-auto_card_title = Auto Configure
command_blocks-settings-shell-auto_card_subtitle = Applies to new tabs.
command_blocks-settings-shell-auto_all = Configure All
command_blocks-settings-shell-all_configured = All Configured
command_blocks-settings-shell-summary_counts =
    { $configured }/{ $total ->
        [one] { $total } detected shell configured
       *[other] { $total } detected shells configured
    }
command_blocks-settings-shell-summary_none_detected = No local shells detected.
command_blocks-settings-shell-auto_configure = Auto Configure
command_blocks-settings-shell-update = Update Script
command_blocks-settings-shell-remove = Remove
command_blocks-settings-shell-status-configured = Configured
command_blocks-settings-shell-status-outdated = Update Available
command_blocks-settings-shell-status-manual = Custom OSC 133
command_blocks-settings-shell-status-not_configured = Not Configured
command_blocks-settings-shell-status-file_missing = Profile Not Created
command_blocks-settings-shell-manual_note = Existing OSC 133 integration left untouched.
command_blocks-settings-shell-auto_inject_active_note = Automatic zero-rc-edit shell integration is active for local sessions (Preferences → Terminal). Manual rc-file patching below is only needed when Shell Integration is set to Manual. For remote SSH sessions, enable Remote Shell Integration (In-Memory or Install Remote) in the SSH Host Editor.
command_blocks-settings-shell-feedback-configured = Configured { $targets }.
command_blocks-settings-shell-feedback-updated = Updated { $targets }.
command_blocks-settings-shell-feedback-already = Already up to date.
command_blocks-settings-shell-feedback-manual = Existing integration left unchanged.
command_blocks-settings-shell-feedback-removed = Removed from { $targets }.
command_blocks-settings-shell-feedback-not_installed = No integration found to remove.
command_blocks-settings-shell-feedback-error = Failed to update { $path }: { $error }
command_blocks-settings-shell-open_new_tab = Open New Tab
command_blocks-settings-reset = Reset Defaults
command_blocks-tooltip-refresh_profiles = Refresh Shell Profiles
