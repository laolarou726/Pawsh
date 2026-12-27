# Fluent translation catalog `BroadcastKey` (`broadcast.*`) — English (`en`)
broadcast-plugin-name = Command Broadcast
broadcast-plugin-description = Select multiple terminal panes across tabs and windows and broadcast commands from a unified input bar.
broadcast-cmd-toggle = Toggle Broadcast Mode
broadcast-cmd-toggle_desc = Open or close the multi-window command broadcast bar
broadcast-cmd-select_all = Broadcast: Select All Terminals
broadcast-cmd-select_all_desc = Select every open terminal pane across all windows as broadcast targets
broadcast-cmd-select_window = Broadcast: Select Current Window Terminals
broadcast-cmd-select_window_desc = Select all terminal panes in the current window for broadcasting
broadcast-cmd-clear_targets = Broadcast: Clear Selected Targets
broadcast-cmd-clear_targets_desc = Deselect all broadcast targets
broadcast-titlebar-label = Broadcast
broadcast-bar-badge = BROADCAST
broadcast-bar-selected_count =
    { $selected } / { $total ->
        [one] { $total } target
       *[other] { $total } targets
    }
broadcast-bar-windows_count =
    { $windows ->
        [one] { $windows } window
       *[other] { $windows } windows
    }
broadcast-bar-select_all = All
broadcast-bar-select_none = None
broadcast-bar-select_window = Current Window
broadcast-bar-select_non_prod = Non-Prod
broadcast-bar-no_targets = No open terminal targets
broadcast-bar-placeholder =
    Broadcast to { $count ->
        [one] { $count } terminal
       *[other] { $count } terminals
    }…
broadcast-bar-placeholder_empty = Select terminals above…
broadcast-bar-send = Send
broadcast-bar-ctrl_c = Ctrl+C
broadcast-bar-clear = Clear
broadcast-bar-close = Close
broadcast-bar-sent_summary = Sent { $bytes }B → { $count }
broadcast-bar-prod_warning =
    { $count ->
        [one] { $count } production target
       *[other] { $count } production targets
    } selected. Confirm to broadcast.
broadcast-bar-prod_confirmed =
    { $count ->
        [one] { $count } production target
       *[other] { $count } production targets
    } confirmed.
broadcast-bar-prod_confirm = Confirm Prod
broadcast-bar-prod_armed = Confirmed
broadcast-overlay-badge = BROADCAST
