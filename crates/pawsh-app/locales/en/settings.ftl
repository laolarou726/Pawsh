# Fluent translation catalog `AppSettingsKey` (`core.*`) — English (`en`)

# Preferences modal header subtitles
core-subtitle-core_mode = { $theme } · Core Mode
core-subtitle-one_plugin = { $theme } · 1 plugin active
core-subtitle-many_plugins = { $theme } · { $count } plugins active
core-subtitle-plugins =
    { $theme } · { $count ->
        [0] Core Mode
        [one] { $count } plugin active
       *[other] { $count } plugins active
    }

# Preferences navigation rail groups & built-in tabs
core-prefs-group-general = GENERAL
core-prefs-group-appearance = APPEARANCE
core-prefs-group-ai_agents = AI & AGENTS
core-prefs-group-tools = TERMINAL TOOLS
core-prefs-group-workflow = WORKFLOW & SYNC
core-prefs-group-ssh_transfers = SSH & TRANSFERS
core-prefs-group-protocols = PROTOCOLS & SECURITY
core-prefs-group-extensions = EXTENSIONS
core-prefs-nav-expand_group = Expand group
core-prefs-nav-collapse_group = Collapse group
core-prefs-layout-label = Layout
core-prefs-layout-flat = Flat
core-prefs-layout-sub_menu = Sub-menu
core-prefs-layout-flat_tip = Show all sections of a category stacked in one scrollable page
core-prefs-layout-sub_menu_tip = Browse categories via a macOS-style secondary sub-menu before drilling into a topic
core-prefs-submenu-back_tip = Back to { $category }
core-prefs-submenu-hint = Choose a topic above to configure its settings, or switch to Flat view in the header to see all sections together.
core-prefs-submenu-status_on = On
core-prefs-submenu-status_off = Off
core-prefs-submenu-installed_count =
    { $count ->
        [one] { $count } installed
       *[other] { $count } installed
    }
core-tab-about = About
core-tab-ai_mcp = AI & MCP
core-tab-keybindings = Keybindings
core-tab-workspace = Workspace & Window
core-tab-desc-terminal = Profiles, shell integration, fonts, cursor, input, bell, command history, and logs
core-tab-desc-keybindings = Search, record, unbind, and resolve shortcut conflicts
core-tab-desc-workspace = Language, UI scaling, titlebar, window behavior, close confirmation, sessions, and Quake visor
core-tab-desc-plugins = Enable built-in features or install external WASM & Lua extensions
core-tab-desc-about = Version info, updates, release notes, and settings backup or reset
core-tab-desc-ai_mcp = Local Pawsh MCP server bridge for external AI clients and coding agents
core-ai_mcp-fallback_notice = The built-in AI Assistant plugin is currently inactive. You can still control the local Pawsh MCP server bridge here so external AI tools can connect with approval.

# In-page sub-category filters for multi-section built-in tabs
core-term-cat-all = All
core-term-cat-general = General & Shell
core-term-cat-general_desc = Default shell profile, starting working folder, and automatic shell integration
core-term-cat-display = Fonts & Cursor
core-term-cat-display_desc = Font fallback chain, size, line height, OpenType ligatures, cursor, and output display
core-term-cat-input = Input & Bell
core-term-cat-input_desc = Keyboard, mouse & clipboard actions, multi-line paste safety, and visual or audio bell
core-term-cat-history = History & Emulation
core-term-cat-history_desc = Scrollback buffer size, command history & ghost text, TERM emulation, and contrast
core-term-cat-system = System & Logs
core-term-cat-system_desc = Session title, file logging directory, setup wizard, and backup shortcut
core-ws-cat-all = All
core-ws-cat-interface = Interface & Chrome
core-ws-cat-interface_desc = Interface language, UI scaling, density, preferences layout, titlebar buttons, and panel docks
core-ws-cat-window = Window & Sessions
core-ws-cat-window_desc = Session & scrollback restore, startup window size, close confirmation, tab location, always-on-top, and tray
core-ws-cat-quake = Quake Visor
core-ws-cat-quake_desc = Quake drop-down visor edge, dimensions, monitor target, blur auto-hide, and layout presets
core-ws-quake-disabled_hint = Enable Quake Drop-Down above to configure visor options.
core-plugins-sub-builtin_desc = Enable, disable, and filter Pawsh's built-in modules for appearance, workflow, and remote transports
core-plugins-sub-external_desc = Install, update, and manage external WASM & Lua extensions, catalogs, and capabilities
core-about-cat-all = All
core-about-cat-updates = Updates & Release Notes
core-about-cat-updates_desc = Release notes, update channel, automatic check schedule, and skipped version settings
core-about-cat-backup = Backup & Reset
core-about-cat-backup_desc = Export or import portable settings bundles (.zip) with diff preview, or reset all settings
core-about-cat-info = Build & Links

