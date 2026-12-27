use alacritty_terminal::vte::ansi::{KeyboardModes, KeyboardModesApplyBehavior, ModifyOtherKeys};
use pawsh_core::{
    KittyKeyboardFlags, ModifyOtherKeysMode, NotificationProtocol, Osc133Marker,
    TerminalNotification, TerminalNotificationUrgency, TerminalProgress, TerminalProgressState,
};

use super::{InterceptedOscKind, ParsedOscEvent};

/// Maximum Kitty keyboard mode stack depth per screen buffer.
const MAX_KEYBOARD_STACK_DEPTH: usize = 4_096;

/// Maximum concurrent in-flight multi-chunk OSC 99 notifications retained per session.
const MAX_PENDING_OSC99: usize = 16;

/// Bounded assembler for multi-chunk Kitty OSC 99 notifications alongside single-shot
/// OSC 9 and OSC 777 notifications.
#[derive(Default)]
pub(crate) struct NotificationAssembler {
    pending_osc99: Vec<PendingOsc99>,
}

struct PendingOsc99 {
    id: String,
    title: Option<String>,
    body: String,
    urgency: TerminalNotificationUrgency,
    occasion: Option<String>,
}

impl NotificationAssembler {
    pub(crate) fn clear(&mut self) {
        self.pending_osc99.clear();
    }

    /// Parses an intercepted `OSC 133`, `OSC 7`, `OSC 9`, `OSC 99`, `OSC 777`,
    /// or `OSC 1337;CurrentDir=` payload.
    pub(crate) fn parse_osc_payload(
        &mut self,
        kind: InterceptedOscKind,
        payload: &[u8],
    ) -> Option<ParsedOscEvent> {
        match kind {
            InterceptedOscKind::Osc133 => parse_osc133_payload(payload),
            InterceptedOscKind::Osc7 => parse_osc7_cwd(payload).map(ParsedOscEvent::Osc7Cwd),
            InterceptedOscKind::Osc9 => parse_osc9_payload(payload),
            InterceptedOscKind::Osc99 => self
                .parse_osc99_payload(payload)
                .map(ParsedOscEvent::Notification),
            InterceptedOscKind::Osc777 => {
                parse_osc777_payload(payload).map(ParsedOscEvent::Notification)
            }
            InterceptedOscKind::Osc1337CurrentDir => {
                parse_osc1337_current_dir(payload).map(ParsedOscEvent::Osc7Cwd)
            }
        }
    }

