//! Unit and headless GPUI tests for [`TerminalPaneView`] overlays, input, mouse, scroll, and context menu.

use super::context_menu::{
    context_menu_anchor_edge, context_menu_dimensions, should_sync_context_menu_backdrop_blur,
};
use super::mouse::click_to_move_cursor_eligible;
use super::*;
use gpui_kit::{ClipboardItem, MouseDownEvent, MouseMoveEvent, MouseUpEvent};
use pawsh_config::ClickToMoveCursorMode;
use pawsh_core::{
    CommandBlockId, CommandBlockState, CommandBlockVisualSpan, TerminalKeyEvent,
    TerminalProtocolEvent,
};
use pawsh_motion::{PopoverEdge, PresencePhase};
use pawsh_term::ViSearchDirection;
use pawsh_ui::UiScale;
use std::sync::atomic::Ordering;

fn sample_span(id: u64, top: u16, bottom: u16, collapsed: bool) -> CommandBlockVisualSpan {
    CommandBlockVisualSpan {
        id: CommandBlockId(id),
        start_row: top,
        end_row: bottom,
        state: CommandBlockState::Finished { exit_code: Some(0) },
        duration_ms: Some(12),
        started_at_unix_ms: 0,
        collapsed,
        hidden_lines: if collapsed { 5 } else { 0 },
        command_preview: Arc::from("ls -la"),
        clipped_top: false,
        header_in_overscan_top: false,
        clipped_bottom: false,
    }
}

#[test]
fn visible_blocks_fingerprint_tracks_scroll_collapse_and_empty_transitions() {
    assert_eq!(visible_blocks_fingerprint(&[]), 0);

    let a = vec![sample_span(1, 0, 4, false)];
    let fp_a = visible_blocks_fingerprint(&a);
    assert_ne!(fp_a, 0);

    // Clipping flags affect fingerprint so header hide/overscan transitions sync immediately.
    let mut clipped = sample_span(1, 0, 4, false);
    clipped.clipped_top = true;
    assert_ne!(visible_blocks_fingerprint(&[clipped]), fp_a);

    // Changing started_at_unix_ms changes fingerprint so block timestamp updates sync immediately.
    let mut shifted_ts = sample_span(1, 0, 4, false);
    shifted_ts.started_at_unix_ms = 1_700_000_005_000;
    assert_ne!(visible_blocks_fingerprint(&[shifted_ts]), fp_a);

    // Scrolling shifts rows -> fingerprint changes!
    let scrolled = vec![sample_span(1, 1, 5, false)];
    let fp_scrolled = visible_blocks_fingerprint(&scrolled);
    assert_ne!(fp_scrolled, fp_a);

    // Collapsing changes fingerprint!
    let collapsed = vec![sample_span(1, 1, 1, true)];
    let fp_collapsed = visible_blocks_fingerprint(&collapsed);
    assert_ne!(fp_collapsed, fp_scrolled);

    // Scrolling completely out of view returns to 0 -> triggers ghost-overlay cleanup!
    assert_eq!(visible_blocks_fingerprint(&[]), 0);
}

#[test]
fn effective_blink_style_and_tick_respect_motion_policy() {
    let balanced = MotionPolicy::balanced();
    assert_eq!(
        resolve_effective_blink_style(true, CursorBlinkStyle::SmoothFade, &balanced, false),
        CursorBlinkStyle::SmoothFade
    );
    assert_eq!(
        resolve_effective_blink_style(true, CursorBlinkStyle::Pulse, &balanced, false),
        CursorBlinkStyle::Pulse
    );
    assert_eq!(
        resolve_cursor_tick_interval(CursorBlinkStyle::SmoothFade, 530, &balanced),
        Some(Duration::from_millis(33))
    );

    // Low-End & Minimal disable smooth cursor breathing -> SmoothFade/Pulse downgrade to StepBlink!
    for preset in [
        pawsh_motion::MotionPreset::LowEnd,
        pawsh_motion::MotionPreset::Minimal,
    ] {
        let mut custom = pawsh_motion::MotionSettings::from_preset(preset);
        custom.smooth_cursor_breathing = true;
        let policy = MotionPolicy::from_settings(&custom, false);
        assert_eq!(
            resolve_effective_blink_style(true, CursorBlinkStyle::SmoothFade, &policy, false),
            CursorBlinkStyle::StepBlink
        );
        assert_eq!(
            resolve_effective_blink_style(true, CursorBlinkStyle::Pulse, &policy, false),
            CursorBlinkStyle::StepBlink
        );
    }
    let low_end = MotionPolicy::low_end();
    assert!(!low_end.allows_smooth_cursor());
    assert!(!low_end.effective_reduced_motion);
    assert_eq!(
        resolve_effective_blink_style(true, CursorBlinkStyle::SmoothFade, &low_end, false),
        CursorBlinkStyle::StepBlink
    );
    assert_eq!(
        resolve_effective_blink_style(true, CursorBlinkStyle::Pulse, &low_end, false),
        CursorBlinkStyle::StepBlink
    );
    assert_eq!(
        resolve_cursor_tick_interval(CursorBlinkStyle::StepBlink, 530, &low_end),
        Some(Duration::from_millis(530))
    );

    // FPS cap (e.g. 20 FPS -> 50ms) slows down smooth cursor tick when smooth cursor is on.
    let mut settings =
        pawsh_motion::MotionSettings::from_preset(pawsh_motion::MotionPreset::Balanced);
    settings.max_fps = Some(20);
    settings.smooth_cursor_breathing = true;
    let capped = MotionPolicy::from_settings(&settings, false);
    assert_eq!(
        resolve_cursor_tick_interval(CursorBlinkStyle::SmoothFade, 530, &capped),
        Some(Duration::from_millis(50))
    );

    // Instant / Off / reduce_motion -> locks to Solid (0 timers).
    let off = MotionPolicy::instant();
    assert_eq!(
        resolve_effective_blink_style(true, CursorBlinkStyle::SmoothFade, &off, false),
        CursorBlinkStyle::Solid
    );
    assert_eq!(
        resolve_effective_blink_style(true, CursorBlinkStyle::StepBlink, &off, false),
        CursorBlinkStyle::Solid
    );
    assert_eq!(
        resolve_effective_blink_style(true, CursorBlinkStyle::Pulse, &balanced, true),
        CursorBlinkStyle::Solid
    );
    assert_eq!(
        resolve_cursor_tick_interval(CursorBlinkStyle::Solid, 530, &off),
        None
    );
}

#[test]
fn scrollbar_target_auto_fades_on_balanced_and_stays_static_5px_on_low_end_and_off() {
    let balanced = MotionPolicy::balanced();
    let low_end = MotionPolicy::low_end();
    let off = MotionPolicy::instant();

    // No scrollback history -> hidden.
    assert_eq!(
        compute_scrollbar_target(0, 0, false, false, false, &balanced, false),
        (0.0, 4.0)
    );
    // Idle at bottom on Balanced -> auto-faded.
    assert_eq!(
        compute_scrollbar_target(200, 0, false, false, false, &balanced, false),
        (0.0, 4.0)
    );
    // Recently scrolled on Balanced -> visible thin 4px bar.
    assert_eq!(
        compute_scrollbar_target(200, 0, false, false, true, &balanced, false),
        (1.0, 4.0)
    );
    // Scrolled back (display_offset > 0) -> stays visible even when idle.
    assert_eq!(
        compute_scrollbar_target(200, 12, false, false, false, &balanced, false),
        (1.0, 4.0)
    );
    // Hovered or dragging -> widens to 7px and stays visible.
    assert_eq!(
        compute_scrollbar_target(200, 0, true, false, false, &balanced, false),
        (1.0, 7.0)
    );
    assert_eq!(
        compute_scrollbar_target(200, 0, false, true, false, &balanced, false),
        (1.0, 7.0)
    );
    // Low-End / Off / reduce_motion -> static crisp 5px bar.
    assert_eq!(
        compute_scrollbar_target(200, 0, false, false, false, &low_end, false),
        (1.0, 5.0)
    );
    assert_eq!(
        compute_scrollbar_target(200, 0, true, false, false, &off, false),
        (1.0, 5.0)
    );
    assert_eq!(
        compute_scrollbar_target(200, 0, true, false, false, &balanced, true),
        (1.0, 5.0)
    );
}

#[test]
fn smooth_scroll_line_offset_and_hit_test_math_match_policy() {
    // Balanced / Ultra allow smooth scrolling; Low-End / Minimal / Off do not.
    assert!(MotionPolicy::ultra().allows_smooth_scrolling());
    assert!(MotionPolicy::balanced().allows_smooth_scrolling());
    assert!(!MotionPolicy::low_end().allows_smooth_scrolling());
    assert!(!MotionPolicy::minimal().allows_smooth_scrolling());
    assert!(!MotionPolicy::instant().allows_smooth_scrolling());

    // Sub-pixel pixel_to_cell inverse: when scrolled by +9px (half of 18px line height),
    // subtracting scroll_offset_y maps the shifted row back to row 0.
    let metrics = CellMetrics {
        cell_width: 9.0,
        line_height: 18.0,
        font_size: 14.0,
    };
    let padding = 6.0;
    let scroll_offset_y = 9.0;
    let local_on_row0 = point(px(padding + 2.0), px(padding + scroll_offset_y + 2.0));
    let adjusted = point(local_on_row0.x, local_on_row0.y - px(scroll_offset_y));
    assert_eq!(pixel_to_cell(adjusted, metrics, padding, 80, 24), (0, 0));

    let local_on_row1 = point(
        px(padding + 10.0),
        px(padding + scroll_offset_y + metrics.line_height + 2.0),
    );
    let adjusted_row1 = point(local_on_row1.x, local_on_row1.y - px(scroll_offset_y));
    assert_eq!(
        pixel_to_cell(adjusted_row1, metrics, padding, 80, 24),
        (1, 1)
    );
}

#[test]
fn context_menu_backdrop_blur_sync_triggers_only_when_menu_open_and_acrylic_enabled() {
    assert!(!should_sync_context_menu_backdrop_blur(false, false));
    assert!(!should_sync_context_menu_backdrop_blur(false, true));
    assert!(!should_sync_context_menu_backdrop_blur(true, false));
    assert!(should_sync_context_menu_backdrop_blur(true, true));
}

#[test]
fn resolve_vi_key_event_preserves_shifted_punctuation_and_ctrl_chords() {
    // `$` normalized by keystroke_to_terminal_key_event -> Char('4') + SHIFT + shifted_key('$')
    let dollar = TerminalKeyEvent::press(KeyCode::Char('4'), TermModifiers::SHIFT)
        .with_shifted_key('$')
        .with_text("$");
    assert_eq!(
        resolve_vi_key_event(&dollar),
        (KeyCode::Char('$'), TermModifiers::empty())
    );

    // `?` with shifted_key only (no text) -> Char('?') with SHIFT cleared
    let question =
        TerminalKeyEvent::press(KeyCode::Char('/'), TermModifiers::SHIFT).with_shifted_key('?');
    assert_eq!(
        resolve_vi_key_event(&question),
        (KeyCode::Char('?'), TermModifiers::empty())
    );

    // `^` with text only (no shifted_key) -> Char('^') with SHIFT cleared
    let caret = TerminalKeyEvent::press(KeyCode::Char('6'), TermModifiers::SHIFT).with_text("^");
    assert_eq!(
        resolve_vi_key_event(&caret),
        (KeyCode::Char('^'), TermModifiers::empty())
    );

    // Uppercase letter without shifted_key or text still uppercases
    let shift_g = TerminalKeyEvent::press(KeyCode::Char('g'), TermModifiers::SHIFT);
    assert_eq!(
        resolve_vi_key_event(&shift_g),
        (KeyCode::Char('G'), TermModifiers::empty())
    );

    // Unshifted digit stays digit even if alternate shifted_key metadata is present
    let digit_4 =
        TerminalKeyEvent::press(KeyCode::Char('4'), TermModifiers::empty()).with_shifted_key('$');
    assert_eq!(
        resolve_vi_key_event(&digit_4),
        (KeyCode::Char('4'), TermModifiers::empty())
    );

    // Ctrl chords pass through untouched
    let ctrl_v = TerminalKeyEvent::press(KeyCode::Char('v'), TermModifiers::CTRL);
    assert_eq!(
        resolve_vi_key_event(&ctrl_v),
        (KeyCode::Char('v'), TermModifiers::CTRL)
    );

    // Non-char keys pass through untouched
    let shift_enter = TerminalKeyEvent::press(KeyCode::Enter, TermModifiers::SHIFT);
    assert_eq!(
        resolve_vi_key_event(&shift_enter),
        (KeyCode::Enter, TermModifiers::SHIFT)
    );
}

