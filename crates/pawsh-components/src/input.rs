//! Interactive single-line text, search, and masked secret input controls with full
//! selection, mouse drag-select, clipboard shortcuts (`Ctrl/Cmd + C/V/X/A`), word navigation,
//! horizontal scroll-to-caret, policy-aware focus halos, and caret breathing/blinking.
//!
//! - [`TextEditState`]: reusable UTF-8/CJK-safe editing state holding text, caret byte offset,
//!   and optional selection anchor, with [`TextEditState::handle_keystroke`] supporting native
//!   clipboard (`Ctrl/Cmd+C/V/X/A`), `Shift+Arrows`/`Home`/`End`, word-jump/delete, single-line
//!   insertion, optional character filtering, and masked-secret copy protection.
//! - [`TextInput`], [`SearchInput`], [`SecretInput`]: interactive GPUI controls powered by a
//!   shaped-text element (`window.text_system().shape_line`) supporting click-to-caret,
//!   Shift+click extend, double-click word select, triple-click select-all, window-tracked
//!   drag-select with horizontal auto-scroll, and selection highlight painting.

use crate::a11y::{A11yProps, ComponentA11yRole, FocusableControl, apply_outline_focus_ring};
use crate::button::{ButtonVariant, IconButton};
use crate::icon::{IconSource, render_svg_icon};
use crate::tokens::{
    ClickHandler, ComponentTheme, ControlSize, WhenExt, element_group_name, resolve_motion, ui_rem,
};
use gpui_kit::{
    AnyElement, App, Bounds, ClipboardItem, ContentMask, CursorStyle, DispatchPhase, Element,
    ElementId, FocusHandle, FontWeight, GlobalElementId, Hitbox, HitboxBehavior,
    InspectorElementId, InteractiveElement, IntoElement, Keystroke, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, RenderOnce, ShapedLine,
    SharedString, Style, Styled, Task, TextAlign, TextRun, Window, div, fill, point, px, relative,
    size,
};
use pawsh_motion::{
    MotionChannel, MotionExt, MotionPolicy, MotionTokens, SpringPreset, TransitionPreset,
    cursor_breathing_opacity, lerp_hsla, with_hover_motion, with_motion_value,
};
use std::cell::Cell;
use std::ops::Range;
use std::panic::Location;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Callback invoked when mouse interaction changes a text input's `(selection_anchor, cursor)`
/// UTF-8 byte offsets in the source string.
pub type TextSelectionHandler = Rc<dyn Fn(Option<usize>, usize, &mut Window, &mut App)>;

/// Outcome returned by [`TextEditState::handle_keystroke`] and
/// [`TextEditState::handle_keystroke_with_filter`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextEditOutcome {
    /// Keystroke was not handled by single-line text editing (e.g. `Escape`, `Enter`, `Tab`, `Up`/`Down`).
    Ignored,
    /// Caret/selection moved or clipboard copy occurred without mutating text; caller should repaint.
    SelectionChanged,
    /// Text content changed (insert/paste/cut/backspace/delete); caller should sync/persist and repaint.
    TextChanged,
}

impl TextEditOutcome {
    /// Returns `true` when the keystroke was consumed by the text input.
    #[inline]
    #[must_use]
    pub const fn is_handled(self) -> bool {
        !matches!(self, Self::Ignored)
    }

    /// Returns `true` when the underlying text buffer changed.
    #[inline]
    #[must_use]
    pub const fn text_changed(self) -> bool {
        matches!(self, Self::TextChanged)
    }
}

#[inline]
fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[inline]
fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let clamped = clamp_char_boundary(s, idx);
    if clamped == 0 {
        return 0;
    }
    s[..clamped]
        .char_indices()
        .next_back()
        .map_or(0, |(pos, _)| pos)
}

#[inline]
fn next_char_boundary(s: &str, idx: usize) -> usize {
    let clamped = clamp_char_boundary(s, idx);
    if clamped >= s.len() {
        return s.len();
    }
    s[clamped..]
        .chars()
        .next()
        .map_or(s.len(), |ch| clamped + ch.len_utf8())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Whitespace,
    Punct,
}

#[inline]
fn char_class(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Whitespace
    } else if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

/// Computes the `(start, end)` UTF-8 byte range of the word/token surrounding `byte_idx`.
#[must_use]
pub fn word_range_at(s: &str, byte_idx: usize) -> (usize, usize) {
    if s.is_empty() {
        return (0, 0);
    }
    let idx = clamp_char_boundary(s, byte_idx);
    let pivot_pos = if idx < s.len() {
        idx
    } else {
        prev_char_boundary(s, idx)
    };
    let Some(pivot_ch) = s[pivot_pos..].chars().next() else {
        return (idx, idx);
    };
    let target_class = char_class(pivot_ch);

    let mut start = pivot_pos;
    for (pos, ch) in s[..pivot_pos].char_indices().rev() {
        if char_class(ch) == target_class {
            start = pos;
        } else {
            break;
        }
    }

    let mut end = pivot_pos + pivot_ch.len_utf8();
    for (rel, ch) in s[end..].char_indices() {
        if char_class(ch) == target_class {
            end = pivot_pos + pivot_ch.len_utf8() + rel + ch.len_utf8();
        } else {
            break;
        }
    }
    (start, end)
}

fn prev_word_boundary(s: &str, byte_idx: usize) -> usize {
    let mut pos = clamp_char_boundary(s, byte_idx);
    if pos == 0 {
        return 0;
    }
    // Skip any whitespace immediately to the left.
    while pos > 0 {
        let prev = prev_char_boundary(s, pos);
        let ch = s[prev..pos].chars().next().unwrap_or(' ');
        if ch.is_whitespace() {
            pos = prev;
        } else {
            break;
        }
    }
    if pos == 0 {
        return 0;
    }
    // Skip contiguous characters of the same class (word or punctuation).
    let prev = prev_char_boundary(s, pos);
    let cls = char_class(s[prev..pos].chars().next().unwrap_or(' '));
    pos = prev;
    while pos > 0 {
        let p = prev_char_boundary(s, pos);
        let ch = s[p..pos].chars().next().unwrap_or(' ');
        if char_class(ch) == cls {
            pos = p;
        } else {
            break;
        }
    }
    pos
}

