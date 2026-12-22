//! Terminal keyboard translation (Kitty Keyboard Protocol `CSI u`, xterm `modifyOtherKeys`,
//! and legacy VT/xterm fallback) plus smooth trackpad/mouse scrollback accumulation.

use gpui_kit::{KeyDownEvent, KeyUpEvent, Keystroke, ScrollDelta, TouchPhase};
use pawsh_core::{KeyCode, KeyEventKind, Modifiers, TerminalInputEvent, TerminalKeyEvent};
use std::time::{Duration, Instant};

/// Per-pane fractional trackpad scroll accumulator converting smooth `ScrollDelta::Pixels`
/// events into crisp whole-line scrollback steps without dropping slow swipes or jumping.
#[derive(Clone, Debug, Default)]
pub struct ScrollAccumulator {
    remainder_px: f32,
    last_event: Option<Instant>,
}

#[inline]
fn scroll_lines_to_i32(v: f32) -> i32 {
    if !v.is_finite() {
        return 0;
    }
    let clamped = f64::from(v).clamp(f64::from(i32::MIN), f64::from(i32::MAX));
    #[expect(
        clippy::cast_possible_truncation,
        reason = "scroll delta is finite and clamped strictly within i32 range via exact f64 bounds"
    )]
    {
        clamped as i32
    }
}

impl ScrollAccumulator {
    pub fn consume(
        &mut self,
        delta: ScrollDelta,
        phase: TouchPhase,
        line_height: f32,
        now: Instant,
    ) -> i32 {
        let idle_reset = self
            .last_event
            .is_some_and(|prev| now.saturating_duration_since(prev) > Duration::from_millis(250));
        if matches!(phase, TouchPhase::Started) || idle_reset {
            self.remainder_px = 0.0;
        }
        self.last_event = Some(now);

        match delta {
            ScrollDelta::Lines(p) => {
                self.remainder_px = 0.0;
                if !p.y.is_finite() || p.y.abs() < f32::EPSILON {
                    return 0;
                }
                let scaled = scroll_lines_to_i32((p.y * 3.0).round());
                if scaled == 0 {
                    if p.y.is_sign_positive() { 1 } else { -1 }
                } else {
                    scaled
                }
            }
            ScrollDelta::Pixels(p) => {
                let py: f32 = p.y.into();
                if !py.is_finite() || py.abs() < f32::EPSILON {
                    return 0;
                }
                // Clear stale remainder immediately on direction reversal so scroll feels crisp.
                if (py > 0.0 && self.remainder_px < 0.0) || (py < 0.0 && self.remainder_px > 0.0) {
                    self.remainder_px = 0.0;
                }
                self.remainder_px += py;
                let step = line_height.max(12.0);
                let lines = scroll_lines_to_i32((self.remainder_px / step).trunc());
                if lines != 0 {
                    self.remainder_px -= lines as f32 * step;
                }
                lines
            }
        }
    }
}

/// Infers the unshifted US-QWERTY base key for common shifted ASCII punctuation when GPUI
/// reports the shifted symbol directly in `keystroke.key`.
#[inline]
const fn unshifted_us_qwerty_base(shifted: char) -> Option<char> {
    match shifted {
        '!' => Some('1'),
        '@' => Some('2'),
        '#' => Some('3'),
        '$' => Some('4'),
        '%' => Some('5'),
        '^' => Some('6'),
        '&' => Some('7'),
        '*' => Some('8'),
        '(' => Some('9'),
        ')' => Some('0'),
        '_' => Some('-'),
        '+' => Some('='),
        '{' => Some('['),
        '}' => Some(']'),
        '|' => Some('\\'),
        ':' => Some(';'),
        '"' => Some('\''),
        '<' => Some(','),
        '>' => Some('.'),
        '?' => Some('/'),
        '~' => Some('`'),
        _ => None,
    }
}

