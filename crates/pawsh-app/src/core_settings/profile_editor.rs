//! Centered Z5 Local Terminal Profile Appearance editor dialog with embedded Live Preview (`P2.3`).
//!
//! Allows customizing per-profile Theme, Font family, Font size, Line height, Cursor shape & blink,
//! Pane opacity, and Background image for any discovered local shell profile — working identically
//! in both full builds and `--no-default-features` Core-only mode.

use crate::i18n::AppSettingsKey;
use crate::workbench::a11y::{A11Y_NODE_PROFILE_EDITOR_CANCEL, A11Y_NODE_PROFILE_EDITOR_SAVE};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, Keystroke, ParentElement,
    SharedString, Styled, Window, div, px,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, ControlSize, Divider, Modal, TextEditOutcome, Tone, ui_rem,
};
use pawsh_config::TerminalSettings;
use pawsh_core::{AppearanceOverrides, I18nSnapshot};
use pawsh_motion::MotionPolicy;
use pawsh_plugin_api::ServiceRegistry;
use pawsh_term::{LocalProfileKind, LocalTerminalProfile};
use pawsh_ui::icons::{IconName, render_icon};
use pawsh_ui::{
    AppearanceDraftField, AppearanceEditorAction, AppearanceEditorCallback, AppearanceEditorDraft,
    AppearanceEditorProps, I18nUiExt, ResolvedTheme, render_appearance_editor_section,
};
use std::rc::Rc;

/// Interactive actions emitted by the Local Terminal Profile Appearance editor modal.
#[derive(Clone, Debug, PartialEq)]
pub enum CoreProfileEditorAction {
    Appearance(AppearanceEditorAction),
    SetBackgroundImagePath(String),
    Save,
    Cancel,
}

/// Callback invoked when the user interacts with [`render_local_profile_editor_modal`].
pub type CoreProfileEditorCallback = Rc<dyn Fn(CoreProfileEditorAction, &mut Window, &mut App)>;

/// Outcome returned by [`CoreProfileEditorState::handle_key_down`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileEditorKeyOutcome {
    Consumed,
    Save,
    Cancel,
    Ignored,
}

/// Active modal draft state for editing a local terminal profile's appearance overrides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreProfileEditorState {
    pub profile_id: String,
    pub profile_name: String,
    pub profile_kind: LocalProfileKind,
    pub shell_program: Option<String>,
    pub appearance: AppearanceEditorDraft,
    pub focused_field: Option<AppearanceDraftField>,
    pub focused_a11y_node: Option<pawsh_ui::a11y::A11yNodeId>,
}

impl CoreProfileEditorState {
    /// Opens an editor pre-populated with `profile`'s current `overrides` (expanded by default).
    #[must_use]
    pub fn from_profile(
        profile: &LocalTerminalProfile,
        overrides: Option<&AppearanceOverrides>,
    ) -> Self {
        Self {
            profile_id: profile.id.clone(),
            profile_name: profile.name.clone(),
            profile_kind: profile.kind,
            shell_program: profile.shell.program.clone(),
            appearance: AppearanceEditorDraft::from_overrides(overrides, true),
            focused_field: None,
            focused_a11y_node: None,
        }
    }

    /// Inserts committed printable / IME text into the focused appearance text input, if any.
    pub fn insert_text(&mut self, text: &str) -> bool {
        match self.focused_field {
            Some(AppearanceDraftField::FontFamily) => {
                self.appearance.font_family.insert_single_line(text)
            }
            Some(AppearanceDraftField::BackgroundImage) => {
                self.appearance.background_image.insert_single_line(text)
            }
            None => false,
        }
    }

    /// Handles keyboard navigation, text editing, `Escape` (cancel), and `Enter` (save).
    pub fn handle_key_down(&mut self, ks: &Keystroke, cx: &mut App) -> ProfileEditorKeyOutcome {
        let no_cmd = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
        if ks.key == "escape" && no_cmd {
            return ProfileEditorKeyOutcome::Cancel;
        }
        if ks.key == "tab" && no_cmd {
            self.focused_field = match (self.focused_field, ks.modifiers.shift) {
                (None, false) | (Some(AppearanceDraftField::BackgroundImage), true) => {
                    Some(AppearanceDraftField::FontFamily)
                }
                (Some(AppearanceDraftField::FontFamily), false) | (None, true) => {
                    Some(AppearanceDraftField::BackgroundImage)
                }
                (Some(AppearanceDraftField::BackgroundImage), false)
                | (Some(AppearanceDraftField::FontFamily), true) => None,
            };
            return ProfileEditorKeyOutcome::Consumed;
        }
        if ks.key == "enter" && no_cmd {
            return ProfileEditorKeyOutcome::Save;
        }
        if let Some(field) = self.focused_field {
            let edit = match field {
                AppearanceDraftField::FontFamily => &mut self.appearance.font_family,
                AppearanceDraftField::BackgroundImage => &mut self.appearance.background_image,
            };
            match edit.handle_keystroke(ks, cx, false) {
                TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                    return ProfileEditorKeyOutcome::Consumed;
                }
                TextEditOutcome::Ignored => {}
            }
        }
        ProfileEditorKeyOutcome::Ignored
    }
}