fn next_word_boundary(s: &str, byte_idx: usize) -> usize {
    let len = s.len();
    let mut pos = clamp_char_boundary(s, byte_idx);
    if pos >= len {
        return len;
    }
    // Skip leading whitespace.
    while pos < len {
        let ch = s[pos..].chars().next().unwrap_or(' ');
        if ch.is_whitespace() {
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
    if pos >= len {
        return len;
    }
    // Skip contiguous characters of the same class.
    let first = s[pos..].chars().next().unwrap_or(' ');
    let cls = char_class(first);
    pos += first.len_utf8();
    while pos < len {
        let ch = s[pos..].chars().next().unwrap_or(' ');
        if char_class(ch) == cls {
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
    pos
}

#[inline]
fn is_valid_single_line_char(ch: char) -> bool {
    !matches!(ch, '\r' | '\n') && !ch.is_control()
}

/// Reusable UTF-8/CJK-safe single-line text editing state with caret offset, selection anchor,
/// word navigation, and native clipboard shortcut handling (`Ctrl/Cmd + C/V/X/A`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextEditState {
    text: String,
    cursor: usize,
    selection_anchor: Option<usize>,
}

impl TextEditState {
    /// Creates a new [`TextEditState`] initialized with `text` and caret placed at the end.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self {
            text,
            cursor,
            selection_anchor: None,
        }
    }

    /// Returns the full text buffer.
    #[inline]
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Alias for [`Self::text`].
    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Returns `true` when the text buffer is empty.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Returns the byte length of the text buffer.
    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// Returns the active caret UTF-8 byte offset (`0..=self.len()`).
    #[inline]
    #[must_use]
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Returns the selection anchor UTF-8 byte offset when a non-empty selection is active.
    #[inline]
    #[must_use]
    pub fn selection_anchor(&self) -> Option<usize> {
        self.selection_anchor.filter(|&a| a != self.cursor)
    }

    /// Returns the ordered non-empty selection byte range `start..end`, if any.
    #[inline]
    #[must_use]
    pub fn selection_range(&self) -> Option<Range<usize>> {
        let anchor = self.selection_anchor()?;
        let (start, end) = if anchor < self.cursor {
            (anchor, self.cursor)
        } else {
            (self.cursor, anchor)
        };
        (start < end).then_some(start..end)
    }

    /// Returns `true` when a non-empty text range is currently selected.
    #[inline]
    #[must_use]
    pub fn has_selection(&self) -> bool {
        self.selection_range().is_some()
    }

    /// Returns the currently selected slice, if any.
    #[inline]
    #[must_use]
    pub fn selected_text(&self) -> Option<&str> {
        let range = self.selection_range()?;
        self.text.get(range)
    }

    /// Splits text around the active caret offset as `(before, after)`.
    #[inline]
    #[must_use]
    pub fn cursor_split(&self) -> (&str, &str) {
        let idx = clamp_char_boundary(&self.text, self.cursor);
        self.text.split_at(idx)
    }

    /// Replaces the text buffer, places the caret at the end, and clears any selection.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cursor = self.text.len();
        self.selection_anchor = None;
    }

    /// Synchronizes the text buffer from an external source if changed, clamping cursor/selection.
    pub fn sync_text(&mut self, text: &str) {
        if self.text != text {
            self.text.clear();
            self.text.push_str(text);
            self.cursor = clamp_char_boundary(&self.text, self.cursor);
            self.selection_anchor = self
                .selection_anchor
                .map(|a| clamp_char_boundary(&self.text, a))
                .filter(|&a| a != self.cursor);
        }
    }

    /// Clears text, resets caret to `0`, and clears selection.
    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.selection_anchor = None;
    }

    /// Securely wipes the underlying heap string buffer in place with [`zeroize::Zeroize`],
    /// releases its allocation, and resets caret and selection state.
    ///
    /// Use this for password/secret inputs (`SecretInput`) on submit, cancel, modal close, and `Drop`
    /// so plaintext credential bytes never linger in heap memory.
    pub fn zeroize_and_clear(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.text);
        self.text.shrink_to_fit();
        self.cursor = 0;
        self.selection_anchor = None;
    }

    /// Sets explicit `(anchor, cursor)` byte offsets, snapping to valid UTF-8 char boundaries.
    pub fn set_selection(&mut self, anchor: Option<usize>, cursor: usize) {
        self.cursor = clamp_char_boundary(&self.text, cursor);
        self.selection_anchor = anchor
            .map(|a| clamp_char_boundary(&self.text, a))
            .filter(|&a| a != self.cursor);
    }

    /// Moves the caret to `byte_idx`, optionally extending the selection from the current position.
    pub fn set_cursor(&mut self, byte_idx: usize, extend_selection: bool) {
        let target = clamp_char_boundary(&self.text, byte_idx);
        if extend_selection {
            let anchor = self.selection_anchor.unwrap_or(self.cursor);
            self.cursor = target;
            self.selection_anchor = (anchor != target).then_some(anchor);
        } else {
            self.cursor = target;
            self.selection_anchor = None;
        }
    }

    /// Selects the entire buffer (`0..len`).
    pub fn select_all(&mut self) {
        if self.text.is_empty() {
            self.cursor = 0;
            self.selection_anchor = None;
        } else {
            self.selection_anchor = Some(0);
            self.cursor = self.text.len();
        }
    }

    /// Collapses any active selection onto the active caret position.
    pub fn collapse_selection(&mut self) {
        self.selection_anchor = None;
    }

    /// Selects the word/token surrounding `byte_idx`.
    pub fn select_word_at(&mut self, byte_idx: usize) {
        let (start, end) = word_range_at(&self.text, byte_idx);
        self.set_selection((start != end).then_some(start), end);
    }

    /// Moves caret left by one character or word; returns `true` if caret/selection changed.
    pub fn move_left(&mut self, extend: bool, by_word: bool) -> bool {
        let prev = (self.selection_anchor, self.cursor);
        if !extend
            && !by_word
            && let Some(range) = self.selection_range()
        {
            self.cursor = range.start;
            self.selection_anchor = None;
        } else {
            let target = if by_word {
                prev_word_boundary(&self.text, self.cursor)
            } else {
                prev_char_boundary(&self.text, self.cursor)
            };
            self.set_cursor(target, extend);
        }
        (self.selection_anchor, self.cursor) != prev
    }

    /// Moves caret right by one character or word; returns `true` if caret/selection changed.
    pub fn move_right(&mut self, extend: bool, by_word: bool) -> bool {
        let prev = (self.selection_anchor, self.cursor);
        if !extend
            && !by_word
            && let Some(range) = self.selection_range()
        {
            self.cursor = range.end;
            self.selection_anchor = None;
        } else {
            let target = if by_word {
                next_word_boundary(&self.text, self.cursor)
            } else {
                next_char_boundary(&self.text, self.cursor)
            };
            self.set_cursor(target, extend);
        }
        (self.selection_anchor, self.cursor) != prev
    }

    /// Moves caret to start (`0`), optionally extending selection.
    pub fn move_home(&mut self, extend: bool) -> bool {
        let prev = (self.selection_anchor, self.cursor);
        self.set_cursor(0, extend);
        (self.selection_anchor, self.cursor) != prev
    }

    /// Moves caret to end (`len`), optionally extending selection.
    pub fn move_end(&mut self, extend: bool) -> bool {
        let prev = (self.selection_anchor, self.cursor);
        self.set_cursor(self.text.len(), extend);
        (self.selection_anchor, self.cursor) != prev
    }

    /// Deletes the active selection if present; returns `true` if text was removed.
    pub fn delete_selection(&mut self) -> bool {
        let Some(range) = self.selection_range() else {
            return false;
        };
        self.text.replace_range(range.clone(), "");
        self.cursor = range.start;
        self.selection_anchor = None;
        true
    }

    /// Inserts `s` verbatim at the caret (replacing any active selection).
    pub fn insert_str(&mut self, s: &str) -> bool {
        if s.is_empty() {
            return false;
        }
        if let Some(range) = self.selection_range() {
            self.text.replace_range(range.clone(), s);
            self.cursor = range.start + s.len();
            self.selection_anchor = None;
        } else {
            let idx = clamp_char_boundary(&self.text, self.cursor);
            self.text.insert_str(idx, s);
            self.cursor = idx + s.len();
        }
        true
    }

    /// Inserts single-line sanitized text (stripping `\r`, `\n`, and control characters),
    /// replacing any active selection.
    pub fn insert_single_line(&mut self, s: &str) -> bool {
        self.insert_filtered(s, is_valid_single_line_char)
    }

    /// Inserts characters from `s` matching `filter` (also excluding `\r`, `\n`, and control chars),
    /// replacing any active selection.
    pub fn insert_filtered(&mut self, s: &str, mut filter: impl FnMut(char) -> bool) -> bool {
        let cleaned: String = s
            .chars()
            .filter(|&ch| is_valid_single_line_char(ch) && filter(ch))
            .collect();
        if cleaned.is_empty() {
            return false;
        }
        self.insert_str(&cleaned)
    }

    /// Deletes active selection, or the character immediately preceding the caret.
    pub fn backspace(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let prev = prev_char_boundary(&self.text, self.cursor);
        self.text.replace_range(prev..self.cursor, "");
        self.cursor = prev;
        true
    }

    /// Deletes active selection, or the character immediately following the caret.
    pub fn delete(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.cursor >= self.text.len() {
            return false;
        }
        let next = next_char_boundary(&self.text, self.cursor);
        self.text.replace_range(self.cursor..next, "");
        true
    }

    /// Deletes active selection, or the word preceding the caret (`Ctrl+Backspace` / `Alt+Backspace`).
    pub fn delete_word_backward(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        let prev = prev_word_boundary(&self.text, self.cursor);
        self.text.replace_range(prev..self.cursor, "");
        self.cursor = prev;
        true
    }

    /// Deletes active selection, or from caret back to the start of the line (`Cmd+Backspace`).
    pub fn delete_to_line_start(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        self.text.replace_range(0..self.cursor, "");
        self.cursor = 0;
        true
    }

    /// Deletes active selection, or the word following the caret (`Ctrl+Delete` / `Alt+Delete`).
    pub fn delete_word_forward(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.cursor >= self.text.len() {
            return false;
        }
        let next = next_word_boundary(&self.text, self.cursor);
        self.text.replace_range(self.cursor..next, "");
        true
    }

    /// Returns a copy of the selected text, or `None` when `masked` is `true` or nothing is selected.
    #[must_use]
    pub fn copy_text(&self, masked: bool) -> Option<String> {
        if masked {
            return None;
        }
        self.selected_text().map(str::to_string)
    }

    /// Cuts the selected text (returning it and deleting it from the buffer), or `None` when
    /// `masked` is `true` or nothing is selected.
    pub fn cut_text(&mut self, masked: bool) -> Option<String> {
        if masked {
            return None;
        }
        let text = self.selected_text()?.to_string();
        self.delete_selection();
        Some(text)
    }

    /// Handles standard single-line editing & clipboard keystrokes (`Ctrl/Cmd+C/V/X/A`,
    /// `Shift+Arrows`/`Home`/`End`, word-jump/word-delete, `Backspace`/`Delete`).
    ///
    /// When `masked` is `true` (e.g. a hidden password field), `Ctrl/Cmd+C` and `Ctrl/Cmd+X` are
    /// consumed without writing the secret to the clipboard, while `Ctrl/Cmd+V`, `Ctrl/Cmd+A`,
    /// selection, and deletion continue to work normally.
    pub fn handle_keystroke(
        &mut self,
        keystroke: &Keystroke,
        cx: &mut App,
        masked: bool,
    ) -> TextEditOutcome {
        self.handle_keystroke_with_filter(keystroke, cx, masked, is_valid_single_line_char)
    }

    /// Same as [`Self::handle_keystroke`], applying `paste_filter` to pasted text and space input.
    pub fn handle_keystroke_with_filter(
        &mut self,
        keystroke: &Keystroke,
        cx: &mut App,
        masked: bool,
        paste_filter: impl FnMut(char) -> bool,
    ) -> TextEditOutcome {
        let m = &keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            m.platform && !m.control && !m.alt
        } else {
            m.control && !m.platform && !m.alt
        };
        let word_mod = if cfg!(target_os = "macos") {
            m.alt && !m.platform && !m.control
        } else {
            m.control && !m.platform && !m.alt
        };

        // Clipboard & Select All shortcuts (Ctrl+C/V/X/A on Win/Linux; Cmd+C/V/X/A on macOS).
        if primary && !m.shift {
            match keystroke.key.as_str() {
                "c" => {
                    if let Some(selected) = self.copy_text(masked) {
                        cx.write_to_clipboard(ClipboardItem::new_string(selected));
                    }
                    return TextEditOutcome::SelectionChanged;
                }
                "x" => {
                    if let Some(cut) = self.cut_text(masked) {
                        cx.write_to_clipboard(ClipboardItem::new_string(cut));
                        return TextEditOutcome::TextChanged;
                    }
                    return TextEditOutcome::SelectionChanged;
                }
                "v" => {
                    if let Some(clip) = cx.read_from_clipboard().and_then(|item| item.text())
                        && self.insert_filtered(&clip, paste_filter)
                    {
                        return TextEditOutcome::TextChanged;
                    }
                    return TextEditOutcome::SelectionChanged;
                }
                "a" => {
                    self.select_all();
                    return TextEditOutcome::SelectionChanged;
                }
                _ => {}
            }
        }

        // macOS Cmd+Left / Cmd+Right / Cmd+Backspace line navigation & deletion.
        #[cfg(target_os = "macos")]
        if m.platform && !m.control && !m.alt {
            match keystroke.key.as_str() {
                "left" => {
                    self.move_home(m.shift);
                    return TextEditOutcome::SelectionChanged;
                }
                "right" => {
                    self.move_end(m.shift);
                    return TextEditOutcome::SelectionChanged;
                }
                "backspace" => {
                    return if self.delete_to_line_start() {
                        TextEditOutcome::TextChanged
                    } else {
                        TextEditOutcome::SelectionChanged
                    };
                }
                _ => {}
            }
        }

        // Standard editing & caret navigation keys.
        let no_extra_mods = !m.function && !m.platform && (!m.alt || cfg!(target_os = "macos"));
        if no_extra_mods {
            match keystroke.key.as_str() {
                "backspace" => {
                    let changed = if word_mod {
                        self.delete_word_backward()
                    } else {
                        self.backspace()
                    };
                    return if changed {
                        TextEditOutcome::TextChanged
                    } else {
                        TextEditOutcome::SelectionChanged
                    };
                }
                "delete" => {
                    let changed = if word_mod {
                        self.delete_word_forward()
                    } else {
                        self.delete()
                    };
                    return if changed {
                        TextEditOutcome::TextChanged
                    } else {
                        TextEditOutcome::SelectionChanged
                    };
                }
                "left" => {
                    self.move_left(m.shift, word_mod);
                    return TextEditOutcome::SelectionChanged;
                }
                "right" => {
                    self.move_right(m.shift, word_mod);
                    return TextEditOutcome::SelectionChanged;
                }
                "home" => {
                    self.move_home(m.shift);
                    return TextEditOutcome::SelectionChanged;
                }
                "end" => {
                    self.move_end(m.shift);
                    return TextEditOutcome::SelectionChanged;
                }
                "space" if !m.control && !m.alt => {
                    return if self.insert_filtered(" ", paste_filter) {
                        TextEditOutcome::TextChanged
                    } else {
                        TextEditOutcome::SelectionChanged
                    };
                }
                _ => {}
            }
        }

        TextEditOutcome::Ignored
    }
}

