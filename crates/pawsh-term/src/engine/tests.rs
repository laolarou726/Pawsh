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
    assert!(
        snap.cell_at(2, 0)
            .unwrap()
            .flags
            .contains(CellFlags::HAS_UNDERLINE_COLOR)
    );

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
    assert!(
        snap.row(0)
            .unwrap()
            .row_flags
            .contains(RowFlags::HAS_DECORATIONS)
    );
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
    assert!(
        snap.cell_at(4, 0)
            .unwrap()
            .flags
            .contains(CellFlags::HAS_ZEROWIDTH)
    );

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
    assert!(
        engine
            .mode_flags()
            .contains(TerminalModeFlags::BRACKETED_PASTE)
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Paste("hello\nworld".to_string())),
        b"\x1b[200~hello\nworld\x1b[201~".to_vec()
    );

    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::Left),
            col: 4,
            row: 9,
            modifiers: Modifiers::empty(),
            pixel: None,
        }),
        [] as [u8; 0]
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
            pixel: None,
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
            pixel: None,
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
            pixel: None,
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
    assert_eq!(engine.take_pty_writes(), [] as [Vec<u8>; 0]);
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
            pixel: None,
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
            pixel: None,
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
            pixel: None,
        }),
        vec![0x1b, b'[', b'M', 35, 33, 33]
    );
}

#[test]
fn scrollback_150_lines_incremental_scroll_exact_contents_and_cursor_hidden() {
    let rows: u16 = 10;
    let mut engine = TerminalEngine::new(TerminalSize::new(40, rows), 1_000);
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
    assert!(!engine.mode_flags().intersects(
        TerminalModeFlags::MOUSE_REPORT_CLICK
            | TerminalModeFlags::MOUSE_DRAG
            | TerminalModeFlags::MOUSE_MOTION
    ));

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
                    pixel: None,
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
            pixel: None,
        }),
        b"\x1b[B"
    );
    engine.process_bytes(b"\x1b[?1007l");
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::WheelDown),
            col: 0,
            row: 0,
            modifiers: Modifiers::empty(),
            pixel: None,
        }),
        [] as [u8; 0]
    );
    engine.process_bytes(b"\x1b[?1007h\x1b[?1049l");
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::WheelUp),
            col: 0,
            row: 0,
            modifiers: Modifiers::empty(),
            pixel: None,
        }),
        [] as [u8; 0]
    );
}

#[test]
fn repeated_shrink_and_grow_resize_preserves_snapshot_invariants() {
    let mut engine = TerminalEngine::new(TerminalSize::new(120, 30), 2_000);
    for i in 0..80 {
        let line =
            format!("row-{i:03} alpha beta gamma delta epsilon 你好世界 [marker-{i:03}]\r\n");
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
    assert_ne!(
        engine.search_text("marker-079"),
        [] as [(i32, usize, usize); 0]
    );
    assert_ne!(
        engine.search_text("你好世界"),
        [] as [(i32, usize, usize); 0]
    );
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
    assert_eq!(size_of::<CompactCell>(), 16);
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
    assert_eq!(r1.cells[0].bg, PackedColor::rgb(RgbColor::new(10, 20, 30)));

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

// --- Wave 1C OSC 133 Semantic Blocks, OSC 7 CWD, Collapse Projection & IntelliSense Tests ---

#[test]
fn osc133_parses_signed_unsigned_and_hex_windows_exit_codes_and_formats_summary() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 500);
    let stream = concat!(
        "\x1b]133;A\x07PS> \x1b]133;B\x07winget upgrade --all\r\n\x1b]133;C\x07line1\r\nline2\r\n\x1b]133;D;-1978335188\x07",
        "\x1b]133;A\x07PS> \x1b]133;B\x07ctrl_c_unsigned\r\n\x1b]133;C\x07aborted\r\n\x1b]133;D;3221225786\x07",
        "\x1b]133;A\x07PS> \x1b]133;B\x07hex_hresult\r\n\x1b]133;C\x07failed\r\n\x1b]133;D;0x80070005\x07",
        "\x1b]133;A\x07PS> \x1b]133;B\x07kv_only\r\n\x1b]133;C\x07ok\r\n\x1b]133;D;aid=42\x07",
    );
    engine.process_bytes(stream.as_bytes());

    let blocks = engine.command_blocks();
    assert_eq!(blocks.len(), 4);
    assert_eq!(
        blocks[0].state,
        CommandBlockState::Finished {
            exit_code: Some(0x8A15_002C_u32.cast_signed())
        }
    );
    assert_eq!(
        blocks[1].state,
        CommandBlockState::Finished {
            exit_code: Some(0xC000_013A_u32.cast_signed())
        }
    );
    assert_eq!(
        blocks[2].state,
        CommandBlockState::Finished {
            exit_code: Some(0x8007_0005_u32.cast_signed())
        }
    );
    assert_eq!(
        blocks[3].state,
        CommandBlockState::Finished { exit_code: None }
    );

    // Collapsing the HRESULT block renders canonical hex in the summary row.
    let winget_id = blocks[0].id;
    assert!(engine.toggle_block_collapsed(winget_id));
    let snap = engine.sync_snapshot();
    let has_hex_summary = snap.rows.iter().any(|row| {
        let text: String = row.cells.iter().map(|c| c.ch).collect();
        text.contains("exit 0x8A15002C")
    });
    assert!(
        has_hex_summary,
        "collapsed summary should render HRESULT in hex"
    );
}

#[test]
fn osc133_split_chunks_bel_and_st_exit_codes_and_title_passthrough() {
    let stream = concat!(
        "\x1b]0;shell-title\x07",
        "\x1b]133;A\x07$ \x1b]133;B\x07echo hello world\r\n\x1b]133;C\x07hello world\r\nline two\r\n\x1b]133;D;0\x07",
        "\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\false --flag\r\n\x1b]133;C\x1b\\err output\r\n\x1b]133;D;127\x1b\\",
        "\x1b]133;A\x07$ \x1b]133;B\x07sigkill_cmd\r\n\x1b]133;C\x07killed\r\n\x1b]133;D;-9\x07",
        "\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\no_code\r\n\x1b]133;C\x1b\\done\r\n\x1b]133;D\x1b\\",
        "\x1b]2;after-title\x1b\\\x07",
    );

    // Feed 1 byte at a time AND in irregular chunk sizes to stress every scanner boundary!
    for chunk_size in [1usize, 2, 3, 7, 13, stream.len()] {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 500);
        for chunk in stream.as_bytes().chunks(chunk_size) {
            engine.process_bytes(chunk);
        }

        assert_eq!(
            engine.title(),
            Some("after-title"),
            "chunk_size={chunk_size}"
        );
        assert_eq!(
            engine.bell_count(),
            1,
            "only explicit BEL outside OSC must ring"
        );

        let blocks = engine.command_blocks();
        assert_eq!(blocks.len(), 4, "chunk_size={chunk_size}");

        assert_eq!(blocks[0].command_text, "echo hello world");
        assert_eq!(
            blocks[0].state,
            CommandBlockState::Finished { exit_code: Some(0) }
        );
        assert_eq!(
            engine.extract_block_output(blocks[0].id).as_deref(),
            Some("hello world\nline two")
        );

        assert_eq!(blocks[1].command_text, "false --flag");
        assert_eq!(
            blocks[1].state,
            CommandBlockState::Finished {
                exit_code: Some(127)
            }
        );
        assert_eq!(
            engine.extract_block_output(blocks[1].id).as_deref(),
            Some("err output")
        );

        assert_eq!(blocks[2].command_text, "sigkill_cmd");
        assert_eq!(
            blocks[2].state,
            CommandBlockState::Finished {
                exit_code: Some(-9)
            }
        );
        assert_eq!(
            engine.extract_block_output(blocks[2].id).as_deref(),
            Some("killed")
        );

        assert_eq!(blocks[3].command_text, "no_code");
        assert_eq!(
            blocks[3].state,
            CommandBlockState::Finished { exit_code: None }
        );
        assert_eq!(
            engine.extract_block_output(blocks[3].id).as_deref(),
            Some("done")
        );

        let events = engine.take_block_events();
        assert_eq!(events.len(), 16, "4 blocks * (A, B, C, D) events");
        assert_eq!(
            engine.take_block_events(),
            [] as [(CommandBlockId, Osc133Marker); 0]
        );
    }
}

#[test]
fn osc133_c_before_newline_and_nested_interrupted_prompts_and_stray_markers() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 500);

    // Stray startup D without any preceding block must be ignored safely.
    engine.process_bytes(b"\x1b]133;D;0\x07");
    assert_eq!(engine.command_blocks(), []);

    // Pattern 2: shell emits C BEFORE `\r\n` (e.g. PowerShell/ConPTY fixture).
    engine.process_bytes(
        b"\x1b]133;A\x07PS> \x1b]133;B\x07Get-ChildItem\x1b]133;C\x07\r\nfile_a.rs\r\nfile_b.rs\r\n\x1b]133;D;0\x07",
    );
    assert_eq!(engine.command_blocks().len(), 1);
    let b0 = &engine.command_blocks()[0];
    assert_eq!(b0.command_text, "Get-ChildItem");
    assert_eq!(
        engine.extract_block_output(b0.id).as_deref(),
        Some("file_a.rs\nfile_b.rs")
    );

    // Zero-output command (`true`).
    engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07true\r\n\x1b]133;C\x07\x1b]133;D;0\x07");
    assert_eq!(engine.command_blocks().len(), 2);
    let b1 = &engine.command_blocks()[1];
    assert_eq!(b1.command_text, "true");
    assert_eq!(b1.output_start_abs_line, None);
    assert_eq!(engine.extract_block_output(b1.id).as_deref(), Some(""));

    // Interrupted running command (A -> B -> C -> A without D) closes cleanly with exit_code None.
    engine.process_bytes(
        b"\x1b]133;A\x07$ \x1b]133;B\x07sleep 99\r\n\x1b]133;C\x07partial\r\n^C\r\n\x1b]133;A\x07$ \x1b]133;B\x07",
    );
    assert_eq!(engine.command_blocks().len(), 4);
    assert_eq!(
        engine.command_blocks()[2].state,
        CommandBlockState::Finished { exit_code: None }
    );
    assert_eq!(
        engine
            .extract_block_output(engine.command_blocks()[2].id)
            .as_deref(),
        Some("partial\n^C")
    );
    assert_eq!(
        engine.command_blocks()[3].state,
        CommandBlockState::Prompting
    );

    // Blank Enter / repeated prompt (A -> B -> A) reuses the active Prompting slot.
    let prompting_id = engine.command_blocks()[3].id;
    engine.process_bytes(b"\r\n\x1b]133;A\x07$ \x1b]133;B\x07pwd");
    assert_eq!(engine.command_blocks().len(), 4);
    assert_eq!(engine.command_blocks()[3].id, prompting_id);
    assert_eq!(
        engine.extract_block_command(prompting_id).as_deref(),
        Some("pwd")
    );
}

#[test]
fn osc7_cwd_parsing_unix_windows_percent_encoding_and_dedup() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);
    assert_eq!(engine.cwd(), None);
    assert_eq!(engine.take_cwd_change(), None);

    // Unix file://host/path with percent-encoded space & UTF-8 bytes
    engine.process_bytes(b"\x1b]7;file://devbox/home/alice/my%20projects/%E4%B8%AD%E6%96%87\x07");
    assert_eq!(engine.cwd(), Some("/home/alice/my projects/中文"));
    assert_eq!(
        engine.take_cwd_change().as_deref(),
        Some("/home/alice/my projects/中文")
    );
    // Duplicate OSC 7 with same path must not re-fire dirty event
    engine.process_bytes(b"\x1b]7;file://devbox/home/alice/my%20projects/%E4%B8%AD%E6%96%87\x1b\\");
    assert_eq!(engine.take_cwd_change(), None);

    // Windows file:///C:/Users/... with ST terminator split across chunks
    let win_osc = b"\x1b]7;file:///C:/Users/Alice%20Smith/Code\x1b\\";
    for b in win_osc.chunks(3) {
        engine.process_bytes(b);
    }
    assert_eq!(engine.cwd(), Some("C:/Users/Alice Smith/Code"));
    assert_eq!(
        engine.snapshot().cwd.as_deref(),
        Some("C:/Users/Alice Smith/Code")
    );
    assert_eq!(
        engine.take_cwd_change().as_deref(),
        Some("C:/Users/Alice Smith/Code")
    );
}

#[test]
fn osc133_ring_cap_2000_and_scrollback_capacity_exact_abs_line_tracking() {
    // 1. Ring cap eviction (> MAX_COMMAND_BLOCKS = 2,000) with generous scrollback.
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 20_000);
    for i in 0..(MAX_COMMAND_BLOCKS + 150) {
        let seq = format!(
            "\x1b]133;A\x07$ \x1b]133;B\x07cmd_{i:04}\r\n\x1b]133;C\x07out_{i:04}\r\n\x1b]133;D;0\x07"
        );
        engine.process_bytes(seq.as_bytes());
    }
    assert_eq!(engine.command_blocks().len(), MAX_COMMAND_BLOCKS);
    let last_block = engine.command_blocks().last().unwrap();
    assert_eq!(
        last_block.command_text,
        format!("cmd_{:04}", MAX_COMMAND_BLOCKS + 149)
    );
    assert_eq!(
        engine.extract_block_output(last_block.id).as_deref(),
        Some(format!("out_{:04}", MAX_COMMAND_BLOCKS + 149).as_str())
    );

    // 2. Small scrollback capacity (scrollback_lines = 40) pushed far past capacity:
    //    TermProxy must keep abs_line exact even when history_size saturates at 40!
    let mut small = TerminalEngine::new(TerminalSize::new(60, 10), 40);
    for i in 0..200 {
        let seq = format!(
            "\x1b]133;A\x07$ \x1b]133;B\x07echo #{i:03}\r\n\x1b]133;C\x07val_{i:03}_a\r\nval_{i:03}_b\r\n\x1b]133;D;0\x07"
        );
        small.process_bytes(seq.as_bytes());
    }
    assert_eq!(small.history_len(), 40);
    assert!(
        small.command_blocks().len() < 40,
        "evicted scrollback blocks must be pruned automatically"
    );
    // Every retained block's extracted output must match its exact command number!
    for block in small.command_blocks() {
        let num = block.command_text.strip_prefix("echo #").unwrap();
        let expected_b = format!("val_{num}_b");
        let extracted = small.extract_block_output(block.id).unwrap();
        assert!(
            extracted.contains(&expected_b),
            "abs_line drift detected for {}: got {:?}",
            block.command_text,
            extracted
        );
    }
}

