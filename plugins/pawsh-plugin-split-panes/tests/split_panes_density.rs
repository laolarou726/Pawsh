//! High-density layout, spatial navigation, resize clamping, rotation, swap, break-to-tab,
//! drag-ratio math, and command-dispatch tests for `pawsh-plugin-split-panes`.

use gpui_kit::{Bounds, point, px, size};
use pawsh_core::{
    ConnectionState, LOCAL_TRANSPORT_ID, LayoutNode, PaneId, SessionId, SpatialDirection,
    SplitDirection, TabId,
};
use pawsh_plugin_api::{CommandId, HostAction};
use pawsh_plugin_split_panes::layout::{compute_drag_ratio, tab_pane_badge_text};
use pawsh_plugin_split_panes::{
    ALL_COMMAND_IDS, CMD_BREAK_TO_TAB, CMD_CLOSE_PANE, CMD_EQUALIZE, CMD_FOCUS_DOWN,
    CMD_FOCUS_LEFT, CMD_FOCUS_NEXT, CMD_FOCUS_PREV, CMD_FOCUS_RIGHT, CMD_FOCUS_UP, CMD_RESIZE_DOWN,
    CMD_RESIZE_LEFT, CMD_RESIZE_RIGHT, CMD_RESIZE_UP, CMD_ROTATE_CCW, CMD_ROTATE_CW,
    CMD_SPLIT_DOWN, CMD_SPLIT_RIGHT, CMD_SWAP_DOWN, CMD_SWAP_LEFT, CMD_SWAP_NEXT, CMD_SWAP_RIGHT,
    CMD_SWAP_UP, CMD_TOGGLE_ZOOM, DEFAULT_RESIZE_STEP, SplitLayoutOutcome, SplitPanesUiPlugin,
    apply_layout_command, break_pane_to_tab, equalize_panes, focus_pane_in_direction,
    resize_pane_along_axis, resize_pane_in_direction, rotate_panes_clockwise,
    rotate_panes_counter_clockwise, swap_pane_in_direction, swap_pane_next,
};
use pawsh_ui::ActiveSessionSummary;

