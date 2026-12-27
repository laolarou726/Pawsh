use crate::engine::*;
use crate::guardrails::TriggerGuardrails;

#[test]
fn two_stage_aho_corasick_and_regex_set_match_with_captures_and_escapes() {
    let rules = vec![
        TriggerRule {
            id: "kw-fatal".to_string(),
            name: "Fatal".to_string(),
            enabled: true,
            match_mode: TriggerMatchMode::Keyword,
            pattern: "FATAL".to_string(),
            prefilter_keyword: None,
            case_insensitive: false,
            scope: TriggerScope::Global,
            action: TriggerAction::HighlightBadge {
                badge_text: "FATAL".to_string(),
                color_hex: "#EF4444".to_string(),
                ttl_ms: 10_000,
            },
            guardrails: TriggerGuardrails::for_passive_action(),
            stop_on_match: false,
        },
        TriggerRule {
            id: "re-token".to_string(),
            name: "OTP Echo".to_string(),
            enabled: true,
            match_mode: TriggerMatchMode::Regex,
            pattern: r"Enter code (?P<code>\d{4}) for (\w+):".to_string(),
            prefilter_keyword: Some("Enter code".to_string()),
            case_insensitive: false,
            scope: TriggerScope::Global,
            action: TriggerAction::SendText {
                text: "${code}-$2\\r\\x03".to_string(),
                append_newline: false,
                mask_in_log: false,
            },
            guardrails: TriggerGuardrails::for_send_text(),
            stop_on_match: false,
        },
    ];

    let engine = TriggerMatcherEngine::new();
    engine.rebuild(&rules);
    assert_eq!(engine.snapshot().errors().len(), 0);

    let meta = SessionMatchMetadata::from_sample_host("app-01");

    // Non-matching line produces empty result
    assert_eq!(engine.evaluate_line("hello world", &meta).len(), 0);

    // Regex rule matches and extracts both named & numbered captures
    let hits = engine.evaluate_line("Enter code 4821 for deploy:", &meta);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rule.id, "re-token");
    assert_eq!(
        hits[0].expand_captures("${code} / $2 / $$"),
        "4821 / deploy / $"
    );
    let bytes = render_send_text_bytes(&hits[0], "${code}-$2\\r\\x03", false);
    assert_eq!(bytes, b"4821-deploy\r\x03");

    // Keyword rule matches via Stage-1 Aho-Corasick
    let fatal_hits = engine.evaluate_line("2026-12-21 FATAL crash", &meta);
    assert_eq!(fatal_hits.len(), 1);
    assert_eq!(fatal_hits[0].rule.id, "kw-fatal");
}

#[test]
fn per_host_and_profile_scope_filtering_uses_case_insensitive_globs() {
    let rule = TriggerRule {
        id: "prod-only".to_string(),
        name: "Prod Alert".to_string(),
        enabled: true,
        match_mode: TriggerMatchMode::Keyword,
        pattern: "ERROR".to_string(),
        prefilter_keyword: None,
        case_insensitive: true,
        scope: TriggerScope::Scoped {
            patterns: vec!["prod-*".to_string(), "*.critical.internal".to_string()],
        },
        action: TriggerAction::OverrideEnvPreset {
            preset_id: "prod".to_string(),
        },
        guardrails: TriggerGuardrails::for_passive_action(),
        stop_on_match: false,
    };
    let engine = TriggerMatcherEngine::new();
    engine.rebuild(&[rule]);

    let dev_meta = SessionMatchMetadata::from_sample_host("dev-web-01");
    let prod_meta = SessionMatchMetadata::from_sample_host("PROD-api-02");
    let internal_meta = SessionMatchMetadata::from_sample_host("db.critical.internal");

    assert_eq!(engine.evaluate_line("error: timeout", &dev_meta).len(), 0);
    assert_eq!(engine.evaluate_line("error: timeout", &prod_meta).len(), 1);
    assert_eq!(
        engine.evaluate_line("error: timeout", &internal_meta).len(),
        1
    );
}

#[test]
fn escape_sequence_expansion_and_stop_on_match_work_accurately() {
    assert_eq!(
        expand_escape_sequences(r"abc\t\r\n\e\x03\\end\u{0041}"),
        b"abc\t\r\n\x1b\x03\\endA"
    );

    let rules = vec![
        TriggerRule {
            id: "first".to_string(),
            name: "First".to_string(),
            enabled: true,
            match_mode: TriggerMatchMode::Keyword,
            pattern: "ERR".to_string(),
            stop_on_match: true,
            ..TriggerRule::default()
        },
        TriggerRule {
            id: "second".to_string(),
            name: "Second".to_string(),
            enabled: true,
            match_mode: TriggerMatchMode::Keyword,
            pattern: "ERR".to_string(),
            stop_on_match: false,
            ..TriggerRule::default()
        },
    ];
    let engine = TriggerMatcherEngine::new();
    engine.rebuild(&rules);
    let hits = engine.evaluate_line("ERR happened", &SessionMatchMetadata::default());
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rule.id, "first");
}

#[test]
fn auto_prefilter_extraction_handles_escaped_literals_and_skips_alternations() {
    assert_eq!(
        extract_safe_literal_prefilter(r"\[sudo\] password for (\S+):"),
        Some("[sudo] password for ".to_string())
    );
    assert_eq!(
        extract_safe_literal_prefilter(r"(?i)^ERROR: (\d+)"),
        Some("ERROR: ".to_string())
    );
    assert_eq!(extract_safe_literal_prefilter(r"foo|bar"), None);
    assert_eq!(extract_safe_literal_prefilter(r"\d+ errors"), None);
}