#[test]
fn osc133_collapse_expand_projection_preserves_grid_and_remaps_cursor() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 10), 200);
    // No blocks yet -> visible_blocks must reuse static zero-alloc empty Arc!
    let empty_snap = engine.sync_snapshot();
    assert!(Arc::ptr_eq(
        &empty_snap.visible_blocks,
        &pawsh_core::empty_visible_blocks()
    ));

    engine.process_bytes(
        b"\x1b]133;A\x07$ \x1b]133;B\x07seq 1 5\r\n\x1b]133;C\x07out-1\r\nout-2\r\nout-3\r\nout-4\r\nout-5\r\n\x1b]133;D;0\x07\
          \x1b]133;A\x07$ \x1b]133;B\x07next_cmd",
    );

    let b0_id = engine.command_blocks()[0].id;
    let expanded = engine.sync_snapshot();
    assert_eq!(row_text(&expanded, 0), "$ seq 1 5");
    assert_eq!(row_text(&expanded, 1), "out-1");
    assert_eq!(row_text(&expanded, 5), "out-5");
    assert_eq!(row_text(&expanded, 6), "$ next_cmd");
    assert_eq!(expanded.cursor.row, 6);
    assert_eq!(expanded.cursor.col, 10);
    assert!(expanded.cursor.visible);
    assert_eq!(expanded.visible_blocks.len(), 2);
    assert_eq!(
        (
            expanded.visible_blocks[0].start_row,
            expanded.visible_blocks[0].end_row
        ),
        (0, 5)
    );

    // Collapse block 0: 5 output lines fold into 1 summary row; "$ next_cmd" & cursor shift up to row 2!
    assert!(engine.toggle_block_collapsed(b0_id));
    let collapsed = engine.sync_snapshot();
    assert_eq!(row_text(&collapsed, 0), "$ seq 1 5");
    let summary = row_text(&collapsed, 1);
    assert!(
        summary.starts_with("▶ 5 lines collapsed · exit 0"),
        "unexpected collapsed summary row: {summary:?}"
    );
    assert_eq!(row_text(&collapsed, 2), "$ next_cmd");
    assert_eq!(collapsed.cursor.row, 2);
    assert_eq!(collapsed.cursor.col, 10);
    assert!(collapsed.cursor.visible);
    assert_eq!(collapsed.visible_blocks.len(), 2);
    assert!(collapsed.visible_blocks[0].collapsed);
    assert_eq!(collapsed.visible_blocks[0].hidden_lines, 5);
    assert_eq!(
        (
            collapsed.visible_blocks[0].start_row,
            collapsed.visible_blocks[0].end_row
        ),
        (0, 1)
    );
    assert_eq!(
        (
            collapsed.visible_blocks[1].start_row,
            collapsed.visible_blocks[1].end_row
        ),
        (2, 2)
    );

    // Underlying grid is NEVER mutated: extract_block_output still returns all 5 lines!
    assert_eq!(
        engine.extract_block_output(b0_id).as_deref(),
        Some("out-1\nout-2\nout-3\nout-4\nout-5")
    );

    // Entering alt-screen suppresses collapsed projection & visible_blocks cleanly.
    engine.process_bytes(b"\x1b[?1049h\x1b[Hvim buffer");
    let alt_snap = engine.sync_snapshot();
    assert_eq!(row_text(&alt_snap, 0), "vim buffer");
    assert!(Arc::ptr_eq(
        &alt_snap.visible_blocks,
        &pawsh_core::empty_visible_blocks()
    ));

    // Leaving alt-screen restores collapsed projection seamlessly.
    engine.process_bytes(b"\x1b[?1049l");
    let restored_collapsed = engine.sync_snapshot();
    assert!(row_text(&restored_collapsed, 1).starts_with("▶ 5 lines collapsed"));
    assert_eq!(restored_collapsed.cursor.row, 2);

    // Expanding block 0 restores exact original rows & cursor position.
    assert!(engine.set_block_collapsed(b0_id, false));
    assert!(!engine.set_block_collapsed(b0_id, false)); // idempotent
    let expanded_again = engine.sync_snapshot();
    assert_eq!(row_text(&expanded_again, 1), "out-1");
    assert_eq!(row_text(&expanded_again, 5), "out-5");
    assert_eq!(row_text(&expanded_again, 6), "$ next_cmd");
    assert_eq!(expanded_again.cursor.row, 6);
}

#[test]
fn osc133_collapse_with_scrollback_and_clamped_display_offset() {
    let mut engine = TerminalEngine::new(TerminalSize::new(60, 8), 500);
    for i in 0..12 {
        let mut seq = format!("\x1b]133;A\x07$ \x1b]133;B\x07job_{i:02}\r\n\x1b]133;C\x07");
        for l in 0..4 {
            let _ = std::fmt::Write::write_fmt(&mut seq, format_args!("j{i:02}_line_{l}\r\n"));
        }
        seq.push_str("\x1b]133;D;0\x07");
        engine.process_bytes(seq.as_bytes());
    }
    engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07live");

    // Collapse the last 3 finished blocks (saving 9 physical lines -> pulls older history into live view!)
    let ids: Vec<_> = engine
        .command_blocks()
        .iter()
        .filter(|b| matches!(b.state, CommandBlockState::Finished { .. }))
        .rev()
        .take(3)
        .map(|b| b.id)
        .collect();
    for id in ids {
        assert!(engine.set_block_collapsed(id, true));
    }

    let snap = engine.sync_snapshot();
    assert_eq!(row_text(&snap, 7), "$ live");
    assert_eq!(snap.cursor.row, 7);
    assert!(snap.cursor.visible);
    // At least 3 collapsed summary rows must now fit inside the 8-row viewport!
    let summary_count = (0..8)
        .filter(|&r| row_text(&snap, r).starts_with("▶ 4 lines collapsed"))
        .count();
    assert_eq!(summary_count, 3);

    // Scroll all the way to the top of physical history: projected snapshot must clamp cleanly
    // (never rendering an empty screen when virtual height < physical height).
    engine.scroll_to_top();
    let top_snap = engine.sync_snapshot();
    assert_eq!(row_text(&top_snap, 0), "$ job_00");
    assert!(!top_snap.cursor.visible);
}

#[test]
fn osc133_visible_blocks_report_clipped_top_overscan_header_and_clipped_bottom() {
    let mut engine = TerminalEngine::new(TerminalSize::new(60, 6), 200);
    // Block 0: line 0 = prompt/cmd, lines 1..=5 = output (6 lines total, abs 0..=5).
    // Block 1: line 6 = prompt/cmd, lines 7..=9 = output (4 lines total, abs 6..=9).
    // Block 2: line 10 = live prompt (abs 10).
    engine.process_bytes(
        b"\x1b]133;A\x07$ \x1b]133;B\x07cmd0\r\n\x1b]133;C\x07a1\r\na2\r\na3\r\na4\r\na5\r\n\x1b]133;D;0\x07\
          \x1b]133;A\x07$ \x1b]133;B\x07cmd1\r\n\x1b]133;C\x07b1\r\nb2\r\nb3\r\n\x1b]133;D;0\x07\
          \x1b]133;A\x07$ \x1b]133;B\x07live",
    );

    // At live bottom (abs_top_line = 5, visible rows abs 5..=10):
    // - Block 0 (abs 0..=5): clipped_top = true, header_in_overscan_top = false (0+1 != 5), clipped_bottom = false.
    // - Block 1 (abs 6..=9): fully visible -> clipped_top = false, clipped_bottom = false.
    let bottom = engine.sync_snapshot();
    assert_eq!(bottom.abs_top_line, 5);
    assert_eq!(bottom.visible_blocks.len(), 3);
    assert_eq!(
        (
            bottom.visible_blocks[0].start_row,
            bottom.visible_blocks[0].end_row,
            bottom.visible_blocks[0].clipped_top,
            bottom.visible_blocks[0].header_in_overscan_top,
            bottom.visible_blocks[0].clipped_bottom,
        ),
        (0, 0, true, false, false)
    );
    assert_eq!(
        (
            bottom.visible_blocks[1].start_row,
            bottom.visible_blocks[1].end_row,
            bottom.visible_blocks[1].clipped_top,
            bottom.visible_blocks[1].header_in_overscan_top,
            bottom.visible_blocks[1].clipped_bottom,
        ),
        (1, 4, false, false, false)
    );

    // Scroll up 4 lines -> abs_top_line = 1 (visible rows abs 1..=6):
    // - Block 0 (abs 0..=5): header sits on overscan top row (0 + 1 == 1)!
    // - Block 1 (abs 6..=9): starts at row 5, extends past bottom -> clipped_bottom = true.
    engine.scroll_lines(4);
    let overscan_snap = engine.sync_snapshot();
    assert_eq!(overscan_snap.abs_top_line, 1);
    assert_eq!(overscan_snap.visible_blocks.len(), 2);
    assert_eq!(
        (
            overscan_snap.visible_blocks[0].start_row,
            overscan_snap.visible_blocks[0].end_row,
            overscan_snap.visible_blocks[0].clipped_top,
            overscan_snap.visible_blocks[0].header_in_overscan_top,
            overscan_snap.visible_blocks[0].clipped_bottom,
        ),
        (0, 4, true, true, false)
    );
    assert_eq!(
        (
            overscan_snap.visible_blocks[1].start_row,
            overscan_snap.visible_blocks[1].end_row,
            overscan_snap.visible_blocks[1].clipped_top,
            overscan_snap.visible_blocks[1].header_in_overscan_top,
            overscan_snap.visible_blocks[1].clipped_bottom,
        ),
        (5, 5, false, false, true)
    );

    // Scroll to very top -> abs_top_line = 0: Block 0 is completely unclipped.
    engine.scroll_lines(1);
    let top = engine.sync_snapshot();
    assert_eq!(top.abs_top_line, 0);
    assert!(!top.visible_blocks[0].clipped_top);
    assert!(!top.visible_blocks[0].header_in_overscan_top);
    assert!(!top.visible_blocks[0].clipped_bottom);

    // Collapsed projection: collapse Block 0 (output abs 1..=5 -> 1 summary row),
    // then scroll so Block 0's prompt (abs 0) is above min_abs while its summary row is at row 0.
    let b0_id = engine.command_blocks()[0].id;
    assert!(engine.set_block_collapsed(b0_id, true));
    engine.scroll_to_bottom();
    let proj = engine.sync_snapshot();
    // Virtual lines: [prompt0 (0), summary0 (1..=5), prompt1 (6), b1 (7), b2 (8), b3 (9), live (10)] = 7 virtual rows.
    // Bottom 6 virtual rows -> row 0 is summary0 (min_abs = 1 > b_start = 0)!
    assert_eq!(proj.visible_blocks[0].id, b0_id);
    assert!(proj.visible_blocks[0].collapsed);
    assert!(proj.visible_blocks[0].clipped_top);
    assert!(!proj.visible_blocks[0].header_in_overscan_top);
    assert_eq!(
        (
            proj.visible_blocks[0].start_row,
            proj.visible_blocks[0].end_row
        ),
        (0, 0)
    );
}

#[test]
fn active_line_before_cursor_osc133_and_heuristic_fallback_and_alt_screen() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 10), 100);

    // 1. Exact OSC 133 B prompt boundary (preserves trailing space for argument completion!).
    engine.process_bytes(b"\x1b]133;A\x07custom-prompt::: \x1b]133;B\x07git checkout ");
    assert_eq!(engine.active_line_before_cursor(), "git checkout ");

    // 2. Fallback heuristic without OSC 133 B (Unix `$ `, PowerShell `> `, redirection safety!).
    engine.reset();
    engine.process_bytes(b"user@host:~/repo$ echo hello > out");
    assert_eq!(engine.active_line_before_cursor(), "echo hello > out");

    engine.reset();
    engine.process_bytes(b"PS C:\\Users\\dev> cargo test --");
    assert_eq!(engine.active_line_before_cursor(), "cargo test --");

    // 3. Alt-screen must return empty string so IntelliSense stays silent in vim/htop.
    engine.process_bytes(b"\x1b[?1049h\x1b[H$ inside vim");
    assert_eq!(engine.active_line_before_cursor(), "");
}

#[test]
fn active_prompt_input_rejects_interactive_repl_running_hidden_cursor_and_scrollback() {
    let mut engine = TerminalEngine::new(TerminalSize::new(100, 10), 100);

    // Non-shell / interactive confirmations / password / progress / REPL lines -> None.
    for non_prompt in [
        "Do you want to continue? [Y/n] ",
        "Do you want to continue? [Y/n] y",
        "[sudo] password for ubuntu: ",
        "Enter passphrase for key '/home/u/.ssh/id_ed25519': ",
        "Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
        "100% [Working]",
        "Downloading 45% [====>   ]",
        ">>> import os",
        "mysql> SELECT 1",
        "postgres=# SELECT 1",
        "sqlite> .tables",
        "sftp> ls",
        "> Select an option",
    ] {
        engine.reset();
        engine.process_bytes(non_prompt.as_bytes());
        assert_eq!(
            engine.active_prompt_input(),
            None,
            "expected None for non-prompt line: {non_prompt:?}"
        );
    }

    // Valid shell prompts -> Some(input).
    for (line, expected) in [
        (
            "appimage-run-0-fhsenv:yueyinqiu@erthane:~$ whoami",
            "whoami",
        ),
        ("root@server:/etc# systemctl", "systemctl"),
        ("user@mac ~ % git log", "git log"),
        ("PS C:\\Users\\dev> cargo test --", "cargo test --"),
        ("(.venv) C:\\Users\\dev>dir", "dir"),
        ("❯ git st", "git st"),
        ("➜  pawsh git:(main) ✗ git st", "git st"),
    ] {
        engine.reset();
        engine.process_bytes(line.as_bytes());
        assert_eq!(
            engine.active_prompt_input().as_deref(),
            Some(expected),
            "unexpected extraction for shell prompt: {line:?}"
        );
    }

    // OSC 133 Running state must return None even if command output prints `$ fake prompt`.
    engine.reset();
    engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07run\r\n\x1b]133;C\x07$ fake prompt");
    assert_eq!(engine.active_prompt_input(), None);

    // OSC 133 PromptStart (A) mid-render before B with non-prompt text -> None.
    engine.reset();
    engine.process_bytes(b"\x1b]133;A\x07rendering prompt...");
    assert_eq!(engine.active_prompt_input(), None);

    // Hidden cursor -> None.
    engine.reset();
    engine.process_bytes(b"\x1b[?25l$ git st");
    assert_eq!(engine.active_prompt_input(), None);

    // Mouse-reporting mode -> None.
    engine.reset();
    engine.process_bytes(b"\x1b[?1000h$ git st");
    assert_eq!(engine.active_prompt_input(), None);

    // Scrolled-back viewport -> None.
    engine.reset();
    for i in 0..15 {
        engine.process_bytes(format!("line {i}\r\n").as_bytes());
    }
    engine.process_bytes(b"$ git st");
    assert_eq!(engine.active_prompt_input().as_deref(), Some("git st"));
    engine.scroll_lines(2);
    assert_eq!(engine.active_prompt_input(), None);
}

#[test]
fn active_prompt_input_rejects_winget_spinner_and_osc133_hard_newline_but_allows_soft_wrap() {
    let mut engine = TerminalEngine::new(TerminalSize::new(100, 10), 100);

    // 1. Winget spinner and download output without OSC 133 -> None.
    for line in [
        "  -",
        "  \\",
        "  |",
        "  /",
        "  | ",
        "正在下载 https://download.unity3d.com/download_unity/win.exe",
    ] {
        engine.reset();
        engine.process_bytes(line.as_bytes());
        assert_eq!(
            engine.active_prompt_input(),
            None,
            "expected None for winget output line: {line:?}"
        );
    }

    // 2. Winget under OSC 133 Running state -> None.
    engine.reset();
    engine.process_bytes(b"\x1b]133;A\x07PS C:\\> \x1b]133;B\x07winget upgrade --all\r\n");
    engine.process_bytes("\x1b]133;C\x07正在下载 https://example.com\r\n  | ".as_bytes());
    assert_eq!(engine.active_prompt_input(), None);

    // 3. Shell emitting OSC 133 A + B WITHOUT 133;C: hard newline after Enter -> None (both col 0 and stdout).
    engine.reset();
    engine.process_bytes(b"\x1b]133;A\x07PS C:\\> \x1b]133;B\x07winget upgrade --all\r\n");
    assert_eq!(engine.active_prompt_input(), None);

    engine.process_bytes(b"  | ");
    assert_eq!(engine.active_prompt_input(), None);

    // 4. Genuine soft-wrapped long command after OSC 133 B on a narrow terminal -> Some(full command).
    let mut narrow = TerminalEngine::new(TerminalSize::new(20, 10), 100);
    narrow.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07git commit --amend --no-edit");
    assert_eq!(
        narrow.active_prompt_input().as_deref(),
        Some("git commit --amend --no-edit")
    );
}

