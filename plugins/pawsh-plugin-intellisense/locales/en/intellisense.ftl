# Fluent translation catalog `IntellisenseKey` (`intellisense.*`) — English (`en`)
intellisense-plugin-name = IntelliSense
intellisense-plugin-description = Command, flag, history, and path completions
intellisense-settings-tab_label = IntelliSense
intellisense-settings-section-general = Completion Behavior
intellisense-settings-section-sources = Suggestion Sources
intellisense-settings-section-external_specs = External Specs & Community Pack
intellisense-settings-section-remote = Remote SSH IntelliSense
intellisense-settings-section-maintenance = History Cache
intellisense-settings-sub-general-title = General & Display
intellisense-settings-sub-general-desc = Enable toggle, trigger mode, min prefix, and parameter hints
intellisense-settings-sub-sources-title = Completion Sources & Remote SSH
intellisense-settings-sub-sources-desc = CLI specs, live context, local paths, and remote SFTP/history
intellisense-settings-sub-specs-title = Fig Specs & Community Pack
intellisense-settings-sub-specs-desc = External JSON specs and SHA-256 verified community pack
intellisense-settings-sub-maintenance-title = History Maintenance
intellisense-settings-sub-maintenance-desc = Reload shell history files or clear the completion index
intellisense-settings-overview-on = On
intellisense-settings-overview-off = Off
intellisense-settings-overview-sources = Sources { $active }/{ $total }
intellisense-settings-overview-specs = { $count } Fig specs
intellisense-settings-overview-pack = Pack v{ $version }
intellisense-settings-enabled-label = Enable IntelliSense
intellisense-settings-trigger_mode-label = Trigger Mode
intellisense-settings-trigger_mode-auto = Auto
intellisense-settings-trigger_mode-manual = Manual (Ctrl+Space)
intellisense-settings-min_prefix-label = Min Trigger Characters
intellisense-settings-max_items-label = Max Visible Suggestions
intellisense-settings-show_descriptions-label = Show Descriptions
intellisense-settings-show_parameter_hints-label = Show Parameter Hints
intellisense-settings-show_parameter_hints-desc = Command syntax and flag hints
intellisense-settings-specs-label = Built-in CLI Commands
intellisense-settings-fig_specs-label = Fig / withfig JSON Specs
intellisense-settings-fig_specs-desc = Load custom JSON specs from completions/ (built-in Rust specs always take priority)
intellisense-settings-fig_specs-count =
    { $total ->
        [one] { $total } external spec loaded
       *[other] { $total } external specs loaded
    } ({ $user } user, { $community } community)
intellisense-settings-fig_specs-loading = Scanning completion specs…
intellisense-settings-fig_specs-errors =
    { $count ->
        [one] { $count } spec file skipped due to errors
       *[other] { $count } spec files skipped due to errors
    }
intellisense-settings-fig_specs-scripts_ignored =
    { $count ->
        [one] { $count } untrusted script generator blocked
       *[other] { $count } untrusted script generators blocked
    }
intellisense-settings-action-reload_specs = Reload Specs
intellisense-settings-action-open_completions_dir = Open Completions Folder
intellisense-settings-community_pack-manifest_label = Community Pack Manifest URL
intellisense-settings-community_pack-manifest_placeholder = https://…/community-specs-manifest.json
intellisense-settings-community_pack-download = Download Community Spec Pack
intellisense-settings-community_pack-update = Update Community Spec Pack
intellisense-settings-community_pack-cancel = Cancel Download
intellisense-settings-community_pack-remove = Remove Pack
intellisense-settings-community_pack-not_installed = Not installed
intellisense-settings-community_pack-installed = v{ $version } • { $count } specs • SHA-256 { $sha }
intellisense-settings-community_pack-status-fetching = Fetching pack manifest…
intellisense-settings-community_pack-status-downloading = Downloading pack ({ $kb } KiB)…
intellisense-settings-community_pack-status-verifying = Verifying SHA-256 checksum…
intellisense-settings-community_pack-status-extracting = Extracting verified JSON specs…
intellisense-settings-community_pack-status-cancelled = Download cancelled
intellisense-settings-community_pack-security_note = SHA-256 verified before extraction; arbitrary shell script generators are never executed
intellisense-settings-filter_by_environment-label = Filter by OS, Distro & PATH
intellisense-settings-filter_by_environment-desc = Match active OS, distro, shell, and PATH
intellisense-settings-enable_live_context-label = Live Context Suggestions
intellisense-settings-enable_live_context-desc = Git refs, SSH hosts, Cargo/npm/Make targets, env vars
intellisense-settings-history-label = Shell History Suggestions
intellisense-settings-paths-label = Local Filesystem Paths
intellisense-settings-remote_paths-label = Remote SSH Filesystem Paths
intellisense-settings-remote_paths-desc = Cached over SFTP
intellisense-settings-remote_path_ttl-label = Remote Path Cache TTL
intellisense-settings-remote_path_ttl-seconds = { $secs }s
intellisense-settings-remote_history-label = Remote Shell History
intellisense-settings-remote_history-desc = Read-only, separate from local history
intellisense-settings-history_count =
    { $count ->
        [one] { $count } history entry indexed
       *[other] { $count } history entries indexed
    }
intellisense-settings-action-reload_history = Reload Shell History
intellisense-settings-action-clear_history = Clear History
intellisense-cmd-trigger-title = Trigger IntelliSense Suggestions
intellisense-cmd-trigger-desc = Open the cursor-anchored completion popup at the active terminal cursor
intellisense-cmd-toggle-title = Toggle IntelliSense
intellisense-cmd-toggle-desc = Enable or disable automatic terminal command IntelliSense
intellisense-cmd-reload_history-title = Reload IntelliSense Shell History
intellisense-cmd-reload_history-desc = Re-index shell history files from bash, zsh, PowerShell, and fish
intellisense-kind-cmd = CMD
intellisense-kind-builtin = SH
intellisense-kind-sub = SUB
intellisense-kind-flag = FLAG
intellisense-kind-arg_value = VAL
intellisense-kind-dir = DIR
intellisense-kind-file = FILE
intellisense-kind-git = GIT
intellisense-kind-target = TASK
intellisense-kind-host = HOST
intellisense-kind-env = ENV
intellisense-kind-hist = HIST
intellisense-kind-path = PATH
intellisense-popup-hint-navigate = Navigate
intellisense-popup-hint-prev = Prev
intellisense-popup-hint-accept = Accept
intellisense-popup-hint-dismiss = Dismiss
intellisense-popup-empty = No suggestions
intellisense-popup-param-required = required
intellisense-popup-param-optional = optional
intellisense-popup-param-hint_badge = PARAM
intellisense-popup-loading = Loading…
intellisense-popup-usage-label = Usage