    fn parse_osc99_payload(&mut self, payload: &[u8]) -> Option<TerminalNotification> {
        let raw = std::str::from_utf8(payload).ok()?;
        let (meta_str, data_str) = raw.split_once(';')?;

        let mut id: Option<String> = None;
        let mut done = true;
        let mut payload_type = "title";
        let mut base64_encoded = false;
        let mut urgency: Option<TerminalNotificationUrgency> = None;
        let mut occasion: Option<String> = None;

        for pair in meta_str.split(':').filter(|p| !p.is_empty()) {
            let Some((k, v)) = pair.split_once('=') else {
                continue;
            };
            match k {
                "i" if !v.is_empty() => id = Some(v.to_string()),
                "d" => done = v != "0",
                "p" if !v.is_empty() => payload_type = v,
                "e" => base64_encoded = v == "1",
                "u" => {
                    urgency = match v {
                        "0" => Some(TerminalNotificationUrgency::Low),
                        "1" => Some(TerminalNotificationUrgency::Normal),
                        "2" => Some(TerminalNotificationUrgency::Critical),
                        _ => None,
                    };
                }
                "o" if !v.is_empty() => occasion = Some(v.to_string()),
                _ => {}
            }
        }

        // Ignore Kitty control/query notification payloads (`alive`, `close`, `icon`, `buttons`).
        if !matches!(payload_type, "title" | "body") {
            if payload_type == "close"
                && let Some(ref target_id) = id
            {
                self.pending_osc99.retain(|p| p.id != *target_id);
            }
            return None;
        }

        let decoded_text = if base64_encoded {
            decode_base64_utf8(data_str)?
        } else {
            data_str.to_string()
        };

        // Chunked / multi-part notification keyed by `i=<id>` (or anonymous `""` while `d=0`).
        let key = id.clone().unwrap_or_default();
        let existing_idx = self.pending_osc99.iter().position(|p| p.id == key);

        if !done {
            let idx = if let Some(idx) = existing_idx {
                idx
            } else {
                if self.pending_osc99.len() >= MAX_PENDING_OSC99 {
                    self.pending_osc99.remove(0);
                }
                let idx = self.pending_osc99.len();
                self.pending_osc99.push(PendingOsc99 {
                    id: key,
                    title: None,
                    body: String::new(),
                    urgency: TerminalNotificationUrgency::Normal,
                    occasion: None,
                });
                idx
            };
            let entry = &mut self.pending_osc99[idx];
            if let Some(u) = urgency {
                entry.urgency = u;
            }
            if let Some(occ) = occasion {
                entry.occasion = Some(occ);
            }
            match payload_type {
                "title" => {
                    entry
                        .title
                        .get_or_insert_with(String::new)
                        .push_str(&decoded_text);
                }
                "body" => entry.body.push_str(&decoded_text),
                _ => {}
            }
            return None;
        }

        // Final chunk (`d=1` or omitted): merge any buffered fragments for this `id`.
        let mut pending = existing_idx.map(|idx| self.pending_osc99.remove(idx));
        let mut title = pending.as_mut().and_then(|p| p.title.take());
        let mut body = pending
            .as_mut()
            .map_or_else(String::new, |p| std::mem::take(&mut p.body));
        let final_urgency = urgency
            .or_else(|| pending.as_ref().map(|p| p.urgency))
            .unwrap_or(TerminalNotificationUrgency::Normal);
        let final_occasion = occasion.or_else(|| pending.and_then(|p| p.occasion));

        match payload_type {
            "title" => {
                if !decoded_text.is_empty() {
                    title
                        .get_or_insert_with(String::new)
                        .push_str(&decoded_text);
                }
            }
            "body" => body.push_str(&decoded_text),
            _ => {}
        }

        if title.as_deref().is_none_or(str::is_empty) && body.is_empty() {
            return None;
        }

        Some(TerminalNotification {
            protocol: NotificationProtocol::Osc99,
            id,
            title,
            body,
            urgency: final_urgency,
            occasion: final_occasion,
        })
    }
}

/// Parses `OSC 9 ; 4 ; <state> [; <progress>]` (progress bar) or `OSC 9 ; <message>` (notification).
fn parse_osc9_payload(payload: &[u8]) -> Option<ParsedOscEvent> {
    let raw = std::str::from_utf8(payload).ok()?;
    if raw == "4" || raw.starts_with("4;") {
        let mut parts = raw.split(';');
        let _four = parts.next()?;
        let state_code = parts
            .next()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(0);
        let state = TerminalProgressState::from_osc_code(state_code)?;
        let progress = parts
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|s| s.parse::<u8>().ok());
        return Some(ParsedOscEvent::Osc9Progress(TerminalProgress::new(
            state, progress,
        )));
    }

    // ConEmu / Windows Terminal CWD notification: `OSC 9 ; 9 ; <path>` (quoted or unquoted).
    if let Some(cwd_raw) = raw.strip_prefix("9;") {
        return parse_osc9_9_cwd(cwd_raw).map(ParsedOscEvent::Osc7Cwd);
    }

    let msg = raw.trim();
    if msg.is_empty() {
        return None;
    }
    Some(ParsedOscEvent::Notification(TerminalNotification {
        protocol: NotificationProtocol::Osc9,
        id: None,
        title: None,
        body: msg.to_string(),
        urgency: TerminalNotificationUrgency::Normal,
        occasion: None,
    }))
}

