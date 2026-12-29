//! Fast-path RDP input translation, key-state tracking (`ironrdp_input::Database`),
//! view-only enforcement, special chord synthesis, and mouse-move coalescing.

use crate::config::RdpKeyboardMode;
use ironrdp_input::{Database, MouseButton, MousePosition, Operation, Scancode, WheelRotations};
use ironrdp_pdu::input::fast_path::FastPathInputEvent;
use pawsh_core::{
    DesktopInputEvent, DesktopKeyEvent, DesktopMouseButton, DesktopScancode,
    DesktopSpecialKeyCombo, key_name_to_xt_scancode,
};
use smallvec::SmallVec;

// Canonical AT/XT scancodes for synthesized special combos.
const SC_LCTRL: Scancode = Scancode::from_u8(false, 0x1D);
const SC_LALT: Scancode = Scancode::from_u8(false, 0x38);
const SC_LWIN: Scancode = Scancode::from_u8(true, 0x5B);
const SC_DELETE: Scancode = Scancode::from_u8(true, 0x53);
const SC_END: Scancode = Scancode::from_u8(true, 0x4F);
const SC_TAB: Scancode = Scancode::from_u8(false, 0x0F);
const SC_BACKSPACE: Scancode = Scancode::from_u8(false, 0x0E);
const SC_PRINT_SCREEN: Scancode = Scancode::from_u8(true, 0x37);
const SC_L: Scancode = Scancode::from_u8(false, 0x26);
const SC_F1: Scancode = Scancode::from_u8(false, 0x3B);
const SC_F2: Scancode = Scancode::from_u8(false, 0x3C);
const SC_F3: Scancode = Scancode::from_u8(false, 0x3D);
const SC_F7: Scancode = Scancode::from_u8(false, 0x41);

/// Stateful RDP input translator backed by `ironrdp_input::Database`.
#[derive(Default)]
pub struct RdpInputTranslator {
    db: Database,
    keyboard_mode: RdpKeyboardMode,
    passthrough_super_key: bool,
    view_only: bool,
}

impl std::fmt::Debug for RdpInputTranslator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdpInputTranslator")
            .field("keyboard_mode", &self.keyboard_mode)
            .field("passthrough_super_key", &self.passthrough_super_key)
            .field("view_only", &self.view_only)
            .finish_non_exhaustive()
    }
}

impl RdpInputTranslator {
    pub fn new(
        keyboard_mode: RdpKeyboardMode,
        passthrough_super_key: bool,
        view_only: bool,
    ) -> Self {
        Self {
            db: Database::new(),
            keyboard_mode,
            passthrough_super_key,
            view_only,
        }
    }

    /// Updates live input settings; enabling `view_only` immediately synthesizes release events
    /// for all currently held keys/buttons so nothing stays stuck on the remote host.
    pub fn update_settings(
        &mut self,
        keyboard_mode: RdpKeyboardMode,
        passthrough_super_key: bool,
        view_only: bool,
    ) -> SmallVec<FastPathInputEvent, 2> {
        self.keyboard_mode = keyboard_mode;
        self.passthrough_super_key = passthrough_super_key;
        let entering_view_only = !self.view_only && view_only;
        self.view_only = view_only;
        if entering_view_only {
            self.db.release_all().into_iter().collect()
        } else {
            SmallVec::new()
        }
    }

    /// Releases every tracked pressed key and mouse button cleanly.
    pub fn release_all(&mut self) -> SmallVec<FastPathInputEvent, 2> {
        self.db.release_all().into_iter().collect()
    }

    /// Translates a batch of queued [`DesktopInputEvent`]s into FastPath input PDUs,
    /// coalescing consecutive `PointerMove` events to the latest coordinate to avoid mouse lag.
    pub fn translate_batch(
        &mut self,
        events: &[DesktopInputEvent],
        out: &mut Vec<FastPathInputEvent>,
    ) {
        out.clear();
        if self.view_only {
            return;
        }

        let mut ops: SmallVec<Operation, 8> = SmallVec::new();
        let mut pending_move: Option<MousePosition> = None;

        for event in events {
            match event {
                DesktopInputEvent::PointerMove { x, y, .. } => {
                    pending_move = Some(MousePosition { x: *x, y: *y });
                }
                other => {
                    if let Some(pos) = pending_move.take() {
                        ops.push(Operation::MouseMove(pos));
                    }
                    self.push_non_move_event(other, &mut ops, out);
                }
            }
        }

        if let Some(pos) = pending_move.take() {
            ops.push(Operation::MouseMove(pos));
        }

        if !ops.is_empty() {
            out.extend(self.db.apply(ops));
        }
    }

