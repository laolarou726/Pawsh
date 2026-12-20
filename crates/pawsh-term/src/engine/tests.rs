use super::*;
use pawsh_core::{
    CellFlags, ColorSpec, CompactCell, CursorShape, KeyCode, Modifiers, MouseButton,
    MouseEventKind, PackedColor, RgbColor, RowFlags,
};

fn row_text(snap: &TerminalSnapshot, row: usize) -> String {
    snap.row_cells(row)
        .iter()
        .filter(|c| !c.flags.contains(CellFlags::WIDE_CHAR_SPACER))
        .map(|c| c.ch)
        .collect::<String>()
        .trim_end()
        .to_string()
}

#[test]
fn engine_resize_updates_snapshot_dimensions() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 10_000);
    let init = engine.snapshot();
    assert_eq!(init.rows.len(), 24);
    assert_eq!(init.row_cells(0).len(), 80);

    engine.resize(TerminalSize::new(120, 40));
    let snap = engine.snapshot();
    assert_eq!(snap.size, TerminalSize::new(120, 40));
    assert_eq!(snap.rows.len(), 40);
    assert_eq!(snap.row_cells(0).len(), 120);
    assert!(snap.generation > 0);
}

#[test]
fn ansi_16_256_and_truecolor_rgb_parsing() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 10), 100);
    engine.process_bytes(
        b"\x1b[31;104mA\x1b[38;5;196;48;5;236mB\x1b[38;2;12;34;56;48;2;200;150;100;58;2;255;0;128mC\x1b[0mD",
    );

    let snap = engine.snapshot();
    let a = snap.unpacked_cell_at(0, 0).unwrap();
    assert_eq!(a.ch, 'A');
    assert_eq!(a.fg, ColorSpec::Indexed(1));
    assert_eq!(a.bg, ColorSpec::Indexed(12));

    let b = snap.unpacked_cell_at(1, 0).unwrap();
    assert_eq!(b.ch, 'B');
    assert_eq!(b.fg, ColorSpec::Indexed(196));
    assert_eq!(b.bg, ColorSpec::Indexed(236));

    let c = snap.unpacked_cell_at(2, 0).unwrap();
    assert_eq!(c.ch, 'C');
    assert_eq!(c.fg, ColorSpec::Rgb(RgbColor::new(12, 34, 56)));
    assert_eq!(c.bg, ColorSpec::Rgb(RgbColor::new(200, 150, 100)));
    assert_eq!(
        c.underline_color,
        Some(ColorSpec::Rgb(RgbColor::new(255, 0, 128)))
    );
    assert!(snap.cell_at(2, 0).unwrap().flags.contains(CellFlags::HAS_UNDERLINE_COLOR));

    let d = snap.unpacked_cell_at(3, 0).unwrap();
    assert_eq!(d.ch, 'D');
    assert_eq!(d.fg, ColorSpec::DefaultFg);
    assert_eq!(d.bg, ColorSpec::DefaultBg);
    assert_eq!(d.underline_color, None);
}

#[test]
fn sgr_attribute_flags_parsing() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 5), 100);
    engine.process_bytes(b"\x1b[1;2;3;4;7;8;9mX\x1b[0m\x1b[4:2mY\x1b[4:3mZ\x1b[0mW");
    let snap = engine.snapshot();

    let x = snap.cell_at(0, 0).unwrap();
    assert!(x.flags.contains(CellFlags::BOLD));
    assert!(x.flags.contains(CellFlags::DIM));
    assert!(x.flags.contains(CellFlags::ITALIC));
    assert!(x.flags.contains(CellFlags::UNDERLINE));
    assert!(x.flags.contains(CellFlags::INVERSE));
    assert!(x.flags.contains(CellFlags::HIDDEN));
    assert!(x.flags.contains(CellFlags::STRIKEOUT));

    let y = snap.cell_at(1, 0).unwrap();
    assert!(y.flags.contains(CellFlags::DOUBLE_UNDERLINE));

    let z = snap.cell_at(2, 0).unwrap();
    assert!(z.flags.contains(CellFlags::UNDERCURL));

    let w = snap.cell_at(3, 0).unwrap();
    assert!(w.flags.is_empty());
    assert!(snap.row(0).unwrap().row_flags.contains(RowFlags::HAS_DECORATIONS));
}

