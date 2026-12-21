//! VT/xterm input encoding (keys, DECCKM arrows, function keys, bracketed paste,
//! SGR/X10 mouse reporting, alternate scroll, and focus events).

use alacritty_terminal::term::TermMode;
use pawsh_core::{KeyCode, Modifiers, MouseButton, MouseEventKind, TerminalInputEvent};

/// Encodes a [`TerminalInputEvent`] against an `alacritty_terminal::term::TermMode` bitmask.
pub(crate) fn encode_input_for_term_mode(event: &TerminalInputEvent, mode: TermMode) -> Vec<u8> {
    match event {
        TerminalInputEvent::RawBytes(bytes) => bytes.clone(),
        TerminalInputEvent::Text(text) => text.as_bytes().to_vec(),
        TerminalInputEvent::Paste(text) => encode_paste(text, mode),
        TerminalInputEvent::FocusChanged(focused) => {
            if mode.contains(TermMode::FOCUS_IN_OUT) {
                if *focused {
                    b"\x1b[I".to_vec()
                } else {
                    b"\x1b[O".to_vec()
                }
            } else {
                Vec::new()
            }
        }
        TerminalInputEvent::Resize(_) => Vec::new(),
        TerminalInputEvent::Key { code, modifiers } => encode_key(*code, *modifiers, mode),
        TerminalInputEvent::Mouse {
            kind,
            button,
            col,
            row,
            modifiers,
        } => encode_mouse(*kind, *button, *col, *row, *modifiers, mode),
    }
}

fn encode_paste(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        // Guard against bracketed-paste escape injection by iteratively stripping both
        // paste-start (`\x1b[200~`) and paste-end (`\x1b[201~`) markers.
        let sanitized: std::borrow::Cow<'_, str> =
            if memchr::memchr(0x1b, text.as_bytes()).is_some()
                && (text.contains("\x1b[200~") || text.contains("\x1b[201~"))
            {
                let mut owned = text.to_string();
                while owned.contains("\x1b[200~") || owned.contains("\x1b[201~") {
                    owned = owned.replace("\x1b[200~", "").replace("\x1b[201~", "");
                }
                std::borrow::Cow::Owned(owned)
            } else {
                std::borrow::Cow::Borrowed(text)
            };

        let mut out = Vec::with_capacity(sanitized.len() + 12);
        out.extend_from_slice(b"\x1b[200~");
        // Collapse CRLF -> LF inside bracketed paste so shells/editors never double-insert
        // newlines while preserving single LF lines cleanly.
        normalize_crlf_to_lf(sanitized.as_bytes(), &mut out);
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        // Outside bracketed paste, normalize CRLF and LF to CR (`\r`) matching xterm /
        // ConPTY / standard shell input semantics.
        let bytes = text.as_bytes();
        if memchr::memchr(b'\n', bytes).is_none() {
            return bytes.to_vec();
        }
        let mut out = Vec::with_capacity(bytes.len());
        normalize_newlines_to_cr(bytes, &mut out);
        out
    }
}

/// Copies `bytes` into `out`, collapsing `\r\n` into `\n`.
fn normalize_crlf_to_lf(bytes: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < bytes.len() {
        if let Some(rel) = memchr::memchr(b'\r', &bytes[i..]) {
            let cr_pos = i + rel;
            out.extend_from_slice(&bytes[i..cr_pos]);
            if cr_pos + 1 < bytes.len() && bytes[cr_pos + 1] == b'\n' {
                out.push(b'\n');
                i = cr_pos + 2;
            } else {
                out.push(b'\r');
                i = cr_pos + 1;
            }
        } else {
            out.extend_from_slice(&bytes[i..]);
            break;
        }
    }
}

/// Copies `bytes` into `out`, normalizing both `\r\n` and bare `\n` into `\r`.
fn normalize_newlines_to_cr(bytes: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < bytes.len() {
        if let Some(rel) = memchr::memchr(b'\n', &bytes[i..]) {
            let lf_pos = i + rel;
            if lf_pos > i && bytes[lf_pos - 1] == b'\r' {
                // Keep the preceding `\r`, drop `\n`.
                out.extend_from_slice(&bytes[i..lf_pos]);
            } else {
                out.extend_from_slice(&bytes[i..lf_pos]);
                out.push(b'\r');
            }
            i = lf_pos + 1;
        } else {
            out.extend_from_slice(&bytes[i..]);
            break;
        }
    }
}

fn xterm_modifier_param(modifiers: Modifiers) -> Option<u8> {
    let mut code = 1u8;
    if modifiers.contains(Modifiers::SHIFT) {
        code += 1;
    }
    if modifiers.contains(Modifiers::ALT) {
        code += 2;
    }
    if modifiers.contains(Modifiers::CTRL) {
        code += 4;
    }
    if modifiers.contains(Modifiers::SUPER) {
        code += 8;
    }
    (code > 1).then_some(code)
}

