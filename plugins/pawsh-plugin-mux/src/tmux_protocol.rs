//! Complete streaming, line-buffered `tmux -CC` control-mode protocol parser, accurate
//! `\NNN` octal unescaper, and native tmux layout string -> [`pawsh_core::LayoutNode`] converter.

use pawsh_core::{LayoutNode, PaneId, SessionId, SplitDirection};
use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;

/// Typed tmux session identifier (`$0`, `$1`, ...).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TmuxSessionId(pub u32);

impl fmt::Display for TmuxSessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "${}", self.0)
    }
}

/// Typed tmux window identifier (`@0`, `@1`, ...).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TmuxWindowId(pub u32);

impl fmt::Display for TmuxWindowId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "@{}", self.0)
    }
}

/// Typed tmux pane identifier (`%0`, `%1`, ...).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TmuxPaneId(pub u32);

impl fmt::Display for TmuxPaneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "%{}", self.0)
    }
}

/// Errors returned while parsing tmux layout descriptors.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum TmuxLayoutError {
    #[error("empty tmux layout string")]
    Empty,
    #[error("invalid tmux layout at offset {offset}: {message}")]
    InvalidSyntax { offset: usize, message: String },
}

/// Parsed tmux native layout AST matching `{...}` (horizontal side-by-side) and `[...]`
/// (vertical stacked) containers and leaf panes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TmuxLayoutNode {
    Leaf {
        width: u16,
        height: u16,
        x: u16,
        y: u16,
        pane_id: TmuxPaneId,
    },
    Horizontal {
        width: u16,
        height: u16,
        x: u16,
        y: u16,
        children: Vec<TmuxLayoutNode>,
    },
    Vertical {
        width: u16,
        height: u16,
        x: u16,
        y: u16,
        children: Vec<TmuxLayoutNode>,
    },
}

impl TmuxLayoutNode {
    pub const fn dimensions(&self) -> (u16, u16) {
        match self {
            Self::Leaf { width, height, .. }
            | Self::Horizontal { width, height, .. }
            | Self::Vertical { width, height, .. } => (*width, *height),
        }
    }

    /// Collects all tmux leaf pane IDs in left-to-right / top-to-bottom DFS order.
    pub fn pane_ids(&self) -> Vec<TmuxPaneId> {
        let mut out = Vec::new();
        self.collect_panes(&mut out);
        out
    }

    fn collect_panes(&self, out: &mut Vec<TmuxPaneId>) {
        match self {
            Self::Leaf { pane_id, .. } => out.push(*pane_id),
            Self::Horizontal { children, .. } | Self::Vertical { children, .. } => {
                for c in children {
                    c.collect_panes(out);
                }
            }
        }
    }

    /// Converts this N-ary tmux layout tree directly into Pawsh's binary [`LayoutNode`] tree,
    /// preserving exact proportional split ratios across arbitrary nesting and multi-child splits.
    pub fn to_pawsh_layout_node<F>(&self, resolve_pane: &mut F) -> LayoutNode
    where
        F: FnMut(TmuxPaneId) -> (PaneId, SessionId),
    {
        match self {
            Self::Leaf { pane_id, .. } => {
                let (pid, sid) = resolve_pane(*pane_id);
                LayoutNode::leaf(pid, sid)
            }
            Self::Horizontal { children, .. } => {
                fold_children(SplitDirection::Horizontal, children, resolve_pane)
            }
            Self::Vertical { children, .. } => {
                fold_children(SplitDirection::Vertical, children, resolve_pane)
            }
        }
    }
}