impl From<String> for TextEditState {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for TextEditState {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

/// Maps a UTF-8 byte offset in `source` to the corresponding byte offset in a bullet-masked
/// display string (`"•".repeat(source.chars().count())`).
#[inline]
fn source_byte_to_mask_byte(source: &str, src_byte: usize) -> usize {
    let clamped = clamp_char_boundary(source, src_byte);
    source[..clamped].chars().count() * '•'.len_utf8()
}

/// Maps a UTF-8 byte offset in a bullet-masked display string back to the matching UTF-8 byte
/// offset in `source`.
#[inline]
fn mask_byte_to_source_byte(source: &str, mask_byte: usize) -> usize {
    let unit = '•'.len_utf8();
    let char_idx = mask_byte / unit;
    source
        .char_indices()
        .nth(char_idx)
        .map_or(source.len(), |(byte_idx, _)| byte_idx)
}

fn schedule_caret_wake(
    slot: &mut Option<(Instant, Task<()>)>,
    due: Instant,
    window: &Window,
    cx: &App,
) {
    let now = cx.background_executor().now();
    if let Some((existing_due, _)) = slot
        && now < *existing_due
        && *existing_due <= due
    {
        return;
    }
    let view = window.current_view();
    let task = window.spawn(cx, async move |cx| {
        loop {
            let delay = due.saturating_duration_since(cx.background_executor().now());
            if delay.is_zero() {
                break;
            }
            cx.background_executor().timer(delay).await;
        }
        let _ = cx.update(move |_, cx| cx.notify(view));
    });
    *slot = Some((due, task));
}

struct TextDisplayState {
    dragging: Rc<Cell<bool>>,
    drag_anchor: Rc<Cell<usize>>,
    drag_word_anchor: Rc<Cell<Option<(usize, usize)>>>,
    scroll_x: Rc<Cell<f32>>,
    last_emitted: Rc<Cell<Option<(Option<usize>, usize)>>>,
    local_selection: Rc<Cell<(Option<usize>, usize)>>,
    last_text_len: usize,
    last_cursor: usize,
    caret_started_at: Instant,
    caret_wake: Option<(Instant, Task<()>)>,
}

struct TextInputDisplayElement {
    id: ElementId,
    display_text: SharedString,
    placeholder: Option<SharedString>,
    controlled_selection: Option<(Option<usize>, usize)>,
    focused: bool,
    disabled: bool,
    monospace: bool,
    font_px: f32,
    theme: ComponentTheme,
    policy: MotionPolicy,
    on_focus: Option<ClickHandler>,
    on_selection_change: Option<TextSelectionHandler>,
}

struct TextDisplayLayout {
    shaped_text: Option<ShapedLine>,
    shaped_placeholder: Option<ShapedLine>,
    ui_scale: crate::scale::UiScale,
    scaled_font_px: f32,
    line_height: Pixels,
    cursor_byte: usize,
    selection_range: Option<Range<usize>>,
    caret_alpha: f32,
    dragging: Rc<Cell<bool>>,
    drag_anchor: Rc<Cell<usize>>,
    drag_word_anchor: Rc<Cell<Option<(usize, usize)>>>,
    scroll_x: Rc<Cell<f32>>,
    last_emitted: Rc<Cell<Option<(Option<usize>, usize)>>>,
    local_selection: Rc<Cell<(Option<usize>, usize)>>,
}

struct TextDisplayPrepaint {
    hitbox: Hitbox,
    effective_scroll_x: f32,
}

impl Element for TextInputDisplayElement {
    type RequestLayoutState = TextDisplayLayout;
    type PrepaintState = TextDisplayPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let global_id = global_id.expect("TextInputDisplayElement requires ElementId");
        let text_len = self.display_text.len();
        let focused = self.focused && !self.disabled;
        let disabled = self.disabled;
        let policy = self.policy;

