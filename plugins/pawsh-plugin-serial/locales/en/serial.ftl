# Fluent translation catalog `SerialKey` (`serial.*`) — English (`en`)
serial-panel-title = Serial Port Connection
serial-panel-title_edit = Edit Serial Port Profile
serial-panel-sec_discovered = DISCOVERED PORTS
serial-panel-refresh = Refresh
serial-panel-no_ports = No serial ports detected.
serial-panel-sec_connection = PORT & LINE PARAMETERS
serial-panel-field_name = Profile Name
serial-panel-placeholder_name = ESP32 Console
serial-panel-field_port = Port Path *
serial-panel-placeholder_port = COM3 or /dev/ttyUSB0
serial-panel-field_baud = Baud Rate
serial-panel-placeholder_baud = 115200
serial-panel-field_data_bits = Data Bits
serial-panel-field_stop_bits = Stop Bits
serial-panel-field_parity = Parity
serial-panel-parity_none = None
serial-panel-parity_odd = Odd
serial-panel-parity_even = Even
serial-panel-field_flow = Flow Control
serial-panel-flow_none = None
serial-panel-flow_hardware = RTS / CTS
serial-panel-flow_software = XON / XOFF
serial-panel-field_line_ending = Line Ending
serial-panel-sec_signals = SIGNALS & MONITOR OPTIONS
serial-panel-dtr_on_open = Assert DTR on open
serial-panel-rts_on_open = Assert RTS on open
serial-panel-hex_view = Hex View
serial-panel-local_echo = Local Echo
serial-panel-sec_saved = SAVED SERIAL PROFILES
serial-panel-no_saved = No saved serial profiles yet.
serial-panel-btn_save = Save Profile
serial-panel-btn_update = Save Changes
serial-panel-btn_new = New
serial-panel-btn_connect = Connect
serial-panel-btn_cancel = Cancel
serial-panel-btn_edit = Edit
serial-panel-btn_delete = Delete
serial-panel-err_port_required = Serial port path is required.
serial-panel-err_baud_invalid = Baud rate must be between 50 and 12000000.
serial-panel-footer_hint = Tab next field · ↵ Connect
serial-bar-hex_view = HEX View
serial-bar-dtr = DTR
serial-bar-rts = RTS
serial-bar-echo = Echo
serial-bar-break = Break
serial-bar-hex_placeholder = Hex bytes (AA 55 01…)
serial-bar-send_hex = Send Hex
serial-bar-hex_sent =
    Sent { $count ->
        [one] { $count } byte
       *[other] { $count } bytes
    }
serial-hex_err_empty = Enter at least one hex byte.
serial-hex_err_odd = Hex token must have an even number of digits.
serial-hex_err_char = Input contains non-hexadecimal characters.
serial-hex_err_token = Invalid hexadecimal byte token.
serial-status-hex_badge = HEX
serial-status-dtr_on = DTR:1
serial-status-dtr_off = DTR:0
serial-status-rts_on = RTS:1
serial-status-rts_off = RTS:0
serial-qc-badge_port = Serial Port
serial-qc-badge_saved = Serial
serial-qc-badge_direct = Direct Serial
serial-qc-connect_to = Open Serial { $port }
serial-settings-tab_label = Serial
serial-settings-sec_defaults = DEFAULTS
serial-settings-sec_actions = QUICK ACTIONS
serial-settings-default_baud = Baud Rate
serial-settings-default_flow = Flow Control
serial-settings-default_dtr_title = Assert DTR
serial-settings-default_rts_title = Assert RTS
serial-settings-default_rts_desc = Only when hardware flow control is disabled.
serial-settings-default_hex_title = Hex View
serial-settings-open_panel = New Serial Connection
serial-tooltip-close = Close
serial-sidebar-section_title = Serial Ports
serial-sidebar-short_name = Serial
serial-menu-new_serial = Serial Port
serial-menu-new_serial_desc = Connect to COM / tty UART device

# Serial XMODEM / XMODEM-1K / YMODEM file transfer controls & status
serial-xfer-btn_send = Send File
serial-xfer-btn_receive = Receive
serial-xfer-cancel = Cancel
serial-xfer-dir_send = Send
serial-xfer-dir_receive = Receive
serial-xfer-eta_label = ETA
serial-xfer-picker_send_prompt = Select file(s) to send over serial
serial-xfer-picker_recv_dir_prompt = Choose destination folder for YMODEM receive
serial-xfer-status_completed =
    { $proto }: { $files ->
        [one] { $files } file
       *[other] { $files } files
    }, { $size }
serial-xfer-status_cancelled = { $proto }: Cancelled
serial-xfer-status_failed = { $proto } failed: { $error }
