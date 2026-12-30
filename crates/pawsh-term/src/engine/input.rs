//! VT/xterm, Kitty Keyboard Protocol (`CSI u`), and xterm `modifyOtherKeys` input encoding
//! (keys, DECCKM arrows, function keys, progressive enhancement flags, bracketed paste,
//! SGR/X10 mouse reporting, alternate scroll, and focus events).

use std::fmt::Write as _;

use alacritty_terminal::term::TermMode;
use pawsh_core::{
    KeyCode, KeyEventKind, KittyKeyboardFlags, Modifiers, ModifyOtherKeysMode, MouseButton,
    MouseEventKind, TerminalInputEvent, TerminalKeyEvent,
};

/// Additional DEC private mouse modes beyond `alacritty_terminal::term::TermMode`
/// (`DECSET 9` X10 press-only compat, `DECSET 1015` URXVT decimal encoding, and
/// `DECSET 1016` SGR-Pixel coordinate encoding).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExtraMouseModes {
    /// DECSET 1016: SGR-Pixel mouse coordinate reporting (`\x1b[<btn;px_x;px_yM/m`).
    pub sgr_pixel: bool,
    /// DECSET 1015: URXVT decimal mouse coordinate reporting (`\x1b[btn;x;yM`).
    pub urxvt: bool,
    /// DECSET 9: Legacy X10 press-only mouse tracking (press events only, no modifiers).
    pub x10_compat: bool,
}

impl ExtraMouseModes {
    const SGR_PIXEL_BIT: u8 = 1 << 0;
    const URXVT_BIT: u8 = 1 << 1;
    const X10_COMPAT_BIT: u8 = 1 << 2;

    /// Packs all extra mouse mode flags into a single byte for lock-free atomic mirroring.
    #[inline]
    #[must_use]
    pub const fn pack_u8(self) -> u8 {
        (if self.sgr_pixel {
            Self::SGR_PIXEL_BIT
        } else {
            0
        }) | (if self.urxvt { Self::URXVT_BIT } else { 0 })
            | (if self.x10_compat {
                Self::X10_COMPAT_BIT
            } else {
                0
            })
    }

    /// Unpacks extra mouse mode flags previously produced by [`Self::pack_u8`].
    #[inline]
    #[must_use]
    pub const fn unpack_u8(bits: u8) -> Self {
        Self {
            sgr_pixel: (bits & Self::SGR_PIXEL_BIT) != 0,
            urxvt: (bits & Self::URXVT_BIT) != 0,
            x10_compat: (bits & Self::X10_COMPAT_BIT) != 0,
        }
    }
}

/// Encodes a [`TerminalInputEvent`] using full terminal mode, Kitty Keyboard Protocol flags,
/// and xterm `modifyOtherKeys` state (defaulting extra mouse modes to off).
pub fn encode_input_with_protocols(
    event: &TerminalInputEvent,
    mode: TermMode,
    kitty: KittyKeyboardFlags,
    modify_other_keys: ModifyOtherKeysMode,
) -> Vec<u8> {
    encode_input_with_extra_mouse_modes(
        event,
        mode,
        kitty,
        modify_other_keys,
        ExtraMouseModes::default(),
    )
}

/// Encodes a [`TerminalInputEvent`] using full terminal mode, Kitty Keyboard Protocol flags,
/// xterm `modifyOtherKeys` state, and DECSET 1016 (`sgr_pixel_mouse`) mouse reporting mode.
pub fn encode_input_with_mouse_mode(
    event: &TerminalInputEvent,
    mode: TermMode,
    kitty: KittyKeyboardFlags,
    modify_other_keys: ModifyOtherKeysMode,
    sgr_pixel_mouse: bool,
) -> Vec<u8> {
    encode_input_with_extra_mouse_modes(
        event,
        mode,
        kitty,
        modify_other_keys,
        ExtraMouseModes {
            sgr_pixel: sgr_pixel_mouse,
            ..ExtraMouseModes::default()
        },
    )
}