#[test]
fn active_prompt_snapshot_handles_modern_prompts_cwd_hints_and_ctrl_l_recovery() {
    let mut engine = TerminalEngine::new(TerminalSize::new(120, 12), 100);

    // Truncated paths with `...`, Fish/Nushell `>`, Nerd Font icons, box-drawing, and modern symbols.
    for (line, expected_input, expected_cwd) in [
        ("PS ...\\GitHub\\Pawsh> git st", "git st", None),
        (".../Pawsh ❯ git st", "git st", None),
        (
            "PS E:\\GitHub\\Pawsh> cargo test",
            "cargo test",
            Some("E:\\GitHub\\Pawsh"),
        ),
        ("C:\\Users\\dev>dir", "dir", Some("C:\\Users\\dev")),
        ("user@host:~/repo$ ls", "ls", Some("~/repo")),
        ("root@server:/etc# systemctl", "systemctl", Some("/etc")),
        ("user@host ~/proj> git st", "git st", Some("~/proj")),
        ("/home/u/proj> ls", "ls", Some("/home/u/proj")),
        (
            "\u{e5ff} E:\\GitHub\\Pawsh > cargo test",
            "cargo test",
            Some("E:\\GitHub\\Pawsh"),
        ),
        ("Pawsh on main ? ❯ git st", "git st", None),
        ("user@dev › cargo check", "cargo check", None),
        ("user@dev » rg foo", "rg foo", None),
        ("╰─> git log", "git log", None),
        ("myproj ➜ git status", "git status", None),
    ] {
        engine.reset();
        engine.process_bytes(line.as_bytes());
        let snap = engine
            .active_prompt_snapshot()
            .unwrap_or_else(|| panic!("expected Some prompt snapshot for {line:?}"));
        assert_eq!(
            snap.input.as_ref(),
            expected_input,
            "input mismatch for {line:?}"
        );
        assert_eq!(
            snap.cwd_hint.as_deref(),
            expected_cwd,
            "cwd_hint mismatch for {line:?}"
        );
    }

    // Still reject interactive confirmations & bare REPL prompts.
    for rejected in [
        "mysql> SELECT 1",
        "sqlite> .tables",
        "sftp> ls",
        ">>> import os",
        "Delete file? > y",
        "Do you want to continue? [Y/n] ",
        "https://example.com > text",
    ] {
        engine.reset();
        engine.process_bytes(rejected.as_bytes());
        assert_eq!(
            engine.active_prompt_snapshot(),
            None,
            "expected None for non-prompt {rejected:?}"
        );
    }

    // OSC 133 `Ctrl+L` recovery: cursor jumps above recorded `B` origin, heuristic recovers cleanly.
    engine.reset();
    engine.process_bytes(b"\r\n\r\n\r\n\x1b]133;A\x07PS E:\\GitHub\\Pawsh> \x1b]133;B\x07");
    engine.process_bytes(b"\x1b[2J\x1b[HPS E:\\GitHub\\Pawsh> git ch");
    let recovered = engine
        .active_prompt_snapshot()
        .expect("should recover prompt after Ctrl+L");
    assert_eq!(recovered.input.as_ref(), "git ch");
    assert_eq!(recovered.cwd_hint.as_deref(), Some("E:\\GitHub\\Pawsh"));
}

#[test]
fn active_prompt_snapshot_handles_remote_ssh_prompts_multiline_and_nested_ssh() {
    let mut engine = TerminalEngine::new(TerminalSize::new(120, 12), 100);

    // 1. Remote Linux/macOS SSH prompt styles (Oh-My-Zsh robbyrussell clean & dirty, Powerline/
    //    Agnoster, CentOS/RHEL brackets, Alpine root, and arrow-in-prefix Starship prompts).
    for (line, expected_input, expected_cwd) in [
        ("➜  ~ git st", "git st", Some("~")),
        ("➜  ~ ", "", Some("~")),
        ("➜  pawsh git:(main) git st", "git st", None),
        ("➜  pawsh git:(main) ✗ git st", "git st", None),
        ("➜  /etc/nginx git:(main) ls", "ls", Some("/etc/nginx")),
        ("[user@centos ~]$ cd ", "cd ", Some("~")),
        ("[root@rhel /etc/nginx]# cat ", "cat ", Some("/etc/nginx")),
        (
            "user@host \u{e0b0} ~/app \u{e0b0} git st",
            "git st",
            Some("~/app"),
        ),
        (
            "user@host \u{e0b4} /var/log \u{e0b4} tail -f",
            "tail -f",
            Some("/var/log"),
        ),
        ("alpine# apk add", "apk add", None),
        ("main → origin ❯ git push", "git push", None),
    ] {
        engine.reset();
        engine.process_bytes(line.as_bytes());
        let snap = engine
            .active_prompt_snapshot()
            .unwrap_or_else(|| panic!("expected Some prompt snapshot for {line:?}"));
        assert_eq!(
            snap.input.as_ref(),
            expected_input,
            "input mismatch for {line:?}"
        );
        assert_eq!(
            snap.cwd_hint.as_deref(),
            expected_cwd,
            "cwd_hint mismatch for {line:?}"
        );
    }

    // 2. Multi-line Starship & Kali prompts recover CWD from the header line above.
    engine.reset();
    engine.process_bytes("~/projects/app on \u{e0a0} main\r\n❯ cd ".as_bytes());
    let starship = engine
        .active_prompt_snapshot()
        .expect("starship multiline prompt");
    assert_eq!(starship.input.as_ref(), "cd ");
    assert_eq!(starship.cwd_hint.as_deref(), Some("~/projects/app"));

    engine.reset();
    engine.process_bytes("┌──(kali㉿kali)-[/var/log]\r\n└─$ ls ".as_bytes());
    let kali = engine
        .active_prompt_snapshot()
        .expect("kali multiline prompt");
    assert_eq!(kali.input.as_ref(), "ls ");
    assert_eq!(kali.cwd_hint.as_deref(), Some("/var/log"));

    // 3. Running `ssh` inside an OSC 133 local shell falls back to heuristic extraction
    //    (while ordinary commands like `run` remain suppressed).
    engine.reset();
    engine.process_bytes(
        b"\x1b]7;file:///C:/Users/dev\x07\x1b]133;A\x07PS C:\\Users\\dev> \x1b]133;B\x07ssh ubuntu@prod\r\n\x1b]133;C\x07ubuntu@prod:~/srv$ git ch",
    );
    let nested_ssh = engine
        .active_prompt_snapshot()
        .expect("nested ssh inside OSC 133 shell should extract remote prompt");
    assert_eq!(nested_ssh.input.as_ref(), "git ch");
    assert_eq!(nested_ssh.cwd_hint.as_deref(), Some("~/srv"));
    assert!(is_interactive_remote_command("ssh ubuntu@prod"));
    assert!(is_interactive_remote_command(
        "sudo docker exec -it web bash"
    ));
    assert!(!is_interactive_remote_command("cargo test"));
}

#[test]
fn overscan_top_row_returns_line_above_viewport_and_handles_boundaries() {
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 4), 50);

    // No history yet -> None.
    assert!(engine.overscan_top_row().is_none());

    // Emit 8 lines (0..8) into a 4-row viewport -> 4 lines of history (0..4).
    for i in 0..8 {
        if i > 0 {
            engine.process_bytes(b"\r\n");
        }
        engine.process_bytes(format!("line_{i:02}").as_bytes());
    }
    let bottom_snap = engine.sync_snapshot();
    assert_eq!(row_text(&bottom_snap, 0), "line_04");
    let over = engine.overscan_top_row().expect("overscan at bottom");
    assert_eq!(extract_single_row_text(&over), "line_03");

    // Scroll up 2 lines -> viewport starts at line_02, overscan is line_01.
    engine.scroll_lines(2);
    let mid_snap = engine.sync_snapshot();
    assert_eq!(row_text(&mid_snap, 0), "line_02");
    let over_mid = engine.overscan_top_row().expect("overscan mid history");
    assert_eq!(extract_single_row_text(&over_mid), "line_01");

    // Scroll to very top -> no older line above viewport -> None.
    engine.scroll_to_top();
    let _ = engine.sync_snapshot();
    assert!(engine.overscan_top_row().is_none());

    // Alt-screen -> always None.
    engine.scroll_to_bottom();
    engine.process_bytes(b"\x1b[?1049h\x1b[Halt");
    assert!(engine.overscan_top_row().is_none());
}

#[test]
fn pinned_at_top_of_full_scrollback_rebuilds_when_new_output_evicts_history() {
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 4), 10);
    for i in 0..14 {
        engine.process_bytes(format!("hist-{i:02}\r\n").as_bytes());
    }
    assert_eq!(engine.history_len(), 10);
    engine.scroll_to_top();
    let snap1 = engine.sync_snapshot();
    assert_eq!(snap1.display_offset, 10);
    assert_eq!(snap1.history_size, 10);
    let top_before = snap1.abs_top_line;
    let first_before = row_text(&snap1, 0);

    // Emit more lines while pinned at the top of a full ring: display_offset and history_size
    // stay 10, but abs_top_line advances and the oldest retained rows change.
    for i in 14..18 {
        engine.process_bytes(format!("hist-{i:02}\r\n").as_bytes());
    }
    let snap2 = engine.sync_snapshot();
    assert_eq!(snap2.display_offset, 10);
    assert_eq!(snap2.history_size, 10);
    assert!(snap2.abs_top_line > top_before);
    assert_ne!(row_text(&snap2, 0), first_before);
    // 14 lines + trailing blank line on a 4-row screen with 10-line history:
    // snap1 shows hist-01..=hist-04; adding hist-14..=hist-17 evicts 4 more lines -> hist-05..=hist-08.
    assert_eq!(row_text(&snap2, 0), "hist-05");
    assert_eq!(row_text(&snap2, 1), "hist-06");
    assert_eq!(row_text(&snap2, 2), "hist-07");
    assert_eq!(row_text(&snap2, 3), "hist-08");
}

fn extract_single_row_text(row: &TerminalRow) -> String {
    row.cells
        .iter()
        .map(|c| c.ch)
        .collect::<String>()
        .trim_end()
        .to_string()
}

#[test]
fn osc8_hyperlinks_preserved_in_cell_extra_and_invalidate_content_hash() {
    let mut engine = TerminalEngine::new(TerminalSize::new(60, 4), 100);
    engine
        .process_bytes(b"Click \x1b]8;id=doc42;https://pawsh.dev/docs\x1b\\here\x1b]8;;\x1b\\ now");
    let snap1 = engine.sync_snapshot();

    let row0 = snap1.row(0).unwrap();
    assert!(row0.row_flags.contains(RowFlags::HAS_HYPERLINKS));
    assert!(row0.hyperlink_at(0).is_none());
    let link = row0.hyperlink_at(7).expect("expected OSC 8 hyperlink");
    assert_eq!(link.uri.as_ref(), "https://pawsh.dev/docs");
    assert_eq!(link.id.as_deref(), Some("doc42"));
    assert_eq!(row0.hyperlink_span_at(8), Some((6, 10, link)));
    assert!(
        snap1
            .cell_at(6, 0)
            .unwrap()
            .flags
            .contains(CellFlags::HAS_HYPERLINK)
    );
    assert_eq!(
        snap1.unpacked_cell_at(6, 0).unwrap().hyperlink.as_ref(),
        Some(link)
    );

    // Scanner prioritizes OSC 8 over plain text on the same span
    let hit = link_at_cell(&snap1, 7, 0).expect("link_at_cell OSC 8 hit");
    assert_eq!(hit.start_col, 6);
    assert_eq!(hit.end_col, 10);
    assert_eq!(hit.matched_text, "here");
    assert!(matches!(
        hit.target,
        LinkTarget::Osc8 { ref uri, .. } if uri.as_ref() == "https://pawsh.dev/docs"
    ));

    // Changing only the OSC 8 URI on identical visible text must change row `content_hash`!
    let hash1 = row0.content_hash;
    engine.process_bytes(
        b"\rClick \x1b]8;id=doc42;https://pawsh.dev/other\x1b\\here\x1b]8;;\x1b\\ now",
    );
    let snap2 = engine.sync_snapshot();
    assert_ne!(snap2.row(0).unwrap().content_hash, hash1);
    assert_eq!(
        snap2.hyperlink_at(7, 0).map(|h| h.uri.as_ref()),
        Some("https://pawsh.dev/other")
    );
}

#[test]
fn kitty_keyboard_stack_queries_alt_screen_and_modify_other_keys_end_to_end() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);

    // Initial query -> 0
    engine.process_bytes(b"\x1b[?u");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?0u".to_vec()]);
    assert_eq!(engine.kitty_keyboard_flags(), KittyKeyboardFlags::empty());

    // Push flag 1 (disambiguate), then push flag 3 (disambiguate + event types)
    engine.process_bytes(b"\x1b[>1u\x1b[?u");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?1u".to_vec()]);
    assert_eq!(
        engine.kitty_keyboard_flags(),
        KittyKeyboardFlags::DISAMBIGUATE_ESC_CODES
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Enter,
            modifiers: Modifiers::SHIFT,
        }),
        b"\x1b[13;2u"
    );

    engine.process_bytes(b"\x1b[>3u\x1b[?u");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?3u".to_vec()]);

    // CSI = 4 ; 2 u (union alternate keys -> 1|2|4 = 7), query reports 7
    engine.process_bytes(b"\x1b[=4;2u\x1b[?u");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?7u".to_vec()]);

    // CSI = 2 ; 3 u (difference event types -> 1|4 = 5), query reports 5
    engine.process_bytes(b"\x1b[=2;3u\x1b[?u");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?5u".to_vec()]);

    // Alt screen maintains its own independent keyboard stack!
    engine.process_bytes(b"\x1b[?1049h\x1b[?u");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?0u".to_vec()]);
    engine.process_bytes(b"\x1b[>9u\x1b[?u");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?9u".to_vec()]);

    // Leaving alt screen restores primary stack (5)
    engine.process_bytes(b"\x1b[?1049l\x1b[?u");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?5u".to_vec()]);

    // Pop 1 -> returns to 1; pop 1 -> returns to 0
    engine.process_bytes(b"\x1b[<1u\x1b[?u");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?1u".to_vec()]);
    engine.process_bytes(b"\x1b[<1u\x1b[?u");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?0u".to_vec()]);

    // modifyOtherKeys level 2 set & query + key encoding
    engine.process_bytes(b"\x1b[>4;2m\x1b[?4m");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[>4;2m".to_vec()]);
    assert_eq!(engine.modify_other_keys_mode(), ModifyOtherKeysMode::All);
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Key {
            code: KeyCode::Char('i'),
            modifiers: Modifiers::CTRL,
        }),
        b"\x1b[27;5;105~"
    );
    // Reset modifyOtherKeys
    engine.process_bytes(b"\x1b[>4;0m\x1b[?4m");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[>4;0m".to_vec()]);
    assert_eq!(
        engine.modify_other_keys_mode(),
        ModifyOtherKeysMode::Disabled
    );
}

#[test]
fn vt_queries_color_size_and_osc52_clipboard_load() {
    let mut engine = TerminalEngine::new(TerminalSize::with_cell_px(80, 24, 9, 18), 100);
    engine.set_theme_colors(
        RgbColor::new(0xAA, 0xBB, 0xCC),
        RgbColor::new(0x11, 0x22, 0x33),
        RgbColor::new(0xFE, 0xDC, 0xBA),
    );

    // OSC 10 (fg), OSC 11 (bg), OSC 12 (cursor) queries
    engine.process_bytes(b"\x1b]10;?\x07\x1b]11;?\x1b\\\x1b]12;?\x07");
    let color_replies = engine.take_pty_writes();
    assert_eq!(
        color_replies,
        vec![
            b"\x1b]10;rgb:aaaa/bbbb/cccc\x07".to_vec(),
            b"\x1b]11;rgb:1111/2222/3333\x1b\\".to_vec(),
            b"\x1b]12;rgb:fefe/dcdc/baba\x07".to_vec(),
        ]
    );

    // CSI 14t (text area pixels), CSI 16t (cell pixels, split across chunks), CSI 18t (chars)
    engine.process_bytes(b"\x1b[14t\x1b[1");
    engine.process_bytes(b"6t\x1b[18t");
    let size_replies = engine.take_pty_writes();
    assert_eq!(
        size_replies,
        vec![
            b"\x1b[4;432;720t".to_vec(),
            b"\x1b[6;18;9t".to_vec(),
            b"\x1b[8;24;80t".to_vec(),
        ]
    );

    // Updating cell pixel size updates subsequent CSI 14t/16t responses
    engine.set_cell_pixel_size(10, 20);
    engine.process_bytes(b"\x1b[14t\x1b[16t");
    assert_eq!(
        engine.take_pty_writes(),
        vec![b"\x1b[4;480;800t".to_vec(), b"\x1b[6;20;10t".to_vec()]
    );

    // OSC 52 clipboard load emits structured request without auto-replying
    engine.process_bytes(b"\x1b]52;c;?\x07\x1b]52;p;?\x1b\\");
    assert_eq!(engine.take_pty_writes(), Vec::<Vec<u8>>::new());
    let loads = engine.take_clipboard_loads();
    assert_eq!(loads.len(), 2);
    assert_eq!(loads[0].target, ClipboardTarget::Clipboard);
    assert_eq!(loads[1].target, ClipboardTarget::Selection);

    // Approved reply formats exact base64 OSC 52 sequence ("hello" -> "aGVsbG8=")
    let reply = engine.respond_clipboard_load(&loads[0], "hello");
    assert_eq!(reply, b"\x1b]52;c;aGVsbG8=\x07");
    assert_eq!(
        engine.take_pty_writes(),
        vec![b"\x1b]52;c;aGVsbG8=\x07".to_vec()]
    );
}