# Sub-menu Level-1 overview summaries & live row badges
core-term-overview-profile = Profile
core-term-overview-font = Font
core-term-overview-scrollback = Scrollback
core-term-overview-shell = Shell Integration
core-term-badge-bell_off = Bell Off
core-term-badge-bell_visual = Visual Bell
core-term-badge-bell_sound = Audio Bell
core-term-badge-bell_both = Visual + Audio
core-term-badge-paste_guard = Paste Guard
core-term-badge-log_off = Logs Off
core-term-badge-scrollback_k = { $lines } lines
core-term-badge-shell_prefix = Shell: { $mode }
core-ws-overview-scale = Scale & Density
core-ws-overview-restore = Session Restore
core-ws-overview-quake = Quake Visor
core-ws-overview-language = Language
core-ws-badge-restore_on = Restore On
core-ws-badge-restore_off = Restore Off
core-plugins-overview-builtin = Built-in Modules
core-plugins-overview-external = External Extensions
core-plugins-overview-faulted =
    { $count ->
        [one] { $count } faulted
       *[other] { $count } faulted
    }
core-plugins-overview-core_only = Core Only
core-about-channel_label = Update Channel
core-about-channel_auto = { $channel } · Auto
core-about-channel_manual = { $channel } · Manual
core-about-schema_badge = Schema v{ $version }
core-about-release_date = Released { $date }

# Generic settings action
core-action-apply = Apply

# Language section
core-language-section = INTERFACE LANGUAGE
core-language-auto_hint = Auto ({ $locale })

# Default local terminal profile & profile switcher popover
core-profiles-section = DEFAULT TERMINAL PROFILE
core-profiles-popover_title = TERMINAL PROFILES
core-profiles-auto_default = Auto (System Default)
core-profiles-source-wt = Windows Terminal · { $count }
core-profiles-source-system = System · { $count }
core-profiles-refresh = Refresh
core-profiles-manage = Configure Default Profile…
core-profiles-empty = No local profiles detected
core-profiles-appearance-customize = Customize Profile Appearance
core-profiles-appearance-title = Profile Appearance · { $name }
core-profiles-appearance-custom_badge = Custom
core-profiles-appearance-save = Save Appearance
core-profiles-appearance-cancel = Cancel
core-profiles-appearance-bg_picker_prompt = Choose Terminal Background Image

# New local session starting working folder
core-working_dir-section = NEW SESSION WORKING FOLDER
core-working_dir-mode-label = Starting Folder
core-working_dir-mode-profile_default = Default
core-working_dir-mode-reuse_current = Current
core-working_dir-mode-custom = Custom
core-working_dir-mode-ask = Ask
core-working_dir-mode-desc-profile_default = Use the selected profile or shell default directory
core-working_dir-mode-desc-reuse_current = Reuse the active local terminal tab's current working folder
core-working_dir-mode-desc-custom = Start new local terminal sessions in the custom folder below
core-working_dir-mode-desc-ask = Prompt with the folder picker whenever creating a new local session
core-working_dir-custom-label = Custom Working Folder
core-working_dir-custom-placeholder = Path to starting folder…
core-working_dir-browse = Browse…
core-working_dir-reset = Clear
core-working_dir-picker_prompt = Choose Default Working Folder
core-working_dir-saved = Saved custom working folder
core-working_dir-cleared = Cleared custom working folder
core-working_dir-invalid = Folder does not exist: { $path }

# Automatic shell-integration injection & legacy rc-patch migration
core-shell_integration-section = SHELL INTEGRATION
core-shell_integration-mode-label = Injection Mode
core-shell_integration-mode-auto = Auto
core-shell_integration-mode-manual = Manual
core-shell_integration-mode-off = Off
core-shell_integration-mode-desc-auto = Injects OSC 133/7/1337 at spawn without editing rc files (new tabs)
core-shell_integration-mode-desc-manual = Skip automatic injection; configure shell rc files manually
core-shell_integration-mode-desc-off = Disable shell integration for new local tabs
core-shell_integration-legacy-label = Legacy RC-File Patches
core-shell_integration-legacy-subtitle = Detect and remove old Pawsh OSC 133 blocks from shell rc files
core-shell_integration-legacy-scan_btn = Scan RC Files
core-shell_integration-legacy-rescan_btn = Rescan
core-shell_integration-legacy-scanning = Scanning…
core-shell_integration-legacy-remove_btn = Remove Old RC Patches
core-shell_integration-legacy-removing = Removing…
core-shell_integration-legacy-none_found = No legacy Pawsh rc-file patches found.
core-shell_integration-legacy-found_summary =
    { $count ->
        [one] Found { $count } rc file with an old Pawsh patch ready for safe removal.
       *[other] Found { $count } rc files with old Pawsh patches ready for safe removal.
    }
