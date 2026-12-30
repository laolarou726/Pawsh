//! Terminal keyboard translation (Kitty Keyboard Protocol `CSI u`, xterm `modifyOtherKeys`,
//! and legacy VT/xterm fallback) plus smooth trackpad/mouse scrollback accumulation.

use gpui_kit::{KeyDownEvent, KeyUpEvent, Keystroke, ScrollDelta, TouchPhase};
use pawsh_config::OptionAsAlt;
use pawsh_core::{KeyCode, KeyEventKind, Modifiers, TerminalInputEvent, TerminalKeyEvent};
use std::time::{Duration, Instant};

/// Physical macOS `Option` (`⌥`) key side inferred from AppKit's device-dependent
/// `NSEvent.modifierFlags` (`NX_DEVICELALTKEYMASK` / `NX_DEVICERALTKEYMASK`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OptionKeySide {
    /// Physical left/right side could not be determined (non-macOS platforms, headless unit
    /// tests, or synthetic macOS events carrying only device-independent `NSEventModifierFlagOption`).
    #[default]
    Unknown,
    /// Left Option (`NX_DEVICELALTKEYMASK = 0x0000_0020`).
    Left,
    /// Right Option (`NX_DEVICERALTKEYMASK = 0x0000_0040`).
    Right,
    /// Both Left and Right Option keys held simultaneously.
    Both,
}

impl OptionKeySide {
    /// Device-dependent macOS IOKit modifier bit for Left Option (`NX_DEVICELALTKEYMASK`).
    pub const MACOS_LEFT_OPTION_MASK: usize = 0x0000_0020;
    /// Device-dependent macOS IOKit modifier bit for Right Option (`NX_DEVICERALTKEYMASK`).
    pub const MACOS_RIGHT_OPTION_MASK: usize = 0x0000_0040;
    /// Device-independent AppKit modifier bit for Option (`NSEventModifierFlagOption`).
    pub const MACOS_OPTION_MASK: usize = 1 << 19;

    /// Extracts [`OptionKeySide`] from a raw macOS `NSEvent.modifierFlags` bitmask.
    #[inline]
    #[must_use]
    pub const fn from_macos_modifier_flags(flags: usize) -> Self {
        if (flags & Self::MACOS_OPTION_MASK) == 0 {
            return Self::Unknown;
        }
        let left = (flags & Self::MACOS_LEFT_OPTION_MASK) != 0;
        let right = (flags & Self::MACOS_RIGHT_OPTION_MASK) != 0;
        match (left, right) {
            (true, true) => Self::Both,
            (true, false) => Self::Left,
            (false, true) => Self::Right,
            (false, false) => Self::Unknown,
        }
    }
}

/// Queries the physical macOS Option key side from the live AppKit `[NSApp currentEvent]`
/// currently being dispatched synchronously on the main thread.
///
/// GPUI 0.3.0 (`gpui::Modifiers` / `gpui::Keystroke`) exposes only a single device-independent
/// `alt: bool` flag (`NSEventModifierFlags::Option`). Because `gpui_platform_macos` dispatches
/// `KeyDown` and `KeyUp` synchronously inside AppKit's `-[GPUIView keyDown:]`, `keyUp:`, and
/// `performKeyEquivalent:`, reading `[NSApp currentEvent].modifierFlags` recovers Apple IOKit's
/// `NX_DEVICELALTKEYMASK` (`0x20`) and `NX_DEVICERALTKEYMASK` (`0x40`) bits with zero
/// Accessibility or Input Monitoring permissions.
///
/// Returns [`OptionKeySide::Unknown`] safely when called off the main thread, in headless tests
/// where `NSApp` is uninitialized (`null`), on non-macOS targets, or for synthetic events that
/// omit device-dependent flags.
#[must_use]
pub fn detect_current_macos_option_side() -> OptionKeySide {
    #[cfg(target_os = "macos")]
    {
        macos_option_side::current_event_option_side()
    }
    #[cfg(not(target_os = "macos"))]
    {
        OptionKeySide::Unknown
    }
}

#[cfg(target_os = "macos")]
mod macos_option_side {
    use super::OptionKeySide;
    use std::ffi::{c_char, c_void};

    type ObjcId = *mut c_void;
    type ObjcSel = *mut c_void;

