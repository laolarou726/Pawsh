# Fluent translation catalog `QuickLaunchKey` (`quick_launch.*`) — English (`en`)
quick_launch-plugin-name = Taskbar & Dock Quick Launch
quick_launch-plugin-description = Publish recent & pinned folders and remote sessions to Windows Taskbar Jump Lists, macOS Dock menus, and Linux desktop quicklists.
quick_launch-tab-title = Quick Launch

# OS Right-Click Menu Labels
quick_launch-os-category-pinned = Pinned
quick_launch-os-category-recent = Recent Sessions
quick_launch-os-category-launch_configs = Launch Configs
quick_launch-os-launch_config-desc = Launch { $name } ({ $tabs } tabs · { $panes } panes)
quick_launch-os-launch_config-desc_with_summary = { $desc } ({ $tabs } tabs · { $panes } panes)
quick_launch-os-task-new_window = New Window
quick_launch-os-task-new_window_desc = Open a new Pawsh terminal window
quick_launch-os-task-new_tab = New Local Tab
quick_launch-os-task-new_tab_desc = Open a new local terminal tab in Pawsh
quick_launch-os-task-clear_history = Clear Recent History

# Settings Tab Sections & Controls
quick_launch-settings-sub-behavior-title = General & Sources
quick_launch-settings-sub-behavior-desc = OS menu toggle, open behavior, entry limit, and tracked session sources
quick_launch-settings-sub-lists-title = Saved Configs & Recent History
quick_launch-settings-sub-lists-desc = Manage workspace launch configs, pinned items, and recent sessions
quick_launch-settings-overview-on = On
quick_launch-settings-overview-off = Off
quick_launch-settings-overview-sources = Sources { $active }/{ $total }
quick_launch-settings-overview-configs =
    { $count ->
        [one] { $count } config
       *[other] { $count } configs
    }
quick_launch-settings-overview-pinned_recent = { $pinned } pinned · { $recent } recent
quick_launch-settings-section-general = TASKBAR & DOCK
quick_launch-settings-enabled-title = Taskbar & Dock History
quick_launch-settings-enabled-subtitle = Show recent folders and sessions in taskbar or dock menu
quick_launch-settings-platform-windows = Windows Taskbar Jump List
quick_launch-settings-platform-macos = macOS Dock Menu & Recents
quick_launch-settings-platform-linux = Linux XDG Desktop Quicklist
quick_launch-settings-platform-flatpak_hint = Flatpak sandbox restricts host menu edits; in-app history still works.
quick_launch-settings-section-behavior = LAUNCH BEHAVIOR & LIMITS
quick_launch-settings-open_behavior-title = Open Action
quick_launch-settings-open_behavior-reuse = New Tab in Active Window
quick_launch-settings-open_behavior-new_window = New Window
quick_launch-settings-max_items-title = Max History Entries
quick_launch-settings-quick_tasks-title = Show Quick Tasks
quick_launch-settings-show_launch_configs-title = Show Launch Configs
quick_launch-settings-section-launch_configs = LAUNCH CONFIGS & WORKSPACES
quick_launch-settings-launch_configs-empty = No launch configs saved yet
quick_launch-settings-launch_configs-save_current = Save Current Layout…
quick_launch-settings-launch_configs-open_tooltip = Open launch config
quick_launch-settings-launch_configs-repo_badge = Project
quick_launch-settings-launch_configs-trusted_badge = Trusted
quick_launch-settings-launch_configs-untrusted_badge = Untrusted
quick_launch-settings-launch_configs-tabs_meta = { $tabs } tabs · { $panes } panes
quick_launch-settings-section-sources = TRACKED SESSION SOURCES
quick_launch-settings-track-local-title = Local Folders & Shells
quick_launch-settings-track-ssh-title = SSH Hosts
quick_launch-settings-track-other-title = Other Transports
quick_launch-settings-section-history = QUICK-LAUNCH HISTORY
quick_launch-settings-history-count = { $count } saved
quick_launch-settings-history-empty-title = No quick-launch history yet
quick_launch-settings-history-pinned = Pinned
quick_launch-settings-history-open_tooltip = Open session
quick_launch-settings-history-pin_tooltip = Pin to menu
quick_launch-settings-history-unpin_tooltip = Unpin entry
quick_launch-settings-history-remove_tooltip = Remove from history
quick_launch-settings-history-clear = Clear
quick_launch-settings-sync_now = Sync Menu
quick_launch-settings-synced_badge = Synced
quick_launch-settings-reset = Reset Defaults