#[test]
fn cursor_movement_visibility_and_shape() {
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 10), 100);
    engine.process_bytes(b"\x1b[3;5HHi\x1b[6 q");
    let snap = engine.snapshot();
    assert_eq!(snap.cell_at(4, 2).unwrap().ch, 'H');
    assert_eq!(snap.cell_at(5, 2).unwrap().ch, 'i');
    assert_eq!(snap.cursor.col, 6);
    assert_eq!(snap.cursor.row, 2);
    assert!(snap.cursor.visible);
    assert_eq!(snap.cursor.shape, CursorShape::Beam);

    engine.process_bytes(b"\x1b[?25l");
    let snap2 = engine.snapshot();
    assert!(!snap2.cursor.visible);
    assert!(!snap2.mode.contains(TerminalModeFlags::SHOW_CURSOR));

    engine.process_bytes(b"\x1b[?25h\x1b[4 q");
    let snap3 = engine.snapshot();
    assert!(snap3.cursor.visible);
    assert_eq!(snap3.cursor.shape, CursorShape::Underline);
}

#[test]
fn alternate_screen_preserves_primary_buffer() {
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 5), 100);
    engine.process_bytes(b"Primary content");
    assert!(!engine.mode_flags().contains(TerminalModeFlags::ALT_SCREEN));

    engine.process_bytes(b"\x1b[?1049h\x1b[HAlt screen view");
    let alt_snap = engine.snapshot();
    assert!(alt_snap.mode.contains(TerminalModeFlags::ALT_SCREEN));
    assert_eq!(row_text(&alt_snap, 0), "Alt screen view");

    engine.process_bytes(b"\x1b[?1049l");
    let prim_snap = engine.snapshot();
    assert!(!prim_snap.mode.contains(TerminalModeFlags::ALT_SCREEN));
    assert_eq!(row_text(&prim_snap, 0), "Primary content");
    assert_eq!(prim_snap.cursor.col, 15);
    assert_eq!(prim_snap.cursor.row, 0);
}

#[test]
fn osc_title_and_bel_detection() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);
    assert_eq!(engine.title(), None);
    assert!(!engine.take_bell());

    engine.process_bytes(b"\x1b]0;pawsh - zsh\x07");
    assert_eq!(engine.title(), Some("pawsh - zsh"));
    assert_eq!(engine.snapshot().title.as_deref(), Some("pawsh - zsh"));
    assert_eq!(
        engine.take_title_change(),
        Some(Some("pawsh - zsh".to_string()))
    );
    assert_eq!(engine.take_title_change(), None);

    engine.process_bytes(b"\x1b]2;prod-server\x1b\\\x07");
    assert_eq!(engine.title(), Some("prod-server"));
    assert_eq!(engine.bell_count(), 1);
    assert!(engine.take_bell());
    assert!(!engine.take_bell());
}

#[test]
fn wide_cjk_emoji_and_combining_characters() {
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 5), 100);
    engine.process_bytes("你好e\u{0301}🚀!".as_bytes());
    let snap = engine.snapshot();

    let c0 = snap.cell_at(0, 0).unwrap();
    let c1 = snap.cell_at(1, 0).unwrap();
    assert_eq!(c0.ch, '你');
    assert!(c0.flags.contains(CellFlags::WIDE_CHAR));
    assert!(c1.flags.contains(CellFlags::WIDE_CHAR_SPACER));

    let c2 = snap.cell_at(2, 0).unwrap();
    let c3 = snap.cell_at(3, 0).unwrap();
    assert_eq!(c2.ch, '好');
    assert!(c2.flags.contains(CellFlags::WIDE_CHAR));
    assert!(c3.flags.contains(CellFlags::WIDE_CHAR_SPACER));

    let c4 = snap.unpacked_cell_at(4, 0).unwrap();
    assert_eq!(c4.ch, 'e');
    assert_eq!(c4.zerowidth.as_deref(), Some("\u{0301}"));
    assert!(snap.cell_at(4, 0).unwrap().flags.contains(CellFlags::HAS_ZEROWIDTH));

    let c5 = snap.cell_at(5, 0).unwrap();
    assert_eq!(c5.ch, '🚀');
    assert!(c5.flags.contains(CellFlags::WIDE_CHAR));
    assert!(
        snap.cell_at(6, 0)
            .unwrap()
            .flags
            .contains(CellFlags::WIDE_CHAR_SPACER)
    );
    assert_eq!(snap.cell_at(7, 0).unwrap().ch, '!');

    let r0 = snap.row(0).unwrap();
    assert!(!r0.row_flags.contains(RowFlags::ASCII_ONLY));
    assert!(r0.row_flags.contains(RowFlags::HAS_WIDE_OR_ICON));
    assert!(r0.row_flags.contains(RowFlags::HAS_ZEROWIDTH));
}

