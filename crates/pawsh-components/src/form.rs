//! Shared form layout wrappers (`FormField`, `labeled_field`, `labeled_input`) and
//! modifier-safe keyboard/clipboard dispatch (`FormKeyDispatch`, `FormKeyAction`) for
//! `TextEditState`-backed dialogs and modals.
//!
//! Eliminates per-plugin labeled-input boilerplate and prevents common keyboard bugs such as
//! ignoring `Shift+Tab` reverse cycling, matching modified `Enter`/`Escape`, or copying masked
//! password fields.

use crate::a11y::is_escape_key;
use crate::input::{TextEditOutcome, TextEditState, TextInput};
use crate::scale::ui_rem;
use crate::tokens::ComponentTheme;
use gpui_kit::{
    AnyElement, App, FontWeight, IntoElement, Keystroke, ParentElement, RenderOnce, SharedString,
    Styled, Window, div,
};

/// Labeled form field container stacking a caption label, control child, and optional helper
/// description or validation error message using `ui_rem` spacing.
#[derive(IntoElement)]
pub struct FormField {
    label: SharedString,
    description: Option<SharedString>,
    error: Option<SharedString>,
    required: bool,
    child: Option<AnyElement>,
    theme: ComponentTheme,
}

impl FormField {
    /// Creates a new labeled form field wrapper.
    #[must_use]
    pub fn new(label: impl Into<SharedString>, theme: &ComponentTheme) -> Self {
        Self {
            label: label.into(),
            description: None,
            error: None,
            required: false,
            child: None,
            theme: *theme,
        }
    }

    /// Sets an optional muted helper caption displayed below the field control.
    #[must_use]
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Sets an optional danger-toned validation error message displayed below the field control.
    #[must_use]
    pub fn error(mut self, error: impl Into<SharedString>) -> Self {
        self.error = Some(error.into());
        self
    }

    /// Displays a subtle required indicator (`*`) next to the label.
    #[must_use]
    pub fn required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    /// Attaches the primary control element inside this field.
    #[must_use]
    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.child = Some(child.into_any_element());
        self
    }
}

impl RenderOnce for FormField {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let ct = self.theme;
        let gap = ct.metrics.form_field_gap;
        let mut label_row = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(3.0))
            .child(
                div()
                    .text_size(ui_rem(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if ct.high_contrast {
                        ct.text
                    } else {
                        ct.text_muted
                    })
                    .child(self.label),
            );
        if self.required {
            label_row = label_row.child(
                div()
                    .text_size(ui_rem(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ct.accent)
                    .child("*"),
            );
        }

        let mut col = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(gap))
            .child(label_row);

        if let Some(child) = self.child {
            col = col.child(child);
        }
        if let Some(err) = self.error {
            col = col.child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(10.5))
                    .text_color(ct.danger)
                    .child(err),
            );
        } else if let Some(desc) = self.description {
            col = col.child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(10.5))
                    .text_color(ct.text_muted)
                    .child(desc),
            );
        }

        col
    }
}

/// Wraps any control element in a standard [`FormField`].
#[inline]
#[must_use]
pub fn labeled_field(
    label: impl Into<SharedString>,
    child: impl IntoElement,
    theme: &ComponentTheme,
) -> FormField {
    FormField::new(label, theme).child(child)
}

/// Wraps a configured [`TextInput`] in a standard [`FormField`].
#[inline]
#[must_use]
pub fn labeled_input(
    label: impl Into<SharedString>,
    input: TextInput,
    theme: &ComponentTheme,
) -> FormField {
    FormField::new(label, theme).child(input)
}

/// High-level outcome produced by [`FormKeyDispatch::dispatch_keystroke`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FormKeyAction {
    /// Unmodified `Escape` pressed — caller should dismiss/cancel the dialog.
    Dismiss,
    /// Unmodified `Enter` pressed — caller should submit the form.
    Submit,
    /// Unmodified `Tab` pressed — caller should move focus to the next field.
    FocusNext,
    /// `Shift+Tab` pressed — caller should move focus to the previous field.
    FocusPrev,
    /// Active [`TextEditState`] handled an editing, navigation, or clipboard keystroke.
    Edited(TextEditOutcome),
    /// Keystroke was not a form navigation/edit trigger (callers in modal dialogs typically still
    /// consume it to prevent leakage to underlying terminal panes).
    Consumed,
}

/// Stateless, modifier-safe keyboard & clipboard dispatcher for modal/drawer forms backed by
/// [`TextEditState`].
pub struct FormKeyDispatch;