core-shell_integration-legacy-malformed_badge = Unclosed marker (skipped)
core-shell_integration-legacy-lines_badge =
    { $lines ->
        [one] { $lines } line
       *[other] { $lines } lines
    }
core-shell_integration-legacy-removed = Cleanly removed old Pawsh patches from { $files }. All other settings were preserved.
core-shell_integration-legacy-error = Could not update { $path }: { $error }

# Font fallback chain, typography & OpenType ligatures/features
core-font-section = FONTS
core-font-input_placeholder = Add custom font family…
core-font-add = Add
core-font-group-icon = Icon Font
core-font-group-mono = Monospace
core-font-group-cjk = Chinese / CJK
core-font-specimen-title = PREVIEW
core-font-role-primary = Primary
core-font-role-icon = Icon
core-font-role-cjk = CJK
core-font-role-emoji = Emoji
core-font-role-fallback = Fallback
core-font-size_section = Font Size
core-font-line_height_section = Line Height
core-font-typography_section = TYPOGRAPHY & LIGATURES
core-font-ligatures = Font Ligatures
core-font-opentype_features = OpenType Features
core-font-feature-calt = Contextual Alternates
core-font-feature-liga = Standard Ligatures
core-font-feature-ss01 = Stylistic Set 01
core-font-feature-ss02 = Stylistic Set 02
core-font-feature-zero = Slashed Zero
core-font-feature-cv01 = Character Variant 01
core-font-feature-dlig = Discretionary Ligatures

# Cursor style & blink
core-cursor-section = CURSOR
core-cursor-style_section = Cursor Shape
core-cursor-shape-block = Block
core-cursor-shape-beam = Beam
core-cursor-shape-underline = Underline
core-cursor-blink_section = Blink Style
core-cursor-blink_rate_section = Blink Rate
core-output_display-section = OUTPUT DISPLAY

# Terminal behavior toggles
core-toggle-bold_as_bright = Bold as Bright
core-toggle-show_line_timestamps = Show Output Timestamps
core-toggle-show_line_timestamps_desc = Display [HH:MM:SS] on the left of each output line for local and remote sessions (auto-hidden in full-screen TUI apps)
core-toggle-copy_on_select = Copy on Select
core-toggle-smart_ctrl_c = Smart Ctrl+C
core-toggle-smart_ctrl_c_desc = Copy when selected, otherwise send SIGINT
core-toggle-ctrl_v_paste = Paste with Ctrl+V
core-toggle-osc52_clipboard = Allow OSC 52 Clipboard Write
core-toggle-show_running_command_in_title = Show Running Command in Title

# Keyboard / macOS Option-as-Alt
core-keyboard-section = KEYBOARD
core-keyboard-option_as_alt-label = Use Option as Meta/Alt
core-keyboard-option_as_alt-off = Off
core-keyboard-option_as_alt-left = Left
core-keyboard-option_as_alt-right = Right
core-keyboard-option_as_alt-both = Both
core-keyboard-option_as_alt-desc-none = Compose macOS layout characters (@, €, [, ], \, |, ~) and dead-key accents
core-keyboard-option_as_alt-desc-left = Left Option sends Meta/Alt escape sequences; Right Option composes layout characters (requires hardware Option flags)
core-keyboard-option_as_alt-desc-right = Right Option sends Meta/Alt escape sequences; Left Option composes layout characters (requires hardware Option flags)
core-keyboard-option_as_alt-desc-both = Both Option keys send Meta/Alt escape sequences (ESC + key or Kitty CSI u Alt modifier)
core-keyboard-auto_switch_ime-label = Auto-Switch IME to English
core-keyboard-auto_switch_ime-desc = Automatically switch the system input method to English / ASCII mode when focusing the terminal area

# Clipboard & mouse + OSC 52 read policy
core-clipboard-section = CLIPBOARD & MOUSE
core-clipboard-right_click_label = Right-Click Behavior
core-clipboard-right_click-context_menu = Context Menu
core-clipboard-right_click-quick_copy_paste = Quick Copy / Paste
core-clipboard-right_click-paste = Paste
core-clipboard-middle_click_label = Middle-Click Behavior
core-clipboard-middle_click-off = Off
core-clipboard-middle_click-paste = Paste
core-clipboard-middle_click-context_menu = Context Menu
core-clipboard-click_move_cursor_label = Click to Move Cursor
core-clipboard-click_move_cursor-off = Off
core-clipboard-click_move_cursor-alt_click = Alt+Click
core-clipboard-click_move_cursor-option_click = Option+Click
core-clipboard-click_move_cursor-click = Click
core-clipboard-read_policy-label = Clipboard Read Policy
core-clipboard-read_policy-disabled = Disabled
core-clipboard-read_policy-prompt = Prompt
core-clipboard-read_policy-allow = Allow