        let (
            anchor,
            cursor,
            caret_alpha,
            dragging,
            drag_anchor,
            drag_word_anchor,
            scroll_x,
            last_emitted,
            local_selection,
        ) = window.with_element_state(global_id, |prev: Option<TextDisplayState>, window| {
            let now = cx.background_executor().now();
            let mut state = prev.unwrap_or_else(|| TextDisplayState {
                dragging: Rc::new(Cell::new(false)),
                drag_anchor: Rc::new(Cell::new(text_len)),
                drag_word_anchor: Rc::new(Cell::new(None)),
                scroll_x: Rc::new(Cell::new(0.0)),
                last_emitted: Rc::new(Cell::new(None)),
                local_selection: Rc::new(Cell::new((None, text_len))),
                last_text_len: text_len,
                last_cursor: text_len,
                caret_started_at: now,
                caret_wake: None,
            });

            if disabled {
                state.dragging.set(false);
                state.drag_word_anchor.set(None);
                state.last_emitted.set(None);
            }

            if state.last_text_len != text_len {
                state.last_text_len = text_len;
                state.local_selection.set((None, text_len));
                if text_len == 0 {
                    state.scroll_x.set(0.0);
                }
            }

            let (raw_anchor, raw_cursor) = self
                .controlled_selection
                .unwrap_or_else(|| state.local_selection.get());
            let cursor = clamp_char_boundary(&self.display_text, raw_cursor);
            let anchor = raw_anchor
                .map(|a| clamp_char_boundary(&self.display_text, a))
                .filter(|&a| a != cursor);

            // Reset caret phase to full opacity whenever caret moves so typing/clicking feels crisp.
            if state.last_cursor != cursor {
                state.last_cursor = cursor;
                state.caret_started_at = now;
            }

            let has_selection = anchor.is_some();
            let caret_alpha = if !focused || has_selection {
                state.caret_wake = None;
                0.0
            } else if !policy.enabled || policy.effective_reduced_motion() {
                state.caret_wake = None;
                1.0
            } else {
                let period_s = 1.06_f32;
                let elapsed_s = now
                    .saturating_duration_since(state.caret_started_at)
                    .as_secs_f32();
                let phase = elapsed_s.rem_euclid(period_s);
                if policy.allows_smooth_cursor() {
                    let cap_fps = policy.max_fps().map_or(30.0, |fps| fps.min(30.0));
                    let interval = Duration::from_secs_f32(1.0 / cap_fps.max(1.0));
                    schedule_caret_wake(&mut state.caret_wake, now + interval, window, cx);
                    cursor_breathing_opacity(phase)
                } else {
                    // Low-power binary blink (~2Hz wake cadence).
                    let next_half = if phase < period_s * 0.5 {
                        period_s * 0.5 - phase
                    } else {
                        period_s - phase
                    };
                    let delay = Duration::from_secs_f32(next_half.max(0.05));
                    schedule_caret_wake(&mut state.caret_wake, now + delay, window, cx);
                    if phase < period_s * 0.5 { 1.0 } else { 0.0 }
                }
            };

            let out = (
                anchor,
                cursor,
                caret_alpha,
                Rc::clone(&state.dragging),
                Rc::clone(&state.drag_anchor),
                Rc::clone(&state.drag_word_anchor),
                Rc::clone(&state.scroll_x),
                Rc::clone(&state.last_emitted),
                Rc::clone(&state.local_selection),
            );
            (out, state)
        });

        let mut font = window.text_style().font();
        font.weight = FontWeight::NORMAL;
        if self.monospace {
            font.family = SharedString::new_static(if cfg!(target_os = "macos") {
                "Menlo"
            } else if cfg!(target_os = "windows") {
                "Consolas"
            } else {
                "monospace"
            });
        }

        let text_color = if disabled {
            self.theme.disabled_text()
        } else {
            self.theme.text
        };
        let ui_scale = crate::scale::UiScale::from_window(window);
        let scaled_font_px = ui_scale.to_px_f32(self.font_px);
        let font_size = px(scaled_font_px);
        let line_height = px((scaled_font_px * 1.35).ceil());

