# Fluent translation catalog `EnvIsolationKey` (`env_isolation.*`) — English (`en`)
env_isolation-plugin-name = Visual Environment Isolation
env_isolation-plugin-description = Color-coded window top bars, highlighted borders, subtle watermarks, and per-pane badges for Prod, Staging, Dev, and custom environments.
env_isolation-tab-title = Environment Isolation
env_isolation-cmd-toggle = Toggle Visual Environment Isolation
env_isolation-cmd-toggle_desc = Enable or disable environment top-bar tinting, borders, and watermarks
env_isolation-cmd-toggle_watermark = Toggle Environment Watermark
env_isolation-cmd-toggle_watermark_desc = Show or hide subtle terminal environment watermarks
env_isolation-cmd-open_settings = Open Environment Isolation Settings
env_isolation-cmd-open_settings_desc = Configure Prod/Staging/Dev visual isolation presets and custom host rules
env_isolation-settings-section-visuals = Visual Layers
env_isolation-settings-enabled-title = Enable Environment Isolation
env_isolation-settings-titlebar_tint-title = Window Top-Bar Tint
env_isolation-settings-border-title = Window & Pane Borders
env_isolation-settings-watermark-title = Terminal Watermark
env_isolation-settings-watermark_opacity = WATERMARK INTENSITY
env_isolation-settings-tab_accent-title = Tab Color Indicator
env_isolation-settings-pane_badge-title = Pane Environment Badge
env_isolation-settings-detect_nested_remote-title = Smart Remote Command Detection (SSH / K8s / Docker)
env_isolation-settings-terminal_bg_tint-title = Subtle Terminal Background Tint
env_isolation-settings-terminal_bg_tint-intensity = BACKGROUND TINT INTENSITY
env_isolation-settings-terminal_bg_tint-hc_note = Automatically disabled under High Contrast themes to preserve WCAG AAA contrast
env_isolation-settings-auto_theme-title = Automatic Per-Environment Theme Switching
env_isolation-settings-rule-field_theme = Auto-Switch Theme
env_isolation-settings-rule-theme_none = None (Keep Profile / Global)
env_isolation-settings-section-rules = ENVIRONMENT RULES & PRESETS
env_isolation-settings-add_rule = Add Environment
env_isolation-settings-reset_presets = Reset Presets
env_isolation-settings-rule-edit = Edit
env_isolation-settings-rule-done = Done
env_isolation-settings-rule-delete = Delete
env_isolation-settings-rule-enabled = Enabled
env_isolation-settings-rule-disabled = Disabled
env_isolation-settings-rule-guard_badge = Broadcast Guard
env_isolation-settings-rule-guard_toggle = Confirm before broadcast
env_isolation-settings-rule-field_name = Display Name
env_isolation-settings-rule-field_badge = Badge & Watermark Label
env_isolation-settings-rule-field_tags = Tag Aliases
env_isolation-settings-rule-field_patterns = Host / Label Patterns
env_isolation-settings-rule-field_color = Accent Color Preset
env_isolation-settings-rule-patterns_empty = Tag match only
env_isolation-settings-opacity-subtle = Subtle
env_isolation-settings-opacity-default = Default
env_isolation-settings-opacity-clear = Clear
env_isolation-settings-opacity-strong = Strong
env_isolation-settings-section-guard = Command Protection
env_isolation-settings-guard-enabled-title = Protect High-Risk Commands
env_isolation-settings-guard-envs_label = Protected Environments
env_isolation-settings-guard-add_placeholder = Command pattern…
env_isolation-settings-guard-regex_toggle = Regex
env_isolation-settings-guard-mode_regex = Regex
env_isolation-settings-guard-mode_text = Match
env_isolation-settings-guard-add_btn = Add Rule
env_isolation-settings-guard-reset_btn = Reset Rules
env_isolation-settings-guard-severity-warning = Warning
env_isolation-settings-guard-severity-high = High
env_isolation-settings-guard-severity-critical = Critical
env_isolation-settings-guard-rules_empty = No dangerous command rules configured
env_isolation-settings-tab_desc = Color-code production and staging terminals and guard against dangerous commands.
env_isolation-sub-visual_desc = Configure top-bar tint, borders, watermarks, pane badges, and auto theme switching.
env_isolation-sub-guard_desc = Block or confirm destructive commands in protected environments like production.
env_isolation-sub-rules_desc = Define ordered environment presets, host patterns, colors, and tag aliases.
env_isolation-status-layers_count = { $active } / { $total } layers
env_isolation-status-guard_summary =
    { $envs ->
        [one] { $envs } env
       *[other] { $envs } envs
    } · { $rules ->
        [one] { $rules } rule
       *[other] { $rules } rules
    }
env_isolation-status-rules_count = { $active } / { $total } rules
