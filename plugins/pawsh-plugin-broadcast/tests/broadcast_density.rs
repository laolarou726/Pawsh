//! High-density multi-window target selection, production safety guard, UTF-8 cursor editing,
//! command history cap/draft restoration, and keyboard/message handling tests for `pawsh-plugin-broadcast`.

use std::sync::Arc;

use gpui_kit::{Keystroke, Modifiers};
use parking_lot::RwLock;
use pawsh_core::{PaneId, SessionId, TabId, WindowId};
use pawsh_plugin_api::{BroadcastTargetInfo, HostAction};
use pawsh_plugin_broadcast::{
    BroadcastConfig, BroadcastMessage, BroadcastState, BroadcastUiPlugin, is_prod_env_tag,
};

fn make_target(win: WindowId, label: &str, env_tag: Option<&str>) -> BroadcastTargetInfo {
    BroadcastTargetInfo {
        window_id: win,
        window_title: "Pawsh".to_string(),
        tab_id: TabId::new(),
        tab_title: label.to_string(),
        pane_id: PaneId::new(),
        session_id: SessionId::new(),
        label: label.to_string(),
        transport_id: "ssh".to_string(),
        env_tag: env_tag.map(str::to_string),
        connected: true,
    }
}

fn ks(key: &str, key_char: Option<&str>, modifiers: Modifiers) -> Keystroke {
    Keystroke {
        modifiers,
        key: key.to_string(),
        key_char: key_char.map(str::to_string),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prod_env_tag_classifier_and_config_roundtrip() {
        for prod in [
            "prod",
            "PROD",
            " production ",
            "prd",
            "prod-us-east",
            "eu-west-prod",
            "my-production-db",
        ] {
            assert!(is_prod_env_tag(Some(prod)), "expected prod for '{prod}'");
        }
        for non_prod in ["dev", "staging", "qa", "sandbox", "local", ""] {
            assert!(
                !is_prod_env_tag(Some(non_prod)),
                "expected non-prod for '{non_prod}'"
            );
        }
        assert!(!is_prod_env_tag(None));

        let cfg = BroadcastConfig {
            auto_select_current_window: false,
            require_prod_confirm: false,
        };
        assert_eq!(BroadcastConfig::from_toml(Some(&cfg.to_toml())), cfg);
        assert_eq!(
            BroadcastConfig::from_toml(Some(&toml::Value::Boolean(true))),
            BroadcastConfig::default()
        );
    }

    #[test]
    fn open_bar_selects_current_window_and_prod_guard_blocks_until_armed() {
        let win_a = WindowId::new();
        let win_b = WindowId::new();
        let dev_a = make_target(win_a, "dev-1", Some("dev"));
        let prod_b = make_target(win_b, "prod-1", Some("prod"));
        let targets = vec![dev_a.clone(), prod_b.clone()];

        let mut state = BroadcastState::default();
        state.activate_with(None);
        state.open_bar(&targets, win_a);

        // Only current window target (dev_a) auto-selected -> not blocked by prod guard.
        assert_eq!(state.active_selected_ids(&targets), vec![dev_a.session_id]);
        assert!(!state.is_blocked_by_prod_guard(&targets));

        // Selecting prod_b triggers production safety guard.
        state.toggle_target(prod_b.session_id);
        assert_eq!(state.selected_prod_count(&targets), 1);
        assert!(state.is_blocked_by_prod_guard(&targets));

        // Sending input or raw Ctrl+C while blocked must NOT emit SendBroadcastInput.
        state.insert_str("uptime");
        let blocked_actions = state.dispatch_current_input(&targets, true);
        assert!(
            !blocked_actions
                .iter()
                .any(|a| matches!(a, HostAction::SendBroadcastInput { .. }))
        );
        let blocked_raw = state.dispatch_raw_bytes(&targets, vec![0x03]);
        assert!(
            !blocked_raw
                .iter()
                .any(|a| matches!(a, HostAction::SendBroadcastInput { .. }))
        );

        // Arming prod confirmation allows broadcast to both targets and records history.
        state.prod_confirmed = true;
        let sent_actions = state.dispatch_current_input(&targets, true);
        assert!(sent_actions.iter().any(|a| matches!(
            a,
            HostAction::SendBroadcastInput { session_ids, bytes }
                if session_ids == &[dev_a.session_id, prod_b.session_id] && bytes == b"uptime\r"
        )));
        assert_eq!(state.last_broadcast, Some((2, 7)));
        assert_eq!(state.history, vec!["uptime".to_string()]);

        // Closing prod session automatically clears its selection and disarms prod_confirmed.
        state.forget_session(prod_b.session_id);
        assert!(!state.prod_confirmed);
        assert_eq!(state.selected_prod_count(&targets), 0);
    }

    #[test]
    fn utf8_editing_history_draft_restoration_and_cap_enforcement() {
        let win = WindowId::new();
        let target = make_target(win, "local", None);
        let targets = vec![target];

        let mut state = BroadcastState::default();
        state.activate_with(None);
        state.open_bar(&targets, win);

        // Insert multibyte UTF-8 (CJK + emoji), move cursor, delete word/char safely.
        state.insert_str("echo 你好 🚀");
        state.move_left();
        let (before, after) = state.split_input_at_cursor();
        assert_eq!(after, "🚀");
        assert!(before.ends_with(' '));
        assert!(state.delete_forward());
        assert_eq!(state.input_buffer, "echo 你好 ");
        assert!(state.backspace());
        assert_eq!(state.input_buffer, "echo 你好");
        state.move_home();
        assert!(state.delete_word_forward());
        state.move_end();
        assert!(state.delete_to_line_start());
        assert_eq!(state.input_buffer, "");

        // Fill history past MAX_HISTORY_ENTRIES (200) and verify bounded retention & deduplication.
        for i in 0..210 {
            state.insert_str(&format!("cmd-{i}"));
            let _ = state.dispatch_current_input(&targets, true);
        }
        assert_eq!(state.history.len(), 200);
        assert_eq!(state.history.first().map(String::as_str), Some("cmd-10"));
        assert_eq!(state.history.last().map(String::as_str), Some("cmd-209"));

        // Draft is preserved across history_prev -> history_next round-trip.
        state.insert_str("unsent-draft");
        assert!(state.history_prev());
        assert_eq!(state.input_buffer, "cmd-209");
        assert!(state.history_prev());
        assert_eq!(state.input_buffer, "cmd-208");
        assert!(state.history_next());
        assert_eq!(state.input_buffer, "cmd-209");
        assert!(state.history_next());
        assert_eq!(state.input_buffer, "unsent-draft");
        assert!(!state.history_next());
    }

    #[test]
    fn ui_plugin_headless_messages_keys_paste_and_empty_ctrl_c_sigint() {
        let win = WindowId::new();
        let t1 = make_target(win, "node-1", Some("dev"));
        let targets = vec![t1.clone()];

        let shared = Arc::new(RwLock::new(BroadcastState::default()));
        shared.write().activate_with(None);
        let ui = BroadcastUiPlugin::with_shared(Arc::clone(&shared));

        // Toggle open + select target via pure messages.
        let _ = ui.process_message(BroadcastMessage::ToggleMode);
        let _ = ui.process_message(BroadcastMessage::SelectAll(vec![t1.session_id]));
        assert!(shared.read().broadcast_open);

        // Empty input + Ctrl+C sends raw SIGINT (0x03) to selected targets.
        let ctrl_c = ks(
            "c",
            None,
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
        );
        let sigint_actions = ui
            .process_key_down(&ctrl_c, &targets)
            .expect("Ctrl+C handled");
        assert!(sigint_actions.iter().any(|a| matches!(
            a,
            HostAction::SendBroadcastInput { bytes, .. } if bytes == &[0x03]
        )));

        // Multi-line paste normalizes newlines to single spaces and text_input strips control chars.
        assert!(ui.process_paste("line1\r\nline2").is_some());
        assert_eq!(shared.read().input_buffer, "line1  line2");
        assert!(ui.process_text_input("\x07ok").is_some());
        assert_eq!(shared.read().input_buffer, "line1  line2ok");

        // Shift+Enter sends WITHOUT trailing CR.
        let shift_enter = ks(
            "enter",
            None,
            Modifiers {
                shift: true,
                ..Modifiers::default()
            },
        );
        let no_cr = ui
            .process_key_down(&shift_enter, &targets)
            .expect("Shift+Enter handled");
        assert!(no_cr.iter().any(|a| matches!(
            a,
            HostAction::SendBroadcastInput { bytes, .. } if bytes == b"line1  line2ok"
        )));

        // Escape blurs input without closing bar; CloseMode closes bar cleanly.
        let esc = ks("escape", None, Modifiers::default());
        let _ = ui.process_key_down(&esc, &targets);
        assert!(shared.read().broadcast_open);
        assert!(!shared.read().input_focused);
        let _ = ui.process_message(BroadcastMessage::CloseMode);
        assert!(!shared.read().broadcast_open);
    }
}
