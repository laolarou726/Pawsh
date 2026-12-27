//! Streaming `<think>...</think>` / `<thinking>...</thinking>` state machine and strict
//! reasoning-block stripping for `pawsh.ai`.
//!
//! Guarantees:
//! - Handles arbitrary chunk boundaries — including 1-byte splits, partial tags (`<th` + `ink>`,
//!   `</th` + `ink>`), multi-byte UTF-8 text adjacent to tags, and case-insensitive tag names.
//! - Unclosed `<think>` / `<thinking>` blocks (e.g. when a user clicks **Stop** mid-reasoning)
//!   flush strictly into `reasoning`, **never** into `visible`.
//! - [`strip_reasoning_blocks`] NEVER returns raw `<think>` content even when the entire input
//!   was reasoning-only, ensuring thought tokens can NEVER leak into extracted or inserted shell
//!   commands.

use std::borrow::Cow;

const OPEN_THINK: &str = "<think>";
const CLOSE_THINK: &str = "</think>";
const OPEN_THINKING: &str = "<thinking>";
const CLOSE_THINKING: &str = "</thinking>";

/// Output emitted by feeding a text or reasoning chunk into [`ThinkStreamParser`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThinkingSplit {
    /// Visible assistant output (guaranteed free of `<think>` / `<thinking>` blocks).
    pub visible: String,
    /// Extracted reasoning / chain-of-thought text.
    pub reasoning: String,
}

impl ThinkingSplit {
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.visible.is_empty() && self.reasoning.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseTag {
    Think,
    Thinking,
}

impl CloseTag {
    #[inline]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Think => CLOSE_THINK,
            Self::Thinking => CLOSE_THINKING,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ThinkParseMode {
    #[default]
    Normal,
    InTag(CloseTag),
}

/// Incremental state machine separating inline `<think>...</think>` and `<thinking>...</thinking>`
/// reasoning blocks from visible assistant text across arbitrary TCP/SSE chunk splits.
#[derive(Clone, Debug, Default)]
pub struct ThinkStreamParser {
    mode: ThinkParseMode,
    pending: String,
    saw_reasoning: bool,
}

impl ThinkStreamParser {
    pub const fn new() -> Self {
        Self {
            mode: ThinkParseMode::Normal,
            pending: String::new(),
            saw_reasoning: false,
        }
    }

    /// Returns `true` when the parser is currently inside an unclosed `<think>` / `<thinking>` tag.
    #[inline]
    pub const fn is_in_thinking(&self) -> bool {
        matches!(self.mode, ThinkParseMode::InTag(_))
    }

    /// Returns `true` if any reasoning text (inline or structured) has been observed.
    #[inline]
    pub const fn saw_reasoning(&self) -> bool {
        self.saw_reasoning
    }

    /// Feeds a structured provider reasoning delta (e.g. Anthropic `thinking_delta`, OpenAI-compat
    /// `reasoning_content`, Gemini `thought: true`, Ollama `message.thinking`) directly into
    /// `reasoning` without altering inline tag state.
    pub fn push_reasoning(&mut self, chunk: &str) -> ThinkingSplit {
        if chunk.is_empty() {
            return ThinkingSplit::default();
        }
        self.saw_reasoning = true;
        ThinkingSplit {
            visible: String::new(),
            reasoning: chunk.to_string(),
        }
    }

