//! Phase 6.6 comprehensive accessibility verification suite (compiled into `a11y_wiring`
//! in both default and `--no-default-features` builds):
//! 1. Full & incremental AccessKit `TreeUpdate` generation across workbench chrome, tabs,
//!    sidebars, settings, dialogs, and terminal text + cursor + selection + `ActionRequest`.
//! 2. Complete keyboard-only traversal (`Tab`, `Shift+Tab`, `Escape` focus-trap & exact focus
//!    restoration) across all 15 registered workbench modal scopes + live GPUI modal navigation.
//! 3. WCAG focus-ring contrast audit (`>= 3.0:1` standard, `>= 4.5:1` High-Contrast) across
//!    Core defaults + all 14 built-in themes including all 4 High-Contrast themes.
//! 4. Pure-Rust Linux AT-SPI2 D-Bus v1 wire framing + graceful headless degradation.

use super::{SharedTestBridge, make_snapshot_with_lines};
use gpui_kit::accesskit::{
    Action as AkAction, ActionData as AkActionData, ActionRequest as AkActionRequest,
    Live as AkLive, Node as AkNode, NodeId as AkNodeId, Role as AkRole,
    TextPosition as AkTextPosition, TextSelection as AkTextSelection, TreeId as AkTreeId,
};
use pawsh_app::workbench::a11y::{
    A11Y_NODE_CLEAR_HISTORY_CANCEL, A11Y_NODE_CLEAR_HISTORY_CONFIRM,
    A11Y_NODE_CLEAR_HISTORY_DIALOG, A11Y_NODE_CLOSE_CONFIRM_CANCEL,
    A11Y_NODE_CLOSE_CONFIRM_CONFIRM, A11Y_NODE_CLOSE_CONFIRM_DIALOG,
    A11Y_NODE_CLOSE_CONFIRM_REMEMBER, A11Y_NODE_COMMAND_GUARD_CANCEL,
    A11Y_NODE_COMMAND_GUARD_CLEAR, A11Y_NODE_COMMAND_GUARD_DIALOG, A11Y_NODE_COMMAND_GUARD_EXECUTE,
    A11Y_NODE_COMMAND_GUARD_INPUT, A11Y_NODE_HISTORY_CLOSE, A11Y_NODE_HISTORY_DELETE,
    A11Y_NODE_HISTORY_DIALOG, A11Y_NODE_HISTORY_FILTERS, A11Y_NODE_HISTORY_INPUT,
    A11Y_NODE_HISTORY_INSERT, A11Y_NODE_HISTORY_LIST, A11Y_NODE_HISTORY_RUN,
    A11Y_NODE_MANAGE_LAUNCH_CLOSE, A11Y_NODE_MANAGE_LAUNCH_DIALOG, A11Y_NODE_MANAGE_LAUNCH_SAVE,
    A11Y_NODE_MCP_APPROVAL_APPROVE, A11Y_NODE_MCP_APPROVAL_CONFIRM_CHK,
    A11Y_NODE_MCP_APPROVAL_DENY, A11Y_NODE_MCP_APPROVAL_DIALOG, A11Y_NODE_PASTE_CONFIRM_CANCEL,
    A11Y_NODE_PASTE_CONFIRM_DIALOG, A11Y_NODE_PASTE_CONFIRM_PASTE, A11Y_NODE_PASTE_CONFIRM_SINGLE,
    A11Y_NODE_PLUGIN_OVERLAY_CLOSE, A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
    A11Y_NODE_PLUGIN_OVERLAY_INPUT, A11Y_NODE_PLUGIN_OVERLAY_LIST, A11Y_NODE_PROFILE_EDITOR_CANCEL,
    A11Y_NODE_PROFILE_EDITOR_CONTENT, A11Y_NODE_PROFILE_EDITOR_DIALOG,
    A11Y_NODE_PROFILE_EDITOR_SAVE, A11Y_NODE_SAVE_LAUNCH_CANCEL, A11Y_NODE_SAVE_LAUNCH_DESC,
    A11Y_NODE_SAVE_LAUNCH_DIALOG, A11Y_NODE_SAVE_LAUNCH_NAME, A11Y_NODE_SAVE_LAUNCH_SUBMIT,
    A11Y_NODE_SETTINGS_CLOSE, A11Y_NODE_SETTINGS_CONTENT, A11Y_NODE_SETTINGS_DIALOG,
    A11Y_NODE_SETTINGS_IMPORT_APPLY, A11Y_NODE_SETTINGS_IMPORT_CANCEL,
    A11Y_NODE_SETTINGS_IMPORT_DIALOG, A11Y_NODE_SETTINGS_NAV, A11Y_NODE_SETTINGS_RESET_CANCEL,
    A11Y_NODE_SETTINGS_RESET_CONFIRM, A11Y_NODE_SETTINGS_RESET_DIALOG, A11Y_NODE_TITLEBAR_TABS,
    A11Y_NODE_TRANSFER_CANCEL, A11Y_NODE_TRANSFER_CHOOSE, A11Y_NODE_TRANSFER_DIALOG,
    A11Y_NODE_WORKSPACE_TRUST_APPROVE, A11Y_NODE_WORKSPACE_TRUST_CANCEL,
    A11Y_NODE_WORKSPACE_TRUST_DIALOG, A11Y_NODE_WORKSPACE_TRUST_RESTRICTED,
    FOCUS_SCOPE_CLEAR_HISTORY_CONFIRM, FOCUS_SCOPE_CLOSE_CONFIRM, FOCUS_SCOPE_COMMAND_GUARD,
    FOCUS_SCOPE_HISTORY_SEARCH, FOCUS_SCOPE_MANAGE_LAUNCH_CONFIGS, FOCUS_SCOPE_MCP_APPROVAL,
    FOCUS_SCOPE_PASTE_CONFIRM, FOCUS_SCOPE_PLUGIN_OVERLAY, FOCUS_SCOPE_PROFILE_EDITOR,
    FOCUS_SCOPE_SAVE_LAUNCH_CONFIG, FOCUS_SCOPE_SETTINGS, FOCUS_SCOPE_SETTINGS_IMPORT,
    FOCUS_SCOPE_SETTINGS_RESET, FOCUS_SCOPE_TRANSFER_MODAL, FOCUS_SCOPE_WORKSPACE_TRUST,
    HistorySearchA11yLabels, McpApprovalA11yLabels, SaveLaunchConfigA11yLabels,
    TransferModalA11yLabels, WorkspaceTrustA11yLabels, pane_a11y_node_id,
    pop_modal_scope_with_nodes, push_clear_history_confirm_modal_scope,
    push_close_confirm_modal_scope, push_command_guard_modal_scope,
    push_history_search_modal_scope, push_manage_launch_configs_modal_scope,
    push_mcp_approval_modal_scope, push_paste_confirm_modal_scope, push_plugin_overlay_modal_scope,
    push_profile_editor_modal_scope, push_save_launch_config_modal_scope,
    push_settings_import_modal_scope, push_settings_modal_scope, push_settings_reset_modal_scope,
    push_transfer_modal_scope, push_workspace_trust_modal_scope, sync_root_focus_scope,
    sync_window_root_title, update_command_guard_modal_entries, update_mcp_approval_modal_entries,
    update_transfer_modal_entries,
};
use pawsh_components::{
    Button, Checkbox, FocusableControl, MIN_FOCUS_RING_CONTRAST, MIN_HC_FOCUS_RING_CONTRAST, Modal,
    NavRailItem, SegmentedControl, SegmentedItem, Slider, Switch, TabPill, TextInput,
    composite_hsla_over, focus_ring_style, hsla_contrast_ratio, resolve_outline_focus_ring_color,
};
use pawsh_core::{
    HyperlinkSpec, Locale, PaneId, SelectionPoint, SurfaceStyle, TerminalSelection, ThemePalette,
};
use pawsh_ui::ResolvedTheme;
use pawsh_ui::a11y::atspi_dbus::{
    ATSPI_LIVE_ASSERTIVE, ATSPI_LIVE_POLITE, ATSPI_OBJECT_EVENT_IFACE, ATSPI_WINDOW_EVENT_IFACE,
    AtSpiEvent, AtSpiNodeProperties, DbusMessageType, DbusWireError, MAX_DBUS_MESSAGE_BYTES,
    decode_dbus_message, encode_dbus_hello_call, encode_get_atspi_address_call,
    encode_sasl_external_auth, map_atspi_role, parse_sasl_ok_reply,
};
use pawsh_ui::a11y::platform::protocol::{
    AtSpiBusEndpoint, is_truthy_a11y_env, parse_at_spi_bus_address,
};
use pawsh_ui::a11y::{
    A11yAction, A11yAnnouncement, A11yBounds, A11yController, A11yLivePoliteness, A11yNode,
    A11yNodeId, A11yRole, A11yState, ACCESSKIT_LIVE_REGION_NODE_ID, FocusKeyEvent,
    FocusMoveOutcome, PlatformA11yEvent, TerminalA11yModeState, TestA11yBridge,
    create_platform_bridge, terminal_line_node_id, to_accesskit_node_id,
    validate_initial_tree_update,
};
use pawsh_ui::icons::IconName;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