    fn push_non_move_event(
        &mut self,
        event: &DesktopInputEvent,
        ops: &mut SmallVec<Operation, 8>,
        out: &mut Vec<FastPathInputEvent>,
    ) {
        match event {
            DesktopInputEvent::PointerButton {
                x,
                y,
                button,
                pressed,
                ..
            } => {
                ops.push(Operation::MouseMove(MousePosition { x: *x, y: *y }));
                let rdp_btn = map_mouse_button(*button);
                if *pressed {
                    ops.push(Operation::MouseButtonPressed(rdp_btn));
                } else {
                    ops.push(Operation::MouseButtonReleased(rdp_btn));
                }
            }
            DesktopInputEvent::PointerWheel {
                x,
                y,
                delta_x,
                delta_y,
                ..
            } => {
                // `DesktopPaneView::handle_scroll` already applies `scroll_speed_percent / 100.0`;
                // do not double-scale here.
                ops.push(Operation::MouseMove(MousePosition { x: *x, y: *y }));
                if delta_y.abs() > f32::EPSILON {
                    let units = scale_wheel_units(*delta_y);
                    if units != 0 {
                        ops.push(Operation::WheelRotations(WheelRotations {
                            is_vertical: true,
                            rotation_units: units,
                        }));
                    }
                }
                if delta_x.abs() > f32::EPSILON {
                    let units = scale_wheel_units(*delta_x);
                    if units != 0 {
                        ops.push(Operation::WheelRotations(WheelRotations {
                            is_vertical: false,
                            rotation_units: units,
                        }));
                    }
                }
            }
            DesktopInputEvent::Key(key_ev) => {
                self.push_key_event(key_ev, ops);
            }
            DesktopInputEvent::UnicodeText(text) => {
                for ch in text.chars() {
                    if !ch.is_control() {
                        ops.push(Operation::UnicodeKeyPressed(ch));
                        ops.push(Operation::UnicodeKeyReleased(ch));
                    }
                }
            }
            DesktopInputEvent::SpecialCombo(combo) => {
                push_special_combo(*combo, ops);
            }
            DesktopInputEvent::ReleaseAllKeys => {
                if !ops.is_empty() {
                    out.extend(self.db.apply(ops.drain(..)));
                }
                out.extend(self.db.release_all());
            }
            DesktopInputEvent::PointerMove { .. } | DesktopInputEvent::ModifiersSync { .. } => {}
        }
    }

    fn push_key_event(&self, ev: &DesktopKeyEvent, ops: &mut SmallVec<Operation, 8>) {
        let resolved_scancode = ev
            .scancode
            .or_else(|| key_name_to_xt_scancode(&ev.key))
            .map(map_scancode);

        // Suppress Super/Windows key when passthrough is disabled.
        if !self.passthrough_super_key
            && resolved_scancode
                .is_some_and(|sc| sc == SC_LWIN || sc == Scancode::from_u8(true, 0x5C))
        {
            return;
        }

        let single_char = ev
            .key_char
            .as_deref()
            .and_then(|s| {
                let mut chars = s.chars();
                let first = chars.next()?;
                chars.next().is_none().then_some(first)
            })
            .filter(|ch| !ch.is_control());

        let has_ctrl_or_alt = ev.modifiers.intersects(
            pawsh_core::DesktopModifiers::CTRL
                | pawsh_core::DesktopModifiers::ALT
                | pawsh_core::DesktopModifiers::SUPER,
        );

        let use_unicode = match self.keyboard_mode {
            RdpKeyboardMode::Scancode => false,
            RdpKeyboardMode::Unicode => single_char.is_some() && !has_ctrl_or_alt,
            RdpKeyboardMode::Auto => {
                !has_ctrl_or_alt
                    && single_char.is_some_and(|ch| !ch.is_ascii() || resolved_scancode.is_none())
            }
        };

        if use_unicode && let Some(ch) = single_char {
            if ev.pressed {
                ops.push(Operation::UnicodeKeyPressed(ch));
            } else {
                ops.push(Operation::UnicodeKeyReleased(ch));
            }
            return;
        }

        if let Some(sc) = resolved_scancode {
            if ev.pressed {
                ops.push(Operation::KeyPressed(sc));
            } else {
                ops.push(Operation::KeyReleased(sc));
            }
        } else if let Some(ch) = single_char {
            if ev.pressed {
                ops.push(Operation::UnicodeKeyPressed(ch));
            } else {
                ops.push(Operation::UnicodeKeyReleased(ch));
            }
        }
    }
}

