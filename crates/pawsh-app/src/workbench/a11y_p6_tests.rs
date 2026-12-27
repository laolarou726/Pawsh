//! Live GPUI workbench keyboard-navigation & focus-ring regression tests for Phase 6.6.

use super::PawshWorkbench;
use super::a11y::{
    A11Y_NODE_PASTE_CONFIRM_CANCEL, A11Y_NODE_PROFILE_EDITOR_CANCEL,
    A11Y_NODE_PROFILE_EDITOR_CONTENT, A11Y_NODE_PROFILE_EDITOR_SAVE, A11Y_NODE_SETTINGS_CLOSE,
    A11Y_NODE_SETTINGS_NAV, FOCUS_SCOPE_PROFILE_EDITOR, pane_a11y_node_id,
};
use gpui_kit::{AppContext as _, Keystroke, px, size};

#[gpui_kit::test]
fn p6_live_workbench_preferences_nav_arrows_close_activation_and_paste_cancel_enter(
    cx: &mut gpui_kit::TestAppContext,
) {
    let mut pane_2_id = None;
    let win = cx.open_window(size(px(1024.0), px(700.0)), |window, cx| {
        let (wb, _p1, _s1, p2, _s2) = PawshWorkbench::new_split_for_test(window, cx);
        wb.layout.focus_handle.focus(window, cx);
        pane_2_id = Some(p2);
        wb
    });
    let pane_2 = pane_2_id.expect("pane_2");
    let pane_2_node = pane_a11y_node_id(pane_2);
    cx.run_until_parked();

    // 1. Preferences modal: Arrow Down on NAV switches tab; Tab -> Tab -> Enter on CLOSE closes Preferences!
    win.update(cx, |wb, _, cx| {
        wb.set_settings_open(true, cx);
        assert_eq!(
            wb.overlays.a11y.focus_manager().focused(),
            Some(A11Y_NODE_SETTINGS_NAV)
        );
    })
    .expect("open settings");

    let initial_tab = win
        .update(cx, |wb, _, _| wb.state.active_settings_tab.clone())
        .expect("read initial tab");
    assert!(
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse("down").expect("down"), cx)
        })
        .expect("dispatch down")
    );
    let next_tab = win
        .update(cx, |wb, _, _| wb.state.active_settings_tab.clone())
        .expect("read next tab");
    assert_ne!(
        next_tab, initial_tab,
        "Down arrow on focused Preferences nav rail must switch active settings tab"
    );

    // Tab twice to reach Close button, then press Enter to close Preferences and restore terminal focus!
    for _ in 0..2 {
        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("tab").expect("tab"), cx)
            })
            .expect("dispatch tab")
        );
    }
    win.update(cx, |wb, _, _| {
        assert_eq!(
            wb.overlays.a11y.focus_manager().focused(),
            Some(A11Y_NODE_SETTINGS_CLOSE)
        );
    })
    .expect("verify close focused");
    assert!(
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx)
        })
        .expect("dispatch enter on close")
    );
    win.update(cx, |wb, _, _| {
        assert!(!wb.state.settings_open);
        assert!(!wb.overlays.a11y.focus_manager().is_trapped());
        assert_eq!(
            wb.overlays.a11y.focus_manager().focused(),
            Some(pane_2_node)
        );
    })
    .expect("verify settings closed and terminal restored");

    // 2. Profile Editor modal: Tab cycles Content -> Cancel -> Save -> Content with synced visible
    //    focus ring; Enter on Cancel closes and restores focus cleanly!
    let first_profile_id: Option<String> = win
        .update(cx, |wb, _, _| {
            wb.state
                .local_profiles
                .profiles
                .first()
                .map(|p| p.id.clone())
        })
        .expect("read local profiles");
    if let Some(pid) = first_profile_id {
        win.update(cx, |wb, _, cx| {
            wb.open_profile_appearance_editor(&pid, cx);
            assert!(wb.overlays.profile_editor.is_some());
            assert_eq!(
                wb.overlays.a11y.focus_manager().active_scope(),
                FOCUS_SCOPE_PROFILE_EDITOR
            );
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(A11Y_NODE_PROFILE_EDITOR_CONTENT)
            );
        })
        .expect("open profile editor");

        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("tab").expect("tab"), cx)
            })
            .expect("tab to cancel")
        );
        win.update(cx, |wb, _, _| {
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(A11Y_NODE_PROFILE_EDITOR_CANCEL)
            );
            assert_eq!(
                wb.overlays
                    .profile_editor
                    .as_ref()
                    .and_then(|e| e.focused_a11y_node),
                Some(A11Y_NODE_PROFILE_EDITOR_CANCEL)
            );
        })
        .expect("verify profile editor cancel focused");

        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("tab").expect("tab"), cx)
            })
            .expect("tab to save")
        );
        win.update(cx, |wb, _, _| {
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(A11Y_NODE_PROFILE_EDITOR_SAVE)
            );
        })
        .expect("verify profile editor save focused");

        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("shift-tab").expect("shift-tab"), cx)
            })
            .expect("shift-tab back to cancel")
        );
        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx)
            })
            .expect("enter on cancel")
        );
        win.update(cx, |wb, _, _| {
            assert!(wb.overlays.profile_editor.is_none());
            assert!(!wb.overlays.a11y.focus_manager().is_trapped());
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(pane_2_node)
            );
        })
        .expect("verify profile editor closed and focus restored");
    }

    // 3. Multi-line paste confirmation: initial focus is Cancel; pressing Enter MUST cancel (not paste)!
    win.update(cx, |wb, _, cx| {
        let pane = wb.sessions.pane_views[&pane_2].clone();
        pane.update(cx, |p, cx| {
            p.paste_text("line1\nline2\n".to_string(), cx);
            assert!(p.has_pending_paste());
        });
    })
    .expect("open paste confirm");
    cx.run_until_parked();
    win.update(cx, |wb, _, _| {
        assert_eq!(
            wb.overlays.a11y.focus_manager().focused(),
            Some(A11Y_NODE_PASTE_CONFIRM_CANCEL)
        );
    })
    .expect("cancel initially focused");
    assert!(
        cx.update_window(win.into(), |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx)
        })
        .expect("dispatch enter on cancel")
    );
    cx.run_until_parked();
    win.update(cx, |wb, _, cx| {
        assert!(!wb.sessions.pane_views[&pane_2].read(cx).has_pending_paste());
        assert!(!wb.overlays.a11y.focus_manager().is_trapped());
        assert_eq!(
            wb.overlays.a11y.focus_manager().focused(),
            Some(pane_2_node)
        );
    })
    .expect("paste canceled and focus restored");
}