/// Encodes a [`TerminalInputEvent`] using full terminal mode, Kitty Keyboard Protocol flags,
/// xterm `modifyOtherKeys` state, and [`ExtraMouseModes`] (`9`, `1015`, `1016`).
pub fn encode_input_with_extra_mouse_modes(
    event: &TerminalInputEvent,
    mode: TermMode,
    kitty: KittyKeyboardFlags,
    modify_other_keys: ModifyOtherKeysMode,
    extra_mouse: ExtraMouseModes,
) -> Vec<u8> {
    match event {
        TerminalInputEvent::RawBytes(bytes) => bytes.clone(),
        TerminalInputEvent::Text(text) => {
            if kitty.contains(KittyKeyboardFlags::REPORT_ALL_KEYS_AS_ESC) {
                let mut out = Vec::new();
                for ch in text.chars() {
                    let ev = TerminalKeyEvent::press(KeyCode::Char(ch), Modifiers::empty())
                        .with_text(ch.to_string());
                    out.extend_from_slice(&encode_key_event(&ev, mode, kitty, modify_other_keys));
                }
                out
            } else {
                text.as_bytes().to_vec()
            }
        }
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
        TerminalInputEvent::Key { code, modifiers } => {
            let key_ev = TerminalKeyEvent::press(*code, *modifiers);
            encode_key_event(&key_ev, mode, kitty, modify_other_keys)
        }
        TerminalInputEvent::KeyEvent(key_ev) => {
            encode_key_event(key_ev, mode, kitty, modify_other_keys)
        }
        TerminalInputEvent::Mouse {
            kind,
            button,
            col,
            row,
            modifiers,
            pixel,
        } => encode_mouse(
            *kind,
            *button,
            (*col, *row),
            *modifiers,
            *pixel,
            mode,
            extra_mouse,
        ),
    }
}

/// Encodes a rich [`TerminalKeyEvent`] honoring Kitty Keyboard Protocol (`CSI u`),
/// xterm `modifyOtherKeys`, and legacy VT/xterm fallback semantics.
pub fn encode_key_event(
    event: &TerminalKeyEvent,
    mode: TermMode,
    kitty: KittyKeyboardFlags,
    modify_other_keys: ModifyOtherKeysMode,
) -> Vec<u8> {
    let report_events = kitty.contains(KittyKeyboardFlags::REPORT_EVENT_TYPES);
    if event.kind == KeyEventKind::Release && !report_events {
        return Vec::new();
    }

    if !kitty.is_empty() {
        return encode_kitty_key(event, mode, kitty);
    }

    if modify_other_keys != ModifyOtherKeysMode::Disabled
        && let Some(mok_bytes) = encode_modify_other_keys(event, modify_other_keys)
    {
        return mok_bytes;
    }

    encode_legacy_key(event.code, event.modifiers, mode)
}

fn encode_paste(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        // Guard against bracketed-paste escape injection by iteratively stripping both
        // paste-start (`\x1b[200~`) and paste-end (`\x1b[201~`) markers.
        let sanitized: std::borrow::Cow<'_, str> = if memchr::memchr(0x1b, text.as_bytes())
            .is_some()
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
            out.extend_from_slice(&bytes[i..lf_pos]);
            if lf_pos == i || bytes[lf_pos - 1] != b'\r' {
                out.push(b'\r');
            }
            i = lf_pos + 1;
        } else {
            out.extend_from_slice(&bytes[i..]);
            break;
        }
    }
}

#[inline]
fn xterm_modifier_value(modifiers: Modifiers) -> u8 {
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
    code
}

#[inline]
fn xterm_modifier_param(modifiers: Modifiers) -> Option<u8> {
    let code = xterm_modifier_value(modifiers);
    (code > 1).then_some(code)
}