    // AppKit `NSEventType`: KeyDown = 10, KeyUp = 11, FlagsChanged = 12.
    const NS_EVENT_TYPE_KEY_DOWN: usize = 10;
    const NS_EVENT_TYPE_KEY_UP: usize = 11;
    const NS_EVENT_TYPE_FLAGS_CHANGED: usize = 12;

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        static NSApp: ObjcId;
    }

    #[link(name = "objc")]
    unsafe extern "C" {
        fn sel_registerName(name: *const c_char) -> ObjcSel;
        fn objc_msgSend();
    }

    /// # Safety
    /// Must be called on the AppKit main thread with a live Objective-C object `obj` and a
    /// registered selector `sel` whose return type is `id`.
    unsafe fn msg_send_id(obj: ObjcId, sel: ObjcSel) -> ObjcId {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: Exact non-variadic `extern "C"` ABI signature for `(id, SEL) -> id`.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel) -> ObjcId,
            >(raw)
        };
        // SAFETY: Caller supplies a live Objective-C object on the AppKit main thread and a valid
        // selector returning an object pointer.
        unsafe { func(obj, sel) }
    }

    /// # Safety
    /// Must be called on the AppKit main thread with a live Objective-C object `obj` and a
    /// registered selector `sel` whose return type is `NSUInteger`.
    unsafe fn msg_send_usize(obj: ObjcId, sel: ObjcSel) -> usize {
        let raw: unsafe extern "C" fn() = objc_msgSend;
        // SAFETY: Exact non-variadic `extern "C"` ABI signature for `(id, SEL) -> NSUInteger`.
        let func = unsafe {
            std::mem::transmute::<
                unsafe extern "C" fn(),
                unsafe extern "C" fn(ObjcId, ObjcSel) -> usize,
            >(raw)
        };
        // SAFETY: Caller supplies a live Objective-C object on the AppKit main thread and a valid
        // selector returning `NSUInteger`.
        unsafe { func(obj, sel) }
    }

    pub(super) fn current_event_option_side() -> OptionKeySide {
        // SAFETY: `pthread_main_np` is thread-safe and returns 1 only on the macOS main thread.
        let is_main_thread = unsafe { libc::pthread_main_np() == 1 };
        if !is_main_thread {
            return OptionKeySide::Unknown;
        }
        // SAFETY: Reading the AppKit `NSApp` global pointer does not initialize AppKit; it is
        // null in headless tests and CLI subcommands.
        let app = unsafe { NSApp };
        if app.is_null() {
            return OptionKeySide::Unknown;
        }
        // SAFETY: `app` is the live `NSApplication` singleton on the AppKit main thread. We verify
        // `currentEvent` is non-null and a keyboard/flags event before reading `modifierFlags`.
        unsafe {
            let current_event = msg_send_id(app, sel_registerName(c"currentEvent".as_ptr()));
            if current_event.is_null() {
                return OptionKeySide::Unknown;
            }
            let event_type = msg_send_usize(current_event, sel_registerName(c"type".as_ptr()));
            if !matches!(
                event_type,
                NS_EVENT_TYPE_KEY_DOWN | NS_EVENT_TYPE_KEY_UP | NS_EVENT_TYPE_FLAGS_CHANGED
            ) {
                return OptionKeySide::Unknown;
            }
            let flags = msg_send_usize(current_event, sel_registerName(c"modifierFlags".as_ptr()));
            OptionKeySide::from_macos_modifier_flags(flags)
        }
    }
}

/// Platform-aware keyboard translation policy passed into terminal input encoders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyInputPolicy {
    /// Whether `Alt` represents macOS `Option` (controlled by [`Self::option_as_alt`]).
    /// On Windows and Linux (`is_macos = false`), `Alt` always acts as Meta/Alt while AltGr
    /// character composition arrives via `KeyDownEvent::prefer_character_input`.
    pub is_macos: bool,
    /// Configured `terminal.option_as_alt` mode (`none`, `left`, `right`, `both`).
    pub option_as_alt: OptionAsAlt,
    /// Physical macOS Option key side detected for the current event.
    pub option_side: OptionKeySide,
}