#[gpui_kit::test]
fn pane_handles_key_event_paste_modal_editing_and_vi_shifted_punctuation(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::{Keystroke, size};
    use parking_lot::Mutex;
    use pawsh_core::{
        LocalShellConfig, SessionControlEvent, SessionTarget, SessionTransport, TransportError,
        TransportStreams,
    };
    use pawsh_term::worker::WorkerConfig;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::AtomicU64;
    use tokio::sync::mpsc;

    struct CaptureTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<bytes::Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
        writes: Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl SessionTransport for CaptureTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }
        fn target(&self) -> &SessionTarget {
            &self.target
        }
        fn start<'life0, 'async_trait>(
            &'life0 mut self,
            _initial_size: TerminalSize,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            let out_rx = self.out_rx.lock().take();
            let ctrl_rx = self.ctrl_rx.lock().take();
            Box::pin(async move {
                Ok(TransportStreams {
                    output_rx: out_rx.ok_or(TransportError::Closed)?,
                    control_rx: ctrl_rx.ok_or(TransportError::Closed)?,
                })
            })
        }
        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            self.writes.lock().push(data.to_vec());
            Box::pin(async { Ok(()) })
        }
        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _size: TerminalSize,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
    }

    fn key_down(key: &str, key_char: Option<&str>, ctrl: bool, shift: bool) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke {
                modifiers: gpui_kit::Modifiers {
                    control: ctrl,
                    alt: false,
                    shift,
                    platform: false,
                    function: false,
                },
                key: key.to_string(),
                key_char: key_char.map(str::to_string),
            },
            is_held: false,
            prefer_character_input: false,
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio runtime");

    let sid = SessionId::new();
    let pid = PaneId::new();
    let (out_tx, out_rx) = mpsc::channel(16);
    let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
    let writes: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let transport = Box::new(CaptureTransport {
        session_id: sid,
        target: SessionTarget::local(&LocalShellConfig::default()),
        out_rx: Mutex::new(Some(out_rx)),
        ctrl_rx: Mutex::new(Some(ctrl_rx)),
        writes: Arc::clone(&writes),
    });
    let (event_tx, _event_rx) = mpsc::unbounded_channel();
    let dirty_notify = Arc::new(Notify::new());
    let dn_clone = Arc::clone(&dirty_notify);
    let worker = SessionWorkerHandle::spawn(
        rt.handle(),
        sid,
        transport,
        WorkerConfig {
            initial_size: TerminalSize::new(80, 12),
            ..WorkerConfig::default()
        },
        Arc::new(AtomicU64::new(0)),
        Arc::new(move || dn_clone.notify_one()),
        event_tx,
    );

    worker.with_engine(|eng| {
        eng.process_bytes(b"  alpha world_123 tail\r\nsecond line\r\n");
    });

    let sink: HostActionSink = Rc::new(|_, _, _| {});
    let theme = Arc::new(ResolvedTheme::core_default());
    let settings = TerminalSettings::default();
    let worker_for_pane = worker.clone();
    let notify_for_pane = Arc::clone(&dirty_notify);
    let pane_window = cx.open_window(size(px(800.0), px(400.0)), move |_win, cx| {
        let mut pane = TerminalPaneView::new(
            pid,
            sid,
            TerminalSize::new(80, 12),
            Arc::clone(&theme),
            settings.clone(),
            true,
            MotionPolicy::instant(),
            true,
            true,
            sink,
            None,
            cx,
        );
        pane.bind_worker(worker_for_pane, notify_for_pane, cx);
        pane
    });
    cx.run_until_parked();

    // 1. Regression test: paste modal inline editing handles KeyEvent & Key printable chars.
    pane_window
        .update(cx, |pane, _win, cx| {
            pane.paste_text("echo one\necho two".to_string(), cx);
            assert!(pane.has_pending_paste());
            pane.pending_paste.as_mut().expect("pending paste").editing = true;

            assert!(pane.send_key_down(&key_down("space", Some(" "), false, false), cx));
            assert!(pane.send_key_down(&key_down("$", Some("$"), false, true), cx));
            assert!(pane.send_key_down(&key_down("a", Some("a"), false, false), cx));
            // KeyEvent with shifted_key only (no text)
            pane.send_input(
                &TerminalInputEvent::KeyEvent(
                    TerminalKeyEvent::press(KeyCode::Char('/'), TermModifiers::SHIFT)
                        .with_shifted_key('?'),
                ),
                cx,
            );
            // Plain Key events (shifted and unshifted)
            pane.send_input(
                &TerminalInputEvent::Key {
                    code: KeyCode::Char('x'),
                    modifiers: TermModifiers::SHIFT,
                },
                cx,
            );
            pane.send_input(
                &TerminalInputEvent::Key {
                    code: KeyCode::Char('y'),
                    modifiers: TermModifiers::empty(),
                },
                cx,
            );
            // Ctrl chord & Release events must NOT append characters
            pane.send_input(
                &TerminalInputEvent::KeyEvent(TerminalKeyEvent::press(
                    KeyCode::Char('c'),
                    TermModifiers::CTRL,
                )),
                cx,
            );
            pane.send_input(
                &TerminalInputEvent::KeyEvent(
                    TerminalKeyEvent::press(KeyCode::Char('z'), TermModifiers::empty())
                        .with_kind(KeyEventKind::Release)
                        .with_text("z"),
                ),
                cx,
            );
            assert_eq!(
                pane.pending_paste.as_ref().map(|p| p.text.as_str()),
                Some("echo one\necho two $a?Xy")
            );

            // Backspace pops last char, Enter appends newline, Ctrl+Enter confirms edited paste
            assert!(pane.send_key_down(&key_down("backspace", None, false, false), cx));
            assert!(pane.send_key_down(&key_down("enter", None, false, false), cx));
            assert_eq!(
                pane.pending_paste.as_ref().map(|p| p.text.as_str()),
                Some("echo one\necho two $a?X\n")
            );
            assert!(pane.send_key_down(&key_down("enter", None, true, false), cx));
            assert!(!pane.has_pending_paste());
        })
        .unwrap();

    // 2. Regression test: Vi mode KeyEvent preserves shifted `$`, `^`, `?`, and search chars.
    pane_window
        .update(cx, |pane, _win, cx| {
            assert!(pane.toggle_vi_mode(cx));
            assert!(pane.is_vi_mode());

            // Jump to top line (`gg`) and column 0
            assert!(pane.send_key_down(&key_down("g", Some("g"), false, false), cx));
            assert!(pane.send_key_down(&key_down("g", Some("g"), false, false), cx));
            assert!(pane.send_key_down(&key_down("0", Some("0"), false, false), cx));
            assert_eq!(pane.vi_state.as_ref().map(|s| s.cursor.col), Some(0));

            // Shifted `$` via send_key_down must jump to line end (NOT count prefix `4`)
            assert!(pane.send_key_down(&key_down("$", Some("$"), false, true), cx));
            let after_dollar = pane.vi_state.as_ref().expect("vi state after $");
            assert_eq!(after_dollar.count_prefix, None);
            assert!(
                after_dollar.cursor.col >= 20,
                "expected `$` to jump to line end, got col {}",
                after_dollar.cursor.col
            );

            // Also verify base-key + shifted key_char form (`4` + Shift + `$`)
            assert!(pane.send_key_down(&key_down("0", Some("0"), false, false), cx));
            assert!(pane.send_key_down(&key_down("4", Some("$"), false, true), cx));
            let after_shift4 = pane.vi_state.as_ref().expect("vi state after Shift+4");
            assert_eq!(after_shift4.count_prefix, None);
            assert!(
                after_shift4.cursor.col >= 20,
                "expected Shift+4 (`$`) to jump to line end, got col {}",
                after_shift4.cursor.col
            );

            // Shifted `^` via send_key_down must jump to first non-blank col 2 (NOT count `6`)
            assert!(pane.send_key_down(&key_down("^", Some("^"), false, true), cx));
            let after_caret = pane.vi_state.as_ref().expect("vi state after ^");
            assert_eq!(after_caret.count_prefix, None);
            assert_eq!(after_caret.cursor.col, 2);

            // Move down a line and press shifted `?` to open Backward search (NOT Forward `/`)
            assert!(pane.send_key_down(&key_down("j", Some("j"), false, false), cx));
            assert!(pane.send_key_down(&key_down("?", Some("?"), false, true), cx));
            let after_q = pane.vi_state.as_ref().expect("vi state after ?");
            assert!(after_q.search_input_active);
            assert_eq!(after_q.search_direction, ViSearchDirection::Backward);

            // Type query containing shifted `_` via send_key_down and execute search
            for (k, ch, shift) in [
                ("d", "d", false),
                ("_", "_", true),
                ("1", "1", false),
                ("2", "2", false),
            ] {
                assert!(pane.send_key_down(&key_down(k, Some(ch), false, shift), cx));
            }
            assert_eq!(
                pane.vi_state.as_ref().map(|s| s.search_query.as_str()),
                Some("d_12")
            );
            assert!(pane.send_key_down(&key_down("enter", None, false, false), cx));
            assert_eq!(pane.vi_search_status, Some((true, 1)));
            assert_eq!(pane.vi_state.as_ref().map(|s| s.cursor.col), Some(12));

            // Exit Vi mode cleanly
            assert!(pane.send_key_down(&key_down("q", Some("q"), false, false), cx));
            assert!(!pane.is_vi_mode());
        })
        .unwrap();

    std::thread::sleep(Duration::from_millis(60));
    let all_written: Vec<u8> = writes.lock().iter().flatten().copied().collect();
    let written_str = String::from_utf8_lossy(&all_written);
    assert!(
        written_str.contains("echo one\recho two $a?X\r"),
        "expected edited paste payload in transport writes, got: {written_str:?}"
    );

    drop(out_tx);
    worker.close();
}

#[gpui_kit::test]
fn pane_handles_osc52_policies_paste_guard_vi_mode_and_hints_end_to_end(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::size;
    use parking_lot::Mutex;
    use pawsh_core::{
        ClipboardTarget, LocalShellConfig, SessionControlEvent, SessionTarget, SessionTransport,
        TransportError, TransportStreams,
    };
    use pawsh_term::worker::WorkerConfig;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::AtomicU64;
    use tokio::sync::mpsc;

    struct CaptureTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<bytes::Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
        writes: Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl SessionTransport for CaptureTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }
        fn target(&self) -> &SessionTarget {
            &self.target
        }
        fn start<'life0, 'async_trait>(
            &'life0 mut self,
            _initial_size: TerminalSize,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            let out_rx = self.out_rx.lock().take();
            let ctrl_rx = self.ctrl_rx.lock().take();
            Box::pin(async move {
                Ok(TransportStreams {
                    output_rx: out_rx.ok_or(TransportError::Closed)?,
                    control_rx: ctrl_rx.ok_or(TransportError::Closed)?,
                })
            })
        }
        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            self.writes.lock().push(data.to_vec());
            Box::pin(async { Ok(()) })
        }
        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _size: TerminalSize,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio runtime");

    let sid = SessionId::new();
    let pid = PaneId::new();
    let (out_tx, out_rx) = mpsc::channel(16);
    let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
    let writes: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let transport = Box::new(CaptureTransport {
        session_id: sid,
        target: SessionTarget::local(&LocalShellConfig::default()),
        out_rx: Mutex::new(Some(out_rx)),
        ctrl_rx: Mutex::new(Some(ctrl_rx)),
        writes: Arc::clone(&writes),
    });
    let (event_tx, _event_rx) = mpsc::unbounded_channel();
    let dirty_notify = Arc::new(Notify::new());
    let dn_clone = Arc::clone(&dirty_notify);
    let worker = SessionWorkerHandle::spawn(
        rt.handle(),
        sid,
        transport,
        WorkerConfig {
            initial_size: TerminalSize::new(80, 12),
            ..WorkerConfig::default()
        },
        Arc::new(AtomicU64::new(0)),
        Arc::new(move || dn_clone.notify_one()),
        event_tx,
    );

    // Seed viewport content with a URL & text for Vi/Hints testing.
    worker.with_engine(|eng| {
        eng.process_bytes(b"hello world https://pawsh.dev/docs\r\nsecond line\r\n");
    });

    let sink: HostActionSink = Rc::new(|_, _, _| {});
    let theme = Arc::new(ResolvedTheme::core_default());
    let settings = TerminalSettings {
        clipboard_read_policy: ClipboardReadPolicy::Prompt,
        ..TerminalSettings::default()
    };

    let worker_for_pane = worker.clone();
    let notify_for_pane = Arc::clone(&dirty_notify);
    let pane_window = cx.open_window(size(px(800.0), px(400.0)), move |_win, cx| {
        let mut pane = TerminalPaneView::new(
            pid,
            sid,
            TerminalSize::new(80, 12),
            Arc::clone(&theme),
            settings.clone(),
            true,
            MotionPolicy::instant(),
            true,
            true,
            sink,
            None,
            cx,
        );
        pane.bind_worker(worker_for_pane, notify_for_pane, cx);
        pane
    });
    cx.run_until_parked();

    // 1. Multi-line paste safety guard intercepts paste and supports single-line confirmation.
    pane_window
        .update(cx, |pane, _win, cx| {
            pane.paste_text("echo one\necho two\n".to_string(), cx);
            assert!(pane.has_pending_paste());
            assert!(pane.confirm_pending_paste_single_line(cx));
            assert!(!pane.has_pending_paste());
        })
        .unwrap();

    // 2. OSC 52 ClipboardLoad under Prompt policy queues banner and replies only on approval.
    cx.write_to_clipboard(ClipboardItem::new_string("secret-clip".to_string()));
    let req = ClipboardLoadRequest::new(
        7,
        ClipboardTarget::Clipboard,
        Arc::new(|txt| format!("\x1b]52;c;{txt}\x07")),
    );
    pane_window
        .update(cx, |pane, _win, cx| {
            assert!(
                pane.handle_protocol_event(&TerminalProtocolEvent::ClipboardLoad(req.clone()), cx,)
            );
            assert!(pane.has_pending_clipboard_load());
            assert!(pane.approve_pending_clipboard_load(cx));
            assert!(!pane.has_pending_clipboard_load());
        })
        .unwrap();

    // 3. Vi / Copy Mode toggle, selection, yank to clipboard & exit.
    pane_window
        .update(cx, |pane, _win, cx| {
            assert!(pane.toggle_vi_mode(cx));
            assert!(pane.is_vi_mode());
            pane.send_input(&TerminalInputEvent::Text("gg".to_string()), cx);
            pane.send_input(&TerminalInputEvent::Text("v".to_string()), cx);
            pane.send_input(&TerminalInputEvent::Text("llll".to_string()), cx);
            pane.send_input(&TerminalInputEvent::Text("y".to_string()), cx);
            assert!(!pane.is_vi_mode());
        })
        .unwrap();
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("hello")
    );

    // 4. Quick Select / Hints Mode scans viewport URL, typing hint label copies & exits.
    pane_window
        .update(cx, |pane, _win, cx| {
            assert!(pane.toggle_hints_mode(cx));
            assert!(pane.is_hints_mode());
            let first_label = pane
                .hint_session
                .as_ref()
                .and_then(|s| s.hints().first())
                .map(|h| h.label.clone())
                .expect("expected URL hint");
            pane.send_input(&TerminalInputEvent::Text(first_label), cx);
            assert!(!pane.is_hints_mode());
        })
        .unwrap();
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("https://pawsh.dev/docs")
    );

    // Drain background worker writes cleanly before closing.
    std::thread::sleep(Duration::from_millis(60));
    let all_written: Vec<u8> = writes.lock().iter().flatten().copied().collect();
    let written_str = String::from_utf8_lossy(&all_written);
    assert!(
        written_str.contains("echo one echo two"),
        "expected single-line paste write, got: {written_str:?}"
    );
    assert!(
        written_str.contains("\x1b]52;c;secret-clip\x07"),
        "expected OSC 52 reply write, got: {written_str:?}"
    );

    drop(out_tx);
    worker.close();
}

