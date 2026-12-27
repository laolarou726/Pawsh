# Fluent translation catalog `A11yKey` (`a11y.*`) — English (`en`)

# Role names
a11y-role-window = Window
a11y-role-terminal = Terminal
a11y-role-document = Document
a11y-role-dialog = Dialog
a11y-role-navigation = Navigation
a11y-role-toolbar = Toolbar
a11y-role-tab_list = Tab bar
a11y-role-tab = Tab
a11y-role-button = Button
a11y-role-text_field = Text field
a11y-role-checkbox = Checkbox
a11y-role-list = List
a11y-role-list_item = List item
a11y-role-status = Status bar
a11y-role-alert = Alert
a11y-role-live_region = Live region
a11y-role-region = Region

# Terminal cursor & selection summaries
a11y-terminal-default_label = Terminal viewport
a11y-terminal-cursor_pos = Row { $row }, column { $col }
a11y-terminal-cursor_char = character "{ $ch }"
a11y-terminal-cursor_blank = blank
a11y-terminal-hyperlink = link { $uri }
a11y-terminal-vi_active = Vi mode
a11y-terminal-hints_active = Hints mode
a11y-terminal-selection_inline = selected { $chars } characters: { $preview }
a11y-terminal-selection_multiline = selected { $chars } characters across { $lines } lines

# Command completion
a11y-announce-command_ok = Command succeeded
a11y-announce-command_ok_named = Command "{ $cmd }" succeeded
a11y-announce-command_exit = Command exited with code { $code }
a11y-announce-command_exit_named = Command "{ $cmd }" exited with code { $code }

# Terminal notifications (OSC 9 / 99 / 777)
a11y-announce-notification_body = Terminal notification: { $body }
a11y-announce-notification_titled = Terminal notification: { $title } — { $body }

# Mode transitions
a11y-announce-vi_entered = Entered Copy / Vi mode
a11y-announce-vi_exited = Exited Copy / Vi mode
a11y-announce-hints_entered = Entered Quick Select Hints mode ({ $count } hints)
a11y-announce-hints_entered_empty = Entered Quick Select Hints mode
a11y-announce-hints_exited = Exited Quick Select Hints mode
a11y-announce-alt_screen_entered = Entered full-screen terminal application
a11y-announce-alt_screen_exited = Returned to main terminal

# Confirmations
a11y-announce-paste_confirm = Multi-line paste confirmation: { $lines } lines, { $chars } characters
a11y-announce-danger_confirm = Confirm dangerous action: { $summary }

# Bounded output deltas
a11y-announce-output_lines = { $lines } new lines of output: { $preview }

# Focus / dialog announcements
a11y-announce-modal_opened = Dialog opened: { $title }
a11y-announce-modal_closed = Dialog closed

# Root workbench chrome accessible labels
a11y-chrome-new_tab = New Local Tab
a11y-chrome-settings = Preferences

# Preferences modal accessible scope labels
a11y-modal-settings-title = Preferences
a11y-modal-settings-nav = Settings navigation
a11y-modal-settings-content = Settings panel
a11y-modal-settings-close = Close

# Plugin Z5 overlay modal accessible scope labels
a11y-modal-overlay-input = Search input
a11y-modal-overlay-list = Results list
a11y-modal-overlay-close = Close

# Dangerous Command Guard modal accessible scope labels
a11y-modal-guard-input = Confirmation phrase
a11y-modal-guard-clear = Clear Line & Cancel
a11y-modal-guard-cancel = Cancel
a11y-modal-guard-execute = Execute Anyway

# Multi-line Paste Confirmation modal accessible scope labels
a11y-modal-paste-title = Confirm Multi-Line Paste
a11y-modal-paste-cancel = Cancel
a11y-modal-paste-single = Paste Single Line
a11y-modal-paste-confirm = Paste