impl KeyInputPolicy {
    /// Builds the live translation policy for the current OS, probing AppKit's current `NSEvent`
    /// only when running on macOS with `alt_pressed == true` and `Left` or `Right` mode active.
    #[inline]
    #[must_use]
    pub fn for_keystroke_on_current_platform(
        option_as_alt: OptionAsAlt,
        alt_pressed: bool,
    ) -> Self {
        #[cfg(target_os = "macos")]
        {
            let option_side =
                if alt_pressed && matches!(option_as_alt, OptionAsAlt::Left | OptionAsAlt::Right) {
                    detect_current_macos_option_side()
                } else {
                    OptionKeySide::Unknown
                };
            Self {
                is_macos: true,
                option_as_alt,
                option_side,
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = alt_pressed;
            Self {
                is_macos: false,
                option_as_alt,
                option_side: OptionKeySide::Unknown,
            }
        }
    }

    /// Explicit macOS policy for deterministic cross-platform tests.
    #[inline]
    #[must_use]
    pub const fn macos(option_as_alt: OptionAsAlt, option_side: OptionKeySide) -> Self {
        Self {
            is_macos: true,
            option_as_alt,
            option_side,
        }
    }

    /// Non-macOS policy where `Alt` always encodes as Meta/Alt.
    #[inline]
    #[must_use]
    pub const fn non_macos() -> Self {
        Self {
            is_macos: false,
            option_as_alt: OptionAsAlt::None,
            option_side: OptionKeySide::Unknown,
        }
    }

    /// Returns `true` when the `alt` modifier on a character keystroke should be encoded as a
    /// terminal Meta/Alt escape modifier rather than macOS Option character composition.
    #[inline]
    #[must_use]
    pub const fn treats_alt_as_meta(self) -> bool {
        if !self.is_macos {
            return true;
        }
        match self.option_as_alt {
            OptionAsAlt::None => false,
            OptionAsAlt::Both => true,
            OptionAsAlt::Left => {
                matches!(self.option_side, OptionKeySide::Left | OptionKeySide::Both)
            }
            OptionAsAlt::Right => {
                matches!(self.option_side, OptionKeySide::Right | OptionKeySide::Both)
            }
        }
    }
}

/// Maximum mouse-reporting wheel packets emitted from a single `ScrollEvent` (prevents flooding
/// `ncurses` / TUI input FIFOs like `htop`'s 32-byte queue during high-velocity flicks).
pub const MAX_MOUSE_WHEEL_STEPS_PER_EVENT: i32 = 5;

/// Maximum alternate-scroll arrow-key repeats emitted from a single `ScrollEvent`.
pub const MAX_ALT_SCROLL_STEPS_PER_EVENT: i32 = 6;

/// Idle gap after which accumulated sub-line pixel scroll remainder resets for primary scrollback.
const SCROLLBACK_IDLE_RESET: Duration = Duration::from_millis(250);

/// Idle gap after which accumulated sub-line pixel scroll remainder resets for mouse/alt-screen
/// app scrolling (longer so deliberate small trackpad/smooth-wheel nudges accumulate cleanly).
const APP_SCROLL_IDLE_RESET: Duration = Duration::from_millis(600);

/// Minimum sub-line trackpad displacement (logical pixels) that flushes as a single wheel step
/// on `TouchPhase::Ended` when no full line step was emitted during the gesture.
const APP_SCROLL_GESTURE_END_MIN_PX: f32 = 4.0;

/// Per-pane fractional trackpad/wheel scroll accumulator converting smooth `ScrollDelta::Pixels`
/// and discrete `ScrollDelta::Lines` events into crisp scrollback lines, alternate-scroll cursor
/// steps, or mouse-reporting wheel notches without dropping slow swipes or over-amplifying ticks.
#[derive(Clone, Debug, Default)]
pub struct ScrollAccumulator {
    remainder_px: f32,
    last_event: Option<Instant>,
    emitted_in_gesture: bool,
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
    /// Clears any retained fractional pixel remainder and gesture state.
    pub fn reset(&mut self) {
        self.remainder_px = 0.0;
        self.emitted_in_gesture = false;
    }