/// Converts a GPUI [`Keystroke`] and key lifecycle [`KeyEventKind`] into a rich
/// [`TerminalKeyEvent`] suitable for Kitty Keyboard Protocol (`CSI u`) and xterm `modifyOtherKeys`.
///
/// Returns `None` for OS platform shortcuts (`Cmd`/`Win`/`Super`) and unrecognized keys.
pub fn keystroke_to_terminal_key_event(
    keystroke: &Keystroke,
    kind: KeyEventKind,
) -> Option<TerminalKeyEvent> {
    let m = &keystroke.modifiers;

    // Never forward macOS Cmd / Windows Win / Linux Super shortcuts into the terminal PTY.
    if m.platform {
        return None;
    }

    let mut mods = Modifiers::empty();
    if m.shift {
        mods |= Modifiers::SHIFT;
    }
    if m.control {
        mods |= Modifiers::CTRL;
    }
    if m.alt {
        mods |= Modifiers::ALT;
    }

    let key = keystroke.key.as_str();
    let special = match key {
        "enter" => Some(KeyCode::Enter),
        "backspace" => Some(KeyCode::Backspace),
        "tab" => Some(KeyCode::Tab),
        "escape" => Some(KeyCode::Escape),
        "up" => Some(KeyCode::Up),
        "down" => Some(KeyCode::Down),
        "left" => Some(KeyCode::Left),
        "right" => Some(KeyCode::Right),
        "home" => Some(KeyCode::Home),
        "end" => Some(KeyCode::End),
        "pageup" => Some(KeyCode::PageUp),
        "pagedown" => Some(KeyCode::PageDown),
        "insert" => Some(KeyCode::Insert),
        "delete" => Some(KeyCode::Delete),
        "f1" => Some(KeyCode::F(1)),
        "f2" => Some(KeyCode::F(2)),
        "f3" => Some(KeyCode::F(3)),
        "f4" => Some(KeyCode::F(4)),
        "f5" => Some(KeyCode::F(5)),
        "f6" => Some(KeyCode::F(6)),
        "f7" => Some(KeyCode::F(7)),
        "f8" => Some(KeyCode::F(8)),
        "f9" => Some(KeyCode::F(9)),
        "f10" => Some(KeyCode::F(10)),
        "f11" => Some(KeyCode::F(11)),
        "f12" => Some(KeyCode::F(12)),
        _ => None,
    };

    if let Some(code) = special {
        return Some(TerminalKeyEvent::press(code, mods).with_kind(kind));
    }

    let printable_text = keystroke
        .key_char
        .as_deref()
        .filter(|t| !t.is_empty() && !t.chars().any(char::is_control));

    if key == "space" {
        let mut ev = TerminalKeyEvent::press(KeyCode::Char(' '), mods).with_kind(kind);
        if kind != KeyEventKind::Release && !m.control && !m.alt {
            ev = ev.with_text(" ");
        }
        return Some(ev);
    }

    let key_single_char = {
        let mut chars = key.chars();
        match (chars.next(), chars.next()) {
            (Some(ch), None) => Some(ch),
            _ => None,
        }
    };
    let char_from_key_char = printable_text.and_then(|t| {
        let mut chars = t.chars();
        match (chars.next(), chars.next()) {
            (Some(ch), None) => Some(ch),
            _ => None,
        }
    });

    let raw_ch = key_single_char.or(char_from_key_char)?;
    let (base_char, shifted_key) = if m.shift {
        if raw_ch.is_ascii_uppercase() {
            (raw_ch.to_ascii_lowercase(), Some(raw_ch))
        } else if raw_ch.is_ascii_lowercase() {
            (raw_ch, Some(raw_ch.to_ascii_uppercase()))
        } else if let Some(unshifted) = unshifted_us_qwerty_base(raw_ch) {
            (unshifted, Some(raw_ch))
        } else if let Some(kc) = char_from_key_char
            && kc != raw_ch
        {
            (raw_ch, Some(kc))
        } else {
            (raw_ch, None)
        }
    } else {
        (raw_ch, None)
    };

    let mut ev = TerminalKeyEvent::press(KeyCode::Char(base_char), mods).with_kind(kind);
    if let Some(sc) = shifted_key {
        ev = ev.with_shifted_key(sc);
    }
    if kind != KeyEventKind::Release && !m.control && !m.alt {
        if let Some(text) = printable_text {
            ev = ev.with_text(text);
        } else {
            let emitted = if m.shift {
                shifted_key.unwrap_or(base_char)
            } else {
                base_char
            };
            ev = ev.with_text(emitted.to_string());
        }
    }
    Some(ev)
}

/// Translates a GPUI [`KeyDownEvent`] (including key-repeat `is_held`) into a protocol-aware
/// [`TerminalInputEvent::KeyEvent`].
pub fn key_down_to_terminal_input(event: &KeyDownEvent) -> Option<TerminalInputEvent> {
    let kind = if event.is_held {
        KeyEventKind::Repeat
    } else {
        KeyEventKind::Press
    };
    keystroke_to_terminal_key_event(&event.keystroke, kind).map(TerminalInputEvent::KeyEvent)
}

/// Translates a GPUI [`KeyUpEvent`] into a [`TerminalInputEvent::KeyEvent`] with
/// [`KeyEventKind::Release`] (emitted to PTY only when Kitty `REPORT_EVENT_TYPES` is active).
pub fn key_up_to_terminal_input(event: &KeyUpEvent) -> Option<TerminalInputEvent> {
    keystroke_to_terminal_key_event(&event.keystroke, KeyEventKind::Release)
        .map(TerminalInputEvent::KeyEvent)
}