# Multi-line paste safety settings
core-paste_safety-section = MULTI-LINE PASTE
core-paste_safety-confirm_multiline = Confirm Multi-Line Paste
core-paste_safety-threshold_label = Line Threshold
core-paste_safety-lines =
    { $count ->
        [one] { $count } line
       *[other] { $count } lines
    }
core-paste_safety-skip_bracketed = Skip in Bracketed Paste Mode
core-paste_safety-always_protected = Always Confirm in Protected Environments

# Bell settings (visual + audio)
core-audio_bell-section = BELL
core-bell-visual_bell-title = Visual Bell
core-bell-visual_bell-subtitle = Briefly highlight the terminal pane border when a bell (BEL) is received
core-audio_bell-mode_label = Sound
core-audio_bell-mode-off = Off
core-audio_bell-mode-system = System
core-audio_bell-mode-custom = Custom
core-audio_bell-custom_file = Custom Sound File
core-audio_bell-path_placeholder = /path/to/bell.wav

# Window settings
core-window-section = SESSION TITLE
core-window-close_behavior_label = On Close with Active Sessions
core-window-close_behavior-confirm = Ask for Confirmation
core-window-close_behavior-exit_now = Exit Immediately

# Scrollback
core-scrollback-section = SCROLLBACK HISTORY
core-scrollback-lines =
    { $count ->
        [one] { $count } line
       *[other] { $count } lines
    }

# Application logging
core-logging-section = APPLICATION LOGGING
core-logging-enabled = File Logging
core-logging-level-error = Error
core-logging-level-warn = Warn
core-logging-level-info = Info
core-logging-level-debug = Debug
core-logging-level-trace = Trace
core-logging-dir_label = Log directory
core-logging-dir_placeholder = Default log directory
core-logging-dir_browse = Browse…
core-logging-dir_picker_prompt = Select Log Directory
core-logging-dir_reset = Reset to Default
core-logging-dir_switched_live = Log directory updated live (no restart required).
core-logging-dir_reset_live = Reset to default log directory (active now).
core-logging-dir_invalid = Cannot use this log directory ({ $error }). Keeping current directory.
core-logging-dir_fallback_warning = Configured log directory "{ $path }" is unavailable ({ $error }); using default directory.

# Setup wizard (OOBE launcher) & quick links
core-oobe-section = SETUP WIZARD
core-oobe-desc = Choose theme, font, default shell, and plugins
core-oobe-run_btn = Run Setup Wizard
core-quick_link-backup-title = Settings Backup & Reset
core-quick_link-backup-desc = Export or import settings bundles (.zip), or restore defaults in About → Backup & Reset
core-quick_link-backup-btn = Open Backup & Reset

