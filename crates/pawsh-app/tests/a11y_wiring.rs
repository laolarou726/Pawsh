//! End-to-end integration tests for Pawsh P3.4 accessibility wiring (`pawsh-app` + `pawsh-ui::a11y`),
//! exercising `A11yController::with_bridge(TestA11yBridge::new())` across terminal snapshot sync,
//! Vi/Hints mode & hovered-hyperlink announcements, OSC 133 command completion, OSC 9/99/777
//! notifications, multi-line paste & `PROD`/`STAGING` danger-guard announcements, bilingual `en`/`zh-CN`
//! bundle registration, zero-overhead inactive fast-paths, and nested modal focus-trap push/pop restoration.

use pawsh_app::workbench::a11y::{
    A11Y_I18N_OWNER, A11Y_NODE_CLEAR_HISTORY_CANCEL, A11Y_NODE_CLEAR_HISTORY_CONFIRM,
    A11Y_NODE_CLEAR_HISTORY_DIALOG, A11Y_NODE_CLOSE_CONFIRM_CANCEL,
    A11Y_NODE_CLOSE_CONFIRM_CONFIRM, A11Y_NODE_CLOSE_CONFIRM_DIALOG,
    A11Y_NODE_CLOSE_CONFIRM_REMEMBER, A11Y_NODE_COMMAND_GUARD_CANCEL,
    A11Y_NODE_COMMAND_GUARD_CLEAR, A11Y_NODE_COMMAND_GUARD_DIALOG, A11Y_NODE_COMMAND_GUARD_EXECUTE,
    A11Y_NODE_COMMAND_GUARD_INPUT, A11Y_NODE_CONFIG_RECOVERY_BANNER,
    A11Y_NODE_CONFIG_RECOVERY_OPEN, A11Y_NODE_CONFIG_RECOVERY_RELOAD,
    A11Y_NODE_CONFIG_RECOVERY_RESET, A11Y_NODE_HISTORY_CLOSE, A11Y_NODE_HISTORY_DELETE,
    A11Y_NODE_HISTORY_DIALOG, A11Y_NODE_HISTORY_FILTERS, A11Y_NODE_HISTORY_INPUT,
    A11Y_NODE_HISTORY_INSERT, A11Y_NODE_HISTORY_LIST, A11Y_NODE_HISTORY_RUN,
    A11Y_NODE_MANAGE_LAUNCH_CLOSE, A11Y_NODE_MANAGE_LAUNCH_DIALOG, A11Y_NODE_MANAGE_LAUNCH_SAVE,
    A11Y_NODE_MCP_APPROVAL_APPROVE, A11Y_NODE_MCP_APPROVAL_CONFIRM_CHK,
    A11Y_NODE_MCP_APPROVAL_DENY, A11Y_NODE_MCP_APPROVAL_DIALOG, A11Y_NODE_PASTE_CONFIRM_CANCEL,
    A11Y_NODE_PASTE_CONFIRM_DIALOG, A11Y_NODE_PASTE_CONFIRM_PASTE, A11Y_NODE_PASTE_CONFIRM_SINGLE,
    A11Y_NODE_PLUGIN_OVERLAY_CLOSE, A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
    A11Y_NODE_PLUGIN_OVERLAY_INPUT, A11Y_NODE_PLUGIN_OVERLAY_LIST, A11Y_NODE_PLUGIN_PERM_APPROVE,
    A11Y_NODE_PLUGIN_PERM_CANCEL, A11Y_NODE_PLUGIN_PERM_DIALOG, A11Y_NODE_PLUGIN_PERM_LIST,
    A11Y_NODE_PROFILE_EDITOR_CANCEL, A11Y_NODE_PROFILE_EDITOR_CONTENT,
    A11Y_NODE_PROFILE_EDITOR_DIALOG, A11Y_NODE_PROFILE_EDITOR_SAVE, A11Y_NODE_SAVE_LAUNCH_CANCEL,
    A11Y_NODE_SAVE_LAUNCH_DESC, A11Y_NODE_SAVE_LAUNCH_DIALOG, A11Y_NODE_SAVE_LAUNCH_NAME,
    A11Y_NODE_SAVE_LAUNCH_SUBMIT, A11Y_NODE_SETTINGS_CLOSE, A11Y_NODE_SETTINGS_CONTENT,
    A11Y_NODE_SETTINGS_DIALOG, A11Y_NODE_SETTINGS_NAV, A11Y_NODE_WORKSPACE_TRUST_APPROVE,
    A11Y_NODE_WORKSPACE_TRUST_CANCEL, A11Y_NODE_WORKSPACE_TRUST_DIALOG,
    A11Y_NODE_WORKSPACE_TRUST_RESTRICTED, ConfigRecoveryA11yLabels,
    FOCUS_SCOPE_CLEAR_HISTORY_CONFIRM, FOCUS_SCOPE_CLOSE_CONFIRM, FOCUS_SCOPE_COMMAND_GUARD,
    FOCUS_SCOPE_HISTORY_SEARCH, FOCUS_SCOPE_MANAGE_LAUNCH_CONFIGS, FOCUS_SCOPE_MCP_APPROVAL,
    FOCUS_SCOPE_PASTE_CONFIRM, FOCUS_SCOPE_PLUGIN_OVERLAY, FOCUS_SCOPE_PLUGIN_PERMISSION,
    FOCUS_SCOPE_PROFILE_EDITOR, FOCUS_SCOPE_SAVE_LAUNCH_CONFIG, FOCUS_SCOPE_SETTINGS,
    FOCUS_SCOPE_WORKSPACE_TRUST, HistorySearchA11yLabels, McpApprovalA11yLabels,
    PluginPermissionA11yLabels, SaveLaunchConfigA11yLabels, WorkspaceTrustA11yLabels,
    announce_config_recovery, ensure_a11y_i18n_registered, format_danger_guard_summary,
    pane_a11y_node_id, pop_modal_scope_with_nodes, push_clear_history_confirm_modal_scope,
    push_close_confirm_modal_scope, push_command_guard_modal_scope,
    push_history_search_modal_scope, push_manage_launch_configs_modal_scope,
    push_mcp_approval_modal_scope, push_paste_confirm_modal_scope, push_plugin_overlay_modal_scope,
    push_plugin_permission_modal_scope, push_profile_editor_modal_scope,
    push_save_launch_config_modal_scope, push_settings_modal_scope,
    push_workspace_trust_modal_scope, sync_config_recovery_a11y, sync_root_focus_scope,
    sync_window_root_title, update_command_guard_modal_entries, update_mcp_approval_modal_entries,
};
use pawsh_core::{
    CompactCell, CursorState, HyperlinkSpec, I18nRegistry, Locale, NotificationProtocol, PaneId,
    PluginId, RowFlags, SelectionPoint, TerminalNotification, TerminalNotificationUrgency,
    TerminalRow, TerminalSelection, TerminalSize, TerminalSnapshot, global_i18n,
};
use pawsh_ui::a11y::{
    A11Y_BUNDLES, A11yAnnouncement, A11yBounds, A11yController, A11yLivePoliteness, A11yNode,
    A11yNodeId, A11yTreeUpdate, FocusKeyEvent, FocusMoveOutcome, FocusScopeId, NativeWindowHandle,
    PlatformA11yBackend, PlatformA11yBridge, PlatformA11yEvent, TerminalA11yModeState,
    TestA11yBridge,
};
use rustc_hash::FxHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[cfg(test)]
#[path = "a11y_p6/mod.rs"]
mod a11y_p6;

struct SharedTestBridge(Arc<TestA11yBridge>);

impl PlatformA11yBridge for SharedTestBridge {
    fn backend(&self) -> PlatformA11yBackend {
        self.0.backend()
    }
    fn is_active(&self) -> bool {
        self.0.is_active()
    }
    fn attach_window(&self, handle: NativeWindowHandle) {
        self.0.attach_window(handle);
    }
    fn push_tree_update(&self, update: &A11yTreeUpdate) {
        self.0.push_tree_update(update);
    }
    fn notify_focus_changed(&self, node: &A11yNode) {
        self.0.notify_focus_changed(node);
    }
    fn notify_value_changed(&self, node_id: A11yNodeId, value: &str) {
        self.0.notify_value_changed(node_id, value);
    }
    fn notify_name_changed(&self, node_id: A11yNodeId, name: &str) {
        self.0.notify_name_changed(node_id, name);
    }
    fn notify_text_selection_changed(
        &self,
        node_id: A11yNodeId,
        start_utf16: usize,
        end_utf16: usize,
    ) {
        self.0
            .notify_text_selection_changed(node_id, start_utf16, end_utf16);
    }
    fn notify_caret_moved(&self, node_id: A11yNodeId, char_offset: usize) {
        self.0.notify_caret_moved(node_id, char_offset);
    }
    fn notify_text_inserted(&self, node_id: A11yNodeId, offset: usize, text: &str) {
        self.0.notify_text_inserted(node_id, offset, text);
    }
    fn notify_window_activated(&self, title: &str) {
        self.0.notify_window_activated(title);
    }
    fn announce(&self, announcement: &A11yAnnouncement) {
        self.0.announce(announcement);
    }
}