#[test]
fn scrollback_navigation_search_and_clear() {
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 4), 100);
    for i in 1..=10 {
        let line = format!("Line {i:02}\r\n");
        engine.process_bytes(line.as_bytes());
    }

    assert!(engine.history_len() >= 6);
    assert_eq!(engine.display_offset(), 0);
    let bottom_snap = engine.snapshot();
    assert_eq!(row_text(&bottom_snap, 0), "Line 08");
    assert_eq!(row_text(&bottom_snap, 2), "Line 10");

    engine.scroll_lines(5);
    assert_eq!(engine.display_offset(), 5);
    let scrolled_snap = engine.snapshot();
    assert_eq!(scrolled_snap.display_offset, 5);
    assert_eq!(row_text(&scrolled_snap, 0), "Line 03");
    assert!(!scrolled_snap.cursor.visible);

    let matches = engine.search_text("line 02");
    assert_eq!(matches.len(), 1);
    assert!(matches[0].0 < 0);
    assert_eq!((matches[0].1, matches[0].2), (0, 7));

    let all_line_matches = engine.search_text("Line ");
    assert_eq!(all_line_matches.len(), 10);

    engine.scroll_to_bottom();
    assert_eq!(engine.display_offset(), 0);
    assert!(engine.snapshot().cursor.visible);

    engine.clear_scrollback();
    assert_eq!(engine.history_len(), 0);
    assert_eq!(engine.display_offset(), 0);
}

#[test]
fn text_selection_simple_reverse_word_line_and_block() {
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 5), 100);
    engine.process_bytes(b"Hello pawsh_terminal world\r\nSecond line here");

    engine.start_selection_at(0, 0);
    engine.update_selection_at(4, 0);
    assert_eq!(engine.selected_text().as_deref(), Some("Hello"));
    assert!(engine.is_viewport_cell_selected(0, 0));
    assert!(engine.is_viewport_cell_selected(4, 0));
    assert!(!engine.is_viewport_cell_selected(5, 0));
    assert!(engine.snapshot().selection.is_some());

    engine.start_selection_at(4, 0);
    engine.update_selection_at(0, 0);
    assert_eq!(engine.selected_text().as_deref(), Some("Hello"));

    engine.select_word(8, 0);
    assert_eq!(engine.selected_text().as_deref(), Some("pawsh_terminal"));

    engine.select_line(1);
    assert_eq!(
        engine.selected_text().as_deref(),
        Some("Second line here\n")
    );

    engine.start_block_selection_at(0, 0);
    engine.update_selection_at(5, 1);
    assert_eq!(engine.selected_text().as_deref(), Some("Hello\nSecond"));

    engine.clear_selection();
    assert_eq!(engine.selected_text(), None);
    assert!(engine.snapshot().selection.is_none());
}

