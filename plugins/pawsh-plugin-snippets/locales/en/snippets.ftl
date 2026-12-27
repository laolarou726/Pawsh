# Fluent translation catalog `SnippetsKey` (`snippets.*`) — English (`en`)
snippets-plugin-name = Command Snippets
snippets-plugin-description = Reusable command snippets with folders, parameters, and quick run.
snippets-sync-label = Command Snippets
snippets-drawer-title = Snippets
snippets-drawer-subtitle =
    { $count ->
        [one] { $count } snippet
       *[other] { $count } snippets
    }
snippets-drawer-search_placeholder = Search snippets…
snippets-drawer-favorites = Favorites
snippets-drawer-all_snippets = All Snippets
snippets-drawer-uncategorized = Uncategorized
snippets-drawer-folders = FOLDERS
snippets-drawer-new_folder_placeholder = Folder path (e.g. Docker/Logs)…
snippets-drawer-rename_folder_placeholder = New folder path…
snippets-drawer-empty_title = No matching snippets
snippets-drawer-no_session = No active terminal session
snippets-drawer-broadcast_count =
    { $count ->
        [one] { $count } target
       *[other] { $count } targets
    }
snippets-action-new_snippet = New Snippet
snippets-action-quick_run = Quick Run
snippets-action-new_folder = New Folder
snippets-action-rename_folder = Rename Folder
snippets-action-delete_folder = Delete Folder
snippets-action-insert = Insert
snippets-action-execute = Run
snippets-action-broadcast = Broadcast
snippets-action-edit = Edit
snippets-action-delete = Delete
snippets-action-favorite = Toggle Favorite
snippets-action-save = Save
snippets-action-cancel = Cancel
snippets-action-close = Close
snippets-action-clear = Clear
snippets-mode-insert = Insert
snippets-mode-execute = Execute
snippets-mode-broadcast = Broadcast
snippets-mode-host_group = Host Group
snippets-tooltip-host_group = Run on an SSH host group…
snippets-tooltip-import_export = Import or export snippets (YAML / JSON)
snippets-tooltip-group_summary = View last host-group run summary
snippets-tooltip-toggle_drawer = Toggle Snippets Drawer
snippets-tooltip-insert = Insert into active terminal
snippets-tooltip-execute = Run in active terminal
snippets-tooltip-broadcast = Broadcast to all open terminals
snippets-tooltip-quick_run = Open Quick Run Snippet Picker
snippets-tooltip-new_snippet = Create New Snippet
snippets-tooltip-add_folder = Create Folder
snippets-tooltip-rename_folder = Rename Folder
snippets-tooltip-delete_folder = Delete Folder (keeps snippets)
snippets-tooltip-favorite = Pin to Favorites
snippets-tooltip-edit = Edit Snippet
snippets-tooltip-delete = Delete Snippet
snippets-quick_run-title = Quick Run Snippet
snippets-quick_run-subtitle = Enter runs · Shift+Enter inserts
snippets-quick_run-placeholder = Type to search snippets…
snippets-quick_run-vars_badge =
    { $count ->
        [one] { $count } var
       *[other] { $count } vars
    }
snippets-quick_run-empty = No matching snippets
snippets-prompt-title = Fill Snippet Parameters
snippets-prompt-preview = COMMAND PREVIEW
snippets-prompt-remember_defaults = Save as defaults
snippets-prompt-placeholder = Enter value for { $name }…
snippets-prompt-hint_keys = Tab: next field · Enter: confirm · Esc: cancel
snippets-editor-title_new = New Snippet
snippets-editor-title_edit = Edit Snippet
snippets-editor-field-title = Title
snippets-editor-field-folder = Folder Path
snippets-editor-field-tags = Tags
snippets-editor-field-description = Description
snippets-editor-field-command = Command Template
snippets-editor-field-shell = Shell Hint
snippets-editor-field-os = OS Hint
snippets-editor-field-favorite = Favorite
snippets-editor-field-auto_execute = Auto-execute
snippets-editor-placeholder-title = e.g. Tail Docker Container Logs
snippets-editor-placeholder-folder = e.g. Docker/Logs
snippets-editor-placeholder-tags = e.g. docker, logs, debug
snippets-editor-placeholder-description = Optional short explanation…
snippets-editor-placeholder-command = e.g. docker logs -f --tail { "{{" }lines:100{ "}}" } { "{{" }container|Container|app{ "}}" }
snippets-editor-vars_help = Vars: { "{{" }host{ "}}" } { "{{" }user{ "}}" } { "{{" }cwd{ "}}" } · Params: { "{{" }name:def{ "}}" } · Choices: { "{{" }env|choice:dev,prod{ "}}" }
snippets-prompt-choice_hint = Use ←/→ or 1–9 to pick an option · Tab switches field
snippets-prompt-choice_dropdown = { $count } options
snippets-io-title = Import & Export Snippets
snippets-io-tab_export = Export
snippets-io-tab_import = Import
snippets-io-format_label = File Format
snippets-io-scope_label = Export Scope
snippets-io-scope_all = All Snippets
snippets-io-scope_current = Current Filter / Folder
snippets-io-export_count =
    { $count ->
        [one] { $count } snippet ready to export
       *[other] { $count } snippets ready to export
    }