        let shaped_text = (!self.display_text.is_empty()).then(|| {
            let run = TextRun {
                len: self.display_text.len(),
                font: font.clone(),
                color: text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(self.display_text.clone(), font_size, &[run], None)
        });

        let shaped_placeholder = if self.display_text.is_empty() {
            self.placeholder
                .as_ref()
                .filter(|ph| !ph.is_empty())
                .map(|ph| {
                    let run = TextRun {
                        len: ph.len(),
                        font,
                        color: self.theme.text_muted.alpha(0.75),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    window
                        .text_system()
                        .shape_line(ph.clone(), font_size, &[run], None)
                })
        } else {
            None
        };

        let selection_range = anchor.map(|a| if a < cursor { a..cursor } else { cursor..a });

        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        style.min_size.width = px(0.0).into();
        let layout_id = window.request_layout(style, [], cx);

        (
            layout_id,
            TextDisplayLayout {
                shaped_text,
                shaped_placeholder,
                ui_scale,
                scaled_font_px,
                line_height,
                cursor_byte: cursor,
                selection_range,
                caret_alpha,
                dragging,
                drag_anchor,
                drag_word_anchor,
                scroll_x,
                last_emitted,
                local_selection,
            },
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let viewport_w = f32::from(bounds.size.width).max(1.0);
        let line_w = state
            .shaped_text
            .as_ref()
            .map_or(0.0, |line| f32::from(line.width));
        let cursor_x = state
            .shaped_text
            .as_ref()
            .map_or(0.0, |line| f32::from(line.x_for_index(state.cursor_byte)));

        let max_scroll = (line_w - viewport_w + state.ui_scale.to_px_f32(4.0)).max(0.0);
        let mut sx = state.scroll_x.get().clamp(0.0, max_scroll);
        if self.focused && !self.disabled {
            // Keep active caret comfortably inside the visible viewport.
            let right_margin = state.ui_scale.to_px_f32(3.0);
            if cursor_x < sx {
                sx = cursor_x.max(0.0);
            } else if cursor_x > sx + viewport_w - right_margin {
                sx = (cursor_x - viewport_w + right_margin).clamp(0.0, max_scroll);
            }
        } else if line_w <= viewport_w {
            sx = 0.0;
        }
        state.scroll_x.set(sx);

        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        TextDisplayPrepaint {
            hitbox,
            effective_scroll_x: sx,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let scroll_x = prepaint.effective_scroll_x;
        let bounds_h = f32::from(bounds.size.height);
        let line_h = state.line_height.min(bounds.size.height);
        let text_y = bounds.origin.y + ((bounds.size.height - line_h) * 0.5).max(px(0.0));
        let focused = self.focused && !self.disabled;

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // 1. Selection highlight behind text.
            if focused
                && let (Some(line), Some(range)) = (&state.shaped_text, &state.selection_range)
            {
                let x0 = f32::from(line.x_for_index(range.start));
                let x1 = f32::from(line.x_for_index(range.end));
                let sel_w = (x1 - x0).max(2.0);
                let pad_y = state.ui_scale.to_px_f32(4.0);
                let sel_h = (state.scaled_font_px * 1.35)
                    .min((bounds_h - pad_y).max(state.scaled_font_px))
                    .max(state.scaled_font_px);
                let sel_y = f32::from(bounds.origin.y) + ((bounds_h - sel_h) * 0.5).max(0.0);
                let sel_bg = self
                    .theme
                    .accent
                    .alpha(if self.theme.is_light { 0.24 } else { 0.34 });
                let sel_bounds = Bounds::new(
                    point(bounds.origin.x + px(x0 - scroll_x), px(sel_y)),
                    size(px(sel_w), px(sel_h)),
                );
                window.paint_quad(
                    fill(sel_bounds, sel_bg).corner_radii(state.ui_scale.scale_corners(2.5)),
                );
            }

            // 2. Shaped text or placeholder.
            if let Some(ref line) = state.shaped_text {
                let _ = line.paint(
                    point(bounds.origin.x - px(scroll_x), text_y),
                    line_h,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            } else if let Some(ref ph) = state.shaped_placeholder {
                let _ = ph.paint(
                    point(bounds.origin.x, text_y),
                    line_h,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }

            // 3. Animated vertical caret when focused and selection is collapsed.
            if focused && state.caret_alpha > 0.01 {
                let cursor_x = state
                    .shaped_text
                    .as_ref()
                    .map_or(0.0, |line| f32::from(line.x_for_index(state.cursor_byte)));
                let caret_pad = state.ui_scale.to_px_f32(6.0);
                let caret_min = state.ui_scale.to_px_f32(10.0);
                let caret_extra = state.ui_scale.to_px_f32(2.5);
                let caret_h =
                    (state.scaled_font_px + caret_extra).min((bounds_h - caret_pad).max(caret_min));
                let caret_w = state.ui_scale.to_px_f32(1.5).max(1.0);
                let caret_y = f32::from(bounds.origin.y) + ((bounds_h - caret_h) * 0.5).max(0.0);
                let caret_x = (f32::from(bounds.origin.x) + cursor_x - scroll_x)
                    .max(f32::from(bounds.origin.x));
                let caret_bounds = Bounds::new(
                    point(px(caret_x), px(caret_y)),
                    size(px(caret_w), px(caret_h)),
                );
                window.paint_quad(
                    fill(caret_bounds, self.theme.accent.alpha(state.caret_alpha))
                        .corner_radii(state.ui_scale.scale_corners(1.0)),
                );
            }
        });

        if self.disabled {
            return;
        }

        let hitbox = prepaint.hitbox.clone();
        if state.dragging.get() {
            window.set_window_cursor_style(CursorStyle::IBeam);
        } else {
            window.set_cursor_style(CursorStyle::IBeam, &hitbox);
        }

        let shaped_rc = state.shaped_text.take().map(Rc::new);
        let display_text_rc = self.display_text.clone();
        let current_cursor = state.cursor_byte;
        let current_anchor = state.selection_range.as_ref().map(|r| {
            if r.start == current_cursor {
                r.end
            } else {
                r.start
            }
        });

        // Mouse down: focus (only if not yet focused), place caret / double-click word / triple-click all / Shift+click extend.
        let down_hitbox = hitbox;
        let down_shaped = shaped_rc.clone();
        let down_text = display_text_rc.clone();
        let down_dragging = Rc::clone(&state.dragging);
        let down_anchor_cell = Rc::clone(&state.drag_anchor);
        let down_word_cell = Rc::clone(&state.drag_word_anchor);
        let down_scroll = Rc::clone(&state.scroll_x);
        let down_last = Rc::clone(&state.last_emitted);
        let down_local = Rc::clone(&state.local_selection);
        let down_on_focus = self.on_focus.clone();
        let down_on_select = self.on_selection_change.clone();
        let was_focused = self.focused;

        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || event.button != MouseButton::Left
                || !down_hitbox.is_hovered(window)
            {
                return;
            }
            cx.stop_propagation();

            let local_x = f32::from(event.position.x - bounds.origin.x) + down_scroll.get();
            let clicked_idx = down_shaped.as_ref().map_or(0, |line| {
                clamp_char_boundary(&down_text, line.closest_index_for_x(px(local_x.max(0.0))))
            });

            let (new_anchor, new_cursor) = if event.click_count >= 3 {
                down_dragging.set(false);
                down_word_cell.set(None);
                if down_text.is_empty() {
                    (None, 0)
                } else {
                    (Some(0), down_text.len())
                }
            } else if event.click_count == 2 {
                let (ws, we) = word_range_at(&down_text, clicked_idx);
                down_dragging.set(true);
                down_anchor_cell.set(ws);
                down_word_cell.set(Some((ws, we)));
                ((ws != we).then_some(ws), we)
            } else if event.modifiers.shift {
                let base_anchor = current_anchor.unwrap_or(current_cursor);
                down_dragging.set(true);
                down_anchor_cell.set(base_anchor);
                down_word_cell.set(None);
                (
                    (base_anchor != clicked_idx).then_some(base_anchor),
                    clicked_idx,
                )
            } else {
                down_dragging.set(true);
                down_anchor_cell.set(clicked_idx);
                down_word_cell.set(None);
                (None, clicked_idx)
            };

            down_local.set((new_anchor, new_cursor));
            down_last.set(Some((new_anchor, new_cursor)));

            if !was_focused && let Some(ref focus_cb) = down_on_focus {
                focus_cb(window, cx);
            }
            if let Some(ref sel_cb) = down_on_select {
                sel_cb(new_anchor, new_cursor, window, cx);
            }
            window.refresh();
        });

        // Mouse move (capture): track pointer anywhere while drag-selecting + edge horizontal scroll.
        let move_shaped = shaped_rc;
        let move_text = display_text_rc;
        let move_dragging = Rc::clone(&state.dragging);
        let move_anchor_cell = Rc::clone(&state.drag_anchor);
        let move_word_cell = Rc::clone(&state.drag_word_anchor);
        let move_scroll = Rc::clone(&state.scroll_x);
        let move_last = Rc::clone(&state.last_emitted);
        let move_local = Rc::clone(&state.local_selection);
        let move_on_select = self.on_selection_change.clone();

        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || !move_dragging.get() {
                return;
            }
            if event.pressed_button != Some(MouseButton::Left) {
                move_dragging.set(false);
                move_word_cell.set(None);
                move_last.set(None);
                window.refresh();
                return;
            }
            cx.stop_propagation();

            let Some(ref line) = move_shaped else {
                return;
            };
            let viewport_w = f32::from(bounds.size.width).max(1.0);
            let max_scroll = (f32::from(line.width) - viewport_w + 4.0).max(0.0);
            let mut sx = move_scroll.get();
            if event.position.x < bounds.origin.x {
                let over = f32::from(bounds.origin.x - event.position.x).min(24.0);
                sx = (sx - over).clamp(0.0, max_scroll);
                move_scroll.set(sx);
            } else if event.position.x > bounds.right() {
                let over = f32::from(event.position.x - bounds.right()).min(24.0);
                sx = (sx + over).clamp(0.0, max_scroll);
                move_scroll.set(sx);
            }

            let local_x = f32::from(event.position.x - bounds.origin.x) + sx;
            let drag_idx =
                clamp_char_boundary(&move_text, line.closest_index_for_x(px(local_x.max(0.0))));

            let (new_anchor, new_cursor) = if let Some((ws, we)) = move_word_cell.get() {
                let (cs, ce) = word_range_at(&move_text, drag_idx);
                if drag_idx < ws {
                    (Some(we), cs)
                } else if drag_idx > we {
                    (Some(ws), ce)
                } else {
                    ((ws != we).then_some(ws), we)
                }
            } else {
                let anchor = move_anchor_cell.get();
                ((anchor != drag_idx).then_some(anchor), drag_idx)
            };

            if move_last.get() != Some((new_anchor, new_cursor)) {
                move_local.set((new_anchor, new_cursor));
                move_last.set(Some((new_anchor, new_cursor)));
                if let Some(ref sel_cb) = move_on_select {
                    sel_cb(new_anchor, new_cursor, window, cx);
                }
                window.refresh();
            }
        });

        // Mouse up (capture): end drag cleanly.
        let up_dragging = Rc::clone(&state.dragging);
        let up_word_cell = Rc::clone(&state.drag_word_anchor);
        let up_last = Rc::clone(&state.last_emitted);
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture
                && event.button == MouseButton::Left
                && up_dragging.get()
            {
                up_dragging.set(false);
                up_word_cell.set(None);
                up_last.set(None);
                cx.stop_propagation();
                window.refresh();
            }
        });
    }
}

/// Reusable single-line text input with interactive shaped-text rendering, click-to-caret,
/// drag-select, double/triple-click selection, horizontal scroll-to-caret, animated focus halo,
/// optional leading icon, clear button, and trailing slot.
#[derive(IntoElement)]
pub struct TextInput {
    id: ElementId,
    value: SharedString,
    cursor_split: Option<(SharedString, SharedString)>,
    selection: Option<(Option<usize>, usize)>,
    placeholder: Option<SharedString>,
    focused: bool,
    disabled: bool,
    invalid: bool,
    monospace: bool,
    size: ControlSize,
    leading_icon: Option<IconSource>,
    clear_icon: Option<IconSource>,
    clear_tooltip: Option<SharedString>,
    trailing: Option<AnyElement>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_focus: Option<ClickHandler>,
    on_clear: Option<ClickHandler>,
    on_selection_change: Option<TextSelectionHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
}

impl TextInput {
    /// Creates a [`TextInput`] displaying `value`.
    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<SharedString>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            cursor_split: None,
            selection: None,
            placeholder: None,
            focused: false,
            disabled: false,
            invalid: false,
            monospace: false,
            size: ControlSize::Md,
            leading_icon: None,
            clear_icon: None,
            clear_tooltip: None,
            trailing: None,
            theme: *theme,
            motion: None,
            on_focus: None,
            on_clear: None,
            on_selection_change: None,
            a11y: A11yProps::new().role(ComponentA11yRole::TextField),
            focus_handle: None,
        }
    }

    /// Creates a [`TextInput`] initialized from a [`TextEditState`] (value, caret, and selection).
    pub fn from_state(
        id: impl Into<ElementId>,
        state: &TextEditState,
        theme: &ComponentTheme,
    ) -> Self {
        Self::new(id, state.text().to_string(), theme)
            .selection(state.selection_anchor(), state.cursor())
    }

    /// Binds `value`, `cursor`, and `selection_anchor` from a [`TextEditState`].
    pub fn state(mut self, state: &TextEditState) -> Self {
        self.value = SharedString::from(state.text().to_string());
        self.selection = Some((state.selection_anchor(), state.cursor()));
        self.cursor_split = None;
        self
    }

    /// Sets explicit controlled `(selection_anchor, cursor)` UTF-8 byte offsets.
    pub fn selection(mut self, anchor: Option<usize>, cursor: usize) -> Self {
        self.selection = Some((anchor, cursor));
        self
    }

    /// Renders the caret between `before` and `after` when focused (legacy helper preserved for
    /// backward compatibility; prefer [`Self::state`] or [`Self::selection`] for full selection).
    pub fn cursor_split(
        mut self,
        before: impl Into<SharedString>,
        after: impl Into<SharedString>,
    ) -> Self {
        self.cursor_split = Some((before.into(), after.into()));
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn monospace(mut self, monospace: bool) -> Self {
        self.monospace = monospace;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn leading_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.leading_icon = Some(icon.into());
        self
    }

    pub fn clear_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.clear_icon = Some(icon.into());
        self
    }

    pub fn clear_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.clear_tooltip = Some(tooltip.into());
        self
    }

    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing = Some(element.into_any_element());
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_focus(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_focus = Some(Rc::new(handler));
        self
    }

    pub fn on_clear(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(handler));
        self
    }

    /// Invoked whenever mouse click, drag-select, double-click, or triple-click updates
    /// `(selection_anchor, cursor)` UTF-8 byte offsets.
    pub fn on_selection_change(
        mut self,
        handler: impl Fn(Option<usize>, usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_selection_change = Some(Rc::new(handler));
        self
    }

    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y.label = Some(label.into());
        self
    }

    pub fn a11y_description(mut self, description: impl Into<SharedString>) -> Self {
        self.a11y.description = Some(description.into());
        self
    }

    pub fn a11y_role(mut self, role: ComponentA11yRole) -> Self {
        self.a11y.role = Some(role);
        self
    }

    pub fn focus_ring(mut self, focused: bool) -> Self {
        self.a11y.focus_ring = focused;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }
}

