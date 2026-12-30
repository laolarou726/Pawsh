//! Reusable file/directory path input row (`PathInputRow`) pairing any [`crate::TextInput`]
//! (or custom input element) with consistent, motion-aware Browse button(s) for single file,
//! multiple files, directory, dual file-or-directory, and save-location pickers.

use crate::button::{Button, ButtonVariant, IconButton};
use crate::icon::IconSource;
use crate::tokens::{ClickHandler, ComponentTheme, ControlSize, resolve_motion, ui_rem};
use gpui_kit::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
};
use pawsh_motion::MotionPolicy;
use std::rc::Rc;

/// Native picker target mode for [`PathInputRow`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PathPickerMode {
    /// Pick a single existing file.
    #[default]
    File,
    /// Pick one or more existing files.
    MultipleFiles,
    /// Pick a single existing directory/folder.
    Directory,
    /// Allow choosing either a file or a directory by showing distinct File + Folder browse
    /// buttons (platform-safe on Windows, where `IFileOpenDialog`'s `FOS_PICKFOLDERS` flag is
    /// mutually exclusive with selecting files).
    FileOrDirectory,
    /// Pick a destination file path to create/save.
    SaveFile,
}

impl PathPickerMode {
    /// Returns `true` when this mode renders distinct file and folder browse buttons.
    #[inline]
    #[must_use]
    pub const fn is_dual(self) -> bool {
        matches!(self, Self::FileOrDirectory)
    }
}

/// Reusable horizontal input row pairing an expanding text input (`flex_1().min_w(0)`) with
/// one or two Browse buttons (plus optional extra trailing actions such as Apply/Load).
#[derive(IntoElement)]
pub struct PathInputRow {
    id_prefix: SharedString,
    input: AnyElement,
    mode: PathPickerMode,
    size: ControlSize,
    disabled: bool,
    compact: bool,
    browse_icon: IconSource,
    file_icon: Option<IconSource>,
    browse_label: SharedString,
    browse_tooltip: Option<SharedString>,
    folder_label: Option<SharedString>,
    folder_tooltip: Option<SharedString>,
    on_browse: Option<ClickHandler>,
    on_browse_folder: Option<ClickHandler>,
    extra_trailing: Vec<AnyElement>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
}