#[gpui_kit::test]
fn set_window_active_scrollback_and_font_cache_gate_blink_and_bundle_rebuilds(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::size;
    use std::sync::atomic::AtomicUsize;

    let sid = SessionId::new();
    let pid1 = PaneId::new();
    let pid2 = PaneId::new();
    let sink: HostActionSink = Rc::new(|_, _, _| {});
    let theme = ResolvedTheme::core_default();
    let settings = TerminalSettings {
        cursor_blink: true,
        cursor_blink_style: CursorBlinkStyle::StepBlink,
        ..TerminalSettings::default()
    };
    let motion = MotionPolicy::balanced();
    let overlay_sync_hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = Arc::clone(&overlay_sync_hits);

    let pane1_win = cx.open_window(size(px(800.0), px(400.0)), move |_win, cx| {
        let mut pane = TerminalPaneView::new(
            pid1,
            sid,
            TerminalSize::new(80, 24),
            Arc::clone(&theme),
            settings.clone(),
            true,
            motion,
            true,
            true,
            sink,
            None,
            cx,
        );
        pane.set_on_overlay_sync(Some(Rc::new(move |_| {
            hits_clone.fetch_add(1, Ordering::Relaxed);
        })));
        pane
    });
    cx.run_until_parked();

    // Active, focused, visible pane at live bottom with visible cursor runs blink timer.
    let bundle1 = pane1_win
        .update(cx, |pane, win, cx| {
            assert!(pane.is_window_active());
            assert!(pane.blink_task.is_some());

            // Backgrounding window cancels blink timer immediately (0 Hz idle wakeups).
            pane.set_window_active(false, cx);
            assert!(!pane.is_window_active());
            assert!(pane.blink_task.is_none());

            // Reactivating window restores blink timer.
            pane.set_window_active(true, cx);
            assert!(pane.blink_task.is_some());

            // Scrolling into scrollback cancels blink timer.
            let mut scrolled = (*pane.snapshot).clone();
            scrolled.display_offset = 5;
            pane.snapshot = Arc::new(scrolled);
            pane.sync_blink_timer(cx);
            assert!(pane.blink_task.is_none());

            // Returning to live bottom restores blink timer; hiding cursor cancels it.
            let mut hidden_cursor = (*pane.snapshot).clone();
            hidden_cursor.display_offset = 0;
            hidden_cursor.cursor.visible = false;
            pane.snapshot = Arc::new(hidden_cursor);
            pane.sync_blink_timer(cx);
            assert!(pane.blink_task.is_none());

            // Font bundle resolves once and `font_dirty` skips re-resolution on subsequent calls.
            let b1 = pane.ensure_font_bundle(win);
            assert!(!pane.font_dirty);
            let b2 = pane.ensure_font_bundle(win);
            assert!(Arc::ptr_eq(&b1, &b2));

            // Disabling command-block overlays suppresses block-only overlay syncs.
            pane.set_command_blocks_overlay_active(false);
            pane.sync_workbench_overlays_if_changed(cx);
            assert_eq!(overlay_sync_hits.load(Ordering::Relaxed), 0);

            b1
        })
        .unwrap();

    // A second pane with identical font settings hits the process-wide `ResolvedFontBundle` cache.
    let sink2: HostActionSink = Rc::new(|_, _, _| {});
    let theme2 = ResolvedTheme::core_default();
    let settings2 = TerminalSettings {
        cursor_blink: true,
        cursor_blink_style: CursorBlinkStyle::StepBlink,
        ..TerminalSettings::default()
    };
    let pane2_win = cx.open_window(size(px(800.0), px(400.0)), move |_win, cx| {
        TerminalPaneView::new(
            pid2,
            SessionId::new(),
            TerminalSize::new(80, 24),
            theme2,
            settings2,
            true,
            MotionPolicy::instant(),
            true,
            true,
            sink2,
            None,
            cx,
        )
    });
    cx.run_until_parked();

    let bundle2 = pane2_win
        .update(cx, |pane, win, _cx| pane.ensure_font_bundle(win))
        .unwrap();
    assert!(Arc::ptr_eq(&bundle1, &bundle2));
}

#[test]
fn context_menu_anchor_edge_flips_upward_when_clamped_near_bottom() {
    // Click near top/middle: menu unfolds downward from cursor.
    assert_eq!(
        context_menu_anchor_edge(80.0, 80.0, 232.0),
        PopoverEdge::Top
    );
    // Click near bottom edge so menu is clamped upward: unfolds upward from cursor.
    assert_eq!(
        context_menu_anchor_edge(380.0, 162.0, 232.0),
        PopoverEdge::Bottom
    );
}

#[gpui_kit::test]
fn context_menu_animates_enter_exit_reposition_and_snaps_when_motion_off(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::size;

    let make_pane = |motion: MotionPolicy, cx: &mut Context<TerminalPaneView>| {
        let sink: HostActionSink = Rc::new(|_, _, _| {});
        TerminalPaneView::new(
            PaneId::new(),
            SessionId::new(),
            TerminalSize::new(80, 24),
            ResolvedTheme::core_default(),
            TerminalSettings::default(),
            true,
            motion,
            true,
            true,
            sink,
            None,
            cx,
        )
    };

    // 1. Balanced preset: spring-driven enter and click-through exit.
    let win = cx.open_window(size(px(800.0), px(400.0)), move |_, cx| {
        make_pane(MotionPolicy::balanced(), cx)
    });
    cx.run_until_parked();

    win.update(cx, |pane, _, cx| {
        assert!(!pane.has_context_menu());
        assert!(!pane.has_visible_context_menu());
        pane.open_context_menu(point(px(120.0), px(90.0)), None, cx);
        assert!(pane.has_context_menu());
        assert!(pane.has_visible_context_menu());
        assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Entering);
    })
    .unwrap();
    cx.run_until_parked();

    // Advance mid-flight enter and verify smooth intermediate progress.
    cx.executor().advance_clock(Duration::from_millis(32));
    let enter_ran = win
        .update(cx, |_, window, cx| window.simulate_next_frame(cx))
        .unwrap();
    assert!(enter_ran > 0, "expected context menu enter animation frame");
    cx.run_until_parked();

    let mid_enter = win
        .update(cx, |pane, _, _| pane.pane_context_menu.progress())
        .unwrap();
    assert!(
        mid_enter > 0.05 && mid_enter < 0.99,
        "expected mid-flight enter progress, got {mid_enter}"
    );

    // Settle open.
    for _ in 0..40 {
        cx.executor().advance_clock(Duration::from_millis(16));
        let ran = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        cx.run_until_parked();
        if ran == 0 {
            break;
        }
    }
    win.update(cx, |pane, _, _| {
        assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Entered);
        assert_eq!(pane.pane_context_menu.progress(), 1.0);
    })
    .unwrap();

    // Right-clicking at a new position restarts the entrance cleanly.
    win.update(cx, |pane, _, cx| {
        pane.open_context_menu(point(px(260.0), px(150.0)), None, cx);
        assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Entering);
        assert_eq!(pane.pane_context_menu.progress(), 0.0);
    })
    .unwrap();
    cx.run_until_parked();
    for _ in 0..40 {
        cx.executor().advance_clock(Duration::from_millis(16));
        let ran = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        cx.run_until_parked();
        if ran == 0 {
            break;
        }
    }

    // Dismiss transitions to click-through Exiting while staying mounted until settled.
    win.update(cx, |pane, _, cx| {
        assert!(pane.dismiss_context_menu(cx));
        assert!(!pane.has_context_menu());
        assert!(pane.has_visible_context_menu());
        assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Exiting);
        // Second dismiss returns false because target is already cleared.
        assert!(!pane.dismiss_context_menu(cx));
    })
    .unwrap();
    cx.run_until_parked();

    cx.executor().advance_clock(Duration::from_millis(32));
    let exit_ran = win
        .update(cx, |_, window, cx| window.simulate_next_frame(cx))
        .unwrap();
    assert!(exit_ran > 0, "expected context menu exit animation frame");
    cx.run_until_parked();

    let mid_exit = win
        .update(cx, |pane, _, _| pane.pane_context_menu.progress())
        .unwrap();
    assert!(
        mid_exit > 0.01 && mid_exit < 0.99,
        "expected mid-flight exit progress, got {mid_exit}"
    );

    for _ in 0..40 {
        cx.executor().advance_clock(Duration::from_millis(16));
        let ran = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        cx.run_until_parked();
        if ran == 0 {
            break;
        }
    }
    win.update(cx, |pane, _, _| {
        assert!(!pane.has_visible_context_menu());
        assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Hidden);
        assert!(pane.pane_context_menu.rendered().is_none());
    })
    .unwrap();

    // 2. Low-End preset: opacity-only transition using 30fps timer cap (zero vsync RAFs).
    let low_win = cx.open_window(size(px(800.0), px(400.0)), move |_, cx| {
        make_pane(MotionPolicy::low_end(), cx)
    });
    cx.run_until_parked();
    // Drain initial TerminalCanvas IME cursor-coordinate sync callback from first paint.
    let _ = low_win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();

    low_win
        .update(cx, |pane, _, cx| {
            pane.open_context_menu(point(px(120.0), px(90.0)), None, cx);
            assert!(pane.has_context_menu());
            assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Entering);
        })
        .unwrap();
    cx.run_until_parked();
    let low_vsync_raf = low_win
        .update(cx, |_, window, cx| window.simulate_next_frame(cx))
        .unwrap();
    assert_eq!(
        low_vsync_raf, 0,
        "Low-End max_fps cap should schedule timer wakeups instead of vsync RAF"
    );
    cx.executor().advance_clock(Duration::from_millis(45));
    cx.run_until_parked();
    let low_mid = low_win
        .update(cx, |pane, _, _| pane.pane_context_menu.progress())
        .unwrap();
    assert!(
        low_mid > 0.1 && low_mid < 1.0,
        "expected mid-flight Low-End fade progress, got {low_mid}"
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    low_win
        .update(cx, |pane, _, _| {
            assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Entered);
            assert_eq!(pane.pane_context_menu.progress(), 1.0);
        })
        .unwrap();

    // 3. Instant / Off policy snaps immediately with zero animation frames.
    let off_win = cx.open_window(size(px(800.0), px(400.0)), move |_, cx| {
        make_pane(MotionPolicy::instant(), cx)
    });
    cx.run_until_parked();
    // Drain initial TerminalCanvas IME cursor-coordinate sync callback from first paint.
    let _ = off_win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();

    off_win
        .update(cx, |pane, _, cx| {
            pane.open_context_menu(point(px(100.0), px(80.0)), None, cx);
            assert!(pane.has_context_menu());
            assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Entered);
            assert_eq!(pane.pane_context_menu.progress(), 1.0);
        })
        .unwrap();
    cx.run_until_parked();
    let off_enter_raf = off_win
        .update(cx, |_, window, cx| window.simulate_next_frame(cx))
        .unwrap();
    assert_eq!(off_enter_raf, 0);

    off_win
        .update(cx, |pane, _, cx| {
            assert!(pane.dismiss_context_menu(cx));
            assert!(!pane.has_context_menu());
            assert!(!pane.has_visible_context_menu());
            assert_eq!(pane.pane_context_menu.phase(), PresencePhase::Hidden);
        })
        .unwrap();
    cx.run_until_parked();
    let off_exit_raf = off_win
        .update(cx, |_, window, cx| window.simulate_next_frame(cx))
        .unwrap();
    assert_eq!(off_exit_raf, 0);
}

