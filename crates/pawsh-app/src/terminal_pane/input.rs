//! Terminal keyboard translation and smooth trackpad/mouse scrollback accumulation.

use gpui::{Keystroke, ScrollDelta, TouchPhase};
use pawsh_core::{KeyCode, Modifiers, TerminalInputEvent};
use std::time::{Duration, Instant};

/// Per-pane fractional trackpad scroll accumulator converting smooth `ScrollDelta::Pixels`
/// events into crisp whole-line scrollback steps without dropping slow swipes or jumping.
#[derive(Clone, Debug, Default)]
pub struct ScrollAccumulator {
    remainder_px: f32,
    last_event: Option<Instant>,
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
                if p.y.abs() < f32::EPSILON {
                    return 0;
                }
                let scaled = (p.y * 3.0).round() as i32;
                if scaled == 0 {
                    p.y.signum() as i32
                } else {
                    scaled
                }
            }
            ScrollDelta::Pixels(p) => {
                let py: f32 = p.y.into();
                if py.abs() < f32::EPSILON {
                    return 0;
                }
                // Clear stale remainder immediately on direction reversal so scroll feels crisp.
                if (py > 0.0 && self.remainder_px < 0.0) || (py < 0.0 && self.remainder_px > 0.0) {
                    self.remainder_px = 0.0;
                }
                self.remainder_px += py;
                let step = line_height.max(12.0);
                let lines = (self.remainder_px / step).trunc() as i32;
                if lines != 0 {
                    self.remainder_px -= lines as f32 * step;
                }
                lines
            }
        }
    }
}

/// Translates a GPUI [`Keystroke`] into a [`TerminalInputEvent`] suitable for
/// `pawsh_term::TerminalEngine::encode_input`.
pub fn keystroke_to_terminal_input(keystroke: &Keystroke) -> Option<TerminalInputEvent> {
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
        return Some(TerminalInputEvent::Key {
            code,
            modifiers: mods,
        });
    }

    // Control or Alt combinations (e.g. Ctrl+C, Ctrl+D, Ctrl+Space, Alt+b, Alt+f)
    if m.control || m.alt {
        if key == "space" {
            return Some(TerminalInputEvent::Key {
                code: KeyCode::Char(' '),
                modifiers: mods,
            });
        }
        let mut chars = key.chars();
        if let (Some(ch), None) = (chars.next(), chars.next()) {
            return Some(TerminalInputEvent::Key {
                code: KeyCode::Char(ch),
                modifiers: mods,
            });
        }
        if let Some(kc) = &keystroke.key_char {
            let mut kc_chars = kc.chars();
            if let (Some(ch), None) = (kc_chars.next(), kc_chars.next()) {
                return Some(TerminalInputEvent::Key {
                    code: KeyCode::Char(ch),
                    modifiers: mods,
                });
            }
        }
        return None;
    }

    // Printable character / IME text input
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

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px};

    fn gpui_keystroke(
        key: &str,
        key_char: Option<&str>,
        ctrl: bool,
        alt: bool,
        shift: bool,
        platform: bool,
    ) -> Keystroke {
        Keystroke {
            modifiers: gpui::Modifiers {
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
            Some(TerminalInputEvent::Key {
                code: KeyCode::Tab,
                modifiers: Modifiers::SHIFT,
            })
        );
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke("c", None, true, false, false, false)),
            Some(TerminalInputEvent::Key {
                code: KeyCode::Char('c'),
                modifiers: Modifiers::CTRL,
            })
        );
        assert_eq!(
            keystroke_to_terminal_input(&gpui_keystroke("b", None, false, true, false, false)),
            Some(TerminalInputEvent::Key {
                code: KeyCode::Char('b'),
                modifiers: Modifiers::ALT,
            })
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