#[test]
fn input_encoding_keys_decckm_paste_and_sgr_mouse() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);

    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Char('c'),
            modifiers: Modifiers::CTRL,
        }),
        vec![0x03]
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Char('a'),
            modifiers: Modifiers::CTRL,
        }),
        vec![0x01]
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Char('f'),
            modifiers: Modifiers::ALT,
        }),
        b"\x1bf".to_vec()
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Enter,
            modifiers: Modifiers::empty(),
        }),
        b"\r".to_vec()
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Backspace,
            modifiers: Modifiers::empty(),
        }),
        vec![0x7f]
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Backspace,
            modifiers: Modifiers::CTRL,
        }),
        vec![0x08]
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Tab,
            modifiers: Modifiers::SHIFT,
        }),
        b"\x1b[Z".to_vec()
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::F(1),
            modifiers: Modifiers::empty(),
        }),
        b"\x1bOP".to_vec()
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::F(5),
            modifiers: Modifiers::CTRL,
        }),
        b"\x1b[15;5~".to_vec()
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Delete,
            modifiers: Modifiers::empty(),
        }),
        b"\x1b[3~".to_vec()
    );

    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Up,
            modifiers: Modifiers::empty(),
        }),
        b"\x1b[A".to_vec()
    );
    engine.process_bytes(b"\x1b[?1h");
    assert!(engine.mode_flags().contains(TerminalModeFlags::APP_CURSOR));
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Up,
            modifiers: Modifiers::empty(),
        }),
        b"\x1bOA".to_vec()
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Right,
            modifiers: Modifiers::CTRL,
        }),
        b"\x1b[1;5C".to_vec()
    );

    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Paste("hello".to_string())),
        b"hello".to_vec()
    );
    engine.process_bytes(b"\x1b[?2004h");
    assert!(engine.mode_flags().contains(TerminalModeFlags::BRACKETED_PASTE));
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Paste("hello\nworld".to_string())),
        b"\x1b[200~hello\nworld\x1b[201~".to_vec()
    );

    assert!(
        engine
            .encode_input(&TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(MouseButton::Left),
                col: 4,
                row: 9,
                modifiers: Modifiers::empty(),
            })
            .is_empty()
    );
    engine.process_bytes(b"\x1b[?1000h\x1b[?1006h");
    assert!(engine.mode_flags().contains(TerminalModeFlags::SGR_MOUSE));
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::Left),
            col: 4,
            row: 9,
            modifiers: Modifiers::empty(),
        }),
        b"\x1b[<0;5;10M".to_vec()
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Release,
            button: Some(MouseButton::Left),
            col: 4,
            row: 9,
            modifiers: Modifiers::empty(),
        }),
        b"\x1b[<0;5;10m".to_vec()
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::WheelUp),
            col: 2,
            row: 3,
            modifiers: Modifiers::CTRL,
        }),
        b"\x1b[<80;3;4M".to_vec()
    );

    engine.process_bytes(b"\x1b[?1004h");
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::FocusChanged(true)),
        b"\x1b[I".to_vec()
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::FocusChanged(false)),
        b"\x1b[O".to_vec()
    );
}

#[test]
fn dsr_device_status_report_queues_pty_write() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);
    engine.process_bytes(b"\x1b[4;7H\x1b[6n");
    let writes = engine.take_pty_writes();
    assert_eq!(writes, vec![b"\x1b[4;7R".to_vec()]);
    assert!(engine.take_pty_writes().is_empty());
}

#[test]
fn selection_while_scrolled_back_and_wide_char_search() {
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 3), 50);
    engine.process_bytes("你好世界\r\nalpha\r\nbeta\r\ngamma\r\ndelta\r\n".as_bytes());

    let cjk_matches = engine.search_text("你好");
    assert_eq!(cjk_matches.len(), 1);
    assert_eq!((cjk_matches[0].1, cjk_matches[0].2), (0, 4));
    assert!(cjk_matches[0].0 < 0);

    engine.scroll_to_top();
    assert!(engine.display_offset() > 0);
    let top_snap = engine.snapshot();
    assert_eq!(row_text(&top_snap, 0), "你好世界");

    engine.start_selection_at(0, 0);
    engine.update_selection_at(3, 0);
    assert_eq!(engine.selected_text().as_deref(), Some("你好"));
    assert!(engine.is_viewport_cell_selected(0, 0));
    assert!(engine.is_viewport_cell_selected(3, 0));
    assert!(!engine.is_viewport_cell_selected(4, 0));
}