impl FormKeyDispatch {
    /// Returns `true` when `keystroke` is an unmodified `Enter` key.
    #[inline]
    #[must_use]
    pub fn is_submit_key(keystroke: &Keystroke) -> bool {
        let m = &keystroke.modifiers;
        !m.control && !m.alt && !m.platform && !m.shift && !m.function && keystroke.key == "enter"
    }

    /// Returns `Some(false)` for unmodified `Tab`, `Some(true)` for `Shift+Tab`, or `None` for
    /// other keys or when `Ctrl`/`Alt`/`Meta`/`Fn` modifiers are held.
    #[inline]
    #[must_use]
    pub fn tab_direction(keystroke: &Keystroke) -> Option<bool> {
        let m = &keystroke.modifiers;
        if m.control || m.alt || m.platform || m.function || keystroke.key != "tab" {
            return None;
        }
        Some(m.shift)
    }

    /// Dispatches form-level keys (`Escape`, `Enter`, `Tab`, `Shift+Tab`) and delegates remaining
    /// editing/clipboard keystrokes to `edit` (honoring `masked` for password fields).
    #[must_use]
    pub fn dispatch_keystroke(
        keystroke: &Keystroke,
        edit: Option<&mut TextEditState>,
        masked: bool,
        cx: &mut App,
    ) -> FormKeyAction {
        if is_escape_key(keystroke) {
            return FormKeyAction::Dismiss;
        }
        if Self::is_submit_key(keystroke) {
            return FormKeyAction::Submit;
        }
        if let Some(reverse) = Self::tab_direction(keystroke) {
            return if reverse {
                FormKeyAction::FocusPrev
            } else {
                FormKeyAction::FocusNext
            };
        }
        if let Some(state) = edit {
            let outcome = state.handle_keystroke(keystroke, cx, masked);
            if outcome != TextEditOutcome::Ignored {
                return FormKeyAction::Edited(outcome);
            }
        }
        FormKeyAction::Consumed
    }

    /// Variant of [`Self::dispatch_keystroke`] applying `paste_filter` to pasted text and space
    /// input in `edit`.
    #[must_use]
    pub fn dispatch_keystroke_with_filter(
        keystroke: &Keystroke,
        edit: Option<&mut TextEditState>,
        masked: bool,
        cx: &mut App,
        paste_filter: impl FnMut(char) -> bool,
    ) -> FormKeyAction {
        if is_escape_key(keystroke) {
            return FormKeyAction::Dismiss;
        }
        if Self::is_submit_key(keystroke) {
            return FormKeyAction::Submit;
        }
        if let Some(reverse) = Self::tab_direction(keystroke) {
            return if reverse {
                FormKeyAction::FocusPrev
            } else {
                FormKeyAction::FocusNext
            };
        }
        if let Some(state) = edit {
            let outcome = state.handle_keystroke_with_filter(keystroke, cx, masked, paste_filter);
            if outcome != TextEditOutcome::Ignored {
                return FormKeyAction::Edited(outcome);
            }
        }
        FormKeyAction::Consumed
    }

    /// Secret-aware clipboard copy helper for `UiPlugin::handle_copy`.
    ///
    /// Always returns a `String` (empty when `masked == true` or no text is selected) so callers
    /// can return `Some(FormKeyDispatch::handle_copy(edit, masked))` to consume `Cmd/Ctrl+C`
    /// cleanly without leaking secrets or falling through to terminal copy.
    #[inline]
    #[must_use]
    pub fn handle_copy(edit: &TextEditState, masked: bool) -> String {
        edit.copy_text(masked).unwrap_or_default()
    }

    /// Single-line paste helper returning `true` when `edit` was modified.
    #[inline]
    pub fn handle_paste(edit: &mut TextEditState, text: &str) -> bool {
        edit.insert_single_line(text)
    }

    /// Filtered paste helper returning `true` when `edit` was modified.
    #[inline]
    pub fn handle_paste_filtered(
        edit: &mut TextEditState,
        text: &str,
        filter: impl FnMut(char) -> bool,
    ) -> bool {
        edit.insert_filtered(text, filter)
    }

    /// Cycles focus forward or backward through `fields` with clean wrap-around.
    #[must_use]
    pub fn cycle_focus<T: Copy + PartialEq>(
        fields: &[T],
        current: Option<T>,
        reverse: bool,
    ) -> Option<T> {
        if fields.is_empty() {
            return None;
        }
        let len = fields.len();
        match current.and_then(|cur| fields.iter().position(|f| *f == cur)) {
            Some(idx) => {
                let next_idx = if reverse {
                    (idx + len - 1) % len
                } else {
                    (idx + 1) % len
                };
                Some(fields[next_idx])
            }
            None => Some(if reverse { fields[len - 1] } else { fields[0] }),
        }
    }
}