fn make_snapshot_with_lines(lines: &[&str], generation: u64) -> TerminalSnapshot {
    let cols = 60usize;
    let rows = lines.len().max(4);
    let mut snap = TerminalSnapshot::blank(TerminalSize::new(
        u16::try_from(cols).unwrap_or(u16::MAX),
        u16::try_from(rows).unwrap_or(u16::MAX),
    ));
    snap.generation = generation;
    snap.cursor = CursorState {
        col: 0,
        row: 0,
        visible: true,
        ..CursorState::default()
    };
    let mut built_rows = Vec::with_capacity(rows);
    for row_idx in 0..rows {
        let text = lines.get(row_idx).copied().unwrap_or("");
        let mut cells = vec![CompactCell::blank(); cols];
        let mut hasher = FxHasher::default();
        let mut last_vis = None;
        for (col, ch) in text.chars().enumerate() {
            if col < cols {
                cells[col].ch = ch;
            }
        }
        for (col, cell) in cells.iter().enumerate() {
            cell.ch.hash(&mut hasher);
            if cell.ch != ' ' {
                last_vis = Some(u16::try_from(col).unwrap_or(u16::MAX));
            }
        }
        built_rows.push(Arc::new(TerminalRow {
            generation,
            content_hash: hasher.finish(),
            cells: cells.into_boxed_slice(),
            extras: None,
            last_visible_col: last_vis,
            row_flags: RowFlags::ASCII_ONLY,
            timestamp_unix_ms: 0,
        }));
    }
    snap.rows = built_rows.into();
    snap
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a11y_wiring_verifies_snapshot_sync_announcements_and_nested_modal_focus_restoration() {
        ensure_a11y_i18n_registered();
        assert_ne!(global_i18n().t("a11y.role.terminal"), "a11y.role.terminal");

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::new(A11Y_I18N_OWNER), A11Y_BUNDLES);
        assert_eq!(reg.t("a11y.role.terminal"), "Terminal");
        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.t("a11y.role.terminal"), "终端");

        let probe = Arc::new(TestA11yBridge::new());
        let mut ctrl = A11yController::with_bridge(
            "Pawsh",
            Locale::En,
            Box::new(SharedTestBridge(Arc::clone(&probe))),
        );
        ctrl.attach_window(NativeWindowHandle::Win32(0x1234));
        assert_eq!(probe.attached_window(), NativeWindowHandle::Win32(0x1234));

        let pane_id = PaneId::new();
        let term_node_id = pane_a11y_node_id(pane_id);
        sync_root_focus_scope(
            &mut ctrl,
            Some(pane_id),
            Some("prod-api — bash"),
            Locale::En,
        );
        sync_window_root_title(&mut ctrl, "prod-api — Pawsh");
        assert_eq!(ctrl.focus_manager().focused(), Some(term_node_id));
        assert!(probe.events().iter().any(|e| matches!(
            e,
            PlatformA11yEvent::NameChanged { node_id, name }
                if *node_id == A11yNodeId::ROOT && name == "prod-api — Pawsh"
        )));

        // 1. Initial & updated terminal snapshot sync (with selection, Vi/Hints mode, hovered link)
        let snap1 = make_snapshot_with_lines(&["$ ls -la", "Cargo.toml"], 1);
        let bounds = A11yBounds::new(0.0, 38.0, 960.0, 600.0);
        let base_mode = TerminalA11yModeState {
            session_label: Some("prod-api — bash".to_string()),
            ..Default::default()
        };
        ctrl.sync_terminal(
            A11yNodeId::ROOT,
            term_node_id,
            &snap1,
            &base_mode,
            bounds,
            true,
            100,
        )
        .expect("initial sync_terminal");

        probe.clear();
        let mut snap2 = make_snapshot_with_lines(&["$ ls -la", "Cargo.toml", "README.md"], 2);
        snap2.selection = Some(TerminalSelection {
            start: SelectionPoint { line: 1, col: 0 },
            end: SelectionPoint { line: 1, col: 9 },
            block: false,
        });
        let vi_link_mode = TerminalA11yModeState {
            vi_mode: true,
            hints_mode: false,
            hints_count: 0,
            active_hyperlink: Some(HyperlinkSpec::new("https://pawsh.dev/docs")),
            session_label: Some("prod-api — bash".to_string()),
        };
        ctrl.sync_terminal(
            A11yNodeId::ROOT,
            term_node_id,
            &snap2,
            &vi_link_mode,
            bounds,
            true,
            400,
        )
        .expect("vi + hyperlink + selection sync_terminal");

        let node = ctrl.tree().node(term_node_id).expect("terminal node");
        assert!(
            node.description
                .as_deref()
                .is_some_and(|d| d.contains("Vi mode") && d.contains("https://pawsh.dev/docs")),
            "expected Vi mode and hyperlink in node description, got: {:?}",
            node.description
        );
        assert!(probe.events().iter().any(|e| matches!(
            e,
            PlatformA11yEvent::TextSelectionChanged {
                node_id,
                start_utf16,
                end_utf16,
            } if *node_id == term_node_id && end_utf16 > start_utf16
        )));
        assert!(probe.announcements().iter().any(|a| {
            a.message.contains("Entered Copy / Vi mode")
                && a.politeness == A11yLivePoliteness::Assertive
        }));
        assert!(
            probe
                .announcements()
                .iter()
                .any(|a| a.message.contains("README.md")),
            "expected bounded output delta announcement, got: {:?}",
            probe.announcements()
        );

        // Hints mode transition
        probe.clear();
        let hints_mode = TerminalA11yModeState {
            vi_mode: false,
            hints_mode: true,
            hints_count: 3,
            active_hyperlink: None,
            session_label: Some("prod-api — bash".to_string()),
        };
        ctrl.sync_terminal(
            A11yNodeId::ROOT,
            term_node_id,
            &snap2,
            &hints_mode,
            bounds,
            true,
            700,
        )
        .expect("hints sync_terminal");
        assert!(
            probe
                .announcements()
                .iter()
                .any(|a| a.message.contains("Hints mode (3 hints)"))
        );

        // 2. CommandFinished, OSC 9/99/777 Notifications, Paste Confirm & PROD Danger Guard announcements
        probe.clear();
        assert!(
            ctrl.terminal_mut()
                .announce_command_finished(Some("cargo build"), Some(0), 1_000)
        );
        assert!(
            ctrl.terminal_mut()
                .announce_command_finished(Some("rm -rf /"), Some(1), 1_050)
        );
        assert!(ctrl.terminal_mut().announce_notification(
            &TerminalNotification {
                protocol: NotificationProtocol::Osc777,
                title: Some("Deploy".to_string()),
                body: "Rollout complete".to_string(),
                id: None,
                urgency: TerminalNotificationUrgency::Normal,
                occasion: None,
            },
            1_300,
        ));
        assert!(
            ctrl.terminal_mut()
                .announce_paste_confirmation(4, 128, 1_350)
        );
        let summary = format_danger_guard_summary(
            "PROD",
            "kubectl delete pod api-0",
            "Protected production cluster",
        );
        assert!(
            ctrl.terminal_mut()
                .announce_danger_confirmation(&summary, 1_360)
        );
        assert_eq!(ctrl.flush_announcements(), 5);

        let announcements = probe.announcements();
        assert_eq!(announcements.len(), 5);
        assert!(announcements[0].message.contains("cargo build"));
        assert_eq!(announcements[0].politeness, A11yLivePoliteness::Polite);
        assert!(announcements[1].message.contains("code 1"));
        assert_eq!(announcements[1].politeness, A11yLivePoliteness::Assertive);
        assert!(announcements[2].message.contains("Rollout complete"));
        assert!(announcements[3].message.contains("4 lines, 128 characters"));
        assert_eq!(announcements[3].politeness, A11yLivePoliteness::Assertive);
        assert!(announcements[4].message.contains("[PROD]"));
        assert_eq!(announcements[4].politeness, A11yLivePoliteness::Assertive);

        // Bilingual zh-CN live switch
        probe.clear();
        ctrl.set_locale(Locale::ZhCn);
        assert!(
            ctrl.terminal_mut()
                .announce_command_finished(Some("deploy.sh"), Some(127), 2_000)
        );
        assert_eq!(ctrl.flush_announcements(), 1);
        assert!(
            probe.announcements()[0].message.contains("退出码 127"),
            "expected zh-CN announcement, got: {:?}",
            probe.announcements()
        );
        ctrl.set_locale(Locale::En);

        // 3. Nested modal focus traps: Preferences -> Close Confirm -> Command Guard -> Plugin Overlay -> Paste Confirm
        // Push Preferences
        assert_eq!(
            push_settings_modal_scope(&mut ctrl, Locale::En),
            Some(A11Y_NODE_SETTINGS_NAV)
        );
        assert_eq!(ctrl.focus_manager().active_scope(), FOCUS_SCOPE_SETTINGS);
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_SETTINGS_CONTENT)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_SETTINGS_CLOSE)
        );

        // Push Close Confirm nested on top of Preferences (remembering SETTINGS_CLOSE)
        assert_eq!(
            push_close_confirm_modal_scope(
                &mut ctrl,
                "Close Window?",
                "Remember",
                "Cancel",
                "Close"
            ),
            Some(A11Y_NODE_CLOSE_CONFIRM_REMEMBER)
        );
        assert_eq!(
            ctrl.focus_manager().active_scope(),
            FOCUS_SCOPE_CLOSE_CONFIRM
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_CLOSE_CONFIRM_CANCEL)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_CLOSE_CONFIRM_CONFIRM)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: true }),
            FocusMoveOutcome::Moved(A11Y_NODE_CLOSE_CONFIRM_CANCEL)
        );

        // Pop Close Confirm -> exact focus restored to SETTINGS_CLOSE
        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_CLOSE_CONFIRM,
                A11Y_NODE_CLOSE_CONFIRM_DIALOG,
            ),
            Some(A11Y_NODE_SETTINGS_CLOSE)
        );
        assert_eq!(ctrl.focus_manager().active_scope(), FOCUS_SCOPE_SETTINGS);
        assert_eq!(ctrl.tree().focus(), Some(A11Y_NODE_SETTINGS_CLOSE));

        // Pop Preferences -> exact focus restored back to terminal pane
        assert_eq!(
            pop_modal_scope_with_nodes(&mut ctrl, FOCUS_SCOPE_SETTINGS, A11Y_NODE_SETTINGS_DIALOG),
            Some(term_node_id)
        );
        assert_eq!(ctrl.focus_manager().active_scope(), FocusScopeId::ROOT);
        assert_eq!(ctrl.focus_manager().focused(), Some(term_node_id));
        assert_eq!(ctrl.tree().focus(), Some(term_node_id));

        // Command Guard with typed confirmation disables Execute until phrase matches
        assert_eq!(
            push_command_guard_modal_scope(&mut ctrl, "Confirm", true, false, false, Locale::En),
            Some(A11Y_NODE_COMMAND_GUARD_INPUT)
        );
        assert_eq!(
            ctrl.focus_manager().active_scope(),
            FOCUS_SCOPE_COMMAND_GUARD
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_COMMAND_GUARD_CLEAR)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_COMMAND_GUARD_CANCEL)
        );
        // Wraps directly back to INPUT because EXECUTE is disabled
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_COMMAND_GUARD_INPUT)
        );
        // Enable Execute once typed phrase matches
        update_command_guard_modal_entries(&mut ctrl, true, false, true);
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: true }),
            FocusMoveOutcome::Moved(A11Y_NODE_COMMAND_GUARD_EXECUTE)
        );
        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_COMMAND_GUARD,
                A11Y_NODE_COMMAND_GUARD_DIALOG,
            ),
            Some(term_node_id)
        );

        // Plugin Z5 Overlay & Paste Confirm focus traps restore exact terminal focus
        assert_eq!(
            push_plugin_overlay_modal_scope(&mut ctrl, "Command Palette", Locale::En),
            Some(A11Y_NODE_PLUGIN_OVERLAY_INPUT)
        );
        assert_eq!(
            ctrl.focus_manager().active_scope(),
            FOCUS_SCOPE_PLUGIN_OVERLAY
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_OVERLAY_LIST)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_OVERLAY_CLOSE)
        );
        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_PLUGIN_OVERLAY,
                A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
            ),
            Some(term_node_id)
        );

        assert_eq!(
            push_paste_confirm_modal_scope(&mut ctrl, Locale::En),
            Some(A11Y_NODE_PASTE_CONFIRM_CANCEL)
        );
        assert_eq!(
            ctrl.focus_manager().active_scope(),
            FOCUS_SCOPE_PASTE_CONFIRM
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_PASTE_CONFIRM_SINGLE)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_PASTE_CONFIRM_PASTE)
        );
        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_PASTE_CONFIRM,
                A11Y_NODE_PASTE_CONFIRM_DIALOG,
            ),
            Some(term_node_id)
        );
        assert!(!ctrl.focus_manager().is_trapped());
        assert_eq!(ctrl.tree().focus(), Some(term_node_id));
        ctrl.tree()
            .validate()
            .expect("A11yTree invariants remain valid");
    }

    #[test]
    fn a11y_wiring_syncs_and_clears_config_recovery_banner_alert_and_buttons() {
        let probe = Arc::new(TestA11yBridge::new());
        let mut ctrl = A11yController::with_bridge(
            "Pawsh",
            Locale::En,
            Box::new(SharedTestBridge(Arc::clone(&probe))),
        );
        let pane_id = PaneId::new();
        sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("local"), Locale::En);

        probe.clear();
        sync_config_recovery_a11y(
            &mut ctrl,
            Some(ConfigRecoveryA11yLabels {
                banner_label: "Configuration recovery alert: invalid TOML at line 3",
                open_file_label: "Open file",
                reload_label: "Reload",
                reset_label: "Reset to defaults",
                busy: false,
            }),
        );
        announce_config_recovery(
            &ctrl,
            "Configuration recovery alert: invalid TOML at line 3",
            true,
        );

        let banner = ctrl
            .tree()
            .node(A11Y_NODE_CONFIG_RECOVERY_BANNER)
            .expect("config recovery alert node registered");
        assert_eq!(banner.role, pawsh_ui::a11y::A11yRole::Alert);
        assert!(banner.label.contains("invalid TOML"));
        assert!(ctrl.tree().node(A11Y_NODE_CONFIG_RECOVERY_OPEN).is_some());
        assert!(
            !ctrl
                .tree()
                .node(A11Y_NODE_CONFIG_RECOVERY_RELOAD)
                .expect("reload button node")
                .state
                .disabled
        );
        assert!(
            !ctrl
                .tree()
                .node(A11Y_NODE_CONFIG_RECOVERY_RESET)
                .expect("reset button node")
                .state
                .disabled
        );
        assert!(probe.announcements().iter().any(|a| {
            a.politeness == A11yLivePoliteness::Assertive && a.message.contains("line 3")
        }));
        ctrl.tree()
            .validate()
            .expect("tree valid with recovery banner mounted");

        // Busy state marks Reload & Reset buttons disabled in the a11y tree.
        sync_config_recovery_a11y(
            &mut ctrl,
            Some(ConfigRecoveryA11yLabels {
                banner_label: "配置恢复警告：第 3 行语法错误",
                open_file_label: "打开文件",
                reload_label: "重新加载",
                reset_label: "恢复默认",
                busy: true,
            }),
        );
        assert!(
            ctrl.tree()
                .node(A11Y_NODE_CONFIG_RECOVERY_RELOAD)
                .expect("reload button while busy")
                .state
                .disabled
        );
        assert!(
            ctrl.tree()
                .node(A11Y_NODE_CONFIG_RECOVERY_RESET)
                .expect("reset button while busy")
                .state
                .disabled
        );

        // Exiting recovery removes the alert banner subtree cleanly.
        probe.clear();
        sync_config_recovery_a11y(&mut ctrl, None);
        announce_config_recovery(&ctrl, "Configuration reloaded successfully", false);
        assert!(ctrl.tree().node(A11Y_NODE_CONFIG_RECOVERY_BANNER).is_none());
        assert!(ctrl.tree().node(A11Y_NODE_CONFIG_RECOVERY_OPEN).is_none());
        assert!(probe.announcements().iter().any(|a| {
            a.politeness == A11yLivePoliteness::Polite && a.message.contains("reloaded")
        }));
        ctrl.tree()
            .validate()
            .expect("tree valid after removing recovery banner");
    }

    #[test]
    fn guarded_rerun_command_modal_announces_assertively_and_restores_pane_focus() {
        ensure_a11y_i18n_registered();
        let probe = Arc::new(TestA11yBridge::new());
        let mut ctrl = A11yController::with_bridge(
            "Pawsh Rerun Guard Test",
            Locale::En,
            Box::new(SharedTestBridge(Arc::clone(&probe))),
        );
        let pane_id = PaneId::new();
        let pane_node = pane_a11y_node_id(pane_id);
        sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("prod-web-01"), Locale::En);
        assert_eq!(ctrl.focus_manager().focused(), Some(pane_node));

        // Simulate rerun guard intercepting a PROD command without typed confirmation.
        probe.clear();
        let summary = format_danger_guard_summary(
            "PROD",
            "rm -rf /var/data",
            "Recursive force delete in production",
        );
        push_command_guard_modal_scope(
            &mut ctrl,
            "Confirm High-Risk Command",
            false,
            false,
            true,
            Locale::En,
        );
        let _ = ctrl
            .terminal_mut()
            .announce_danger_confirmation(&summary, 1_000);
        let _ = ctrl.flush_announcements();

        assert!(probe.announcements().iter().any(|a| {
            a.politeness == A11yLivePoliteness::Assertive
                && a.message.contains("PROD")
                && a.message.contains("rm -rf /var/data")
        }));
        assert_eq!(
            ctrl.focus_manager().active_scope(),
            FOCUS_SCOPE_COMMAND_GUARD
        );
        assert!(ctrl.tree().node(A11Y_NODE_COMMAND_GUARD_EXECUTE).is_some());
        ctrl.tree()
            .validate()
            .expect("tree valid with guarded rerun modal open");

        // Dismissing modal cleanly pops focus trap back to active terminal pane.
        pop_modal_scope_with_nodes(
            &mut ctrl,
            FOCUS_SCOPE_COMMAND_GUARD,
            A11Y_NODE_COMMAND_GUARD_DIALOG,
        );
        assert!(!ctrl.focus_manager().is_trapped());
        assert_eq!(ctrl.focus_manager().focused(), Some(pane_node));
        ctrl.tree()
            .validate()
            .expect("tree valid after closing guarded rerun modal");
    }

    #[test]
    fn a11y_wiring_traps_and_restores_focus_for_local_profile_appearance_editor_modal() {
        let probe = Arc::new(TestA11yBridge::new());
        let mut ctrl = A11yController::with_bridge(
            "Pawsh",
            Locale::En,
            Box::new(SharedTestBridge(Arc::clone(&probe))),
        );
        let pane_id = PaneId::new();
        let term_node_id = pane_a11y_node_id(pane_id);
        sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("zsh"), Locale::En);

        // Open Preferences modal, then nested Local Profile Appearance Editor modal on top.
        assert_eq!(
            push_settings_modal_scope(&mut ctrl, Locale::En),
            Some(A11Y_NODE_SETTINGS_NAV)
        );
        assert_eq!(
            push_profile_editor_modal_scope(
                &mut ctrl,
                "Profile Appearance · zsh",
                "Cancel",
                "Save Appearance",
                Locale::En,
            ),
            Some(A11Y_NODE_PROFILE_EDITOR_CONTENT)
        );
        assert_eq!(
            ctrl.focus_manager().active_scope(),
            FOCUS_SCOPE_PROFILE_EDITOR
        );
        assert!(ctrl.tree().node(A11Y_NODE_PROFILE_EDITOR_DIALOG).is_some());
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_PROFILE_EDITOR_CANCEL)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_PROFILE_EDITOR_SAVE)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_PROFILE_EDITOR_CONTENT)
        );

        // Closing Profile Editor restores focus cleanly to Preferences modal, then closing Preferences restores terminal pane.
        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_PROFILE_EDITOR,
                A11Y_NODE_PROFILE_EDITOR_DIALOG,
            ),
            Some(A11Y_NODE_SETTINGS_NAV)
        );
        assert!(ctrl.tree().node(A11Y_NODE_PROFILE_EDITOR_DIALOG).is_none());
        assert_eq!(
            pop_modal_scope_with_nodes(&mut ctrl, FOCUS_SCOPE_SETTINGS, A11Y_NODE_SETTINGS_DIALOG),
            Some(term_node_id)
        );
        assert!(!ctrl.focus_manager().is_trapped());
        ctrl.tree()
            .validate()
            .expect("A11yTree invariants valid after nested profile editor close");
    }

    #[test]
    fn a11y_wiring_traps_and_restores_focus_for_ctrl_r_history_and_clear_history_modals() {
        let probe = Arc::new(TestA11yBridge::new());
        let mut ctrl = A11yController::with_bridge(
            "Pawsh",
            Locale::En,
            Box::new(SharedTestBridge(Arc::clone(&probe))),
        );
        let pane_id = PaneId::new();
        let term_node_id = pane_a11y_node_id(pane_id);
        sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("local — zsh"), Locale::En);
        assert_eq!(ctrl.focus_manager().focused(), Some(term_node_id));

        // 1. Ctrl+R Command History fuzzy search modal focus trap & full Tab cycling
        let labels = HistorySearchA11yLabels {
            title: "Command History",
            search_label: "Filter command history",
            insert_label: "Insert",
            run_label: "Run",
            delete_label: "Delete",
            close_label: "Close",
        };
        assert_eq!(
            push_history_search_modal_scope(&mut ctrl, &labels, Locale::En),
            Some(A11Y_NODE_HISTORY_INPUT)
        );
        assert_eq!(
            ctrl.focus_manager().active_scope(),
            FOCUS_SCOPE_HISTORY_SEARCH
        );
        assert!(ctrl.focus_manager().is_trapped());

        let expected_cycle = [
            A11Y_NODE_HISTORY_FILTERS,
            A11Y_NODE_HISTORY_LIST,
            A11Y_NODE_HISTORY_INSERT,
            A11Y_NODE_HISTORY_RUN,
            A11Y_NODE_HISTORY_DELETE,
            A11Y_NODE_HISTORY_CLOSE,
            A11Y_NODE_HISTORY_INPUT,
        ];
        for expected in expected_cycle {
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(expected)
            );
        }
        // Shift+Tab wraps cleanly back to Close button.
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: true }),
            FocusMoveOutcome::Moved(A11Y_NODE_HISTORY_CLOSE)
        );
        ctrl.tree()
            .validate()
            .expect("A11yTree valid with Ctrl+R history modal mounted");

        // Closing Ctrl+R restores exact focus back to the terminal pane!
        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_HISTORY_SEARCH,
                A11Y_NODE_HISTORY_DIALOG,
            ),
            Some(term_node_id)
        );
        assert_eq!(ctrl.focus_manager().active_scope(), FocusScopeId::ROOT);
        assert_eq!(ctrl.tree().focus(), Some(term_node_id));
        assert!(ctrl.tree().node(A11Y_NODE_HISTORY_DIALOG).is_none());

        // 2. Clear History confirmation modal nested on top of Preferences restores exact focus!
        assert_eq!(
            push_settings_modal_scope(&mut ctrl, Locale::ZhCn),
            Some(A11Y_NODE_SETTINGS_NAV)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_SETTINGS_CONTENT)
        );
        assert_eq!(
            push_clear_history_confirm_modal_scope(&mut ctrl, "清空命令历史？", "取消", "清空历史"),
            Some(A11Y_NODE_CLEAR_HISTORY_CANCEL)
        );
        assert_eq!(
            ctrl.focus_manager().active_scope(),
            FOCUS_SCOPE_CLEAR_HISTORY_CONFIRM
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_CLEAR_HISTORY_CONFIRM)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_CLEAR_HISTORY_CANCEL)
        );
        ctrl.tree()
            .validate()
            .expect("A11yTree valid with Clear History confirm modal mounted");

        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_CLEAR_HISTORY_CONFIRM,
                A11Y_NODE_CLEAR_HISTORY_DIALOG,
            ),
            Some(A11Y_NODE_SETTINGS_CONTENT)
        );
        assert_eq!(ctrl.focus_manager().active_scope(), FOCUS_SCOPE_SETTINGS);
        assert_eq!(ctrl.tree().focus(), Some(A11Y_NODE_SETTINGS_CONTENT));

        assert_eq!(
            pop_modal_scope_with_nodes(&mut ctrl, FOCUS_SCOPE_SETTINGS, A11Y_NODE_SETTINGS_DIALOG),
            Some(term_node_id)
        );
        assert!(!ctrl.focus_manager().is_trapped());
        ctrl.tree()
            .validate()
            .expect("A11yTree valid after popping all history modals");
    }

    #[cfg(feature = "plugin-ai")]
    #[test]
    fn a11y_wiring_supports_ai_streaming_overlay_modal_focus_trap_and_bilingual_labels() {
        use pawsh_plugin_ai::i18n::AiKey;

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_ai::PLUGIN_ID),
            pawsh_plugin_ai::i18n::BUNDLES,
        );
        assert_eq!(reg.msg(AiKey::ActionStop), "Stop");
        assert_eq!(reg.msg(AiKey::ReasoningTitle), "Reasoning");
        assert_eq!(reg.msg(AiKey::ReasoningThinkingTitle), "Thinking…");
        assert_eq!(reg.msg(AiKey::StatusStopped), "Stopped");
        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.msg(AiKey::ActionStop), "停止");
        assert_eq!(reg.msg(AiKey::ReasoningTitle), "思考过程");
        assert_eq!(reg.msg(AiKey::ReasoningThinkingTitle), "正在思考…");
        assert_eq!(reg.msg(AiKey::StatusStopped), "已停止");

        let probe = Arc::new(TestA11yBridge::new());
        let mut ctrl = A11yController::with_bridge(
            "Pawsh",
            Locale::En,
            Box::new(SharedTestBridge(Arc::clone(&probe))),
        );
        let pane_id = PaneId::new();
        let term_node_id = pane_a11y_node_id(pane_id);
        sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("local — zsh"), Locale::En);

        // AI Assistant overlay modal traps focus and restores back to active terminal pane cleanly.
        assert_eq!(
            push_plugin_overlay_modal_scope(&mut ctrl, "AI Terminal Assistant", Locale::En),
            Some(A11Y_NODE_PLUGIN_OVERLAY_INPUT)
        );
        assert_eq!(
            ctrl.focus_manager().active_scope(),
            FOCUS_SCOPE_PLUGIN_OVERLAY
        );
        assert!(ctrl.focus_manager().is_trapped());
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_OVERLAY_LIST)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_OVERLAY_CLOSE)
        );
        ctrl.tree()
            .validate()
            .expect("A11yTree valid with AI overlay mounted");

        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_PLUGIN_OVERLAY,
                A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
            ),
            Some(term_node_id)
        );
        assert!(!ctrl.focus_manager().is_trapped());
        assert_eq!(ctrl.tree().focus(), Some(term_node_id));
        ctrl.tree()
            .validate()
            .expect("A11yTree valid after closing AI overlay");
    }

    #[cfg(feature = "plugin-ai")]
    #[test]
    fn a11y_wiring_supports_ai_chat_context_chips_and_markdown_code_block_labels() {
        use pawsh_plugin_ai::i18n::{AiCmdKey, AiKey};

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_ai::PLUGIN_ID),
            pawsh_plugin_ai::i18n::BUNDLES,
        );
        assert_eq!(reg.msg(AiKey::ModeChat), "Chat");
        assert_eq!(reg.msg(AiCmdKey::ChatTitle), "AI: Open Multi-Turn Chat");
        assert_eq!(reg.msg(AiKey::ChipSelection), "Selection");
        assert_eq!(reg.msg(AiKey::ChipLastCommand), "Last Cmd");
        assert_eq!(reg.msg(AiKey::ChipCwd), "CWD");
        assert_eq!(reg.msg(AiKey::ChipGitStatus), "Git");
        assert_eq!(reg.msg(AiKey::ChipRecentErrors), "Errors");
        assert_eq!(reg.msg(AiKey::ChatStorageEncrypted), "Vault Encrypted");
        assert_eq!(reg.msg(AiKey::ChatStorageVaultLocked), "Vault Locked");
        assert_eq!(reg.msg(AiKey::ActionSend), "Send");

        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.msg(AiKey::ModeChat), "对话");
        assert_eq!(reg.msg(AiCmdKey::ChatTitle), "AI：打开多轮对话");
        assert_eq!(reg.msg(AiKey::ChipSelection), "选中文本");
        assert_eq!(reg.msg(AiKey::ChipLastCommand), "上条命令");
        assert_eq!(reg.msg(AiKey::ChipCwd), "工作目录");
        assert_eq!(reg.msg(AiKey::ChipGitStatus), "Git 状态");
        assert_eq!(reg.msg(AiKey::ChipRecentErrors), "近期错误");
        assert_eq!(reg.msg(AiKey::ChatStorageEncrypted), "保险库加密");
        assert_eq!(reg.msg(AiKey::ChatStorageVaultLocked), "保险库已锁定");
        assert_eq!(reg.msg(AiKey::ActionSend), "发送");

        let probe = Arc::new(TestA11yBridge::new());
        let mut ctrl = A11yController::with_bridge(
            "Pawsh",
            Locale::ZhCn,
            Box::new(SharedTestBridge(Arc::clone(&probe))),
        );
        let pane_id = PaneId::new();
        let term_node_id = pane_a11y_node_id(pane_id);
        sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("local — zsh"), Locale::ZhCn);

        assert_eq!(
            push_plugin_overlay_modal_scope(
                &mut ctrl,
                reg.msg(AiCmdKey::ChatTitle).as_ref(),
                Locale::ZhCn
            ),
            Some(A11Y_NODE_PLUGIN_OVERLAY_INPUT)
        );
        ctrl.tree()
            .validate()
            .expect("A11yTree valid with AI Chat overlay mounted");

        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_PLUGIN_OVERLAY,
                A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
            ),
            Some(term_node_id)
        );
        assert!(!ctrl.focus_manager().is_trapped());
        assert_eq!(ctrl.tree().focus(), Some(term_node_id));
        ctrl.tree()
            .validate()
            .expect("A11yTree valid after closing AI Chat overlay");
    }

    #[test]
    fn a11y_wiring_supports_pawsh_mcp_approval_modal_focus_trap_and_checkbox_gate() {
        use pawsh_app::i18n::{AppSettingsKey, WorkbenchKey, init_app_i18n};

        init_app_i18n(Some(Locale::En));
        let i18n_en = global_i18n().snapshot();
        assert_eq!(
            i18n_en.msg(WorkbenchKey::McpApprovalTitle),
            "External MCP Tool Request"
        );
        assert_eq!(
            i18n_en.msg(AppSettingsKey::WorkspaceSectionMcpServer),
            "MCP SERVER (EXTERNAL AGENTS)"
        );

        let probe = Arc::new(TestA11yBridge::new());
        let mut ctrl = A11yController::with_bridge(
            "Pawsh",
            Locale::En,
            Box::new(SharedTestBridge(Arc::clone(&probe))),
        );
        let pane_id = PaneId::new();
        let term_node_id = pane_a11y_node_id(pane_id);
        sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("prod — bash"), Locale::En);

        let labels = McpApprovalA11yLabels {
            title: "External MCP Tool Approval",
            confirm_checkbox_label: "I reviewed the exact tool call and target session",
            deny_label: "Deny",
            approve_label: "Approve Once",
        };
        // With review checkbox required, Approve is disabled until checkbox is ticked, and initial
        // focus lands on checkbox (NEVER on Approve).
        assert_eq!(
            push_mcp_approval_modal_scope(&mut ctrl, &labels, true, false),
            Some(A11Y_NODE_MCP_APPROVAL_CONFIRM_CHK)
        );
        assert_eq!(
            ctrl.focus_manager().active_scope(),
            FOCUS_SCOPE_MCP_APPROVAL
        );
        assert!(ctrl.focus_manager().is_trapped());
        // Tab moves Checkbox -> Deny -> wraps back to Checkbox (skipping disabled Approve).
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_MCP_APPROVAL_DENY)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_MCP_APPROVAL_CONFIRM_CHK)
        );
        assert!(
            ctrl.tree()
                .node(A11Y_NODE_MCP_APPROVAL_APPROVE)
                .is_some_and(|n| n.state.disabled)
        );

        // Once user checks the review box, Approve becomes enabled and reachable via Tab!
        update_mcp_approval_modal_entries(&mut ctrl, true, true);
        assert!(
            ctrl.tree()
                .node(A11Y_NODE_MCP_APPROVAL_APPROVE)
                .is_some_and(|n| !n.state.disabled)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_MCP_APPROVAL_DENY)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_MCP_APPROVAL_APPROVE)
        );
        ctrl.tree()
            .validate()
            .expect("A11yTree valid with MCP approval modal mounted");

        // Popping MCP approval modal restores exact prior terminal pane focus.
        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_MCP_APPROVAL,
                A11Y_NODE_MCP_APPROVAL_DIALOG,
            ),
            Some(term_node_id)
        );
        assert!(!ctrl.focus_manager().is_trapped());
        assert_eq!(ctrl.tree().focus(), Some(term_node_id));
        ctrl.tree()
            .validate()
            .expect("A11yTree valid after closing MCP approval modal");
    }

    #[cfg(feature = "plugin-ai")]
    #[test]
    fn a11y_wiring_supports_ai_agent_mode_and_mcp_settings_bilingual_labels() {
        use pawsh_plugin_ai::agent::AiAgentKey;
        use pawsh_plugin_ai::i18n::AiCmdKey;

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_ai::PLUGIN_ID),
            pawsh_plugin_ai::i18n::BUNDLES,
        );
        assert_eq!(reg.msg(AiAgentKey::ModeAgent), "Agent");
        assert_eq!(
            reg.msg(AiCmdKey::AgentTitle),
            "AI: Open Agent Mode (Approval-Gated)"
        );
        assert_eq!(reg.msg(AiAgentKey::AgentActionApprove), "Approve & Run");
        assert_eq!(reg.msg(AiAgentKey::AgentActionReject), "Reject & Stop");
        assert_eq!(reg.msg(AiAgentKey::SectionMcp), "External MCP Servers");
        assert_eq!(reg.msg(AiAgentKey::McpPolicyAsk), "Ask");
        assert_eq!(reg.msg(AiAgentKey::McpPolicyDeny), "Deny");

        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.msg(AiAgentKey::ModeAgent), "代理");
        assert_eq!(reg.msg(AiCmdKey::AgentTitle), "AI：打开人工审批代理模式");
        assert_eq!(reg.msg(AiAgentKey::AgentActionApprove), "批准并执行");
        assert_eq!(reg.msg(AiAgentKey::AgentActionReject), "拒绝并停止");
        assert_eq!(reg.msg(AiAgentKey::SectionMcp), "外部 MCP 工具服务");
        assert_eq!(reg.msg(AiAgentKey::McpPolicyAsk), "每次询问");
        assert_eq!(reg.msg(AiAgentKey::McpPolicyDeny), "禁止");
    }

    #[cfg(all(
        feature = "plugin-rdp",
        feature = "plugin-vnc",
        feature = "plugin-ssh-tunnels"
    ))]
    #[test]
    fn a11y_wiring_supports_via_ssh_pickers_and_quick_db_templates_bilingual_labels() {
        use pawsh_plugin_rdp::i18n::RdpKey;
        use pawsh_plugin_ssh_tunnels::i18n::{SshTunnelsCmdKey, SshTunnelsKey};
        use pawsh_plugin_vnc::i18n::VncKey;

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_rdp::PLUGIN_ID),
            pawsh_plugin_rdp::i18n::BUNDLES,
        );
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_vnc::PLUGIN_ID),
            pawsh_plugin_vnc::i18n::BUNDLES,
        );
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_ssh_tunnels::PLUGIN_ID),
            pawsh_plugin_ssh_tunnels::SSH_TUNNELS_BUNDLES,
        );

        // English labels
        assert_eq!(reg.msg(RdpKey::DialogFieldViaSsh), "Via SSH Host");
        assert_eq!(reg.msg(RdpKey::DialogViaSshDirect), "Direct (None)");
        assert_eq!(reg.msg(VncKey::DialogFieldViaSsh), "Via SSH Host");
        assert_eq!(reg.msg(VncKey::DialogViaSshDirect), "Direct (None)");
        assert_eq!(
            reg.msg(SshTunnelsKey::QuickSectionTitle),
            "QUICK FORWARD VIA SSH HOST"
        );
        assert_eq!(reg.msg(SshTunnelsKey::QuickTemplatePostgres), "PostgreSQL");
        assert_eq!(reg.msg(SshTunnelsKey::QuickTemplateMysql), "MySQL");
        assert_eq!(reg.msg(SshTunnelsKey::QuickTemplateRedis), "Redis");
        assert_eq!(reg.msg(SshTunnelsKey::QuickTemplateMongodb), "MongoDB");
        assert_eq!(
            reg.msg(SshTunnelsCmdKey::QuickPostgresTitle),
            "SSH Tunnel: Quick PostgreSQL (5432)"
        );

        // Simplified Chinese labels
        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.msg(RdpKey::DialogFieldViaSsh), "通过 SSH 主机连接");
        assert_eq!(reg.msg(RdpKey::DialogViaSshDirect), "直连（无隧道）");
        assert_eq!(reg.msg(VncKey::DialogFieldViaSsh), "通过 SSH 主机连接");
        assert_eq!(reg.msg(VncKey::DialogViaSshDirect), "直连（无隧道）");
        assert_eq!(
            reg.msg(SshTunnelsKey::QuickSectionTitle),
            "通过 SSH 主机快速转发端口"
        );
        assert_eq!(reg.msg(SshTunnelsKey::QuickCopyEndpoint), "复制地址");
        assert_eq!(
            reg.msg(SshTunnelsCmdKey::QuickPostgresTitle),
            "SSH 隧道：快速转发 PostgreSQL (5432)"
        );

        // Verify modal focus-trap lifecycle for RDP & VNC Connect dialogs in both locales.
        for locale in [Locale::En, Locale::ZhCn] {
            reg.set_locale(locale);
            let probe = Arc::new(TestA11yBridge::new());
            let mut ctrl = A11yController::with_bridge(
                "Pawsh",
                locale,
                Box::new(SharedTestBridge(Arc::clone(&probe))),
            );
            let pane_id = PaneId::new();
            let term_node_id = pane_a11y_node_id(pane_id);
            sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("local — zsh"), locale);

            for title in [
                reg.msg(RdpKey::DialogTitle).into_owned(),
                reg.msg(VncKey::DialogTitle).into_owned(),
            ] {
                assert_eq!(
                    push_plugin_overlay_modal_scope(&mut ctrl, &title, locale),
                    Some(A11Y_NODE_PLUGIN_OVERLAY_INPUT)
                );
                assert!(ctrl.focus_manager().is_trapped());
                ctrl.tree()
                    .validate()
                    .expect("A11yTree valid with connect modal mounted");
                assert_eq!(
                    pop_modal_scope_with_nodes(
                        &mut ctrl,
                        FOCUS_SCOPE_PLUGIN_OVERLAY,
                        A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
                    ),
                    Some(term_node_id)
                );
                assert!(!ctrl.focus_manager().is_trapped());
                assert_eq!(ctrl.tree().focus(), Some(term_node_id));
            }
        }
    }

    #[cfg(feature = "plugin-sftp")]
    #[test]
    fn a11y_wiring_supports_sftp2_compare_queue_history_and_operation_dialog_labels() {
        use pawsh_plugin_sftp::i18n::{SFTP_BUNDLES, SftpKey};

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::new(pawsh_plugin_sftp::PLUGIN_ID), SFTP_BUNDLES);
        assert_eq!(
            reg.msg(SftpKey::SettingsParallelTitle),
            "Max Parallel Transfers"
        );
        assert_eq!(
            reg.msg(SftpKey::CompareTitle),
            "Folder Compare & Sync (Dry-Run Preview)"
        );
        assert_eq!(reg.msg(SftpKey::CompareDirUpload), "1-Way Upload →");
        assert_eq!(reg.msg(SftpKey::CompareDirDownload), "← 1-Way Download");
        assert_eq!(reg.msg(SftpKey::CompareDirTwoWay), "2-Way Sync");
        assert_eq!(reg.msg(SftpKey::CompareMethodHash), "SHA-256 Hash");
        assert_eq!(reg.msg(SftpKey::QueueTabActive), "Queue");
        assert_eq!(reg.msg(SftpKey::QueueTabHistory), "History");
        assert_eq!(reg.msg(SftpKey::HistoryClear), "Clear History");
        assert_eq!(reg.msg(SftpKey::HistoryRetry), "Retry Transfer");
        assert_eq!(reg.msg(SftpKey::DialogSymlinkTitle), "Create Symbolic Link");
        assert_eq!(
            reg.msg(SftpKey::DialogChownTitle),
            "Change Owner (UID / GID)"
        );
        assert_eq!(reg.msg(SftpKey::DialogCopyTitle), "Server-Side Copy");
        assert_eq!(reg.msg(SftpKey::DialogArchiveTitle), "Compress on Server");
        assert_eq!(
            reg.msg(SftpKey::DialogExtractTitle),
            "Extract Archive on Server"
        );

        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.msg(SftpKey::SettingsParallelTitle), "最大并行传输数");
        assert_eq!(reg.msg(SftpKey::CompareTitle), "目录对比与同步（预览确认）");
        assert_eq!(reg.msg(SftpKey::CompareDirUpload), "单向本地 → 远程");
        assert_eq!(reg.msg(SftpKey::CompareDirDownload), "← 单向远程 → 本地");
        assert_eq!(reg.msg(SftpKey::CompareDirTwoWay), "双向同步");
        assert_eq!(reg.msg(SftpKey::CompareMethodHash), "SHA-256 哈希校验");
        assert_eq!(reg.msg(SftpKey::QueueTabActive), "队列");
        assert_eq!(reg.msg(SftpKey::QueueTabHistory), "历史记录");
        assert_eq!(reg.msg(SftpKey::HistoryClear), "清空历史");
        assert_eq!(reg.msg(SftpKey::HistoryRetry), "重新传输");
        assert_eq!(reg.msg(SftpKey::DialogSymlinkTitle), "创建符号链接");
        assert_eq!(
            reg.msg(SftpKey::DialogChownTitle),
            "修改所有者（UID / GID）"
        );
        assert_eq!(reg.msg(SftpKey::DialogCopyTitle), "服务端复制");
        assert_eq!(reg.msg(SftpKey::DialogArchiveTitle), "服务端压缩归档");
        assert_eq!(reg.msg(SftpKey::DialogExtractTitle), "服务端解压归档");

        // Verify modal focus-trap push/pop restoration for SFTP 2.0 Folder Compare / Operation modals.
        let probe = Arc::new(TestA11yBridge::new());
        let mut ctrl = A11yController::with_bridge(
            "Pawsh",
            Locale::ZhCn,
            Box::new(SharedTestBridge(Arc::clone(&probe))),
        );
        let pane_id = PaneId::new();
        let term_node_id = pane_a11y_node_id(pane_id);
        sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("prod — bash"), Locale::ZhCn);

        assert_eq!(
            push_plugin_overlay_modal_scope(
                &mut ctrl,
                reg.msg(SftpKey::CompareTitle).as_ref(),
                Locale::ZhCn,
            ),
            Some(A11Y_NODE_PLUGIN_OVERLAY_INPUT)
        );
        assert!(ctrl.focus_manager().is_trapped());
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_OVERLAY_LIST)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_OVERLAY_CLOSE)
        );
        ctrl.tree()
            .validate()
            .expect("A11yTree valid with SFTP 2.0 Compare modal mounted");

        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_PLUGIN_OVERLAY,
                A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
            ),
            Some(term_node_id)
        );
        assert!(!ctrl.focus_manager().is_trapped());
        assert_eq!(ctrl.tree().focus(), Some(term_node_id));
        ctrl.tree()
            .validate()
            .expect("A11yTree valid after closing SFTP 2.0 Compare modal");
    }

    #[test]
    fn a11y_wiring_supports_p41_transfer_progress_modal_focus_trap_and_bilingual_labels() {
        use pawsh_app::i18n::{WorkbenchKey, init_app_i18n};
        use pawsh_app::workbench::a11y::{
            A11Y_NODE_TRANSFER_CANCEL, A11Y_NODE_TRANSFER_CHOOSE, A11Y_NODE_TRANSFER_DIALOG,
            FOCUS_SCOPE_TRANSFER_MODAL, TransferModalA11yLabels, push_transfer_modal_scope,
            update_transfer_modal_entries,
        };

        init_app_i18n(Some(Locale::En));
        let i18n_en = global_i18n().snapshot();
        assert_eq!(
            i18n_en.msg(WorkbenchKey::TransferTitleUpload),
            "Uploading Files"
        );
        assert_eq!(
            i18n_en.msg(WorkbenchKey::TransferTitleDownload),
            "Downloading Files"
        );
        assert_eq!(i18n_en.msg(WorkbenchKey::TransferCancel), "Cancel Transfer");
        assert_eq!(i18n_en.msg(WorkbenchKey::TransferBadgeResumed), "Resumed");

        init_app_i18n(Some(Locale::ZhCn));
        let i18n_zh = global_i18n().snapshot();
        assert_eq!(
            i18n_zh.msg(WorkbenchKey::TransferTitleUpload),
            "正在上传文件"
        );
        assert_eq!(
            i18n_zh.msg(WorkbenchKey::TransferTitleDownload),
            "正在下载文件"
        );
        assert_eq!(i18n_zh.msg(WorkbenchKey::TransferCancel), "取消传输");
        assert_eq!(i18n_zh.msg(WorkbenchKey::TransferBadgeResumed), "断点续传");

        let probe = Arc::new(TestA11yBridge::new());
        let mut ctrl = A11yController::with_bridge(
            "Pawsh",
            Locale::En,
            Box::new(SharedTestBridge(Arc::clone(&probe))),
        );
        let pane_id = PaneId::new();
        let term_node_id = pane_a11y_node_id(pane_id);
        sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("ssh — rz"), Locale::En);

        let labels = TransferModalA11yLabels {
            title: "Uploading Files",
            choose_files_label: "Choose Files…",
            cancel_label: "Cancel Transfer",
        };
        assert_eq!(
            push_transfer_modal_scope(&mut ctrl, &labels, true),
            Some(A11Y_NODE_TRANSFER_CHOOSE)
        );
        assert_eq!(
            ctrl.focus_manager().active_scope(),
            FOCUS_SCOPE_TRANSFER_MODAL
        );
        assert!(ctrl.focus_manager().is_trapped());
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_TRANSFER_CANCEL)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_TRANSFER_CHOOSE)
        );
        ctrl.tree()
            .validate()
            .expect("A11yTree valid with transfer modal in selection stage");

        // Transitioning into active streaming removes Choose Files and moves focus onto Cancel.
        update_transfer_modal_entries(&mut ctrl, &labels, false);
        assert_eq!(ctrl.tree().focus(), Some(A11Y_NODE_TRANSFER_CANCEL));
        assert!(ctrl.tree().node(A11Y_NODE_TRANSFER_CHOOSE).is_none());
        ctrl.tree()
            .validate()
            .expect("A11yTree valid with transfer modal in streaming stage");

        // Closing modal restores exact prior terminal pane focus.
        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_TRANSFER_MODAL,
                A11Y_NODE_TRANSFER_DIALOG,
            ),
            Some(term_node_id)
        );
        assert!(!ctrl.focus_manager().is_trapped());
        assert_eq!(ctrl.tree().focus(), Some(term_node_id));
        ctrl.tree()
            .validate()
            .expect("A11yTree valid after closing transfer modal");
    }

    #[cfg(feature = "plugin-serial")]
    #[test]
    fn a11y_wiring_supports_p41_serial_xymodem_bilingual_labels_and_hot_disable() {
        use pawsh_core::SessionId;
        use pawsh_plugin_api::{CommandId, PluginHost, PluginsConfig};
        use pawsh_plugin_serial::i18n::{SerialCmdKey, SerialKey};
        use pawsh_plugin_serial::{
            CMD_CANCEL_TRANSFER, PLUGIN_ID, SerialTransferDirection, SerialTransferProgress,
            XyModemProtocol, create_plugin_pair,
        };
        use std::path::PathBuf;

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(
            &PluginId::new(PLUGIN_ID),
            pawsh_plugin_serial::i18n::BUNDLES,
        );
        assert_eq!(reg.msg(SerialKey::XferBtnSend), "Send File");
        assert_eq!(reg.msg(SerialKey::XferBtnReceive), "Receive");
        assert_eq!(reg.msg(SerialKey::XferCancel), "Cancel");
        assert_eq!(
            reg.msg(SerialCmdKey::CancelTransferTitle),
            "Serial: Cancel Active File Transfer"
        );

        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.msg(SerialKey::XferBtnSend), "发送文件");
        assert_eq!(reg.msg(SerialKey::XferBtnReceive), "接收文件");
        assert_eq!(reg.msg(SerialKey::XferCancel), "取消");
        assert_eq!(
            reg.msg(SerialCmdKey::CancelTransferTitle),
            "串口：取消当前文件传输"
        );

        let mut host = PluginHost::new();
        let (domain, _ui) = create_plugin_pair();
        let shared = Arc::clone(domain.shared_state());
        let id = host.register(Box::new(domain)).unwrap();
        let cfg = PluginsConfig::default();
        host.activate_plugin(&id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_CANCEL_TRANSFER))
                .is_some()
        );

        // Seed active transfer progress and verify hot-disable purges it cleanly.
        shared.write().active_transfers.insert(
            SessionId::new(),
            SerialTransferProgress {
                protocol: XyModemProtocol::Ymodem,
                direction: SerialTransferDirection::Send,
                file_name: "app.bin".to_string(),
                file_index: 1,
                total_files: 1,
                bytes_transferred: 1024,
                total_bytes: Some(2048),
                speed_bytes_per_sec: 11520,
                eta_ms: Some(100),
                retries: 0,
            },
        );
        host.deactivate_plugin(&id).unwrap();
        assert!(shared.read().active_transfers.is_empty());
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_CANCEL_TRANSFER))
                .is_none()
        );
    }

    #[cfg(feature = "plugin-ssh")]
    #[test]
    fn a11y_wiring_supports_totp_config_countdown_and_fido2_touch_pin_bilingual_labels() {
        use pawsh_plugin_ssh::i18n::SshKey;

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_ssh::PLUGIN_ID),
            pawsh_plugin_ssh::i18n::BUNDLES,
        );

        // English TOTP + FIDO2 touch/PIN labels
        assert_eq!(
            reg.msg(SshKey::EditorSectionTotp),
            "TOTP (2FA Authenticator)"
        );
        assert_eq!(
            reg.msg(SshKey::EditorTotpEnableToggle),
            "Enable TOTP Auto-Fill & Live Code"
        );
        assert_eq!(reg.msg(SshKey::TotpModalTitle), "TOTP Authenticator Code");
        assert_eq!(reg.msg(SshKey::TotpCopyCode), "Copy Code");
        assert_eq!(reg.msg(SshKey::TotpCopied), "Copied");
        assert_eq!(
            reg.msg(SshKey::TotpVaultCanceled),
            "OS credential verification was canceled."
        );
        assert_eq!(reg.msg(SshKey::AuthTitleFido2Pin), "Security Key PIN");
        assert_eq!(reg.msg(SshKey::Fido2Title), "Touch Security Key");

        // Simplified Chinese TOTP + FIDO2 touch/PIN labels
        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.msg(SshKey::EditorSectionTotp), "TOTP 双因素动态验证");
        assert_eq!(
            reg.msg(SshKey::EditorTotpEnableToggle),
            "启用 TOTP 自动填充与实时验证码"
        );
        assert_eq!(reg.msg(SshKey::TotpModalTitle), "TOTP 动态验证码");
        assert_eq!(reg.msg(SshKey::TotpCopyCode), "复制验证码");
        assert_eq!(reg.msg(SshKey::TotpCopied), "已复制");
        assert_eq!(reg.msg(SshKey::TotpVaultCanceled), "已取消系统凭据验证。");
        assert_eq!(reg.msg(SshKey::AuthTitleFido2Pin), "安全密钥 PIN");
        assert_eq!(reg.msg(SshKey::Fido2Title), "请轻触安全密钥");

        // Verify modal focus-trap lifecycle for TOTP countdown, FIDO2 PIN, and FIDO2 Touch modals in both locales.
        for locale in [Locale::En, Locale::ZhCn] {
            reg.set_locale(locale);
            let probe = Arc::new(TestA11yBridge::new());
            let mut ctrl = A11yController::with_bridge(
                "Pawsh",
                locale,
                Box::new(SharedTestBridge(Arc::clone(&probe))),
            );
            let pane_id = PaneId::new();
            let term_node_id = pane_a11y_node_id(pane_id);
            sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("prod — bash"), locale);

            for title in [
                reg.msg(SshKey::TotpModalTitle).into_owned(),
                reg.msg(SshKey::AuthTitleFido2Pin).into_owned(),
                reg.msg(SshKey::Fido2Title).into_owned(),
            ] {
                assert_eq!(
                    push_plugin_overlay_modal_scope(&mut ctrl, &title, locale),
                    Some(A11Y_NODE_PLUGIN_OVERLAY_INPUT)
                );
                assert!(ctrl.focus_manager().is_trapped());
                assert_eq!(
                    ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                    FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_OVERLAY_LIST)
                );
                assert_eq!(
                    ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                    FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_OVERLAY_CLOSE)
                );
                ctrl.tree()
                    .validate()
                    .expect("A11yTree valid with SSH auth/TOTP overlay mounted");

                assert_eq!(
                    pop_modal_scope_with_nodes(
                        &mut ctrl,
                        FOCUS_SCOPE_PLUGIN_OVERLAY,
                        A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
                    ),
                    Some(term_node_id)
                );
                assert!(!ctrl.focus_manager().is_trapped());
                assert_eq!(ctrl.tree().focus(), Some(term_node_id));
            }
        }
    }

    #[cfg(all(
        feature = "plugin-ssh",
        feature = "plugin-containers",
        feature = "plugin-rdp",
        feature = "plugin-vnc"
    ))]
    #[test]
    fn a11y_wiring_supports_p4_6_remote_ux_bilingual_labels_and_modals() {
        use pawsh_plugin_containers::i18n::ContainersKey;
        use pawsh_plugin_rdp::i18n::RdpKey;
        use pawsh_plugin_ssh::i18n::SshKey;
        use pawsh_plugin_vnc::i18n::VncKey;

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_ssh::PLUGIN_ID),
            pawsh_plugin_ssh::i18n::BUNDLES,
        );
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_containers::PLUGIN_ID),
            pawsh_plugin_containers::i18n::BUNDLES,
        );
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_rdp::PLUGIN_ID),
            pawsh_plugin_rdp::i18n::BUNDLES,
        );
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_vnc::PLUGIN_ID),
            pawsh_plugin_vnc::i18n::BUNDLES,
        );

        // English labels across all 4 P4.6 areas
        assert_eq!(reg.msg(SshKey::SettingsSecLatency), "LIVE LATENCY");
        assert_eq!(reg.msg(SshKey::MoveFolderTitle), "Move Host to Folder");
        assert_eq!(reg.msg(SshKey::TooltipMoveToFolder), "Move to folder…");
        assert_eq!(reg.msg(ContainersKey::ActionStart), "Start");
        assert_eq!(reg.msg(ContainersKey::ActionStop), "Stop");
        assert_eq!(reg.msg(ContainersKey::ActionRestart), "Restart");
        assert_eq!(
            reg.msg(ContainersKey::RemoveModalTitleContainer),
            "Remove Container"
        );
        assert_eq!(reg.msg(ContainersKey::ActionInspect), "Inspect");
        assert_eq!(reg.msg(ContainersKey::ActionStats), "Stats");
        assert_eq!(reg.msg(ContainersKey::ActionPortForward), "Port Forward");
        assert_eq!(reg.msg(RdpKey::AudioPlayLocal), "Play Locally");
        assert_eq!(reg.msg(RdpKey::LiveAudioMuted), "Mute Remote Audio");
        assert_eq!(reg.msg(RdpKey::MonitorDualHorizontal), "Dual Side-by-Side");
        assert_eq!(
            reg.msg(VncKey::AuthSchemeAppleArd),
            "Apple ARD (Diffie-Hellman)"
        );
        assert_eq!(reg.msg(VncKey::AuthSchemeMsLogon2), "UltraVNC MS-Logon II");

        // Simplified Chinese labels across all 4 P4.6 areas
        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.msg(SshKey::SettingsSecLatency), "实时延迟");
        assert_eq!(reg.msg(SshKey::MoveFolderTitle), "将主机移动到文件夹");
        assert_eq!(reg.msg(SshKey::TooltipMoveToFolder), "移动到文件夹…");
        assert_eq!(reg.msg(ContainersKey::ActionStart), "启动");
        assert_eq!(reg.msg(ContainersKey::ActionStop), "停止");
        assert_eq!(reg.msg(ContainersKey::ActionRestart), "重启");
        assert_eq!(
            reg.msg(ContainersKey::RemoveModalTitleContainer),
            "移除容器"
        );
        assert_eq!(reg.msg(ContainersKey::ActionInspect), "详情");
        assert_eq!(reg.msg(ContainersKey::ActionStats), "监控");
        assert_eq!(reg.msg(ContainersKey::ActionPortForward), "端口转发");
        assert_eq!(reg.msg(RdpKey::AudioPlayLocal), "本地播放");
        assert_eq!(reg.msg(RdpKey::LiveAudioMuted), "静音远程音频");
        assert_eq!(reg.msg(RdpKey::MonitorDualHorizontal), "双屏横向");
        assert_eq!(
            reg.msg(VncKey::AuthSchemeAppleArd),
            "Apple ARD（Diffie-Hellman）"
        );
        assert_eq!(reg.msg(VncKey::AuthSchemeMsLogon2), "UltraVNC MS-Logon II");

        // Verify modal focus-trap lifecycle & A11yTree validation for P4.6 modals in both locales.
        for locale in [Locale::En, Locale::ZhCn] {
            reg.set_locale(locale);
            let probe = Arc::new(TestA11yBridge::new());
            let mut ctrl = A11yController::with_bridge(
                "Pawsh",
                locale,
                Box::new(SharedTestBridge(Arc::clone(&probe))),
            );
            let pane_id = PaneId::new();
            let term_node_id = pane_a11y_node_id(pane_id);
            sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("ssh — prod-eu-db-1"), locale);

            for title in [
                reg.msg(SshKey::MoveFolderTitle).into_owned(),
                reg.msg(ContainersKey::RemoveModalTitleContainer)
                    .into_owned(),
                reg.msg(RdpKey::DialogTitle).into_owned(),
            ] {
                assert_eq!(
                    push_plugin_overlay_modal_scope(&mut ctrl, &title, locale),
                    Some(A11Y_NODE_PLUGIN_OVERLAY_INPUT)
                );
                assert!(ctrl.focus_manager().is_trapped());
                ctrl.tree()
                    .validate()
                    .expect("A11yTree valid with P4.6 modal mounted");
                assert_eq!(
                    pop_modal_scope_with_nodes(
                        &mut ctrl,
                        FOCUS_SCOPE_PLUGIN_OVERLAY,
                        A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
                    ),
                    Some(term_node_id)
                );
                assert!(!ctrl.focus_manager().is_trapped());
                assert_eq!(ctrl.tree().focus(), Some(term_node_id));
            }
        }
    }

    #[cfg(feature = "plugin-runbooks")]
    #[test]
    fn a11y_wiring_supports_runbooks_bilingual_labels_guarded_step_alert_and_editor_focus_trap() {
        use pawsh_plugin_runbooks::i18n::{BUNDLES as RUNBOOKS_BUNDLES, RunbooksKey};

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_runbooks::PLUGIN_ID),
            RUNBOOKS_BUNDLES,
        );

        assert_eq!(reg.msg(RunbooksKey::DrawerTitle), "Runbooks");
        assert_eq!(reg.msg(RunbooksKey::ActionRun), "Run");
        assert_eq!(reg.msg(RunbooksKey::ActionInsert), "Insert");
        assert_eq!(reg.msg(RunbooksKey::ActionCopy), "Copy");
        assert_eq!(reg.msg(RunbooksKey::ActionImportMd), "Import .md");
        assert_eq!(reg.msg(RunbooksKey::ActionImportWarp), "Import Warp");
        assert_eq!(reg.msg(RunbooksKey::ActionExportMd), "Export .md");
        assert_eq!(reg.msg(RunbooksKey::EditorTitleNew), "New Runbook");

        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.msg(RunbooksKey::DrawerTitle), "操作手册");
        assert_eq!(reg.msg(RunbooksKey::ActionRun), "运行");
        assert_eq!(reg.msg(RunbooksKey::ActionInsert), "插入");
        assert_eq!(reg.msg(RunbooksKey::ActionCopy), "复制");
        assert_eq!(reg.msg(RunbooksKey::ActionImportMd), "导入 .md");
        assert_eq!(reg.msg(RunbooksKey::ActionImportWarp), "导入 Warp");
        assert_eq!(reg.msg(RunbooksKey::ActionExportMd), "导出 .md");
        assert_eq!(reg.msg(RunbooksKey::EditorTitleNew), "新建操作手册");

        // Verify Runbook Editor overlay modal focus-trap push/pop and Command-Guard assertive alert.
        let probe = Arc::new(TestA11yBridge::new());
        let mut ctrl = A11yController::with_bridge(
            "Pawsh",
            Locale::ZhCn,
            Box::new(SharedTestBridge(Arc::clone(&probe))),
        );
        let pane_id = PaneId::new();
        let term_node_id = pane_a11y_node_id(pane_id);
        sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("prod — ssh"), Locale::ZhCn);

        assert_eq!(
            push_plugin_overlay_modal_scope(
                &mut ctrl,
                reg.msg(RunbooksKey::EditorTitleNew).as_ref(),
                Locale::ZhCn,
            ),
            Some(A11Y_NODE_PLUGIN_OVERLAY_INPUT)
        );
        assert!(ctrl.focus_manager().is_trapped());
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_OVERLAY_LIST)
        );
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_OVERLAY_CLOSE)
        );
        ctrl.tree()
            .validate()
            .expect("A11yTree valid with Runbooks editor modal mounted");

        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_PLUGIN_OVERLAY,
                A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
            ),
            Some(term_node_id)
        );
        assert!(!ctrl.focus_manager().is_trapped());
        assert_eq!(ctrl.tree().focus(), Some(term_node_id));

        // Guarded Runbook step execution triggers assertive CommandGuard modal scope cleanly.
        ensure_a11y_i18n_registered();
        let summary = format_danger_guard_summary(
            "PROD",
            "kubectl rollout restart",
            "production guard required",
        );
        assert_eq!(
            push_command_guard_modal_scope(&mut ctrl, &summary, true, false, true, Locale::ZhCn),
            Some(A11Y_NODE_COMMAND_GUARD_INPUT)
        );
        assert!(ctrl.focus_manager().is_trapped());
        assert_eq!(
            pop_modal_scope_with_nodes(
                &mut ctrl,
                FOCUS_SCOPE_COMMAND_GUARD,
                A11Y_NODE_COMMAND_GUARD_DIALOG,
            ),
            Some(term_node_id)
        );
        ctrl.tree()
            .validate()
            .expect("A11yTree valid after closing Runbook CommandGuard modal");
    }

    #[test]
    fn a11y_wiring_supports_p51_launch_configs_and_workspace_trust_modals_in_en_and_zh_cn() {
        use pawsh_app::i18n::{APP_BUNDLES, WorkbenchKey};

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::new("pawsh.app"), APP_BUNDLES);
        assert_eq!(
            reg.msg(WorkbenchKey::LaunchSaveTitle),
            "Save Current Layout as Launch Config"
        );
        assert_eq!(
            reg.msg(WorkbenchKey::WorkspaceTrustTitle),
            "Trust Project Workspace?"
        );
        assert_eq!(
            reg.msg(WorkbenchKey::WorkspaceTrustRestrictedBtn),
            "Open Without Commands/Env"
        );
        assert_eq!(
            reg.msg(WorkbenchKey::WorkspaceTrustApproveBtn),
            "Trust & Open"
        );
        assert_eq!(
            reg.msg(WorkbenchKey::LaunchManageTitle),
            "Launch Configs & Project Workspaces"
        );

        reg.set_locale(Locale::ZhCn);
        assert_eq!(
            reg.msg(WorkbenchKey::LaunchSaveTitle),
            "将当前布局保存为启动配置"
        );
        assert_eq!(
            reg.msg(WorkbenchKey::WorkspaceTrustTitle),
            "是否信任此项目工作区？"
        );
        assert_eq!(
            reg.msg(WorkbenchKey::WorkspaceTrustRestrictedBtn),
            "受限打开（跳过命令与环境变量）"
        );
        assert_eq!(
            reg.msg(WorkbenchKey::WorkspaceTrustApproveBtn),
            "信任并打开"
        );
        assert_eq!(
            reg.msg(WorkbenchKey::LaunchManageTitle),
            "启动配置与项目工作区"
        );

        for locale in [Locale::En, Locale::ZhCn] {
            reg.set_locale(locale);
            let probe = Arc::new(TestA11yBridge::new());
            let mut ctrl = A11yController::with_bridge(
                "Pawsh",
                locale,
                Box::new(SharedTestBridge(Arc::clone(&probe))),
            );
            let pane_id = PaneId::new();
            let term_node_id = pane_a11y_node_id(pane_id);
            sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("local — zsh"), locale);

            // 1. Save Launch Config modal focus trap
            assert_eq!(
                push_save_launch_config_modal_scope(
                    &mut ctrl,
                    &SaveLaunchConfigA11yLabels {
                        title: reg.msg(WorkbenchKey::LaunchSaveTitle).as_ref(),
                        name_label: reg.msg(WorkbenchKey::LaunchSaveNameLabel).as_ref(),
                        desc_label: reg.msg(WorkbenchKey::LaunchSaveDescLabel).as_ref(),
                        cancel_label: reg.msg(WorkbenchKey::LaunchSaveCancel).as_ref(),
                        submit_label: reg.msg(WorkbenchKey::LaunchSaveSubmit).as_ref(),
                    },
                ),
                Some(A11Y_NODE_SAVE_LAUNCH_NAME)
            );
            assert!(ctrl.focus_manager().is_trapped());
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(A11Y_NODE_SAVE_LAUNCH_DESC)
            );
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(A11Y_NODE_SAVE_LAUNCH_CANCEL)
            );
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(A11Y_NODE_SAVE_LAUNCH_SUBMIT)
            );
            ctrl.tree()
                .validate()
                .expect("A11yTree valid with Save Launch Config modal mounted");
            assert_eq!(
                pop_modal_scope_with_nodes(
                    &mut ctrl,
                    FOCUS_SCOPE_SAVE_LAUNCH_CONFIG,
                    A11Y_NODE_SAVE_LAUNCH_DIALOG,
                ),
                Some(term_node_id)
            );

            // 2. Workspace Trust modal focus trap — initial focus MUST land safely on Cancel!
            assert_eq!(
                push_workspace_trust_modal_scope(
                    &mut ctrl,
                    &WorkspaceTrustA11yLabels {
                        title: reg.msg(WorkbenchKey::WorkspaceTrustTitle).as_ref(),
                        cancel_label: reg.msg(WorkbenchKey::WorkspaceTrustCancelBtn).as_ref(),
                        restricted_label: reg
                            .msg(WorkbenchKey::WorkspaceTrustRestrictedBtn)
                            .as_ref(),
                        approve_label: reg.msg(WorkbenchKey::WorkspaceTrustApproveBtn).as_ref(),
                    },
                ),
                Some(A11Y_NODE_WORKSPACE_TRUST_CANCEL)
            );
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(A11Y_NODE_WORKSPACE_TRUST_RESTRICTED)
            );
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(A11Y_NODE_WORKSPACE_TRUST_APPROVE)
            );
            ctrl.tree()
                .validate()
                .expect("A11yTree valid with Workspace Trust modal mounted");
            assert_eq!(
                pop_modal_scope_with_nodes(
                    &mut ctrl,
                    FOCUS_SCOPE_WORKSPACE_TRUST,
                    A11Y_NODE_WORKSPACE_TRUST_DIALOG,
                ),
                Some(term_node_id)
            );

            // 3. Manage Launch Configs modal focus trap
            assert_eq!(
                push_manage_launch_configs_modal_scope(
                    &mut ctrl,
                    reg.msg(WorkbenchKey::LaunchManageTitle).as_ref(),
                    reg.msg(WorkbenchKey::LaunchSaveCurrentBtn).as_ref(),
                    reg.msg(WorkbenchKey::LaunchManageCloseBtn).as_ref(),
                ),
                Some(A11Y_NODE_MANAGE_LAUNCH_SAVE)
            );
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(A11Y_NODE_MANAGE_LAUNCH_CLOSE)
            );
            ctrl.tree()
                .validate()
                .expect("A11yTree valid with Manage Launch Configs modal mounted");
            assert_eq!(
                pop_modal_scope_with_nodes(
                    &mut ctrl,
                    FOCUS_SCOPE_MANAGE_LAUNCH_CONFIGS,
                    A11Y_NODE_MANAGE_LAUNCH_DIALOG,
                ),
                Some(term_node_id)
            );
            assert!(!ctrl.focus_manager().is_trapped());
            assert_eq!(ctrl.tree().focus(), Some(term_node_id));
        }

        #[cfg(feature = "plugin-tabs")]
        {
            use pawsh_plugin_tabs::i18n::{BUNDLES as TABS_BUNDLES, TabsKey};
            reg.register_bundles(&PluginId::new(pawsh_plugin_tabs::PLUGIN_ID), TABS_BUNDLES);
            reg.set_locale(Locale::En);
            assert_eq!(reg.msg(TabsKey::SidebarLaunchConfigs), "Launch Configs");
            reg.set_locale(Locale::ZhCn);
            assert_eq!(reg.msg(TabsKey::SidebarLaunchConfigs), "启动配置");
        }

        #[cfg(feature = "plugin-quick-launch")]
        {
            use pawsh_plugin_quick_launch::i18n::{BUNDLES as QL_BUNDLES, QuickLaunchKey};
            reg.register_bundles(
                &PluginId::new(pawsh_plugin_quick_launch::PLUGIN_ID),
                QL_BUNDLES,
            );
            reg.set_locale(Locale::En);
            assert_eq!(
                reg.msg(QuickLaunchKey::OsCategoryLaunchConfigs),
                "Launch Configs"
            );
            reg.set_locale(Locale::ZhCn);
            assert_eq!(reg.msg(QuickLaunchKey::OsCategoryLaunchConfigs), "启动配置");
        }
    }

    #[cfg(all(feature = "plugin-snippets", feature = "plugin-triggers"))]
    #[test]
    fn a11y_wiring_supports_snippets_and_triggers_2_0_bilingual_labels_and_modals() {
        use pawsh_plugin_snippets::i18n::{SnippetsCmdKey, SnippetsKey};
        use pawsh_plugin_triggers::i18n::{TriggersCmdKey, TriggersKey};

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_snippets::PLUGIN_ID),
            pawsh_plugin_snippets::i18n::BUNDLES,
        );
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_triggers::PLUGIN_ID),
            pawsh_plugin_triggers::i18n::BUNDLES,
        );

        // English labels: Snippets 2.0 (Import/Export, Choice Picker, Host-Group Execution)
        assert_eq!(reg.msg(SnippetsKey::IoTitle), "Import & Export Snippets");
        assert_eq!(reg.msg(SnippetsKey::IoTabExport), "Export");
        assert_eq!(reg.msg(SnippetsKey::IoTabImport), "Import");
        assert_eq!(reg.msg(SnippetsKey::IoConflictSkip), "Skip");
        assert_eq!(reg.msg(SnippetsKey::IoConflictOverwrite), "Overwrite");
        assert_eq!(reg.msg(SnippetsKey::IoConflictRename), "Rename");
        assert_eq!(
            reg.msg(SnippetsKey::GroupConfirmTitle),
            "Run Snippet on Host Group"
        );
        assert_eq!(
            reg.msg(SnippetsKey::GroupSummaryTitle),
            "Host-Group Execution Summary"
        );
        assert_eq!(reg.msg(SnippetsKey::GroupActionRetryFailed), "Retry Failed");
        assert_eq!(
            reg.msg(SnippetsKey::GroupActionExportMd),
            "Export Markdown…"
        );
        assert_eq!(reg.msg(SnippetsKey::GroupActionExportJson), "Export JSON…");
        assert_eq!(reg.msg(SnippetsKey::GroupStatusOk), "OK");
        assert_eq!(reg.msg(SnippetsKey::GroupStatusTimedOut), "Timed Out");
        assert_eq!(
            reg.msg(SnippetsCmdKey::ImportExportTitle),
            "Snippets: Import / Export (YAML & JSON)…"
        );
        assert_eq!(
            reg.msg(SnippetsCmdKey::RunOnGroupTitle),
            "Snippets: Run on Host Group…"
        );

        // English labels: Triggers 2.0 (RunScript, SendWebhook, HighlightInline, CaptureOutput)
        assert_eq!(reg.msg(TriggersKey::ActionKindRunScript), "Run Script");
        assert_eq!(reg.msg(TriggersKey::ActionKindWebhook), "Send Webhook");
        assert_eq!(
            reg.msg(TriggersKey::ActionKindInlineHighlight),
            "Inline Highlight"
        );
        assert_eq!(
            reg.msg(TriggersKey::ActionKindCaptureOutput),
            "Capture Output"
        );
        assert_eq!(reg.msg(TriggersKey::ScriptBannerRun), "Run Script");
        assert_eq!(reg.msg(TriggersKey::ScriptBannerCancel), "Cancel");
        assert_eq!(
            reg.msg(TriggersKey::WebhookSecretSaved),
            "Saved in Keychain"
        );
        assert_eq!(reg.msg(TriggersKey::CapturedPanelTitle), "Captured Output");
        assert_eq!(reg.msg(TriggersKey::CapturedCopyAll), "Copy All");
        assert_eq!(reg.msg(TriggersKey::CapturedClear), "Clear");
        assert_eq!(
            reg.msg(TriggersCmdKey::ToggleCapturedTitle),
            "Triggers: Toggle Captured Output Panel"
        );

        // Simplified Chinese labels
        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.msg(SnippetsKey::IoTitle), "导入与导出命令片段");
        assert_eq!(reg.msg(SnippetsKey::IoConflictRename), "重命名保留");
        assert_eq!(
            reg.msg(SnippetsKey::GroupConfirmTitle),
            "在主机组上批量执行片段"
        );
        assert_eq!(
            reg.msg(SnippetsKey::GroupSummaryTitle),
            "主机组执行结果汇总"
        );
        assert_eq!(reg.msg(SnippetsKey::GroupActionRetryFailed), "重试失败主机");
        assert_eq!(reg.msg(SnippetsKey::GroupActionExportMd), "导出 Markdown…");
        assert_eq!(reg.msg(SnippetsKey::GroupActionExportJson), "导出 JSON…");
        assert_eq!(reg.msg(SnippetsKey::GroupStatusOk), "成功");
        assert_eq!(reg.msg(SnippetsKey::GroupStatusTimedOut), "超时");
        assert_eq!(reg.msg(TriggersKey::ActionKindRunScript), "运行脚本");
        assert_eq!(reg.msg(TriggersKey::ActionKindWebhook), "发送 Webhook");
        assert_eq!(reg.msg(TriggersKey::ActionKindInlineHighlight), "行内高亮");
        assert_eq!(reg.msg(TriggersKey::ActionKindCaptureOutput), "捕获输出");
        assert_eq!(reg.msg(TriggersKey::WebhookSecretSaved), "已存钥匙串");
        assert_eq!(reg.msg(TriggersKey::CapturedPanelTitle), "捕获输出");
        assert_eq!(
            reg.msg(TriggersCmdKey::ToggleCapturedTitle),
            "触发器：切换捕获输出面板"
        );

        // Verify modal focus-trap lifecycle in both locales for all new Snippets 2.0 modals.
        for locale in [Locale::En, Locale::ZhCn] {
            reg.set_locale(locale);
            let probe = Arc::new(TestA11yBridge::new());
            let mut ctrl = A11yController::with_bridge(
                "Pawsh",
                locale,
                Box::new(SharedTestBridge(Arc::clone(&probe))),
            );
            let pane_id = PaneId::new();
            let term_node_id = pane_a11y_node_id(pane_id);
            sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("prod — zsh"), locale);

            for title in [
                reg.msg(SnippetsKey::PromptTitle).into_owned(),
                reg.msg(SnippetsKey::IoTitle).into_owned(),
                reg.msg(SnippetsKey::GroupConfirmTitle).into_owned(),
                reg.msg(SnippetsKey::GroupSummaryTitle).into_owned(),
            ] {
                assert_eq!(
                    push_plugin_overlay_modal_scope(&mut ctrl, &title, locale),
                    Some(A11Y_NODE_PLUGIN_OVERLAY_INPUT)
                );
                assert!(ctrl.focus_manager().is_trapped());
                ctrl.tree()
                    .validate()
                    .expect("A11yTree valid with Snippets 2.0 modal mounted");
                assert_eq!(
                    pop_modal_scope_with_nodes(
                        &mut ctrl,
                        FOCUS_SCOPE_PLUGIN_OVERLAY,
                        A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
                    ),
                    Some(term_node_id)
                );
                assert!(!ctrl.focus_manager().is_trapped());
                assert_eq!(ctrl.tree().focus(), Some(term_node_id));
            }
        }
    }

    #[cfg(feature = "plugin-notifications")]
    #[test]
    fn a11y_wiring_supports_notifications_2_silence_activity_and_remote_push_bilingual_labels() {
        use pawsh_plugin_notifications::i18n::{NotificationsCmdKey, NotificationsKey};

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_notifications::PLUGIN_ID),
            pawsh_plugin_notifications::i18n::BUNDLES,
        );

        // English Command Palette & Settings labels
        assert_eq!(
            reg.msg(NotificationsCmdKey::ToggleSilenceTitle),
            "Toggle Silence Alert for Current Tab"
        );
        assert_eq!(
            reg.msg(NotificationsCmdKey::ToggleActivityTitle),
            "Toggle Activity Alert for Current Tab"
        );
        assert_eq!(
            reg.msg(NotificationsKey::SettingsSectionAlerts),
            "SILENCE & ACTIVITY ALERTS"
        );
        assert_eq!(
            reg.msg(NotificationsKey::SettingsSectionPush),
            "REMOTE PUSH CHANNELS"
        );
        assert_eq!(
            reg.msg(NotificationsKey::SettingsPushSecurityBadge),
            "OS Keychain Only · Secret Redaction"
        );
        assert_eq!(reg.msg(NotificationsKey::SettingsPushChannelNtfy), "ntfy");
        assert_eq!(
            reg.msg(NotificationsKey::SettingsPushChannelWebhook),
            "Webhook"
        );
        assert_eq!(reg.msg(NotificationsKey::SettingsPushChannelSlack), "Slack");
        assert_eq!(
            reg.msg(NotificationsKey::SettingsPushChannelTelegram),
            "Telegram"
        );
        assert_eq!(
            reg.msg(NotificationsKey::SettingsPushSendTest),
            "Send Test Notification"
        );

        // Simplified Chinese labels
        reg.set_locale(Locale::ZhCn);
        assert_eq!(
            reg.msg(NotificationsCmdKey::ToggleSilenceTitle),
            "切换当前标签页的静默提醒"
        );
        assert_eq!(
            reg.msg(NotificationsCmdKey::ToggleActivityTitle),
            "切换当前标签页的后台活动提醒"
        );
        assert_eq!(
            reg.msg(NotificationsKey::SettingsSectionAlerts),
            "静默与后台活动提醒"
        );
        assert_eq!(
            reg.msg(NotificationsKey::SettingsSectionPush),
            "远程推送渠道"
        );
        assert_eq!(
            reg.msg(NotificationsKey::SettingsPushSecurityBadge),
            "仅存系统钥匙串 · 自动脱敏"
        );
        assert_eq!(
            reg.msg(NotificationsKey::SettingsPushSendTest),
            "发送测试推送"
        );

        // Verify Preferences modal focus-trap & restore with Notifications tab active in EN & ZH-CN.
        for locale in [Locale::En, Locale::ZhCn] {
            reg.set_locale(locale);
            let probe = Arc::new(TestA11yBridge::new());
            let mut ctrl = A11yController::with_bridge(
                "Pawsh",
                locale,
                Box::new(SharedTestBridge(Arc::clone(&probe))),
            );
            let pane_id = PaneId::new();
            let term_node_id = pane_a11y_node_id(pane_id);
            sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("local — zsh"), locale);

            assert_eq!(
                push_settings_modal_scope(&mut ctrl, locale),
                Some(A11Y_NODE_SETTINGS_NAV)
            );
            assert!(ctrl.focus_manager().is_trapped());
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(A11Y_NODE_SETTINGS_CONTENT)
            );
            ctrl.tree()
                .validate()
                .expect("A11yTree valid with Notifications 2.0 Preferences open");
            assert_eq!(
                pop_modal_scope_with_nodes(
                    &mut ctrl,
                    FOCUS_SCOPE_SETTINGS,
                    A11Y_NODE_SETTINGS_DIALOG,
                ),
                Some(term_node_id)
            );
            assert!(!ctrl.focus_manager().is_trapped());
            assert_eq!(ctrl.tree().focus(), Some(term_node_id));
        }
    }

    #[cfg(feature = "plugin-intellisense")]
    #[test]
    fn a11y_wiring_supports_intellisense_fig_specs_and_community_pack_bilingual_labels() {
        use pawsh_plugin_intellisense::i18n::{IntellisenseCmdKey, IntellisenseKey};

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(
            &PluginId::new(pawsh_plugin_intellisense::PLUGIN_ID),
            pawsh_plugin_intellisense::i18n::BUNDLES,
        );

        // English labels
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsSectionExternalSpecs),
            "External Specs & Community Pack"
        );
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsFigSpecsLabel),
            "Fig / withfig JSON Specs"
        );
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsActionReloadSpecs),
            "Reload Specs"
        );
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsActionOpenCompletionsDir),
            "Open Completions Folder"
        );
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsCommunityPackActionDownload),
            "Download Community Spec Pack"
        );
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsCommunityPackActionCancel),
            "Cancel Download"
        );
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsCommunityPackActionRemove),
            "Remove Pack"
        );
        assert_eq!(
            reg.msg(IntellisenseCmdKey::ReloadSpecsTitle),
            "Reload IntelliSense Completion Specs"
        );

        // Simplified Chinese labels
        reg.set_locale(Locale::ZhCn);
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsSectionExternalSpecs),
            "外部补全规范与社区扩展包"
        );
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsFigSpecsLabel),
            "启用 Fig / withfig JSON 补全规范"
        );
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsActionReloadSpecs),
            "重载规范"
        );
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsActionOpenCompletionsDir),
            "打开补全目录"
        );
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsCommunityPackActionDownload),
            "下载社区补全规范包"
        );
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsCommunityPackActionCancel),
            "取消下载"
        );
        assert_eq!(
            reg.msg(IntellisenseKey::SettingsCommunityPackActionRemove),
            "移除社区包"
        );
        assert_eq!(
            reg.msg(IntellisenseCmdKey::ReloadSpecsTitle),
            "重载智能补全外部规范"
        );

        // Verify Preferences modal focus-trap lifecycle in both locales when viewing IntelliSense tab.
        for locale in [Locale::En, Locale::ZhCn] {
            let probe = Arc::new(TestA11yBridge::new());
            let mut ctrl = A11yController::with_bridge(
                "Pawsh",
                locale,
                Box::new(SharedTestBridge(Arc::clone(&probe))),
            );
            let pane_id = PaneId::new();
            let term_node_id = pane_a11y_node_id(pane_id);
            sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("local — zsh"), locale);

            assert_eq!(
                push_settings_modal_scope(&mut ctrl, locale),
                Some(A11Y_NODE_SETTINGS_NAV)
            );
            assert_eq!(ctrl.focus_manager().active_scope(), FOCUS_SCOPE_SETTINGS);
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(A11Y_NODE_SETTINGS_CONTENT)
            );
            ctrl.tree()
                .validate()
                .expect("A11yTree valid with IntelliSense settings modal mounted");

            assert_eq!(
                pop_modal_scope_with_nodes(
                    &mut ctrl,
                    FOCUS_SCOPE_SETTINGS,
                    A11Y_NODE_SETTINGS_DIALOG,
                ),
                Some(term_node_id)
            );
            assert!(!ctrl.focus_manager().is_trapped());
            assert_eq!(ctrl.tree().focus(), Some(term_node_id));
            ctrl.tree()
                .validate()
                .expect("A11yTree valid after closing Preferences modal");
        }
    }

    #[test]
    fn a11y_wiring_supports_p57_side_panel_docking_and_history_panel_bilingual_labels() {
        use pawsh_app::i18n::{APP_BUNDLES, APP_I18N_OWNER, AppSettingsKey, WorkbenchKey};

        // Isolate onto a local I18nRegistry so parallel a11y tests never race on global_i18n().
        let core_reg = I18nRegistry::with_core_bundles(Locale::En);
        core_reg.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES);

        // Core Left/Right side-panel docking labels work even under `--no-default-features`.
        let en = core_reg.snapshot();
        assert_eq!(
            en.msg(AppSettingsKey::WorkspaceSectionPanelPositions),
            "PANEL POSITIONS (LEFT / RIGHT)"
        );
        assert_eq!(en.msg(AppSettingsKey::WorkspacePanelDockLeft), "Left");
        assert_eq!(en.msg(AppSettingsKey::WorkspacePanelDockRight), "Right");
        assert_eq!(
            en.msg(WorkbenchKey::PanelDockMoveLeft),
            "Move panel to Left"
        );
        assert_eq!(
            en.msg(WorkbenchKey::PanelDockMoveRight),
            "Move panel to Right"
        );
        assert_eq!(
            en.fmt(WorkbenchKey::panel_dock_move_named_left("SSH Client")),
            "Move SSH Client to Left Side Panel"
        );
        assert_eq!(
            en.fmt(WorkbenchKey::panel_dock_toggle_named("SSH Client")),
            "Toggle SSH Client Side Panel Position"
        );

        core_reg.set_locale(Locale::ZhCn);
        let zh = core_reg.snapshot();
        assert_eq!(
            zh.msg(AppSettingsKey::WorkspaceSectionPanelPositions),
            "侧边栏位置（左侧 / 右侧）"
        );
        assert_eq!(zh.msg(AppSettingsKey::WorkspacePanelDockLeft), "左侧");
        assert_eq!(zh.msg(AppSettingsKey::WorkspacePanelDockRight), "右侧");
        assert_eq!(zh.msg(WorkbenchKey::PanelDockMoveLeft), "移至左侧边栏");
        assert_eq!(zh.msg(WorkbenchKey::PanelDockMoveRight), "移至右侧边栏");
        assert!(
            zh.fmt(WorkbenchKey::panel_dock_move_named_right("SSH 客户端"))
                .contains("SSH 客户端")
        );

        #[cfg(feature = "plugin-history")]
        {
            use pawsh_plugin_api::{CommandId, PluginHost, PluginsConfig};
            use pawsh_plugin_history::i18n::{
                HISTORY_PANEL_BUNDLES, HistoryPanelCmdKey, HistoryPanelKey,
            };
            use std::path::PathBuf;

            let reg = I18nRegistry::with_core_bundles(Locale::En);
            reg.register_bundles(
                &PluginId::new(pawsh_plugin_history::PLUGIN_ID),
                HISTORY_PANEL_BUNDLES,
            );
            assert_eq!(reg.msg(HistoryPanelKey::PanelTitle), "History");
            assert_eq!(
                reg.msg(HistoryPanelKey::TooltipMoveLeft),
                "Move panel to Left"
            );
            assert_eq!(
                reg.msg(HistoryPanelKey::TooltipMoveRight),
                "Move panel to Right"
            );
            assert_eq!(
                reg.msg(HistoryPanelKey::TooltipFetchRemote),
                "Fetch Remote Shell History"
            );
            assert_eq!(
                reg.msg(HistoryPanelCmdKey::TogglePanelTitle),
                "Toggle History Side Panel"
            );

            reg.set_locale(Locale::ZhCn);
            assert_eq!(reg.msg(HistoryPanelKey::PanelTitle), "命令历史");
            assert_eq!(reg.msg(HistoryPanelKey::TooltipMoveLeft), "移至左侧边栏");
            assert_eq!(reg.msg(HistoryPanelKey::TooltipMoveRight), "移至右侧边栏");
            assert_eq!(
                reg.msg(HistoryPanelKey::TooltipFetchRemote),
                "拉取远程 Shell 历史"
            );
            assert_eq!(
                reg.msg(HistoryPanelCmdKey::TogglePanelTitle),
                "切换命令历史侧边栏"
            );

            // Verify clean hot-disable purges commands immediately.
            let mut host = PluginHost::new();
            let (domain, _ui) = pawsh_plugin_history::create_plugin();
            let pid = host.register(domain).expect("register pawsh.history");
            let cfg = PluginsConfig::default();
            host.activate_plugin(&pid, &cfg, &PathBuf::from("/tmp"))
                .expect("activate pawsh.history");
            assert!(
                host.commands()
                    .get(&CommandId::from(pawsh_plugin_history::CMD_TOGGLE_PANEL))
                    .is_some()
            );
            host.deactivate_plugin(&pid)
                .expect("deactivate pawsh.history");
            assert!(
                host.commands()
                    .get(&CommandId::from(pawsh_plugin_history::CMD_TOGGLE_PANEL))
                    .is_none()
            );
        }
    }

    #[test]
    fn a11y_wiring_supports_p55_oobe_cloud_sync_and_team_security_modal_in_en_and_zh_cn() {
        use pawsh_app::oobe::i18n::{OOBE_BUNDLES, OOBE_I18N_OWNER, OobeKey};

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::new(OOBE_I18N_OWNER), OOBE_BUNDLES);

        // OOBE Cloud Sync onboarding keys resolve cleanly in BOTH locales (including --no-default-features!).
        for locale in [Locale::En, Locale::ZhCn] {
            reg.set_locale(locale);
            for key in [
                OobeKey::CloudSyncSectionTitle,
                OobeKey::CloudSyncAutoToggleTitle,
                OobeKey::CloudSyncAutoToggleDesc,
                OobeKey::CloudSyncIntervalLabel,
                OobeKey::SummaryCloudSyncTitle,
                OobeKey::SummaryCloudSyncOff,
            ] {
                let text = reg.msg(key);
                assert!(
                    !text.is_empty() && text.as_ref() != key.key(),
                    "missing OOBE Cloud Sync translation for {key:?} in {locale:?}"
                );
            }
            let secs = reg.fmt(OobeKey::cloud_sync_interval_secs(60u64));
            let mins = reg.fmt(OobeKey::cloud_sync_interval_mins(5u64));
            let summary_on = reg.fmt(OobeKey::summary_cloud_sync_on("60s"));
            assert!(!secs.is_empty() && !mins.is_empty() && summary_on.contains("60s"));
        }

        #[cfg(feature = "plugin-cloud-sync")]
        {
            use pawsh_plugin_cloud_sync::i18n::{BUNDLES as CS_BUNDLES, CloudSyncKey};

            reg.register_bundles(
                &PluginId::new(pawsh_plugin_cloud_sync::PLUGIN_ID),
                CS_BUNDLES,
            );
            for locale in [Locale::En, Locale::ZhCn] {
                reg.set_locale(locale);
                for key in [
                    CloudSyncKey::ScopeHosts,
                    CloudSyncKey::ScopeKeybindings,
                    CloudSyncKey::ScopeLaunchConfigs,
                    CloudSyncKey::ScopeRunbooks,
                    CloudSyncKey::ScopeHistory,
                    CloudSyncKey::TeamSignedBadge,
                    CloudSyncKey::TeamEncRotationBadge,
                    CloudSyncKey::TeamSecurityTitle,
                    CloudSyncKey::TeamSigningKeyRotateBtn,
                    CloudSyncKey::TeamRevokeKeyBtn,
                    CloudSyncKey::TeamAuditSection,
                    CloudSyncKey::TeamAuditBadgeVerified,
                    CloudSyncKey::TeamAuditBadgeTampered,
                ] {
                    let text = reg.msg(key);
                    assert!(
                        !text.is_empty() && text.as_ref() != key.key(),
                        "missing Cloud Sync 2.0 translation for {key:?} in {locale:?}"
                    );
                }

                // Team Security & Audit modal focus trap push/pop & exact terminal focus restoration.
                let probe = Arc::new(TestA11yBridge::new());
                let mut ctrl = A11yController::with_bridge(
                    "Pawsh",
                    locale,
                    Box::new(SharedTestBridge(Arc::clone(&probe))),
                );
                let pane_id = PaneId::new();
                let term_node_id = pane_a11y_node_id(pane_id);
                sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("sre-prod — ssh"), locale);

                let modal_title = reg.msg(CloudSyncKey::TeamSecurityTitle).into_owned();
                assert_eq!(
                    push_plugin_overlay_modal_scope(&mut ctrl, &modal_title, locale),
                    Some(A11Y_NODE_PLUGIN_OVERLAY_INPUT)
                );
                assert!(ctrl.focus_manager().is_trapped());
                assert_eq!(
                    ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                    FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_OVERLAY_LIST)
                );
                assert_eq!(
                    ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                    FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_OVERLAY_CLOSE)
                );
                ctrl.tree()
                    .validate()
                    .expect("A11yTree valid with Team Security & Audit modal mounted");
                assert_eq!(
                    pop_modal_scope_with_nodes(
                        &mut ctrl,
                        FOCUS_SCOPE_PLUGIN_OVERLAY,
                        A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
                    ),
                    Some(term_node_id)
                );
                assert!(!ctrl.focus_manager().is_trapped());
                assert_eq!(ctrl.tree().focus(), Some(term_node_id));
                ctrl.tree()
                    .validate()
                    .expect("A11yTree valid after closing Team Security & Audit modal");
            }
        }
    }

    #[test]
    fn a11y_wiring_supports_p62_update_rollback_banner_and_linux_pkg_notices_bilingual() {
        use pawsh_app::i18n::{APP_BUNDLES, APP_I18N_OWNER, AppSettingsKey, WorkbenchKey};
        use pawsh_app::updater::{
            InstallKind, RollbackNotice, RollbackReason, package_manager_update_notice,
        };
        use pawsh_app::workbench::a11y::{
            A11Y_NODE_UPDATE_ROLLBACK_BANNER, A11Y_NODE_UPDATE_ROLLBACK_DISMISS,
            A11Y_NODE_UPDATE_ROLLBACK_RELEASES, UpdateRollbackA11yLabels,
            sync_update_rollback_a11y,
        };
        use pawsh_app::workbench::update_rollback_banner::format_rollback_detail;

        let notice = RollbackNotice::new(
            "2.0.0",
            "1.12.0",
            RollbackReason::StartupCrash,
            1_700_000_000,
        );

        let reg = I18nRegistry::new();
        reg.batch(|tx| {
            tx.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES);
        });
        reg.set_locale(Locale::En);
        let i18n_en = reg.snapshot();
        let detail_en = format_rollback_detail(&notice, &i18n_en);
        assert!(detail_en.contains("2.0.0") && detail_en.contains("1.12.0"));
        assert_eq!(
            i18n_en.msg(AppSettingsKey::UpdatesInstallKindLinuxFlatpak),
            "Linux Flatpak"
        );
        assert_eq!(
            i18n_en.msg(AppSettingsKey::UpdatesInstallKindLinuxNix),
            "Linux Nix Flake"
        );
        let fp_en = package_manager_update_notice(InstallKind::LinuxFlatpak, Locale::En).unwrap();
        assert!(
            fp_en
                .message
                .contains("flatpak update io.github.pawsh.Pawsh")
        );

        reg.set_locale(Locale::ZhCn);
        let i18n_zh = reg.snapshot();
        let detail_zh = format_rollback_detail(&notice, &i18n_zh);
        assert!(detail_zh.contains("2.0.0") && detail_zh.contains("1.12.0"));
        assert_ne!(detail_en, detail_zh);
        assert_eq!(
            i18n_zh.msg(AppSettingsKey::UpdatesInstallKindLinuxNix),
            "Linux Nix 套件"
        );
        let fp_zh = package_manager_update_notice(InstallKind::LinuxFlatpak, Locale::ZhCn).unwrap();
        assert!(
            fp_zh
                .message
                .contains("flatpak update io.github.pawsh.Pawsh")
        );
        assert_ne!(fp_en.message, fp_zh.message);

        let mut ctrl = A11yController::with_bridge(
            "Pawsh Rollback Banner Test",
            Locale::En,
            Box::new(TestA11yBridge::new()),
        );
        let banner_lbl = i18n_en.fmt(WorkbenchKey::update_rollback_banner_a11y(
            detail_en.as_str(),
        ));
        let rel_lbl = i18n_en.msg(WorkbenchKey::UpdateRollbackViewReleases);
        let dis_lbl = i18n_en.msg(WorkbenchKey::UpdateRollbackDismiss);
        sync_update_rollback_a11y(
            &mut ctrl,
            Some(UpdateRollbackA11yLabels {
                banner: banner_lbl.as_str(),
                view_releases: rel_lbl.as_str(),
                dismiss: dis_lbl.as_str(),
            }),
        );
        assert!(ctrl.tree().node(A11Y_NODE_UPDATE_ROLLBACK_BANNER).is_some());
        assert!(
            ctrl.tree()
                .node(A11Y_NODE_UPDATE_ROLLBACK_RELEASES)
                .is_some()
        );
        assert!(
            ctrl.tree()
                .node(A11Y_NODE_UPDATE_ROLLBACK_DISMISS)
                .is_some()
        );
        ctrl.tree()
            .validate()
            .expect("A11yTree valid with update rollback banner");

        // Clearing notice removes the entire alert subtree cleanly.
        sync_update_rollback_a11y(&mut ctrl, None);
        assert!(ctrl.tree().node(A11Y_NODE_UPDATE_ROLLBACK_BANNER).is_none());
        ctrl.tree()
            .validate()
            .expect("A11yTree valid after dismissing update rollback banner");
    }

    #[test]
    fn a11y_wiring_unknown_keys_banner_and_settings_bundle_modals_traps_and_bilingual_labels() {
        use pawsh_app::i18n::{AppSettingsKey, WorkbenchKey};
        use pawsh_app::workbench::a11y::{
            A11Y_NODE_SETTINGS_IMPORT_APPLY, A11Y_NODE_SETTINGS_IMPORT_CANCEL,
            A11Y_NODE_SETTINGS_IMPORT_DIALOG, A11Y_NODE_SETTINGS_RESET_CANCEL,
            A11Y_NODE_SETTINGS_RESET_CONFIRM, A11Y_NODE_SETTINGS_RESET_DIALOG,
            A11Y_NODE_UNKNOWN_KEYS_BANNER, A11Y_NODE_UNKNOWN_KEYS_DISMISS,
            A11Y_NODE_UNKNOWN_KEYS_OPEN, FOCUS_SCOPE_SETTINGS_IMPORT, FOCUS_SCOPE_SETTINGS_RESET,
            UnknownKeysA11yLabels, announce_unknown_keys, push_settings_import_modal_scope,
            push_settings_reset_modal_scope, sync_unknown_keys_a11y,
        };
        use pawsh_ui::a11y::{A11yRole, FocusKeyEvent};

        ensure_a11y_i18n_registered();
        let probe = Arc::new(TestA11yBridge::new());
        let mut ctrl = A11yController::with_bridge(
            "Pawsh P6.4 A11y Test",
            Locale::En,
            Box::new(SharedTestBridge(Arc::clone(&probe))),
        );
        let pane_id = PaneId::new();
        let pane_node = pane_a11y_node_id(pane_id);
        sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("zsh"), Locale::En);
        assert_eq!(ctrl.focus_manager().focused(), Some(pane_node));

        // 1. Unknown-keys warning banner registers Alert + Open & Dismiss buttons + polite announcement.
        probe.clear();
        sync_unknown_keys_a11y(
            &mut ctrl,
            Some(UnknownKeysA11yLabels {
                banner: "Configuration warning: terminal.typo_font_size",
                open_config: "Open config.toml",
                dismiss: "Dismiss",
            }),
        );
        announce_unknown_keys(&ctrl, "Configuration warning: terminal.typo_font_size");

        let banner = ctrl
            .tree()
            .node(A11Y_NODE_UNKNOWN_KEYS_BANNER)
            .expect("unknown-keys alert node registered");
        assert_eq!(banner.role, A11yRole::Alert);
        assert!(banner.label.contains("terminal.typo_font_size"));
        assert!(ctrl.tree().node(A11Y_NODE_UNKNOWN_KEYS_OPEN).is_some());
        assert!(ctrl.tree().node(A11Y_NODE_UNKNOWN_KEYS_DISMISS).is_some());
        assert!(probe.announcements().iter().any(|a| {
            a.politeness == A11yLivePoliteness::Polite
                && a.message.contains("terminal.typo_font_size")
        }));
        ctrl.tree()
            .validate()
            .expect("tree valid with unknown-keys banner");

        // Dismissing / fixing removes the alert banner subtree cleanly.
        sync_unknown_keys_a11y(&mut ctrl, None);
        assert!(ctrl.tree().node(A11Y_NODE_UNKNOWN_KEYS_BANNER).is_none());
        assert!(ctrl.tree().node(A11Y_NODE_UNKNOWN_KEYS_OPEN).is_none());
        assert!(ctrl.tree().node(A11Y_NODE_UNKNOWN_KEYS_DISMISS).is_none());
        ctrl.tree()
            .validate()
            .expect("tree valid after clearing unknown-keys banner");

        // 2. Settings Import Preview Diff modal traps focus across Cancel <-> Apply and restores pane focus.
        let initial_import_focus = push_settings_import_modal_scope(
            &mut ctrl,
            "Import Settings Preview",
            "Cancel",
            "Apply Import",
        );
        assert_eq!(initial_import_focus, Some(A11Y_NODE_SETTINGS_IMPORT_CANCEL));
        assert!(ctrl.focus_manager().is_trapped());
        assert_eq!(
            ctrl.tree()
                .node(A11Y_NODE_SETTINGS_IMPORT_DIALOG)
                .expect("import modal dialog")
                .role,
            A11yRole::Dialog
        );
        let _ = ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false });
        assert_eq!(
            ctrl.focus_manager().focused(),
            Some(A11Y_NODE_SETTINGS_IMPORT_APPLY)
        );
        let _ = ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false });
        assert_eq!(
            ctrl.focus_manager().focused(),
            Some(A11Y_NODE_SETTINGS_IMPORT_CANCEL)
        );
        pop_modal_scope_with_nodes(
            &mut ctrl,
            FOCUS_SCOPE_SETTINGS_IMPORT,
            A11Y_NODE_SETTINGS_IMPORT_DIALOG,
        );
        assert!(!ctrl.focus_manager().is_trapped());
        assert_eq!(ctrl.focus_manager().focused(), Some(pane_node));
        assert!(ctrl.tree().node(A11Y_NODE_SETTINGS_IMPORT_DIALOG).is_none());
        ctrl.tree()
            .validate()
            .expect("tree valid after closing import preview modal");

        // 3. Reset All Settings confirmation modal traps focus across Cancel <-> Reset and restores pane focus.
        let initial_reset_focus = push_settings_reset_modal_scope(
            &mut ctrl,
            "Reset All Settings?",
            "Cancel",
            "Reset to Defaults",
        );
        assert_eq!(initial_reset_focus, Some(A11Y_NODE_SETTINGS_RESET_CANCEL));
        assert!(ctrl.focus_manager().is_trapped());
        let _ = ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false });
        assert_eq!(
            ctrl.focus_manager().focused(),
            Some(A11Y_NODE_SETTINGS_RESET_CONFIRM)
        );
        pop_modal_scope_with_nodes(
            &mut ctrl,
            FOCUS_SCOPE_SETTINGS_RESET,
            A11Y_NODE_SETTINGS_RESET_DIALOG,
        );
        assert!(!ctrl.focus_manager().is_trapped());
        assert_eq!(ctrl.focus_manager().focused(), Some(pane_node));
        assert!(ctrl.tree().node(A11Y_NODE_SETTINGS_RESET_DIALOG).is_none());
        ctrl.tree()
            .validate()
            .expect("tree valid after closing reset confirmation modal");

        // 4. Bilingual i18n coverage (`en` + `zh-CN`) for P6.4 labels (isolated registry).
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(
            &PluginId::new(pawsh_app::i18n::APP_I18N_OWNER),
            pawsh_app::i18n::APP_BUNDLES,
        );
        let en = reg.snapshot();
        assert_eq!(
            en.msg(AppSettingsKey::AboutSettingsBundleExport),
            "Export Settings…"
        );
        assert_eq!(
            en.msg(AppSettingsKey::AboutSettingsBundleImport),
            "Import Settings…"
        );
        assert_eq!(
            en.msg(AppSettingsKey::AboutSettingsBundleReset),
            "Reset All Settings…"
        );
        assert_eq!(
            en.msg(WorkbenchKey::ConfigUnknownKeysOpenConfig),
            "Open config.toml"
        );

        reg.set_locale(Locale::ZhCn);
        let zh = reg.snapshot();
        assert_eq!(
            zh.msg(AppSettingsKey::AboutSettingsBundleExport),
            "导出配置…"
        );
        assert_eq!(
            zh.msg(AppSettingsKey::AboutSettingsBundleImport),
            "导入配置…"
        );
        assert_eq!(
            zh.msg(AppSettingsKey::AboutSettingsBundleReset),
            "重置所有设置…"
        );
        assert_eq!(
            zh.msg(WorkbenchKey::ConfigUnknownKeysOpenConfig),
            "打开 config.toml"
        );
    }
}