#[test]
fn scrollback_capacity_sanitization_and_resize_bounds() {
    let mut engine = TerminalEngine::with_default_scrollback(TerminalSize::new(0, 0));
    assert_eq!(engine.scrollback_capacity(), DEFAULT_SCROLLBACK_LINES);
    assert_eq!(engine.size().cols, MIN_COLS);
    assert_eq!(engine.size().rows, MIN_ROWS);

    engine.resize(TerminalSize::new(20, 3));
    engine.set_scrollback_capacity(5);
    for i in 0..20 {
        engine.process_bytes(format!("row-{i:02}\r\n").as_bytes());
    }
    assert_eq!(engine.history_len(), 5);

    engine.set_scrollback_capacity(2);
    assert_eq!(engine.history_len(), 2);
}

#[test]
fn input_encoding_all_function_keys_editing_keys_and_x10_mouse() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);

    let expected_fn: [(u8, &[u8]); 12] = [
        (1, b"\x1bOP"),
        (2, b"\x1bOQ"),
        (3, b"\x1bOR"),
        (4, b"\x1bOS"),
        (5, b"\x1b[15~"),
        (6, b"\x1b[17~"),
        (7, b"\x1b[18~"),
        (8, b"\x1b[19~"),
        (9, b"\x1b[20~"),
        (10, b"\x1b[21~"),
        (11, b"\x1b[23~"),
        (12, b"\x1b[24~"),
    ];
    for (n, expected) in expected_fn {
        assert_eq!(
            engine.encode_input(&TerminalInputEvent::Key {
                code: KeyCode::F(n),
                modifiers: Modifiers::empty(),
            }),
            expected
        );
    }

    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Home,
            modifiers: Modifiers::empty(),
        }),
        b"\x1b[H"
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::End,
            modifiers: Modifiers::empty(),
        }),
        b"\x1b[F"
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Insert,
            modifiers: Modifiers::empty(),
        }),
        b"\x1b[2~"
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::PageUp,
            modifiers: Modifiers::empty(),
        }),
        b"\x1b[5~"
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::PageDown,
            modifiers: Modifiers::empty(),
        }),
        b"\x1b[6~"
    );

    engine.process_bytes(b"\x1b[?2004h");
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Paste("a\x1b[201~b".to_string())),
        b"\x1b[200~ab\x1b[201~"
    );

    engine.process_bytes(b"\x1b[?1049h");
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::WheelUp),
            col: 0,
            row: 0,
            modifiers: Modifiers::empty(),
        }),
        b"\x1b[A"
    );
    engine.process_bytes(b"\x1b[?1049l");

    engine.process_bytes(b"\x1b[?1000h");
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::Left),
            col: 0,
            row: 0,
            modifiers: Modifiers::empty(),
        }),
        vec![0x1b, b'[', b'M', 32, 33, 33]
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Release,
            button: Some(MouseButton::Left),
            col: 0,
            row: 0,
            modifiers: Modifiers::empty(),
        }),
        vec![0x1b, b'[', b'M', 35, 33, 33]
    );
}