#[test]
fn p6_accesskit_full_and_incremental_tree_covers_chrome_tabs_sidebars_settings_dialogs_and_terminal()
 {
    let probe = Arc::new(TestA11yBridge::new());
    let mut ctrl = A11yController::with_bridge(
        "Pawsh",
        Locale::En,
        Box::new(SharedTestBridge(Arc::clone(&probe))),
    );
    let pane_id = PaneId::new();
    let term_node_id = pane_a11y_node_id(pane_id);
    // Regression guard: even when a PaneId has all high bits set, `pane_a11y_node_id` must stay
    // disjoint from AccessKit's synthetic bit-62/bit-63 namespaces and round-trip cleanly.
    let all_ones_pane_node = pane_a11y_node_id(PaneId(uuid::Uuid::from_u128(u128::MAX)));
    assert_eq!(
        pawsh_ui::a11y::accesskit_bridge::from_accesskit_node_id(to_accesskit_node_id(
            all_ones_pane_node
        )),
        Some(all_ones_pane_node),
        "pane_a11y_node_id must mask bits 61..=63 so it never collides with synthetic AccessKit IDs"
    );
    assert_eq!(
        pawsh_ui::a11y::accesskit_bridge::from_accesskit_node_id(to_accesskit_node_id(
            term_node_id
        )),
        Some(term_node_id),
    );
    sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("prod-api — zsh"), Locale::En);
    sync_window_root_title(&mut ctrl, "prod-api — Pawsh");

    // Mount tabs under titlebar tablist + left sidebar navigation + list items.
    let tab_1 = A11yNodeId(15);
    let tab_2 = A11yNodeId(16);
    let sidebar_nav = A11yNodeId(30);
    let sidebar_list = A11yNodeId(31);
    let sidebar_host = A11yNodeId(32);

    ctrl.tree_mut()
        .upsert_node(
            A11Y_NODE_TITLEBAR_TABS,
            A11yNode::new(tab_1, A11yRole::Tab, "prod-api")
                .with_state(A11yState::new().with_selected(true))
                .with_bounds(A11yBounds::new(80.0, 4.0, 140.0, 30.0)),
        )
        .expect("tab_1");
    ctrl.tree_mut()
        .upsert_node(
            A11Y_NODE_TITLEBAR_TABS,
            A11yNode::new(tab_2, A11yRole::Tab, "local")
                .with_bounds(A11yBounds::new(224.0, 4.0, 120.0, 30.0)),
        )
        .expect("tab_2");
    ctrl.tree_mut()
        .upsert_node(
            A11yNodeId::ROOT,
            A11yNode::new(sidebar_nav, A11yRole::Navigation, "SSH Hosts")
                .with_bounds(A11yBounds::new(0.0, 38.0, 240.0, 682.0)),
        )
        .expect("sidebar_nav");
    ctrl.tree_mut()
        .upsert_node(
            sidebar_nav,
            A11yNode::new(sidebar_list, A11yRole::List, "Saved Hosts"),
        )
        .expect("sidebar_list");
    ctrl.tree_mut()
        .upsert_node(
            sidebar_list,
            A11yNode::new(sidebar_host, A11yRole::ListItem, "prod-api (10.0.0.12)")
                .with_state(A11yState::new().with_selected(true)),
        )
        .expect("sidebar_host");

    // Sync terminal with live text, cursor, selection, Vi mode, and hyperlink.
    let mut snap = make_snapshot_with_lines(
        &[
            "$ kubectl get pods",
            "api-0   1/1   Running",
            "docs: https://pawsh.dev",
        ],
        1,
    );
    snap.cursor.row = 1;
    snap.cursor.col = 8;
    snap.selection = Some(TerminalSelection {
        start: SelectionPoint { line: 1, col: 0 },
        end: SelectionPoint { line: 1, col: 4 },
        block: false,
    });
    let mode = TerminalA11yModeState {
        vi_mode: true,
        hints_mode: false,
        hints_count: 0,
        active_hyperlink: Some(HyperlinkSpec::new("https://pawsh.dev")),
        session_label: Some("prod-api — zsh".to_string()),
    };
    ctrl.sync_terminal(
        A11yNodeId::ROOT,
        term_node_id,
        &snap,
        &mode,
        A11yBounds::new(240.0, 38.0, 1040.0, 682.0),
        true,
        100,
    )
    .expect("sync_terminal");

    // Single-pass `extract_index_and_summary` matches `sync_snapshot` without duplicate scans.
    let (single_idx, single_sum) =
        pawsh_ui::a11y::TerminalA11yAdapter::extract_index_and_summary(Locale::En, &snap, &mode);
    assert_eq!(
        Some(&single_idx),
        ctrl.terminal().text_index(),
        "single-pass text index must match synced terminal index"
    );
    assert_eq!(
        Some(&single_sum),
        ctrl.terminal().cursor_summary(),
        "single-pass cursor summary must match synced cursor summary"
    );

    // Verify CaretMoved and TextSelectionChanged fired on the platform bridge.
    assert!(probe.events().iter().any(|e| matches!(
        e,
        PlatformA11yEvent::CaretMoved { node_id, .. } if *node_id == term_node_id
    )));
    assert!(probe.events().iter().any(|e| matches!(
        e,
        PlatformA11yEvent::TextSelectionChanged { node_id, end_utf16, start_utf16 }
            if *node_id == term_node_id && end_utf16 > start_utf16
    )));

    // Open Settings modal so initial AccessKit snapshot includes chrome + tabs + sidebar + modal + terminal!
    assert_eq!(
        push_settings_modal_scope(&mut ctrl, Locale::En),
        Some(A11Y_NODE_SETTINGS_NAV)
    );

    let initial = ctrl.build_accesskit_initial_tree();
    validate_initial_tree_update(&initial).expect("initial AccessKit TreeUpdate must be valid");
    assert_eq!(initial.focus, to_accesskit_node_id(A11Y_NODE_SETTINGS_NAV));

    let nodes_by_id: HashMap<AkNodeId, &AkNode> =
        initial.nodes.iter().map(|(id, n)| (*id, n)).collect();
    assert_eq!(
        nodes_by_id[&to_accesskit_node_id(A11yNodeId::ROOT)].role(),
        AkRole::Window
    );
    assert_eq!(
        nodes_by_id[&to_accesskit_node_id(A11Y_NODE_TITLEBAR_TABS)].role(),
        AkRole::TabList
    );
    assert_eq!(
        nodes_by_id[&to_accesskit_node_id(tab_1)].is_selected(),
        Some(true)
    );
    assert_eq!(
        nodes_by_id[&to_accesskit_node_id(tab_2)].is_selected(),
        Some(false)
    );
    assert_eq!(
        nodes_by_id[&to_accesskit_node_id(sidebar_nav)].role(),
        AkRole::Navigation
    );
    assert_eq!(
        nodes_by_id[&to_accesskit_node_id(sidebar_list)].role(),
        AkRole::List
    );
    assert_eq!(
        nodes_by_id[&to_accesskit_node_id(sidebar_host)].role(),
        AkRole::ListItem
    );
    assert!(nodes_by_id[&to_accesskit_node_id(A11Y_NODE_SETTINGS_DIALOG)].is_modal());

    let term_ak = nodes_by_id[&to_accesskit_node_id(term_node_id)];
    assert_eq!(term_ak.role(), AkRole::Terminal);
    assert!(
        term_ak.children().len() >= 3,
        "terminal must expose visible rows as synthetic TextRun children"
    );
    assert!(
        term_ak.text_selection().is_some(),
        "terminal must expose live TextSelection"
    );
    let run1 = nodes_by_id[&terminal_line_node_id(term_node_id, 1)];
    assert_eq!(run1.role(), AkRole::TextRun);
    assert_eq!(run1.value(), Some("api-0   1/1   Running\n"));

    // ActionRequest while Settings modal is open: background focus steal MUST be blocked by modal trap!
    let steal_focus = AkActionRequest {
        action: AkAction::Focus,
        target_tree: AkTreeId::ROOT,
        target_node: to_accesskit_node_id(term_node_id),
        data: None,
    };
    let decoded_steal = ctrl
        .handle_accesskit_action(&steal_focus)
        .expect("decoded focus request");
    assert_eq!(decoded_steal.action, A11yAction::Focus);
    assert_eq!(
        ctrl.focus_manager().focused(),
        Some(A11Y_NODE_SETTINGS_NAV),
        "modal focus trap must reject background Focus action"
    );

    // Pop Settings modal -> incremental AccessKit TreeUpdate reflects removal + terminal focus + assertive alert!
    let prev_tree = ctrl.tree().clone();
    assert_eq!(
        pop_modal_scope_with_nodes(&mut ctrl, FOCUS_SCOPE_SETTINGS, A11Y_NODE_SETTINGS_DIALOG),
        Some(term_node_id)
    );
    let diff = prev_tree.diff_to(ctrl.tree()).expect("diff after pop");
    let alert = A11yAnnouncement {
        message: "Command exited with code 1".to_string(),
        politeness: A11yLivePoliteness::Assertive,
        timestamp_ms: 999,
    };
    let inc = ctrl
        .build_accesskit_incremental_update(&diff, Some(&alert))
        .expect("incremental update");
    assert!(inc.tree.is_none());
    assert_eq!(inc.focus, to_accesskit_node_id(term_node_id));
    assert!(inc.nodes.iter().any(|(id, n)| {
        *id == ACCESSKIT_LIVE_REGION_NODE_ID
            && n.role() == AkRole::Alert
            && n.live() == Some(AkLive::Assertive)
            && n.label() == Some("Command exited with code 1")
    }));

    // SetTextSelection ActionRequest on terminal TextRun decodes back to exact viewport cells.
    let sel_req = AkActionRequest {
        action: AkAction::SetTextSelection,
        target_tree: AkTreeId::ROOT,
        target_node: to_accesskit_node_id(term_node_id),
        data: Some(AkActionData::SetTextSelection(AkTextSelection {
            anchor: AkTextPosition {
                node: terminal_line_node_id(term_node_id, 0),
                character_index: 2,
            },
            focus: AkTextPosition {
                node: terminal_line_node_id(term_node_id, 1),
                character_index: 5,
            },
        })),
    };
    let decoded_sel = ctrl
        .handle_accesskit_action(&sel_req)
        .expect("decoded terminal selection request");
    assert_eq!(decoded_sel.target_node, term_node_id);
    assert_eq!(decoded_sel.terminal_selection_cells, Some(((0, 2), (1, 5))));
}