#[test]
fn synchronized_output_dec_2026_freezes_snapshot_and_enforces_safety_timeout() {
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 4), 50);
    engine.set_sync_update_timeout(Duration::from_millis(50));
    engine.process_bytes(b"before");
    let snap_before = engine.sync_snapshot();
    assert_eq!(row_text(&snap_before, 0), "before");

    // DECRQM when inactive -> reset (2)
    engine.process_bytes(b"\x1b[?2026$p");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?2026;2$y".to_vec()]);

    // BSU opens synchronized frame: intermediate writes stay frozen from snapshot!
    engine.process_bytes(b"\x1b[?2026h\rpartial");
    assert!(engine.is_sync_update_active());
    assert!(
        engine
            .mode_flags()
            .contains(TerminalModeFlags::SYNCHRONIZED_OUTPUT)
    );
    let snap_mid = engine.sync_snapshot();
    assert!(Arc::ptr_eq(&snap_mid, &snap_before));
    assert_eq!(row_text(&snap_mid, 0), "before");

    // ESU closes frame atomically and publishes final state
    engine.process_bytes(b"_final\x1b[?2026l");
    assert!(!engine.is_sync_update_active());
    let snap_after = engine.sync_snapshot();
    assert_eq!(row_text(&snap_after, 0), "partial_final");

    // Stalled BSU without ESU auto-flushes after safety timeout cap!
    engine.process_bytes(b"\x1b[?2026h\rstalled_ok");
    assert!(engine.is_sync_update_active());
    assert_eq!(row_text(&engine.sync_snapshot(), 0), "partial_final");
    let deadline = engine.sync_update_deadline().expect("active sync deadline");
    assert!(engine.flush_expired_sync_update(deadline + Duration::from_millis(1)));
    assert!(!engine.is_sync_update_active());
    assert_eq!(row_text(&engine.sync_snapshot(), 0), "stalled_oknal");
}

#[test]
fn osc9_progress_and_osc9_99_777_desktop_notifications() {
    use pawsh_core::{
        NotificationProtocol, TerminalNotificationUrgency, TerminalProgress, TerminalProgressState,
    };

    let mut engine = TerminalEngine::new(TerminalSize::new(80, 6), 50);

    // OSC 9;4 progress bar states 0..=4 and clamping
    engine.process_bytes(b"\x1b]9;4;1;42\x07");
    assert_eq!(
        engine.progress(),
        TerminalProgress::new(TerminalProgressState::Normal, Some(42))
    );
    assert_eq!(
        engine.take_progress_change(),
        Some(TerminalProgress::new(
            TerminalProgressState::Normal,
            Some(42)
        ))
    );
    assert_eq!(engine.take_progress_change(), None);

    engine.process_bytes(b"\x1b]9;4;2;150\x1b\\");
    assert_eq!(
        engine.take_progress_change(),
        Some(TerminalProgress::new(
            TerminalProgressState::Error,
            Some(100)
        ))
    );
    engine.process_bytes(b"\x1b]9;4;3\x07");
    assert_eq!(
        engine.take_progress_change(),
        Some(TerminalProgress::new(
            TerminalProgressState::Indeterminate,
            None
        ))
    );
    engine.process_bytes(b"\x1b]9;4;4;80\x07");
    assert_eq!(
        engine.take_progress_change(),
        Some(TerminalProgress::new(
            TerminalProgressState::Paused,
            Some(80)
        ))
    );
    engine.process_bytes(b"\x1b]9;4;0\x07");
    assert_eq!(
        engine.take_progress_change(),
        Some(TerminalProgress::HIDDEN)
    );

    // OSC 9 iTerm2 notification
    engine.process_bytes(b"\x1b]9;Build succeeded!\x07");
    // OSC 777 notification (including semicolon inside body)
    engine.process_bytes(b"\x1b]777;notify;Deploy;Stage 1; all green\x1b\\");
    // OSC 99 Kitty multi-chunk + base64 (`SGVsbG8=` = "Hello", `V29ybGQ=` = "World") + urgency 2
    engine.process_bytes(b"\x1b]99;i=job1:d=0:p=title:e=1:u=2:o=unfocused;SGVsbG8=\x1b\\");
    assert_eq!(engine.take_notifications().len(), 2); // OSC 99 not done yet
    engine.process_bytes(b"\x1b]99;i=job1:d=1:p=body:e=1;V29ybGQ=\x1b\\");

    let osc99 = engine.take_notifications();
    assert_eq!(osc99.len(), 1);
    assert_eq!(osc99[0].protocol, NotificationProtocol::Osc99);
    assert_eq!(osc99[0].id.as_deref(), Some("job1"));
    assert_eq!(osc99[0].title.as_deref(), Some("Hello"));
    assert_eq!(osc99[0].body, "World");
    assert_eq!(osc99[0].urgency, TerminalNotificationUrgency::Critical);
    assert_eq!(osc99[0].occasion.as_deref(), Some("unfocused"));
}

#[test]
fn osc_scanner_single_pass_handles_consecutive_esc_split_csi16t_and_dense_osc_stream() {
    let mut engine = TerminalEngine::new(TerminalSize::with_cell_px(80, 12, 9, 18), 500);

    // Consecutive ESC before OSC (`\x1b\x1b]7;...`), false CSI 16t prefix followed by ESC
    // (`\x1b[1\x1b]9;4;1;55\x07`), and chunk-split CSI 16t (`\x1b[1` + `6t`).
    engine.process_bytes(b"\x1b\x1b]7;file://host/srv/app\x07\x1b[1\x1b]9;4;1;55\x07\x1b[1");
    engine.process_bytes(b"6t");
    assert_eq!(engine.cwd(), Some("/srv/app"));
    assert_eq!(
        engine.progress(),
        TerminalProgress::new(pawsh_core::TerminalProgressState::Normal, Some(55))
    );
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[6;18;9t".to_vec()]);

    // Dense stream of 200 OSC 8 hyperlinks + OSC 133 blocks + SGR escapes in one chunk.
    let mut dense = String::with_capacity(32 * 1024);
    for i in 0..200 {
        use std::fmt::Write;
        let _ = write!(
            dense,
            "\x1b]133;A\x07$ \x1b]133;B\x07cmd_{i}\x1b]133;C\x07\r\n\
             \x1b[32m\x1b]8;;https://example.com/{i}\x1b\\link_{i}\x1b]8;;\x1b\\\x1b[0m\r\n\
             \x1b]133;D;0\x07"
        );
    }
    engine.process_bytes(dense.as_bytes());
    assert_eq!(engine.command_blocks().len(), 200);
    assert_eq!(engine.command_blocks()[199].command_text, "cmd_199");
    let snap = engine.sync_snapshot();
    assert!(
        (0..snap.rows.len()).any(|r| row_text(&snap, r).contains("link_199")),
        "expected final hyperlinked output row on screen"
    );
}

#[test]
fn live_scroll_up_rotates_cached_rows_and_handles_cursor_up_decstbm_and_tall_viewport() {
    // 1. Live scroll-up at bottom reuses untouched row Arc pointers and rebuilds dirty + new rows.
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 8), 100);
    for i in 0..10 {
        engine.process_bytes(format!("line_{i:02}\r\n").as_bytes());
    }
    let snap1 = engine.sync_snapshot();
    assert_eq!(row_text(&snap1, 0), "line_03");
    assert_eq!(row_text(&snap1, 6), "line_09");
    assert_eq!(row_text(&snap1, 7), "");

    // Write on bottom row (7) then scroll up by 2 lines (`line_10`, `line_11`, cursor on blank 12).
    engine.process_bytes(b"line_10\r\nline_11\r\n");
    let snap2 = engine.sync_snapshot();
    // Old rows 2..7 (`line_05`..`line_09`) shifted to 0..5 and must reuse exact Arc pointers!
    for new_r in 0..5 {
        assert!(
            Arc::ptr_eq(&snap1.rows[new_r + 2], &snap2.rows[new_r]),
            "row {new_r} should reuse shifted Arc<TerminalRow> from row {}",
            new_r + 2
        );
    }
    assert_eq!(row_text(&snap2, 0), "line_05");
    assert_eq!(row_text(&snap2, 4), "line_09");
    assert_eq!(row_text(&snap2, 5), "line_10");
    assert_eq!(row_text(&snap2, 6), "line_11");
    assert_eq!(row_text(&snap2, 7), "");

    // 2. Cursor jumps up to row 3, edits it, jumps to bottom and scrolls up 1 -> edited row MUST update!
    engine.process_bytes(b"\x1b[3;1HEDITED_ROW\x1b[8;1Hline_12\r\n");
    let snap3 = engine.sync_snapshot();
    // Row 0 (`line_06`) is above edited row 2 -> reused from snap2[1].
    assert!(Arc::ptr_eq(&snap2.rows[1], &snap3.rows[0]));
    // Row 2 (`EDITED_ROW`) shifted to row 1 and MUST reflect the edit!
    assert_eq!(row_text(&snap3, 0), "line_06");
    assert!(row_text(&snap3, 1).starts_with("EDITED_ROW"));
    assert_eq!(row_text(&snap3, 6), "line_12");

    // 3. DECSTBM partial scroll region (`\x1b[2;6r`) invalidates live-scroll rotation cleanly.
    engine.process_bytes(b"\x1b[2;6r\x1b[6;1Hregion_a\r\nregion_b\r\n\x1b[r");
    let snap4 = engine.sync_snapshot();
    // Top fixed header row 0 stays `line_06` and bottom fixed row 6 stays `line_12`!
    assert_eq!(row_text(&snap4, 0), "line_06");
    assert_eq!(row_text(&snap4, 6), "line_12");
    assert_eq!(row_text(&snap4, 4), "region_b");

    // 4. Tall terminal (`rows = 70 > 64`): mutating row 5 sets exact low-64 bitmask (not u64::MAX),
    // while mutating row 65 sets u64::MAX.
    let mut tall = TerminalEngine::new(TerminalSize::new(40, 70), 100);
    let _ = tall.sync_snapshot();
    tall.process_bytes(b"\x1b[6;1Hrow_five");
    let tall_snap1 = tall.sync_snapshot();
    // Old cursor row (0) + written row (5) are both damaged; rows 6..70 remain untouched.
    assert_eq!(tall_snap1.damaged_rows_hint, (1u64 << 0) | (1u64 << 5));
    assert_eq!(row_text(&tall_snap1, 5), "row_five");

    tall.process_bytes(b"\x1b[66;1Hrow_sixty_five");
    let tall_snap2 = tall.sync_snapshot();
    assert_eq!(tall_snap2.damaged_rows_hint, u64::MAX);
    assert_eq!(row_text(&tall_snap2, 65), "row_sixty_five");
}

#[test]
fn osc9_9_windows_terminal_cwd_variants_and_empty_suppression() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);

    // 1. Windows quoted path (BEL terminated)
    engine.process_bytes(b"\x1b]9;9;\"C:\\Users\\Dev\\My Project\"\x07");
    assert_eq!(engine.cwd(), Some(r"C:\Users\Dev\My Project"));
    assert_eq!(engine.take_notifications().len(), 0);

    // 2. Windows unquoted forward-slash path (ST terminated)
    engine.process_bytes(b"\x1b]9;9;C:/Users/Dev\x1b\\");
    assert_eq!(engine.cwd(), Some("C:/Users/Dev"));
    assert_eq!(engine.take_notifications().len(), 0);

    // 3. Unix path
    engine.process_bytes(b"\x1b]9;9;/home/dev/work\x07");
    assert_eq!(engine.cwd(), Some("/home/dev/work"));

    // 4. WSL UNC paths (`\\wsl$\...` and `\\wsl.localhost\...`)
    engine.process_bytes(b"\x1b]9;9;\\\\wsl$\\Ubuntu\\home\\dev\x07");
    assert_eq!(engine.cwd(), Some(r"\\wsl$\Ubuntu\home\dev"));

    engine.process_bytes(b"\x1b]9;9;\\\\wsl.localhost\\Arch\\srv\\app\x07");
    assert_eq!(engine.cwd(), Some(r"\\wsl.localhost\Arch\srv\app"));

    // 5. `file://` URI inside OSC 9;9 with percent-encoding
    engine.process_bytes(b"\x1b]9;9;file:///C:/Users/My%20Dir\x07");
    assert_eq!(engine.cwd(), Some("C:/Users/My Dir"));

    // 6. Empty `9;9;` does NOT clear prior CWD and NEVER emits a notification
    engine.process_bytes(b"\x1b]9;9;\x07");
    assert_eq!(engine.cwd(), Some("C:/Users/My Dir"));
    assert_eq!(engine.take_notifications().len(), 0);

    // 7. CJK / multi-byte UTF-8 paths where byte offset 7 lands inside a codepoint
    //    (e.g. `C:\中文目录`: `C:\` = 3 bytes, `中` = 3..6, `文` = 6..9 -> byte 7 is mid-char!)
    engine.process_bytes("\x1b]9;9;\"C:\\中文目录\"\x07".as_bytes());
    assert_eq!(engine.cwd(), Some(r"C:\中文目录"));
    assert_eq!(engine.take_notifications().len(), 0);

    engine.process_bytes("\x1b]9;9;/a中文\x07".as_bytes());
    assert_eq!(engine.cwd(), Some("/a中文"));

    // OSC 7 with raw CJK path where byte 7 lands mid-char (must never panic)
    engine.process_bytes("\x1b]7;C:\\中文目录\x07".as_bytes());
    assert_eq!(engine.cwd(), Some(r"C:\中文目录"));
    engine.process_bytes("\x1b]7;/a中文\x07".as_bytes());
    assert_eq!(engine.cwd(), Some("/a中文"));

    // 8. Regular ConEmu OSC 9 notification still works
    engine.process_bytes(b"\x1b]9;Build succeeded\x07");
    let notes = engine.take_notifications();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].body, "Build succeeded");
}

#[test]
fn osc1337_current_dir_bel_st_chunk_split_and_coexistence() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);

    // 1. Raw Unix path (BEL terminated)
    engine.process_bytes(b"\x1b]1337;CurrentDir=/var/log\x07");
    assert_eq!(engine.cwd(), Some("/var/log"));

    // 2. ST-terminated `file://` URI
    engine.process_bytes(b"\x1b]1337;CurrentDir=file://host/home/My%20Projects\x1b\\");
    assert_eq!(engine.cwd(), Some("/home/My Projects"));

    // 3. Chunk-split right across `1337;CurrentDir=`
    engine.process_bytes(b"\x1b]1337;Cur");
    engine.process_bytes(b"rentDir=/opt/");
    engine.process_bytes(b"pawsh\x07");
    assert_eq!(engine.cwd(), Some("/opt/pawsh"));

    // 4. Unrelated OSC 1337 command is ignored and leaves CWD intact
    engine.process_bytes(b"\x1b]1337;SetUserVar=foo=YmFy\x07");
    assert_eq!(engine.cwd(), Some("/opt/pawsh"));

    // 5. Windows drive path
    engine.process_bytes(b"\x1b]1337;CurrentDir=D:\\Workspace\\Pawsh\x07");
    assert_eq!(engine.cwd(), Some(r"D:\Workspace\Pawsh"));

    // 6. CJK / multi-byte UTF-8 paths where byte offset 7 lands inside a codepoint
    engine.process_bytes("\x1b]1337;CurrentDir=/a中文\x07".as_bytes());
    assert_eq!(engine.cwd(), Some("/a中文"));

    engine.process_bytes("\x1b]1337;CurrentDir=\"C:\\中文目录\"\x1b\\".as_bytes());
    assert_eq!(engine.cwd(), Some(r"C:\中文目录"));
}