    pub fn consume(
        &mut self,
        delta: ScrollDelta,
        phase: TouchPhase,
        line_height: f32,
        now: Instant,
    ) -> i32 {
        let idle_reset = self
            .last_event
            .is_some_and(|prev| now.saturating_duration_since(prev) > SCROLLBACK_IDLE_RESET);
        if matches!(phase, TouchPhase::Started) || idle_reset {
            self.remainder_px = 0.0;
            self.emitted_in_gesture = false;
        }
        self.last_event = Some(now);

        match delta {
            ScrollDelta::Lines(p) => {
                self.remainder_px = 0.0;
                self.emitted_in_gesture = false;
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

    /// Converts a wheel/trackpad scroll event into bounded discrete wheel notches for terminal
    /// applications with mouse tracking enabled (`?1000h`/`?1002h`/`?1003h`, e.g. `htop`, `vim`,
    /// `tmux`), where the application itself applies its own per-notch scroll stride.
    ///
    /// - Windows, Wayland, and X11 already scale `ScrollDelta::Lines` by `wheel_scroll_lines`
    ///   (default `3.0`), so `±3.0` maps to `±1` notch instead of `±9 -> ±6`.
    /// - macOS non-precise mice emit small `±0.1..±1.0` deltas, which map to `±1` notch.
    /// - `ScrollDelta::Pixels` accumulates across gentle nudges and flushes short trackpad flicks
    ///   (`>= 4px`) on `TouchPhase::Ended` so light scrolls always respond.
    pub fn consume_mouse_wheel_notches(
        &mut self,
        delta: ScrollDelta,
        phase: TouchPhase,
        line_height: f32,
        now: Instant,
    ) -> i32 {
        match delta {
            ScrollDelta::Lines(p) => {
                self.remainder_px = 0.0;
                self.emitted_in_gesture = false;
                self.last_event = Some(now);
                if !p.y.is_finite() || p.y.abs() < f32::EPSILON {
                    return 0;
                }
                let notches = scroll_lines_to_i32((p.y / 3.0).round());
                let signed = if notches == 0 {
                    if p.y.is_sign_positive() { 1 } else { -1 }
                } else {
                    notches
                };
                signed.clamp(
                    -MAX_MOUSE_WHEEL_STEPS_PER_EVENT,
                    MAX_MOUSE_WHEEL_STEPS_PER_EVENT,
                )
            }
            ScrollDelta::Pixels(p) => self.consume_app_pixels(
                f32::from(p.y),
                phase,
                line_height,
                now,
                MAX_MOUSE_WHEEL_STEPS_PER_EVENT,
            ),
        }
    }

    /// Converts a wheel/trackpad scroll event into bounded line steps for alternate-scroll mode
    /// (`DECSET 1007` in `less`, `man`, `vim`, and full-screen `top` without mouse tracking).
    ///
    /// - Platform-prescaled `ScrollDelta::Lines` (`|y| > 1.5`, e.g. Windows/Wayland/X11 `±3.0`)
    ///   keeps its exact line count (`±3`) without double-multiplying to `±9`.
    /// - Unscaled `ScrollDelta::Lines` (`|y| <= 1.5`, e.g. macOS discrete wheel `±1.0`) scales
    ///   by `3` (standard 3-line faux-scroll stride, floored at `±1` for gentle `±0.1` ticks).
    pub fn consume_alt_scroll_lines(
        &mut self,
        delta: ScrollDelta,
        phase: TouchPhase,
        line_height: f32,
        now: Instant,
    ) -> i32 {
        match delta {
            ScrollDelta::Lines(p) => {
                self.remainder_px = 0.0;
                self.emitted_in_gesture = false;
                self.last_event = Some(now);
                if !p.y.is_finite() || p.y.abs() < f32::EPSILON {
                    return 0;
                }
                let raw = if p.y.abs() <= 1.5 {
                    (p.y * 3.0).round()
                } else {
                    p.y.round()
                };
                let lines = scroll_lines_to_i32(raw);
                let signed = if lines == 0 {
                    if p.y.is_sign_positive() { 1 } else { -1 }
                } else {
                    lines
                };
                signed.clamp(
                    -MAX_ALT_SCROLL_STEPS_PER_EVENT,
                    MAX_ALT_SCROLL_STEPS_PER_EVENT,
                )
            }
            ScrollDelta::Pixels(p) => self.consume_app_pixels(
                f32::from(p.y),
                phase,
                line_height,
                now,
                MAX_ALT_SCROLL_STEPS_PER_EVENT,
            ),
        }
    }

    fn consume_app_pixels(
        &mut self,
        py: f32,
        phase: TouchPhase,
        line_height: f32,
        now: Instant,
        max_steps: i32,
    ) -> i32 {
        let idle_reset = self
            .last_event
            .is_some_and(|prev| now.saturating_duration_since(prev) > APP_SCROLL_IDLE_RESET);
        if matches!(phase, TouchPhase::Started) || idle_reset {
            self.remainder_px = 0.0;
            self.emitted_in_gesture = false;
        }
        self.last_event = Some(now);

        if py.is_finite() && py.abs() >= f32::EPSILON {
            if (py > 0.0 && self.remainder_px < 0.0) || (py < 0.0 && self.remainder_px > 0.0) {
                self.remainder_px = 0.0;
                self.emitted_in_gesture = false;
            }
            self.remainder_px += py;
        }

        let step = line_height.max(12.0);
        let raw_steps = scroll_lines_to_i32((self.remainder_px / step).trunc());
        if raw_steps != 0 {
            self.remainder_px -= raw_steps as f32 * step;
            self.emitted_in_gesture = true;
            if matches!(phase, TouchPhase::Ended) {
                self.remainder_px = 0.0;
                self.emitted_in_gesture = false;
            }
            return raw_steps.clamp(-max_steps, max_steps);
        }

        if matches!(phase, TouchPhase::Ended) {
            let final_step = if !self.emitted_in_gesture
                && self.remainder_px.abs() >= APP_SCROLL_GESTURE_END_MIN_PX
            {
                if self.remainder_px > 0.0 { 1 } else { -1 }
            } else {
                0
            };
            self.remainder_px = 0.0;
            self.emitted_in_gesture = false;
            return final_step;
        }

        0
    }
}

/// Infers the unshifted US-QWERTY base key for shifted ASCII punctuation.
///
/// Used ONLY as a fallback for Kitty `REPORT_ALTERNATE_KEYS` `base_layout_key` reporting on
/// non-printable modified chords or synthetic keystrokes where the platform did not provide a
/// `key_char`. Printable/composed characters across US and non-US keyboard layouts always prefer
/// the platform's `key_char` without assuming US-QWERTY key positions.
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

#[inline]
fn single_char(s: &str) -> Option<char> {
    let mut chars = s.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) => Some(ch),
        _ => None,
    }
}

#[inline]
fn special_key_code(key: &str) -> Option<KeyCode> {
    match key {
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
    }
}

#[inline]
fn printable_key_char(keystroke: &Keystroke) -> Option<&str> {
    keystroke
        .key_char
        .as_deref()
        .filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
}

/// Converts a GPUI [`Keystroke`] and key lifecycle [`KeyEventKind`] into a rich
/// [`TerminalKeyEvent`] suitable for Kitty Keyboard Protocol (`CSI u`) and xterm `modifyOtherKeys`,
/// honoring macOS `option_as_alt`, Windows AltGr (`prefer_character_input`), and non-US keyboard
/// layouts.
///
/// Returns `None` for OS platform shortcuts (`Cmd`/`Win`/`Super`), unassigned non-Alt macOS
/// Option combos, and unrecognized keys.
pub fn keystroke_to_terminal_key_event_with_policy(
    keystroke: &Keystroke,
    kind: KeyEventKind,
    prefer_character_input: bool,
    policy: KeyInputPolicy,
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
    // Functional / navigation keys always preserve `Modifiers::ALT` (e.g. macOS Option+Left/Right
    // word jumps and Option+Backspace word delete continue working even with `option_as_alt = none`).
    if let Some(code) = special_key_code(key) {
        return Some(TerminalKeyEvent::press(code, mods).with_kind(kind));
    }

    let printable_text = printable_key_char(keystroke);
    let char_from_key_char = printable_text.and_then(single_char);

    // 1. OS AltGr character composition (e.g. Windows Ctrl+Alt -> `@`, `€`, `{`, `}`).
    if prefer_character_input {
        let ch = char_from_key_char?;
        let mut ev = TerminalKeyEvent::press(KeyCode::Char(ch), Modifiers::empty()).with_kind(kind);
        if kind != KeyEventKind::Release
            && let Some(text) = printable_text
        {
            ev = ev.with_text(text);
        }
        return Some(ev);
    }

    // 2. macOS Option key NOT configured as Alt: emit the OS-composed character verbatim without
    //    `Modifiers::ALT` (so German/French/Swedish/JIS Option chords emit `@`, `€`, `{`, `}`,
    //    `[`, `]`, `\`, `|`, `~` instead of `ESC + key`).
    if m.alt && !m.control && !policy.treats_alt_as_meta() {
        if let Some(ch) = char_from_key_char {
            let mut ev =
                TerminalKeyEvent::press(KeyCode::Char(ch), Modifiers::empty()).with_kind(kind);
            if kind != KeyEventKind::Release
                && let Some(text) = printable_text
            {
                ev = ev.with_text(text);
            }
            return Some(ev);
        }
        if key == "space" {
            let mut ev =
                TerminalKeyEvent::press(KeyCode::Char(' '), Modifiers::empty()).with_kind(kind);
            if kind != KeyEventKind::Release {
                ev = ev.with_text(" ");
            }
            return Some(ev);
        }
        // Option is not acting as Alt and produced no composed character: suppress instead of
        // leaking an unexpected `ESC + key` sequence.
        return None;
    }

    if key == "space" {
        let mut ev = TerminalKeyEvent::press(KeyCode::Char(' '), mods).with_kind(kind);
        if kind != KeyEventKind::Release && !m.control && !m.alt {
            ev = ev.with_text(" ");
        }
        return Some(ev);
    }

    let key_single_char = single_char(key);

    // 3. Control or active Meta/Alt chords: encode the underlying key (`key_single_char`, NOT
    //    macOS's Option-composed glyph like `∫` or `@`), using `unshifted_us_qwerty_base` ONLY as
    //    a Kitty `base_layout_key` fallback when no platform `key_char` is present.
    if m.control || m.alt {
        let raw_ch = key_single_char.or(char_from_key_char)?;
        let (base_char, shifted_key, base_layout_key) = if m.shift {
            if raw_ch.is_ascii_uppercase() {
                (raw_ch.to_ascii_lowercase(), Some(raw_ch), None)
            } else if raw_ch.is_ascii_lowercase() {
                (raw_ch, Some(raw_ch.to_ascii_uppercase()), None)
            } else if let Some(kc) = char_from_key_char
                && !m.alt
                && kc != raw_ch
            {
                (raw_ch, Some(kc), None)
            } else {
                (raw_ch, None, unshifted_us_qwerty_base(raw_ch))
            }
        } else {
            (raw_ch, None, None)
        };

        let mut ev = TerminalKeyEvent::press(KeyCode::Char(base_char), mods).with_kind(kind);
        if let Some(sc) = shifted_key {
            ev = ev.with_shifted_key(sc);
        }
        if let Some(bc) = base_layout_key {
            ev = ev.with_base_layout_key(bc);
        }
        return Some(ev);
    }

    // 4. Plain / Shift-only printable character keys: prefer the platform's `key_char` directly
    //    across all keyboard layouts (US, German QWERTZ, French AZERTY, Swedish/Nordic, JIS)
    //    without applying US-QWERTY unshifted-symbol assumptions.
    let (base_char, shifted_key, base_layout_key, effective_mods) =
        if let Some(kc) = char_from_key_char {
            if m.shift && kc.is_ascii_uppercase() {
                (kc.to_ascii_lowercase(), Some(kc), None, mods)
            } else if m.shift && kc.is_ascii_lowercase() {
                // CapsLock + Shift producing a lowercase ASCII letter: clear SHIFT so legacy
                // encoders do not re-uppercase the platform's composed lowercase character.
                (kc, None, None, mods.difference(Modifiers::SHIFT))
            } else {
                (kc, None, None, mods)
            }
        } else {
            let raw_ch = key_single_char?;
            if m.shift {
                if raw_ch.is_ascii_uppercase() {
                    (raw_ch.to_ascii_lowercase(), Some(raw_ch), None, mods)
                } else if raw_ch.is_ascii_lowercase() {
                    (raw_ch, Some(raw_ch.to_ascii_uppercase()), None, mods)
                } else {
                    (raw_ch, None, unshifted_us_qwerty_base(raw_ch), mods)
                }
            } else {
                (raw_ch, None, None, mods)
            }
        };

    let mut ev = TerminalKeyEvent::press(KeyCode::Char(base_char), effective_mods).with_kind(kind);
    if let Some(sc) = shifted_key {
        ev = ev.with_shifted_key(sc);
    }
    if let Some(bc) = base_layout_key {
        ev = ev.with_base_layout_key(bc);
    }
    if kind != KeyEventKind::Release {
        if let Some(text) = printable_text {
            ev = ev.with_text(text);
        } else {
            let emitted = if effective_mods.contains(Modifiers::SHIFT) {
                shifted_key.unwrap_or(base_char)
            } else {
                base_char
            };
            ev = ev.with_text(emitted.to_string());
        }
    }
    Some(ev)
}

/// Converts a GPUI [`Keystroke`] and key lifecycle [`KeyEventKind`] into a rich
/// [`TerminalKeyEvent`] using [`KeyInputPolicy::non_macos`] (`Alt` always acts as Meta/Alt).
pub fn keystroke_to_terminal_key_event(
    keystroke: &Keystroke,
    kind: KeyEventKind,
) -> Option<TerminalKeyEvent> {
    keystroke_to_terminal_key_event_with_policy(keystroke, kind, false, KeyInputPolicy::non_macos())
}

/// Translates a GPUI [`KeyDownEvent`] (including key-repeat `is_held` and `prefer_character_input`)
/// into a protocol-aware [`TerminalInputEvent`] honoring `policy`.
pub fn key_down_to_terminal_input_with_policy(
    event: &KeyDownEvent,
    policy: KeyInputPolicy,
) -> Option<TerminalInputEvent> {
    let kind = if event.is_held {
        KeyEventKind::Repeat
    } else {
        KeyEventKind::Press
    };
    if let Some(ev) = keystroke_to_terminal_key_event_with_policy(
        &event.keystroke,
        kind,
        event.prefer_character_input,
        policy,
    ) {
        return Some(TerminalInputEvent::KeyEvent(ev));
    }

    // Preserve multi-codepoint composed strings (e.g. dead-key / AltGr / macOS Option compositions
    // producing >1 Unicode scalar value) when no single-character `TerminalKeyEvent` applies.
    let m = &event.keystroke.modifiers;
    if !m.platform
        && special_key_code(event.keystroke.key.as_str()).is_none()
        && let Some(text) = printable_key_char(&event.keystroke)
        && single_char(text).is_none()
        && (event.prefer_character_input
            || (!m.control && (!m.alt || !policy.treats_alt_as_meta())))
    {
        return Some(TerminalInputEvent::Text(text.to_string()));
    }
    None
}

/// Translates a GPUI [`KeyDownEvent`] using [`KeyInputPolicy::non_macos`].
pub fn key_down_to_terminal_input(event: &KeyDownEvent) -> Option<TerminalInputEvent> {
    key_down_to_terminal_input_with_policy(event, KeyInputPolicy::non_macos())
}

/// Translates a GPUI [`KeyUpEvent`] into a [`TerminalInputEvent::KeyEvent`] with
/// [`KeyEventKind::Release`] honoring `policy` (emitted to PTY only when Kitty
/// `REPORT_EVENT_TYPES` is active).
pub fn key_up_to_terminal_input_with_policy(
    event: &KeyUpEvent,
    policy: KeyInputPolicy,
) -> Option<TerminalInputEvent> {
    keystroke_to_terminal_key_event_with_policy(
        &event.keystroke,
        KeyEventKind::Release,
        false,
        policy,
    )
    .map(TerminalInputEvent::KeyEvent)
}

/// Translates a GPUI [`KeyUpEvent`] using [`KeyInputPolicy::non_macos`].
pub fn key_up_to_terminal_input(event: &KeyUpEvent) -> Option<TerminalInputEvent> {
    key_up_to_terminal_input_with_policy(event, KeyInputPolicy::non_macos())
}

/// Translates a GPUI [`Keystroke`] into a [`TerminalInputEvent`] suitable for
/// `SessionWorkerHandle::encode_input`, honoring `policy`.
pub fn keystroke_to_terminal_input_with_policy(
    keystroke: &Keystroke,
    policy: KeyInputPolicy,
) -> Option<TerminalInputEvent> {
    let m = &keystroke.modifiers;

    // Never forward macOS Cmd / Windows Win / Linux Super shortcuts into the terminal PTY.
    if m.platform {
        return None;
    }

    let alt_is_meta = m.alt && policy.treats_alt_as_meta();

    // Printable character / IME / non-Alt macOS Option text input keeps `TerminalInputEvent::Text`
    // (which `encode_input_with_protocols` also upgrades to Kitty CSI u under `REPORT_ALL_KEYS_AS_ESC`).
    if !m.control && !alt_is_meta {
        let key = keystroke.key.as_str();
        if special_key_code(key).is_none() {
            if let Some(text) = printable_key_char(keystroke) {
                return Some(TerminalInputEvent::Text(text.to_string()));
            }
            if key == "space" {
                return Some(TerminalInputEvent::Text(" ".to_string()));
            }
            if m.alt {
                // macOS Option-as-Alt disabled and no composed character -> suppress cleanly.
                return None;
            }
            if let Some(ch) = single_char(key) {
                return Some(TerminalInputEvent::Text(ch.to_string()));
            }
        }
    }

    let key_ev =
        keystroke_to_terminal_key_event_with_policy(keystroke, KeyEventKind::Press, false, policy)?;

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

/// Translates a GPUI [`Keystroke`] into a [`TerminalInputEvent`] using [`KeyInputPolicy::non_macos`].
pub fn keystroke_to_terminal_input(keystroke: &Keystroke) -> Option<TerminalInputEvent> {
    keystroke_to_terminal_input_with_policy(keystroke, KeyInputPolicy::non_macos())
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

    #[test]
    fn scroll_accumulator_mouse_wheel_notches_scales_all_platforms_and_flushes_gentle_pixels() {
        let mut acc = ScrollAccumulator::default();
        let t0 = Instant::now();
        let lh = 18.0;

        // Windows / Wayland / X11 single click (`±3.0` pre-scaled by OS) -> 1 notch (NOT 6).
        assert_eq!(
            acc.consume_mouse_wheel_notches(
                ScrollDelta::Lines(point(0.0, -3.0)),
                TouchPhase::Moved,
                lh,
                t0,
            ),
            -1
        );
        assert_eq!(
            acc.consume_mouse_wheel_notches(
                ScrollDelta::Lines(point(0.0, 3.0)),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(16),
            ),
            1
        );
        // macOS non-precise slow mouse wheel (`±0.1` / `±1.0`) -> 1 notch immediately.
        assert_eq!(
            acc.consume_mouse_wheel_notches(
                ScrollDelta::Lines(point(0.0, -0.1)),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(32),
            ),
            -1
        );
        assert_eq!(
            acc.consume_mouse_wheel_notches(
                ScrollDelta::Lines(point(0.0, 1.0)),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(48),
            ),
            1
        );
        // High-velocity wheel burst caps safely at `MAX_MOUSE_WHEEL_STEPS_PER_EVENT` (5).
        assert_eq!(
            acc.consume_mouse_wheel_notches(
                ScrollDelta::Lines(point(0.0, -30.0)),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(64),
            ),
            -MAX_MOUSE_WHEEL_STEPS_PER_EVENT
        );

        // Gentle trackpad flick (`-6px`, `-4px`, then finger lift `Ended`) flushes `-1` on `Ended`.
        assert_eq!(
            acc.consume_mouse_wheel_notches(
                ScrollDelta::Pixels(point(px(0.0), px(-6.0))),
                TouchPhase::Started,
                lh,
                t0 + Duration::from_millis(100),
            ),
            0
        );
        assert_eq!(
            acc.consume_mouse_wheel_notches(
                ScrollDelta::Pixels(point(px(0.0), px(-4.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(116),
            ),
            0
        );
        assert_eq!(
            acc.consume_mouse_wheel_notches(
                ScrollDelta::Pixels(point(px(0.0), px(0.0))),
                TouchPhase::Ended,
                lh,
                t0 + Duration::from_millis(132),
            ),
            -1
        );

        // Continuous trackpad scroll that already emitted a step does NOT emit an extra step on `Ended`.
        assert_eq!(
            acc.consume_mouse_wheel_notches(
                ScrollDelta::Pixels(point(px(0.0), px(-24.0))),
                TouchPhase::Started,
                lh,
                t0 + Duration::from_millis(200),
            ),
            -1
        );
        assert_eq!(
            acc.consume_mouse_wheel_notches(
                ScrollDelta::Pixels(point(px(0.0), px(0.0))),
                TouchPhase::Ended,
                lh,
                t0 + Duration::from_millis(216),
            ),
            0
        );

        // Slow incremental nudges spaced 400ms apart accumulate cleanly instead of wiping at 250ms.
        assert_eq!(
            acc.consume_mouse_wheel_notches(
                ScrollDelta::Pixels(point(px(0.0), px(-10.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(300),
            ),
            0
        );
        assert_eq!(
            acc.consume_mouse_wheel_notches(
                ScrollDelta::Pixels(point(px(0.0), px(-10.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(700),
            ),
            -1
        );

        // Huge pixel burst caps cleanly at `MAX_MOUSE_WHEEL_STEPS_PER_EVENT`.
        assert_eq!(
            acc.consume_mouse_wheel_notches(
                ScrollDelta::Pixels(point(px(0.0), px(-500.0))),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(720),
            ),
            -MAX_MOUSE_WHEEL_STEPS_PER_EVENT
        );
    }

    #[test]
    fn scroll_accumulator_alt_scroll_lines_avoids_double_multiplication() {
        let mut acc = ScrollAccumulator::default();
        let t0 = Instant::now();
        let lh = 18.0;

        // Pre-scaled Windows/Wayland/X11 notch (`±3.0`) -> exact `±3` lines (NOT `±9`).
        assert_eq!(
            acc.consume_alt_scroll_lines(
                ScrollDelta::Lines(point(0.0, -3.0)),
                TouchPhase::Moved,
                lh,
                t0,
            ),
            -3
        );
        // macOS standard wheel notch (`±1.0`) -> `±3` lines; gentle (`±0.1`) -> `±1`.
        assert_eq!(
            acc.consume_alt_scroll_lines(
                ScrollDelta::Lines(point(0.0, 1.0)),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(16),
            ),
            3
        );
        assert_eq!(
            acc.consume_alt_scroll_lines(
                ScrollDelta::Lines(point(0.0, -0.1)),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(32),
            ),
            -1
        );
        // High-velocity flick caps at `MAX_ALT_SCROLL_STEPS_PER_EVENT` (6).
        assert_eq!(
            acc.consume_alt_scroll_lines(
                ScrollDelta::Lines(point(0.0, -24.0)),
                TouchPhase::Moved,
                lh,
                t0 + Duration::from_millis(48),
            ),
            -MAX_ALT_SCROLL_STEPS_PER_EVENT
        );
    }
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod layout_tests;