# About & Updates tab and notifications
core-about-tagline = Terminal emulator and SSH client
core-about-info_section = BUILD & ENVIRONMENT
core-about-whats_new_section = WHAT'S NEW
core-about-full_changelog = Full Changelog
core-about-release_notes_empty = No release notes embedded for this build.
core-about-copy_info = Copy Info
core-about-version = Version
core-about-target = Target
core-about-distribution = Distribution
core-about-plugins = Plugins
core-about-plugins_active = { $active } / { $total } active
core-about-plugins_pure_core = Core Only
core-about-license = License
core-about-license_value = MIT License
core-about-link-website = Website
core-about-link-github = GitHub
core-about-link-releases = Releases
core-about-link-issues = Report Issue
core-updates-badge_available = v{ $version } available
core-updates-badge_ready = Ready to install
core-updates-badge_installing = Installing…
core-updates-idle_desc = Check GitHub Releases for updates
core-updates-checking = Checking GitHub Releases…
core-updates-up_to_date = You're up to date
core-updates-last_checked = Last checked: { $time }
core-updates-check_now = Check for Updates
core-updates-available_title = Update available: v{ $current } → v{ $latest }
core-updates-prerelease_badge = BETA
core-updates-sha_present = SHA-256 verified manifest
core-updates-sha_missing = Checksum missing
core-updates-download_btn = Download Update
core-updates-release_notes = Release Notes
core-updates-skip_version = Skip Version
core-updates-downloading = Downloading v{ $version }…
core-updates-ready_title = v{ $version } Ready to Install
core-updates-install_restart = Install & Restart
core-updates-prepare_manual = Prepare Update
core-updates-reveal_file = Reveal File
core-updates-copy_command = Copy Command
core-updates-installing = Installing v{ $version } and restarting…
core-updates-error_prefix = Update error: { $error }
core-updates-retry = Retry
core-updates-open_releases = Open GitHub Releases
core-updates-repo_label = Source: github.com/{ $repo }
core-updates-auto_check = Automatic Update Checks
core-updates-channel-section = Release Channel
core-updates-channel-stable = Stable
core-updates-channel-prerelease = Beta
core-updates-interval-section = Check Frequency
core-updates-interval-6h = Every 6h
core-updates-interval-24h = Daily
core-updates-interval-168h = Weekly
core-updates-skipped_hint = Skipped v{ $version }
core-updates-clear_skipped = Clear
core-updates-toast_message = Pawsh v{ $version } is available
core-updates-toast_action = Update
core-updates-install_kind-windows_installer = Windows Installer
core-updates-install_kind-windows_portable = Windows Portable
core-updates-install_kind-macos_app = macOS App Bundle
core-updates-install_kind-linux_appimage = Linux AppImage
core-updates-install_kind-linux_tarball = Linux Tarball
core-updates-install_kind-linux_flatpak = Linux Flatpak
core-updates-install_kind-linux_rpm = Linux RPM Package
core-updates-install_kind-linux_deb = Linux Debian Package
core-updates-install_kind-linux_aur = Linux AUR Package
core-updates-install_kind-linux_nix = Linux Nix Flake
core-updates-pkg_managed-badge = Package Manager
core-updates-install_kind-development = Development Build
core-updates-install_kind-manual = Manual Install

# Plugins tab
core-plugins-section = INSTALLED PLUGINS
core-plugins-summary-core_only = 0 of { $total } active
core-plugins-summary-active = { $active } of { $total } active
core-plugins-pure_core-title = No Optional Plugins
core-plugins-pure_core-desc = This build includes core terminal features only.
core-plugins-error_prefix = Error: { $reason }
core-plugins-cap-transport = Transport
core-plugins-cap-layout = Layout
core-plugins-cap-sidebar = Sidebar
core-plugins-cap-status_bar = Status Bar
core-plugins-cap-overlay = Overlay
core-plugins-cap-themes = Themes
core-plugins-cap-window_fx = Window FX
core-plugins-cap-motion = Motion
core-plugins-cap-settings = Settings
core-plugins-cap-terminal_bar = Terminal Bar
core-plugins-cap-pane_overlay = Pane Overlay
core-plugins-cap-workspace_view = Workspace View
core-plugins-cap-highlighter = Highlighter
core-plugins-cap-env_isolation = Env Isolation
core-plugins-cap-file_drop = File Drop
core-plugins-cap-services = Services
core-plugins-cat-transport = Transport
core-plugins-cat-layout = Layout
core-plugins-cat-appearance = Appearance
core-plugins-cat-chrome = Interface
core-plugins-cat-navigation = Navigation
core-plugins-cat-utility = Utility
core-plugins-search_placeholder = Search plugins…
core-plugins-clear_search = Clear Search
core-plugins-filter-all = All
core-plugins-group-appearance = Appearance
core-plugins-group-productivity = Productivity
core-plugins-group-remote = Remote & Transports
core-plugins-group-workspace = Workspace
core-plugins-group-count = { $active } / { $total }
core-plugins-no_matches = No matching plugins
core-plugins-no_matches_desc = Try another search term or switch categories.
core-plugins-reset_filters = Reset Filters

# Settings icon-button tooltips
core-tooltip-close = Close
core-tooltip-font_move_up = Move Up
core-tooltip-font_move_down = Move Down
core-tooltip-font_remove = Remove Font
core-tooltip-decrease = Decrease
core-tooltip-increase = Increase
core-tooltip-clear = Clear

# Keybindings editor
core-keybindings-section = KEYBOARD SHORTCUTS
core-keybindings-reset_all = Reset All
core-keybindings-conflict_banner =
    { $count ->
        [one] { $count } shortcut conflict
       *[other] { $count } shortcut conflicts
    }
core-keybindings-search_placeholder = Search shortcuts…
core-keybindings-clear_search = Clear Search
core-keybindings-filter-all = All
core-keybindings-filter-customized = Customized
core-keybindings-filter-conflicts = Conflicts
core-keybindings-recording_title = Recording Shortcut
core-keybindings-recording_hint = Press keys for { $action } · Esc to cancel
core-keybindings-press_keys = Press keys…
core-keybindings-record = Record
core-keybindings-cancel_record = Cancel
core-keybindings-unbind = Unbind Shortcut
core-keybindings-unbound_label = Unbound
core-keybindings-reset = Reset to Default
core-keybindings-badge-conflict = Conflict
core-keybindings-badge-custom = Custom
core-keybindings-badge-unbound = Unbound
core-keybindings-empty = No matching shortcuts