/// Parses `OSC 777 ; notify ; <title> ; <body>`.
fn parse_osc777_payload(payload: &[u8]) -> Option<TerminalNotification> {
    let raw = std::str::from_utf8(payload).ok()?;
    let mut parts = raw.splitn(3, ';');
    let subcmd = parts.next()?.trim();
    if !subcmd.eq_ignore_ascii_case("notify") {
        return None;
    }
    let title = parts.next().unwrap_or("").trim();
    let body = parts.next().unwrap_or("").trim();
    if title.is_empty() && body.is_empty() {
        return None;
    }
    Some(TerminalNotification {
        protocol: NotificationProtocol::Osc777,
        id: None,
        title: (!title.is_empty()).then(|| title.to_string()),
        body: body.to_string(),
        urgency: TerminalNotificationUrgency::Normal,
        occasion: None,
    })
}

/// Pure-Rust RFC 4648 base64 decoder (handles padded & unpadded input, ignores ASCII whitespace).
fn decode_base64_utf8(input: &str) -> Option<String> {
    #[inline]
    const fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }

    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for &b in input.as_bytes() {
        if b == b'=' || b.is_ascii_whitespace() {
            continue;
        }
        let v = val(b)?;
        buf = (buf << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    String::from_utf8(out).ok()
}

/// Tracks the Kitty Keyboard Protocol progressive enhancement stack (separate stacks for
/// primary and alternate screens per spec) and xterm `modifyOtherKeys` mode.
#[derive(Clone, Debug, Default)]
pub(crate) struct KeyboardProtocolState {
    primary_stack: Vec<KittyKeyboardFlags>,
    alt_stack: Vec<KittyKeyboardFlags>,
    in_alt_screen: bool,
    modify_other_keys: ModifyOtherKeysMode,
}

impl KeyboardProtocolState {
    #[inline]
    fn active_stack(&self) -> &[KittyKeyboardFlags] {
        if self.in_alt_screen {
            &self.alt_stack
        } else {
            &self.primary_stack
        }
    }

    #[inline]
    fn active_stack_mut(&mut self) -> &mut Vec<KittyKeyboardFlags> {
        if self.in_alt_screen {
            &mut self.alt_stack
        } else {
            &mut self.primary_stack
        }
    }

    #[inline]
    pub(crate) fn active_kitty_flags(&self) -> KittyKeyboardFlags {
        self.active_stack()
            .last()
            .copied()
            .unwrap_or_else(KittyKeyboardFlags::empty)
    }

    #[inline]
    pub(crate) fn modify_other_keys(&self) -> ModifyOtherKeysMode {
        self.modify_other_keys
    }

    pub(crate) fn push_kitty(&mut self, flags: KittyKeyboardFlags) {
        let stack = self.active_stack_mut();
        if stack.len() >= MAX_KEYBOARD_STACK_DEPTH {
            stack.remove(0);
        }
        stack.push(flags);
    }

    pub(crate) fn pop_kitty(&mut self, count: u16) {
        let stack = self.active_stack_mut();
        let new_len = stack.len().saturating_sub(usize::from(count));
        stack.truncate(new_len);
    }

    pub(crate) fn set_kitty(
        &mut self,
        flags: KittyKeyboardFlags,
        behavior: KeyboardModesApplyBehavior,
    ) {
        let stack = self.active_stack_mut();
        let current = stack
            .last()
            .copied()
            .unwrap_or_else(KittyKeyboardFlags::empty);
        let next = match behavior {
            KeyboardModesApplyBehavior::Replace => flags,
            KeyboardModesApplyBehavior::Union => current.union(flags),
            KeyboardModesApplyBehavior::Difference => current.difference(flags),
        };
        if let Some(top) = stack.last_mut() {
            *top = next;
        } else {
            stack.push(next);
        }
    }

    #[inline]
    pub(crate) fn query_kitty_reply(&self) -> Vec<u8> {
        format!("\x1b[?{}u", self.active_kitty_flags().bits()).into_bytes()
    }

    #[inline]
    pub(crate) fn set_modify_other_keys(&mut self, mode: ModifyOtherKeysMode) {
        self.modify_other_keys = mode;
    }

    #[inline]
    pub(crate) fn query_modify_other_keys_reply(&self) -> Vec<u8> {
        format!("\x1b[>4;{}m", self.modify_other_keys as u8).into_bytes()
    }

    #[inline]
    pub(crate) fn set_alt_screen(&mut self, in_alt: bool) {
        self.in_alt_screen = in_alt;
    }

    pub(crate) fn reset(&mut self) {
        self.primary_stack.clear();
        self.alt_stack.clear();
        self.in_alt_screen = false;
        self.modify_other_keys = ModifyOtherKeysMode::Disabled;
    }

    /// Packs `(kitty_flags, modify_other_keys)` into a single `u16` for lock-free atomic mirroring.
    #[inline]
    pub(crate) fn pack_u16(&self) -> u16 {
        u16::from(self.active_kitty_flags().bits()) | (u16::from(self.modify_other_keys as u8) << 8)
    }

    /// Unpacks a value produced by [`Self::pack_u16`].
    #[inline]
    pub(crate) fn unpack_u16(packed: u16) -> (KittyKeyboardFlags, ModifyOtherKeysMode) {
        let kitty = KittyKeyboardFlags::from_bits_truncate((packed & 0xFF) as u8);
        let mok = match (packed >> 8) as u8 {
            1 => ModifyOtherKeysMode::ExceptWellDefined,
            2 => ModifyOtherKeysMode::All,
            _ => ModifyOtherKeysMode::Disabled,
        };
        (kitty, mok)
    }
}

#[inline]
pub(super) fn convert_vte_keyboard_modes(mode: KeyboardModes) -> KittyKeyboardFlags {
    let mut flags = KittyKeyboardFlags::empty();
    if mode.contains(KeyboardModes::DISAMBIGUATE_ESC_CODES) {
        flags.insert(KittyKeyboardFlags::DISAMBIGUATE_ESC_CODES);
    }
    if mode.contains(KeyboardModes::REPORT_EVENT_TYPES) {
        flags.insert(KittyKeyboardFlags::REPORT_EVENT_TYPES);
    }
    if mode.contains(KeyboardModes::REPORT_ALTERNATE_KEYS) {
        flags.insert(KittyKeyboardFlags::REPORT_ALTERNATE_KEYS);
    }
    if mode.contains(KeyboardModes::REPORT_ALL_KEYS_AS_ESC) {
        flags.insert(KittyKeyboardFlags::REPORT_ALL_KEYS_AS_ESC);
    }
    if mode.contains(KeyboardModes::REPORT_ASSOCIATED_TEXT) {
        flags.insert(KittyKeyboardFlags::REPORT_ASSOCIATED_TEXT);
    }
    flags
}

#[inline]
pub(super) fn convert_vte_modify_other_keys(mode: ModifyOtherKeys) -> ModifyOtherKeysMode {
    match mode {
        ModifyOtherKeys::Reset => ModifyOtherKeysMode::Disabled,
        ModifyOtherKeys::EnableExceptWellDefined => ModifyOtherKeysMode::ExceptWellDefined,
        ModifyOtherKeys::EnableAll => ModifyOtherKeysMode::All,
    }
}

fn parse_osc133_payload(payload: &[u8]) -> Option<ParsedOscEvent> {
    let raw = std::str::from_utf8(payload).ok()?.trim();
    if raw.is_empty() {
        return None;
    }

    let mut parts = raw.split(';');
    let code = parts.next()?.trim();

    match code {
        "A" => Some(ParsedOscEvent::Osc133 {
            marker: Osc133Marker::PromptStart,
            cmdline_hint: None,
        }),
        "B" => Some(ParsedOscEvent::Osc133 {
            marker: Osc133Marker::CommandStart,
            cmdline_hint: None,
        }),
        "C" => {
            let mut cmdline_hint = None;
            for param in parts {
                if let Some(val) = param.strip_prefix("cmdline_url=") {
                    let decoded = percent_decode(val.as_bytes());
                    if !decoded.trim().is_empty() {
                        cmdline_hint = Some(decoded);
                    }
                } else if let Some(val) = param.strip_prefix("cmdline=")
                    && !val.trim().is_empty()
                {
                    cmdline_hint = Some(val.to_string());
                }
            }
            Some(ParsedOscEvent::Osc133 {
                marker: Osc133Marker::CommandExecuted,
                cmdline_hint,
            })
        }
        "D" => {
            let exit_code = parts.next().and_then(parse_osc133_exit_code);
            Some(ParsedOscEvent::Osc133 {
                marker: Osc133Marker::CommandFinished { exit_code },
                cmdline_hint: None,
            })
        }
        _ => None,
    }
}

fn parse_osc133_exit_code(raw_code: &str) -> Option<i32> {
    let trimmed = raw_code.trim();
    if trimmed.is_empty() || trimmed.contains('=') {
        return None;
    }
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return u32::from_str_radix(hex, 16).ok().map(u32::cast_signed);
    }
    // Accept both signed decimal (PowerShell `$LASTEXITCODE`, POSIX) and unsigned 32-bit
    // decimal (Windows HRESULT/NTSTATUS values > i32::MAX emitted as u32 by some shells).
    trimmed
        .parse::<i32>()
        .ok()
        .or_else(|| trimmed.parse::<u32>().ok().map(u32::cast_signed))
}