#[test]
fn p6_keyboard_only_traversal_traps_and_restores_across_all_15_registered_workbench_modals() {
    let probe = Arc::new(TestA11yBridge::new());
    let mut ctrl = A11yController::with_bridge(
        "Pawsh",
        Locale::En,
        Box::new(SharedTestBridge(Arc::clone(&probe))),
    );
    let pane_id = PaneId::new();
    let term_node = pane_a11y_node_id(pane_id);
    sync_root_focus_scope(&mut ctrl, Some(pane_id), Some("local — zsh"), Locale::En);
    assert_eq!(ctrl.focus_manager().focused(), Some(term_node));

    let verify_cycle_and_escape = |ctrl: &mut A11yController,
                                   expected_stops: &[A11yNodeId],
                                   scope_id: pawsh_ui::a11y::FocusScopeId,
                                   dialog_id: A11yNodeId| {
        assert!(ctrl.focus_manager().is_trapped());
        assert_eq!(ctrl.focus_manager().active_scope(), scope_id);
        assert_eq!(ctrl.focus_manager().focused(), Some(expected_stops[0]));
        // Background terminal cannot steal focus while trapped.
        assert!(!ctrl.focus_manager_mut().set_focus(term_node));

        // Forward Tab cycles through all enabled stops and wraps cleanly back to stop 0.
        for &stop in expected_stops.iter().skip(1) {
            assert_eq!(
                ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
                FocusMoveOutcome::Moved(stop)
            );
        }
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: false }),
            FocusMoveOutcome::Moved(expected_stops[0])
        );

        // Backward Shift+Tab wraps cleanly to the last enabled stop.
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Tab { shift: true }),
            FocusMoveOutcome::Moved(*expected_stops.last().expect("non-empty stops"))
        );

        ctrl.tree()
            .validate()
            .expect("tree invariants valid while modal open");

        // Escape pops the modal scope and restores exact prior terminal focus!
        assert_eq!(
            ctrl.handle_focus_key(FocusKeyEvent::Escape),
            FocusMoveOutcome::ScopePopped {
                popped: scope_id,
                restored: Some(term_node),
            }
        );
        let _ = pop_modal_scope_with_nodes(ctrl, scope_id, dialog_id);
        assert!(!ctrl.focus_manager().is_trapped());
        assert_eq!(ctrl.focus_manager().focused(), Some(term_node));
        assert_eq!(ctrl.tree().focus(), Some(term_node));
        ctrl.tree()
            .validate()
            .expect("tree invariants valid after modal close");
    };

    // 1. Preferences
    let _ = push_settings_modal_scope(&mut ctrl, Locale::En);
    verify_cycle_and_escape(
        &mut ctrl,
        &[
            A11Y_NODE_SETTINGS_NAV,
            A11Y_NODE_SETTINGS_CONTENT,
            A11Y_NODE_SETTINGS_CLOSE,
        ],
        FOCUS_SCOPE_SETTINGS,
        A11Y_NODE_SETTINGS_DIALOG,
    );

    // 2. Plugin Z5 Overlay
    let _ = push_plugin_overlay_modal_scope(&mut ctrl, "Command Palette", Locale::En);
    verify_cycle_and_escape(
        &mut ctrl,
        &[
            A11Y_NODE_PLUGIN_OVERLAY_INPUT,
            A11Y_NODE_PLUGIN_OVERLAY_LIST,
            A11Y_NODE_PLUGIN_OVERLAY_CLOSE,
        ],
        FOCUS_SCOPE_PLUGIN_OVERLAY,
        A11Y_NODE_PLUGIN_OVERLAY_DIALOG,
    );

    // 3. Close Confirm
    let _ = push_close_confirm_modal_scope(
        &mut ctrl,
        "Close Window?",
        "Don't ask again",
        "Cancel",
        "Close",
    );
    verify_cycle_and_escape(
        &mut ctrl,
        &[
            A11Y_NODE_CLOSE_CONFIRM_REMEMBER,
            A11Y_NODE_CLOSE_CONFIRM_CANCEL,
            A11Y_NODE_CLOSE_CONFIRM_CONFIRM,
        ],
        FOCUS_SCOPE_CLOSE_CONFIRM,
        A11Y_NODE_CLOSE_CONFIRM_DIALOG,
    );

    // 4. Dangerous Command Guard (enabled execute)
    let _ = push_command_guard_modal_scope(&mut ctrl, "Confirm", true, false, false, Locale::En);
    update_command_guard_modal_entries(&mut ctrl, true, false, true);
    verify_cycle_and_escape(
        &mut ctrl,
        &[
            A11Y_NODE_COMMAND_GUARD_INPUT,
            A11Y_NODE_COMMAND_GUARD_CLEAR,
            A11Y_NODE_COMMAND_GUARD_CANCEL,
            A11Y_NODE_COMMAND_GUARD_EXECUTE,
        ],
        FOCUS_SCOPE_COMMAND_GUARD,
        A11Y_NODE_COMMAND_GUARD_DIALOG,
    );

    // 5. Multi-Line Paste Confirm
    let _ = push_paste_confirm_modal_scope(&mut ctrl, Locale::En);
    verify_cycle_and_escape(
        &mut ctrl,
        &[
            A11Y_NODE_PASTE_CONFIRM_CANCEL,
            A11Y_NODE_PASTE_CONFIRM_SINGLE,
            A11Y_NODE_PASTE_CONFIRM_PASTE,
        ],
        FOCUS_SCOPE_PASTE_CONFIRM,
        A11Y_NODE_PASTE_CONFIRM_DIALOG,
    );

    // 6. Local Profile Appearance Editor
    let _ = push_profile_editor_modal_scope(
        &mut ctrl,
        "Profile Appearance",
        "Cancel",
        "Save",
        Locale::En,
    );
    verify_cycle_and_escape(
        &mut ctrl,
        &[
            A11Y_NODE_PROFILE_EDITOR_CONTENT,
            A11Y_NODE_PROFILE_EDITOR_CANCEL,
            A11Y_NODE_PROFILE_EDITOR_SAVE,
        ],
        FOCUS_SCOPE_PROFILE_EDITOR,
        A11Y_NODE_PROFILE_EDITOR_DIALOG,
    );

    // 7. Ctrl+R Command History Search
    let _ = push_history_search_modal_scope(
        &mut ctrl,
        &HistorySearchA11yLabels {
            title: "Command History",
            search_label: "Search history",
            insert_label: "Insert",
            run_label: "Run",
            delete_label: "Delete",
            close_label: "Close",
        },
        Locale::En,
    );
    verify_cycle_and_escape(
        &mut ctrl,
        &[
            A11Y_NODE_HISTORY_INPUT,
            A11Y_NODE_HISTORY_FILTERS,
            A11Y_NODE_HISTORY_LIST,
            A11Y_NODE_HISTORY_INSERT,
            A11Y_NODE_HISTORY_RUN,
            A11Y_NODE_HISTORY_DELETE,
            A11Y_NODE_HISTORY_CLOSE,
        ],
        FOCUS_SCOPE_HISTORY_SEARCH,
        A11Y_NODE_HISTORY_DIALOG,
    );

    // 8. Clear History Confirm
    let _ = push_clear_history_confirm_modal_scope(&mut ctrl, "Clear History?", "Cancel", "Clear");
    verify_cycle_and_escape(
        &mut ctrl,
        &[
            A11Y_NODE_CLEAR_HISTORY_CANCEL,
            A11Y_NODE_CLEAR_HISTORY_CONFIRM,
        ],
        FOCUS_SCOPE_CLEAR_HISTORY_CONFIRM,
        A11Y_NODE_CLEAR_HISTORY_DIALOG,
    );

    // 9. MCP Tool Approval (with checkbox enabled)
    let _ = push_mcp_approval_modal_scope(
        &mut ctrl,
        &McpApprovalA11yLabels {
            title: "MCP Approval",
            confirm_checkbox_label: "I reviewed",
            deny_label: "Deny",
            approve_label: "Approve",
        },
        true,
        false,
    );
    update_mcp_approval_modal_entries(&mut ctrl, true, true);
    verify_cycle_and_escape(
        &mut ctrl,
        &[
            A11Y_NODE_MCP_APPROVAL_CONFIRM_CHK,
            A11Y_NODE_MCP_APPROVAL_DENY,
            A11Y_NODE_MCP_APPROVAL_APPROVE,
        ],
        FOCUS_SCOPE_MCP_APPROVAL,
        A11Y_NODE_MCP_APPROVAL_DIALOG,
    );

    // 10. File Transfer Progress Modal (file select -> streaming transition)
    let xfer_labels = TransferModalA11yLabels {
        title: "Uploading Files",
        choose_files_label: "Choose Files…",
        cancel_label: "Cancel Transfer",
    };
    let _ = push_transfer_modal_scope(&mut ctrl, &xfer_labels, true);
    update_transfer_modal_entries(&mut ctrl, &xfer_labels, true);
    verify_cycle_and_escape(
        &mut ctrl,
        &[A11Y_NODE_TRANSFER_CHOOSE, A11Y_NODE_TRANSFER_CANCEL],
        FOCUS_SCOPE_TRANSFER_MODAL,
        A11Y_NODE_TRANSFER_DIALOG,
    );

    // 11. Save Launch Config Modal (P5.1)
    let _ = push_save_launch_config_modal_scope(
        &mut ctrl,
        &SaveLaunchConfigA11yLabels {
            title: "Save Launch Configuration",
            name_label: "Name",
            desc_label: "Description",
            cancel_label: "Cancel",
            submit_label: "Save",
        },
    );
    verify_cycle_and_escape(
        &mut ctrl,
        &[
            A11Y_NODE_SAVE_LAUNCH_NAME,
            A11Y_NODE_SAVE_LAUNCH_DESC,
            A11Y_NODE_SAVE_LAUNCH_CANCEL,
            A11Y_NODE_SAVE_LAUNCH_SUBMIT,
        ],
        FOCUS_SCOPE_SAVE_LAUNCH_CONFIG,
        A11Y_NODE_SAVE_LAUNCH_DIALOG,
    );

    // 12. Project Workspace Trust Modal (P5.1 — Cancel focused first for safety)
    let _ = push_workspace_trust_modal_scope(
        &mut ctrl,
        &WorkspaceTrustA11yLabels {
            title: "Trust Workspace",
            cancel_label: "Cancel",
            restricted_label: "Open Restricted",
            approve_label: "Trust & Run",
        },
    );
    verify_cycle_and_escape(
        &mut ctrl,
        &[
            A11Y_NODE_WORKSPACE_TRUST_CANCEL,
            A11Y_NODE_WORKSPACE_TRUST_RESTRICTED,
            A11Y_NODE_WORKSPACE_TRUST_APPROVE,
        ],
        FOCUS_SCOPE_WORKSPACE_TRUST,
        A11Y_NODE_WORKSPACE_TRUST_DIALOG,
    );

    // 13. Manage Launch Configs Modal (P5.1)
    let _ = push_manage_launch_configs_modal_scope(
        &mut ctrl,
        "Manage Launch Configurations",
        "Save Current",
        "Close",
    );
    verify_cycle_and_escape(
        &mut ctrl,
        &[A11Y_NODE_MANAGE_LAUNCH_SAVE, A11Y_NODE_MANAGE_LAUNCH_CLOSE],
        FOCUS_SCOPE_MANAGE_LAUNCH_CONFIGS,
        A11Y_NODE_MANAGE_LAUNCH_DIALOG,
    );

    // 14. Settings Import Preview Diff Modal (P6.4)
    let _ = push_settings_import_modal_scope(&mut ctrl, "Import Settings", "Cancel", "Apply");
    verify_cycle_and_escape(
        &mut ctrl,
        &[
            A11Y_NODE_SETTINGS_IMPORT_CANCEL,
            A11Y_NODE_SETTINGS_IMPORT_APPLY,
        ],
        FOCUS_SCOPE_SETTINGS_IMPORT,
        A11Y_NODE_SETTINGS_IMPORT_DIALOG,
    );

    // 15. Reset All Settings Confirmation Modal (P6.4)
    let _ = push_settings_reset_modal_scope(&mut ctrl, "Reset All Settings", "Cancel", "Reset");
    verify_cycle_and_escape(
        &mut ctrl,
        &[
            A11Y_NODE_SETTINGS_RESET_CANCEL,
            A11Y_NODE_SETTINGS_RESET_CONFIRM,
        ],
        FOCUS_SCOPE_SETTINGS_RESET,
        A11Y_NODE_SETTINGS_RESET_DIALOG,
    );
}

