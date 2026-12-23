//! GPUI 0.3 keyboard, modifier, mouse, and scroll wheel translation into Layer 0
//! [`pawsh_core::DesktopInputEvent`] values.

use gpui_kit::{
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, NavigationDirection, ScrollDelta,
};
use pawsh_core::{
    DesktopInputEvent, DesktopKeyEvent, DesktopModifiers, DesktopMouseButton,
    key_name_to_xt_scancode, key_to_x11_keysym,
};

/// Converts GPUI [`Modifiers`] (plus optional CapsLock state) into [`DesktopModifiers`].
#[inline]
#[must_use]
pub fn gpui_to_desktop_modifiers(m: Modifiers, caps_lock: bool) -> DesktopModifiers {
    let mut out = DesktopModifiers::empty();
    if m.shift {
        out |= DesktopModifiers::SHIFT;
    }
    if m.control {
        out |= DesktopModifiers::CTRL;
    }
    if m.alt {
        out |= DesktopModifiers::ALT;
    }
    if m.platform {
        out |= DesktopModifiers::SUPER;
    }
    if caps_lock {
        out |= DesktopModifiers::CAPS_LOCK;
    }
    out
}

/// Converts a GPUI [`MouseButton`] into [`DesktopMouseButton`].
#[inline]
#[must_use]
pub const fn gpui_to_desktop_mouse_button(button: MouseButton) -> DesktopMouseButton {
    match button {
        MouseButton::Left => DesktopMouseButton::Left,
        MouseButton::Middle => DesktopMouseButton::Middle,
        MouseButton::Right => DesktopMouseButton::Right,
        MouseButton::Navigate(NavigationDirection::Back) => DesktopMouseButton::Back,
        MouseButton::Navigate(NavigationDirection::Forward) => DesktopMouseButton::Forward,
    }
}

/// Translates a GPUI [`Keystroke`] + press/repeat metadata into a [`DesktopKeyEvent`].
#[must_use]
pub fn keystroke_to_desktop_key(
    keystroke: &Keystroke,
    pressed: bool,
    is_repeat: bool,
    caps_lock: bool,
) -> DesktopKeyEvent {
    let modifiers = gpui_to_desktop_modifiers(keystroke.modifiers, caps_lock);
    let scancode = key_name_to_xt_scancode(&keystroke.key);
    let keysym = key_to_x11_keysym(
        &keystroke.key,
        keystroke.key_char.as_deref(),
        keystroke.modifiers.shift,
    );
    DesktopKeyEvent {
        key: keystroke.key.clone(),
        key_char: keystroke.key_char.clone(),
        scancode,
        keysym,
        modifiers,
        pressed,
        is_repeat,
    }
}

/// Translates a GPUI [`KeyDownEvent`] into a [`DesktopInputEvent::Key`].
#[must_use]
pub fn key_down_to_desktop_input(
    event: &KeyDownEvent,
    capture_all_keys: bool,
    caps_lock: bool,
) -> Option<DesktopInputEvent> {
    // When not in capture-all-keys mode, let macOS Cmd / Windows Win shortcuts pass to Pawsh chrome
    // unless it's a bare modifier or explicitly captured.
    if event.keystroke.modifiers.platform && !capture_all_keys {
        return None;
    }
    Some(DesktopInputEvent::Key(keystroke_to_desktop_key(
        &event.keystroke,
        true,
        event.is_held,
        caps_lock,
    )))
}

/// Translates a GPUI [`KeyUpEvent`] into a [`DesktopInputEvent::Key`].
#[must_use]
pub fn key_up_to_desktop_input(
    event: &KeyUpEvent,
    capture_all_keys: bool,
    caps_lock: bool,
) -> Option<DesktopInputEvent> {
    if event.keystroke.modifiers.platform && !capture_all_keys {
        return None;
    }
    Some(DesktopInputEvent::Key(keystroke_to_desktop_key(
        &event.keystroke,
        false,
        false,
        caps_lock,
    )))
}

/// Converts GPUI [`ScrollDelta`] into normalized remote wheel steps scaled by `scroll_speed_percent`.
#[must_use]
pub fn scroll_delta_to_wheel(delta: ScrollDelta, scroll_speed_percent: u16) -> (f32, f32) {
    let scale = f32::from(scroll_speed_percent.clamp(25, 400)) / 100.0;
    match delta {
        ScrollDelta::Lines(p) => {
            let dx = if p.x.is_finite() { p.x * scale } else { 0.0 };
            let dy = if p.y.is_finite() { p.y * scale } else { 0.0 };
            (dx, dy)
        }
        ScrollDelta::Pixels(p) => {
            let px_x: f32 = p.x.into();
            let px_y: f32 = p.y.into();
            // 40 logical pixels ≈ 1 standard wheel notch
            let dx = if px_x.is_finite() {
                (px_x / 40.0) * scale
            } else {
                0.0
            };
            let dy = if px_y.is_finite() {
                (px_y / 40.0) * scale
            } else {
                0.0
            };
            (dx, dy)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, px};
    use pawsh_core::DesktopScancode;

    #[test]
    fn keystroke_maps_scancode_and_keysym() {
        let ks = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            key: "c".to_string(),
            key_char: None,
        };
        let ev = keystroke_to_desktop_key(&ks, true, false, false);
        assert_eq!(ev.scancode, Some(DesktopScancode::normal(0x2E)));
        assert_eq!(ev.keysym, Some(u32::from(b'c')));
        assert!(ev.modifiers.contains(DesktopModifiers::CTRL));
    }

    #[test]
    fn scroll_delta_scales_smoothly() {
        let (dx, dy) = scroll_delta_to_wheel(ScrollDelta::Pixels(point(px(0.0), px(80.0))), 150);
        assert_eq!(dx, 0.0);
        assert!((dy - 3.0).abs() < 0.001);
    }
}