#[gpui_kit::test]
fn hosted_context_menu_notifies_overlay_sync_and_ticks_in_host_layer(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::{AppContext as _, Entity, size};
    use std::sync::atomic::AtomicUsize;

    struct HostWrapperView {
        pane: Entity<TerminalPaneView>,
        rendered_menu_count: Rc<Cell<usize>>,
    }

    impl Render for HostWrapperView {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let ctx_menu = if self.pane.read(cx).has_visible_context_menu() {
                self.pane
                    .update(cx, |pane, cx| pane.render_hosted_context_menu(window, cx))
            } else {
                None
            };
            if ctx_menu.is_some() {
                self.rendered_menu_count
                    .set(self.rendered_menu_count.get() + 1);
            }
            let mut wrapper = div()
                .size_full()
                .relative()
                .overflow_hidden()
                .child(self.pane.clone())
                .child(div().absolute().top_0().bottom_0().right_0().w(px(64.0)));
            if let Some(menu) = ctx_menu {
                wrapper = wrapper.child(menu);
            }
            wrapper
        }
    }

    let sync_hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = Arc::clone(&sync_hits);
    let rendered_menu_count = Rc::new(Cell::new(0usize));
    let rendered_clone = Rc::clone(&rendered_menu_count);

    let win = cx.open_window(size(px(800.0), px(400.0)), move |_, cx| {
        let host_weak = cx.weak_entity();
        let pane = cx.new(|cx| {
            let sink: HostActionSink = Rc::new(|_, _, _| {});
            let mut pane = TerminalPaneView::new(
                PaneId::new(),
                SessionId::new(),
                TerminalSize::new(80, 24),
                ResolvedTheme::core_default(),
                TerminalSettings::default(),
                true,
                MotionPolicy::low_end(),
                true,
                true,
                sink,
                None,
                cx,
            );
            pane.set_host_renders_context_menu(true);
            pane.set_on_overlay_sync(Some(Rc::new(move |cx| {
                hits_clone.fetch_add(1, Ordering::Relaxed);
                let host_weak = host_weak.clone();
                cx.defer(move |cx| {
                    let _ = host_weak.update(cx, |_, cx| cx.notify());
                });
            })));
            pane
        });
        HostWrapperView {
            pane,
            rendered_menu_count: rendered_clone,
        }
    });
    cx.run_until_parked();
    assert_eq!(rendered_menu_count.get(), 0);

    // Opening notifies host overlay sync even when acrylic blur is disabled and mounts above minimap.
    win.update(cx, |host, _, cx| {
        host.pane.update(cx, |pane, cx| {
            pane.open_context_menu(point(px(760.0), px(120.0)), None, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert!(sync_hits.load(Ordering::Relaxed) >= 1);
    assert!(rendered_menu_count.get() >= 1);

    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    win.update(cx, |host, _, cx| {
        assert_eq!(
            host.pane.read(cx).pane_context_menu.phase(),
            PresencePhase::Entered
        );
    })
    .unwrap();

    let hits_before_close = sync_hits.load(Ordering::Relaxed);
    win.update(cx, |host, _, cx| {
        assert!(host.pane.update(cx, TerminalPaneView::dismiss_context_menu));
    })
    .unwrap();
    cx.run_until_parked();
    assert!(sync_hits.load(Ordering::Relaxed) > hits_before_close);
    win.update(cx, |host, _, cx| {
        assert!(!host.pane.read(cx).has_context_menu());
        assert!(host.pane.read(cx).has_visible_context_menu());
    })
    .unwrap();

    // Once the exit completes, the hosted menu unmounts cleanly.
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    win.update(cx, |host, _, cx| {
        assert!(!host.pane.read(cx).has_visible_context_menu());
        assert_eq!(
            host.pane.read(cx).pane_context_menu.phase(),
            PresencePhase::Hidden
        );
    })
    .unwrap();
}

#[test]
fn click_to_move_cursor_eligibility_filters_modes_clicks_and_modifiers() {
    let plain = gpui_kit::Modifiers::none();
    let alt = gpui_kit::Modifiers::alt();
    let ctrl = gpui_kit::Modifiers::control();
    let shift = gpui_kit::Modifiers::shift();
    let cmd = gpui_kit::Modifiers::command();

    // Off mode rejects all clicks.
    assert!(!click_to_move_cursor_eligible(
        ClickToMoveCursorMode::Off,
        1,
        plain
    ));
    assert!(!click_to_move_cursor_eligible(
        ClickToMoveCursorMode::Off,
        1,
        alt
    ));

    // AltClick mode accepts only single Alt/Option clicks without other modifiers.
    assert!(!click_to_move_cursor_eligible(
        ClickToMoveCursorMode::AltClick,
        1,
        plain
    ));
    assert!(click_to_move_cursor_eligible(
        ClickToMoveCursorMode::AltClick,
        1,
        alt
    ));
    assert!(!click_to_move_cursor_eligible(
        ClickToMoveCursorMode::AltClick,
        2,
        alt
    ));

    // Click mode accepts single plain or Alt clicks, rejecting multi-clicks & Ctrl/Shift/Cmd.
    assert!(click_to_move_cursor_eligible(
        ClickToMoveCursorMode::Click,
        1,
        plain
    ));
    assert!(click_to_move_cursor_eligible(
        ClickToMoveCursorMode::Click,
        1,
        alt
    ));
    assert!(!click_to_move_cursor_eligible(
        ClickToMoveCursorMode::Click,
        2,
        plain
    ));
    assert!(!click_to_move_cursor_eligible(
        ClickToMoveCursorMode::Click,
        3,
        plain
    ));
    assert!(!click_to_move_cursor_eligible(
        ClickToMoveCursorMode::Click,
        1,
        ctrl
    ));
    assert!(!click_to_move_cursor_eligible(
        ClickToMoveCursorMode::Click,
        1,
        shift
    ));
    assert!(!click_to_move_cursor_eligible(
        ClickToMoveCursorMode::Click,
        1,
        cmd
    ));
}

#[gpui_kit::test]
fn terminal_pane_click_moves_cursor_without_breaking_drag_or_alt_block_selection(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::size;
    use parking_lot::Mutex;
    use pawsh_core::{
        LocalShellConfig, SessionControlEvent, SessionTarget, SessionTransport, TransportError,
        TransportStreams,
    };
    use pawsh_term::worker::{SessionWorkerHandle, WorkerConfig};
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::AtomicU64;
    use tokio::sync::mpsc;

    struct CaptureTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<bytes::Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
        writes: Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl SessionTransport for CaptureTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }
        fn target(&self) -> &SessionTarget {
            &self.target
        }
        fn start<'life0, 'async_trait>(
            &'life0 mut self,
            _initial_size: TerminalSize,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            let out_rx = self.out_rx.lock().take();
            let ctrl_rx = self.ctrl_rx.lock().take();
            Box::pin(async move {
                Ok(TransportStreams {
                    output_rx: out_rx.ok_or(TransportError::Closed)?,
                    control_rx: ctrl_rx.ok_or(TransportError::Closed)?,
                })
            })
        }
        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            self.writes.lock().push(data.to_vec());
            Box::pin(async { Ok(()) })
        }
        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _size: TerminalSize,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio runtime");

    let sid = SessionId::new();
    let pid = PaneId::new();
    let (_out_tx, out_rx) = mpsc::channel(16);
    let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
    let writes: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let transport = Box::new(CaptureTransport {
        session_id: sid,
        target: SessionTarget::local(&LocalShellConfig::default()),
        out_rx: Mutex::new(Some(out_rx)),
        ctrl_rx: Mutex::new(Some(ctrl_rx)),
        writes: Arc::clone(&writes),
    });
    let (event_tx, _event_rx) = mpsc::unbounded_channel();
    let dirty_notify = Arc::new(Notify::new());
    let dn_clone = Arc::clone(&dirty_notify);
    let worker = SessionWorkerHandle::spawn(
        rt.handle(),
        sid,
        transport,
        WorkerConfig {
            initial_size: TerminalSize::new(80, 12),
            ..WorkerConfig::default()
        },
        Arc::new(AtomicU64::new(0)),
        Arc::new(move || dn_clone.notify_one()),
        event_tx,
    );

    // Prompt "$ echo hello world" -> cols 0..18, cursor at (col=18, row=0).
    worker.with_engine(|eng| {
        eng.process_bytes(b"$ echo hello world");
    });

    let sink: HostActionSink = Rc::new(|_, _, _| {});
    let theme = Arc::new(ResolvedTheme::core_default());
    let worker_for_pane = worker.clone();
    let notify_for_pane = Arc::clone(&dirty_notify);
    let pane_window = cx.open_window(size(px(800.0), px(400.0)), move |_win, cx| {
        let mut pane = TerminalPaneView::new(
            pid,
            sid,
            TerminalSize::new(80, 12),
            Arc::clone(&theme),
            TerminalSettings::default(),
            true,
            MotionPolicy::instant(),
            true,
            true,
            sink,
            None,
            cx,
        );
        pane.bind_worker(worker_for_pane, notify_for_pane, cx);
        pane
    });
    cx.run_until_parked();

    // Helper to compute exact window pixel position inside cell (col, row).
    let cell_pos = |pane: &TerminalPaneView, col: usize, row: usize| -> Point<Pixels> {
        let bounds = pane.bounds_cell.get();
        let metrics = pane.current_metrics();
        let pad = pane.theme.surface_style.terminal_padding;
        point(
            px(f32::from(bounds.origin.x) + pad + (col as f32 + 0.5) * metrics.cell_width),
            px(f32::from(bounds.origin.y) + pad + (row as f32 + 0.5) * metrics.line_height),
        )
    };

    // 1. Plain single click on 'h' of "hello" (col 7) without dragging sends 11 Left arrows.
    pane_window
        .update(cx, |pane, window, cx| {
            let pos = cell_pos(pane, 7, 0);
            pane.on_mouse_down(
                &MouseDownEvent {
                    button: MouseButton::Left,
                    position: pos,
                    modifiers: gpui_kit::Modifiers::none(),
                    click_count: 1,
                    first_mouse: false,
                },
                window,
                cx,
            );
            pane.on_mouse_up(
                &MouseUpEvent {
                    button: MouseButton::Left,
                    position: pos,
                    modifiers: gpui_kit::Modifiers::none(),
                    click_count: 1,
                },
                window,
                cx,
            );
        })
        .unwrap();

    // Wait briefly for Tokio transport write pump to deliver bytes.
    let deadline = Instant::now() + Duration::from_secs(2);
    while writes.lock().is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(writes.lock().as_slice(), &[b"\x1b[D".repeat(11)]);
    writes.lock().clear();

    // 2. Dragging across cells selects text and does NOT emit cursor movement arrows.
    pane_window
        .update(cx, |pane, window, cx| {
            let p_start = cell_pos(pane, 2, 0);
            let p_end = cell_pos(pane, 6, 0);
            pane.on_mouse_down(
                &MouseDownEvent {
                    button: MouseButton::Left,
                    position: p_start,
                    modifiers: gpui_kit::Modifiers::none(),
                    click_count: 1,
                    first_mouse: false,
                },
                window,
                cx,
            );
            pane.on_mouse_move(
                &MouseMoveEvent {
                    position: p_end,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: gpui_kit::Modifiers::none(),
                },
                window,
                cx,
            );
            pane.on_mouse_up(
                &MouseUpEvent {
                    button: MouseButton::Left,
                    position: p_end,
                    modifiers: gpui_kit::Modifiers::none(),
                    click_count: 1,
                },
                window,
                cx,
            );
            assert!(pane.has_selection());
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(25));
    assert!(writes.lock().is_empty());

    // 3. Alt+Drag creates a block selection without emitting cursor movement arrows.
    pane_window
        .update(cx, |pane, window, cx| {
            let p_start = cell_pos(pane, 2, 0);
            let p_end = cell_pos(pane, 5, 0);
            pane.on_mouse_down(
                &MouseDownEvent {
                    button: MouseButton::Left,
                    position: p_start,
                    modifiers: gpui_kit::Modifiers::alt(),
                    click_count: 1,
                    first_mouse: false,
                },
                window,
                cx,
            );
            pane.on_mouse_move(
                &MouseMoveEvent {
                    position: p_end,
                    pressed_button: Some(MouseButton::Left),
                    modifiers: gpui_kit::Modifiers::alt(),
                },
                window,
                cx,
            );
            pane.on_mouse_up(
                &MouseUpEvent {
                    button: MouseButton::Left,
                    position: p_end,
                    modifiers: gpui_kit::Modifiers::alt(),
                    click_count: 1,
                },
                window,
                cx,
            );
            assert!(pane.has_selection());
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(25));
    assert!(writes.lock().is_empty());

    worker.close();
    drop(rt);
}

#[test]
fn context_menu_dimensions_scale_and_clamp_via_viewport_metrics() {
    use gpui_kit::size;

    // 1.0x on spacious pane: full 264px width, 232px height with search, +54px with link.
    let (w_100, h_100) =
        context_menu_dimensions(size(px(800.0), px(500.0)), UiScale::new(1.0), true, false);
    assert!((w_100 - 264.0).abs() < 0.01);
    assert!((h_100 - 232.0).abs() < 0.01);

    let (w_link, h_link) =
        context_menu_dimensions(size(px(800.0), px(500.0)), UiScale::new(1.5), true, true);
    assert!((w_link - 264.0 * 1.5).abs() < 0.01);
    assert!((h_link - (232.0 + 54.0) * 1.5).abs() < 0.01);

    // Narrow/short pane clamps both width (pane_w - 12px) and height (pane_h - 12px) so
    // scaled menus never clip outside small split panes.
    let (w_narrow, h_no_search) =
        context_menu_dimensions(size(px(260.0), px(300.0)), UiScale::new(1.5), false, false);
    assert!((w_narrow - 248.0).abs() < 0.01);
    assert!((h_no_search - 288.0).abs() < 0.01);
}

#[gpui_kit::test]
fn middle_click_action_supports_context_menu_paste_off_and_shift_bypass(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::size;
    use parking_lot::Mutex;
    use pawsh_config::{MiddleClickAction, RightClickAction};
    use pawsh_core::{
        LocalShellConfig, SessionControlEvent, SessionTarget, SessionTransport, TerminalModeFlags,
        TransportError, TransportStreams,
    };
    use pawsh_term::{SessionWorkerHandle, WorkerConfig};
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::AtomicU64;
    use tokio::sync::mpsc;

    struct CaptureTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<bytes::Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
        writes: Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl SessionTransport for CaptureTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }
        fn target(&self) -> &SessionTarget {
            &self.target
        }
        fn start<'life0, 'async_trait>(
            &'life0 mut self,
            _initial_size: TerminalSize,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            let out_rx = self.out_rx.lock().take();
            let ctrl_rx = self.ctrl_rx.lock().take();
            Box::pin(async move {
                Ok(TransportStreams {
                    output_rx: out_rx.ok_or(TransportError::Closed)?,
                    control_rx: ctrl_rx.ok_or(TransportError::Closed)?,
                })
            })
        }
        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            self.writes.lock().push(data.to_vec());
            Box::pin(async { Ok(()) })
        }
        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _size: TerminalSize,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio runtime");

    let sid = SessionId::new();
    let pid = PaneId::new();
    let (_out_tx, out_rx) = mpsc::channel(16);
    let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
    let writes: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let transport = Box::new(CaptureTransport {
        session_id: sid,
        target: SessionTarget::local(&LocalShellConfig::default()),
        out_rx: Mutex::new(Some(out_rx)),
        ctrl_rx: Mutex::new(Some(ctrl_rx)),
        writes: Arc::clone(&writes),
    });
    let (event_tx, _event_rx) = mpsc::unbounded_channel();
    let dirty_notify = Arc::new(Notify::new());
    let dn_clone = Arc::clone(&dirty_notify);
    let worker = SessionWorkerHandle::spawn(
        rt.handle(),
        sid,
        transport,
        WorkerConfig {
            initial_size: TerminalSize::new(80, 12),
            ..WorkerConfig::default()
        },
        Arc::new(AtomicU64::new(0)),
        Arc::new(move || dn_clone.notify_one()),
        event_tx,
    );

    let initial_settings = TerminalSettings {
        right_click_action: RightClickAction::Paste,
        middle_click_action: MiddleClickAction::ContextMenu,
        middle_click_paste: false,
        ..Default::default()
    };
    let sink: HostActionSink = Rc::new(|_, _, _| {});
    let theme = Arc::new(ResolvedTheme::core_default());
    let worker_for_pane = worker.clone();
    let notify_for_pane = Arc::clone(&dirty_notify);
    let pane_window = cx.open_window(size(px(800.0), px(400.0)), move |_win, cx| {
        let mut pane = TerminalPaneView::new(
            pid,
            sid,
            TerminalSize::new(80, 12),
            Arc::clone(&theme),
            initial_settings,
            true,
            MotionPolicy::instant(),
            true,
            true,
            sink,
            None,
            cx,
        );
        pane.bind_worker(worker_for_pane, notify_for_pane, cx);
        pane
    });
    cx.run_until_parked();

    let middle_event = |modifiers: gpui_kit::Modifiers| MouseDownEvent {
        button: MouseButton::Middle,
        position: point(px(120.0), px(90.0)),
        modifiers,
        click_count: 1,
        first_mouse: false,
    };

    // 1. MiddleClickAction::ContextMenu opens the context menu even when right-click is Paste.
    pane_window
        .update(cx, |pane, window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string("hello-paste".to_string()));
            pane.on_middle_mouse_down(&middle_event(gpui_kit::Modifiers::none()), window, cx);
            assert!(pane.has_context_menu());
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(25));
    assert!(writes.lock().is_empty());

    // 2. MiddleClickAction::Off closes an open context menu and does not paste.
    pane_window
        .update(cx, |pane, window, cx| {
            pane.terminal_settings.middle_click_action = MiddleClickAction::Off;
            pane.terminal_settings.middle_click_paste = false;
            pane.on_middle_mouse_down(&middle_event(gpui_kit::Modifiers::none()), window, cx);
            assert!(!pane.has_context_menu());
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(25));
    assert!(writes.lock().is_empty());

    // 3. MiddleClickAction::Paste closes an open context menu and pastes clipboard text.
    pane_window
        .update(cx, |pane, window, cx| {
            pane.open_context_menu(point(px(100.0), px(80.0)), None, cx);
            assert!(pane.has_context_menu());
            pane.terminal_settings.middle_click_action = MiddleClickAction::Paste;
            pane.terminal_settings.middle_click_paste = true;
            pane.on_middle_mouse_down(&middle_event(gpui_kit::Modifiers::none()), window, cx);
            assert!(!pane.has_context_menu());
        })
        .unwrap();
    let paste_deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let joined = String::from_utf8_lossy(&writes.lock().concat()).into_owned();
        if joined.contains("hello-paste") {
            break;
        }
        assert!(
            Instant::now() < paste_deadline,
            "expected middle-click paste payload, got {joined:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    writes.lock().clear();

    // 4. With mouse reporting active, plain middle-click forwards mouse reporting and closes
    //    the context menu; Shift+MiddleClick bypasses reporting and opens the context menu.
    worker.with_engine(|eng| {
        eng.process_bytes(b"\x1b[?1000h");
    });
    assert!(
        worker
            .mode_flags()
            .contains(TerminalModeFlags::MOUSE_REPORT_CLICK)
    );

    pane_window
        .update(cx, |pane, window, cx| {
            pane.terminal_settings.middle_click_action = MiddleClickAction::ContextMenu;
            pane.terminal_settings.middle_click_paste = false;
            pane.open_context_menu(point(px(100.0), px(80.0)), None, cx);
            assert!(pane.has_context_menu());

            pane.on_middle_mouse_down(&middle_event(gpui_kit::Modifiers::none()), window, cx);
            assert!(!pane.has_context_menu());
            assert_eq!(
                pane.reported_mouse_button,
                Some(pawsh_core::MouseButton::Middle)
            );
            pane.reported_mouse_button = None;

            pane.on_middle_mouse_down(&middle_event(gpui_kit::Modifiers::shift()), window, cx);
            assert!(pane.has_context_menu());
            assert!(pane.reported_mouse_button.is_none());
        })
        .unwrap();
    let mouse_deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if !writes.lock().is_empty() {
            break;
        }
        assert!(
            Instant::now() < mouse_deadline,
            "expected forwarded middle-click mouse report"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    worker.close();
    drop(rt);
}

#[gpui_kit::test]
fn minimap_throttled_content_sync_schedules_trailing_flush_and_clears_when_disabled(
    cx: &mut gpui_kit::TestAppContext,
) {
    use parking_lot::Mutex;
    use pawsh_core::{
        LocalShellConfig, SessionControlEvent, SessionTarget, SessionTransport, TransportError,
        TransportStreams,
    };
    use pawsh_term::worker::WorkerConfig;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicU64, AtomicUsize};
    use tokio::sync::mpsc;

    struct NoopTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<bytes::Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
    }

    impl SessionTransport for NoopTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }
        fn target(&self) -> &SessionTarget {
            &self.target
        }
        fn start<'life0, 'async_trait>(
            &'life0 mut self,
            _initial_size: TerminalSize,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            let out_rx = self.out_rx.lock().take();
            let ctrl_rx = self.ctrl_rx.lock().take();
            Box::pin(async move {
                Ok(TransportStreams {
                    output_rx: out_rx.ok_or(TransportError::Closed)?,
                    control_rx: ctrl_rx.ok_or(TransportError::Closed)?,
                })
            })
        }
        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            _data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _size: TerminalSize,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio runtime");
    let sid = SessionId::new();
    let pid = PaneId::new();
    let (_out_tx, out_rx) = mpsc::channel(16);
    let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
    let transport = Box::new(NoopTransport {
        session_id: sid,
        target: SessionTarget::local(&LocalShellConfig::default()),
        out_rx: Mutex::new(Some(out_rx)),
        ctrl_rx: Mutex::new(Some(ctrl_rx)),
    });
    let (control_tx, _control_rx) = mpsc::unbounded_channel();
    let dirty_notify = Arc::new(Notify::new());
    let dn = Arc::clone(&dirty_notify);
    let worker = SessionWorkerHandle::spawn(
        rt.handle(),
        sid,
        transport,
        WorkerConfig::default(),
        Arc::new(AtomicU64::new(0)),
        Arc::new(move || dn.notify_one()),
        control_tx,
    );

    // Prime worker minimap publication so we can verify disabling custom scrollbar clears it.
    let _ = worker.sample_minimap(64);
    assert!(worker.latest_minimap().is_some());

    let overlay_sync_hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = Arc::clone(&overlay_sync_hits);
    let sink: HostActionSink = Rc::new(|_, _, _| {});
    let theme = ResolvedTheme::core_default();
    let settings = TerminalSettings::default();
    let motion = MotionPolicy::instant();

    let pane_window = cx.add_window(|_window, cx| {
        let mut pane = TerminalPaneView::new(
            pid,
            sid,
            TerminalSize::new(80, 24),
            Arc::clone(&theme),
            settings.clone(),
            true,
            motion,
            true,
            true,
            sink,
            None,
            cx,
        );
        pane.bind_worker(worker.clone(), Arc::clone(&dirty_notify), cx);
        pane.set_command_blocks_overlay_active(false);
        pane.set_custom_scrollbar(true, 72.0, cx);
        pane.set_on_overlay_sync(Some(Rc::new(move |_| {
            hits_clone.fetch_add(1, Ordering::Relaxed);
        })));
        pane
    });
    cx.run_until_parked();

    // Reset baseline after initial window layout sync.
    pane_window
        .update(cx, |pane, _window, _cx| {
            pane.last_minimap_content_sync = None;
            pane.minimap_sync_task = None;
            pane.last_minimap_sig = snapshot_minimap_signature(&pane.snapshot);
            overlay_sync_hits.store(0, Ordering::Relaxed);
        })
        .unwrap();

    // Burst 1: first content delta syncs immediately.
    pane_window
        .update(cx, |pane, _window, cx| {
            let mut s1 = (*pane.snapshot).clone();
            s1.generation = s1.generation.saturating_add(1);
            s1.history_size = 10;
            pane.snapshot = Arc::new(s1);
            pane.sync_workbench_overlays_if_changed(cx);
            assert_eq!(overlay_sync_hits.load(Ordering::Relaxed), 1);
            assert!(pane.minimap_sync_task.is_none());

            // Burst 2 immediately after (< 120ms throttle window): deferred to trailing timer,
            // NOT permanently dropped!
            let mut s2 = (*pane.snapshot).clone();
            s2.generation = s2.generation.saturating_add(1);
            s2.history_size = 40;
            pane.snapshot = Arc::new(s2);
            pane.sync_workbench_overlays_if_changed(cx);
            assert_eq!(overlay_sync_hits.load(Ordering::Relaxed), 1);
            assert!(
                pane.minimap_sync_task.is_some(),
                "throttled minimap content update must arm a trailing-edge flush timer"
            );
        })
        .unwrap();

    // Advance mock timer past `MINIMAP_CONTENT_SYNC_MIN_INTERVAL` so trailing flush fires.
    cx.background_executor
        .advance_clock(MINIMAP_CONTENT_SYNC_MIN_INTERVAL + Duration::from_millis(20));
    cx.run_until_parked();
    assert_eq!(
        overlay_sync_hits.load(Ordering::Relaxed),
        2,
        "trailing minimap flush must fire after burst settles"
    );

    // History shrink (e.g. clear_scrollback / alt-screen) syncs immediately without throttling.
    pane_window
        .update(cx, |pane, _window, cx| {
            let mut s3 = (*pane.snapshot).clone();
            s3.generation = s3.generation.saturating_add(1);
            s3.history_size = 0;
            pane.snapshot = Arc::new(s3);
            pane.sync_workbench_overlays_if_changed(cx);
            assert_eq!(overlay_sync_hits.load(Ordering::Relaxed), 3);

            // Switching back to Standard scrollbar clears worker minimap publication & pending task.
            pane.set_custom_scrollbar(false, 0.0, cx);
            assert!(pane.minimap_sync_task.is_none());
        })
        .unwrap();
    assert!(
        worker.latest_minimap().is_none(),
        "disabling custom scrollbar must clear worker minimap publication"
    );

    worker.close();
    drop(rt);
}

#[gpui_kit::test]
fn resize_syncs_command_block_overlays_and_font_dirty_uses_fresh_metrics(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::size;
    use parking_lot::Mutex;
    use pawsh_core::{
        LocalShellConfig, SessionControlEvent, SessionTarget, SessionTransport, TransportError,
        TransportStreams,
    };
    use pawsh_term::{SessionWorkerHandle, WorkerConfig};
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicU64, AtomicUsize};
    use tokio::sync::mpsc;

    struct NoopTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<bytes::Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
    }

    impl SessionTransport for NoopTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }
        fn target(&self) -> &SessionTarget {
            &self.target
        }
        fn start<'life0, 'async_trait>(
            &'life0 mut self,
            _initial_size: TerminalSize,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            let out_rx = self.out_rx.lock().take();
            let ctrl_rx = self.ctrl_rx.lock().take();
            Box::pin(async move {
                Ok(TransportStreams {
                    output_rx: out_rx.ok_or(TransportError::Closed)?,
                    control_rx: ctrl_rx.ok_or(TransportError::Closed)?,
                })
            })
        }
        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            _data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _size: TerminalSize,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio runtime");

    let sid = SessionId::new();
    let pid = PaneId::new();
    let (_out_tx, out_rx) = mpsc::channel(16);
    let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
    let transport = Box::new(NoopTransport {
        session_id: sid,
        target: SessionTarget::local(&LocalShellConfig::default()),
        out_rx: Mutex::new(Some(out_rx)),
        ctrl_rx: Mutex::new(Some(ctrl_rx)),
    });
    let (event_tx, _event_rx) = mpsc::unbounded_channel();
    let dirty_notify = Arc::new(Notify::new());
    let dn_clone = Arc::clone(&dirty_notify);
    let worker = SessionWorkerHandle::spawn(
        rt.handle(),
        sid,
        transport,
        WorkerConfig {
            initial_size: TerminalSize::new(60, 10),
            ..WorkerConfig::default()
        },
        Arc::new(AtomicU64::new(0)),
        Arc::new(move || dn_clone.notify_one()),
        event_tx,
    );

    worker.with_engine(|eng| {
        eng.process_bytes(
            b"\x1b]133;A\x07$ \x1b]133;B\x07echo 012345678901234567890123456789\r\n\x1b]133;C\x07012345678901234567890123456789\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07",
        );
    });

    let overlay_sync_hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = Arc::clone(&overlay_sync_hits);
    let sink: HostActionSink = Rc::new(|_, _, _| {});
    let theme = Arc::new(ResolvedTheme::core_default());
    let worker_for_pane = worker.clone();
    let notify_for_pane = Arc::clone(&dirty_notify);
    let pane_window = cx.open_window(size(px(800.0), px(400.0)), move |_win, cx| {
        let mut pane = TerminalPaneView::new(
            pid,
            sid,
            TerminalSize::new(60, 10),
            Arc::clone(&theme),
            TerminalSettings::default(),
            true,
            MotionPolicy::instant(),
            true,
            true,
            sink,
            None,
            cx,
        );
        pane.set_on_overlay_sync(Some(Rc::new(move |_| {
            hits_clone.fetch_add(1, Ordering::Relaxed);
        })));
        pane.bind_worker(worker_for_pane, notify_for_pane, cx);
        pane
    });
    cx.run_until_parked();

    pane_window
        .update(cx, |pane, win, cx| {
            let _ = pane.ensure_font_bundle(win);
            let old_lh = pane.current_metrics().line_height;

            // 1. Shrinking columns reflows blocks and MUST invoke `on_overlay_sync`.
            let hits_before = overlay_sync_hits.load(Ordering::Relaxed);
            pane.apply_resize_now(TerminalSize::new(20, 10), cx);
            assert!(
                overlay_sync_hits.load(Ordering::Relaxed) > hits_before,
                "expected apply_resize_now to sync workbench command-block overlays after reflow"
            );

            // 2. Updating font size marks `font_dirty = true` and `current_metrics()` MUST
            //    reflect the new font size immediately instead of returning stale bundle metrics.
            let mut zoomed = pane.terminal_settings.clone();
            zoomed.font_size = 24.0;
            pane.update_appearance(
                Arc::clone(&pane.theme),
                pane.motion,
                zoomed,
                pane.bold_as_bright,
                cx,
            );
            assert!(pane.font_dirty);
            let new_lh = pane.current_metrics().line_height;
            assert!(
                new_lh > old_lh + 4.0,
                "expected current_metrics() to return zoomed line_height immediately (old={old_lh}, new={new_lh})"
            );
        })
        .unwrap();

    worker.close();
    drop(rt);
}