    /// Feeds a visible text chunk that may contain inline `<think>` / `<thinking>` tags split
    /// across arbitrary chunk boundaries.
    pub fn push_text(&mut self, chunk: &str) -> ThinkingSplit {
        if chunk.is_empty() {
            return ThinkingSplit::default();
        }

        // Fast path: no buffered partial tag and no `<` in the incoming chunk.
        if self.pending.is_empty() && !chunk.contains('<') {
            return match self.mode {
                ThinkParseMode::Normal => ThinkingSplit {
                    visible: chunk.to_string(),
                    reasoning: String::new(),
                },
                ThinkParseMode::InTag(_) => {
                    self.saw_reasoning = true;
                    ThinkingSplit {
                        visible: String::new(),
                        reasoning: chunk.to_string(),
                    }
                }
            };
        }

        let buf = if self.pending.is_empty() {
            Cow::Borrowed(chunk)
        } else {
            let mut combined = std::mem::take(&mut self.pending);
            combined.push_str(chunk);
            Cow::Owned(combined)
        };

        let mut split = ThinkingSplit::default();
        let bytes = buf.as_bytes();
        let mut cursor = 0usize;

        while cursor < bytes.len() {
            match self.mode {
                ThinkParseMode::Normal => {
                    let rem = &buf[cursor..];
                    let Some(lt_rel) = rem.find('<') else {
                        split.visible.push_str(rem);
                        break;
                    };
                    if lt_rel > 0 {
                        split.visible.push_str(&rem[..lt_rel]);
                        cursor += lt_rel;
                    }
                    let tail = &buf[cursor..];
                    if starts_with_ascii_ci(tail, OPEN_THINK) {
                        cursor += OPEN_THINK.len();
                        self.mode = ThinkParseMode::InTag(CloseTag::Think);
                    } else if starts_with_ascii_ci(tail, OPEN_THINKING) {
                        cursor += OPEN_THINKING.len();
                        self.mode = ThinkParseMode::InTag(CloseTag::Thinking);
                    } else if starts_with_ascii_ci(tail, CLOSE_THINK) {
                        // Orphan closing tag: strip rather than leaking into visible commands.
                        cursor += CLOSE_THINK.len();
                    } else if starts_with_ascii_ci(tail, CLOSE_THINKING) {
                        cursor += CLOSE_THINKING.len();
                    } else if is_strict_prefix_of_any_tag(tail) {
                        self.pending.push_str(tail);
                        break;
                    } else {
                        split.visible.push('<');
                        cursor += 1;
                    }
                }
                ThinkParseMode::InTag(close_tag) => {
                    let close = close_tag.as_str();
                    let rem = &buf[cursor..];
                    let Some(lt_rel) = rem.find('<') else {
                        split.reasoning.push_str(rem);
                        break;
                    };
                    if lt_rel > 0 {
                        split.reasoning.push_str(&rem[..lt_rel]);
                        cursor += lt_rel;
                    }
                    let tail = &buf[cursor..];
                    if starts_with_ascii_ci(tail, close) {
                        cursor += close.len();
                        self.mode = ThinkParseMode::Normal;
                    } else if is_strict_ascii_ci_prefix(tail, close) {
                        self.pending.push_str(tail);
                        break;
                    } else {
                        split.reasoning.push('<');
                        cursor += 1;
                    }
                }
            }
        }

        if !split.reasoning.is_empty() {
            self.saw_reasoning = true;
        }
        split
    }

    /// Flushes any buffered partial-tag suffix at EOF or cancellation.
    ///
    /// If cancelled inside an unclosed `<think>` / `<thinking>` block, buffered characters are
    /// flushed strictly into `reasoning` — NEVER into `visible`.
    pub fn finish(&mut self) -> ThinkingSplit {
        if self.pending.is_empty() {
            return ThinkingSplit::default();
        }
        let leftover = std::mem::take(&mut self.pending);
        match self.mode {
            ThinkParseMode::Normal => ThinkingSplit {
                visible: leftover,
                reasoning: String::new(),
            },
            ThinkParseMode::InTag(_) => ThinkingSplit {
                visible: String::new(),
                reasoning: leftover,
            },
        }
    }
}

/// Strictly removes all `<think>...</think>` and `<thinking>...</thinking>` blocks (including
/// unclosed blocks and orphan closing tags) from `raw`.
///
/// Unlike lenient implementations, this function returns `""` when the entire input consists of
/// reasoning content so thought text can NEVER leak into extracted or inserted shell commands.
pub fn strip_reasoning_blocks(raw: &str) -> Cow<'_, str> {
    if !might_contain_think_tag(raw) {
        return Cow::Borrowed(raw);
    }
    let split = split_reasoning_blocks(raw);
    Cow::Owned(split.visible.trim().to_string())
}

/// Splits `raw` into `(visible, reasoning)` by extracting all `<think>` / `<thinking>` blocks.
pub fn split_reasoning_blocks(raw: &str) -> ThinkingSplit {
    let mut parser = ThinkStreamParser::new();
    let mut out = parser.push_text(raw);
    let tail = parser.finish();
    out.visible.push_str(&tail.visible);
    out.reasoning.push_str(&tail.reasoning);
    out
}

#[inline]
fn starts_with_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    haystack
        .as_bytes()
        .get(..needle_lower.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(needle_lower.as_bytes()))
}

#[inline]
fn is_strict_ascii_ci_prefix(candidate: &str, target_lower: &str) -> bool {
    !candidate.is_empty()
        && candidate.len() < target_lower.len()
        && target_lower.as_bytes()[..candidate.len()].eq_ignore_ascii_case(candidate.as_bytes())
}