/// Encodes xterm `modifyOtherKeys` (`CSI 27 ; <modifier> ; <codepoint> ~`).
fn encode_modify_other_keys(event: &TerminalKeyEvent, mok: ModifyOtherKeysMode) -> Option<Vec<u8>> {
    let mods = event.modifiers;
    let mod_val = xterm_modifier_param(mods)?;
    let ctrl = mods.contains(Modifiers::CTRL);
    let alt = mods.contains(Modifiers::ALT);
    let shift = mods.contains(Modifiers::SHIFT);
    let super_key = mods.contains(Modifiers::SUPER);

    let (codepoint, well_defined_legacy) = match event.code {
        KeyCode::Enter => (13u32, !ctrl && !shift && !super_key),
        KeyCode::Tab => (9u32, !(ctrl || super_key || (shift && alt))),
        KeyCode::Escape => (27u32, !ctrl && !shift && !super_key),
        KeyCode::Backspace => (127u32, !shift && !super_key),
        KeyCode::Char(c) => {
            // Plain Shift+printable without Ctrl/Alt/Super is regular text input.
            if !ctrl && !alt && !super_key {
                return None;
            }
            let effective = if shift && c.is_ascii_lowercase() {
                c.to_ascii_uppercase()
            } else {
                c
            };
            // Well-defined legacy Ctrl combinations: single Ctrl+<letter/symbol> without Shift/Super.
            let is_well_defined = if !super_key && !shift {
                if ctrl {
                    ctrl_char_byte(c).is_some()
                } else {
                    alt
                }
            } else {
                false
            };
            (effective as u32, is_well_defined)
        }
        _ => return None,
    };

    match mok {
        ModifyOtherKeysMode::Disabled => None,
        ModifyOtherKeysMode::ExceptWellDefined => {
            if well_defined_legacy {
                None
            } else {
                Some(format!("\x1b[27;{mod_val};{codepoint}~").into_bytes())
            }
        }
        ModifyOtherKeysMode::All => Some(format!("\x1b[27;{mod_val};{codepoint}~").into_bytes()),
    }
}