impl PathInputRow {
    /// Creates a new [`PathInputRow`] wrapping `input` with a Browse button styled using `theme`.
    #[must_use]
    pub fn new(
        id_prefix: impl Into<SharedString>,
        input: impl IntoElement,
        mode: PathPickerMode,
        browse_icon: impl Into<IconSource>,
        browse_label: impl Into<SharedString>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id_prefix: id_prefix.into(),
            input: input.into_any_element(),
            mode,
            size: ControlSize::Sm,
            disabled: false,
            compact: false,
            browse_icon: browse_icon.into(),
            file_icon: None,
            browse_label: browse_label.into(),
            browse_tooltip: None,
            folder_label: None,
            folder_tooltip: None,
            on_browse: None,
            on_browse_folder: None,
            extra_trailing: Vec::new(),
            theme: *theme,
            motion: None,
        }
    }

    /// Sets the [`ControlSize`] of the Browse button(s) to match the paired input.
    #[must_use]
    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    /// Disables the Browse button(s) when `disabled` is `true`.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Uses compact icon-only [`IconButton`] controls (with accessible tooltips) for narrow rows.
    #[must_use]
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    /// Overrides the icon used for the file browse button in [`PathPickerMode::FileOrDirectory`].
    #[must_use]
    pub fn file_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.file_icon = Some(icon.into());
        self
    }

    /// Sets the tooltip and accessible label for the primary Browse button.
    #[must_use]
    pub fn browse_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.browse_tooltip = Some(tooltip.into());
        self
    }

    /// Sets the label for the folder button in [`PathPickerMode::FileOrDirectory`] mode.
    #[must_use]
    pub fn folder_label(mut self, label: impl Into<SharedString>) -> Self {
        self.folder_label = Some(label.into());
        self
    }

    /// Sets the tooltip and accessible label for the folder button in
    /// [`PathPickerMode::FileOrDirectory`] mode.
    #[must_use]
    pub fn folder_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.folder_tooltip = Some(tooltip.into());
        self
    }

    /// Sets the explicit [`MotionPolicy`] override for the Browse button(s).
    #[must_use]
    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    /// Attaches the click handler for the primary Browse button (or the File button in
    /// [`PathPickerMode::FileOrDirectory`] mode).
    #[must_use]
    pub fn on_browse(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_browse = Some(Rc::new(handler));
        self
    }

    /// Attaches the click handler for the Folder button in [`PathPickerMode::FileOrDirectory`] mode.
    #[must_use]
    pub fn on_browse_folder(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_browse_folder = Some(Rc::new(handler));
        self
    }

    /// Appends an extra trailing control (such as an Apply or Load button) on the same row.
    #[must_use]
    pub fn extra_trailing(mut self, element: impl IntoElement) -> Self {
        self.extra_trailing.push(element.into_any_element());
        self
    }

    fn build_browse_control(
        id: SharedString,
        label: SharedString,
        tooltip: Option<SharedString>,
        icon: IconSource,
        style: &BrowseButtonStyle,
        handler: Option<ClickHandler>,
    ) -> AnyElement {
        let a11y_text = tooltip.clone().unwrap_or_else(|| label.clone());
        if style.compact {
            let mut btn = IconButton::new(id, icon, &style.theme)
                .variant(ButtonVariant::Secondary)
                .size(style.size)
                .disabled(style.disabled)
                .tooltip(a11y_text.clone())
                .a11y_label(a11y_text)
                .motion(style.policy);
            if let Some(cb) = handler {
                btn = btn.on_click(move |window, cx| cb(window, cx));
            }
            btn.into_any_element()
        } else {
            let mut btn = Button::new(id, label, &style.theme)
                .variant(ButtonVariant::Secondary)
                .size(style.size)
                .icon(icon)
                .disabled(style.disabled)
                .a11y_label(a11y_text)
                .motion(style.policy);
            if let Some(tip) = tooltip {
                btn = btn.tooltip(tip);
            }
            if let Some(cb) = handler {
                btn = btn.on_click(move |window, cx| cb(window, cx));
            }
            btn.into_any_element()
        }
    }
}

struct BrowseButtonStyle {
    compact: bool,
    size: ControlSize,
    disabled: bool,
    policy: MotionPolicy,
    theme: ComponentTheme,
}

impl RenderOnce for PathInputRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = BrowseButtonStyle {
            compact: self.compact,
            size: self.size,
            disabled: self.disabled,
            policy: resolve_motion(self.motion, cx),
            theme: self.theme,
        };
        let id_prefix = self.id_prefix;

        let mut row = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(6.0))
            .child(div().flex_1().min_w(ui_rem(0.0)).child(self.input));

        if self.mode.is_dual() {
            let file_icon = self.file_icon.unwrap_or_else(|| self.browse_icon.clone());
            let file_btn = Self::build_browse_control(
                SharedString::from(format!("{id_prefix}-browse-file")),
                self.browse_label.clone(),
                self.browse_tooltip.clone(),
                file_icon,
                &style,
                self.on_browse,
            );
            let folder_label = self.folder_label.unwrap_or(self.browse_label);
            let folder_btn = Self::build_browse_control(
                SharedString::from(format!("{id_prefix}-browse-folder")),
                folder_label,
                self.folder_tooltip,
                self.browse_icon,
                &style,
                self.on_browse_folder,
            );
            row = row.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(5.0))
                    .child(file_btn)
                    .child(folder_btn),
            );
        } else {
            let browse_btn = Self::build_browse_control(
                SharedString::from(format!("{id_prefix}-browse")),
                self.browse_label,
                self.browse_tooltip,
                self.browse_icon,
                &style,
                self.on_browse,
            );
            row = row.child(div().flex_shrink_0().child(browse_btn));
        }

        for trailing in self.extra_trailing {
            row = row.child(div().flex_shrink_0().child(trailing));
        }

        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_picker_mode_dual_classification() {
        assert!(!PathPickerMode::File.is_dual());
        assert!(!PathPickerMode::MultipleFiles.is_dual());
        assert!(!PathPickerMode::Directory.is_dual());
        assert!(PathPickerMode::FileOrDirectory.is_dual());
        assert!(!PathPickerMode::SaveFile.is_dual());
    }
}
