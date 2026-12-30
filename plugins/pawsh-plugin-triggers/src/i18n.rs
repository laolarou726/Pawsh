//! English (`en`) and Simplified Chinese (`zh-CN`) typed translation catalogs for `pawsh.triggers`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    /// Compile-time typed translation keys for `pawsh.triggers` (`namespace = "triggers"`).
    pub catalog TriggersKey (namespace = "triggers", catalog = "triggers") {
        PluginName => "plugin.name",
        PluginDescription => "plugin.description",
        SyncLabel => "sync.label",
        TabTitle => "tab.title",
        MasterTitle => "master.title",
        StatusRulesActive => "status.rules_active" (fn status_rules_active(active, total)),
        StatusFiredCount => "status.fired_count" (fn status_fired_count(count)),
        StatusSuppressedCount => "status.suppressed_count" (fn status_suppressed_count(count)),
        StatusErrorsCount => "status.errors_count" (fn status_errors_count(count)),
        ActionAddRule => "action.add_rule",
        ActionResetDefaults => "action.reset_defaults",
        ActionResetGuardrails => "action.reset_guardrails",
        ActionClearLog => "action.clear_log",
        ActionTestRun => "action.test_run",
        ActionMoveUp => "action.move_up",
        ActionMoveDown => "action.move_down",
        ActionEdit => "action.edit",
        ActionCollapse => "action.collapse",
        ActionDelete => "action.delete",
        SectionTester => "section.tester",
        TesterLineLabel => "tester.line_label",
        TesterLinePlaceholder => "tester.line_placeholder",
        TesterHostLabel => "tester.host_label",
        TesterHostPlaceholder => "tester.host_placeholder",
        TesterNoMatch => "tester.no_match",
        TesterMatchedCount => "tester.matched_count" (fn tester_matched_count(count)),
        SectionRules => "section.rules",
        RulesEmpty => "rules.empty",
        RuleNewName => "rule.new_name",
        FieldName => "field.name",
        FieldPattern => "field.pattern",
        FieldPrefilter => "field.prefilter",
        FieldMatchMode => "field.match_mode",
        FieldCaseInsensitive => "field.case_insensitive",
        FieldScope => "field.scope",
        FieldScopePatterns => "field.scope_patterns",
        FieldActionType => "field.action_type",
        FieldSendText => "field.send_text",
        FieldAppendNewline => "field.append_newline",
        FieldMaskInLog => "field.mask_in_log",
        FieldNotifyTitle => "field.notify_title",
        FieldNotifyBody => "field.notify_body",
        FieldNotifyUrgency => "field.notify_urgency",
        FieldBadgeText => "field.badge_text",
        FieldBadgeColor => "field.badge_color",
        FieldBadgeTtl => "field.badge_ttl",
        FieldEnvPreset => "field.env_preset",
        FieldLogMode => "field.log_mode",
        FieldGuardrails => "field.guardrails",
        FieldCooldownMs => "field.cooldown_ms",
        FieldMaxPerMin => "field.max_per_min",
        FieldMaxConsec => "field.max_consec",
        FieldFireOnce => "field.fire_once",
        FieldStopOnMatch => "field.stop_on_match",
        MatchKeyword => "match.keyword",
        MatchRegex => "match.regex",
        ScopeGlobal => "scope.global",
        ScopeRemoteOnly => "scope.remote_only",
        ScopeScoped => "scope.scoped",
        ActionKindSendText => "action_kind.send_text",
        ActionKindNotify => "action_kind.notify",
        ActionKindBadge => "action_kind.badge",
        ActionKindEnvPreset => "action_kind.env_preset",
        ActionKindLogging => "action_kind.logging",
        ActionKindRunScript => "action_kind.run_script",
        ActionKindWebhook => "action_kind.webhook",
        ActionKindInlineHighlight => "action_kind.inline_highlight",
        ActionKindCaptureOutput => "action_kind.capture_output",
        FieldScriptProgram => "field.script_program",
        FieldScriptArgs => "field.script_args",
        FieldScriptTimeout => "field.script_timeout",
        HintScriptSecurity => "hint.script_security",
        PlaceholderScriptProgram => "placeholder.script_program",
        PlaceholderScriptArgs => "placeholder.script_args",
        ScriptBannerTitle => "script.banner_title" (fn script_banner_title(rule)),
        ScriptBannerRun => "script.banner_run",
        ScriptBannerCancel => "script.banner_cancel",
        FieldWebhookUrl => "field.webhook_url",
        FieldWebhookAuth => "field.webhook_auth",
        FieldWebhookHeader => "field.webhook_header",
        FieldWebhookSecret => "field.webhook_secret",
        FieldWebhookRedact => "field.webhook_redact",
        FieldWebhookDebounce => "field.webhook_debounce",
        WebhookAuthNone => "webhook.auth_none",
        WebhookAuthBearer => "webhook.auth_bearer",
        WebhookAuthHeader => "webhook.auth_header",
        WebhookSecretSaved => "webhook.secret_saved",
        WebhookSecretSave => "webhook.secret_save",
        WebhookSecretClear => "webhook.secret_clear",
        PlaceholderWebhookUrl => "placeholder.webhook_url",
        PlaceholderWebhookHeader => "placeholder.webhook_header",
        PlaceholderWebhookSecret => "placeholder.webhook_secret",
        FieldInlinePreset => "field.inline_preset",
        FieldInlineBold => "field.inline_bold",
        FieldInlineItalic => "field.inline_italic",
        FieldInlineUnderline => "field.inline_underline",
        FieldCaptureLabel => "field.capture_label",
        PlaceholderCaptureLabel => "placeholder.capture_label",
        CapturedPanelTitle => "captured.panel_title",
        CapturedTooltipToggle => "captured.tooltip_toggle",
        CapturedSearchPlaceholder => "captured.search_placeholder",
        CapturedCurrentSession => "captured.current_session",
        CapturedCopyAll => "captured.copy_all",
        CapturedCopyLine => "captured.copy_line",
        CapturedClear => "captured.clear",
        CapturedEmpty => "captured.empty",
        CapturedJumpTooltip => "captured.jump_tooltip",
        UrgencyLow => "urgency.low",
        UrgencyNormal => "urgency.normal",
        UrgencyCritical => "urgency.critical",
        LogModeToggle => "log_mode.toggle",
        LogModeStart => "log_mode.start",
        LogModeStop => "log_mode.stop",
        HintSendEscapes => "hint.send_escapes" (fn hint_send_escapes(named)),
        PlaceholderName => "placeholder.name",
        PlaceholderPattern => "placeholder.pattern",
        PlaceholderPrefilter => "placeholder.prefilter",
        PlaceholderScope => "placeholder.scope",
        PlaceholderSendText => "placeholder.send_text",
        PlaceholderNotifyTitle => "placeholder.notify_title",
        PlaceholderNotifyBody => "placeholder.notify_body",
        PlaceholderBadgeText => "placeholder.badge_text",
        SectionAudit => "section.audit",
        AuditEmpty => "audit.empty",
        AuditFired => "audit.fired",
        AuditSuppressed => "audit.suppressed",
        GuardFireOnce => "guard.fire_once",
        GuardCooldown => "guard.cooldown" (fn guard_cooldown(ms)),
        GuardRateLimit => "guard.rate_limit" (fn guard_rate_limit(limit)),
        GuardConsecutive => "guard.consecutive" (fn guard_consecutive(limit)),
        ErrorInvalidRegex => "error.invalid_regex" (fn error_invalid_regex(message)),
        ErrorEmptyPattern => "error.empty_pattern",
        SettingsTabDesc => "settings.tab_desc",
        SubRulesDesc => "sub.rules_desc",
        SubTesterDesc => "sub.tester_desc",
        SubAuditDesc => "sub.audit_desc",
        StatusEnabled => "status.enabled",
        StatusDisabled => "status.disabled",
        BadgeAuditCount => "badge.audit_count" (fn badge_audit_count(count)),
        BadgeCapturedCount => "badge.captured_count" (fn badge_captured_count(count)),
    }
}