/// Encodes a key event according to the Kitty Keyboard Protocol specification.
fn encode_kitty_key(
    event: &TerminalKeyEvent,
    mode: TermMode,
    kitty: KittyKeyboardFlags,
) -> Vec<u8> {
    let disambiguate = kitty.contains(KittyKeyboardFlags::DISAMBIGUATE_ESC_CODES);
    let report_events = kitty.contains(KittyKeyboardFlags::REPORT_EVENT_TYPES);
    let report_alt_keys = kitty.contains(KittyKeyboardFlags::REPORT_ALTERNATE_KEYS);
    let report_all = kitty.contains(KittyKeyboardFlags::REPORT_ALL_KEYS_AS_ESC);
    let report_text = kitty.contains(KittyKeyboardFlags::REPORT_ASSOCIATED_TEXT);

    let mods = event.modifiers;
    let mod_val = xterm_modifier_value(mods);
    let has_mods = mod_val > 1;
    let event_suffix: Option<u8> = if report_events && event.kind != KeyEventKind::Press {
        Some(event.kind as u8)
    } else {
        None
    };
    let needs_event_param = event_suffix.is_some();

    // Functional keys (`Up/Down/Left/Right/Home/End/Insert/Delete/PageUp/PageDown/F1..F12`).
    match event.code {
        KeyCode::Up => {
            return encode_kitty_letter_func(
                'A',
                mod_val,
                event_suffix,
                mode.contains(TermMode::APP_CURSOR),
                report_all,
            );
        }
        KeyCode::Down => {
            return encode_kitty_letter_func(
                'B',
                mod_val,
                event_suffix,
                mode.contains(TermMode::APP_CURSOR),
                report_all,
            );
        }
        KeyCode::Right => {
            return encode_kitty_letter_func(
                'C',
                mod_val,
                event_suffix,
                mode.contains(TermMode::APP_CURSOR),
                report_all,
            );
        }
        KeyCode::Left => {
            return encode_kitty_letter_func(
                'D',
                mod_val,
                event_suffix,
                mode.contains(TermMode::APP_CURSOR),
                report_all,
            );
        }
        KeyCode::Home => {
            return encode_kitty_letter_func(
                'H',
                mod_val,
                event_suffix,
                mode.contains(TermMode::APP_CURSOR),
                report_all,
            );
        }
        KeyCode::End => {
            return encode_kitty_letter_func(
                'F',
                mod_val,
                event_suffix,
                mode.contains(TermMode::APP_CURSOR),
                report_all,
            );
        }
        KeyCode::Insert => return encode_kitty_tilde_func(2, mod_val, event_suffix),
        KeyCode::Delete => return encode_kitty_tilde_func(3, mod_val, event_suffix),
        KeyCode::PageUp => return encode_kitty_tilde_func(5, mod_val, event_suffix),
        KeyCode::PageDown => return encode_kitty_tilde_func(6, mod_val, event_suffix),
        KeyCode::F(n) => {
            return match n {
                1 => encode_kitty_f1_f4('P', mod_val, event_suffix, report_all),
                2 => encode_kitty_f1_f4('Q', mod_val, event_suffix, report_all),
                // Kitty spec uses CSI 13 ~ for F3 when modifiers/event-types/report-all apply
                // to avoid ambiguity with Cursor Position Report (`CSI row ; col R`).
                3 => {
                    if has_mods || needs_event_param || report_all {
                        encode_kitty_tilde_func(13, mod_val, event_suffix)
                    } else {
                        b"\x1bOR".to_vec()
                    }
                }
                4 => encode_kitty_f1_f4('S', mod_val, event_suffix, report_all),
                5 => encode_kitty_tilde_func(15, mod_val, event_suffix),
                6 => encode_kitty_tilde_func(17, mod_val, event_suffix),
                7 => encode_kitty_tilde_func(18, mod_val, event_suffix),
                8 => encode_kitty_tilde_func(19, mod_val, event_suffix),
                9 => encode_kitty_tilde_func(20, mod_val, event_suffix),
                10 => encode_kitty_tilde_func(21, mod_val, event_suffix),
                11 => encode_kitty_tilde_func(23, mod_val, event_suffix),
                12 => encode_kitty_tilde_func(24, mod_val, event_suffix),
                _ => Vec::new(),
            };
        }
        _ => {}
    }

    // `CSI u` keys (`Escape`, `Enter`, `Tab`, `Backspace`, `Char`).
    let (unicode_key, shifted_key, use_csi_u, default_text): (
        u32,
        Option<char>,
        bool,
        Option<String>,
    ) = match event.code {
        KeyCode::Escape => (
            27,
            None,
            disambiguate || report_all || has_mods || needs_event_param,
            None,
        ),
        KeyCode::Enter => (13, None, report_all || has_mods || needs_event_param, None),
        KeyCode::Tab => (9, None, report_all || has_mods || needs_event_param, None),
        KeyCode::Backspace => (127, None, report_all || has_mods || needs_event_param, None),
        KeyCode::Char(c) => {
            let (base_char, inferred_shifted) = if mods.contains(Modifiers::SHIFT) {
                if c.is_ascii_uppercase() {
                    (c.to_ascii_lowercase(), Some(c))
                } else if c.is_ascii_lowercase() {
                    (c, Some(c.to_ascii_uppercase()))
                } else {
                    (c, event.shifted_key)
                }
            } else {
                (c, event.shifted_key)
            };
            let shifted = event.shifted_key.or(inferred_shifted);
            let non_shift_mods =
                mods.intersects(Modifiers::CTRL | Modifiers::ALT | Modifiers::SUPER);
            let should_csi = report_all || needs_event_param || (disambiguate && non_shift_mods);
            let generated = if !non_shift_mods && event.kind != KeyEventKind::Release {
                let ch = if mods.contains(Modifiers::SHIFT) {
                    shifted.unwrap_or(base_char)
                } else {
                    base_char
                };
                Some(ch.to_string())
            } else {
                None
            };
            (base_char as u32, shifted, should_csi, generated)
        }
        _ => unreachable!("functional keys handled above"),
    };

    if !use_csi_u {
        return encode_legacy_key(event.code, mods, mode);
    }

    let mut out = String::with_capacity(24);
    out.push_str("\x1b[");
    let _ = write!(out, "{unicode_key}");

    // Alternate key codepoints (`:shifted[:base_layout]`) when `REPORT_ALTERNATE_KEYS` is enabled.
    if report_alt_keys {
        let shifted_cp = shifted_key
            .filter(|&sc| mods.contains(Modifiers::SHIFT) && (sc as u32) != unicode_key)
            .map(|sc| sc as u32);
        let base_cp = event
            .base_layout_key
            .filter(|&bc| (bc as u32) != unicode_key)
            .map(|bc| bc as u32);
        match (shifted_cp, base_cp) {
            (Some(s), Some(b)) => {
                let _ = write!(out, ":{s}:{b}");
            }
            (Some(s), None) => {
                let _ = write!(out, ":{s}");
            }
            (None, Some(b)) => {
                let _ = write!(out, "::{b}");
            }
            (None, None) => {}
        }
    }

    // Associated text (`;cp1:cp2:...`) when `REPORT_ASSOCIATED_TEXT` is enabled (never on Release).
    let assoc_codepoints: Vec<u32> = if report_text && event.kind != KeyEventKind::Release {
        event
            .text
            .as_deref()
            .or(default_text.as_deref())
            .map_or_default(|t| {
                t.chars()
                    .map(|c| c as u32)
                    .filter(|&cp| cp >= 32 && cp != 127)
                    .collect()
            })
    } else {
        Vec::new()
    };

    if has_mods || needs_event_param || !assoc_codepoints.is_empty() {
        out.push(';');
        if has_mods || needs_event_param {
            let _ = write!(out, "{mod_val}");
            if let Some(ev_ty) = event_suffix {
                let _ = write!(out, ":{ev_ty}");
            }
        }
        if !assoc_codepoints.is_empty() {
            out.push(';');
            for (idx, cp) in assoc_codepoints.iter().enumerate() {
                if idx > 0 {
                    out.push(':');
                }
                let _ = write!(out, "{cp}");
            }
        }
    }

    out.push('u');
    out.into_bytes()
}