fn make_2x2_grid() -> (LayoutNode, [PaneId; 4], [SessionId; 4]) {
    let p = [PaneId::new(), PaneId::new(), PaneId::new(), PaneId::new()];
    let s = [
        SessionId::new(),
        SessionId::new(),
        SessionId::new(),
        SessionId::new(),
    ];
    let mut tree = LayoutNode::leaf(p[0], s[0]);
    assert!(tree.split_pane(p[0], SplitDirection::Horizontal, p[1], s[1]));
    assert!(tree.split_pane(p[0], SplitDirection::Vertical, p[2], s[2]));
    assert!(tree.split_pane(p[1], SplitDirection::Vertical, p[3], s[3]));
    (tree, p, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_drag_ratio_clamps_bounds_and_rejects_degenerate_extents() {
        let bounds = Bounds::new(point(px(100.0), px(50.0)), size(px(400.0), px(200.0)));

        // Midpoints -> 0.5
        let h_mid = compute_drag_ratio(
            SplitDirection::Horizontal,
            point(px(300.0), px(150.0)),
            bounds,
        )
        .expect("valid horizontal ratio");
        assert!((h_mid - 0.5).abs() < 1e-5);

        let v_mid = compute_drag_ratio(
            SplitDirection::Vertical,
            point(px(300.0), px(150.0)),
            bounds,
        )
        .expect("valid vertical ratio");
        assert!((v_mid - 0.5).abs() < 1e-5);

        // Extreme positions clamp cleanly to [MIN_RATIO, MAX_RATIO].
        let h_min = compute_drag_ratio(
            SplitDirection::Horizontal,
            point(px(-500.0), px(0.0)),
            bounds,
        )
        .expect("clamped min");
        assert_eq!(h_min, LayoutNode::MIN_RATIO);

        let h_max = compute_drag_ratio(
            SplitDirection::Horizontal,
            point(px(9999.0), px(0.0)),
            bounds,
        )
        .expect("clamped max");
        assert_eq!(h_max, LayoutNode::MAX_RATIO);

        // Zero or tiny container bounds return None safely.
        let tiny = Bounds::new(point(px(0.0), px(0.0)), size(px(0.5), px(0.5)));
        assert_eq!(
            compute_drag_ratio(SplitDirection::Horizontal, point(px(0.2), px(0.2)), tiny),
            None
        );
        assert_eq!(
            compute_drag_ratio(SplitDirection::Vertical, point(px(0.2), px(0.2)), tiny),
            None
        );
    }

    #[test]
    fn tab_pane_badge_text_boundary_values() {
        assert_eq!(tab_pane_badge_text(0), None);
        assert_eq!(tab_pane_badge_text(1), None);
        assert_eq!(tab_pane_badge_text(2).as_deref(), Some("2"));
        assert_eq!(tab_pane_badge_text(12).as_deref(), Some("12"));
    }

    #[test]
    fn resize_equalize_and_clamping_across_nested_splits() {
        let (mut tree, p, _) = make_2x2_grid();

        // Repeatedly resize p0 rightward -> saturates cleanly at MAX_RATIO.
        for _ in 0..20 {
            let _ = resize_pane_in_direction(
                &mut tree,
                p[0],
                SpatialDirection::Right,
                DEFAULT_RESIZE_STEP,
            );
        }
        let res = resize_pane_along_axis(&mut tree, p[0], SplitDirection::Vertical, 0.25);
        assert_ne!(res.len(), 0);

        // Equalize restores all split ratios cleanly to 0.5.
        let updates = equalize_panes(&mut tree);
        assert_ne!(updates.len(), 0);
        for u in &updates {
            assert!((u.ratio - 0.5).abs() < 1e-5);
        }
        // Second equalize on already-equalized tree returns no redundant updates.
        assert_eq!(equalize_panes(&mut tree).len(), 0);
    }

    #[test]
    fn swap_rotate_and_break_pane_to_tab_preserve_all_sessions() {
        let (mut tree, p, s) = make_2x2_grid();

        // Directional swap p0 <-> p1 exchanges their sessions in-place.
        assert!(swap_pane_in_direction(&mut tree, p[0], SpatialDirection::Right).is_some());
        assert_eq!(
            focus_pane_in_direction(&tree, p[1], SpatialDirection::Right),
            Some(p[0])
        );

        // Swap next and clockwise / counter-clockwise rotations preserve pane count & sessions.
        let before_count = tree.pane_count();
        assert!(swap_pane_next(&mut tree, p[0]).is_some());
        assert!(rotate_panes_clockwise(&mut tree));
        assert!(rotate_panes_counter_clockwise(&mut tree));
        assert_eq!(tree.pane_count(), before_count);
        for (pane_id, sess_id) in p.iter().zip(s.iter()) {
            assert_eq!(tree.session_for_pane(*pane_id), Some(*sess_id));
        }

        // Single-pane tree cannot break to tab.
        let single_id = PaneId::new();
        let single = LayoutNode::leaf(single_id, SessionId::new());
        let _ = break_pane_to_tab(single, single_id).expect_err("single pane cannot break to tab");

        // Multi-pane tree breaks p3 cleanly and shrinks pane count by 1.
        let (extracted, remaining) =
            break_pane_to_tab(tree, p[3]).expect("multi-pane break must succeed");
        assert_eq!(extracted.pane_id, p[3]);
        assert_eq!(extracted.session_id, s[3]);
        assert_eq!(remaining.pane_count(), 3);
        assert_eq!(remaining.session_for_pane(p[3]), None);
    }

    #[test]
    fn apply_layout_command_and_dispatch_cover_all_commands_gracefully() {
        let (mut tree, p, s) = make_2x2_grid();
        let tab = TabId::new();
        let sessions: Vec<ActiveSessionSummary> = p
            .iter()
            .zip(s.iter())
            .enumerate()
            .map(|(idx, (&pane_id, &session_id))| ActiveSessionSummary {
                tab_id: tab,
                pane_id,
                session_id,
                transport_id: LOCAL_TRANSPORT_ID.to_string(),
                icon_path: None,
                title: format!("pane-{idx}"),
                subtitle: "Local".to_string(),
                connection_state: ConnectionState::Connected,
                is_active: idx == 0,
            })
            .collect();

        assert_eq!(ALL_COMMAND_IDS.len(), 23);
        for cmd in [
            CMD_FOCUS_RIGHT,
            CMD_FOCUS_DOWN,
            CMD_FOCUS_LEFT,
            CMD_FOCUS_UP,
            CMD_RESIZE_RIGHT,
            CMD_RESIZE_DOWN,
            CMD_RESIZE_LEFT,
            CMD_RESIZE_UP,
            CMD_EQUALIZE,
            CMD_SWAP_NEXT,
            CMD_SWAP_RIGHT,
            CMD_SWAP_DOWN,
            CMD_SWAP_LEFT,
            CMD_SWAP_UP,
            CMD_ROTATE_CW,
            CMD_ROTATE_CCW,
            CMD_BREAK_TO_TAB,
        ] {
            let mut cloned = tree.clone();
            let outcome = apply_layout_command(&mut cloned, p[0], &CommandId::from(cmd));
            if matches!(cmd, CMD_FOCUS_RIGHT | CMD_FOCUS_DOWN) {
                assert!(matches!(outcome, Some(SplitLayoutOutcome::Focused(_))));
            }
        }

        // Dispatch with None active_pane never panics and returns empty for pane-targeted commands.
        for cmd in [CMD_TOGGLE_ZOOM, CMD_CLOSE_PANE, CMD_FOCUS_RIGHT] {
            assert!(
                SplitPanesUiPlugin::dispatch_command_with_layout(
                    &CommandId::from(cmd),
                    tab,
                    None,
                    &sessions,
                    Some(&tree),
                )
                .is_empty()
            );
        }

        // Split right / split down / focus next / focus prev dispatch exact HostActions.
        assert!(matches!(
            SplitPanesUiPlugin::dispatch_command(
                &CommandId::from(CMD_SPLIT_RIGHT),
                tab,
                Some(p[0]),
                &sessions
            )[..],
            [HostAction::SplitActive {
                direction: SplitDirection::Horizontal,
                target: None
            }]
        ));
        assert!(matches!(
            SplitPanesUiPlugin::dispatch_command(
                &CommandId::from(CMD_SPLIT_DOWN),
                tab,
                Some(p[0]),
                &sessions
            )[..],
            [HostAction::SplitActive {
                direction: SplitDirection::Vertical,
                target: None
            }]
        ));
        assert_eq!(
            SplitPanesUiPlugin::dispatch_command(
                &CommandId::from(CMD_FOCUS_NEXT),
                tab,
                Some(p[0]),
                &sessions
            )
            .len(),
            1
        );
        assert_eq!(
            SplitPanesUiPlugin::dispatch_command(
                &CommandId::from(CMD_FOCUS_PREV),
                tab,
                Some(p[0]),
                &sessions
            )
            .len(),
            1
        );

        // Unknown command returns empty cleanly.
        assert!(
            SplitPanesUiPlugin::dispatch_command_with_layout(
                &CommandId::from("split.unknown"),
                tab,
                Some(p[0]),
                &sessions,
                Some(&tree),
            )
            .is_empty()
        );
        let _ = &mut tree;
    }
}
