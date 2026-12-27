//! High-density evaluation, rate-limiting, focus/status filtering, command extraction,
//! history cap, and tag-building tests for `pawsh-plugin-notifications` (public stable API only).

use std::time::{Duration, Instant};

use pawsh_core::{PaneId, SessionId, TabId};
use pawsh_plugin_api::{
    NotificationUrgency, TerminalNotificationPayload, TerminalNotificationSource,
};
use pawsh_plugin_notifications::{
    BELL_COOLDOWN, CRITICAL_OSC_COOLDOWN_FLOOR_MS, CommandFinishedInput, HistoryRecordInput,
    MAX_HISTORY_ENTRIES, MAX_OSC_COOLDOWN_MS, MAX_OSC_PER_MINUTE, NotificationHistoryKind,
    NotificationsConfig, NotificationsState, NotifyFocusScope, NotifyStatusFilter, SessionBinding,
    TerminalNotificationInput, bell_notification_tag, build_test_notification,
    command_notification_tag, evaluate_bell, evaluate_command_finished,
    evaluate_terminal_notification, extract_command_program, format_exit_code,
    format_ignored_commands_csv, is_command_ignored, normalize_program_name,
    parse_ignored_commands_csv, sanitize_command_preview, sanitize_notification_text,
    terminal_notification_tag, urgency_from_index, urgency_index, urgency_rank,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_scope_status_filter_and_urgency_mappings() {
        assert!(!NotifyFocusScope::UnfocusedWindowOrTab.allows(true, true));
        assert!(NotifyFocusScope::UnfocusedWindowOrTab.allows(true, false));
        assert!(NotifyFocusScope::UnfocusedWindowOrTab.allows(false, true));

        assert!(!NotifyFocusScope::UnfocusedWindowOnly.allows(true, false));
        assert!(NotifyFocusScope::UnfocusedWindowOnly.allows(false, true));

        assert!(NotifyFocusScope::Always.allows(true, true));

        for scope in NotifyFocusScope::ALL {
            assert_eq!(NotifyFocusScope::from_index(scope.index()), Some(scope));
        }
        assert_eq!(NotifyFocusScope::from_index(99), None);

        assert!(NotifyStatusFilter::All.allows(Some(0)));
        assert!(NotifyStatusFilter::All.allows(Some(2)));
        assert!(NotifyStatusFilter::FailedOnly.allows(Some(1)));
        assert!(!NotifyStatusFilter::FailedOnly.allows(Some(0)));
        assert!(!NotifyStatusFilter::FailedOnly.allows(None));
        assert!(NotifyStatusFilter::SucceededOnly.allows(Some(0)));
        assert!(NotifyStatusFilter::SucceededOnly.allows(None));
        assert!(!NotifyStatusFilter::SucceededOnly.allows(Some(127)));

        for f in NotifyStatusFilter::ALL {
            assert_eq!(NotifyStatusFilter::from_index(f.index()), Some(f));
        }
        assert_eq!(NotifyStatusFilter::from_index(99), None);

        assert!(urgency_rank(NotificationUrgency::Low) < urgency_rank(NotificationUrgency::Normal));
        assert!(
            urgency_rank(NotificationUrgency::Normal) < urgency_rank(NotificationUrgency::Critical)
        );
        for u in [
            NotificationUrgency::Low,
            NotificationUrgency::Normal,
            NotificationUrgency::Critical,
        ] {
            assert_eq!(urgency_from_index(urgency_index(u)), Some(u));
        }
        assert_eq!(urgency_from_index(3), None);
    }

    #[test]
    fn command_program_extraction_ignored_csv_and_text_sanitization() {
        assert_eq!(
            normalize_program_name("C:\\Windows\\System32\\SSH.EXE"),
            "ssh"
        );
        assert_eq!(normalize_program_name("\"/usr/bin/nvim\""), "nvim");

        assert_eq!(
            extract_command_program("RUST_LOG=debug sudo -u root -E /usr/bin/vim Cargo.toml")
                .as_deref(),
            Some("vim")
        );
        assert_eq!(
            extract_command_program("env -u FOO -- htop").as_deref(),
            Some("htop")
        );
        assert_eq!(extract_command_program("   FOO=1 BAR=2  "), None);

        let parsed = parse_ignored_commands_csv("vim, SSH.exe , , nvim\nhtop");
        assert!(is_command_ignored("sudo ssh prod", &parsed));
        assert!(!is_command_ignored("cargo build --release", &parsed));
        let csv = format_ignored_commands_csv(&parsed);
        assert!(csv.contains("vim"));
        assert!(csv.contains("ssh"));

        // Preview & notification text strip control chars and truncate cleanly.
        let noisy = format!("echo\x07\x1b[31m {}", "x".repeat(200));
        let preview = sanitize_command_preview(&noisy);
        assert!(!preview.contains('\x07'));
        assert!(preview.chars().count() <= 97);

        let body = sanitize_notification_text("hello\n\tworld\x00!", 64);
        assert!(!body.contains('\0'));
        assert_ne!(format_exit_code(137), "");
    }

    #[test]
    fn command_finished_bell_and_osc_evaluation_rules() {
        let tab = TabId::new();
        let pane = PaneId::new();
        let sid = SessionId::new();
        let mut cfg = NotificationsConfig {
            min_duration_secs: 5,
            ..NotificationsConfig::default()
        };

        let base_input = CommandFinishedInput {
            window_id: 1,
            tab_id: tab,
            pane_id: pane,
            block_id: 77,
            command: "cargo test",
            exit_code: Some(0),
            duration_ms: 8_000,
            session_title: "dev",
            window_focused: false,
            pane_focused: true,
        };

        // Eligible when unfocused and duration >= 5s.
        let payload = evaluate_command_finished(&cfg, &base_input).expect("should notify");
        assert_eq!(payload.tag, command_notification_tag(1, tab, pane, 77));

        // Too short -> suppressed.
        let mut short = base_input;
        short.duration_ms = 2_000;
        assert!(evaluate_command_finished(&cfg, &short).is_none());

        // Ignored interactive command -> suppressed.
        let mut ignored = base_input;
        ignored.command = "nvim README.md";
        assert!(evaluate_command_finished(&cfg, &ignored).is_none());

        // Focused window + pane under UnfocusedWindowOrTab -> suppressed.
        let mut focused = base_input;
        focused.window_focused = true;
        focused.pane_focused = true;
        assert!(evaluate_command_finished(&cfg, &focused).is_none());

        // Bell evaluation respects `notify_on_bell`.
        let binding = SessionBinding {
            window_id: 1,
            tab_id: tab,
            pane_id: pane,
            title: "shell".to_string(),
        };
        assert!(evaluate_bell(&cfg, &binding, false, false).is_none());
        cfg.notify_on_bell = true;
        let bell = evaluate_bell(&cfg, &binding, false, false).expect("bell enabled");
        assert_eq!(bell.tag, bell_notification_tag(1, tab, pane));

        // Critical OSC 99 bypasses focus suppression when `critical_always_notify = true`.
        let notif = TerminalNotificationPayload {
            source: TerminalNotificationSource::Osc99,
            title: Some("Deploy Failed".to_string()),
            body: "OOMKilled".to_string(),
            urgency: NotificationUrgency::Critical,
            id: Some("job/42;bad!".to_string()),
        };
        let osc_in = TerminalNotificationInput {
            session_id: sid,
            window_id: Some(1),
            tab_id: Some(tab),
            pane_id: Some(pane),
            session_title: "prod",
            window_focused: true,
            pane_focused: true,
            seq: 9,
            notification: &notif,
        };
        let osc_payload =
            evaluate_terminal_notification(&cfg, &osc_in).expect("critical OSC bypasses focus");
        assert!(osc_payload.tag.starts_with("pawsh.osc:osc99:"));
        assert!(!osc_payload.tag.contains('/'));
        assert!(!osc_payload.tag.contains(';'));

        // Low urgency filtered out when min_osc_urgency = Normal.
        cfg.min_osc_urgency = NotificationUrgency::Normal;
        let low_notif = TerminalNotificationPayload {
            source: TerminalNotificationSource::Osc9,
            title: None,
            body: "minor".to_string(),
            urgency: NotificationUrgency::Low,
            id: None,
        };
        let low_in = TerminalNotificationInput {
            window_focused: false,
            pane_focused: false,
            notification: &low_notif,
            ..osc_in
        };
        assert!(evaluate_terminal_notification(&cfg, &low_in).is_none());
        let _ = build_test_notification();
        let _ = terminal_notification_tag(
            TerminalNotificationSource::Osc777,
            sid,
            None,
            None,
            None,
            None,
            1,
        );
    }

    #[test]
    fn state_enforces_bell_osc_rate_limits_history_cap_and_auto_dismiss_tags() {
        let mut state = NotificationsState::default();
        state.activate_with(None);
        let sid = SessionId::new();
        let tab = TabId::new();
        let pane = PaneId::new();
        let t0 = Instant::now();

        // BEL cooldown blocks rapid duplicates and allows after BELL_COOLDOWN.
        assert!(state.check_and_record_bell_cooldown(sid, t0));
        assert!(!state.check_and_record_bell_cooldown(sid, t0 + Duration::from_millis(500)));
        assert!(state.check_and_record_bell_cooldown(sid, t0 + BELL_COOLDOWN));

        // OSC rate limit: Normal obeys osc_cooldown_ms (1500ms); Critical uses 250ms floor;
        // burst cap halts after MAX_OSC_PER_MINUTE within 60s.
        assert!(state.check_and_record_osc_rate_limit(sid, NotificationUrgency::Normal, t0));
        assert!(!state.check_and_record_osc_rate_limit(
            sid,
            NotificationUrgency::Normal,
            t0 + Duration::from_millis(500),
        ));
        assert!(state.check_and_record_osc_rate_limit(
            sid,
            NotificationUrgency::Critical,
            t0 + Duration::from_millis(CRITICAL_OSC_COOLDOWN_FLOOR_MS),
        ));

        let sid_burst = SessionId::new();
        state.config.osc_cooldown_ms = 0;
        for i in 0..MAX_OSC_PER_MINUTE {
            assert!(
                state.check_and_record_osc_rate_limit(
                    sid_burst,
                    NotificationUrgency::Normal,
                    t0 + Duration::from_millis(u64::from(i)),
                ),
                "expected burst item {i} allowed"
            );
        }
        assert!(!state.check_and_record_osc_rate_limit(
            sid_burst,
            NotificationUrgency::Normal,
            t0 + Duration::from_secs(10),
        ));
        // Window resets cleanly after 60s.
        assert!(state.check_and_record_osc_rate_limit(
            sid_burst,
            NotificationUrgency::Normal,
            t0 + Duration::from_secs(61),
        ));

        // History cap bounds length at MAX_HISTORY_ENTRIES and Kitty OSC 99 ID deduplicates in place.
        for i in 0..(MAX_HISTORY_ENTRIES + 12) {
            state.record_history_item(HistoryRecordInput {
                tag: format!("pawsh.tag.{i}"),
                kind: NotificationHistoryKind::Test,
                title: format!("Title {i}"),
                body: "Body".to_string(),
                session_id: Some(sid),
                tab_id: Some(tab),
                pane_id: Some(pane),
                session_label: "dev".to_string(),
            });
        }
        assert_eq!(state.history.len(), MAX_HISTORY_ENTRIES);

        let same_tag = "pawsh.osc:osc99:1:0:0:0:id:deploy".to_string();
        state.record_history_item(HistoryRecordInput {
            tag: same_tag.clone(),
            kind: NotificationHistoryKind::TerminalOsc {
                source: TerminalNotificationSource::Osc99,
                urgency: NotificationUrgency::Normal,
                protocol_id: Some("deploy".to_string()),
            },
            title: "Step 1".to_string(),
            body: "Running".to_string(),
            session_id: Some(sid),
            tab_id: Some(tab),
            pane_id: Some(pane),
            session_label: "prod".to_string(),
        });
        state.record_history_item(HistoryRecordInput {
            tag: same_tag.clone(),
            kind: NotificationHistoryKind::TerminalOsc {
                source: TerminalNotificationSource::Osc99,
                urgency: NotificationUrgency::Normal,
                protocol_id: Some("deploy".to_string()),
            },
            title: "Step 2".to_string(),
            body: "Done".to_string(),
            session_id: Some(sid),
            tab_id: Some(tab),
            pane_id: Some(pane),
            session_label: "prod".to_string(),
        });
        assert_eq!(
            state.history.iter().filter(|h| h.tag == same_tag).count(),
            1
        );
        assert_eq!(state.history[0].title, "Step 2");

        // Tracked notification auto-dismiss draining by tab, pane, and session close.
        state.track_sent_notification("t1".to_string(), sid, tab, pane);
        assert_eq!(state.take_tags_for_tab(tab), vec!["t1".to_string()]);
        state.track_sent_notification("t2".to_string(), sid, tab, pane);
        assert_eq!(state.take_tags_for_pane(pane), vec!["t2".to_string()]);
        state.track_sent_notification("t3".to_string(), sid, tab, pane);
        assert_eq!(state.forget_session(sid), vec!["t3".to_string()]);

        // Config clamps excessive osc_cooldown_ms.
        let cfg = NotificationsConfig {
            osc_cooldown_ms: MAX_OSC_COOLDOWN_MS * 10,
            ..NotificationsConfig::default()
        };
        let reloaded = NotificationsConfig::from_toml(Some(&cfg.to_toml()));
        assert_eq!(reloaded.osc_cooldown_ms, MAX_OSC_COOLDOWN_MS);
    }
}