#[cfg(test)]
mod p61_tests {
    use super::*;

    #[test]
    fn a11y_wiring_supports_p61_plugin_permission_modal_focus_trap_and_bilingual_labels() {
        use pawsh_app::i18n::{APP_BUNDLES, APP_I18N_OWNER, ExternalPluginKey};

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES);

        // Verify EN + zh-CN bilingual strings for signature badges, compatibility, and modal buttons.
        assert_eq!(
            reg.msg(ExternalPluginKey::ExtPluginsSigVerified),
            "Verified Signature"
        );
        assert_eq!(
            reg.msg(ExternalPluginKey::ExtPluginsSigSignedUnverified),
            "Signed (Unverified)"
        );
        assert_eq!(
            reg.msg(ExternalPluginKey::ExtPluginsSigUnsigned),
            "Unsigned"
        );
        assert_eq!(
            reg.msg(ExternalPluginKey::ExtPluginsSigInvalid),
            "Invalid Signature"
        );
        assert_eq!(reg.msg(ExternalPluginKey::ExtCapKeybindings), "Keybindings");
        assert_eq!(
            reg.msg(ExternalPluginKey::ExtPermModalApproveInstall),
            "Approve & Install"
        );

        reg.set_locale(Locale::ZhCn);
        assert_eq!(
            reg.msg(ExternalPluginKey::ExtPluginsSigVerified),
            "已验证签名"
        );
        assert_eq!(
            reg.msg(ExternalPluginKey::ExtPluginsSigSignedUnverified),
            "已签名（待校验）"
        );
        assert_eq!(reg.msg(ExternalPluginKey::ExtPluginsSigUnsigned), "未签名");
        assert_eq!(reg.msg(ExternalPluginKey::ExtPluginsSigInvalid), "签名无效");
        assert_eq!(reg.msg(ExternalPluginKey::ExtCapKeybindings), "快捷键");
        assert_eq!(
            reg.msg(ExternalPluginKey::ExtPermModalApproveInstall),
            "批准并安装"
        );