#[test]
fn scrollback_150_lines_incremental_scroll_exact_contents_and_cursor_hidden() {
    let rows = 10;
    let mut engine = TerminalEngine::new(TerminalSize::new(40, rows as u16), 1_000);
    for i in 1..=150 {
        if i < 150 {
            engine.process_bytes(format!("Line {i:03}\r\n").as_bytes());
        } else {
            engine.process_bytes(format!("Line {i:03}").as_bytes());
        }
    }

    assert_eq!(engine.history_len(), 140);
    assert_eq!(engine.display_offset(), 0);

    let live_snap = engine.snapshot();
    assert_eq!(live_snap.display_offset, 0);
    assert_eq!(live_snap.history_size, 140);
    assert_eq!(row_text(&live_snap, 0), "Line 141");
    assert_eq!(row_text(&live_snap, 9), "Line 150");
    assert!(live_snap.cursor.visible);
    assert_eq!(live_snap.cursor.row, 9);

    engine.scroll_lines(-5);
    engine.scroll_lines(i32::MIN);
    assert_eq!(engine.display_offset(), 0);

    engine.scroll_lines(1);
    let snap1 = engine.snapshot();
    assert_eq!(snap1.display_offset, 1);
    assert_eq!(row_text(&snap1, 0), "Line 140");
    assert_eq!(row_text(&snap1, 9), "Line 149");
    assert!(!snap1.cursor.visible);

    engine.scroll_lines(9);
    let snap10 = engine.snapshot();
    assert_eq!(snap10.display_offset, 10);
    assert_eq!(row_text(&snap10, 0), "Line 131");
    assert_eq!(row_text(&snap10, 9), "Line 140");
    assert!(!snap10.cursor.visible);

    engine.scroll_lines(60);
    let mid_snap = engine.snapshot();
    assert_eq!(mid_snap.display_offset, 70);
    assert_eq!(row_text(&mid_snap, 0), "Line 071");
    assert_eq!(row_text(&mid_snap, 9), "Line 080");
    assert!(!mid_snap.cursor.visible);

    engine.scroll_lines(i32::MAX);
    assert_eq!(engine.display_offset(), 140);
    let top_snap = engine.snapshot();
    assert_eq!(top_snap.display_offset, 140);
    assert_eq!(row_text(&top_snap, 0), "Line 001");
    assert_eq!(row_text(&top_snap, 9), "Line 010");
    assert!(!top_snap.cursor.visible);

    engine.scroll_lines(-40);
    assert_eq!(engine.display_offset(), 100);
    let down_snap = engine.snapshot();
    assert_eq!(row_text(&down_snap, 0), "Line 041");
    assert_eq!(row_text(&down_snap, 9), "Line 050");
    assert!(!down_snap.cursor.visible);

    engine.scroll_to_bottom();
    let bottom_again = engine.snapshot();
    assert_eq!(bottom_again.display_offset, 0);
    assert_eq!(row_text(&bottom_again, 0), "Line 141");
    assert_eq!(row_text(&bottom_again, 9), "Line 150");
    assert!(bottom_again.cursor.visible);

    engine.process_bytes(b"\x1b[2J\x1b[HPrompt>");
    assert!(engine.history_len() > 0);
    assert_eq!(engine.snapshot().cursor.row, 0);
    assert!(engine.snapshot().cursor.visible);

    engine.scroll_lines(2);
    let post_clear_scrolled = engine.snapshot();
    assert_eq!(post_clear_scrolled.display_offset, 2);
    assert!(
        !post_clear_scrolled.cursor.visible,
        "cursor must remain hidden whenever display_offset > 0"
    );
}

#[test]
fn mouse_wheel_never_emits_bytes_on_primary_screen_when_mouse_tracking_off() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 500);
    engine.process_bytes(b"normal shell output\r\n");

    assert!(!engine.mode_flags().contains(TerminalModeFlags::ALT_SCREEN));
    assert!(
        !engine.mode_flags().intersects(
            TerminalModeFlags::MOUSE_REPORT_CLICK
                | TerminalModeFlags::MOUSE_DRAG
                | TerminalModeFlags::MOUSE_MOTION
        )
    );

    for button in [MouseButton::WheelUp, MouseButton::WheelDown] {
        for kind in [MouseEventKind::Press, MouseEventKind::Release] {
            for mods in [
                Modifiers::empty(),
                Modifiers::SHIFT,
                Modifiers::CTRL,
                Modifiers::ALT,
            ] {
                let encoded = engine.encode_input(&TerminalInputEvent::Mouse {
                    kind,
                    button: Some(button),
                    col: 10,
                    row: 5,
                    modifiers: mods,
                });
                assert!(
                    encoded.is_empty(),
                    "primary screen wheel ({button:?}, {kind:?}, {mods:?}) must not emit bytes, got {encoded:?}"
                );
            }
        }
    }

    engine.process_bytes(b"\x1b[?1049h");
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::WheelDown),
            col: 0,
            row: 0,
            modifiers: Modifiers::empty(),
        }),
        b"\x1b[B"
    );
    engine.process_bytes(b"\x1b[?1007l");
    assert!(
        engine
            .encode_input(&TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(MouseButton::WheelDown),
                col: 0,
                row: 0,
                modifiers: Modifiers::empty(),
            })
            .is_empty()
    );
    engine.process_bytes(b"\x1b[?1007h\x1b[?1049l");
    assert!(
        engine
            .encode_input(&TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(MouseButton::WheelUp),
                col: 0,
                row: 0,
                modifiers: Modifiers::empty(),
            })
            .is_empty()
    );
}