/// Props passed to [`render_local_profile_editor_modal`].
pub struct LocalProfileEditorModalProps<'a> {
    pub editor: &'a CoreProfileEditorState,
    pub global_theme: &'a ResolvedTheme,
    pub global_terminal: &'a TerminalSettings,
    pub services: &'a ServiceRegistry,
    pub i18n: &'a I18nSnapshot,
    pub motion: MotionPolicy,
}

/// Renders the centered Z5 Local Terminal Profile Appearance editor dialog with embedded
/// Live Preview mini terminal card.
pub fn render_local_profile_editor_modal(
    props: &LocalProfileEditorModalProps<'_>,
    on_action: &CoreProfileEditorCallback,
) -> AnyElement {
    let editor = props.editor;
    let theme = props.global_theme;
    let ct = &theme.components;
    let motion = props.motion;
    let i18n = props.i18n;

    let cb_appearance_outer = Rc::clone(on_action);
    let appearance_cb: AppearanceEditorCallback = Rc::new(move |action, window, cx| {
        cb_appearance_outer(CoreProfileEditorAction::Appearance(action), window, cx);
    });

    let appearance_props = AppearanceEditorProps {
        id_prefix: "local-profile",
        draft: &editor.appearance,
        focused_field: editor.focused_field,
        global_theme: theme,
        global_terminal: props.global_terminal,
        services: props.services,
        env_style: None,
        sample_title: &editor.profile_name,
        locale: i18n.locale(),
        motion,
    };

    let shell_subtitle = editor
        .shell_program
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| editor.profile_kind.label());

    let profile_summary = div()
        .w_full()
        .px(ui_rem(10.0))
        .py(ui_rem(8.0))
        .rounded(ui_rem(ct.radius_sm))
        .bg(ct.control_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(8.0))
                .child(render_icon(
                    crate::workbench::titlebar::local_profile_icon(editor.profile_kind),
                    15.0,
                    theme.accent,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(ui_rem(1.5))
                        .child(
                            div()
                                .min_w(px(0.0))
                                .text_size(ui_rem(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(editor.profile_name.clone()),
                        )
                        .child(
                            div()
                                .min_w(px(0.0))
                                .text_size(ui_rem(10.5))
                                .text_color(ct.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(shell_subtitle.to_string()),
                        ),
                ),
        )
        .child(
            Badge::new(editor.profile_kind.label(), ct)
                .tone(Tone::Accent)
                .size(ControlSize::Xs),
        );

    let body = div()
        .id("local-profile-editor-body")
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(profile_summary)
        .child(Divider::horizontal(ct).margin(0.0))
        .child(render_appearance_editor_section(
            &appearance_props,
            &appearance_cb,
        ));

    let cb_cancel = Rc::clone(on_action);
    let cb_dismiss = Rc::clone(on_action);
    let cb_save = Rc::clone(on_action);

    let cancel_label = i18n.msg_shared(AppSettingsKey::ProfileAppearanceCancel);
    let save_label = i18n.msg_shared(AppSettingsKey::ProfileAppearanceSave);
    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(8.0))
        .child(
            Button::new("local-profile-editor-cancel", cancel_label.clone(), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .a11y_label(cancel_label)
                .focus_ring(editor.focused_a11y_node == Some(A11Y_NODE_PROFILE_EDITOR_CANCEL))
                .motion(motion)
                .on_click(move |window, cx| {
                    cb_cancel(CoreProfileEditorAction::Cancel, window, cx);
                }),
        )
        .child(
            Button::new("local-profile-editor-save", save_label.clone(), ct)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .a11y_label(save_label)
                .focus_ring(editor.focused_a11y_node == Some(A11Y_NODE_PROFILE_EDITOR_SAVE))
                .motion(motion)
                .on_click(move |window, cx| {
                    cb_save(CoreProfileEditorAction::Save, window, cx);
                }),
        );

    let title = SharedString::from(i18n.fmt(AppSettingsKey::profile_appearance_title(
        editor.profile_name.as_str(),
    )));

    Modal::new("local-profile-editor-modal", ct)
        .width(560.0)
        .max_width(560.0)
        .max_height(660.0)
        .scrollable(true)
        .icon(IconName::Palette)
        .title(title)
        .close_icon(IconName::Close)
        .close_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClose))
        .motion(motion)
        .on_dismiss(move |window, cx| {
            cb_dismiss(CoreProfileEditorAction::Cancel, window, cx);
        })
        .footer(footer)
        .child(body)
        .into_any_element()
}