#[test]
fn prompt_snapshot_line_after_cursor_and_rprompt_filtering() {
    // 1. Mid-word cursor under OSC 133 (`git ch|eckout main`)
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);
    engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07git checkout main\x1b[11D");
    let snap = engine
        .active_prompt_snapshot()
        .expect("expected active OSC 133 prompt snapshot");
    assert_eq!(snap.input.as_ref(), "git ch");
    assert_eq!(snap.line_after_cursor.as_ref(), "eckout main");

    // 2. Cursor right before space (`git| checkout main`) preserves leading space in tail
    engine.process_bytes(b"\x1b[3D");
    let snap2 = engine
        .active_prompt_snapshot()
        .expect("expected active prompt snapshot");
    assert_eq!(snap2.input.as_ref(), "git");
    assert_eq!(snap2.line_after_cursor.as_ref(), " checkout main");

    // 3. Right-aligned RPROMPT (`$ git st            ...            main`) is filtered out
    let mut rprompt_engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);
    rprompt_engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07git st\x1b[1;77Hmain\x1b[1;9H");
    let rprompt_snap = rprompt_engine
        .active_prompt_snapshot()
        .expect("expected prompt snapshot with rprompt");
    assert_eq!(rprompt_snap.input.as_ref(), "git st");
    assert_eq!(rprompt_snap.line_after_cursor.as_ref(), "");

    // 4. Soft-wrapped continuation after cursor on a narrow terminal
    let mut narrow = TerminalEngine::new(TerminalSize::new(20, 10), 100);
    // `$ ` (2 cols) + `git commit --amend --no-edit` (28 cols) = 30 cols -> wraps onto row 1!
    narrow.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07git commit --amend --no-edit");
    // Move cursor back to row 0, col 12 (`$ git commit| --amend --no-edit`)
    narrow.process_bytes(b"\x1b[1;13H");
    let wrapped_snap = narrow
        .active_prompt_snapshot()
        .expect("expected wrapped prompt snapshot");
    assert_eq!(wrapped_snap.input.as_ref(), "git commit");
    assert_eq!(
        wrapped_snap.line_after_cursor.as_ref(),
        " --amend --no-edit"
    );
}

#[test]
fn heuristic_prompt_wrapped_command_and_stale_osc7_lockout_fix() {
    // 1. Soft-wrapped heuristic command without OSC 133 + multiline Starship header CWD above wrapped line
    let mut engine = TerminalEngine::new(TerminalSize::new(30, 12), 100);
    engine.process_bytes(
        "~/projects/pawsh on main\r\n\u{276f} git commit --amend --no-edit --signoff".as_bytes(),
    );
    let snap = engine
        .active_prompt_snapshot()
        .expect("expected heuristic wrapped prompt snapshot");
    assert_eq!(
        snap.input.as_ref(),
        "git commit --amend --no-edit --signoff"
    );
    assert_eq!(snap.line_after_cursor.as_ref(), "");
    assert_eq!(snap.cwd_hint.as_deref(), Some("~/projects/pawsh"));

    // 2. Stale OSC 7 lockout fix: prior OSC 7 does NOT suppress updated heuristic `cwd_hint`
    //    when OSC 133 is absent.
    let mut no_osc133 = TerminalEngine::new(TerminalSize::new(80, 12), 100);
    no_osc133.process_bytes(b"\x1b]7;file://host/old/dir\x07");
    assert_eq!(no_osc133.cwd(), Some("/old/dir"));
    no_osc133.process_bytes(b"user@host:/new/dir$ ls");
    let snap2 = no_osc133
        .active_prompt_snapshot()
        .expect("expected heuristic prompt snapshot despite prior OSC 7");
    assert_eq!(snap2.input.as_ref(), "ls");
    assert_eq!(snap2.cwd_hint.as_deref(), Some("/new/dir"));
}

#[test]
fn wsl_classified_as_interactive_remote_and_subshell_command() {
    assert!(is_interactive_remote_command("wsl"));
    assert!(is_interactive_remote_command("wsl.exe -d Ubuntu"));
    assert!(is_interactive_remote_command(
        r"C:\Windows\System32\wsl.exe -- bash"
    ));
    assert!(is_interactive_subshell_command("wsl"));
    assert!(is_interactive_subshell_command("wsl.exe"));
    assert!(!is_interactive_remote_command("git status"));
}

#[test]
fn osc133_command_finished_and_prompt_start_clear_stale_progress() {
    use pawsh_core::{TerminalProgress, TerminalProgressState};

    let mut engine = TerminalEngine::new(TerminalSize::new(80, 8), 50);

    // Command starts, emits Paused progress, then exits without emitting OSC 9;4;0.
    engine.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07cargo test\x1b]133;C\x07\r\n");
    engine.process_bytes(b"\x1b]9;4;4;50\x07");
    assert_eq!(
        engine.take_progress_change(),
        Some(TerminalProgress::new(
            TerminalProgressState::Paused,
            Some(50)
        ))
    );

    // OSC 133;D (CommandFinished) clears the stale indicator automatically.
    engine.process_bytes(b"\x1b]133;D;130\x07");
    assert_eq!(engine.progress(), TerminalProgress::HIDDEN);
    assert_eq!(
        engine.take_progress_change(),
        Some(TerminalProgress::HIDDEN)
    );

    // OSC 133;A (PromptStart) without a preceding 133;D also clears stale progress (e.g. Ctrl+C).
    engine.process_bytes(b"\x1b]9;4;3\x07");
    assert_eq!(
        engine.take_progress_change(),
        Some(TerminalProgress::new(
            TerminalProgressState::Indeterminate,
            None
        ))
    );
    engine.process_bytes(b"\x1b]133;A\x07$ ");
    assert_eq!(engine.progress(), TerminalProgress::HIDDEN);
    assert_eq!(
        engine.take_progress_change(),
        Some(TerminalProgress::HIDDEN)
    );

    // Explicit clear_progress() resets active progress cleanly.
    engine.process_bytes(b"\x1b]9;4;1;70\x07");
    assert!(engine.clear_progress());
    assert!(!engine.clear_progress());
    assert_eq!(engine.progress(), TerminalProgress::HIDDEN);
    assert_eq!(engine.take_progress_change(), None);

    // RIS reset flushed via force_flush_sync_update() also clears progress.
    engine.process_bytes(b"\x1b]9;4;2;80\x07");
    let _ = engine.take_progress_change();
    engine.process_bytes(b"\x1b[?2026h\x1bc");
    assert!(engine.force_flush_sync_update());
    assert_eq!(engine.progress(), TerminalProgress::HIDDEN);
    assert_eq!(
        engine.take_progress_change(),
        Some(TerminalProgress::HIDDEN)
    );
}

#[test]
fn decset_1016_sgr_pixel_mouse_mode_encodes_press_release_drag_wheel_and_modifiers() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);
    // Query 1016 before enabling -> reset (2)
    engine.process_bytes(b"\x1b[?1016$p");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?1016;2$y".to_vec()]);

    // Enable button-event tracking (1002) + SGR-Pixel (1016)
    engine.process_bytes(b"\x1b[?1002h\x1b[?1016h");
    assert!(
        engine
            .mode_flags()
            .contains(TerminalModeFlags::SGR_PIXEL_MOUSE)
    );
    assert!(!engine.mode_flags().contains(TerminalModeFlags::SGR_MOUSE));
    assert!(engine.is_sgr_pixel_mouse());

    // Query 1016 while enabled -> set (1)
    engine.process_bytes(b"\x1b[?1016$p");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?1016;1$y".to_vec()]);

    // Press at cell (4, 9) with exact pixel position (37, 162) -> `\x1b[<0;37;162M`
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::Left),
            col: 4,
            row: 9,
            modifiers: Modifiers::empty(),
            pixel: Some((37, 162)),
        }),
        b"\x1b[<0;37;162M".to_vec()
    );

    // Release -> trailing lowercase 'm'
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Release,
            button: Some(MouseButton::Left),
            col: 4,
            row: 9,
            modifiers: Modifiers::empty(),
            pixel: Some((37, 162)),
        }),
        b"\x1b[<0;37;162m".to_vec()
    );

    // Drag with Shift+Alt+Ctrl modifiers (btn 2 + 4 + 8 + 16 + 32 = 62)
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Drag,
            button: Some(MouseButton::Right),
            col: 10,
            row: 12,
            modifiers: Modifiers::SHIFT | Modifiers::ALT | Modifiers::CTRL,
            pixel: Some((412, 295)),
        }),
        b"\x1b[<62;412;295M".to_vec()
    );

    // WheelDown with Ctrl (65 | 16 = 81)
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::WheelDown),
            col: 2,
            row: 3,
            modifiers: Modifiers::CTRL,
            pixel: Some((21, 58)),
        }),
        b"\x1b[<81;21;58M".to_vec()
    );

    // Switching to SGR 1006 disables 1016 (mutually exclusive) and reports 1-based cell coords.
    engine.process_bytes(b"\x1b[?1006h");
    assert!(!engine.is_sgr_pixel_mouse());
    assert!(engine.mode_flags().contains(TerminalModeFlags::SGR_MOUSE));
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::Left),
            col: 4,
            row: 9,
            modifiers: Modifiers::empty(),
            pixel: Some((37, 162)),
        }),
        b"\x1b[<0;5;10M".to_vec()
    );

    // Re-enable 1016 then disable explicitly with `?1016l` -> falls back to X10.
    engine.process_bytes(b"\x1b[?1016h\x1b[?1016l");
    assert!(!engine.is_sgr_pixel_mouse());
    assert!(!engine.mode_flags().contains(TerminalModeFlags::SGR_MOUSE));
}

#[test]
fn custom_word_separators_control_double_click_word_selection() {
    let mut engine = TerminalEngine::new(TerminalSize::new(60, 4), 100);
    engine.process_bytes(b"foo/bar-baz:qux\r\n");

    // Default separators include `:` but NOT `/` or `-` -> clicking on `bar` selects `foo/bar-baz`.
    engine.select_word(5, 0);
    assert_eq!(engine.selected_text().as_deref(), Some("foo/bar-baz"));

    // Custom separators including `/` and `-` isolate `bar` cleanly.
    engine.set_word_separators(" /:-");
    engine.select_word(5, 0);
    assert_eq!(engine.selected_text().as_deref(), Some("bar"));

    // Updating scrollback preserves configured word separators.
    engine.set_scrollback_capacity(500);
    engine.select_word(5, 0);
    assert_eq!(engine.selected_text().as_deref(), Some("bar"));
}

#[test]
fn ambiguous_width_narrow_vs_wide_controls_cell_layout_and_selection() {
    // Representative East Asian Ambiguous characters: α (Greek), ─ (box), ★ (star), … (ellipsis).
    let sample = "α─★…X";

    // 1. Default Narrow mode: each ambiguous char occupies 1 cell -> 'X' sits at column 4.
    let mut narrow = TerminalEngine::new(TerminalSize::new(20, 4), 100);
    assert_eq!(narrow.ambiguous_width(), AmbiguousWidth::Narrow);
    narrow.process_bytes(sample.as_bytes());
    let snap_n = narrow.snapshot();
    assert_eq!(snap_n.cell_at(0, 0).unwrap().ch, 'α');
    assert!(
        !snap_n
            .cell_at(0, 0)
            .unwrap()
            .flags
            .contains(CellFlags::WIDE_CHAR)
    );
    assert_eq!(snap_n.cell_at(1, 0).unwrap().ch, '─');
    assert_eq!(snap_n.cell_at(2, 0).unwrap().ch, '★');
    assert_eq!(snap_n.cell_at(3, 0).unwrap().ch, '…');
    assert_eq!(snap_n.cell_at(4, 0).unwrap().ch, 'X');

    // 2. Wide mode: each ambiguous char occupies 2 cells (WIDE_CHAR + WIDE_CHAR_SPACER) -> 'X' at col 8!
    let mut wide = TerminalEngine::new(TerminalSize::new(20, 4), 100);
    wide.set_ambiguous_width(AmbiguousWidth::Wide);
    wide.process_bytes(sample.as_bytes());
    let snap_w = wide.snapshot();
    for (idx, expected) in ['α', '─', '★', '…'].into_iter().enumerate() {
        let col = idx * 2;
        let c = snap_w.cell_at(col, 0).unwrap();
        let sp = snap_w.cell_at(col + 1, 0).unwrap();
        assert_eq!(c.ch, expected, "expected {expected} at col {col}");
        assert!(
            c.flags.contains(CellFlags::WIDE_CHAR),
            "expected WIDE_CHAR for {expected:?} (U+{:04X}) at col {col}, got {:?}, is_ambig={}",
            expected as u32,
            c.flags,
            is_ambiguous_wide_char(expected),
        );
        assert!(sp.flags.contains(CellFlags::WIDE_CHAR_SPACER));
    }
    assert_eq!(snap_w.cell_at(8, 0).unwrap().ch, 'X');

    // Selection across wide ambiguous cells extracts clean text without spurious spacer blanks.
    wide.start_selection(pawsh_core::SelectionPoint { line: 0, col: 0 }, false);
    wide.update_selection(pawsh_core::SelectionPoint { line: 0, col: 8 });
    assert_eq!(wide.selected_text().as_deref(), Some("α─★…X"));
}

#[test]
fn scrollback_tail_export_and_sanitized_restore_roundtrip() {
    let mut src = TerminalEngine::new(TerminalSize::new(40, 5), 100);
    for i in 1..=12 {
        src.process_bytes(format!("\x1b[32mline-{i:02}\x1b[0m\r\n").as_bytes());
    }
    let tail = src.export_scrollback_tail_ansi(4);
    assert!(!tail.contains("line-08"));
    assert!(tail.contains("line-09"));
    assert!(tail.contains("line-12"));

    // Inject malicious BEL and OSC 52 clipboard query into restored payload: restore MUST sanitize them.
    let mut tainted = tail.into_bytes();
    tainted.extend_from_slice(b"\x07\x1b]52;c;?\x07\x1b[6n");

    let mut dst = TerminalEngine::new(TerminalSize::new(40, 5), 100);
    dst.restore_scrollback_ansi(&tainted);
    assert!(!dst.take_bell());
    assert!(dst.take_clipboard_loads().is_empty());
    assert_eq!(dst.take_pty_writes(), Vec::<Vec<u8>>::new());
    let restored = dst.export_plain_text(crate::ExportScope::All);
    assert!(restored.contains("line-09"));
    assert!(restored.contains("line-12"));

    // Alt-screen sessions return empty scrollback tail (never persist vim/htop buffers).
    src.process_bytes(b"\x1b[?1049hALT_CONTENT");
    assert_eq!(src.export_scrollback_tail_ansi(100), "");
}