snippets-io-action_choose_export = Save Export File…
snippets-io-action_choose_import = Choose YAML / JSON File…
snippets-io-import_hint = Supports Pawsh YAML (.yaml/.yml) and JSON (.json) files up to 4 MiB.
snippets-io-preview_summary = { $new_count } new · { $conflict_count } conflicts
snippets-io-conflict_mode_label = On Conflict
snippets-io-conflict_skip = Skip
snippets-io-conflict_overwrite = Overwrite
snippets-io-conflict_rename = Rename
snippets-io-action_confirm_import = Import Snippets
snippets-status-exported = Exported { $count } snippet(s) to { $file }
snippets-status-imported = Imported: +{ $added } new, { $overwritten } overwritten, { $renamed } renamed, { $skipped } skipped
snippets-group-confirm_title = Run Snippet on Host Group
snippets-group-select_label = Target SSH Host Group
snippets-group-empty_title = No saved SSH host groups found. Enable the SSH plugin and add SSH hosts first.
snippets-group-targets_header = TARGET HOSTS ({ $count })
snippets-group-session_live = Live session
snippets-group-session_connect = Will connect
snippets-group-concurrency_label = Max Concurrent Hosts
snippets-group-timeout_label = Per-Host Timeout
snippets-group-redact_label = Redact secrets in collected output (P1.5)
snippets-group-hazard_safe = Safe
snippets-group-hazard_caution = Caution
snippets-group-hazard_dangerous = Dangerous
snippets-group-hazard_critical = Critical
snippets-group-checkbox_confirm = I have reviewed every target host and command impact
snippets-group-typed_prompt = Type { $phrase } to confirm execution on protected hosts
snippets-group-action_run =
    Run on { $count ->
        [one] { $count } Host
       *[other] { $count } Hosts
    }
snippets-group-summary_title = Host-Group Execution Summary
snippets-group-search_placeholder = Filter hosts or output…
snippets-group-filter_all = All
snippets-group-filter_succeeded = Succeeded
snippets-group-filter_failed = Failed
snippets-group-filter_running = Running
snippets-group-action_cancel_run = Cancel Run
snippets-group-action_retry_failed = Retry Failed
snippets-group-action_copy_report = Copy Report
snippets-group-action_export_report = Export Report…
snippets-group-action_export_md = Export Markdown…
snippets-group-action_export_json = Export JSON…
snippets-group-status_pending = Pending
snippets-group-status_running = Running
snippets-group-status_ok = OK
snippets-group-status_failed = Failed
snippets-group-status_timed_out = Timed Out
snippets-group-status_cancelled = Cancelled
snippets-group-exit_code = exit { $code }
snippets-group-status_saved_report = Saved report to { $file }
snippets-err-open_save_dialog = Failed to open save dialog: { $err }
snippets-err-open_file_picker = Failed to open file picker: { $err }
snippets-group-redacted_badge =
    { $count ->
        [one] { $count } secret redacted
       *[other] { $count } secrets redacted
    }
snippets-group-status_copied = Host-group execution report copied to clipboard
snippets-group-status_no_output = (no output)
snippets-editor-err-title_required = Snippet title cannot be empty.
snippets-editor-err-command_required = Command template cannot be empty.
snippets-shell-any = Any
snippets-shell-posix = sh
snippets-shell-bash = Bash
snippets-shell-zsh = Zsh
snippets-shell-fish = Fish
snippets-shell-powershell = PowerShell
snippets-shell-cmd = CMD
snippets-os-any = Any
snippets-os-linux = Linux
snippets-os-macos = macOS
snippets-os-windows = Windows
snippets-status-inserted = Inserted "{ $title }"
snippets-status-executed = Executed "{ $title }"
snippets-status-broadcasted =
    Broadcast "{ $title }" to { $count ->
        [one] { $count } terminal
       *[other] { $count } terminals
    }
snippets-status-no_targets = No active terminal
snippets-status-folder_created = Folder "{ $path }" created
snippets-status-folder_renamed = Folder renamed to "{ $path }"
snippets-status-folder_deleted = Folder "{ $path }" removed