#[inline]
fn is_strict_prefix_of_any_tag(candidate: &str) -> bool {
    is_strict_ascii_ci_prefix(candidate, OPEN_THINK)
        || is_strict_ascii_ci_prefix(candidate, OPEN_THINKING)
        || is_strict_ascii_ci_prefix(candidate, CLOSE_THINK)
        || is_strict_ascii_ci_prefix(candidate, CLOSE_THINKING)
}

fn might_contain_think_tag(raw: &str) -> bool {
    if !raw.contains('<') {
        return false;
    }
    let lower = raw.to_ascii_lowercase();
    lower.contains(OPEN_THINK)
        || lower.contains(OPEN_THINKING)
        || lower.contains(CLOSE_THINK)
        || lower.contains(CLOSE_THINKING)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_think_tags_across_single_char_and_partial_tag_boundaries() {
        let input = "prefix <think>step 1: check <port> & 中文</think>{\"command\":\"ls -la\"}";

        // Feed 1 UTF-8 char at a time (worst-case partial tag split: '<', 't', 'h', 'i', 'n', 'k', '>')
        let mut parser = ThinkStreamParser::new();
        let mut visible = String::new();
        let mut reasoning = String::new();
        for ch in input.chars() {
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            let split = parser.push_text(s);
            visible.push_str(&split.visible);
            reasoning.push_str(&split.reasoning);
        }
        let tail = parser.finish();
        visible.push_str(&tail.visible);
        reasoning.push_str(&tail.reasoning);

        assert!(!parser.is_in_thinking());
        assert_eq!(reasoning, "step 1: check <port> & 中文");
        assert_eq!(visible, "prefix {\"command\":\"ls -la\"}");
    }

    #[test]
    fn handles_case_insensitive_thinking_tags_and_multiple_blocks() {
        let chunks = [
            "<TH",
            "INK>first thought</TH",
            "INK>cmd1 && ",
            "<Think",
            "ing>second thought</think",
            "ing>cmd2",
        ];
        let mut parser = ThinkStreamParser::new();
        let mut visible = String::new();
        let mut reasoning = String::new();
        for c in chunks {
            let s = parser.push_text(c);
            visible.push_str(&s.visible);
            reasoning.push_str(&s.reasoning);
        }
        let tail = parser.finish();
        visible.push_str(&tail.visible);
        reasoning.push_str(&tail.reasoning);

        assert_eq!(reasoning, "first thoughtsecond thought");
        assert_eq!(visible, "cmd1 && cmd2");
    }

    #[test]
    fn unclosed_think_block_on_cancel_never_leaks_into_visible() {
        let mut parser = ThinkStreamParser::new();
        let s1 = parser.push_text("<think>maybe run rm -rf /? </th");
        assert_eq!(s1.visible, "");
        assert_eq!(s1.reasoning, "maybe run rm -rf /? ");
        assert!(parser.is_in_thinking());
        assert!(parser.saw_reasoning());

        // Simulate user pressing Stop before </think> arrives.
        let flushed = parser.finish();
        assert_eq!(
            flushed.visible, "",
            "unclosed think buffer must NEVER leak into visible"
        );
        assert_eq!(flushed.reasoning, "</th");

        // Static strip_reasoning_blocks MUST return empty string, never the raw unclosed block!
        assert_eq!(
            strip_reasoning_blocks("<think>rm -rf / because reasons"),
            ""
        );
        assert_eq!(strip_reasoning_blocks("<think>rm -rf /</think>"), "");
    }

    #[test]
    fn preserves_shell_angle_brackets_and_redirections_outside_think_tags() {
        let cmd = "cat < input.txt | grep '<tag>' && cat <<EOF\nhello < world\nEOF";
        let mut parser = ThinkStreamParser::new();
        let mut visible = String::new();
        let mut reasoning = String::new();
        for ch in cmd.chars() {
            let mut b = [0u8; 4];
            let s = parser.push_text(ch.encode_utf8(&mut b));
            visible.push_str(&s.visible);
            reasoning.push_str(&s.reasoning);
        }
        let tail = parser.finish();
        visible.push_str(&tail.visible);
        reasoning.push_str(&tail.reasoning);

        assert_eq!(reasoning, "");
        assert_eq!(visible, cmd);
        assert_eq!(strip_reasoning_blocks(cmd), cmd);
    }

    #[test]
    fn strips_orphan_closing_think_tag_without_leaking() {
        assert_eq!(strip_reasoning_blocks("ls -la</think>"), "ls -la");
        assert_eq!(
            strip_reasoning_blocks("</thinking>git status"),
            "git status"
        );
    }
}
