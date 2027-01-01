# Fluent translation catalog `MuxKey` (`mux.*`) — English (`en`)

# Mode labels
mux-mode-tmux_cc = tmux -CC
mux-mode-pawsh_mux = Pawsh Mux

# Status bar badge
mux-status-tmux_badge = tmux -CC · { $session } ({ $windows }w/{ $panes }p)
mux-status-tmux_badge_short = tmux -CC · { $session }
mux-status-mux_badge = Mux · { $session } ({ $clients })
mux-status-mux_badge_short = Mux · { $session }
mux-status-paused = paused

# Panel modal
mux-panel-title = Terminal Multiplexer
mux-panel-tab_tmux = tmux -CC
mux-panel-tab_daemon = Pawsh Mux
mux-panel-sec_tmux_attach = tmux -CC Session
mux-panel-sec_daemon_attach = Pawsh Mux Session
mux-panel-sec_active_sessions = Active Mux Sessions
mux-panel-no_active = No active multiplexer sessions.
mux-panel-field_session = Session Name
mux-panel-placeholder_session = main
mux-panel-field_ssh_host = SSH Host
mux-panel-placeholder_ssh_host = ubuntu@prod-01
mux-panel-field_endpoint = Endpoint
mux-panel-placeholder_endpoint = 127.0.0.1:0 or local socket path
mux-panel-btn_attach_tmux = Attach tmux -CC
mux-panel-btn_attach_mux = Attach / Create Mux
mux-panel-btn_detach = Detach Active
mux-panel-btn_close = Close
mux-panel-tooltip_close = Close
mux-panel-footer_hint = Tab next field · ↵ Attach · Esc Close
mux-panel-error_session_required = Session name is required.
mux-panel-error_session_invalid = Session name may only contain letters, digits, '.', '_', '-', or ':'.
mux-panel-info_windows_panes =
    { $windows ->
        [one] { $windows } window
       *[other] { $windows } windows
    } · { $panes ->
        [one] { $panes } pane
       *[other] { $panes } panes
    }
mux-panel-info_clients =
    { $clients ->
        [one] { $clients } attached client
       *[other] { $clients } attached clients
    }

# Settings tab
mux-settings-tab_label = Multiplexer
mux-settings-sec_tmux = tmux -CC Control Mode
mux-settings-sec_daemon = Pawsh Mux Server
mux-settings-tmux_binary_title = tmux Executable
mux-settings-sync_layout_title = Sync Split-Pane Layout
mux-settings-scrollback_title = Scrollback Replay Buffer
mux-settings-scrollback_kb = { $kb } KiB
mux-settings-open_panel = Open Multiplexer
mux-settings-saved_profiles =
    { $count ->
        [one] { $count } saved mux profile
       *[other] { $count } saved mux profiles
    }
mux-sidebar-short_name = Mux
mux-qc-tmux_main_title = tmux -CC (main)
mux-qc-tmux_main_subtitle = Local control mode
mux-qc-mux_main_title = Pawsh Mux (main)
mux-qc-mux_main_subtitle = Persistent local session
mux-menu-new_mux = Terminal Multiplexer
mux-menu-new_mux_desc = Attach tmux -CC or persistent Pawsh Mux