#[test]
fn repeated_shrink_and_grow_resize_preserves_snapshot_invariants() {
    let mut engine = TerminalEngine::new(TerminalSize::new(120, 30), 2_000);
    for i in 0..80 {
        let line = format!(
            "row-{i:03} alpha beta gamma delta epsilon 你好世界 [marker-{i:03}]\r\n"
        );
        engine.process_bytes(line.as_bytes());
    }

    engine.scroll_lines(15);
    assert_eq!(engine.display_offset(), 15);

    let sequence = [
        (100, 30),
        (80, 24),
        (40, 12),
        (20, 8),
        (60, 16),
        (110, 28),
        (150, 40),
        (75, 20),
        (120, 30),
    ];

    for (cols, rows) in sequence {
        let target = TerminalSize::with_cell_px(cols, rows, 8, 18);
        engine.resize(target);
        let snap = engine.snapshot();

        assert_eq!(snap.size, target);
        assert_eq!(snap.rows.len(), rows as usize);
        assert!(snap.display_offset <= snap.history_size);
        assert!(snap.cursor.col < cols as usize);
        assert!(snap.cursor.row < rows as usize);
        if snap.display_offset > 0 {
            assert!(!snap.cursor.visible);
        }
        for r in 0..rows as usize {
            assert_eq!(snap.row_cells(r).len(), cols as usize);
        }
    }

    engine.scroll_to_bottom();
    let final_snap = engine.snapshot();
    assert_eq!(final_snap.display_offset, 0);
    assert!(final_snap.cursor.visible);
    assert!(!engine.search_text("marker-079").is_empty());
    assert!(!engine.search_text("你好世界").is_empty());
}

// --- Wave 2B New Performance & Damage-Invariant Unit Tests ---

#[test]
fn incremental_damage_reuses_undamaged_row_arcs_and_updates_dirty_row() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 1_000);
    for r in 0..24 {
        engine.process_bytes(format!("\x1b[{};1Hline-{r:02} static content", r + 1).as_bytes());
    }
    let snap1 = engine.sync_snapshot();

    // Dirty ONLY row 23 (0-based)
    engine.process_bytes(b"\x1b[24;1H\x1b[2Kprompt updated!");
    let snap2 = engine.sync_snapshot();

    assert_ne!(snap1.generation, snap2.generation);
    assert_eq!(snap2.damaged_rows_hint, 1u64 << 23);

    // Undamaged rows 0..23 MUST share the exact same Arc<TerminalRow> pointer & generation!
    for r in 0..23 {
        assert!(
            Arc::ptr_eq(&snap1.rows[r], &snap2.rows[r]),
            "row {r} was undamaged and must reuse its Arc<TerminalRow>"
        );
        assert_eq!(snap1.rows[r].generation, snap2.rows[r].generation);
    }
    // Row 23 MUST be rebuilt with the new generation and text.
    assert!(!Arc::ptr_eq(&snap1.rows[23], &snap2.rows[23]));
    assert_eq!(snap2.rows[23].generation, snap2.generation);
    assert_eq!(row_text(&snap2, 23), "prompt updated!");

    // Repeated sync with no mutation returns the exact same Arc<TerminalSnapshot>.
    let snap3 = engine.sync_snapshot();
    assert!(Arc::ptr_eq(&snap2, &snap3));
}