        for locale in [Locale::En, Locale::ZhCn] {
            reg.set_locale(locale);
            let probe = Arc::new(TestA11yBridge::new());
            let mut ctrl = A11yController::with_bridge(
                "Pawsh",
                locale,
                Box::new(SharedTestBridge(Arc::clone(&probe))),
            );
            let pane_id = PaneId::new();
            let term_node_id = pane_a11y_node_id(pane_id);
            sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("local — zsh"), locale);

            let title = reg.msg(ExternalPluginKey::ExtPermModalTitleInstall);
            let list_label = reg.msg(ExternalPluginKey::ExtPermModalRequestedCaps);
            let cancel_label = reg.msg(ExternalPluginKey::ExtPermModalCancel);
            let approve_label = reg.msg(ExternalPluginKey::ExtPermModalApproveInstall);

            // 1. Compatible + verified/unsigned package -> Approve button enabled in Tab cycle.
            assert_eq!(
                push_plugin_permission_modal_scope(
                    &mut ctrl,
                    &PluginPermissionA11yLabels {
                        title: &title,
                        permissions_list_label: &list_label,
                        cancel_label: &cancel_label,
                        approve_label: &approve_label,
                    },
                    true,
                ),
                Some(A11Y_NODE_PLUGIN_PERM_LIST)
            );
            assert_eq!(
                ctrl.focus_manager().active_scope(),
                FOCUS_SCOPE_PLUGIN_PERMISSION
            );
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_PERM_CANCEL)
            );
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_PERM_APPROVE)
            );
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_PERM_LIST)
            );
            assert!(
                !ctrl
                    .tree()
                    .node(A11Y_NODE_PLUGIN_PERM_APPROVE)
                    .expect("approve node")
                    .state
                    .disabled
            );
            ctrl.tree()
                .validate()
                .expect("tree valid with permission modal mounted");
            assert_eq!(
                pop_modal_scope_with_nodes(
                    &mut ctrl,
                    FOCUS_SCOPE_PLUGIN_PERMISSION,
                    A11Y_NODE_PLUGIN_PERM_DIALOG,
                ),
                Some(term_node_id)
            );
            assert_eq!(ctrl.tree().focus(), Some(term_node_id));

            // 2. Incompatible or invalid-signature package -> Approve button disabled & skipped by Tab!
            assert_eq!(
                push_plugin_permission_modal_scope(
                    &mut ctrl,
                    &PluginPermissionA11yLabels {
                        title: &title,
                        permissions_list_label: &list_label,
                        cancel_label: &cancel_label,
                        approve_label: &approve_label,
                    },
                    false,
                ),
                Some(A11Y_NODE_PLUGIN_PERM_LIST)
            );
            assert!(
                ctrl.tree()
                    .node(A11Y_NODE_PLUGIN_PERM_APPROVE)
                    .expect("disabled approve node")
                    .state
                    .disabled
            );
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_PERM_CANCEL)
            );
            // Next Tab skips disabled Approve and wraps straight back to LIST.
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(A11Y_NODE_PLUGIN_PERM_LIST)
            );
            assert_eq!(
                pop_modal_scope_with_nodes(
                    &mut ctrl,
                    FOCUS_SCOPE_PLUGIN_PERMISSION,
                    A11Y_NODE_PLUGIN_PERM_DIALOG,
                ),
                Some(term_node_id)
            );
            assert!(!ctrl.focus_manager().is_trapped());
            assert_eq!(ctrl.tree().focus(), Some(term_node_id));
        }
    }
}
