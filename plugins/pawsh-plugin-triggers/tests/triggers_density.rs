//! High-density pattern compilation, Aho-Corasick + RegexSet matching, capture & escape
//! expansion, loop/rate-limit guardrails, and state/config tests for `pawsh-plugin-triggers`
//! (public stable API only).

use std::collections::BTreeMap;
use std::sync::Arc;

use pawsh_core::SessionId;
use pawsh_plugin_api::NotificationUrgency;
use pawsh_plugin_triggers::{
    CompiledTriggerSet, GuardrailDecision, GuardrailTracker, MAX_CONSECUTIVE_CAP, MAX_COOLDOWN_MS,
    MAX_PER_MINUTE_CAP, SessionLogActionMode, SessionMatchMetadata, SuppressionReason,
    TriggerAction, TriggerActionKind, TriggerGuardrails, TriggerMatchMode, TriggerMatcherEngine,
    TriggerRule, TriggerScope, TriggersConfig, TriggersMessage, TriggersSharedState,
    TriggersUiPlugin, expand_capture_template, expand_escape_sequences,
    extract_safe_literal_prefilter, parse_csv_patterns, render_send_text_bytes,
    validate_trigger_pattern,
};

fn sample_rule(
    id: &str,
    pattern: &str,
    mode: TriggerMatchMode,
    action: TriggerAction,
) -> TriggerRule {
    let is_send = action.is_send_text();
    TriggerRule {
        id: id.to_string(),
        name: format!("Rule {id}"),
        enabled: true,
        match_mode: mode,
        pattern: pattern.to_string(),
        prefilter_keyword: None,
        case_insensitive: false,
        scope: TriggerScope::Global,
        action,
        guardrails: if is_send {
            TriggerGuardrails::for_send_text()
        } else {
            TriggerGuardrails::for_passive_action()
        },
        stop_on_match: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pattern_validation_prefilter_extraction_and_escape_expansion() {
        validate_trigger_pattern(TriggerMatchMode::Keyword, "ERROR", false)
            .expect("valid keyword pattern");
        let _ = validate_trigger_pattern(TriggerMatchMode::Keyword, "", false)
            .expect_err("empty keyword must fail");
        validate_trigger_pattern(TriggerMatchMode::Regex, r"err: (\d+)", false)
            .expect("valid regex pattern");
        let _ = validate_trigger_pattern(TriggerMatchMode::Regex, "[unclosed", false)
            .expect_err("unclosed regex must fail");

        assert_eq!(
            extract_safe_literal_prefilter(r"FATAL_ERROR: (\d+)").as_deref(),
            Some("FATAL_ERROR: ")
        );
        // Alternation at top level has no single safe mandatory literal prefilter.
        assert_eq!(extract_safe_literal_prefilter("foo|bar"), None);

        assert_eq!(
            expand_escape_sequences(r"yes\r\n\t\x1b\\"),
            b"yes\r\n\t\x1b\\".to_vec()
        );
        assert_eq!(expand_escape_sequences(r"\0\x41"), vec![0x00, b'A']);
        // Truncated hex escape degrades cleanly without panicking.
        assert_ne!(expand_escape_sequences(r"\x1").len(), 0);

        let mut named = BTreeMap::new();
        named.insert("env".to_string(), "prod".to_string());
        assert_eq!(
            expand_capture_template(
                "full=$0 group1=$1 named=${env} escaped=$$ missing=$9",
                "all",
                &[Some("all".to_string()), Some("42".to_string())],
                &named,
            ),
            "full=all group1=42 named=prod escaped=$ missing="
        );
        assert_eq!(
            parse_csv_patterns("prod-*,  staging.internal, , *.db"),
            vec![
                "prod-*".to_string(),
                "staging.internal".to_string(),
                "*.db".to_string()
            ]
        );
    }

    #[test]
    fn matcher_engine_enforces_scope_case_sensitivity_captures_and_stop_on_match() {
        let mut r1 = sample_rule(
            "r1",
            r"deploy (?P<env>[a-z]+) build #(\d+)",
            TriggerMatchMode::Regex,
            TriggerAction::SendText {
                text: "ack $1 $2".to_string(),
                append_newline: true,
                mask_in_log: false,
            },
        );
        r1.scope = TriggerScope::Scoped {
            patterns: vec!["prod-*".to_string()],
        };
        r1.stop_on_match = true;

        let mut r2 = sample_rule(
            "r2",
            "DEPLOY",
            TriggerMatchMode::Keyword,
            TriggerAction::Notify {
                title_template: "Matched".to_string(),
                body_template: "$0".to_string(),
                urgency: NotificationUrgency::Normal,
            },
        );
        r2.case_insensitive = true;

        let engine = TriggerMatcherEngine::new();
        assert!(engine.is_enabled());
        let compiled_count = engine.rebuild(&[r1, r2]);
        assert_eq!(compiled_count, 2);

        let prod_meta = SessionMatchMetadata::from_sample_host("prod-api-01");
        let dev_meta = SessionMatchMetadata::from_sample_host("dev-box-01");

        // On prod host, r1 matches and `stop_on_match = true` suppresses r2.
        let prod_hits = engine.evaluate_line("deploy prod build #42", &prod_meta);
        assert_eq!(prod_hits.len(), 1);
        assert_eq!(prod_hits[0].rule.id, "r1");
        let bytes = render_send_text_bytes(&prod_hits[0], "ack $1 $2", true);
        assert_eq!(bytes, b"ack prod 42\r");

        // On dev host, r1 is out of scope so r2 (case-insensitive literal) matches.
        let dev_hits = engine.evaluate_line("deploy prod build #42", &dev_meta);
        assert_eq!(dev_hits.len(), 1);
        assert_eq!(dev_hits[0].rule.id, "r2");

        // Disabling the engine yields zero matches immediately.
        engine.set_enabled(false);
        assert_eq!(
            engine
                .evaluate_line("deploy prod build #42", &prod_meta)
                .len(),
            0
        );

        // Invalid regex is recorded in compile errors without panicking.
        let bad = sample_rule(
            "bad",
            "(unclosed",
            TriggerMatchMode::Regex,
            TriggerAction::ToggleSessionLogging {
                mode: SessionLogActionMode::Start,
            },
        );
        let set = CompiledTriggerSet::compile(&[bad]);
        assert_eq!(set.compiled_rule_count(), 0);
        assert_eq!(set.errors().len(), 1);
    }

    #[test]
    fn guardrail_tracker_enforces_cooldown_rate_limit_consecutive_cap_and_fire_once() {
        let mut tracker = GuardrailTracker::new();
        let sid = SessionId::new();

        // 1. Clamping invariants enforce mandatory safety bounds for SendText & passive rules.
        let unsafe_g = TriggerGuardrails {
            cooldown_ms: u64::MAX,
            max_per_minute: 999_999,
            max_consecutive_auto_sends: 0,
            fire_once: false,
        };
        let clamped = unsafe_g.clamped(true);
        assert_eq!(clamped.cooldown_ms, MAX_COOLDOWN_MS);
        assert_eq!(clamped.max_per_minute, MAX_PER_MINUTE_CAP);
        assert_eq!(clamped.max_consecutive_auto_sends, 1);
        assert!(clamped.max_consecutive_auto_sends <= MAX_CONSECUTIVE_CAP);
        let clamped_zero = TriggerGuardrails {
            cooldown_ms: 0,
            max_per_minute: 0,
            max_consecutive_auto_sends: 0,
            fire_once: false,
        }
        .clamped(false);
        assert_eq!(clamped_zero.cooldown_ms, 0);
        assert_eq!(clamped_zero.max_per_minute, 1);
        assert_eq!(clamped_zero.max_consecutive_auto_sends, 0);

        // 2. Cooldown blocks back-to-back firings, consecutive cap halts loop until human input.
        let g = TriggerGuardrails {
            cooldown_ms: 500,
            max_per_minute: 3,
            max_consecutive_auto_sends: 2,
            fire_once: false,
        };
        assert_eq!(
            tracker.check_and_record("r1", sid, true, &g, 1_000),
            GuardrailDecision::Allow
        );
        assert!(matches!(
            tracker.check_and_record("r1", sid, true, &g, 1_200),
            GuardrailDecision::Suppressed(SuppressionReason::CooldownActive { .. })
        ));
        assert_eq!(
            tracker.check_and_record("r1", sid, true, &g, 1_600),
            GuardrailDecision::Allow
        );
        assert_eq!(tracker.consecutive_auto_sends_for(sid), 2);
        assert!(tracker.has_consecutive_auto_sends());

        // Third consecutive auto-send blocked by MaxConsecutiveAutoSends.
        assert!(matches!(
            tracker.check_and_record("r1", sid, true, &g, 2_500),
            GuardrailDecision::Suppressed(SuppressionReason::MaxConsecutiveAutoSends { limit: 2 })
        ));

        // Human input resets consecutive counter -> third firing allowed, fourth hits rate limit (3/min).
        tracker.on_user_input(sid);
        assert_eq!(tracker.consecutive_auto_sends_for(sid), 0);
        assert_eq!(
            tracker.check_and_record("r1", sid, true, &g, 2_500),
            GuardrailDecision::Allow
        );
        assert!(matches!(
            tracker.check_and_record("r1", sid, true, &g, 3_500),
            GuardrailDecision::Suppressed(SuppressionReason::RateLimitExceeded { .. })
        ));

        // 3. fire_once allows exactly one firing per session until cleared.
        let once_g = TriggerGuardrails {
            cooldown_ms: 0,
            max_per_minute: 10,
            max_consecutive_auto_sends: 5,
            fire_once: true,
        };
        assert_eq!(
            tracker.check_and_record("once", sid, false, &once_g, 5_000),
            GuardrailDecision::Allow
        );
        assert_eq!(
            tracker.check_and_record("once", sid, false, &once_g, 6_000),
            GuardrailDecision::Suppressed(SuppressionReason::FireOnceAlreadyFired)
        );
        tracker.clear_fire_once(sid, "once");
        assert_eq!(
            tracker.check_and_record("once", sid, false, &once_g, 7_000),
            GuardrailDecision::Allow
        );
        let snap = tracker.status_snapshot();
        assert!(snap.total_fired >= 5);
        assert!(snap.total_suppressed >= 4);
        tracker.forget_session(sid);
        tracker.reset_all();
    }

    #[test]
    fn triggers_ui_plugin_rule_crud_reordering_and_config_roundtrip() {
        let shared = Arc::new(TriggersSharedState::new());
        shared.activate_with(None);
        let ui = TriggersUiPlugin::with_shared(Arc::clone(&shared));

        let initial_len = shared.read().config.rules.len();
        let _ = ui.process_message(TriggersMessage::AddRule);
        assert_eq!(shared.read().config.rules.len(), initial_len + 1);
        let added_id = shared
            .read()
            .config
            .rules
            .last()
            .expect("added rule")
            .id
            .clone();

        let _ = ui.process_message(TriggersMessage::ToggleRuleEnabled(added_id.clone()));
        let _ = ui.process_message(TriggersMessage::SetRuleActionKind {
            rule_id: added_id.clone(),
            kind: TriggerActionKind::SendText,
        });
        let _ = ui.process_message(TriggersMessage::MoveRuleUp(added_id.clone()));
        let _ = ui.process_message(TriggersMessage::MoveRuleDown(added_id.clone()));
        let _ = ui.process_message(TriggersMessage::ToggleFireOnce(added_id.clone()));
        let _ = ui.process_message(TriggersMessage::ToggleStopOnMatch(added_id.clone()));
        let _ = ui.process_message(TriggersMessage::DeleteRule(added_id));
        assert_eq!(shared.read().config.rules.len(), initial_len);

        // Config round-trips cleanly through TOML.
        let cfg = shared.read().config.clone();
        let reloaded = TriggersConfig::from_toml(Some(&cfg.to_toml()));
        assert_eq!(reloaded.enabled, cfg.enabled);
        assert_eq!(reloaded.rules.len(), cfg.rules.len());
    }
}