fn fold_children<F>(
    direction: SplitDirection,
    children: &[TmuxLayoutNode],
    resolve_pane: &mut F,
) -> LayoutNode
where
    F: FnMut(TmuxPaneId) -> (PaneId, SessionId),
{
    debug_assert_ne!(children, []);
    if children.len() == 1 {
        return children[0].to_pawsh_layout_node(resolve_pane);
    }

    let primary_span = |node: &TmuxLayoutNode| -> f32 {
        let (w, h) = node.dimensions();
        let s = match direction {
            SplitDirection::Horizontal => f32::from(w.max(1)),
            SplitDirection::Vertical => f32::from(h.max(1)),
        };
        s.max(1.0)
    };

    let first_span = primary_span(&children[0]);
    let rest_span: f32 = children[1..].iter().map(primary_span).sum();
    let total = (first_span + rest_span).max(1.0);
    let ratio = (first_span / total).clamp(LayoutNode::MIN_RATIO, LayoutNode::MAX_RATIO);

    let first = children[0].to_pawsh_layout_node(resolve_pane);
    let second = fold_children(direction, &children[1..], resolve_pane);
    LayoutNode::Split {
        direction,
        ratio,
        first: Box::new(first),
        second: Box::new(second),
    }
}

/// Parses a native tmux layout descriptor such as
/// `bb62,159x48,0,0{79x48,0,0,1,79x48,80,0[79x24,80,0,2,79x23,80,25,3]}`
/// (with or without its 4-hex-digit checksum prefix).
pub fn parse_tmux_layout(raw: &str) -> Result<TmuxLayoutNode, TmuxLayoutError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(TmuxLayoutError::Empty);
    }

    // Strip optional 4-hex-digit checksum prefix (`xxxx,`).
    let mut start = 0usize;
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 5 && bytes[4] == b',' && bytes[..4].iter().all(u8::is_ascii_hexdigit) {
        start = 5;
    }

    let mut parser = LayoutCursor {
        src: trimmed,
        bytes,
        pos: start,
    };
    let node = parser.parse_node()?;
    if parser.pos != parser.bytes.len() {
        return Err(TmuxLayoutError::InvalidSyntax {
            offset: parser.pos,
            message: format!(
                "unexpected trailing characters '{}'",
                &trimmed[parser.pos..]
            ),
        });
    }
    Ok(node)
}

struct LayoutCursor<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl LayoutCursor<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), TmuxLayoutError> {
        match self.peek() {
            Some(b) if b == expected => {
                self.pos += 1;
                Ok(())
            }
            other => Err(TmuxLayoutError::InvalidSyntax {
                offset: self.pos,
                message: format!(
                    "expected '{}', got {:?}",
                    expected as char,
                    other.map(|c| c as char)
                ),
            }),
        }
    }

    fn parse_u32(&mut self) -> Result<u32, TmuxLayoutError> {
        let start = self.pos;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(TmuxLayoutError::InvalidSyntax {
                offset: start,
                message: "expected unsigned integer".to_string(),
            });
        }
        self.src[start..self.pos]
            .parse::<u32>()
            .map_err(|err| TmuxLayoutError::InvalidSyntax {
                offset: start,
                message: format!("invalid integer: {err}"),
            })
    }

    fn parse_node(&mut self) -> Result<TmuxLayoutNode, TmuxLayoutError> {
        let width = self.parse_u32()?.min(u32::from(u16::MAX)) as u16;
        self.expect_byte(b'x')?;
        let height = self.parse_u32()?.min(u32::from(u16::MAX)) as u16;
        self.expect_byte(b',')?;
        let x = self.parse_u32()?.min(u32::from(u16::MAX)) as u16;
        self.expect_byte(b',')?;
        let y = self.parse_u32()?.min(u32::from(u16::MAX)) as u16;

        match self.peek() {
            Some(b',') => {
                self.pos += 1;
                let pane_num = self.parse_u32()?;
                Ok(TmuxLayoutNode::Leaf {
                    width,
                    height,
                    x,
                    y,
                    pane_id: TmuxPaneId(pane_num),
                })
            }
            Some(b'{') => {
                self.pos += 1;
                let children = self.parse_children(b'}')?;
                Ok(TmuxLayoutNode::Horizontal {
                    width,
                    height,
                    x,
                    y,
                    children,
                })
            }
            Some(b'[') => {
                self.pos += 1;
                let children = self.parse_children(b']')?;
                Ok(TmuxLayoutNode::Vertical {
                    width,
                    height,
                    x,
                    y,
                    children,
                })
            }
            other => Err(TmuxLayoutError::InvalidSyntax {
                offset: self.pos,
                message: format!(
                    "expected ',', '{{', or '[', got {:?}",
                    other.map(|c| c as char)
                ),
            }),
        }
    }

    fn parse_children(&mut self, closing: u8) -> Result<Vec<TmuxLayoutNode>, TmuxLayoutError> {
        let mut children = Vec::new();
        loop {
            children.push(self.parse_node()?);
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b) if b == closing => {
                    self.pos += 1;
                    break;
                }
                other => {
                    return Err(TmuxLayoutError::InvalidSyntax {
                        offset: self.pos,
                        message: format!(
                            "expected ',' or '{}', got {:?}",
                            closing as char,
                            other.map(|c| c as char)
                        ),
                    });
                }
            }
        }
        if children.is_empty() {
            return Err(TmuxLayoutError::InvalidSyntax {
                offset: self.pos,
                message: "split container must contain at least one child".to_string(),
            });
        }
        Ok(children)
    }
}