#[test]
fn p6_focus_ring_wcag_contrast_passes_across_core_and_all_14_builtin_themes_including_4_hc() {
    let base_palettes: Vec<ThemePalette> = vec![
        ThemePalette::core_default(),
        ThemePalette::core_light_default(),
        ThemePalette::core_high_contrast_dark(),
        ThemePalette::core_high_contrast_light(),
    ];

    #[cfg(feature = "plugin-themes")]
    let extra_palettes: Vec<ThemePalette> = {
        let builtins = pawsh_plugin_themes::builtins::all_builtins();
        assert_eq!(
            builtins.len(),
            14,
            "expected all 14 curated built-in themes"
        );
        let hc_ids: Vec<&str> = builtins
            .iter()
            .filter(|t| t.high_contrast)
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(
            hc_ids,
            vec![
                "pawsh-hc-dark",
                "pawsh-hc-light",
                "pawsh-hc-amber",
                "pawsh-hc-desert",
            ],
            "expected all 4 High-Contrast themes"
        );
        builtins
    };
    #[cfg(not(feature = "plugin-themes"))]
    let extra_palettes: Vec<ThemePalette> = Vec::new();

    let palettes: Vec<ThemePalette> = base_palettes.into_iter().chain(extra_palettes).collect();

    for palette in &palettes {
        let resolved = ResolvedTheme::resolve(palette, &SurfaceStyle::core_opaque());
        let comp = resolved.components;
        let min_ratio = if palette.high_contrast {
            MIN_HC_FOCUS_RING_CONTRAST
        } else {
            MIN_FOCUS_RING_CONTRAST
        };

        let surfaces = [
            ("bg", comp.bg.alpha(1.0)),
            ("surface", comp.surface.alpha(1.0)),
            ("elevated", comp.elevated.alpha(1.0)),
            ("modal_bg", comp.modal_bg.alpha(1.0)),
            ("popover_bg", comp.popover_bg.alpha(1.0)),
            (
                "control_bg",
                composite_hsla_over(comp.control_bg, comp.surface.alpha(1.0)),
            ),
        ];

        for (surface_name, surface_bg) in surfaces {
            let ring = focus_ring_style(&comp, surface_bg);
            let ratio = hsla_contrast_ratio(ring.ring_color, surface_bg);
            assert!(
                ratio >= min_ratio,
                "theme '{}' ({}) focus ring contrast {:.2} < {:.1} on {}",
                palette.id,
                if palette.high_contrast { "HC" } else { "std" },
                ratio,
                min_ratio,
                surface_name
            );

            let outline = resolve_outline_focus_ring_color(&comp, surface_bg);
            let composited_outline = composite_hsla_over(outline, surface_bg);
            let outline_ratio = hsla_contrast_ratio(composited_outline, surface_bg);
            assert!(
                outline_ratio >= min_ratio,
                "theme '{}' ({}) outline focus ring contrast {:.2} < {:.1} on {}",
                palette.id,
                if palette.high_contrast { "HC" } else { "std" },
                outline_ratio,
                min_ratio,
                surface_name
            );
        }

        // Verify interactive pawsh-components controls expose FocusableControl metadata & focus_ring.
        let btn = Button::new("audit-btn", "Run", &comp).focus_ring(true);
        assert!(btn.is_focusable());
        assert_eq!(btn.tab_index(), 0);

        let sw = Switch::new("audit-sw", true, &comp)
            .a11y_label("Visual Bell")
            .focus_ring(true);
        assert!(sw.is_focusable());

        let chk = Checkbox::new("audit-chk", true, IconName::Check, &comp)
            .a11y_label("Remember")
            .focus_ring(true);
        assert!(chk.is_focusable());

        let slider = Slider::new("audit-slider", 0.5, &comp, Rc::new(|_, _, _| {}))
            .a11y_label("Opacity")
            .focus_ring(true);
        assert!(slider.is_focusable());
        assert!(slider.a11y_props().focus_ring);

        let seg = SegmentedControl::new(
            "audit-seg",
            vec![SegmentedItem::new("A"), SegmentedItem::new("B")],
            0,
            &comp,
        )
        .focus_ring(true);
        assert!(seg.is_focusable());

        let tab = TabPill::new("audit-tab", "zsh", true, &comp).focus_ring(true);
        assert!(tab.is_focusable());

        let nav = NavRailItem::new("audit-nav", "Terminal", true, &comp).focus_ring(true);
        assert!(nav.is_focusable());

        let input = TextInput::new("audit-input", "value", &comp)
            .a11y_label("Host")
            .focus_ring(true);
        assert!(input.is_focusable());

        let modal = Modal::new("audit-modal", &comp)
            .title("Preferences")
            .focus_ring(true);
        assert!(modal.a11y_props().modal);
    }
}