impl FocusableControl for TextInput {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none() {
            props.label.clone_from(&self.placeholder);
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::TextField);
        }
        props.disabled = self.disabled;
        props.focus_ring = props.focus_ring || self.focused;
        props
    }
}

impl RenderOnce for TextInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let focus_handle = self.focus_handle;
        let focused = !self.disabled
            && (self.focused
                || focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));
        let show_high_contrast_ring = !self.disabled
            && (self.a11y.focus_ring
                || focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));
        let disabled = self.disabled;
        let invalid = self.invalid;
        let monospace = self.monospace;
        let placeholder = self.placeholder;
        let leading_icon = self.leading_icon;
        let clear_icon = self.clear_icon;
        let clear_tooltip = self.clear_tooltip;
        let trailing = self.trailing;
        let on_focus = self.on_focus;
        let on_clear = self.on_clear;
        let on_selection_change = self.on_selection_change;
        let size = self.size;
        let ctrl = theme.metrics.control(size);
        let height = ctrl.height;
        let font_px = size.font_size_px();
        let icon_px = size.icon_size_px();
        let radius = ctrl.radius;
        let pad_x = ctrl.input_padding_x;
        let input_gap = theme.metrics.input_gap;
        let target = if focused { 1.0 } else { 0.0 };

        let (display_text, controlled_selection) = if let Some(sel) = self.selection {
            (self.value, Some(sel))
        } else if let Some((before, after)) = self.cursor_split {
            let cursor = before.len();
            let mut combined = String::with_capacity(before.len() + after.len());
            combined.push_str(before.as_ref());
            combined.push_str(after.as_ref());
            (SharedString::from(combined), Some((None, cursor)))
        } else {
            (self.value, None)
        };
        let is_empty = display_text.is_empty();

        let rest_border = if invalid {
            theme
                .danger
                .alpha(if theme.high_contrast { 1.0 } else { 0.75 })
        } else {
            theme.border_subtle
        };
        let focus_border = if invalid {
            theme.danger
        } else if theme.high_contrast {
            theme.accent
        } else {
            theme.focus_ring
        };
        let rest_bg = theme.control_bg;
        let focus_bg = if theme.is_light {
            theme.surface
        } else {
            theme.elevated.alpha(0.78)
        };
        let hover_border = if invalid {
            theme.danger
        } else {
            theme.border_overlay
        };
        let halo_color = if invalid { theme.danger } else { theme.accent };
        let clear_btn_id = element_group_name("input-clear", &self.id);
        let clear_box = ctrl.clear_box;

        with_motion_value(
            self.id,
            div(),
            target,
            &policy,
            SpringPreset::Snappy,
            MotionTokens::DEFAULT.fast,
            move |root, t| {
                let clamped = t.clamp(0.0, 1.0);
                let border = lerp_hsla(rest_border, focus_border, clamped);
                let bg = lerp_hsla(rest_bg, focus_bg, clamped);
                let icon_color = if disabled {
                    theme.disabled_text()
                } else {
                    lerp_hsla(theme.text_muted, halo_color, clamped)
                };

                let text_viewport = div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .h_full()
                    .overflow_hidden()
                    .child(TextInputDisplayElement {
                        id: ElementId::Name(SharedString::new_static("text-input-display")),
                        display_text,
                        placeholder,
                        controlled_selection,
                        focused,
                        disabled,
                        monospace,
                        font_px,
                        theme,
                        policy,
                        on_focus: on_focus.clone(),
                        on_selection_change,
                    });

                let hover_enabled = !disabled && !focused;
                let field =
                    with_hover_motion("text-input-hover", hover_enabled, &policy, move |hover_t| {
                        let cur_border = if hover_enabled {
                            lerp_hsla(border, hover_border, hover_t)
                        } else {
                            border
                        };
                        let mut field = root
                            .id("text-input-box")
                            .relative()
                            .w_full()
                            .min_w(ui_rem(0.0))
                            .h(ui_rem(height))
                            .px(ui_rem(pad_x))
                            .rounded(ui_rem(radius))
                            .bg(bg)
                            .border_1()
                            .border_color(cur_border)
                            .flex()
                            .items_center()
                            .gap(ui_rem(input_gap))
                            .when(show_high_contrast_ring, |d| {
                                apply_outline_focus_ring(
                                    d,
                                    true,
                                    radius,
                                    1.0,
                                    &theme,
                                    theme.surface,
                                )
                            })
                            .when(
                                !show_high_contrast_ring
                                    && policy.allows_animated_shadows()
                                    && clamped > 0.01,
                                |d| d.shadow(theme.focus_halo_shadow_color(halo_color, clamped)),
                            )
                            .when_some(focus_handle, |d, fh| d.track_focus(&fh))
                            .when_some(leading_icon, |d, ic| {
                                d.child(render_svg_icon(ic, icon_px, icon_color))
                            })
                            .child(text_viewport);

                        if !is_empty
                            && !disabled
                            && let (Some(ic), Some(clear_cb)) = (clear_icon, on_clear)
                        {
                            let mut btn = IconButton::new(clear_btn_id, ic, &theme)
                                .variant(ButtonVariant::Ghost)
                                .box_size(clear_box)
                                .icon_size(12.0)
                                .radius(4.0)
                                .motion(policy)
                                .on_click(move |w, cx| clear_cb(w, cx));
                            if let Some(tip) = clear_tooltip {
                                btn = btn.tooltip(tip);
                            }
                            field = field.child(
                                div()
                                    .flex_shrink_0()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(btn)
                                    .motion_enter(
                                        "input-clear-enter",
                                        &policy,
                                        TransitionPreset::Fade,
                                    ),
                            );
                        }

                        if let Some(extra) = trailing {
                            field = field.child(
                                div()
                                    .flex_shrink_0()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(extra),
                            );
                        }

                        if !disabled {
                            field = field.cursor_text().on_mouse_down(
                                MouseButton::Left,
                                move |_, window, cx| {
                                    cx.stop_propagation();
                                    if !focused && let Some(ref handler) = on_focus {
                                        handler(window, cx);
                                    }
                                },
                            );
                        }

                        field
                    });

                div().w_full().min_w(ui_rem(0.0)).child(field)
            },
        )
        .channel(MotionChannel::Control)
    }
}

/// Search field composed over [`TextInput`] with leading search icon, optional match count badge,
/// full click/drag selection support, and smooth clear button reveal.
#[derive(IntoElement)]
pub struct SearchInput {
    id: ElementId,
    value: SharedString,
    selection: Option<(Option<usize>, usize)>,
    placeholder: Option<SharedString>,
    result_count: Option<SharedString>,
    search_icon: IconSource,
    clear_icon: Option<IconSource>,
    clear_tooltip: Option<SharedString>,
    focused: bool,
    disabled: bool,
    size: ControlSize,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_focus: Option<ClickHandler>,
    on_clear: Option<ClickHandler>,
    on_selection_change: Option<TextSelectionHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
}