/// Decodes tmux control-mode `\NNN` octal-escaped payloads into exact raw terminal bytes.
///
/// In `tmux -CC`, bytes `< 0x20`, backslash (`\134`), and optionally non-ASCII bytes are escaped
/// as a backslash followed by three octal digits (`0`..=`7`).
pub fn unescape_tmux_octal(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0usize;
    while i < input.len() {
        if input[i] == b'\\'
            && i + 3 < input.len()
            && is_octal(input[i + 1])
            && is_octal(input[i + 2])
            && is_octal(input[i + 3])
        {
            let d0 = input[i + 1] - b'0';
            let d1 = input[i + 2] - b'0';
            let d2 = input[i + 3] - b'0';
            let byte = ((u16::from(d0) << 6) | (u16::from(d1) << 3) | u16::from(d2)) as u8;
            out.push(byte);
            i += 4;
        } else {
            out.push(input[i]);
            i += 1;
        }
    }
    out
}

#[inline]
const fn is_octal(b: u8) -> bool {
    b >= b'0' && b <= b'7'
}

/// Structured protocol events emitted by [`TmuxControlParser`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TmuxEvent {
    /// Completed `%begin ...` .. `%end ...` or `%error ...` command response block.
    CommandResponse {
        timestamp: u64,
        command_number: u64,
        flags: u64,
        lines: Vec<String>,
        is_error: bool,
    },
    /// Raw terminal output bytes from `%output %<pane_id> <payload>`.
    Output {
        pane_id: TmuxPaneId,
        data: Vec<u8>,
    },
    /// Extended output from `%extended-output %<pane_id> <age_ms> : <payload>`.
    ExtendedOutput {
        pane_id: TmuxPaneId,
        age_ms: u64,
        data: Vec<u8>,
    },
    WindowAdd {
        window_id: TmuxWindowId,
    },
    WindowClose {
        window_id: TmuxWindowId,
    },
    UnlinkedWindowAdd {
        window_id: TmuxWindowId,
    },
    UnlinkedWindowClose {
        window_id: TmuxWindowId,
    },
    WindowRenamed {
        window_id: TmuxWindowId,
        name: String,
    },
    UnlinkedWindowRenamed {
        window_id: TmuxWindowId,
        name: String,
    },
    LayoutChange {
        window_id: TmuxWindowId,
        layout_raw: String,
        visible_layout_raw: Option<String>,
        flags: Option<String>,
        parsed_layout: Option<TmuxLayoutNode>,
    },
    SessionChanged {
        session_id: TmuxSessionId,
        name: String,
    },
    SessionsChanged,
    SessionRenamed {
        name: String,
    },
    ClientSessionChanged {
        client: String,
        session_id: TmuxSessionId,
        name: String,
    },
    WindowPaneChanged {
        window_id: TmuxWindowId,
        pane_id: TmuxPaneId,
    },
    Pause {
        pane_id: TmuxPaneId,
    },
    Continue {
        pane_id: TmuxPaneId,
    },
    Exit {
        reason: Option<String>,
    },
    UnknownNotification {
        line: String,
    },
}