#[test]
fn p6_linux_atspi_dbus_wire_framing_and_headless_degradation() {
    // 1. Bus address parsing & truthy env flags
    assert_eq!(
        parse_at_spi_bus_address("unix:path=/run/user/1000/at-spi/bus_0,guid=0123456789abcdef"),
        Some(AtSpiBusEndpoint::UnixPath(
            "/run/user/1000/at-spi/bus_0".to_string()
        ))
    );
    assert_eq!(
        parse_at_spi_bus_address("unix:abstract=/tmp/dbus-atspi%20bus,guid=fff"),
        Some(AtSpiBusEndpoint::UnixAbstract(
            "/tmp/dbus-atspi bus".to_string()
        ))
    );
    assert!(is_truthy_a11y_env("true"));
    assert!(!is_truthy_a11y_env("false"));

    // 2. SASL EXTERNAL auth + Hello + org.a11y.Bus.GetAddress wire round-trips
    assert_eq!(
        encode_sasl_external_auth(1000),
        b"\0AUTH EXTERNAL 31303030\r\n"
    );
    assert_eq!(
        parse_sasl_ok_reply("OK aabbccdd\r\n").as_deref(),
        Some("aabbccdd")
    );
    let hello = encode_dbus_hello_call(1);
    let (h_msg, h_len) = decode_dbus_message(&hello).expect("decode Hello");
    assert_eq!(h_len, hello.len());
    assert_eq!(h_msg.msg_type, DbusMessageType::MethodCall);
    assert_eq!(h_msg.member.as_deref(), Some("Hello"));

    let get_addr = encode_get_atspi_address_call(2);
    let (g_msg, g_len) = decode_dbus_message(&get_addr).expect("decode GetAddress");
    assert_eq!(g_len, get_addr.len());
    assert_eq!(g_msg.interface.as_deref(), Some("org.a11y.Bus"));
    assert_eq!(g_msg.member.as_deref(), Some("GetAddress"));

    // 3. All 8 AT-SPI2 signal types encode & decode cleanly with `siiva{sv}` signature
    let node_id = A11yNodeId(77);
    let all_signals = [
        (
            AtSpiEvent::FocusChanged {
                node_id,
                focused: true,
                label: "Terminal".to_string(),
                role: A11yRole::Terminal,
            },
            ATSPI_OBJECT_EVENT_IFACE,
            "StateChanged",
            "focused",
            1,
        ),
        (
            AtSpiEvent::TextCaretMoved {
                node_id,
                caret_offset: 25,
            },
            ATSPI_OBJECT_EVENT_IFACE,
            "TextCaretMoved",
            "",
            25,
        ),
        (
            AtSpiEvent::TextSelectionChanged {
                node_id,
                start_utf16: 3,
                end_utf16: 9,
            },
            ATSPI_OBJECT_EVENT_IFACE,
            "TextSelectionChanged",
            "",
            3,
        ),
        (
            AtSpiEvent::TextInserted {
                node_id,
                offset: 5,
                text: "hello world".to_string(),
            },
            ATSPI_OBJECT_EVENT_IFACE,
            "TextChanged",
            "insert",
            5,
        ),
        (
            AtSpiEvent::Announcement {
                message: "Ready".to_string(),
                politeness: A11yLivePoliteness::Polite,
            },
            ATSPI_OBJECT_EVENT_IFACE,
            "Announcement",
            "",
            ATSPI_LIVE_POLITE,
        ),
        (
            AtSpiEvent::Announcement {
                message: "Error!".to_string(),
                politeness: A11yLivePoliteness::Assertive,
            },
            ATSPI_OBJECT_EVENT_IFACE,
            "Announcement",
            "",
            ATSPI_LIVE_ASSERTIVE,
        ),
        (
            AtSpiEvent::WindowActivate {
                title: "Pawsh".to_string(),
            },
            ATSPI_WINDOW_EVENT_IFACE,
            "Activate",
            "",
            0,
        ),
        (
            AtSpiEvent::ChildrenChanged {
                parent_id: A11yNodeId::ROOT,
                added: true,
                child_index: 1,
                child_id: node_id,
            },
            ATSPI_OBJECT_EVENT_IFACE,
            "ChildrenChanged",
            "add",
            1,
        ),
        (
            AtSpiEvent::PropertyChange {
                node_id,
                property: "accessible-name",
                value: "prod-api".to_string(),
            },
            ATSPI_OBJECT_EVENT_IFACE,
            "PropertyChange",
            "accessible-name",
            0,
        ),
    ];

    for (idx, (ev, iface, member, detail, d1)) in all_signals.into_iter().enumerate() {
        let serial = u32::try_from(idx + 10).unwrap_or(10);
        let bytes = ev.encode_dbus_signal(serial);
        let (decoded, consumed) = decode_dbus_message(&bytes).expect("decode signal");
        assert_eq!(consumed, bytes.len());
        assert_eq!(decoded.msg_type, DbusMessageType::Signal);
        assert_eq!(decoded.interface.as_deref(), Some(iface));
        assert_eq!(decoded.member.as_deref(), Some(member));
        assert_eq!(decoded.signature.as_deref(), Some("siiva{sv}"));
        let (parsed_detail, parsed_d1, _, _) =
            decoded.parse_atspi_signal_body().expect("parse body");
        assert_eq!(parsed_detail, detail);
        assert_eq!(parsed_d1, d1);
    }

    // 4. Every A11yRole maps cleanly to a non-zero AT-SPI2 role ID and AtSpiNodeProperties.
    let all_roles = [
        A11yRole::Window,
        A11yRole::Terminal,
        A11yRole::Document,
        A11yRole::Dialog,
        A11yRole::Navigation,
        A11yRole::Toolbar,
        A11yRole::TabList,
        A11yRole::Tab,
        A11yRole::Button,
        A11yRole::TextField,
        A11yRole::Checkbox,
        A11yRole::List,
        A11yRole::ListItem,
        A11yRole::Status,
        A11yRole::Alert,
        A11yRole::LiveRegion,
        A11yRole::Region,
    ];
    for role in all_roles {
        assert!(map_atspi_role(role) > 0);
        let mut node = A11yNode::new(node_id, role, "label");
        node.parent = Some(A11yNodeId(400));
        let props = AtSpiNodeProperties::from_node(&node);
        assert_eq!(props.role_id, map_atspi_role(role));
        assert_eq!(props.parent_id, Some(A11yNodeId(400)));
    }

    // 4b. Untrusted D-Bus headers claiming oversized body/fields must be rejected immediately.
    let mut bad_body_hdr = [0u8; 16];
    bad_body_hdr[0] = b'l';
    bad_body_hdr[1] = DbusMessageType::MethodReturn as u8;
    bad_body_hdr[3] = 1;
    bad_body_hdr[4..8].copy_from_slice(
        &u32::try_from(MAX_DBUS_MESSAGE_BYTES)
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    bad_body_hdr[8..12].copy_from_slice(&1u32.to_le_bytes());
    assert!(matches!(
        decode_dbus_message(&bad_body_hdr),
        Err(DbusWireError::FrameTooLarge(n)) if n > MAX_DBUS_MESSAGE_BYTES
    ));
    let mut bad_fields_hdr = [0u8; 16];
    bad_fields_hdr[0] = b'l';
    bad_fields_hdr[1] = DbusMessageType::Signal as u8;
    bad_fields_hdr[3] = 1;
    bad_fields_hdr[8..12].copy_from_slice(&1u32.to_le_bytes());
    bad_fields_hdr[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        decode_dbus_message(&bad_fields_hdr),
        Err(DbusWireError::FrameTooLarge(_) | DbusWireError::MalformedHeader(_))
    ));

    // 5. Native OS bridge degrades gracefully without panicking or blocking in headless CI.
    let native = create_platform_bridge();
    native.notify_window_activated("Pawsh");
    native.notify_caret_moved(node_id, 12);
    native.notify_text_inserted(node_id, 12, "output");
    native.notify_text_selection_changed(node_id, 0, 6);
    native.announce(&A11yAnnouncement {
        message: "Headless check".to_string(),
        politeness: A11yLivePoliteness::Polite,
        timestamp_ms: 1,
    });
}