fn encode_cursor_or_ss3_key(letter: u8, modifiers: Modifiers, app_cursor: bool) -> Vec<u8> {
    if let Some(m) = xterm_modifier_param(modifiers) {
        format!("\x1b[1;{m}{}", letter as char).into_bytes()
    } else if app_cursor {
        vec![0x1b, b'O', letter]
    } else {
        vec![0x1b, b'[', letter]
    }
}

fn encode_tilde_key(num: u8, modifiers: Modifiers) -> Vec<u8> {
    if let Some(m) = xterm_modifier_param(modifiers) {
        format!("\x1b[{num};{m}~").into_bytes()
    } else {
        format!("\x1b[{num}~").into_bytes()
    }
}

fn encode_f1_to_f4(letter: u8, modifiers: Modifiers) -> Vec<u8> {
    if let Some(m) = xterm_modifier_param(modifiers) {
        format!("\x1b[1;{m}{}", letter as char).into_bytes()
    } else {
        vec![0x1b, b'O', letter]
    }
}

fn ctrl_char_byte(c: char) -> Option<u8> {
    match c {
        'a'..='z' => Some((c as u8 - b'a') + 1),
        'A'..='Z' => Some((c as u8 - b'A') + 1),
        '@' | ' ' | '2' => Some(0x00),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' | '~' => Some(0x1e),
        '_' | '/' | '7' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

fn encode_key(code: KeyCode, modifiers: Modifiers, mode: TermMode) -> Vec<u8> {
    let app_cursor = mode.contains(TermMode::APP_CURSOR);
    let alt = modifiers.contains(Modifiers::ALT);
    let ctrl = modifiers.contains(Modifiers::CTRL);
    let shift = modifiers.contains(Modifiers::SHIFT);

    match code {
        KeyCode::Enter => {
            let mut out = Vec::with_capacity(3);
            if alt {
                out.push(0x1b);
            }
            if mode.contains(TermMode::LINE_FEED_NEW_LINE) {
                out.extend_from_slice(b"\r\n");
            } else {
                out.push(b'\r');
            }
            out
        }
        KeyCode::Backspace => {
            let byte = if ctrl { 0x08 } else { 0x7f };
            if alt { vec![0x1b, byte] } else { vec![byte] }
        }
        KeyCode::Tab => {
            if shift {
                b"\x1b[Z".to_vec()
            } else if alt {
                vec![0x1b, b'\t']
            } else {
                vec![b'\t']
            }
        }
        KeyCode::Escape => {
            if alt {
                vec![0x1b, 0x1b]
            } else {
                vec![0x1b]
            }
        }
        KeyCode::Up => encode_cursor_or_ss3_key(b'A', modifiers, app_cursor),
        KeyCode::Down => encode_cursor_or_ss3_key(b'B', modifiers, app_cursor),
        KeyCode::Right => encode_cursor_or_ss3_key(b'C', modifiers, app_cursor),
        KeyCode::Left => encode_cursor_or_ss3_key(b'D', modifiers, app_cursor),
        KeyCode::Home => encode_cursor_or_ss3_key(b'H', modifiers, app_cursor),
        KeyCode::End => encode_cursor_or_ss3_key(b'F', modifiers, app_cursor),
        KeyCode::Insert => encode_tilde_key(2, modifiers),
        KeyCode::Delete => encode_tilde_key(3, modifiers),
        KeyCode::PageUp => encode_tilde_key(5, modifiers),
        KeyCode::PageDown => encode_tilde_key(6, modifiers),
        KeyCode::F(n) => match n {
            1 => encode_f1_to_f4(b'P', modifiers),
            2 => encode_f1_to_f4(b'Q', modifiers),
            3 => encode_f1_to_f4(b'R', modifiers),
            4 => encode_f1_to_f4(b'S', modifiers),
            5 => encode_tilde_key(15, modifiers),
            6 => encode_tilde_key(17, modifiers),
            7 => encode_tilde_key(18, modifiers),
            8 => encode_tilde_key(19, modifiers),
            9 => encode_tilde_key(20, modifiers),
            10 => encode_tilde_key(21, modifiers),
            11 => encode_tilde_key(23, modifiers),
            12 => encode_tilde_key(24, modifiers),
            _ => Vec::new(),
        },
        KeyCode::Char(c) => {
            if ctrl && let Some(ctrl_byte) = ctrl_char_byte(c) {
                return if alt {
                    vec![0x1b, ctrl_byte]
                } else {
                    vec![ctrl_byte]
                };
            }

            let resolved = if shift && c.is_ascii_lowercase() {
                c.to_ascii_uppercase()
            } else {
                c
            };
            let mut buf = [0u8; 4];
            let encoded = resolved.encode_utf8(&mut buf);
            if alt {
                let mut out = Vec::with_capacity(1 + encoded.len());
                out.push(0x1b);
                out.extend_from_slice(encoded.as_bytes());
                out
            } else {
                encoded.as_bytes().to_vec()
            }
        }
    }
}

fn encode_mouse(
    kind: MouseEventKind,
    button: Option<MouseButton>,
    col: u16,
    row: u16,
    modifiers: Modifiers,
    mode: TermMode,
) -> Vec<u8> {
    let report_click = mode.contains(TermMode::MOUSE_REPORT_CLICK);
    let report_drag = mode.contains(TermMode::MOUSE_DRAG);
    let report_motion = mode.contains(TermMode::MOUSE_MOTION);

    if !(report_click || report_drag || report_motion) {
        // Support DECSET 1007 alternate-scroll wheel translation in alt-screen programs (less, man).
        if mode.contains(TermMode::ALT_SCREEN)
            && mode.contains(TermMode::ALTERNATE_SCROLL)
            && kind == MouseEventKind::Press
        {
            let app_cursor = mode.contains(TermMode::APP_CURSOR);
            return match button {
                Some(MouseButton::WheelUp) => {
                    encode_cursor_or_ss3_key(b'A', Modifiers::empty(), app_cursor)
                }
                Some(MouseButton::WheelDown) => {
                    encode_cursor_or_ss3_key(b'B', Modifiers::empty(), app_cursor)
                }
                _ => Vec::new(),
            };
        }
        return Vec::new();
    }

    // Wheel events do not emit release packets.
    if kind == MouseEventKind::Release
        && matches!(button, Some(MouseButton::WheelUp | MouseButton::WheelDown))
    {
        return Vec::new();
    }

    match kind {
        MouseEventKind::Press | MouseEventKind::Release => {}
        MouseEventKind::Drag => {
            if !(report_drag || report_motion) {
                return Vec::new();
            }
        }
        MouseEventKind::Move => {
            if !report_motion {
                return Vec::new();
            }
        }
    }

    let mut cb: u8 = match button {
        Some(MouseButton::Left) => 0,
        Some(MouseButton::Middle) => 1,
        Some(MouseButton::Right) => 2,
        None => 3,
        Some(MouseButton::WheelUp) => 64,
        Some(MouseButton::WheelDown) => 65,
    };

    if modifiers.contains(Modifiers::SHIFT) {
        cb |= 4;
    }
    if modifiers.contains(Modifiers::ALT) {
        cb |= 8;
    }
    if modifiers.contains(Modifiers::CTRL) {
        cb |= 16;
    }
    if matches!(kind, MouseEventKind::Drag | MouseEventKind::Move) {
        cb |= 32;
    }

    let x = col.saturating_add(1);
    let y = row.saturating_add(1);

    if mode.contains(TermMode::SGR_MOUSE) {
        let suffix = if kind == MouseEventKind::Release {
            'm'
        } else {
            'M'
        };
        format!("\x1b[<{cb};{x};{y}{suffix}").into_bytes()
    } else {
        let x10_cb = if kind == MouseEventKind::Release {
            (cb & !0b11) | 3
        } else {
            cb
        };
        let cx = (x.min(223) as u8).saturating_add(32);
        let cy = (y.min(223) as u8).saturating_add(32);
        vec![0x1b, b'[', b'M', x10_cb.saturating_add(32), cx, cy]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_normalizes_newlines_outside_bracketed_paste() {
        let mode = TermMode::empty();
        assert_eq!(encode_paste("plain text", mode), b"plain text");
        assert_eq!(encode_paste("a\nb\nc", mode), b"a\rb\rc");
        assert_eq!(encode_paste("a\r\nb\r\n", mode), b"a\rb\r");
        assert_eq!(encode_paste("\r\n\n\r\n", mode), b"\r\r\r");
        assert_eq!(encode_paste("a\rb", mode), b"a\rb");
    }

    #[test]
    fn bracketed_paste_strips_both_markers_and_collapses_crlf() {
        let mode = TermMode::BRACKETED_PASTE;
        assert_eq!(
            encode_paste("hello\nworld", mode),
            b"\x1b[200~hello\nworld\x1b[201~"
        );
        assert_eq!(
            encode_paste("line1\r\nline2\r\n", mode),
            b"\x1b[200~line1\nline2\n\x1b[201~"
        );
        assert_eq!(
            encode_paste("a\x1b[200~b\x1b[201~c", mode),
            b"\x1b[200~abc\x1b[201~"
        );
        // Nested injection attempt: stripping inner `\x1b[201~` forms outer `\x1b[201~`,
        // which is also stripped by the iterative sanitizer.
        assert_eq!(
            encode_paste("x\x1b[20\x1b[201~1~y", mode),
            b"\x1b[200~xy\x1b[201~"
        );
    }
}