struct PendingCommandBlock {
    timestamp: u64,
    command_number: u64,
    flags: u64,
    lines: Vec<String>,
}

/// Streaming, chunk-agnostic `tmux -CC` control-mode protocol parser.
///
/// Feed arbitrary byte chunks (from PTY or SSH stdout) via [`Self::feed`]; complete lines are
/// decoded immediately into [`TmuxEvent`]s while partial trailing lines stay buffered across calls.
#[derive(Default)]
pub struct TmuxControlParser {
    line_buf: Vec<u8>,
    in_block: Option<PendingCommandBlock>,
    dcs_stripped: bool,
}

impl TmuxControlParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds raw bytes from `tmux -CC` stdout and returns all completed [`TmuxEvent`]s.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<TmuxEvent> {
        let mut events = Vec::new();
        self.line_buf.extend_from_slice(chunk);

        // Strip leading tmux DCS control-mode introducer (`\x1bP1000p`) if present.
        if !self.dcs_stripped && self.line_buf.starts_with(b"\x1bP1000p") {
            self.line_buf.drain(..7);
            self.dcs_stripped = true;
        }

        while let Some(nl_pos) = self.line_buf.iter().position(|&b| b == b'\n') {
            let mut line: Vec<u8> = self.line_buf.drain(..=nl_pos).collect();
            // Pop `\n` and optional trailing `\r`.
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if let Some(ev) = self.process_line(&line) {
                events.push(ev);
            }
        }
        events
    }

    /// Flushes any trailing unterminated line (e.g. on EOF).
    pub fn flush(&mut self) -> Vec<TmuxEvent> {
        if self.line_buf.is_empty() {
            return Vec::new();
        }
        let mut line = std::mem::take(&mut self.line_buf);
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        self.process_line(&line).into_iter().collect()
    }

    fn process_line(&mut self, mut raw_line: &[u8]) -> Option<TmuxEvent> {
        // Strip leading DCS introducer or ST (`\x1b\\`) terminator occasionally attached to a line.
        if let Some(rest) = raw_line.strip_prefix(b"\x1bP1000p") {
            raw_line = rest;
            self.dcs_stripped = true;
        }
        if let Some(rest) = raw_line.strip_prefix(b"\x1b\\") {
            raw_line = rest;
        }
        if let Some(rest) = raw_line.strip_suffix(b"\x1b\\") {
            raw_line = rest;
        }
        if raw_line.is_empty() && self.in_block.is_none() {
            return None;
        }

        if let Some(ref mut block) = self.in_block {
            let line_str = String::from_utf8_lossy(raw_line);
            if let Some(header) = parse_block_marker(&line_str, "%end ")
                && header.1 == block.command_number
            {
                let finished = self.in_block.take()?;
                return Some(TmuxEvent::CommandResponse {
                    timestamp: finished.timestamp,
                    command_number: finished.command_number,
                    flags: finished.flags,
                    lines: finished.lines,
                    is_error: false,
                });
            }
            if let Some(header) = parse_block_marker(&line_str, "%error ")
                && header.1 == block.command_number
            {
                let finished = self.in_block.take()?;
                return Some(TmuxEvent::CommandResponse {
                    timestamp: finished.timestamp,
                    command_number: finished.command_number,
                    flags: finished.flags,
                    lines: finished.lines,
                    is_error: true,
                });
            }
            block.lines.push(line_str.into_owned());
            return None;
        }

        // Fast raw-byte paths for `%output` and `%extended-output` so binary bytes are never
        // mangled by lossy UTF-8 decoding before octal unescaping!
        if let Some(rest) = raw_line.strip_prefix(b"%output ") {
            return parse_output_bytes(rest);
        }
        if let Some(rest) = raw_line.strip_prefix(b"%extended-output ") {
            return parse_extended_output_bytes(rest);
        }

        let line = String::from_utf8_lossy(raw_line);

        if let Some((timestamp, command_number, flags)) = parse_block_marker(&line, "%begin ") {
            self.in_block = Some(PendingCommandBlock {
                timestamp,
                command_number,
                flags,
                lines: Vec::new(),
            });
            return None;
        }

        if let Some(rest) = line.strip_prefix("%window-add ") {
            return parse_window_id(rest.trim())
                .map(|window_id| TmuxEvent::WindowAdd { window_id });
        }
        if let Some(rest) = line.strip_prefix("%window-close ") {
            return parse_window_id(rest.trim())
                .map(|window_id| TmuxEvent::WindowClose { window_id });
        }
        if let Some(rest) = line.strip_prefix("%unlinked-window-add ") {
            return parse_window_id(rest.trim())
                .map(|window_id| TmuxEvent::UnlinkedWindowAdd { window_id });
        }
        if let Some(rest) = line.strip_prefix("%unlinked-window-close ") {
            return parse_window_id(rest.trim())
                .map(|window_id| TmuxEvent::UnlinkedWindowClose { window_id });
        }
        if let Some(rest) = line.strip_prefix("%window-renamed ") {
            let (id_part, name) = split_first_space(rest);
            return parse_window_id(id_part).map(|window_id| TmuxEvent::WindowRenamed {
                window_id,
                name: name.to_string(),
            });
        }
        if let Some(rest) = line.strip_prefix("%unlinked-window-renamed ") {
            let (id_part, name) = split_first_space(rest);
            return parse_window_id(id_part).map(|window_id| TmuxEvent::UnlinkedWindowRenamed {
                window_id,
                name: name.to_string(),
            });
        }
        if let Some(rest) = line.strip_prefix("%layout-change ") {
            let mut parts = rest.split_whitespace();
            let win_tok = parts.next()?;
            let window_id = parse_window_id(win_tok)?;
            let layout_raw = parts.next()?.to_string();
            let visible_layout_raw = parts.next().map(ToString::to_string);
            let flags = parts.next().map(ToString::to_string);
            let parsed_layout = parse_tmux_layout(&layout_raw).ok();
            return Some(TmuxEvent::LayoutChange {
                window_id,
                layout_raw,
                visible_layout_raw,
                flags,
                parsed_layout,
            });
        }
        if let Some(rest) = line.strip_prefix("%session-changed ") {
            let (id_part, name) = split_first_space(rest);
            return parse_session_id(id_part).map(|session_id| TmuxEvent::SessionChanged {
                session_id,
                name: name.to_string(),
            });
        }
        if line == "%sessions-changed" {
            return Some(TmuxEvent::SessionsChanged);
        }
        if let Some(rest) = line.strip_prefix("%session-renamed ") {
            return Some(TmuxEvent::SessionRenamed {
                name: rest.to_string(),
            });
        }
        if let Some(rest) = line.strip_prefix("%client-session-changed ") {
            let (client, after_client) = split_first_space(rest);
            let (id_part, name) = split_first_space(after_client);
            return parse_session_id(id_part).map(|session_id| TmuxEvent::ClientSessionChanged {
                client: client.to_string(),
                session_id,
                name: name.to_string(),
            });
        }
        if let Some(rest) = line.strip_prefix("%window-pane-changed ") {
            let mut parts = rest.split_whitespace();
            let window_id = parse_window_id(parts.next()?)?;
            let pane_id = parse_pane_id(parts.next()?)?;
            return Some(TmuxEvent::WindowPaneChanged { window_id, pane_id });
        }
        if let Some(rest) = line.strip_prefix("%pause ") {
            return parse_pane_id(rest.trim()).map(|pane_id| TmuxEvent::Pause { pane_id });
        }
        if let Some(rest) = line.strip_prefix("%continue ") {
            return parse_pane_id(rest.trim()).map(|pane_id| TmuxEvent::Continue { pane_id });
        }
        if line == "%exit" {
            return Some(TmuxEvent::Exit { reason: None });
        }
        if let Some(rest) = line.strip_prefix("%exit ") {
            let reason = rest.trim();
            return Some(TmuxEvent::Exit {
                reason: (!reason.is_empty()).then(|| reason.to_string()),
            });
        }

        Some(TmuxEvent::UnknownNotification {
            line: line.into_owned(),
        })
    }
}