# Workspace & Window settings tab
# Workspace & Window tab
core-workspace-section-ui_scale = INTERFACE SCALING & DENSITY
core-workspace-ui_scale-title = Overall UI Scale
core-workspace-ui_scale-desc = Scales chrome, status bar, settings, tooltips, and command block action pills independently of terminal font size
core-workspace-ui_scale-reset = Reset (100%)
core-workspace-ui_density-title = Interface Density
core-workspace-ui_density-desc = Choose Comfortable for generous spacing or Compact for tighter bars, controls, and dialogs
core-workspace-ui_density-comfortable = Comfortable
core-workspace-ui_density-compact = Compact
core-workspace-settings_layout-title = Preferences Navigation Layout
core-workspace-settings_layout-desc = Choose Flat to scroll all sections in a category, or Sub-menu for macOS System Settings-style drill-down navigation
core-workspace-section-titlebar_buttons = TITLEBAR BUTTONS
core-workspace-titlebar_buttons-search_title = Titlebar Buttons
core-workspace-titlebar_buttons-left_title = Left Area
core-workspace-titlebar_buttons-right_title = Right Area
core-workspace-titlebar_buttons-desc = Toggle individual titlebar buttons (Preferences stays visible)
core-workspace-titlebar_buttons-show_all = Show All
core-workspace-titlebar_buttons-hide_tip = Shown in titlebar — click to hide
core-workspace-titlebar_buttons-show_tip = Hidden from titlebar — click to show
core-workspace-section-session = WORKSPACE RESTORATION
core-workspace-restore-title = Restore Workspace on Startup
core-workspace-restore_bounds-title = Restore Window Bounds
core-workspace-closed_history-title = Closed Tab History
core-workspace-section-startup_size = STARTING WINDOW SIZE
core-workspace-startup_size-mode_label = Startup Size
core-workspace-startup_size-mode-remember = Remember Last
core-workspace-startup_size-mode-custom = Custom
core-workspace-startup_size-mode-maximized = Maximized
core-workspace-startup_size-dimensions_label = Default Size (px)
core-workspace-startup_size-width_placeholder = Width
core-workspace-startup_size-height_placeholder = Height
core-workspace-startup_size-use_current = Use Current Size
core-workspace-startup_size-apply_now = Apply Now
core-workspace-startup_size-reset = Reset
core-workspace-startup_size-memorized = Memorized: { $width } × { $height } px
core-workspace-startup_size-memorized_max = Memorized: { $width } × { $height } px (Maximized)
core-workspace-startup_size-not_memorized = Memorizes automatically when you resize the window
core-workspace-startup_size-current = Current window: { $width } × { $height } px
core-workspace-section-window = WINDOW MODES
core-workspace-active_sessions_display-title = Active Sessions Location
core-workspace-active_sessions_display-top_tab = Top Tab Bar
core-workspace-active_sessions_display-left_list = Left Sidebar
core-workspace-active_sessions_display-both = Both
core-workspace-always_on_top-title = Always on Top
core-workspace-minimize_to_tray-title = Minimize to System Tray
core-workspace-section-quake = QUAKE DROP-DOWN WINDOW
core-workspace-quake-enabled-title = Enable Quake Drop-Down
core-workspace-quake-enabled-subtitle = Toggle with Ctrl+`
core-workspace-quake-edge-label = Screen Edge
core-workspace-quake-edge-top = Top
core-workspace-quake-edge-bottom = Bottom
core-workspace-quake-edge-left = Left
core-workspace-quake-edge-right = Right
core-workspace-quake-height-label = Window Size
core-workspace-quake-width-label = Cross Span
core-workspace-quake-margin-label = Edge Margin
core-workspace-quake-monitor-label = Monitor
core-workspace-quake-monitor-active = Active
core-workspace-quake-monitor-primary = Primary
core-workspace-quake-monitor-custom = Custom
core-workspace-quake-hide_on_blur-title = Hide on Focus Loss
core-workspace-quake-hide_dock_icon-title = Hide Dock Icon
core-workspace-quake-hide_dock_icon-desc = Hide from macOS Dock & Cmd+Tab while Quake mode is active (also floats over full-screen apps)
core-workspace-section-mcp_server = MCP SERVER (EXTERNAL AGENTS)
core-workspace-mcp_server-enabled-title = Enable Pawsh MCP Server (pawsh mcp)
core-workspace-mcp_server-enabled-desc = Local IPC bridge for external MCP clients (every call requires approval)
core-workspace-section-quake_layout = QUAKE UI LAYOUT
core-workspace-quake-preset-label = Layout Preset
core-workspace-quake-preset-standard = Standard
core-workspace-quake-preset-bottom_tabs = Bottom Tabs
core-workspace-quake-preset-minimal = Minimal
core-workspace-quake-preset-zen = Zen
core-workspace-quake-swap_bars-title = Swap Tab Bar & Status Bar
core-workspace-quake-compact_bars-title = Compact Chrome Bars
core-workspace-quake-tab_bar-label = Tab Bar
core-workspace-quake-tab_bar-always = Always
core-workspace-quake-tab_bar-multi = 2+ Tabs
core-workspace-quake-tab_bar-hidden = Hidden
core-workspace-quake-status_bar-label = Status Bar
core-workspace-quake-status_bar-full = Full
core-workspace-quake-status_bar-minimal = Minimal
core-workspace-quake-status_bar-hidden = Hidden
core-workspace-quake-hide_window_controls-title = Hide Window Controls
core-workspace-quake-hide_toolbar_actions-title = Hide Toolbar Actions
core-workspace-quake-hide_sidebars-title = Hide Sidebars & Drawers
core-workspace-quake-hide_accessory_bars-title = Hide Accessory Bars

# Global Preferences search
core-prefs-search-placeholder = Search settings…
core-prefs-search-clear = Clear search
core-prefs-search-results_tab = Search Results
core-prefs-search-results_heading =
    { $count ->
        [one] { $count } result
       *[other] { $count } results
    } for "{ $query }"
core-prefs-search-truncated_hint = Showing top { $shown } of { $total } matches — type more to narrow down
core-prefs-search-empty-title = No matching settings
core-prefs-search-empty-desc = Try different keywords, a tab name, an option label, or a shortcut.
core-prefs-search-reset_btn = Clear Search
core-prefs-search-scope-all = All
core-prefs-search-scope-settings = Settings
core-prefs-search-scope-keybindings = Keybindings
core-prefs-search-scope-plugins = Plugins
core-prefs-search-back_to_results = Back to results
core-prefs-search-matched_prefix = Matched:
core-prefs-search-plugin_active = Active
core-prefs-search-plugin_inactive = Inactive
core-prefs-search-open_hint = Open
core-prefs-search-matched_section = Matched: { $title }
core-prefs-search-dismiss_highlight = Dismiss highlight
core-prefs-search-kbd_hint = ↑↓ Navigate · Enter Open · Esc Close

# Core Terminal -> Command History & Ghost Text settings (P2.4)
core-history-section = COMMAND HISTORY & GHOST TEXT
core-history-enabled-title = Record Command History
core-history-enabled-subtitle = Store completed OSC 133 commands locally with automatic secret redaction
core-history-ghost_text-title = Fish-Style Ghost Text Suggestions
core-history-ghost_text-subtitle = Show dimmed inline suffix after cursor (Right/End to accept, Alt+Right for next word)
core-history-ctrl_r_mode-title = Ctrl+R Behavior
core-history-ctrl_r_mode-subtitle = Intercept Ctrl+R for Pawsh's fuzzy history search, or pass through to your shell
core-history-ctrl_r_mode-intercept = Pawsh Search
core-history-ctrl_r_mode-off = Shell Native
core-history-ignore_space-title = Ignore Leading Space
core-history-ignore_space-subtitle = Skip recording commands whose raw input starts with a space character
core-history-max_entries-title = History Retention Cap
core-history-max_entries-subtitle = Automatically prune oldest entries when this limit is exceeded
core-history-exclude-title = Exclude Regex Patterns
core-history-exclude-subtitle = Commands matching any pattern below are never saved (secrets are always redacted automatically)
core-history-exclude-placeholder = Add regex pattern (e.g. ^mysql\s+-p)…
core-history-exclude-add = Add
core-history-clear-title = Clear Local History
core-history-clear-subtitle =
    { $count ->
        [one] { $count } command stored locally
       *[other] { $count } commands stored locally
    }
core-history-clear-button = Clear History…

# Terminal Emulation, Selection & Readability (P2.5)
core-terminal-emulation-section = EMULATION & READABILITY
core-terminal-emulation-term-title = Terminal Type (TERM)
core-terminal-emulation-term-desc = Advertised to local PTY and SSH sessions (embedded pawsh terminfo supported)
core-terminal-emulation-term-placeholder = xterm-256color
core-terminal-emulation-word_separators-title = Word Separators
core-terminal-emulation-word_separators-desc = Characters that delimit words on double-click selection
core-terminal-emulation-word_separators-reset = Reset
core-terminal-emulation-ambiguous_width-title = East Asian Ambiguous Width
core-terminal-emulation-ambiguous_width-desc = Cell width for ambiguous Unicode characters (α, ─, ★, …)
core-terminal-emulation-ambiguous_width-narrow = Narrow (1)
core-terminal-emulation-ambiguous_width-wide = Wide (2)
core-terminal-emulation-minimum_contrast-title = Minimum Contrast
core-terminal-emulation-minimum_contrast-desc = Auto-adjust foreground colors to meet WCAG luminance contrast floors
core-terminal-emulation-minimum_contrast-off = Off
core-terminal-emulation-minimum_contrast-aa = 4.5 AA
core-terminal-emulation-minimum_contrast-aaa = 7.0 AAA
core-terminal-emulation-experimental_bidi-title = Experimental Bidi / RTL
core-terminal-emulation-experimental_bidi-desc = Per-row UAX #9 visual reordering for Hebrew and Arabic scripts

# Workspace Scrollback Persistence (P2.5)
core-workspace-persist_scrollback-title = Persist Scrollback on Restore
core-workspace-persist_scrollback-desc = Save compressed per-pane scrollback history for workspace restore
core-workspace-scrollback_max_lines-title = Saved Scrollback Limit
core-workspace-encrypt_scrollback-title = Encrypt Scrollback at Rest
core-workspace-encrypt_scrollback-desc = Encrypt saved scrollback with AES-256-GCM using an OS keychain key

# Workspace Side Panel Positions (Left / Right) (P5.7)
core-workspace-section-panel_positions = PANEL POSITIONS (LEFT / RIGHT)
core-workspace-panel_positions-search_title = Plugin Side-Panel Dock Positions
core-workspace-panel_positions-desc = Dock each active side-panel plugin on the left or right edge
core-workspace-panel_positions-reset = Reset Defaults
core-workspace-panel_positions-empty = No side-panel plugins are currently active
core-workspace-panel_positions-left = Left
core-workspace-panel_positions-right = Right

# About / Advanced: Settings Export, Import Preview Diff, and Reset All Settings (P6.4)
core-about-settings_bundle-section = BACKUP & RESET
core-about-settings_bundle-title = Settings Backup & Portability
core-about-settings_bundle-desc = Export or import settings (.zip, secrets excluded), or reset to defaults.
core-about-settings_bundle-export = Export Settings…
core-about-settings_bundle-import = Import Settings…
core-about-settings_bundle-reset = Reset All Settings…
core-about-settings_bundle-import_modal-title = Import Settings Preview
core-about-settings_bundle-import_modal-meta = Exported from Pawsh v{ $version } · { $exported_at }
core-about-settings_bundle-import_modal-files_heading = FILES IN BUNDLE
core-about-settings_bundle-import_modal-changes_heading = CONFIG.TOML CHANGES
core-about-settings_bundle-import_modal-no_changes = No config.toml value differences detected.
core-about-settings_bundle-import_modal-backup_note = A timestamped backup of your current settings will be saved automatically before applying.
core-about-settings_bundle-import_modal-apply = Apply Import
core-about-settings_bundle-import_modal-file_added = Added
core-about-settings_bundle-import_modal-file_modified = Modified
core-about-settings_bundle-import_modal-file_unchanged = Unchanged
core-about-settings_bundle-import_modal-diff_added = Added
core-about-settings_bundle-import_modal-diff_changed = Changed
core-about-settings_bundle-import_modal-diff_removed = Removed
core-about-settings_bundle-import_modal-warn_unknown =
    { $count ->
        [one] { $count } unknown key
       *[other] { $count } unknown keys
    } will be ignored: { $keys }
core-about-settings_bundle-import_modal-warn_migration = Config schema will be upgraded automatically from v{ $from_ver } to v{ $to_ver }.
core-about-settings_bundle-import_modal-warn_future = Bundle uses newer config schema v{ $file_ver } (supported: v{ $supported_ver }); loaded best-effort.
core-about-settings_bundle-import_modal-warn_redacted =
    Bundle contains { $count ->
        [one] { $count } redacted placeholder
       *[other] { $count } redacted placeholders
    } where secrets were excluded on export.
core-about-settings_bundle-reset_modal-title = Reset All Settings?
core-about-settings_bundle-reset_modal-body = Restores config.toml to defaults. A timestamped backup will be saved first.
core-about-settings_bundle-reset_modal-confirm = Reset to Defaults