#[test]
fn remote_non_osc133_prompt_capture_matches_debian_bash_session_and_cwd() {
    // Reproduces the exact Debian remote SSH bash session from the bug report:
    // `root@localhost:~#` -> `ls`, blank Enter, `ls`, `cd /opt/`, `root@localhost:/opt#` -> `ll`, `ls`, `pwd`.
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 200);

    engine.process_bytes(b"Linux localhost 5.10.0-34-amd64 #1 SMP Debian\r\n");
    engine.process_bytes(b"root@localhost:~# ls");
    assert!(engine.arm_prompt_command_capture(false));
    engine.process_bytes(b"\r\nfile1  file2\r\nroot@localhost:~# ");

    // Blank Enter must NOT emit an empty command.
    assert!(engine.arm_prompt_command_capture(false));
    engine.process_bytes(b"\r\nroot@localhost:~# ls");
    assert!(engine.arm_prompt_command_capture(false));
    engine.process_bytes(b"\r\nfile1  file2\r\nroot@localhost:~# cd /opt/");
    assert!(engine.arm_prompt_command_capture(false));
    engine.process_bytes(b"\r\nroot@localhost:/opt# ll");
    assert!(engine.arm_prompt_command_capture(false));
    engine.process_bytes(b"\r\n-bash: ll: command not found\r\nroot@localhost:/opt# ls");
    assert!(engine.arm_prompt_command_capture(false));
    engine.process_bytes(b"\r\ncontainerd\r\nroot@localhost:/opt# pwd");
    assert!(engine.arm_prompt_command_capture(false));
    engine.process_bytes(b"\r\n/opt\r\nroot@localhost:/opt# ");

    let captured = engine.take_captured_prompt_commands();
    let pairs: Vec<(&str, Option<&str>, bool)> = captured
        .iter()
        .map(|c| (c.command.as_str(), c.cwd.as_deref(), c.started_with_space))
        .collect();
    assert_eq!(
        pairs,
        vec![
            ("ls", Some("~"), false),
            ("ls", Some("~"), false),
            ("cd /opt/", Some("~"), false),
            ("ll", Some("/opt"), false),
            ("ls", Some("/opt"), false),
            ("pwd", Some("/opt"), false),
        ]
    );
    assert_eq!(engine.take_captured_prompt_commands(), Vec::new());
}

#[test]
fn remote_prompt_capture_handles_high_latency_wrap_midline_rprompt_autosuggest_clear_vim_and_scroll()
 {
    // 1. High-latency SSH: armed on prompt BEFORE keystrokes echo back from the server.
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 12), 200);
    engine.process_bytes(b"root@localhost:/opt# ");
    assert!(engine.arm_prompt_command_capture(false));
    engine.process_bytes(b"cd /var/log/nginx\r\nroot@localhost:/var/log/nginx# ");
    let got = engine.take_captured_prompt_commands();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].command, "cd /var/log/nginx");
    assert_eq!(got[0].cwd.as_deref(), Some("/opt"));

    // 2. Soft-wrapped command across multiple terminal rows (`WRAPLINE`).
    engine.process_bytes(b"echo alpha-bravo-charlie-delta-echo-foxtrot");
    assert!(engine.arm_prompt_command_capture(false));
    engine.process_bytes(b"\r\nalpha-bravo-charlie-delta-echo-foxtrot\r\n");
    let wrapped = engine.take_captured_prompt_commands();
    assert_eq!(wrapped.len(), 1);
    assert_eq!(
        wrapped[0].command,
        "echo alpha-bravo-charlie-delta-echo-foxtrot"
    );
    assert_eq!(wrapped[0].cwd.as_deref(), Some("/var/log/nginx"));

    // 3. Mid-line cursor Enter: cursor moved left before pressing Enter -> captures full command.
    engine.process_bytes(b"root@localhost:/opt# echo hello world\x1b[6D");
    assert!(engine.arm_prompt_command_capture(false));
    engine.process_bytes(b"\r\nhello world\r\n");
    let midline = engine.take_captured_prompt_commands();
    assert_eq!(midline.len(), 1);
    assert_eq!(midline[0].command, "echo hello world");

    // 4. zsh-autosuggestions ghost text cleared with `\x1b[K` right before `\r\n`.
    engine.process_bytes(b"root@localhost:/opt# ls\x1b[90m -la /etc/nginx\x1b[0m\x1b[15D");
    assert!(engine.arm_prompt_command_capture(false));
    engine.process_bytes(b"\x1b[K\r\ncontainerd\r\n");
    let autosuggest = engine.take_captured_prompt_commands();
    assert_eq!(autosuggest.len(), 1);
    assert_eq!(autosuggest[0].command, "ls");

    // 5. Right-aligned RPROMPT flush against right margin (width 40) is stripped on both
    //    real commands and blank Enters.
    let mut rprompt_eng = TerminalEngine::new(TerminalSize::new(40, 8), 100);
    rprompt_eng.process_bytes(b"user@host:/srv$ df -h\x1b[1;33H14:30:00\x1b[1;22H");
    assert!(rprompt_eng.arm_prompt_command_capture(false));
    rprompt_eng.process_bytes(b"\r\nFilesystem\r\n");
    let rp_cmd = rprompt_eng.take_captured_prompt_commands();
    assert_eq!(rp_cmd.len(), 1);
    assert_eq!(rp_cmd[0].command, "df -h");

    rprompt_eng.process_bytes(b"user@host:/srv$ \x1b[3;33H14:30:01\x1b[3;17H");
    assert!(rprompt_eng.arm_prompt_command_capture(false));
    rprompt_eng.process_bytes(b"\r\n");
    assert!(
        rprompt_eng.take_captured_prompt_commands().is_empty(),
        "blank Enter with RPROMPT must never capture RPROMPT text as a command"
    );

    // 6. `clear` (`CSI 2 J`) and `vim` (`CSI ? 1049 h`) commit BEFORE screen erase / alt-screen swap.
    let mut tui_eng = TerminalEngine::new(TerminalSize::new(60, 10), 100);
    tui_eng.process_bytes(b"root@localhost:/opt# clear");
    assert!(tui_eng.arm_prompt_command_capture(false));
    tui_eng.process_bytes(b"\x1b[H\x1b[2Jroot@localhost:/opt# ");
    let clear_cmds = tui_eng.take_captured_prompt_commands();
    assert_eq!(clear_cmds.len(), 1);
    assert_eq!(clear_cmds[0].command, "clear");

    tui_eng.process_bytes(b"vim /etc/hosts");
    assert!(tui_eng.arm_prompt_command_capture(false));
    tui_eng.process_bytes(b"\x1b[?1049hVIM BUFFER");
    let vim_cmds = tui_eng.take_captured_prompt_commands();
    assert_eq!(vim_cmds.len(), 1);
    assert_eq!(vim_cmds[0].command, "vim /etc/hosts");

    // 7. Scrolled up in scrollback (`display_offset > 0`) still arms and captures on Enter.
    let mut scroll_eng = TerminalEngine::new(TerminalSize::new(60, 4), 100);
    for i in 0..10 {
        scroll_eng.process_bytes(format!("line {i}\r\n").as_bytes());
    }
    scroll_eng.process_bytes(b"root@localhost:/opt# uname -a");
    scroll_eng.scroll_display(3);
    assert!(scroll_eng.snapshot().display_offset > 0);
    assert!(scroll_eng.arm_prompt_command_capture(false));
    scroll_eng.scroll_to_bottom();
    scroll_eng.process_bytes(b"\r\nLinux\r\n");
    let sc_cmds = scroll_eng.take_captured_prompt_commands();
    assert_eq!(sc_cmds.len(), 1);
    assert_eq!(sc_cmds[0].command, "uname -a");
}

#[test]
fn remote_prompt_capture_blocks_no_echo_passwords_masked_repls_alt_screen_and_ctrl_c() {
    // 1. Password / passphrase / confirmation / REPL prompts must NEVER arm.
    for prompt in [
        "[sudo] password for root: ",
        "Password: ",
        "Enter passphrase for key '/root/.ssh/id_ed25519': ",
        "2FA verification code: ",
        "Do you want to continue? [Y/n] ",
        ">>> ",
        "mysql> ",
        "postgres-# ",
    ] {
        let mut engine = TerminalEngine::new(TerminalSize::new(80, 10), 100);
        engine.process_bytes(prompt.as_bytes());
        assert!(
            !engine.arm_prompt_command_capture(false),
            "prompt {prompt:?} must NEVER arm command capture"
        );
        engine.process_bytes(b"supersecret123\r\n");
        assert_eq!(engine.take_captured_prompt_commands(), Vec::new());
    }

    // 2. Adversarial no-echo prompt mimicking a shell prompt (`read -s -p "root@localhost:/opt# "`):
    //    Because echo is off, zero characters appear in the grid, so nothing can ever be captured!
    let mut no_echo = TerminalEngine::new(TerminalSize::new(80, 10), 100);
    no_echo.process_bytes(b"root@localhost:/opt# ");
    assert!(no_echo.arm_prompt_command_capture(false));
    no_echo.process_bytes(b"\r\n");
    assert!(
        no_echo.take_captured_prompt_commands().is_empty(),
        "no-echo input must NEVER be captured even on a shell-like prompt"
    );

    // 3. Masked secret input (`****`, `••••`) is explicitly rejected even if echoed.
    let mut masked = TerminalEngine::new(TerminalSize::new(80, 10), 100);
    masked.process_bytes(b"root@localhost:/opt# ********");
    assert!(masked.arm_prompt_command_capture(false));
    masked.process_bytes(b"\r\n");
    assert_eq!(masked.take_captured_prompt_commands(), Vec::new());

    // 4. Alternate screen (`vim` / `less` / `htop`) must never arm or capture.
    let mut alt = TerminalEngine::new(TerminalSize::new(80, 10), 100);
    alt.process_bytes(b"\x1b[?1049hroot@localhost:/opt# :wq");
    assert!(!alt.arm_prompt_command_capture(false));
    alt.process_bytes(b"\r\n");
    assert_eq!(alt.take_captured_prompt_commands(), Vec::new());

    // 5. Leading ASCII space preserves `started_with_space = true` for `ignore_space_prefix`.
    let mut space_eng = TerminalEngine::new(TerminalSize::new(80, 10), 100);
    space_eng.process_bytes(b"root@localhost:/opt#  export SECRET_KEY=hidden");
    assert!(space_eng.arm_prompt_command_capture(true));
    space_eng.process_bytes(b"\r\n");
    let sp = space_eng.take_captured_prompt_commands();
    assert_eq!(sp.len(), 1);
    assert!(sp[0].started_with_space);

    // 6. `Ctrl+C` cancels pending capture so subsequent `\r\n` does not record aborted input.
    let mut cancel_eng = TerminalEngine::new(TerminalSize::new(80, 10), 100);
    cancel_eng.process_bytes(b"root@localhost:/opt# rm -rf /tmp/oops");
    assert!(cancel_eng.arm_prompt_command_capture(false));
    cancel_eng.cancel_prompt_command_capture();
    cancel_eng.process_bytes(b"^C\r\nroot@localhost:/opt# ");
    assert_eq!(cancel_eng.take_captured_prompt_commands(), Vec::new());
}

#[test]
fn remote_prompt_capture_defers_to_osc133_but_captures_nested_interactive_subshell() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 12), 100);

    // Native OSC 133 session: outer shell prompt MUST NOT arm heuristic prompt capture.
    engine.process_bytes(b"\x1b]133;A\x07user@prod:~$ \x1b]133;B\x07ls");
    assert!(
        !engine.arm_prompt_command_capture(false),
        "native OSC 133 prompt must defer to OSC 133 to avoid duplicate history entries"
    );
    engine.process_bytes(b"\x1b]133;C\x07\r\nfile.txt\r\n\x1b]133;D;0\x07");
    assert_eq!(engine.take_captured_prompt_commands(), Vec::new());

    // Launch a nested interactive subshell (`sudo -i`): outer OSC 133 block stays `Running`,
    // inner shell has no OSC 133 markers -> inner commands ARE captured with inner CWD!
    engine.process_bytes(
        b"\x1b]133;A\x07user@prod:~$ \x1b]133;B\x07sudo -i\x1b]133;C\x07\r\nroot@prod:/etc# cat hosts",
    );
    assert!(
        engine.arm_prompt_command_capture(false),
        "nested interactive subshell inside OSC 133 session must arm prompt capture"
    );
    engine.process_bytes(b"\r\n127.0.0.1 localhost\r\nroot@prod:/etc# ");
    let nested = engine.take_captured_prompt_commands();
    assert_eq!(nested.len(), 1);
    assert_eq!(nested[0].command, "cat hosts");
    assert_eq!(nested[0].cwd.as_deref(), Some("/etc"));

    // Transition guard: if armed before OSC 133;C arrives, OSC 133;C cancels pending capture.
    let mut trans = TerminalEngine::new(TerminalSize::new(80, 12), 100);
    trans.process_bytes(b"user@prod:~$ source /etc/profile");
    assert!(trans.arm_prompt_command_capture(false));
    trans.process_bytes(b"\x1b]133;C\x07\r\n\x1b]133;D;0\x07");
    assert_eq!(trans.take_captured_prompt_commands(), Vec::new());
}

#[test]
fn line_timestamps_record_scrollback_blank_linefeed_and_preserve_content_hash() {
    let mut engine = TerminalEngine::new(TerminalSize::new(40, 4), 20);
    let t0 = 1_700_000_000_000u64;

    // 1. Fresh terminal has zero timestamps on every row.
    let s0 = engine.snapshot();
    assert!(s0.rows.iter().all(|r| r.timestamp_unix_ms == 0));

    // 2. Write two lines at distinct timestamps + an intentional blank output linefeed.
    engine.process_bytes_with_timestamp(b"line-0\r\n", t0 + 1_000);
    engine.process_bytes_with_timestamp(b"\r\n", t0 + 2_000);
    engine.process_bytes_with_timestamp(b"line-2", t0 + 3_000);
    let s1 = engine.snapshot();
    assert_eq!(s1.rows[0].timestamp_unix_ms, t0 + 1_000);
    assert_eq!(s1.rows[1].timestamp_unix_ms, t0 + 2_000);
    assert_eq!(s1.rows[2].timestamp_unix_ms, t0 + 3_000);
    // Untouched row below cursor stays 0.
    assert_eq!(s1.rows[3].timestamp_unix_ms, 0);

    // 3. Updating timestamp on an existing line keeps content_hash identical when cells match.
    let hash_before = s1.rows[2].content_hash;
    engine.process_bytes_with_timestamp(b"\rline-2", t0 + 9_000);
    let s2 = engine.snapshot();
    assert_eq!(s2.rows[2].timestamp_unix_ms, t0 + 9_000);
    assert_eq!(s2.rows[2].content_hash, hash_before);

    // 4. Scroll off into history and verify scrollback + overscan_top_row retain exact timestamps.
    engine.process_bytes_with_timestamp(b"\r\nline-3\r\n", t0 + 4_000);
    engine.process_bytes_with_timestamp(b"line-4\r\n", t0 + 5_000);
    engine.process_bytes_with_timestamp(b"line-5", t0 + 6_000);
    let live = engine.snapshot();
    assert_eq!(live.history_size, 2);
    assert_eq!(live.rows[0].timestamp_unix_ms, t0 + 9_000);
    assert_eq!(live.rows[1].timestamp_unix_ms, t0 + 4_000);
    assert_eq!(live.rows[2].timestamp_unix_ms, t0 + 5_000);
    assert_eq!(live.rows[3].timestamp_unix_ms, t0 + 6_000);
    assert_eq!(
        engine.overscan_top_row().map(|r| r.timestamp_unix_ms),
        Some(t0 + 2_000)
    );
}