fn encode_kitty_letter_func(
    letter: char,
    mod_val: u8,
    event_suffix: Option<u8>,
    app_cursor: bool,
    report_all: bool,
) -> Vec<u8> {
    if mod_val > 1 || event_suffix.is_some() {
        let mut s = format!("\x1b[1;{mod_val}");
        if let Some(ev) = event_suffix {
            let _ = write!(s, ":{ev}");
        }
        s.push(letter);
        s.into_bytes()
    } else if app_cursor && !report_all {
        vec![0x1b, b'O', letter as u8]
    } else {
        vec![0x1b, b'[', letter as u8]
    }
}

fn encode_kitty_f1_f4(
    letter: char,
    mod_val: u8,
    event_suffix: Option<u8>,
    report_all: bool,
) -> Vec<u8> {
    if mod_val > 1 || event_suffix.is_some() {
        let mut s = format!("\x1b[1;{mod_val}");
        if let Some(ev) = event_suffix {
            let _ = write!(s, ":{ev}");
        }
        s.push(letter);
        s.into_bytes()
    } else if report_all {
        format!("\x1b[1{letter}").into_bytes()
    } else {
        vec![0x1b, b'O', letter as u8]
    }
}

fn encode_kitty_tilde_func(num: u8, mod_val: u8, event_suffix: Option<u8>) -> Vec<u8> {
    if mod_val > 1 || event_suffix.is_some() {
        let mut s = format!("\x1b[{num};{mod_val}");
        if let Some(ev) = event_suffix {
            let _ = write!(s, ":{ev}");
        }
        s.push('~');
        s.into_bytes()
    } else {
        format!("\x1b[{num}~").into_bytes()
    }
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

fn encode_legacy_key(code: KeyCode, modifiers: Modifiers, mode: TermMode) -> Vec<u8> {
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

/// Maximum 1-based cell coordinate encoded as a single 7-bit printable ASCII byte in legacy
/// X10 mouse mode (`94 + 32 = 126 = '~'`, strictly below `0x7F` DEL and `0x80` invalid UTF-8).
const X10_WHEEL_MAX_ASCII_COORD: u16 = 94;

/// Maximum 1-based cell coordinate representable in a raw single byte (`223 + 32 = 255`) for
/// legacy X10 non-wheel mouse reporting; coordinates beyond 223 are unrepresentable and dropped.
const X10_MAX_BYTE_COORD: u16 = 223;

fn encode_mouse(
    kind: MouseEventKind,
    button: Option<MouseButton>,
    cell: (u16, u16),
    modifiers: Modifiers,
    pixel: Option<(u16, u16)>,
    mode: TermMode,
    extra_mouse: ExtraMouseModes,
) -> Vec<u8> {
    let (col, row) = cell;
    let report_click = mode.contains(TermMode::MOUSE_REPORT_CLICK);
    let report_drag = mode.contains(TermMode::MOUSE_DRAG);
    let report_motion = mode.contains(TermMode::MOUSE_MOTION);
    let is_wheel = matches!(button, Some(MouseButton::WheelUp | MouseButton::WheelDown));

    // Wheel events are strictly press-only; never emit release, drag, or motion packets.
    if is_wheel && kind != MouseEventKind::Press {
        return Vec::new();
    }

    if !(report_click || report_drag || report_motion) {
        // Support DECSET 1007 alternate-scroll wheel translation in:
        // 1. Alternate-screen programs (`?1049h` / `?1047h` / `?47h`, e.g. `less`, `man`, `vim`),
        // 2. Full-screen primary-buffer TUIs that enable DECCKM application cursor keys while
        //    hiding the cursor (`?1h` + `?25l`, e.g. Linux `procps-ng top`).
        let alt_scroll_target = mode.contains(TermMode::ALT_SCREEN)
            || (mode.contains(TermMode::APP_CURSOR) && !mode.contains(TermMode::SHOW_CURSOR));
        if alt_scroll_target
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

    // DECSET 9 (legacy X10 compat) reports press events only (no release/drag/move/modifiers).
    if extra_mouse.x10_compat && kind != MouseEventKind::Press {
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

    if !extra_mouse.x10_compat {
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
    }

    if extra_mouse.sgr_pixel {
        // DECSET 1016: SGR-Pixel mouse mode emits `\x1b[<btn;px_x;px_yM` / `m` using
        // grid-origin pixel coordinates.
        let (px_x, px_y) = pixel.unwrap_or((col, row));
        let suffix = if kind == MouseEventKind::Release {
            'm'
        } else {
            'M'
        };
        return format!("\x1b[<{cb};{px_x};{px_y}{suffix}").into_bytes();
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
    } else if extra_mouse.urxvt {
        // DECSET 1015: URXVT decimal encoding `\x1b[{cb+32};{x};{y}M` (always uppercase `M`).
        let urxvt_cb = if kind == MouseEventKind::Release {
            (cb & !0b11) | 3
        } else {
            cb
        };
        format!("\x1b[{};{x};{y}M", u16::from(urxvt_cb).saturating_add(32)).into_bytes()
    } else if mode.contains(TermMode::UTF8_MOUSE) {
        let x10_cb = if kind == MouseEventKind::Release {
            (cb & !0b11) | 3
        } else {
            cb
        };
        let mut out = Vec::with_capacity(9);
        out.extend_from_slice(b"\x1b[M");
        let mut buf = [0u8; 4];
        if let Some(cb_ch) = char::from_u32(u32::from(x10_cb).saturating_add(32)) {
            out.extend_from_slice(cb_ch.encode_utf8(&mut buf).as_bytes());
        }
        if let Some(cx) = char::from_u32(u32::from(x.min(2015)).saturating_add(32)) {
            out.extend_from_slice(cx.encode_utf8(&mut buf).as_bytes());
        }
        if let Some(cy) = char::from_u32(u32::from(y.min(2015)).saturating_add(32)) {
            out.extend_from_slice(cy.encode_utf8(&mut buf).as_bytes());
        }
        out
    } else {
        let x10_cb = if kind == MouseEventKind::Release {
            (cb & !0b11) | 3
        } else {
            cb
        };
        let (safe_x, safe_y) = if is_wheel {
            // Keep legacy X10 wheel packets strictly 7-bit printable ASCII (`0x21..=0x7E`) so
            // UTF-8-decoding PTY layers (notably Windows ConPTY) never expand `0x80..=0xFF`
            // coordinates into 3-byte `U+FFFD` (`\xef\xbf\xbd`) and desync the 3-byte X10 frame
            // into stray keystrokes (e.g. `'q'` quitting `htop`).
            (
                x.min(X10_WHEEL_MAX_ASCII_COORD),
                y.min(X10_WHEEL_MAX_ASCII_COORD),
            )
        } else {
            // Non-wheel clicks/drags beyond column/row 223 cannot be represented in legacy X10.
            if x > X10_MAX_BYTE_COORD || y > X10_MAX_BYTE_COORD {
                return Vec::new();
            }
            (x, y)
        };
        let cx = u8::try_from(safe_x).unwrap_or(u8::MAX).saturating_add(32);
        let cy = u8::try_from(safe_y).unwrap_or(u8::MAX).saturating_add(32);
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
        assert_eq!(
            encode_paste("x\x1b[20\x1b[201~1~y", mode),
            b"\x1b[200~xy\x1b[201~"
        );
    }

    #[test]
    fn kitty_keyboard_disambiguates_shift_enter_ctrl_i_ctrl_m_and_ctrl_shift() {
        let disamb = KittyKeyboardFlags::DISAMBIGUATE_ESC_CODES;
        let mode = TermMode::empty();

        // Shift+Enter vs plain Enter
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::Enter, Modifiers::SHIFT),
                mode,
                disamb,
                ModifyOtherKeysMode::Disabled,
            ),
            b"\x1b[13;2u"
        );
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::Enter, Modifiers::empty()),
                mode,
                disamb,
                ModifyOtherKeysMode::Disabled,
            ),
            b"\r"
        );

        // Ctrl+I vs Tab, Ctrl+M vs Enter
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::Char('i'), Modifiers::CTRL),
                mode,
                disamb,
                ModifyOtherKeysMode::Disabled,
            ),
            b"\x1b[105;5u"
        );
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::Tab, Modifiers::empty()),
                mode,
                disamb,
                ModifyOtherKeysMode::Disabled,
            ),
            b"\t"
        );
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::Char('m'), Modifiers::CTRL),
                mode,
                disamb,
                ModifyOtherKeysMode::Disabled,
            ),
            b"\x1b[109;5u"
        );

        // Escape and Ctrl+Shift+A
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::Escape, Modifiers::empty()),
                mode,
                disamb,
                ModifyOtherKeysMode::Disabled,
            ),
            b"\x1b[27u"
        );
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::Char('a'), Modifiers::CTRL | Modifiers::SHIFT),
                mode,
                disamb,
                ModifyOtherKeysMode::Disabled,
            ),
            b"\x1b[97;6u"
        );
    }

    #[test]
    fn kitty_keyboard_event_types_alternate_keys_and_associated_text() {
        let full = KittyKeyboardFlags::DISAMBIGUATE_ESC_CODES
            | KittyKeyboardFlags::REPORT_EVENT_TYPES
            | KittyKeyboardFlags::REPORT_ALTERNATE_KEYS
            | KittyKeyboardFlags::REPORT_ALL_KEYS_AS_ESC
            | KittyKeyboardFlags::REPORT_ASSOCIATED_TEXT;
        let mode = TermMode::empty();

        // Key release suppressed without REPORT_EVENT_TYPES
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::Char('a'), Modifiers::empty())
                    .with_kind(KeyEventKind::Release),
                mode,
                KittyKeyboardFlags::DISAMBIGUATE_ESC_CODES,
                ModifyOtherKeysMode::Disabled,
            ),
            b""
        );

        // Key release emitted with :3 and NO associated text
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::Char('a'), Modifiers::empty())
                    .with_kind(KeyEventKind::Release)
                    .with_text("a"),
                mode,
                full,
                ModifyOtherKeysMode::Disabled,
            ),
            b"\x1b[97;1:3u"
        );

        // Key repeat with shifted + base layout alternate keys and associated text
        let ev = TerminalKeyEvent::press(KeyCode::Char('a'), Modifiers::SHIFT)
            .with_kind(KeyEventKind::Repeat)
            .with_shifted_key('A')
            .with_base_layout_key('q')
            .with_text("A");
        assert_eq!(
            encode_key_event(&ev, mode, full, ModifyOtherKeysMode::Disabled),
            b"\x1b[97:65:113;2:2;65u"
        );

        // Functional key F3 with modifier uses CSI 13;mod~
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::F(3), Modifiers::CTRL)
                    .with_kind(KeyEventKind::Repeat),
                mode,
                full,
                ModifyOtherKeysMode::Disabled,
            ),
            b"\x1b[13;5:2~"
        );
    }

    #[test]
    fn modify_other_keys_levels_one_and_two() {
        let mode = TermMode::empty();
        let no_kitty = KittyKeyboardFlags::empty();

        // Level 1: Shift+Enter -> CSI 27;2;13~, Ctrl+C stays legacy 0x03
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::Enter, Modifiers::SHIFT),
                mode,
                no_kitty,
                ModifyOtherKeysMode::ExceptWellDefined,
            ),
            b"\x1b[27;2;13~"
        );
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::Char('c'), Modifiers::CTRL),
                mode,
                no_kitty,
                ModifyOtherKeysMode::ExceptWellDefined,
            ),
            vec![0x03]
        );

        // Level 2: Ctrl+I -> CSI 27;5;105~, Ctrl+M -> CSI 27;5;109~
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::Char('i'), Modifiers::CTRL),
                mode,
                no_kitty,
                ModifyOtherKeysMode::All,
            ),
            b"\x1b[27;5;105~"
        );
        assert_eq!(
            encode_key_event(
                &TerminalKeyEvent::press(KeyCode::Char('m'), Modifiers::CTRL),
                mode,
                no_kitty,
                ModifyOtherKeysMode::All,
            ),
            b"\x1b[27;5;109~"
        );
    }
}