impl SearchInput {
    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<SharedString>,
        search_icon: impl Into<IconSource>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            selection: None,
            placeholder: None,
            result_count: None,
            search_icon: search_icon.into(),
            clear_icon: None,
            clear_tooltip: None,
            focused: false,
            disabled: false,
            size: ControlSize::Sm,
            theme: *theme,
            motion: None,
            on_focus: None,
            on_clear: None,
            on_selection_change: None,
            a11y: A11yProps::new().role(ComponentA11yRole::SearchField),
            focus_handle: None,
        }
    }

    /// Binds `value`, `cursor`, and `selection_anchor` from a [`TextEditState`].
    pub fn state(mut self, state: &TextEditState) -> Self {
        self.value = SharedString::from(state.text().to_string());
        self.selection = Some((state.selection_anchor(), state.cursor()));
        self
    }

    pub fn selection(mut self, anchor: Option<usize>, cursor: usize) -> Self {
        self.selection = Some((anchor, cursor));
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn result_count(mut self, badge: impl Into<SharedString>) -> Self {
        self.result_count = Some(badge.into());
        self
    }

    pub fn clear_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.clear_icon = Some(icon.into());
        self
    }

    pub fn clear_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.clear_tooltip = Some(tooltip.into());
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_focus(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_focus = Some(Rc::new(handler));
        self
    }

    pub fn on_clear(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(handler));
        self
    }

    pub fn on_selection_change(
        mut self,
        handler: impl Fn(Option<usize>, usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_selection_change = Some(Rc::new(handler));
        self
    }

    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y.label = Some(label.into());
        self
    }

    pub fn a11y_role(mut self, role: ComponentA11yRole) -> Self {
        self.a11y.role = Some(role);
        self
    }

    pub fn focus_ring(mut self, focused: bool) -> Self {
        self.a11y.focus_ring = focused;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }
}

impl FocusableControl for SearchInput {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none() {
            props.label.clone_from(&self.placeholder);
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::SearchField);
        }
        props.disabled = self.disabled;
        props.focus_ring = props.focus_ring || self.focused;
        props
    }
}

impl RenderOnce for SearchInput {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut input = TextInput::new(self.id, self.value, &self.theme)
            .leading_icon(self.search_icon)
            .focused(self.focused)
            .disabled(self.disabled)
            .size(self.size)
            .focus_ring(self.a11y.focus_ring);
        if let Some(label) = self.a11y.label {
            input = input.a11y_label(label);
        }
        if let Some(role) = self.a11y.role {
            input = input.a11y_role(role);
        }
        if let Some(fh) = self.focus_handle {
            input = input.focus_handle(fh);
        }

        if let Some((anchor, cursor)) = self.selection {
            input = input.selection(anchor, cursor);
        }
        if let Some(ph) = self.placeholder {
            input = input.placeholder(ph);
        }
        if let Some(ic) = self.clear_icon {
            input = input.clear_icon(ic);
        }
        if let Some(tip) = self.clear_tooltip {
            input = input.clear_tooltip(tip);
        }
        if let Some(count) = self.result_count {
            input = input.trailing(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(ui_rem(5.0))
                    .py(ui_rem(1.5))
                    .rounded(ui_rem(self.theme.radius_xs))
                    .bg(self.theme.pill_bg)
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(self.theme.text_muted)
                    .child(count),
            );
        }
        if let Some(p) = self.motion {
            input = input.motion(p);
        }
        if let Some(cb) = self.on_focus {
            input = input.on_focus(move |w, cx| cb(w, cx));
        }
        if let Some(cb) = self.on_clear {
            input = input.on_clear(move |w, cx| cb(w, cx));
        }
        if let Some(cb) = self.on_selection_change {
            input = input.on_selection_change(move |a, c, w, cx| cb(a, c, w, cx));
        }
        input
    }
}

/// Masked password / token input with integrated eye reveal toggle and full caret/selection
/// mapping across bullet characters (`•`).
#[derive(IntoElement)]
pub struct SecretInput {
    id: ElementId,
    value: SharedString,
    selection: Option<(Option<usize>, usize)>,
    placeholder: Option<SharedString>,
    revealed: bool,
    focused: bool,
    disabled: bool,
    invalid: bool,
    size: ControlSize,
    leading_icon: Option<IconSource>,
    eye_icon: IconSource,
    eye_off_icon: IconSource,
    reveal_tooltips: Option<(SharedString, SharedString)>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_focus: Option<ClickHandler>,
    on_toggle_reveal: Option<ClickHandler>,
    on_selection_change: Option<TextSelectionHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
}

impl SecretInput {
    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<SharedString>,
        revealed: bool,
        eye_icon: impl Into<IconSource>,
        eye_off_icon: impl Into<IconSource>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            selection: None,
            placeholder: None,
            revealed,
            focused: false,
            disabled: false,
            invalid: false,
            size: ControlSize::Md,
            leading_icon: None,
            eye_icon: eye_icon.into(),
            eye_off_icon: eye_off_icon.into(),
            reveal_tooltips: None,
            theme: *theme,
            motion: None,
            on_focus: None,
            on_toggle_reveal: None,
            on_selection_change: None,
            a11y: A11yProps::new().role(ComponentA11yRole::PasswordField),
            focus_handle: None,
        }
    }

    /// Binds `value`, `cursor`, and `selection_anchor` from a [`TextEditState`].
    pub fn state(mut self, state: &TextEditState) -> Self {
        self.value = SharedString::from(state.text().to_string());
        self.selection = Some((state.selection_anchor(), state.cursor()));
        self
    }

    pub fn selection(mut self, anchor: Option<usize>, cursor: usize) -> Self {
        self.selection = Some((anchor, cursor));
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn leading_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.leading_icon = Some(icon.into());
        self
    }

    pub fn reveal_tooltips(
        mut self,
        show: impl Into<SharedString>,
        hide: impl Into<SharedString>,
    ) -> Self {
        self.reveal_tooltips = Some((show.into(), hide.into()));
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_focus(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_focus = Some(Rc::new(handler));
        self
    }

    pub fn on_toggle_reveal(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_reveal = Some(Rc::new(handler));
        self
    }

    pub fn on_selection_change(
        mut self,
        handler: impl Fn(Option<usize>, usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_selection_change = Some(Rc::new(handler));
        self
    }

    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y.label = Some(label.into());
        self
    }

    pub fn a11y_role(mut self, role: ComponentA11yRole) -> Self {
        self.a11y.role = Some(role);
        self
    }

    pub fn focus_ring(mut self, focused: bool) -> Self {
        self.a11y.focus_ring = focused;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }
}

impl FocusableControl for SecretInput {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none() {
            props.label.clone_from(&self.placeholder);
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::PasswordField);
        }
        props.disabled = self.disabled;
        props.focus_ring = props.focus_ring || self.focused;
        props
    }
}

impl RenderOnce for SecretInput {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let masked = !self.revealed && !self.value.is_empty();
        let raw_value = self.value;
        let display_value: SharedString = if masked {
            let count = raw_value.chars().count();
            SharedString::from("•".repeat(count))
        } else {
            raw_value.clone()
        };

        let mapped_selection = self.selection.map(|(anchor, cursor)| {
            if masked {
                (
                    anchor.map(|a| source_byte_to_mask_byte(&raw_value, a)),
                    source_byte_to_mask_byte(&raw_value, cursor),
                )
            } else {
                (anchor, cursor)
            }
        });

        let toggle_icon = if self.revealed {
            self.eye_off_icon
        } else {
            self.eye_icon
        };
        let reveal_btn_id = element_group_name("secret-reveal", &self.id);
        let mut reveal_btn = IconButton::new(reveal_btn_id, toggle_icon, &self.theme)
            .variant(ButtonVariant::Ghost)
            .box_size(20.0)
            .icon_size(13.0)
            .radius(4.0)
            .disabled(self.disabled)
            .motion(policy);
        if let Some((show_tip, hide_tip)) = self.reveal_tooltips {
            reveal_btn = reveal_btn.tooltip(if self.revealed { hide_tip } else { show_tip });
        }
        if let Some(cb) = self.on_toggle_reveal {
            reveal_btn = reveal_btn.on_click(move |w, cx| cb(w, cx));
        }

        let mut input = TextInput::new(self.id, display_value, &self.theme)
            .focused(self.focused)
            .disabled(self.disabled)
            .invalid(self.invalid)
            .size(self.size)
            .focus_ring(self.a11y.focus_ring)
            .trailing(reveal_btn);
        if let Some(label) = self.a11y.label {
            input = input.a11y_label(label);
        }
        if let Some(role) = self.a11y.role {
            input = input.a11y_role(role);
        }
        if let Some(fh) = self.focus_handle {
            input = input.focus_handle(fh);
        }