#[test]
fn line_timestamps_scrollback_clear_alt_screen_and_reflow_semantics() {
    let mut engine = TerminalEngine::new(TerminalSize::new(20, 4), 20);
    let t0 = 1_700_000_100_000u64;

    // Fill 6 lines -> 2 lines scroll into history.
    for i in 0..6u64 {
        let ts = t0 + (i + 1) * 1_000;
        let line = if i < 5 {
            format!("row-{i}\r\n")
        } else {
            format!("row-{i}")
        };
        engine.process_bytes_with_timestamp(line.as_bytes(), ts);
    }
    let live = engine.snapshot();
    assert_eq!(live.history_size, 2);
    assert_eq!(live.rows[0].timestamp_unix_ms, t0 + 3_000);
    assert_eq!(live.rows[1].timestamp_unix_ms, t0 + 4_000);
    assert_eq!(live.rows[2].timestamp_unix_ms, t0 + 5_000);
    assert_eq!(live.rows[3].timestamp_unix_ms, t0 + 6_000);
    // Overscan row directly above live row 0 is history row-1 (t0 + 2_000).
    assert_eq!(
        engine.overscan_top_row().map(|r| r.timestamp_unix_ms),
        Some(t0 + 2_000)
    );

    // Scroll up into history via pure scroll-shift fast path.
    engine.scroll_lines(2);
    let scrolled = engine.snapshot();
    assert_eq!(scrolled.rows[0].timestamp_unix_ms, t0 + 1_000);
    assert_eq!(scrolled.rows[1].timestamp_unix_ms, t0 + 2_000);
    assert_eq!(scrolled.rows[2].timestamp_unix_ms, t0 + 3_000);
    assert_eq!(scrolled.rows[3].timestamp_unix_ms, t0 + 4_000);
    assert_eq!(engine.overscan_top_row(), None);
    engine.scroll_to_bottom();

    // Alt-screen suppresses timestamps completely while preserving primary timestamps (even across resize).
    engine.process_bytes_with_timestamp(b"\x1b[?1049hVIM LINE 1\r\nVIM LINE 2", t0 + 50_000);
    let alt = engine.snapshot();
    assert!(alt.mode.contains(TerminalModeFlags::ALT_SCREEN));
    assert!(alt.rows.iter().all(|r| r.timestamp_unix_ms == 0));
    assert_eq!(engine.overscan_top_row(), None);

    // Resize while in alt screen, then exit alt screen -> primary timestamps remain intact!
    engine.resize(TerminalSize::new(24, 4));
    engine.process_bytes_with_timestamp(b"\x1b[?1049l", t0 + 60_000);
    let restored = engine.snapshot();
    assert!(!restored.mode.contains(TerminalModeFlags::ALT_SCREEN));
    assert_eq!(restored.rows[0].timestamp_unix_ms, t0 + 3_000);
    assert_eq!(restored.rows[1].timestamp_unix_ms, t0 + 4_000);
    assert_eq!(restored.rows[2].timestamp_unix_ms, t0 + 5_000);
    assert_eq!(restored.rows[3].timestamp_unix_ms, t0 + 6_000);

    // Horizontal shrink reflow WITHOUT OSC 133 blocks preserves per-line timestamps across wrapped rows.
    let mut reflow_eng = TerminalEngine::new(TerminalSize::new(20, 6), 50);
    reflow_eng.process_bytes_with_timestamp(b"0123456789abcdef\r\n", t0 + 10_000);
    reflow_eng.process_bytes_with_timestamp(b"short", t0 + 20_000);
    reflow_eng.resize(TerminalSize::new(10, 6));
    let shrunk = reflow_eng.snapshot();
    // 16-char first line wraps into `Line(-1)` ("0123456789", in history) and `Line(0)` ("abcdef");
    // both wrapped physical rows preserve t0 + 10_000, while "short" stays at `Line(1)` with t0 + 20_000.
    assert_eq!(shrunk.history_size, 1);
    assert_eq!(
        reflow_eng.overscan_top_row().map(|r| r.timestamp_unix_ms),
        Some(t0 + 10_000)
    );
    assert_eq!(shrunk.rows[0].timestamp_unix_ms, t0 + 10_000);
    assert_eq!(shrunk.rows[1].timestamp_unix_ms, t0 + 20_000);
    assert_eq!(shrunk.rows[2].timestamp_unix_ms, 0);

    // Grow back to 20 columns -> unwraps back to rows 0 and 1 with exact timestamps.
    reflow_eng.resize(TerminalSize::new(20, 6));
    let grown = reflow_eng.snapshot();
    assert_eq!(grown.rows[0].timestamp_unix_ms, t0 + 10_000);
    assert_eq!(grown.rows[1].timestamp_unix_ms, t0 + 20_000);
    assert_eq!(grown.rows[2].timestamp_unix_ms, 0);

    // Clear line (CSI 2 K), clear below (CSI 0 J), clear all (CSI 2 J), and reset.
    reflow_eng.process_bytes_with_timestamp(b"\x1b[2K", t0 + 25_000);
    let cleared_line = reflow_eng.snapshot();
    assert_eq!(cleared_line.rows[0].timestamp_unix_ms, t0 + 10_000);
    assert_eq!(cleared_line.rows[1].timestamp_unix_ms, 0);

    reflow_eng.process_bytes_with_timestamp(b"\x1b[2J\x1b[H", t0 + 30_000);
    let cleared_all = reflow_eng.snapshot();
    assert!(cleared_all.rows.iter().all(|r| r.timestamp_unix_ms == 0));
    // Scrollback still retained row 0's timestamp before CSI 3 J!
    reflow_eng.scroll_lines(1);
    let hist_snap = reflow_eng.snapshot();
    assert_eq!(hist_snap.rows[0].timestamp_unix_ms, t0 + 10_000);

    reflow_eng.reset();
    let after_reset = reflow_eng.snapshot();
    assert!(after_reset.rows.iter().all(|r| r.timestamp_unix_ms == 0));
}

#[test]
fn osc133_without_c_marker_finalizes_finished_block_with_start_timestamp_and_ignores_blank_enter() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 10), 100);
    let t0 = 1_700_001_000_000u64;

    // Simulate Windows PowerShell / remote shell emitting A -> B -> <cmd+output> -> D without C.
    engine.process_bytes_with_timestamp(b"\x1b]133;A\x07PS C:\\> \x1b]133;B\x07", t0 + 1_000);
    engine.process_bytes_with_timestamp(b"echo hello\r\n", t0 + 5_000);
    engine.process_bytes_with_timestamp(b"hello\r\n", t0 + 6_000);
    engine.process_bytes_with_timestamp(b"\x1b]133;D;0\x07", t0 + 7_000);

    let blocks = engine.command_blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(
        blocks[0].state,
        CommandBlockState::Finished { exit_code: Some(0) }
    );
    assert_eq!(blocks[0].command_text, "echo hello");
    assert_eq!(blocks[0].started_at_unix_ms, t0 + 5_000);
    assert_eq!(blocks[0].finished_at_unix_ms, Some(t0 + 7_000));
    assert_eq!(blocks[0].duration_ms, None);
    assert_eq!(
        engine.extract_block_output(blocks[0].id).as_deref(),
        Some("hello")
    );

    // Blank Enter without C (A -> B -> \r\n -> D;0) must NOT create a bogus finished block.
    engine.process_bytes_with_timestamp(
        b"\x1b]133;A\x07PS C:\\> \x1b]133;B\x07\r\n\x1b]133;D;0\x07",
        t0 + 10_000,
    );
    assert_eq!(engine.command_blocks().len(), 2);
    assert_eq!(
        engine.command_blocks()[1].state,
        CommandBlockState::Prompting
    );

    // Subsequent prompt A reuses the unexecuted Prompting slot cleanly.
    engine.process_bytes_with_timestamp(
        b"\x1b]133;A\x07PS C:\\> \x1b]133;B\x07false\r\n\x1b]133;D;1\x07",
        t0 + 12_000,
    );
    let blocks_after = engine.command_blocks();
    assert_eq!(blocks_after.len(), 2);
    assert_eq!(
        blocks_after[1].state,
        CommandBlockState::Finished { exit_code: Some(1) }
    );
    assert_eq!(blocks_after[1].command_text, "false");
    assert_eq!(blocks_after[1].started_at_unix_ms, t0 + 12_000);

    // Snapshot visible_blocks carries the exact started_at_unix_ms for pill timestamp rendering.
    let snap = engine.snapshot();
    assert_eq!(snap.visible_blocks.len(), 2);
    assert_eq!(snap.visible_blocks[0].started_at_unix_ms, t0 + 5_000);
    assert_eq!(snap.visible_blocks[1].started_at_unix_ms, t0 + 12_000);
}

#[test]
fn alt_screen_decstbm_jk_scroll_reuses_unchanged_row_arcs_and_matches_full_grid() {
    use std::fmt::Write as _;

    let size = TerminalSize::new(100, 30);
    let mut eng = TerminalEngine::new(size, 500);
    let mut ref_eng = TerminalEngine::new(size, 500);

    let init = {
        let mut s = String::from("\x1b[?1049h\x1b[1;1HTABLINE: main.rs");
        for r in 2..=28 {
            let _ = write!(
                s,
                "\x1b[{r};1Hline_{r:03}: fn work_{r}() -> usize {{ {r} }}"
            );
        }
        s.push_str("\x1b[29;1HSTATUS: line 28");
        s.push_str("\x1b[30;1H-- NORMAL --");
        // Set Neovim-style scrolling region covering rows 2..=28 (1-based).
        s.push_str("\x1b[2;28r");
        s.into_bytes()
    };
    eng.process_bytes(&init);
    ref_eng.process_bytes(&init);
    let snap0 = eng.sync_snapshot();
    ref_eng.force_full_damage = true;
    let ref0 = ref_eng.sync_snapshot();
    assert_snapshots_cells_equal(&snap0, &ref0);

    // 1. Scroll DOWN (`j`): cursor to bottom of scroll region (row 28), LF scrolls 2..=28 up by 1,
    //    redraw new bottom row (28) and statusline (29).
    let step_j = b"\x1b[28;1H\n\x1b[28;1H\x1b[2Kline_029: fn work_29() -> usize { 29 }\x1b[29;1H\x1b[2KSTATUS: line 29";
    eng.process_bytes(step_j);
    ref_eng.process_bytes(step_j);
    let snap_j = eng.sync_snapshot();
    ref_eng.force_full_damage = true;
    let ref_j = ref_eng.sync_snapshot();
    assert_snapshots_cells_equal(&snap_j, &ref_j);

    // Row 0 (tabline) and row 29 (cmdline) stayed in place with identical Arc pointers!
    assert!(Arc::ptr_eq(&snap_j.rows[0], &snap0.rows[0]));
    assert!(Arc::ptr_eq(&snap_j.rows[29], &snap0.rows[29]));
    // Rows 1..27 shifted up by 1 from snap0.rows[2..28] with identical Arc pointers!
    for r in 1..27 {
        assert!(
            Arc::ptr_eq(&snap_j.rows[r], &snap0.rows[r + 1]),
            "row {r} should reuse Arc from previous row {}",
            r + 1
        );
    }

    // 2. Scroll UP (`k`): cursor to top of scroll region (row 2), ESC M (`reverse_index`) scrolls
    //    2..=28 down by 1, redraw new top row (2) and statusline (29).
    let step_k =
        b"\x1b[2;1H\x1bM\x1b[2;1H\x1b[2Kline_002: restored top\x1b[29;1H\x1b[2KSTATUS: line 28";
    eng.process_bytes(step_k);
    ref_eng.process_bytes(step_k);
    let snap_k = eng.sync_snapshot();
    ref_eng.force_full_damage = true;
    let ref_k = ref_eng.sync_snapshot();
    assert_snapshots_cells_equal(&snap_k, &ref_k);

    assert!(Arc::ptr_eq(&snap_k.rows[0], &snap_j.rows[0]));
    assert!(Arc::ptr_eq(&snap_k.rows[29], &snap_j.rows[29]));
    for r in 2..28 {
        assert!(
            Arc::ptr_eq(&snap_k.rows[r], &snap_j.rows[r - 1]),
            "row {r} should reuse Arc from previous row {}",
            r - 1
        );
    }

    // 3. CSI SU (`1S`), SD (`1T`), IL (`1L`), DL (`1M`) also reuse unchanged rows cleanly.
    for seq in [
        b"\x1b[1S\x1b[28;1Hnew_su".as_slice(),
        b"\x1b[1T\x1b[2;1Hnew_sd".as_slice(),
        b"\x1b[10;1H\x1b[2L\x1b[10;1Hinserted".as_slice(),
        b"\x1b[10;1H\x1b[2M".as_slice(),
    ] {
        let prev = eng.sync_snapshot();
        eng.process_bytes(seq);
        ref_eng.process_bytes(seq);
        let cur = eng.sync_snapshot();
        ref_eng.force_full_damage = true;
        let expected = ref_eng.sync_snapshot();
        assert_snapshots_cells_equal(&cur, &expected);
        assert!(Arc::ptr_eq(&cur.rows[0], &prev.rows[0]));
        assert!(Arc::ptr_eq(&cur.rows[29], &prev.rows[29]));
    }
}

fn assert_snapshots_cells_equal(actual: &TerminalSnapshot, expected: &TerminalSnapshot) {
    assert_eq!(actual.size, expected.size);
    assert_eq!(actual.rows.len(), expected.rows.len());
    for (r, (a, e)) in actual.rows.iter().zip(expected.rows.iter()).enumerate() {
        assert_eq!(
            a.cells.as_ref(),
            e.cells.as_ref(),
            "cell mismatch at row {r}"
        );
        assert_eq!(a.extras, e.extras, "extra mismatch at row {r}");
        assert_eq!(
            a.last_visible_col, e.last_visible_col,
            "last_visible_col mismatch at row {r}"
        );
        assert_eq!(a.row_flags, e.row_flags, "row_flags mismatch at row {r}");
        assert_eq!(
            a.content_hash, e.content_hash,
            "content_hash mismatch at row {r}"
        );
        assert_eq!(
            a.timestamp_unix_ms, e.timestamp_unix_ms,
            "timestamp mismatch at row {r}"
        );
    }
}

#[test]
fn viewport_scroll_tracker_randomized_parity_against_full_rebuild() {
    use std::fmt::Write as _;

    let size = TerminalSize::new(24, 12);
    let mut eng = TerminalEngine::new(size, 200);
    let mut ref_eng = TerminalEngine::new(size, 200);

    // Deterministic xorshift64 PRNG so failures are 100% reproducible.
    let mut state = 0x5EED_CAFE_BABE_1337u64;
    let mut next_u64 = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut next_mod = |bound: u64| usize::try_from(next_u64() % bound).unwrap_or(0);

    let init = b"\x1b[?1049h\x1b[1;1Hinit_alt\r\n";
    eng.process_bytes_with_timestamp(init, 1_700_000_000_000);
    ref_eng.process_bytes_with_timestamp(init, 1_700_000_000_000);
    let _ = eng.sync_snapshot();
    let _ = ref_eng.sync_snapshot();

    for step in 0..500usize {
        let mut seq = String::new();
        let ops_in_step = 1 + next_mod(5);
        for _ in 0..ops_in_step {
            match next_mod(18) {
                0 => {
                    // Set DECSTBM scrolling region
                    let top = 1 + next_mod(8);
                    let bottom = (top + 1 + next_mod(6)).min(12);
                    let _ = write!(seq, "\x1b[{top};{bottom}r");
                }
                1 => {
                    // Cursor goto + ASCII write
                    let r = 1 + next_mod(12);
                    let c = 1 + next_mod(24);
                    let _ = write!(seq, "\x1b[{r};{c}Hs{step:03}");
                }
                2 => {
                    // Linefeed / scroll up at bottom of region
                    let n = 1 + next_mod(3);
                    for _ in 0..n {
                        seq.push('\n');
                    }
                }
                3 => {
                    // Reverse index (`ESC M`)
                    seq.push_str("\x1bM");
                }
                4 => {
                    // CSI SU (`scroll_up`)
                    let n = 1 + next_mod(4);
                    let _ = write!(seq, "\x1b[{n}S");
                }
                5 => {
                    // CSI SD (`scroll_down`)
                    let n = 1 + next_mod(4);
                    let _ = write!(seq, "\x1b[{n}T");
                }
                6 => {
                    // Insert blank lines (`IL`)
                    let r = 1 + next_mod(12);
                    let n = 1 + next_mod(3);
                    let _ = write!(seq, "\x1b[{r};1H\x1b[{n}L");
                }
                7 => {
                    // Delete lines (`DL`)
                    let r = 1 + next_mod(12);
                    let n = 1 + next_mod(3);
                    let _ = write!(seq, "\x1b[{r};1H\x1b[{n}M");
                }
                8 => {
                    // Wide CJK near right edge (triggers LEADING_WIDE_CHAR_SPACER + wrap)
                    let r = 1 + next_mod(12);
                    let c = 22 + next_mod(3);
                    let _ = write!(seq, "\x1b[{r};{c}H中文测试");
                }
                9 => {
                    // Overwrite col 0/1 (tests LEADING_WIDE_CHAR_SPACER cleanup on line - 1!)
                    let r = 1 + next_mod(12);
                    let c = 1 + next_mod(2);
                    let _ = write!(seq, "\x1b[{r};{c}HZ");
                }
                10 => {
                    // Put tab (including when `input_needs_wrap` may be set)
                    seq.push('\t');
                }
                11 => {
                    // Insert/delete/erase chars on current line
                    let r = 1 + next_mod(12);
                    let c = 1 + next_mod(20);
                    let sub = match next_mod(3) {
                        0 => "@",
                        1 => "P",
                        _ => "X",
                    };
                    let _ = write!(seq, "\x1b[{r};{c}H\x1b[2{sub}");
                }
                12 => {
                    // Clear line (`EL`)
                    let r = 1 + next_mod(12);
                    let c = 1 + next_mod(24);
                    let m = next_mod(3);
                    let _ = write!(seq, "\x1b[{r};{c}H\x1b[{m}K");
                }
                13 => {
                    // Clear screen (`ED` 0=Below, 1=Above, 2=All)
                    let r = 1 + next_mod(12);
                    let c = 1 + next_mod(24);
                    let m = next_mod(3);
                    let _ = write!(seq, "\x1b[{r};{c}H\x1b[{m}J");
                }
                14 => {
                    // Long wrapping line across multiple rows
                    seq.push_str("0123456789abcdefghijklmnopqrstuvwxyz");
                }
                15 => {
                    // Toggle Insert mode (unset triggers `mark_fully_damaged()` in alacritty)
                    seq.push_str(if next_mod(2) == 0 {
                        "\x1b[4h"
                    } else {
                        "\x1b[4l"
                    });
                }
                16 => {
                    // Swap alt-screen / primary screen periodically
                    seq.push_str(if next_mod(2) == 0 {
                        "\x1b[?1049h"
                    } else {
                        "\x1b[?1049l"
                    });
                }
                _ => {
                    // SGR color + combining mark
                    let fg = 31 + next_mod(7);
                    let _ = write!(seq, "\x1b[{fg}me\u{0301}\x1b[0m");
                }
            }
        }

        let ts = 1_700_000_001_000 + step as u64 * 10;
        eng.process_bytes_with_timestamp(seq.as_bytes(), ts);
        ref_eng.process_bytes_with_timestamp(seq.as_bytes(), ts);
        let actual = eng.sync_snapshot();
        ref_eng.force_full_damage = true;
        let expected = ref_eng.sync_snapshot();
        assert_snapshots_cells_equal(&actual, &expected);
    }
}