fn parse_block_marker(line: &str, prefix: &str) -> Option<(u64, u64, u64)> {
    let rest = line.strip_prefix(prefix)?;
    let mut parts = rest.split_whitespace();
    let ts = parts.next()?.parse::<u64>().ok()?;
    let cmd_num = parts.next()?.parse::<u64>().ok()?;
    let flags = parts.next()?.parse::<u64>().ok()?;
    Some((ts, cmd_num, flags))
}

fn parse_output_bytes(rest: &[u8]) -> Option<TmuxEvent> {
    let sp = rest.iter().position(|&b| b == b' ')?;
    let pane_tok = std::str::from_utf8(&rest[..sp]).ok()?;
    let pane_id = parse_pane_id(pane_tok)?;
    let payload = &rest[sp + 1..];
    Some(TmuxEvent::Output {
        pane_id,
        data: unescape_tmux_octal(payload),
    })
}

fn parse_extended_output_bytes(rest: &[u8]) -> Option<TmuxEvent> {
    // Format: `%<pane_id> <age_ms> [future...] : <payload>`
    let sp1 = rest.iter().position(|&b| b == b' ')?;
    let pane_tok = std::str::from_utf8(&rest[..sp1]).ok()?;
    let pane_id = parse_pane_id(pane_tok)?;

    let after_pane = &rest[sp1 + 1..];
    let sp2 = after_pane.iter().position(|&b| b == b' ')?;
    let age_tok = std::str::from_utf8(&after_pane[..sp2]).ok()?;
    let age_ms = age_tok.parse::<u64>().ok()?;

    let after_age = &after_pane[sp2 + 1..];
    // Find ` : ` or leading `: ` separator before payload.
    let payload = if let Some(p) = after_age.strip_prefix(b": ") {
        p
    } else if let Some(idx) = find_subslice(after_age, b" : ") {
        &after_age[idx + 3..]
    } else if after_age == b":" {
        b""
    } else {
        return None;
    };

    Some(TmuxEvent::ExtendedOutput {
        pane_id,
        age_ms,
        data: unescape_tmux_octal(payload),
    })
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn split_first_space(s: &str) -> (&str, &str) {
    match s.find(' ') {
        Some(idx) => (&s[..idx], &s[idx + 1..]),
        None => (s, ""),
    }
}

pub fn parse_pane_id(raw: &str) -> Option<TmuxPaneId> {
    raw.strip_prefix('%')?.parse::<u32>().ok().map(TmuxPaneId)
}

pub fn parse_window_id(raw: &str) -> Option<TmuxWindowId> {
    raw.strip_prefix('@')?.parse::<u32>().ok().map(TmuxWindowId)
}

pub fn parse_session_id(raw: &str) -> Option<TmuxSessionId> {
    raw.strip_prefix('$')?
        .parse::<u32>()
        .ok()
        .map(TmuxSessionId)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn octal_unescape_handles_esc_crlf_backslash_and_utf8() {
        let escaped = br"\033[32mhello\033[0m\015\012path\134file \344\270\255\346\226\207";
        let raw = unescape_tmux_octal(escaped);
        assert_eq!(raw, "\x1b[32mhello\x1b[0m\r\npath\\file 中文".as_bytes());
        // Escaped backslash `\134` followed by `012` must decode to literal `\012`, NOT LF!
        assert_eq!(unescape_tmux_octal(br"\134012"), b"\\012");
        assert_eq!(unescape_tmux_octal(br"\000\377"), &[0x00, 0xFF]);
    }

    #[test]
    fn layout_parser_handles_single_pane_and_three_way_splits_with_accurate_bounds() {
        let single = parse_tmux_layout("c3a1,80x24,0,0,7").unwrap();
        assert_eq!(single.pane_ids(), vec![TmuxPaneId(7)]);

        // 3-column horizontal split: 40 + 40 + 80 = 160 columns
        let three_col =
            parse_tmux_layout("1234,160x40,0,0{40x40,0,0,1,40x40,41,0,2,80x40,82,0,3}").unwrap();
        let node = three_col.to_pawsh_layout_node(&mut |_| (PaneId::new(), SessionId::new()));
        let bounds = node.compute_bounds();
        assert_eq!(bounds.len(), 3);
        assert!((bounds[0].rect.width - 0.25).abs() < 0.01);
        assert!((bounds[1].rect.width - 0.25).abs() < 0.01);
        assert!((bounds[2].rect.width - 0.50).abs() < 0.01);

        // tmux 3.2+ extended-output with extra future field before ` : `
        let mut p = TmuxControlParser::new();
        let evs = p.feed(b"%extended-output %4 99 0 : ok\\012\n");
        assert_eq!(
            evs,
            vec![TmuxEvent::ExtendedOutput {
                pane_id: TmuxPaneId(4),
                age_ms: 99,
                data: b"ok\n".to_vec(),
            }]
        );
    }

    #[test]
    fn layout_parser_converts_nested_horizontal_and_vertical_splits_to_layout_node() {
        let raw = "bb62,159x48,0,0{79x48,0,0,1,79x48,80,0[79x24,80,0,2,79x23,80,25,3]}";
        let ast = parse_tmux_layout(raw).unwrap();
        assert_eq!(
            ast.pane_ids(),
            vec![TmuxPaneId(1), TmuxPaneId(2), TmuxPaneId(3)]
        );

        let mut map = std::collections::HashMap::new();
        let node = ast.to_pawsh_layout_node(&mut |tmux_id| {
            *map.entry(tmux_id)
                .or_insert_with(|| (PaneId::new(), SessionId::new()))
        });
        assert_eq!(node.pane_count(), 3);

        match &node {
            LayoutNode::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                assert_eq!(*direction, SplitDirection::Horizontal);
                assert!((*ratio - 0.5).abs() < 0.02);
                assert!(matches!(**first, LayoutNode::Leaf { .. }));
                match second.as_ref() {
                    LayoutNode::Split {
                        direction: d2,
                        ratio: r2,
                        first: f2,
                        second: s2,
                    } => {
                        assert_eq!(*d2, SplitDirection::Vertical);
                        // 24 / (24 + 23) = 0.5106
                        assert!((*r2 - (24.0 / 47.0)).abs() < 0.01);
                        assert!(matches!(**f2, LayoutNode::Leaf { .. }));
                        assert!(matches!(**s2, LayoutNode::Leaf { .. }));
                    }
                    LayoutNode::Leaf { .. } => panic!("expected vertical split"),
                }
            }
            LayoutNode::Leaf { .. } => panic!("expected horizontal root split"),
        }
    }

    #[test]
    fn streaming_parser_handles_byte_by_byte_split_chunks_and_all_notifications() {
        let stream = concat!(
            "\x1bP1000p",
            "%session-changed $0 work\n",
            "%window-add @1\n",
            "%window-renamed @1 editor\n",
            "%layout-change @1 bb62,159x48,0,0{79x48,0,0,1,79x48,80,0[79x24,80,0,2,79x23,80,25,3]} bb62,159x48,0,0{79x48,0,0,1,79x48,80,0[79x24,80,0,2,79x23,80,25,3]} *\n",
            "%begin 1700000001 42 1\n",
            "@1 editor\n",
            "%end 1700000001 42 1\n",
            "%begin 1700000002 43 1\n",
            "can't find pane: %99\n",
            "%error 1700000002 43 1\n",
            "%output %1 \\033[1mOK\\033[0m\\015\\012\n",
            "%extended-output %2 15 : hi\\012\n",
            "%pause %2\n",
            "%continue %2\n",
            "%unlinked-window-add @9\n",
            "%client-session-changed /dev/pts/3 $0 work\n",
            "%sessions-changed\n",
            "%window-close @1\n",
            "%exit detached\n"
        );

        let mut parser = TmuxControlParser::new();
        let mut all = Vec::new();
        // Feed 3 bytes at a time to verify arbitrary chunk boundary reassembly.
        for chunk in stream.as_bytes().chunks(3) {
            all.extend(parser.feed(chunk));
        }

        assert_eq!(all.len(), 15);
        assert_eq!(
            all[0],
            TmuxEvent::SessionChanged {
                session_id: TmuxSessionId(0),
                name: "work".to_string()
            }
        );
        assert_eq!(
            all[1],
            TmuxEvent::WindowAdd {
                window_id: TmuxWindowId(1)
            }
        );
        assert_eq!(
            all[2],
            TmuxEvent::WindowRenamed {
                window_id: TmuxWindowId(1),
                name: "editor".to_string()
            }
        );
        assert!(matches!(
            &all[3],
            TmuxEvent::LayoutChange {
                window_id: TmuxWindowId(1),
                parsed_layout: Some(_),
                flags: Some(f),
                ..
            } if f == "*"
        ));
        assert_eq!(
            all[4],
            TmuxEvent::CommandResponse {
                timestamp: 1700000001,
                command_number: 42,
                flags: 1,
                lines: vec!["@1 editor".to_string()],
                is_error: false,
            }
        );
        assert_eq!(
            all[5],
            TmuxEvent::CommandResponse {
                timestamp: 1700000002,
                command_number: 43,
                flags: 1,
                lines: vec!["can't find pane: %99".to_string()],
                is_error: true,
            }
        );
        assert_eq!(
            all[6],
            TmuxEvent::Output {
                pane_id: TmuxPaneId(1),
                data: b"\x1b[1mOK\x1b[0m\r\n".to_vec(),
            }
        );
        assert_eq!(
            all[7],
            TmuxEvent::ExtendedOutput {
                pane_id: TmuxPaneId(2),
                age_ms: 15,
                data: b"hi\n".to_vec(),
            }
        );
        assert_eq!(
            all[8],
            TmuxEvent::Pause {
                pane_id: TmuxPaneId(2)
            }
        );
        assert_eq!(
            all[9],
            TmuxEvent::Continue {
                pane_id: TmuxPaneId(2)
            }
        );
        assert_eq!(
            all[10],
            TmuxEvent::UnlinkedWindowAdd {
                window_id: TmuxWindowId(9)
            }
        );
        assert_eq!(
            all[11],
            TmuxEvent::ClientSessionChanged {
                client: "/dev/pts/3".to_string(),
                session_id: TmuxSessionId(0),
                name: "work".to_string(),
            }
        );
        assert_eq!(all[12], TmuxEvent::SessionsChanged);
        assert_eq!(
            all[13],
            TmuxEvent::WindowClose {
                window_id: TmuxWindowId(1)
            }
        );
        assert_eq!(
            all[14],
            TmuxEvent::Exit {
                reason: Some("detached".to_string())
            }
        );
    }
}