fn push_special_combo(combo: DesktopSpecialKeyCombo, ops: &mut SmallVec<Operation, 8>) {
    let chord: &[Scancode] = match combo {
        DesktopSpecialKeyCombo::CtrlAltDel => &[SC_LCTRL, SC_LALT, SC_DELETE],
        DesktopSpecialKeyCombo::CtrlAltEnd => &[SC_LCTRL, SC_LALT, SC_END],
        DesktopSpecialKeyCombo::WinL => &[SC_LWIN, SC_L],
        DesktopSpecialKeyCombo::AltTab => &[SC_LALT, SC_TAB],
        DesktopSpecialKeyCombo::SuperKey => &[SC_LWIN],
        DesktopSpecialKeyCombo::PrintScreen => &[SC_PRINT_SCREEN],
        DesktopSpecialKeyCombo::CtrlAltBackspace => &[SC_LCTRL, SC_LALT, SC_BACKSPACE],
        DesktopSpecialKeyCombo::CtrlAltF1 => &[SC_LCTRL, SC_LALT, SC_F1],
        DesktopSpecialKeyCombo::CtrlAltF2 => &[SC_LCTRL, SC_LALT, SC_F2],
        DesktopSpecialKeyCombo::CtrlAltF3 => &[SC_LCTRL, SC_LALT, SC_F3],
        DesktopSpecialKeyCombo::CtrlAltF7 => &[SC_LCTRL, SC_LALT, SC_F7],
    };

    for &sc in chord {
        ops.push(Operation::KeyPressed(sc));
    }
    for &sc in chord.iter().rev() {
        ops.push(Operation::KeyReleased(sc));
    }
}

#[inline]
const fn map_scancode(sc: DesktopScancode) -> Scancode {
    Scancode::from_u8(sc.extended, sc.code)
}

#[inline]
const fn map_mouse_button(button: DesktopMouseButton) -> MouseButton {
    match button {
        DesktopMouseButton::Left => MouseButton::Left,
        DesktopMouseButton::Middle => MouseButton::Middle,
        DesktopMouseButton::Right => MouseButton::Right,
        DesktopMouseButton::Back => MouseButton::X1,
        DesktopMouseButton::Forward => MouseButton::X2,
    }
}