#[test]
fn legacy_alt_screen_47_1047_1048_isolate_scrollback_and_restore_primary() {
    let mut engine = TerminalEngine::new(TerminalSize::new(80, 12), 500);
    for i in 0..60 {
        engine.process_bytes(format!("primary-history-line-{i:03}\r\n").as_bytes());
    }
    let primary_history = engine.history_len();
    assert!(primary_history >= 40);

    // 1. Legacy DECSET 47 (`TERM=xterm-color` htop/less) enters ALT_SCREEN and isolates scrollback.
    engine.process_bytes(b"\x1b[?47h\x1b[HALT-47-VIEW");
    assert!(engine.mode_flags().contains(TerminalModeFlags::ALT_SCREEN));
    engine.process_bytes(b"\x1b[?47$p");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?47;1$y".to_vec()]);

    let snap = engine.sync_snapshot();
    assert_eq!(snap.history_size, 0);
    assert_eq!(snap.display_offset, 0);

    // Every scrollback mutation must be a strict no-op while in ALT_SCREEN.
    engine.scroll_lines(20);
    engine.scroll_page_up();
    engine.scroll_to_top();
    assert!(!engine.set_display_offset(15));
    assert!(!engine.scroll_to_abs_line(0));
    assert_eq!(engine.display_offset(), 0);
    assert_eq!(engine.sync_snapshot().display_offset, 0);

    // Alternate scroll emits Up/Down arrows (normal + AppCursor) and honors `?1007l`.
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::WheelUp),
            col: 5,
            row: 5,
            modifiers: Modifiers::empty(),
            pixel: None,
        }),
        b"\x1b[A"
    );
    engine.process_bytes(b"\x1b[?1h");
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::WheelDown),
            col: 5,
            row: 5,
            modifiers: Modifiers::empty(),
            pixel: None,
        }),
        b"\x1bOB"
    );
    engine.process_bytes(b"\x1b[?1007l");
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::WheelDown),
            col: 5,
            row: 5,
            modifiers: Modifiers::empty(),
            pixel: None,
        }),
        b""
    );
    engine.process_bytes(b"\x1b[?1007h\x1b[?1l\x1b[?47l");
    assert!(!engine.mode_flags().contains(TerminalModeFlags::ALT_SCREEN));
    assert_eq!(engine.history_len(), primary_history);
    engine.process_bytes(b"\x1b[?47$p");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?47;2$y".to_vec()]);

    // 2. DECSET 1048 (save/restore cursor) + 1047 (alt screen).
    engine.process_bytes(b"\x1b[4;7H\x1b[?1048h\x1b[?1047h\x1b[HALT-1047");
    assert!(engine.mode_flags().contains(TerminalModeFlags::ALT_SCREEN));
    engine.process_bytes(b"\x1b[?1047$p");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?1047;1$y".to_vec()]);
    engine.scroll_lines(10);
    assert_eq!(engine.display_offset(), 0);
    engine.process_bytes(b"\x1b[?1047l\x1b[?1048l");
    assert!(!engine.mode_flags().contains(TerminalModeFlags::ALT_SCREEN));
    let restored = engine.sync_snapshot();
    assert_eq!(restored.cursor.row, 3);
    assert_eq!(restored.cursor.col, 6);
    assert_eq!(restored.history_size, primary_history);

    // 3. Modern DECSET 1049 also blocks all scrollback entry points.
    engine.process_bytes(b"\x1b[?1049h\x1b[HALT-1049");
    engine.scroll_lines(25);
    engine.scroll_page_up();
    engine.scroll_to_top();
    assert!(!engine.set_display_offset(10));
    assert!(!engine.scroll_to_abs_line(0));
    assert_eq!(engine.display_offset(), 0);
    engine.process_bytes(b"\x1b[?1049l");
    engine.scroll_lines(5);
    assert_eq!(engine.display_offset(), 5);
}

#[test]
fn top_primary_screen_app_cursor_hidden_cursor_translates_wheel_without_breaking_shells() {
    let mut engine = TerminalEngine::new(TerminalSize::new(100, 30), 500);
    for i in 0..40 {
        engine.process_bytes(format!("shell-output-{i:02}\r\n").as_bytes());
    }

    let wheel_up = TerminalInputEvent::Mouse {
        kind: MouseEventKind::Press,
        button: Some(MouseButton::WheelUp),
        col: 10,
        row: 10,
        modifiers: Modifiers::empty(),
        pixel: None,
    };
    let wheel_down = TerminalInputEvent::Mouse {
        kind: MouseEventKind::Press,
        button: Some(MouseButton::WheelDown),
        col: 10,
        row: 10,
        modifiers: Modifiers::empty(),
        pixel: None,
    };

    // Normal shell prompt (`SHOW_CURSOR=true`, `APP_CURSOR=false`): no PTY bytes emitted.
    assert_eq!(engine.encode_input(&wheel_up), b"");
    assert_eq!(engine.encode_input(&wheel_down), b"");

    // `zsh` with `smkx` at prompt (`APP_CURSOR=true`, `APP_KEYPAD=true`, `SHOW_CURSOR=true`):
    // cursor is visible, so wheel must NEVER hijack shell scrollback.
    engine.process_bytes(b"\x1b[?1h\x1b=");
    assert_eq!(engine.encode_input(&wheel_up), b"");
    assert_eq!(engine.encode_input(&wheel_down), b"");
    engine.process_bytes(b"\x1b[?1l\x1b>");

    // CLI spinner hiding cursor (`SHOW_CURSOR=false`, `APP_CURSOR=false`): no PTY bytes emitted.
    engine.process_bytes(b"\x1b[?25l");
    assert_eq!(engine.encode_input(&wheel_up), b"");
    assert_eq!(engine.encode_input(&wheel_down), b"");
    engine.process_bytes(b"\x1b[?25h");

    // Exact Linux `procps-ng top` startup (primary screen, no `?1049h`, sets `?1h`, `=`, `?25l`).
    engine.process_bytes(b"\x1b[?1h\x1b=\x1b[?25l\x1b[2J\x1b[Htop - 12:00:00");
    assert!(!engine.mode_flags().contains(TerminalModeFlags::ALT_SCREEN));
    assert_eq!(engine.encode_input(&wheel_up), b"\x1bOA");
    assert_eq!(engine.encode_input(&wheel_down), b"\x1bOB");

    // Explicit `?1007l` disables alternate-scroll arrow translation.
    engine.process_bytes(b"\x1b[?1007l");
    assert_eq!(engine.encode_input(&wheel_down), b"");
    engine.process_bytes(b"\x1b[?1007h");
    assert_eq!(engine.encode_input(&wheel_down), b"\x1bOB");

    // Exact Linux `top` exit (`q`) restores normal shell scrollback behavior.
    engine.process_bytes(b"\x1b[?1l\x1b>\x1b[?12l\x1b[?25h");
    assert_eq!(engine.encode_input(&wheel_up), b"");
    assert_eq!(engine.encode_input(&wheel_down), b"");
}

#[test]
fn htop_sgr_x10_urxvt_and_decset9_wheel_encoding_never_emits_corrupted_or_quit_bytes() {
    let mut engine = TerminalEngine::new(TerminalSize::new(240, 60), 500);

    // 1. Modern `htop` (`TERM=xterm-256color`) exact combined DECSET `\x1b[?1006;1000h`.
    engine.process_bytes(
        b"\x1b[?1049h\x1b[22;0;0t\x1b[1;60r\x1b[4l\x1b[?7h\x1b[?1h\x1b=\x1b[?25l\x1b[?1006;1000h\x1b[2J",
    );
    let flags = engine.mode_flags();
    assert!(flags.contains(TerminalModeFlags::ALT_SCREEN));
    assert!(flags.contains(TerminalModeFlags::MOUSE_REPORT_CLICK));
    assert!(flags.contains(TerminalModeFlags::SGR_MOUSE));

    for col in [0u16, 10, 80, 95, 120, 223, 239] {
        for row in [0u16, 10, 59] {
            for (btn, code) in [(MouseButton::WheelUp, 64), (MouseButton::WheelDown, 65)] {
                let encoded = engine.encode_input(&TerminalInputEvent::Mouse {
                    kind: MouseEventKind::Press,
                    button: Some(btn),
                    col,
                    row,
                    modifiers: Modifiers::empty(),
                    pixel: None,
                });
                let expected = format!("\x1b[<{code};{};{}M", col + 1, row + 1);
                assert_eq!(encoded, expected.as_bytes());
                assert!(!encoded.contains(&b'q'));
                assert!(!encoded.contains(&0x03));
                assert!(!encoded.contains(&0x1c));
                assert!(
                    encoded
                        .iter()
                        .all(|&b| b == 0x1b || (0x20..=0x7e).contains(&b))
                );

                // Wheel never emits release, drag, or move packets.
                for non_press in [
                    MouseEventKind::Release,
                    MouseEventKind::Drag,
                    MouseEventKind::Move,
                ] {
                    assert_eq!(
                        engine.encode_input(&TerminalInputEvent::Mouse {
                            kind: non_press,
                            button: Some(btn),
                            col,
                            row,
                            modifiers: Modifiers::empty(),
                            pixel: None,
                        }),
                        b""
                    );
                }
            }
        }
    }

    // 2. Legacy `htop` (`TERM=xterm-color` / `screen-256color` / macOS ncurses 5.7) using `?47h` + `?1000h` (X10).
    engine.process_bytes(b"\x1b[?1006;1000l\x1b[?1049l\x1b[?47h\x1b[?1h\x1b[?1000h");
    assert!(engine.mode_flags().contains(TerminalModeFlags::ALT_SCREEN));
    assert!(
        engine
            .mode_flags()
            .contains(TerminalModeFlags::MOUSE_REPORT_CLICK)
    );
    assert!(!engine.mode_flags().contains(TerminalModeFlags::SGR_MOUSE));

    for col in [0u16, 10, 80, 94, 95, 100, 150, 223, 300] {
        for row in [0u16, 10, 80, 95, 120] {
            for btn in [MouseButton::WheelUp, MouseButton::WheelDown] {
                for mods in [
                    Modifiers::empty(),
                    Modifiers::SHIFT,
                    Modifiers::ALT,
                    Modifiers::CTRL,
                    Modifiers::SHIFT | Modifiers::ALT | Modifiers::CTRL,
                ] {
                    let encoded = engine.encode_input(&TerminalInputEvent::Mouse {
                        kind: MouseEventKind::Press,
                        button: Some(btn),
                        col,
                        row,
                        modifiers: mods,
                        pixel: None,
                    });
                    assert_eq!(encoded.len(), 6, "X10 wheel must always be 6 bytes");
                    assert_eq!(&encoded[..3], b"\x1b[M");
                    // Every payload byte must be strictly 7-bit printable ASCII (`0x20..=0x7E`)
                    // so ConPTY / UTF-8 layers never expand `>= 0x80` into 3-byte `U+FFFD`.
                    assert!(
                        encoded[3..].iter().all(|&b| (0x20..=0x7e).contains(&b)),
                        "X10 wheel byte out of 7-bit printable ASCII for col={col} row={row} mods={mods:?}: {encoded:?}"
                    );
                }
            }
        }
    }
    // Non-wheel X10 click beyond column 223 is cleanly dropped (never emits 0xFF).
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::Left),
            col: 230,
            row: 5,
            modifiers: Modifiers::empty(),
            pixel: None,
        }),
        b""
    );

    // 3. URXVT DECSET 1015 decimal mouse mode.
    engine.process_bytes(b"\x1b[?1015h");
    assert!(engine.is_urxvt_mouse());
    engine.process_bytes(b"\x1b[?1015$p");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?1015;1$y".to_vec()]);
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::WheelDown),
            col: 120,
            row: 30,
            modifiers: Modifiers::empty(),
            pixel: None,
        }),
        b"\x1b[97;121;31M"
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Release,
            button: Some(MouseButton::Left),
            col: 120,
            row: 30,
            modifiers: Modifiers::empty(),
            pixel: None,
        }),
        b"\x1b[35;121;31M"
    );
    // Switching to SGR 1006 clears URXVT 1015 cleanly.
    engine.process_bytes(b"\x1b[?1006h");
    assert!(!engine.is_urxvt_mouse());
    assert!(engine.mode_flags().contains(TerminalModeFlags::SGR_MOUSE));

    // 4. Legacy DECSET 9 (X10 press-only compat).
    engine.process_bytes(b"\x1b[?1006l\x1b[?1000l\x1b[?9h");
    engine.process_bytes(b"\x1b[?9$p");
    assert_eq!(engine.take_pty_writes(), vec![b"\x1b[?9;1$y".to_vec()]);
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Press,
            button: Some(MouseButton::Left),
            col: 3,
            row: 4,
            modifiers: Modifiers::CTRL,
            pixel: None,
        }),
        vec![0x1b, b'[', b'M', 32, 36, 37]
    );
    assert_eq!(
        engine.encode_input(&TerminalInputEvent::Mouse {
            kind: MouseEventKind::Release,
            button: Some(MouseButton::Left),
            col: 3,
            row: 4,
            modifiers: Modifiers::empty(),
            pixel: None,
        }),
        b""
    );
    engine.process_bytes(b"\x1b[?9l");
    assert!(
        !engine
            .mode_flags()
            .contains(TerminalModeFlags::MOUSE_REPORT_CLICK)
    );
}