#[test]
fn content_hash_is_stable_across_scroll_shifts_and_scroll_reuses_arcs() {
    let mut engine = TerminalEngine::new(TerminalSize::new(60, 10), 1_000);
    for i in 0..40 {
        engine.process_bytes(format!("log-entry-{i:03} payload\r\n").as_bytes());
    }
    let snap_live = engine.sync_snapshot();
    let hash_row0_live = snap_live.rows[0].content_hash;

    // Scroll up by 1 line: old row 0 shifts down to row 1 with identical Arc & content_hash!
    engine.scroll_lines(1);
    let snap_up1 = engine.sync_snapshot();
    assert!(Arc::ptr_eq(&snap_live.rows[0], &snap_up1.rows[1]));
    assert_eq!(snap_up1.rows[1].content_hash, hash_row0_live);
    assert_eq!(row_text(&snap_up1, 1), row_text(&snap_live, 0));

    // Now push 1 live newline (full TermDamage::Full scroll) and confirm content_hash still matches!
    engine.scroll_to_bottom();
    let before_scroll = engine.sync_snapshot();
    let old_row5_hash = before_scroll.rows[5].content_hash;
    engine.process_bytes(b"brand new bottom line\r\n");
    let after_scroll = engine.sync_snapshot();
    assert_eq!(
        after_scroll.rows[4].content_hash, old_row5_hash,
        "content_hash must remain identical when a row scrolls vertically"
    );
}

#[test]
fn compact_cell_packing_and_row_flags_classification() {
    assert_eq!(std::mem::size_of::<CompactCell>(), 16);
    let mut engine = TerminalEngine::new(TerminalSize::new(60, 4), 100);
    // Row 0: pure ASCII with default bg
    engine.process_bytes(b"\x1b[1;1Hhello ASCII 123");
    // Row 1: ASCII with explicit bg + underline
    engine.process_bytes(b"\x1b[2;1H\x1b[4;48;2;10;20;30mstyled\x1b[0m");
    // Row 2: blank row
    // Row 3: Nerd Font PUA icon
    engine.process_bytes("\x1b[4;1H\u{e0b0} icon".as_bytes());

    let snap = engine.sync_snapshot();
    let r0 = snap.row(0).unwrap();
    assert!(r0.row_flags.contains(RowFlags::ASCII_ONLY));
    assert!(!r0.row_flags.contains(RowFlags::HAS_EXPLICIT_BG));
    assert!(!r0.row_flags.contains(RowFlags::HAS_DECORATIONS));
    assert_eq!(r0.last_visible_col, Some(14));
    assert!(r0.extras.is_none());

    let r1 = snap.row(1).unwrap();
    assert!(r1.row_flags.contains(RowFlags::ASCII_ONLY));
    assert!(r1.row_flags.contains(RowFlags::HAS_EXPLICIT_BG));
    assert!(r1.row_flags.contains(RowFlags::HAS_DECORATIONS));
    assert_eq!(
        r1.cells[0].bg,
        PackedColor::rgb(RgbColor::new(10, 20, 30))
    );

    let r2 = snap.row(2).unwrap();
    assert!(r2.row_flags.contains(RowFlags::ASCII_ONLY));
    assert_eq!(r2.last_visible_col, None);

    let r3 = snap.row(3).unwrap();
    assert!(!r3.row_flags.contains(RowFlags::ASCII_ONLY));
    assert!(r3.row_flags.contains(RowFlags::HAS_WIDE_OR_ICON));
}

#[test]
fn fast_ascii_search_matches_case_sensitivity_and_mixed_cjk_rows() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 10), 1_000);
    engine.process_bytes(
        "pure ascii ERROR_42 and error_42 line\r\n\
         你好 ERROR_42 世界 error_42 mixed\r\n\
         no match here\r\n"
            .as_bytes(),
    );

    let ci = engine.search_text_with_options("error_42", false);
    assert_eq!(ci.len(), 4);
    // Row 0: pure ASCII fast path ("pure ascii " = 11..19, " and " = 24..32)
    assert_eq!((ci[0].1, ci[0].2), (11, 19));
    assert_eq!((ci[1].1, ci[1].2), (24, 32));
    // Row 1: CJK fallback ("你好 " = 5..13, " 世界 " = 19..27)
    assert_eq!((ci[2].1, ci[2].2), (5, 13));
    assert_eq!((ci[3].1, ci[3].2), (19, 27));

    let cs = engine.search_text_with_options("ERROR_42", true);
    assert_eq!(cs.len(), 2);
    assert_eq!((cs[0].1, cs[0].2), (11, 19));
    assert_eq!((cs[1].1, cs[1].2), (5, 13));
}