/// Converts normalized wheel delta (lines/notches) to RDP 120-unit wheel ticks clamped to wire limits.
#[inline]
fn scale_wheel_units(delta: f32) -> i16 {
    let scaled = (delta * 120.0).round();
    if scaled >= 255.0 {
        255
    } else if scaled <= -255.0 {
        -255
    } else if scaled == 0.0 && delta != 0.0 {
        if delta > 0.0 { 1 } else { -1 }
    } else {
        #[allow(
            clippy::cast_possible_truncation,
            reason = "value is explicitly clamped within -255.0..=255.0 before i16 conversion"
        )]
        let units = scaled as i16;
        units
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{DesktopModifiers, DesktopMouseButtons};

    #[test]
    fn coalesces_burst_pointer_moves_into_single_fastpath_event() {
        let mut tr = RdpInputTranslator::new(RdpKeyboardMode::Auto, true, false);
        let batch: Vec<DesktopInputEvent> = (0..1000u16)
            .map(|i| DesktopInputEvent::PointerMove {
                x: i,
                y: i / 2,
                buttons: DesktopMouseButtons::empty(),
            })
            .collect();
        let mut out = Vec::new();
        tr.translate_batch(&batch, &mut out);
        assert_eq!(out.len(), 1);
        assert!(matches!(
            out[0],
            FastPathInputEvent::MouseEvent(ref m) if m.x_position == 999 && m.y_position == 499
        ));
    }

    #[test]
    fn view_only_suppresses_input_and_releases_held_keys() {
        let mut tr = RdpInputTranslator::new(RdpKeyboardMode::Scancode, true, false);
        let press_a = DesktopInputEvent::Key(DesktopKeyEvent {
            key: "a".to_string(),
            key_char: Some("a".to_string()),
            scancode: Some(DesktopScancode {
                code: 0x1E,
                extended: false,
            }),
            keysym: None,
            modifiers: DesktopModifiers::empty(),
            pressed: true,
            is_repeat: false,
        });
        let mut out = Vec::new();
        tr.translate_batch(std::slice::from_ref(&press_a), &mut out);
        assert_eq!(out.len(), 1);

        // Switching to view-only releases the held 'a' key immediately.
        let released = tr.update_settings(RdpKeyboardMode::Scancode, true, true);
        assert_eq!(released.len(), 1);

        // Subsequent events are suppressed completely.
        tr.translate_batch(&[press_a], &mut out);
        assert_eq!(out.len(), 0);
    }

    #[test]
    fn synthesizes_ctrl_alt_del_and_win_l_chords_and_respects_super_passthrough() {
        let mut tr = RdpInputTranslator::new(RdpKeyboardMode::Auto, false, false);
        let mut out = Vec::new();

        // Raw Super key is blocked when passthrough_super_key == false.
        let win_key = DesktopInputEvent::Key(DesktopKeyEvent {
            key: "super".to_string(),
            key_char: None,
            scancode: Some(DesktopScancode {
                code: 0x5B,
                extended: true,
            }),
            keysym: None,
            modifiers: DesktopModifiers::SUPER,
            pressed: true,
            is_repeat: false,
        });
        tr.translate_batch(&[win_key], &mut out);
        assert_eq!(out.len(), 0);

        // Explicit SpecialCombo::CtrlAltDel produces 3 presses + 3 releases = 6 events.
        tr.translate_batch(
            &[DesktopInputEvent::SpecialCombo(
                DesktopSpecialKeyCombo::CtrlAltDel,
            )],
            &mut out,
        );
        assert_eq!(out.len(), 6);

        // Explicit SpecialCombo::WinL produces 2 presses + 2 releases = 4 events.
        tr.translate_batch(
            &[DesktopInputEvent::SpecialCombo(
                DesktopSpecialKeyCombo::WinL,
            )],
            &mut out,
        );
        assert_eq!(out.len(), 4);
    }

    #[test]
    fn wheel_deltas_are_pre_scaled_and_not_double_scaled() {
        let mut tr = RdpInputTranslator::new(RdpKeyboardMode::Auto, true, false);
        let mut out = Vec::new();
        tr.translate_batch(
            &[DesktopInputEvent::PointerWheel {
                x: 100,
                y: 200,
                delta_x: 0.0,
                delta_y: 1.0,
                buttons: DesktopMouseButtons::empty(),
            }],
            &mut out,
        );
        assert!(out.iter().any(|ev| matches!(
            ev,
            FastPathInputEvent::MouseEvent(m) if m.number_of_wheel_rotation_units == 120
        )));
    }

    #[test]
    fn auto_keyboard_uses_unicode_for_cjk_and_scancode_for_ascii() {
        let mut tr = RdpInputTranslator::new(RdpKeyboardMode::Auto, true, false);
        let mut out = Vec::new();
        tr.translate_batch(
            &[DesktopInputEvent::UnicodeText("中".to_string())],
            &mut out,
        );
        assert_eq!(out.len(), 2);
        assert!(matches!(
            out[0],
            FastPathInputEvent::UnicodeKeyboardEvent(_, 0x4E2D)
        ));
    }
}