pawsh_core::define_catalog! {
    /// Command Palette localization catalog for `pawsh.triggers` (`namespace = "cmd"`).
    pub catalog TriggersCmdKey (namespace = "cmd", catalog = "cmd") {
        OpenManagerTitle => "pawsh.triggers.open_manager.title",
        OpenManagerDesc => "pawsh.triggers.open_manager.desc",
        ToggleEnabledTitle => "pawsh.triggers.toggle_enabled.title",
        ToggleEnabledDesc => "pawsh.triggers.toggle_enabled.desc",
        ToggleCapturedTitle => "pawsh.triggers.toggle_captured_output.title",
        ToggleCapturedDesc => "pawsh.triggers.toggle_captured_output.desc",
    }
}

/// English (`en`) translation bundle for `pawsh.triggers`.
pub const BUNDLE_EN: TranslationBundle = TriggersKey::BUNDLE_EN;
/// Simplified Chinese (`zh-CN`) translation bundle for `pawsh.triggers`.
pub const BUNDLE_ZH_CN: TranslationBundle = TriggersKey::BUNDLE_ZH_CN;
/// English (`en`) command palette localization bundle for `pawsh.triggers`.
pub const CMD_BUNDLE_EN: TranslationBundle = TriggersCmdKey::BUNDLE_EN;
/// Simplified Chinese (`zh-CN`) command palette localization bundle for `pawsh.triggers`.
pub const CMD_BUNDLE_ZH_CN: TranslationBundle = TriggersCmdKey::BUNDLE_ZH_CN;

/// Complete translation bundle slice registered during `TriggersPlugin::init`.
pub const BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(TriggersKey::BUNDLES, TriggersCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;

    #[test]
    fn catalogs_are_valid_and_format_plurals() {
        pawsh_core::assert_catalog_valid!(TriggersKey);
        pawsh_core::assert_catalog_valid!(TriggersCmdKey);

        assert_eq!(
            TriggersKey::status_errors_count(1usize).format_static(Locale::En),
            "1 regex error"
        );
        assert_eq!(
            TriggersKey::status_errors_count(3usize).format_static(Locale::En),
            "3 regex errors"
        );
        assert_eq!(
            TriggersKey::tester_matched_count(1usize).format_static(Locale::En),
            "1 rule matched"
        );
        assert_eq!(
            TriggersKey::tester_matched_count(2usize).format_static(Locale::En),
            "2 rules matched"
        );
        assert_eq!(
            TriggersKey::hint_send_escapes("${name}").format_static(Locale::En),
            "Escapes: \\r \\n \\t \\x03 \\e · Captures: $1 ${name}"
        );
    }
}