#[gpui_kit::test]
fn timestamp_gutter_updates_cursor_rect_hit_testing_and_suppresses_in_alt_screen(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::size;
    use parking_lot::Mutex;
    use pawsh_core::{
        LocalShellConfig, SessionControlEvent, SessionTarget, SessionTransport, TransportError,
        TransportStreams,
    };
    use pawsh_term::{SessionWorkerHandle, WorkerConfig};
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::AtomicU64;
    use tokio::sync::{Notify, mpsc};

    struct RemoteSimTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<bytes::Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
    }

    impl SessionTransport for RemoteSimTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }
        fn target(&self) -> &SessionTarget {
            &self.target
        }
        fn start<'life0, 'async_trait>(
            &'life0 mut self,
            _initial_size: TerminalSize,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            let out_rx = self.out_rx.lock().take();
            let ctrl_rx = self.ctrl_rx.lock().take();
            Box::pin(async move {
                Ok(TransportStreams {
                    output_rx: out_rx.ok_or(TransportError::Closed)?,
                    control_rx: ctrl_rx.ok_or(TransportError::Closed)?,
                })
            })
        }
        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            _data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _size: TerminalSize,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio runtime");

    let sid = SessionId::new();
    let pid = PaneId::new();
    let (out_tx, out_rx) = mpsc::channel(16);
    let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
    let transport = Box::new(RemoteSimTransport {
        session_id: sid,
        target: SessionTarget::local(&LocalShellConfig::default()),
        out_rx: Mutex::new(Some(out_rx)),
        ctrl_rx: Mutex::new(Some(ctrl_rx)),
    });
    let (event_tx, _event_rx) = mpsc::unbounded_channel();
    let dirty_notify = Arc::new(Notify::new());
    let dn_clone = Arc::clone(&dirty_notify);
    let worker = SessionWorkerHandle::spawn(
        rt.handle(),
        sid,
        transport,
        WorkerConfig {
            initial_size: TerminalSize::new(60, 10),
            max_coalesce_us: 0,
            ..WorkerConfig::default()
        },
        Arc::new(AtomicU64::new(0)),
        Arc::new(move || dn_clone.notify_one()),
        event_tx,
    );
    worker.set_visible(true);

    rt.block_on(async {
        let _ = out_tx
            .send(bytes::Bytes::from_static(b"hello world\r\nsecond line"))
            .await;
        for _ in 0..50 {
            if worker.latest_snapshot().rows[0].timestamp_unix_ms > 0
                && worker.latest_snapshot().rows[1].timestamp_unix_ms > 0
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });

    let sink: HostActionSink = Rc::new(|_, _, _| {});
    let theme = Arc::new(ResolvedTheme::core_default());
    let worker_for_pane = worker.clone();
    let notify_for_pane = Arc::clone(&dirty_notify);
    // Use `is_local = false` (remote SSH pane) to verify remote session path directly too!
    let pane_window = cx.open_window(size(px(800.0), px(400.0)), move |_win, cx| {
        let mut pane = TerminalPaneView::new(
            pid,
            sid,
            TerminalSize::new(60, 10),
            Arc::clone(&theme),
            TerminalSettings::default(),
            true,
            MotionPolicy::instant(),
            true,
            false,
            sink,
            None,
            cx,
        );
        pane.bind_worker(worker_for_pane, notify_for_pane, cx);
        pane
    });
    cx.run_until_parked();

    let mut primary_row0_ts = 0u64;
    pane_window
        .update(cx, |pane, win, cx| {
            let _ = pane.ensure_font_bundle(win);
            pane.bounds_cell.set(Bounds::new(
                point(px(20.0), px(30.0)),
                size(px(760.0), px(340.0)),
            ));
            pane.snapshot = worker.latest_snapshot();
            primary_row0_ts = pane.snapshot.rows[0].timestamp_unix_ms;
            assert!(
                primary_row0_ts > 0,
                "remote session worker must stamp primary output rows"
            );

            // 1. Disabled by default: zero left inset, gutter inactive.
            assert!(pane.timestamp_gutter_layout().is_none());
            assert_eq!(pane.content_left_inset_px(), 0.0);
            assert!(!pane.is_in_left_gutter_zone(point(px(35.0), px(45.0))));
            let cursor_x_off = f32::from(pane.cursor_rect().origin.x);

            // 2. Enable show_line_timestamps live -> layout active, cursor_rect & hit-testing shift cleanly.
            let mut next = pane.terminal_settings.clone();
            next.show_line_timestamps = true;
            pane.update_appearance(
                Arc::clone(&pane.theme),
                pane.motion,
                next,
                pane.bold_as_bright,
                cx,
            );
            let layout = pane
                .timestamp_gutter_layout()
                .expect("gutter layout active on primary screen");
            assert!(layout.content_left_inset > 50.0);
            let cursor_x_on = f32::from(pane.cursor_rect().origin.x);
            assert!(
                ((cursor_x_on - cursor_x_off) - layout.content_left_inset).abs() < 1e-3,
                "cursor_rect must shift right by exact content_left_inset"
            );

            let metrics = pane.current_metrics();
            let padding = pane.theme.surface_style.terminal_padding;
            let origin_x = 20.0;
            let origin_y = 30.0;
            // Point inside gutter reports left-gutter zone = true.
            assert!(pane.is_in_left_gutter_zone(point(
                px(origin_x + layout.text_x + 4.0),
                px(origin_y + padding + 4.0)
            )));
            // Point at column 5 center reports left-gutter zone = false and maps to exact (5, 0).
            let col5_x = origin_x + layout.grid_start_x + 5.5 * metrics.cell_width;
            let row0_y = origin_y + padding + 0.5 * metrics.line_height;
            assert!(!pane.is_in_left_gutter_zone(point(px(col5_x), px(row0_y))));
            assert_eq!(
                pane.local_cell_for_window_pos(point(px(col5_x), px(row0_y))),
                (5, 0)
            );
            let (px_x, _px_y) = pane.local_pixel_for_window_pos(point(px(col5_x), px(row0_y)));
            let expected_px_x = (5.5 * metrics.cell_width).round();
            assert!(
                (f32::from(px_x) - expected_px_x).abs() <= 1.0,
                "SGR-Pixel X must stay grid-relative (got {px_x}, expected ~{expected_px_x})"
            );
        })
        .unwrap();

    // 3. Enter ALT_SCREEN (vim/htop/less) -> gutter automatically suppresses & row timestamps read 0.
    rt.block_on(async {
        let _ = out_tx
            .send(bytes::Bytes::from_static(b"\x1b[?1049hVIM"))
            .await;
        for _ in 0..50 {
            if worker
                .latest_snapshot()
                .mode
                .contains(TerminalModeFlags::ALT_SCREEN)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    pane_window
        .update(cx, |pane, _win, _cx| {
            pane.snapshot = worker.latest_snapshot();
            assert!(pane.snapshot.mode.contains(TerminalModeFlags::ALT_SCREEN));
            assert!(pane.timestamp_gutter_layout().is_none());
            assert_eq!(pane.content_left_inset_px(), 0.0);
            assert!(pane.snapshot.rows.iter().all(|r| r.timestamp_unix_ms == 0));
        })
        .unwrap();

    // 4. Exit ALT_SCREEN -> gutter re-activates and primary timestamps remain intact.
    rt.block_on(async {
        let _ = out_tx.send(bytes::Bytes::from_static(b"\x1b[?1049l")).await;
        for _ in 0..50 {
            if !worker
                .latest_snapshot()
                .mode
                .contains(TerminalModeFlags::ALT_SCREEN)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    pane_window
        .update(cx, |pane, _win, _cx| {
            pane.snapshot = worker.latest_snapshot();
            assert!(pane.timestamp_gutter_layout().is_some());
            assert_eq!(pane.snapshot.rows[0].timestamp_unix_ms, primary_row0_ts);
        })
        .unwrap();

    worker.close();
    drop(rt);
}

#[gpui_kit::test]
fn pane_vi_mode_full_scrollback_navigation_search_highlights_and_multi_screen_yank(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::size;
    use parking_lot::Mutex;
    use pawsh_core::{
        LocalShellConfig, SessionControlEvent, SessionTarget, SessionTransport, TransportError,
        TransportStreams,
    };
    use pawsh_term::worker::WorkerConfig;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::AtomicU64;
    use tokio::sync::mpsc;

    struct DummyTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<bytes::Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
        writes: Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl SessionTransport for DummyTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }
        fn target(&self) -> &SessionTarget {
            &self.target
        }
        fn start<'life0, 'async_trait>(
            &'life0 mut self,
            _initial_size: TerminalSize,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            let out_rx = self.out_rx.lock().take();
            let ctrl_rx = self.ctrl_rx.lock().take();
            Box::pin(async move {
                Ok(TransportStreams {
                    output_rx: out_rx.ok_or(TransportError::Closed)?,
                    control_rx: ctrl_rx.ok_or(TransportError::Closed)?,
                })
            })
        }
        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            self.writes.lock().push(data.to_vec());
            Box::pin(async { Ok(()) })
        }
        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _size: TerminalSize,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio runtime");

    let sid = SessionId::new();
    let pid = PaneId::new();
    let (_out_tx, out_rx) = mpsc::channel(16);
    let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
    let writes: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let transport = Box::new(DummyTransport {
        session_id: sid,
        target: SessionTarget::local(&LocalShellConfig::default()),
        out_rx: Mutex::new(Some(out_rx)),
        ctrl_rx: Mutex::new(Some(ctrl_rx)),
        writes: Arc::clone(&writes),
    });
    let (event_tx, _event_rx) = mpsc::unbounded_channel();
    let dirty_notify = Arc::new(Notify::new());
    let dn_clone = Arc::clone(&dirty_notify);
    let worker = SessionWorkerHandle::spawn(
        rt.handle(),
        sid,
        transport,
        WorkerConfig {
            initial_size: TerminalSize::new(30, 6),
            scrollback_lines: 500,
            ..WorkerConfig::default()
        },
        Arc::new(AtomicU64::new(0)),
        Arc::new(move || dn_clone.notify_one()),
        event_tx,
    );

    let sink: HostActionSink = Rc::new(|_, _, _| {});
    let theme = Arc::new(ResolvedTheme::core_default());
    let worker_for_pane = worker.clone();
    let notify_for_pane = Arc::clone(&dirty_notify);
    let pane_window = cx.open_window(size(px(320.0), px(180.0)), move |_win, cx| {
        let mut pane = TerminalPaneView::new(
            pid,
            sid,
            TerminalSize::new(30, 6),
            Arc::clone(&theme),
            TerminalSettings::default(),
            true,
            MotionPolicy::instant(),
            true,
            true,
            sink,
            None,
            cx,
        );
        pane.bind_worker(worker_for_pane, notify_for_pane, cx);
        pane
    });
    cx.run_until_parked();

    // Seed 65 lines of agent-like scrollback output AFTER initial window layout resize,
    // including a 120-char line guaranteed to soft-wrap across multiple physical rows.
    let wrapped_header = "HEADER_LONG_WRAPPED_AGENT_LINE_ALPHA_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ_0123456789_WRAPPED_END_MARKER";
    worker.with_engine(|eng| {
        eng.process_bytes(format!("{wrapped_header}\r\n").as_bytes());
        for i in 1..=30 {
            eng.process_bytes(format!("agent_out_{i:02}\r\n").as_bytes());
        }
        eng.process_bytes(b"diagnostic: MATCH_TOKEN mid\r\n");
        for i in 31..=60 {
            eng.process_bytes(format!("agent_out_{i:02}\r\n").as_bytes());
        }
        eng.process_bytes(b"final: MATCH_TOKEN end\r\n");
        // Simulate an app that enabled mouse click reporting (like Codex/Claude/tmux).
        eng.process_bytes(b"\x1b[?1000h");
    });

    pane_window
        .update(cx, |pane, _win, cx| {
            pane.refresh_snapshot_from_worker(cx);
            let rows = usize::from(pane.snapshot.size.rows);
            assert!(
                pane.snapshot.history_size >= 40,
                "expected >=40 scrollback lines, got {}",
                pane.snapshot.history_size
            );

            // Enter Vi mode via Ctrl+Shift+Space
            pane.send_input(
                &TerminalInputEvent::Key {
                    code: KeyCode::Char(' '),
                    modifiers: TermModifiers::CTRL | TermModifiers::SHIFT,
                },
                cx,
            );
            assert!(pane.is_vi_mode());
            assert_eq!(pane.snapshot.display_offset, 0);

            // Stepping `k` past top viewport boundary auto-scrolls into scrollback
            for _ in 0..(rows + 12) {
                pane.send_input(&TerminalInputEvent::Text("k".to_string()), cx);
            }
            assert!(
                pane.snapshot.display_offset >= 10,
                "expected k past top viewport edge to auto-scroll (rows={rows}, offset={})",
                pane.snapshot.display_offset
            );
            let st_after_k = pane.vi_state.as_ref().expect("vi_state after k");
            assert!(st_after_k.cursor.line < 0);
            assert!(vi_cursor_viewport_pos(st_after_k, &pane.snapshot).is_some());

            // Stepping `j` past bottom viewport edge auto-scrolls back downward
            let offset_before_j = pane.snapshot.display_offset;
            for _ in 0..(rows + 4) {
                pane.send_input(&TerminalInputEvent::Text("j".to_string()), cx);
            }
            assert!(
                pane.snapshot.display_offset < offset_before_j,
                "expected j past bottom viewport edge to auto-scroll down"
            );

            // `?` full-buffer backward search finds off-screen scrollback match & populates highlights
            pane.send_input(&TerminalInputEvent::Text("?MATCH_TOKEN".to_string()), cx);
            pane.send_input(
                &TerminalInputEvent::Key {
                    code: KeyCode::Enter,
                    modifiers: TermModifiers::empty(),
                },
                cx,
            );
            assert_eq!(pane.vi_search_status, Some((true, 2)));
            let hl = pane
                .vi_search_matches
                .as_ref()
                .expect("expected live Vi search highlights");
            assert_eq!(hl.matches.len(), 2);
            assert_eq!(hl.active_index, Some(0));
            assert!(pane.snapshot.display_offset > 15);

            // `n` wraps backward from match 0 to match 1 at the bottom of the buffer
            pane.send_input(&TerminalInputEvent::Text("n".to_string()), cx);
            let hl_next = pane
                .vi_search_matches
                .as_ref()
                .expect("expected updated highlight active index");
            assert_eq!(hl_next.active_index, Some(1));
            assert!(pane.vi_state.as_ref().expect("state").search_wrapped);

            // `gg` jumps to top of scrollback, `V` + `10j` + `y` yanks multi-line wrapped output
            pane.send_input(&TerminalInputEvent::Text("gg".to_string()), cx);
            assert_eq!(
                pane.snapshot.display_offset, pane.snapshot.history_size,
                "gg must scroll to top of scrollback"
            );
            pane.send_input(&TerminalInputEvent::Text("V10jy".to_string()), cx);
            assert!(!pane.is_vi_mode());
            assert!(pane.vi_search_matches.is_none());
            assert_eq!(
                pane.snapshot.display_offset, 0,
                "exiting Vi mode from live-bottom entry restores display_offset == 0"
            );
        })
        .expect("pane update");

    let copied = cx
        .read_from_clipboard()
        .and_then(|c| c.text())
        .expect("yanked text in clipboard");
    assert!(
        copied.starts_with(&format!("{wrapped_header}\nagent_out_01\n")),
        "expected unwrapped header + scrollback lines, got: {copied:?}"
    );
    assert!(copied.contains("agent_out_05\n"), "got: {copied:?}");
    // Nothing should have leaked into the PTY transport while navigating in Vi mode!
    assert!(
        writes.lock().is_empty(),
        "Vi mode keys must not leak to PTY"
    );

    worker.close();
    drop(rt);
}

#[gpui_kit::test]
fn custom_scrollbar_metrics_distinguish_column_inset_and_overlay_visual_width(
    cx: &mut gpui_kit::TestAppContext,
) {
    let theme = Arc::new(ResolvedTheme::resolve(
        &pawsh_core::ThemePalette::core_default(),
        &pawsh_core::SurfaceStyle::core_opaque(),
    ));
    let settings = TerminalSettings::default();
    let motion = MotionPolicy::instant();
    let sink = pawsh_ui::host_action_sink(|_, _, _| {});

    let pane_window = cx.open_window(gpui_kit::size(px(800.0), px(480.0)), |_, cx| {
        TerminalPaneView::new(
            PaneId::new(),
            SessionId::new(),
            TerminalSize::new(80, 24),
            Arc::clone(&theme),
            settings.clone(),
            true,
            motion,
            true,
            true,
            sink,
            None,
            cx,
        )
    });
    cx.run_until_parked();

    pane_window
        .update(cx, |pane, _window, cx| {
            // Standard scrollbar mode -> zero right inset.
            assert_eq!(pane.minimap_right_inset_px(), 0.0);

            // Reserve-space minimap mode -> both column inset and visual width match 72px.
            pane.set_custom_scrollbar_metrics(true, 72.0, 72.0, cx);
            assert!((pane.custom_scrollbar_inset_px - 72.0).abs() < 0.01);
            assert!((pane.minimap_right_inset_px() - 72.0).abs() < 0.01);

            // Translucent overlay minimap mode (`reserve_space = false`):
            // column inset drops to 0px while edge overlays still clear the 88px visual rail!
            pane.set_custom_scrollbar_metrics(true, 0.0, 88.0, cx);
            assert_eq!(pane.custom_scrollbar_inset_px, 0.0);
            assert!((pane.minimap_right_inset_px() - 88.0).abs() < 0.01);

            // Ultra-narrow pane bounds clamp the edge inset safely without collapsing below 24px.
            pane.bounds_cell.set(Bounds::new(
                point(px(0.0), px(0.0)),
                gpui_kit::size(px(90.0), px(200.0)),
            ));
            assert!((pane.minimap_right_inset_px() - 66.0).abs() < 0.01);

            // Disabling custom scrollbar clears both insets immediately.
            pane.set_custom_scrollbar_metrics(false, 0.0, 88.0, cx);
            assert_eq!(pane.custom_scrollbar_inset_px, 0.0);
            assert_eq!(pane.minimap_right_inset_px(), 0.0);
        })
        .expect("pane update");
}

#[gpui_kit::test]
fn terminal_pane_reconnect_overlay_lifecycle_timers_and_blink_gating(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::size;

    let pid = PaneId::new();
    let sid = SessionId::new();
    let sink: HostActionSink = Rc::new(|_, _, _| {});
    let theme = ResolvedTheme::core_default();
    let settings = TerminalSettings {
        cursor_blink: true,
        cursor_blink_style: CursorBlinkStyle::StepBlink,
        ..Default::default()
    };

    let pane_window = cx.open_window(size(px(640.0), px(320.0)), move |_win, cx| {
        let mut pane = TerminalPaneView::new(
            pid,
            sid,
            TerminalSize::new(80, 24),
            Arc::clone(&theme),
            settings,
            true,
            MotionPolicy::balanced(),
            true,
            true,
            sink,
            None,
            cx,
        );
        pane.set_is_local(false);
        pane.set_initial_connection_state(ConnectionState::Connecting, None, cx);
        pane
    });
    cx.run_until_parked();

    // 1. Initial Connecting -> Connected hides banner cleanly and enables cursor blink.
    pane_window
        .update(cx, |pane, _win, cx| {
            assert!(pane.has_visible_connection_banner());
            assert!(pane.blink_task.is_none());
            assert!(pane.connection_banner_task.is_none());

            pane.set_connection_state(ConnectionState::Connected, cx);
            assert!(!pane.has_visible_connection_banner());
            assert!(pane.blink_task.is_some());
            assert!(pane.connection_banner_task.is_none());
        })
        .expect("connect update");
    cx.run_until_parked();

    // 2. Disconnection entering auto-reconnect pauses cursor blink, shows banner, arms timer.
    pane_window
        .update(cx, |pane, _win, cx| {
            pane.set_connection_state(ConnectionState::Reconnecting { attempt: 2 }, cx);
            pane.apply_reconnect_update(
                &SessionReconnectUpdate::Reconnecting {
                    attempt: 2,
                    max_attempts: Some(5),
                    next_retry_ms: 4_000,
                    reason: Some("connection reset by peer".into()),
                    can_cancel: true,
                },
                cx,
            );
            assert!(pane.has_visible_connection_banner());
            assert!(pane.connection_banner.should_dim_pane());
            assert!(
                pane.blink_task.is_none(),
                "cursor blink must stop while reconnecting"
            );
            assert!(
                pane.connection_banner_task.is_some(),
                "countdown timer must be armed while visible"
            );

            // Hiding tab drops timer cleanly; showing tab re-arms it.
            pane.set_focus_and_visibility(false, false, cx);
            assert!(
                pane.connection_banner_task.is_none(),
                "hidden pane must cancel countdown timer"
            );
            pane.set_focus_and_visibility(true, true, cx);
            assert!(pane.connection_banner_task.is_some());

            // Reconnect Now clears backoff countdown & drops countdown timer immediately.
            pane.mark_reconnect_attempting_now(cx);
            assert!(pane.connection_banner_task.is_none());
        })
        .expect("reconnecting update");
    cx.run_until_parked();

    // 3. Recovery shows brief Reconnected pill with TTL timer, removes dim, restores blink.
    pane_window
        .update(cx, |pane, _win, cx| {
            pane.apply_reconnect_update(
                &SessionReconnectUpdate::Reconnected {
                    downtime_ms: 2_300,
                    attempts: 2,
                },
                cx,
            );
            pane.set_connection_state(ConnectionState::Connected, cx);
            assert!(pane.has_visible_connection_banner());
            assert!(!pane.connection_banner.should_dim_pane());
            assert!(pane.blink_task.is_some());
            assert!(pane.connection_banner_task.is_some());
        })
        .expect("reconnected update");
    cx.run_until_parked();

    // 4. Failed + Dismiss hides overlay and drops any timers.
    pane_window
        .update(cx, |pane, _win, cx| {
            pane.apply_reconnect_update(
                &SessionReconnectUpdate::Failed {
                    attempts: 5,
                    max_attempts: Some(5),
                    error: "network unreachable".into(),
                },
                cx,
            );
            pane.set_connection_state(
                ConnectionState::Failed {
                    error: "network unreachable".into(),
                },
                cx,
            );
            assert!(pane.has_visible_connection_banner());
            assert!(pane.connection_banner.should_dim_pane());
            assert!(pane.blink_task.is_none());
            assert!(pane.connection_banner_task.is_none());

            pane.dismiss_connection_banner(cx);
            assert!(!pane.has_visible_connection_banner());
            assert!(!pane.connection_banner.should_dim_pane());
        })
        .expect("failed and dismiss update");
    cx.run_until_parked();
}

#[gpui_kit::test]
fn terminal_pane_scroll_wheel_alt_screen_top_htop_and_normal_scrollback(
    cx: &mut gpui_kit::TestAppContext,
) {
    use gpui_kit::{Modifiers, ScrollDelta, ScrollEvent, TouchPhase, point, px, size};
    use parking_lot::Mutex;
    use pawsh_core::{
        LocalShellConfig, SessionControlEvent, SessionTarget, SessionTransport, TransportError,
        TransportStreams,
    };
    use pawsh_term::worker::WorkerConfig;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::AtomicU64;
    use tokio::sync::mpsc;

    struct CaptureTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<bytes::Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
        writes: Arc<Mutex<Vec<Vec<u8>>>>,
    }

    impl SessionTransport for CaptureTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }
        fn target(&self) -> &SessionTarget {
            &self.target
        }
        fn start<'life0, 'async_trait>(
            &'life0 mut self,
            _initial_size: TerminalSize,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            let out_rx = self.out_rx.lock().take();
            let ctrl_rx = self.ctrl_rx.lock().take();
            Box::pin(async move {
                Ok(TransportStreams {
                    output_rx: out_rx.ok_or(TransportError::Closed)?,
                    control_rx: ctrl_rx.ok_or(TransportError::Closed)?,
                })
            })
        }
        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            self.writes.lock().push(data.to_vec());
            Box::pin(async { Ok(()) })
        }
        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _size: TerminalSize,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio runtime");

    let sid = SessionId::new();
    let pid = PaneId::new();
    let (out_tx, out_rx) = mpsc::channel(32);
    let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
    let writes = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let transport = Box::new(CaptureTransport {
        session_id: sid,
        target: SessionTarget::local(&LocalShellConfig::default()),
        out_rx: Mutex::new(Some(out_rx)),
        ctrl_rx: Mutex::new(Some(ctrl_rx)),
        writes: Arc::clone(&writes),
    });
    let (event_tx, _event_rx) = mpsc::unbounded_channel();
    let dirty_notify = Arc::new(Notify::new());
    let dn_clone = Arc::clone(&dirty_notify);
    // Wide terminal (140x12) so right-half columns (> 95) exercise legacy X10 ASCII safety!
    let worker = SessionWorkerHandle::spawn(
        rt.handle(),
        sid,
        transport,
        WorkerConfig {
            initial_size: TerminalSize::new(140, 12),
            max_coalesce_us: 0,
            ..WorkerConfig::default()
        },
        Arc::new(AtomicU64::new(0)),
        Arc::new(move || dn_clone.notify_one()),
        event_tx,
    );
    worker.set_visible(true);

    let feed_and_wait = |bytes: &'static [u8], check: fn(&SessionWorkerHandle) -> bool| {
        rt.block_on(async {
            out_tx
                .send(bytes::Bytes::from_static(bytes))
                .await
                .expect("send pty bytes");
            for _ in 0..100 {
                if check(&worker) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
    };

    let take_writes = || -> Vec<Vec<u8>> {
        rt.block_on(async {
            for _ in 0..40 {
                if !writes.lock().is_empty() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        std::mem::take(&mut *writes.lock())
    };

    // Populate 40 lines of primary scrollback history.
    let mut history_payload = String::new();
    for i in 0..40 {
        use std::fmt::Write as _;
        let _ = write!(history_payload, "history-line-{i}\r\n");
    }
    rt.block_on(async {
        out_tx
            .send(bytes::Bytes::from(history_payload))
            .await
            .expect("send primary history");
        for _ in 0..100 {
            if worker.latest_snapshot().history_size >= 25 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    assert!(worker.latest_snapshot().history_size >= 25);

    let sink: HostActionSink = Rc::new(|_, _, _| {});
    let theme = Arc::new(ResolvedTheme::core_default());
    let worker_for_pane = worker.clone();
    let notify_for_pane = Arc::clone(&dirty_notify);
    let pane_window = cx.open_window(size(px(1200.0), px(360.0)), move |_win, cx| {
        let mut pane = TerminalPaneView::new(
            pid,
            sid,
            TerminalSize::new(140, 12),
            Arc::clone(&theme),
            TerminalSettings::default(),
            true,
            MotionPolicy::instant(),
            true,
            true,
            sink,
            None,
            cx,
        );
        pane.bind_worker(worker_for_pane, notify_for_pane, cx);
        pane
    });
    cx.run_until_parked();

    let wheel_event = |pos: Point<Pixels>, delta: ScrollDelta, phase: TouchPhase| ScrollEvent {
        position: pos,
        delta,
        modifiers: Modifiers::default(),
        touch_phase: phase,
        ..Default::default()
    };

    // 1. Primary screen: mouse wheel scrolls scrollback history cleanly and emits zero PTY bytes.
    let mut wide_right_pos = point(px(900.0), px(100.0));
    pane_window
        .update(cx, |pane, win, cx| {
            let _ = pane.ensure_font_bundle(win);
            pane.bounds_cell.set(Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(1200.0), px(360.0)),
            ));
            pane.snapshot = worker.latest_snapshot();
            let metrics = pane.current_metrics();
            let padding = pane.theme.surface_style.terminal_padding;
            wide_right_pos = point(
                px(padding + 115.5 * metrics.cell_width),
                px(padding + 4.5 * metrics.line_height),
            );
            assert!(pane.local_cell_for_window_pos(wide_right_pos).0 > 95);

            pane.on_scroll_wheel(
                &wheel_event(
                    wide_right_pos,
                    ScrollDelta::Lines(point(0.0, 3.0)),
                    TouchPhase::Moved,
                ),
                win,
                cx,
            );
            assert!(
                pane.snapshot.display_offset > 0,
                "normal screen wheel-up must scroll into scrollback history"
            );
            // Return to live bottom before starting TUI programs.
            pane.set_scroll_offset(0, cx);
            assert_eq!(pane.snapshot.display_offset, 0);
        })
        .expect("primary screen scroll");
    assert!(
        writes.lock().is_empty(),
        "primary screen scrollback must never write PTY bytes"
    );

    // 2. Symptom A(1) — Real Linux `procps-ng top` (primary screen + `?1h` + `=` + `?25l` + `2J`):
    //    Wheel scrolls inside `top` via AppCursor `\x1bOB`/`\x1bOA`, never exposes scrollback history!
    feed_and_wait(b"\x1b[?1h\x1b=\x1b[?25l\x1b[2Jtop - 12:00:00", |w| {
        let m = w.mode_flags();
        m.contains(TerminalModeFlags::APP_CURSOR) && !m.contains(TerminalModeFlags::SHOW_CURSOR)
    });
    pane_window
        .update(cx, |pane, win, cx| {
            pane.snapshot = worker.latest_snapshot();
            pane.scroll_acc.reset();
            pane.on_scroll_wheel(
                &wheel_event(
                    wide_right_pos,
                    ScrollDelta::Lines(point(0.0, -3.0)),
                    TouchPhase::Moved,
                ),
                win,
                cx,
            );
            assert_eq!(
                pane.snapshot.display_offset, 0,
                "top must never scroll primary scrollback history"
            );
        })
        .expect("top wheel down");
    let top_writes = take_writes();
    assert_eq!(
        top_writes,
        vec![b"\x1bOB\x1bOB\x1bOB".to_vec()],
        "single wheel click in top must batch 3 AppCursor Down keys in one write"
    );

    // Leaving `top` (`?1l`, `>`, `?25h`) restores normal primary scrollback immediately.
    feed_and_wait(b"\x1b[?1l\x1b>\x1b[?25h$ ", |w| {
        let m = w.mode_flags();
        !m.contains(TerminalModeFlags::APP_CURSOR) && m.contains(TerminalModeFlags::SHOW_CURSOR)
    });

    // 3. Symptom A(2) — Alt-screen (`?1049h`) without mouse tracking (`less`/`man`/`vim`):
    //    Never exposes scrollback even on wheel, page-up, or scrollbar scrub; respects `?1007l`.
    feed_and_wait(b"\x1b[?1049hLESS SCREEN", |w| {
        w.mode_flags().contains(TerminalModeFlags::ALT_SCREEN)
    });
    pane_window
        .update(cx, |pane, win, cx| {
            pane.snapshot = worker.latest_snapshot();
            pane.scroll_acc.reset();
            pane.scroll_page_up(cx);
            pane.set_scroll_offset(10, cx);
            pane.scroll_to_scrollbar_y(px(20.0), cx);
            assert_eq!(pane.snapshot.display_offset, 0);
            assert_eq!(pane.snapshot.history_size, 0);

            pane.on_scroll_wheel(
                &wheel_event(
                    wide_right_pos,
                    ScrollDelta::Lines(point(0.0, 3.0)),
                    TouchPhase::Moved,
                ),
                win,
                cx,
            );
            assert_eq!(pane.snapshot.display_offset, 0);
        })
        .expect("alt screen wheel up");
    assert_eq!(take_writes(), vec![b"\x1b[A\x1b[A\x1b[A".to_vec()]);

    // Disable DECSET 1007 (`?1007l`): must emit 0 bytes AND still keep `display_offset == 0`!
    feed_and_wait(b"\x1b[?1007l", |w| {
        w.encode_input(&TerminalInputEvent::Mouse {
            kind: pawsh_core::MouseEventKind::Press,
            button: Some(pawsh_core::MouseButton::WheelUp),
            col: 5,
            row: 5,
            modifiers: pawsh_core::Modifiers::default(),
            pixel: None,
        })
        .is_empty()
    });
    pane_window
        .update(cx, |pane, win, cx| {
            pane.snapshot = worker.latest_snapshot();
            pane.scroll_acc.reset();
            pane.on_scroll_wheel(
                &wheel_event(
                    wide_right_pos,
                    ScrollDelta::Lines(point(0.0, 3.0)),
                    TouchPhase::Moved,
                ),
                win,
                cx,
            );
            assert_eq!(pane.snapshot.display_offset, 0);
        })
        .expect("alt screen ?1007l");
    rt.block_on(async {
        tokio::time::sleep(Duration::from_millis(20)).await;
    });
    assert!(
        writes.lock().is_empty(),
        "?1007l must suppress alternate scroll without falling back to primary scrollback"
    );

    // 4. Symptom B(1) — `htop` with SGR 1006 (`?1006;1000h`):
    //    (a) Small trackpad pixel flick moves `htop` (1 notch, not swallowed!).
    //    (b) Huge high-velocity scroll emits bounded batched `\x1b[<65;...M` packets with zero
    //        stray `'q'`, Ctrl+C, or scrollback movement.
    feed_and_wait(b"\x1b[?1007h\x1b[?1006;1000h", |w| {
        let m = w.mode_flags();
        m.contains(TerminalModeFlags::SGR_MOUSE)
            && m.contains(TerminalModeFlags::MOUSE_REPORT_CLICK)
    });
    pane_window
        .update(cx, |pane, win, cx| {
            pane.snapshot = worker.latest_snapshot();
            pane.scroll_acc.reset();
            // Gentle small pixel flick (-6px across Started + Ended).
            pane.on_scroll_wheel(
                &wheel_event(
                    wide_right_pos,
                    ScrollDelta::Pixels(point(px(0.0), px(-6.0))),
                    TouchPhase::Started,
                ),
                win,
                cx,
            );
            pane.on_scroll_wheel(
                &wheel_event(
                    wide_right_pos,
                    ScrollDelta::Pixels(point(px(0.0), px(0.0))),
                    TouchPhase::Ended,
                ),
                win,
                cx,
            );
            assert_eq!(pane.snapshot.display_offset, 0);
        })
        .expect("htop small pixel scroll");
    let small_htop_writes = take_writes();
    assert_eq!(small_htop_writes.len(), 1);
    let small_str = std::str::from_utf8(&small_htop_writes[0]).expect("valid utf8 sgr");
    assert!(
        small_str.starts_with("\x1b[<65;") && small_str.ends_with('M'),
        "gentle scroll in htop must emit 1 valid SGR WheelDown packet, got {small_str:?}"
    );

    pane_window
        .update(cx, |pane, win, cx| {
            pane.scroll_acc.reset();
            // Huge hard scroll burst.
            pane.on_scroll_wheel(
                &wheel_event(
                    wide_right_pos,
                    ScrollDelta::Lines(point(0.0, -30.0)),
                    TouchPhase::Moved,
                ),
                win,
                cx,
            );
            assert_eq!(pane.snapshot.display_offset, 0);
        })
        .expect("htop hard scroll burst");
    let burst_htop_writes = take_writes();
    assert_eq!(
        burst_htop_writes.len(),
        1,
        "high-velocity burst must be batched into one atomic PTY write"
    );
    let burst_str = std::str::from_utf8(&burst_htop_writes[0]).expect("valid utf8 sgr burst");
    assert_eq!(
        burst_str.matches("\x1b[<65;").count(),
        5,
        "burst must be capped at 5 wheel notches, got {burst_str:?}"
    );
    assert!(
        !burst_str.contains('q') && !burst_str.contains('\x03'),
        "burst must never emit 'q' or Ctrl+C: {burst_str:?}"
    );

    // 5. Symptom B(2) — `htop` with legacy X10 (`?1006l` + `?47h` + `?1000h`) at wide `col > 95`:
    //    Emits strictly 6-byte pure 7-bit ASCII `\x1b[M...` packets (never high-bit bytes >= 0x80).
    feed_and_wait(b"\x1b[?1006l\x1b[?1049l\x1b[?47h\x1b[?1000h", |w| {
        let m = w.mode_flags();
        m.contains(TerminalModeFlags::ALT_SCREEN)
            && !m.contains(TerminalModeFlags::SGR_MOUSE)
            && m.contains(TerminalModeFlags::MOUSE_REPORT_CLICK)
    });
    pane_window
        .update(cx, |pane, win, cx| {
            pane.snapshot = worker.latest_snapshot();
            pane.scroll_acc.reset();
            pane.on_scroll_wheel(
                &wheel_event(
                    wide_right_pos,
                    ScrollDelta::Lines(point(0.0, -3.0)),
                    TouchPhase::Moved,
                ),
                win,
                cx,
            );
            assert_eq!(pane.snapshot.display_offset, 0);
        })
        .expect("htop legacy x10 wide scroll");
    let x10_writes = take_writes();
    assert_eq!(x10_writes.len(), 1);
    assert_eq!(x10_writes[0].len(), 6);
    assert!(x10_writes[0].starts_with(b"\x1b[Ma"));
    assert!(
        x10_writes[0][3..]
            .iter()
            .all(|&b| (0x20..=0x7E).contains(&b)),
        "wide X10 wheel packet must stay pure 7-bit printable ASCII: {:?}",
        x10_writes[0]
    );

    // 6. Exit legacy `?47l` + `?1000l` -> normal primary scrollback resumes smoothly!
    feed_and_wait(b"\x1b[?1000l\x1b[?47l", |w| {
        !w.mode_flags().contains(TerminalModeFlags::ALT_SCREEN)
    });
    pane_window
        .update(cx, |pane, win, cx| {
            pane.snapshot = worker.latest_snapshot();
            pane.scroll_acc.reset();
            pane.on_scroll_wheel(
                &wheel_event(
                    wide_right_pos,
                    ScrollDelta::Lines(point(0.0, 3.0)),
                    TouchPhase::Moved,
                ),
                win,
                cx,
            );
            assert!(
                pane.snapshot.display_offset > 0,
                "after leaving alt-screen, wheel must scroll primary scrollback again"
            );
        })
        .expect("post-alt normal scrollback");
    rt.block_on(async {
        tokio::time::sleep(Duration::from_millis(20)).await;
    });
    assert_eq!(*writes.lock(), Vec::<Vec<u8>>::new());

    worker.close();
    drop(rt);
}