        if let Some((anchor, cursor)) = mapped_selection {
            input = input.selection(anchor, cursor);
        }
        if let Some(ph) = self.placeholder {
            input = input.placeholder(ph);
        }
        if let Some(ic) = self.leading_icon {
            input = input.leading_icon(ic);
        }
        if let Some(p) = self.motion {
            input = input.motion(p);
        }
        if let Some(cb) = self.on_focus {
            input = input.on_focus(move |w, cx| cb(w, cx));
        }
        if let Some(cb) = self.on_selection_change {
            let source_for_cb = raw_value;
            input = input.on_selection_change(move |a, c, w, cx| {
                if masked {
                    let src_c = mask_byte_to_source_byte(&source_for_cb, c);
                    let src_a = a
                        .map(|mb| mask_byte_to_source_byte(&source_for_cb, mb))
                        .filter(|&sa| sa != src_c);
                    cb(src_a, src_c, w, cx);
                } else {
                    cb(a, c, w, cx);
                }
            });
        }
        input
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        AppContext as _, Context, Modifiers, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Render,
        TestAppContext,
    };
    use std::cell::RefCell;

    fn make_key(key: &str, ctrl: bool, shift: bool, alt: bool, platform: bool) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                control: ctrl,
                alt,
                shift,
                platform,
                function: false,
            },
            key: key.to_string(),
            key_char: None,
        }
    }

    fn primary_key(key: &str) -> Keystroke {
        if cfg!(target_os = "macos") {
            make_key(key, false, false, false, true)
        } else {
            make_key(key, true, false, false, false)
        }
    }

    fn word_mod_key(key: &str, shift: bool) -> Keystroke {
        if cfg!(target_os = "macos") {
            make_key(key, false, shift, true, false)
        } else {
            make_key(key, true, shift, false, false)
        }
    }

    #[test]
    fn text_edit_state_utf8_cjk_selection_word_nav_and_editing() {
        let mut s = TextEditState::new("hello 世界 foo_bar");
        assert_eq!(s.cursor(), s.len());
        assert!(!s.has_selection());

        // Select word at "世界"
        let cjk_start = "hello ".len();
        s.select_word_at(cjk_start + 1); // intentionally inside multi-byte UTF-8 char
        assert_eq!(s.selected_text(), Some("世界"));

        // Insert replaces active selection cleanly
        assert!(s.insert_single_line("Pawsh\r\n"));
        assert_eq!(s.text(), "hello Pawsh foo_bar");
        assert!(!s.has_selection());

        // Shift+Word left selects "Pawsh"
        assert!(s.move_left(true, true));
        assert_eq!(s.selected_text(), Some("Pawsh"));

        // Backspace deletes active selection
        assert!(s.backspace());
        assert_eq!(s.text(), "hello  foo_bar");

        // Select All + Delete
        s.select_all();
        assert_eq!(s.selected_text(), Some("hello  foo_bar"));
        assert!(s.delete());
        assert!(s.is_empty());
        assert_eq!(s.cursor(), 0);
    }

    #[test]
    fn mask_byte_mapping_handles_multibyte_unicode_secrets() {
        let secret = "a密🔐z";
        for (byte_idx, _) in secret.char_indices() {
            let mb = source_byte_to_mask_byte(secret, byte_idx);
            assert_eq!(mask_byte_to_source_byte(secret, mb), byte_idx);
        }
        let end_mb = source_byte_to_mask_byte(secret, secret.len());
        assert_eq!(mask_byte_to_source_byte(secret, end_mb), secret.len());
    }

    #[gpui_kit::test]
    fn text_edit_state_clipboard_shortcuts_and_masked_guard(cx: &mut TestAppContext) {
        let mut state = TextEditState::new("alpha beta gamma");

        cx.update(|cx| {
            // Ctrl/Cmd+A selects all
            assert_eq!(
                state.handle_keystroke(&primary_key("a"), cx, false),
                TextEditOutcome::SelectionChanged
            );
            assert_eq!(state.selected_text(), Some("alpha beta gamma"));

            // Ctrl/Cmd+C copies selection to clipboard
            assert_eq!(
                state.handle_keystroke(&primary_key("c"), cx, false),
                TextEditOutcome::SelectionChanged
            );
            assert_eq!(
                cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
                Some("alpha beta gamma")
            );

            // Move left collapses to start, Shift+Ctrl/Alt+Right selects "alpha"
            state.handle_keystroke(&make_key("left", false, false, false, false), cx, false);
            assert_eq!(state.cursor(), 0);
            state.handle_keystroke(&word_mod_key("right", true), cx, false);
            assert_eq!(state.selected_text(), Some("alpha"));

            // Ctrl/Cmd+X cuts "alpha" to clipboard
            assert_eq!(
                state.handle_keystroke(&primary_key("x"), cx, false),
                TextEditOutcome::TextChanged
            );
            assert_eq!(state.text(), " beta gamma");
            assert_eq!(
                cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
                Some("alpha")
            );

            // End + Space + Ctrl/Cmd+V pastes "alpha" at end
            state.handle_keystroke(&make_key("end", false, false, false, false), cx, false);
            state.handle_keystroke(&make_key("space", false, false, false, false), cx, false);
            assert_eq!(
                state.handle_keystroke(&primary_key("v"), cx, false),
                TextEditOutcome::TextChanged
            );
            assert_eq!(state.text(), " beta gamma alpha");

            // Masked secret field MUST NOT copy or cut to clipboard, while paste & select-all work!
            cx.write_to_clipboard(ClipboardItem::new_string("sentinel".to_string()));
            let mut secret = TextEditState::new("top-secret");
            secret.handle_keystroke(&primary_key("a"), cx, true);
            assert_eq!(secret.selected_text(), Some("top-secret"));
            assert_eq!(
                secret.handle_keystroke(&primary_key("c"), cx, true),
                TextEditOutcome::SelectionChanged
            );
            assert_eq!(
                cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
                Some("sentinel")
            );
            assert_eq!(
                secret.handle_keystroke(&primary_key("x"), cx, true),
                TextEditOutcome::SelectionChanged
            );
            assert_eq!(secret.text(), "top-secret");
            assert_eq!(
                secret.handle_keystroke(&primary_key("v"), cx, true),
                TextEditOutcome::TextChanged
            );
            assert_eq!(secret.text(), "sentinel");
        });
    }

    struct InteractiveInputHarness {
        edit: Rc<RefCell<TextEditState>>,
        focused: Rc<Cell<bool>>,
    }

    impl Render for InteractiveInputHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let theme = ComponentTheme::dark_default();
            let edit_ref = Rc::clone(&self.edit);
            let focused_ref = Rc::clone(&self.focused);
            let state_snapshot = self.edit.borrow().clone();
            div().w(ui_rem(320.0)).p(ui_rem(12.0)).child(
                TextInput::from_state("test-drag-input", &state_snapshot, &theme)
                    .focused(self.focused.get())
                    .motion(MotionPolicy::instant())
                    .on_focus(move |_, _| focused_ref.set(true))
                    .on_selection_change(move |anchor, cursor, _, _| {
                        edit_ref.borrow_mut().set_selection(anchor, cursor);
                    }),
            )
        }
    }

    #[gpui_kit::test]
    fn text_input_supports_click_drag_double_and_triple_click_selection(cx: &mut TestAppContext) {
        use gpui_kit::PlatformInput;

        let edit = Rc::new(RefCell::new(TextEditState::new("hello pawsh world")));
        let focused = Rc::new(Cell::new(false));
        let edit_view = Rc::clone(&edit);
        let focused_view = Rc::clone(&focused);

        let window = cx.open_window(size(px(400.0), px(120.0)), move |_, _| {
            InteractiveInputHarness {
                edit: edit_view,
                focused: focused_view,
            }
        });
        cx.run_until_parked();
        cx.update_window(window.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let dispatch = |cx: &mut TestAppContext, ev: PlatformInput| {
            cx.update_window(window.into(), |_, window, cx| {
                window.dispatch_event(ev, cx);
            })
            .unwrap();
        };

        // 1. Click near start and drag across the text box -> focuses and selects a non-empty range.
        let y = px(27.0);
        dispatch(
            cx,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(22.0), y),
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
        );
        assert!(focused.get(), "clicking input should focus it");
        dispatch(
            cx,
            PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(110.0), y),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            }),
        );
        dispatch(
            cx,
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: point(px(110.0), y),
                modifiers: Modifiers::default(),
                click_count: 1,
            }),
        );
        cx.run_until_parked();
        assert!(
            edit.borrow().has_selection(),
            "mouse drag across TextInput must produce a non-empty selection"
        );

        // 2. Triple-click selects the entire text string.
        dispatch(
            cx,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(40.0), y),
                modifiers: Modifiers::default(),
                click_count: 3,
                first_mouse: false,
            }),
        );
        cx.run_until_parked();
        assert_eq!(edit.borrow().selected_text(), Some("hello pawsh world"));

        // 3. Double-click selects a single word (not the entire 3-word string).
        dispatch(
            cx,
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: point(px(26.0), y),
                modifiers: Modifiers::default(),
                click_count: 2,
                first_mouse: false,
            }),
        );
        cx.run_until_parked();
        let dbl_sel = edit.borrow().selected_text().map(str::to_string);
        assert!(
            matches!(dbl_sel.as_deref(), Some("hello" | "pawsh" | "world")),
            "double-click should select a word, got {dbl_sel:?}"
        );
    }
}