/// Parses a ConEmu / Windows Terminal `OSC 9;9;<path>` working-directory payload.
pub(crate) fn parse_osc9_9_cwd(raw: &str) -> Option<String> {
    parse_cwd_path_string(raw, true)
}

/// Parses an iTerm2 `OSC 1337;CurrentDir=<path>` working-directory payload.
pub(crate) fn parse_osc1337_current_dir(payload: &[u8]) -> Option<String> {
    let raw = std::str::from_utf8(payload).ok()?;
    parse_cwd_path_string(raw, true)
}

/// Normalizes a raw `OSC 9;9` or `OSC 1337;CurrentDir=` path payload into a clean CWD string.
///
/// Supports `file://` URIs (with percent-decoding and Windows `/C:/` normalization), Unix/WSL
/// paths (`/home/user`, `~/proj`), Windows drive paths (`C:\Users\dev`, `C:/Users/dev`),
/// and Windows/WSL UNC paths (`\\wsl$\Ubuntu\home\user`, `\\wsl.localhost\Arch\home\user`).
fn parse_cwd_path_string(raw: &str, allow_tilde: bool) -> Option<String> {
    let mut trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed = trimmed[1..trimmed.len() - 1].trim();
    }
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    if trimmed
        .as_bytes()
        .get(..7)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"file://"))
    {
        return parse_osc7_cwd(trimmed.as_bytes());
    }
    let bytes = trimmed.as_bytes();
    let is_windows_drive = bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'\\' || bytes[2] == b'/');
    let is_unc = trimmed.starts_with("\\\\") && trimmed.len() > 2;
    let is_posix_abs = trimmed.starts_with('/');
    let is_tilde =
        allow_tilde && (trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with("~\\"));
    if is_posix_abs || is_windows_drive || is_unc || is_tilde {
        Some(trimmed.to_string())
    } else {
        None
    }
}