/// Translates a GPUI [`Keystroke`] into a [`TerminalInputEvent`] suitable for
/// `SessionWorkerHandle::encode_input` (supporting Kitty Keyboard Protocol, xterm
/// `modifyOtherKeys`, and legacy VT/xterm fallback while preserving unmodified key classification).
pub fn keystroke_to_terminal_input(keystroke: &Keystroke) -> Option<TerminalInputEvent> {
    let m = &keystroke.modifiers;

    // Never forward macOS Cmd / Windows Win / Linux Super shortcuts into the terminal PTY.
    if m.platform {
        return None;
    }

    // Printable character / IME text input with no Ctrl/Alt modifiers keeps `TerminalInputEvent::Text`
    // (which `encode_input_with_protocols` also upgrades to Kitty CSI u under `REPORT_ALL_KEYS_AS_ESC`).
    if !m.control && !m.alt {
        let key = keystroke.key.as_str();
        let is_special = matches!(
            key,
            "enter"
                | "backspace"
                | "tab"
                | "escape"
                | "up"
                | "down"
                | "left"
                | "right"
                | "home"
                | "end"
                | "pageup"
                | "pagedown"
                | "insert"
                | "delete"
                | "f1"
                | "f2"
                | "f3"
                | "f4"
                | "f5"
                | "f6"
                | "f7"
                | "f8"
                | "f9"
                | "f10"
                | "f11"
                | "f12"
        );
        if !is_special {
            if let Some(text) = &keystroke.key_char
                && !text.is_empty()
            {
                return Some(TerminalInputEvent::Text(text.clone()));
            }
            if key == "space" {
                return Some(TerminalInputEvent::Text(" ".to_string()));
            }
            let mut chars = key.chars();
            if let (Some(ch), None) = (chars.next(), chars.next()) {
                return Some(TerminalInputEvent::Text(ch.to_string()));
            }
        }
    }

    let key_ev = keystroke_to_terminal_key_event(keystroke, KeyEventKind::Press)?;

    // Keep unmodified functional keys as `TerminalInputEvent::Key` so `workbench/input.rs`
    // (`classify_terminal_input`) retains exact Submit/Delete/Navigation telemetry while
    // `worker.encode_input` still encodes them through `encode_key_event`.
    if key_ev.modifiers.is_empty() && !matches!(key_ev.code, KeyCode::Char(_)) {
        return Some(TerminalInputEvent::Key {
            code: key_ev.code,
            modifiers: key_ev.modifiers,
        });
    }

    Some(TerminalInputEvent::KeyEvent(key_ev))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, px};

    fn gpui_keystroke(
        key: &str,
        key_char: Option<&str>,
        ctrl: bool,
        alt: bool,
        shift: bool,
        platform: bool,
    ) -> Keystroke {
        Keystroke {
            modifiers: gpui_kit::Modifiers {
                control: ctrl,
                alt,
                shift,
                platform,
                function: false,
            },
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
        }
    }

    #[test]
    fn keystroke_translation_handles_text_special_ctrl_alt_and_ignores_platform() {
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke(
                "a",
                Some("a"),
                false,
                false,
                false,
                false
            )),
            Some(TerminalInputEvent::Text("a".into()))
        );
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke("tab", None, false, false, true, false)),
            Some(TerminalInputEvent::KeyEvent(TerminalKeyEvent::press(
                KeyCode::Tab,
                Modifiers::SHIFT,
            )))
        );
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke("c", None, true, false, false, false)),
            Some(TerminalInputEvent::KeyEvent(TerminalKeyEvent::press(
                KeyCode::Char('c'),
                Modifiers::CTRL,
            )))
        );
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke("b", None, false, true, false, false)),
            Some(TerminalInputEvent::KeyEvent(TerminalKeyEvent::press(
                KeyCode::Char('b'),
                Modifiers::ALT,
            )))
        );
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke("f5", None, false, false, false, false)),
            Some(TerminalInputEvent::Key {
                code: KeyCode::F(5),
                modifiers: Modifiers::empty(),
            })
        );
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke("k", None, false, false, false, true)),
            None
        );
    }

    #[test]
    fn kitty_keyboard_and_modify_other_keys_mapping_covers_shift_enter_ctrl_i_m_shift_and_lifecycle()
     {
        use pawsh_core::TerminalSize;
        use pawsh_term::TerminalEngine;

        let mut engine = TerminalEngine::new(TerminalSize::new(80, 24), 100);

        // 1. Kitty Keyboard Protocol: DISAMBIGUATE_ESC_CODES | REPORT_EVENT_TYPES | REPORT_ALTERNATE_KEYS
        engine.process_bytes(b"\x1b[>7u");

        // Shift+Enter -> CSI 13;2u
        let shift_enter =
            keystroke_to_terminal_input(&gpui_keystroke("enter", None, false, false, true, false))
                .expect("shift+enter");
        assert_eq!(engine.encode_input(&shift_enter), b"\x1b[13;2u");

        // Ctrl+I vs Tab
        let ctrl_i =
            keystroke_to_terminal_input(&gpui_keystroke("i", None, true, false, false, false))
                .expect("ctrl+i");
        let plain_tab =
            keystroke_to_terminal_input(&gpui_keystroke("tab", None, false, false, false, false))
                .expect("tab");
        assert_eq!(engine.encode_input(&ctrl_i), b"\x1b[105;5u");
        assert_eq!(engine.encode_input(&plain_tab), b"\t");

        // Ctrl+M vs Enter
        let ctrl_m =
            keystroke_to_terminal_input(&gpui_keystroke("m", None, true, false, false, false))
                .expect("ctrl+m");
        let plain_enter =
            keystroke_to_terminal_input(&gpui_keystroke("enter", None, false, false, false, false))
                .expect("enter");
        assert_eq!(engine.encode_input(&ctrl_m), b"\x1b[109;5u");
        assert_eq!(engine.encode_input(&plain_enter), b"\r");

        // Ctrl+Shift+K with REPORT_ALTERNATE_KEYS -> CSI 107:75;6u
        let ctrl_shift_k =
            keystroke_to_terminal_input(&gpui_keystroke("k", None, true, false, true, false))
                .expect("ctrl+shift+k");
        assert_eq!(engine.encode_input(&ctrl_shift_k), b"\x1b[107:75;6u");

        // Key Repeat (:2) & Key Release (:3)
        let held_down = KeyDownEvent {
            keystroke: gpui_keystroke("enter", None, false, false, true, false),
            is_held: true,
            prefer_character_input: false,
        };
        let repeat_ev = key_down_to_terminal_input(&held_down).expect("repeat");
        assert_eq!(engine.encode_input(&repeat_ev), b"\x1b[13;2:2u");

        let key_up = KeyUpEvent {
            keystroke: gpui_keystroke("enter", None, false, false, true, false),
        };
        let release_ev = key_up_to_terminal_input(&key_up).expect("release");
        assert_eq!(engine.encode_input(&release_ev), b"\x1b[13;2:3u");

        // 2. Pop Kitty stack and enable xterm modifyOtherKeys mode 2 -> Shift+Enter = CSI 27;2;13~
        engine.process_bytes(b"\x1b[<u\x1b[>4;2m");
        assert_eq!(engine.encode_input(&shift_enter), b"\x1b[27;2;13~");
        // Release events are suppressed when Kitty REPORT_EVENT_TYPES is off.
        assert_eq!(engine.encode_input(&release_ev), [] as [u8; 0]);
    }

    #[test]
    fn scroll_accumulator_smoothly_accumulates_subline_trackpad_pixels() {
        let mut acc = ScrollAccumulator::default();
        let t0 = Instant::now();
        let lh = 18.0;

        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(5.0))),
                TouchPhase::Moved,
                lh,
                t0
            ),
            0
        );
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(5.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(16),
            ),
            0
        );
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(5.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(32),
            ),
            0
        );
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(5.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(48),
            ),
            1
        );
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(36.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(64),
            ),
            2
        );
    }

    #[test]
    fn scroll_accumulator_resets_on_direction_flip_and_touch_start() {
        let mut acc = ScrollAccumulator::default();
        let t0 = Instant::now();
        let lh = 18.0;

        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(14.0))),
                TouchPhase::Moved,
                lh,
                t0
            ),
            0
        );
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(-18.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(16),
            ),
            -1
        );
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(12.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(32),
            ),
            0
        );
        assert_eq!(
            acc.consume(
                ScrollDelta::Pixels(point(px(0.0), px(10.0))),
                TouchPhase::Started,
                lh,
                t0 + Duration::from_millis(48),
            ),
            0
        );
    }

    #[test]
    fn scroll_accumulator_handles_discrete_line_notches() {
        let mut acc = ScrollAccumulator::default();
        let t0 = Instant::now();
        assert_eq!(
            acc.consume(
                ScrollDelta::Lines(point(0.0, 1.0)),
                TouchPhase::Moved,
                18.0,
                t0
            ),
            3
        );
        assert_eq!(
            acc.consume(
                ScrollDelta::Lines(point(0.0, -1.0)),
                TouchPhase::Moved,
                18.0,
                t0
            ),
            -3
        );
        assert_eq!(
            acc.consume(
                ScrollDelta::Lines(point(0.0, 0.1)),
                TouchPhase::Moved,
                18.0,
                t0
            ),
            1
        );
        assert_eq!(
            acc.consume(
                ScrollDelta::Lines(point(0.0, 0.0)),
                TouchPhase::Moved,
                18.0,
                t0
            ),
            0
        );
    }
}