/// Parses an OSC 7 payload (`file://host/path`, `file:///C:/Users/foo%20bar`, or raw path)
/// into a clean percent-decoded working directory string.
pub(crate) fn parse_osc7_cwd(payload: &[u8]) -> Option<String> {
    let raw = std::str::from_utf8(payload).ok()?.trim();
    if raw.is_empty() {
        return None;
    }

    let path_part = if raw
        .as_bytes()
        .get(..7)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"file://"))
    {
        let after_scheme = &raw[7..];
        let slash_idx = after_scheme.find('/')?;
        &after_scheme[slash_idx..]
    } else if raw.starts_with('/') || (raw.len() >= 2 && raw.as_bytes()[1] == b':') {
        raw
    } else {
        return None;
    };

    let mut decoded = percent_decode(path_part.as_bytes());
    // Strip leading `/` before Windows drive letters: `/C:/Users/name` -> `C:/Users/name`.
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        decoded.remove(0);
    }

    if decoded.is_empty() {
        None
    } else {
        Some(decoded)
    }
}

fn percent_decode(input: &[u8]) -> String {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0usize;
    while i < input.len() {
        if input[i] == b'%'
            && i + 2 < input.len()
            && let (Some(hi), Some(lo)) = (hex_val(input[i + 1]), hex_val(input[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(input[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

#[inline]
fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
