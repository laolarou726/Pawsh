//! Centered 440px frosted glass Add / Edit SSH Host modal (`docs/design-spec.md` §2.3).
//!
//! Supports editing Name, Hostname, Port, Username, Group, Authentication Method
//! (`SSH Agent`, `Private Key`, `Password`), Identity File path, Jump Host, Startup
//! Command, Color Tag, and Favorite toggle, with inline validation and Save / Cancel / Delete.

use crate::chrome::GlassTokens;
use crate::ssh_ui::{
    HostAuthChoice, HostDraftField, SshInputFocus, SshUiAction, SshUiActionHandler, SshUiState,
};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px, rgba,
};

/// Renders the centered Z5 Add / Edit SSH Host modal.
pub fn render_host_editor_modal(
    ui_state: &SshUiState,
    theme: &ResolvedTheme,
    on_action: &SshUiActionHandler,
) -> impl IntoElement {
    let glass = GlassTokens::from_theme(theme);
    let draft = &ui_state.host_draft;
    let is_editing = draft.editing_profile_id.is_some();

    let dismiss_scrim = on_action.clone();
    let close_x = on_action.clone();
    let cancel_btn = on_action.clone();
    let save_btn = on_action.clone();
    let draft_for_save = draft.clone();

    let hover_bg = glass.z3_hover;
    let hover_fg = theme.text;

    // Header (48px)
    let header = div()
        .h(px(48.0))
        .w_full()
        .px(px(16.0))
        .border_b_1()
        .border_color(glass.hairline)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(6.0))
                        .bg(glass.accent_tint)
                        .border_1()
                        .border_color(glass.accent_border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(theme.accent)
                        .child("◈"),
                )
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(if is_editing {
                            "Edit SSH Host"
                        } else {
                            "New SSH Host"
                        }),
                ),
        )
        .child(
            div()
                .id("host-editor-close")
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.text_muted)
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .on_click(move |_ev, window, cx| {
                    close_x(SshUiAction::CancelModal, window, cx);
                })
                .child("×"),
        );

    // Auth method segmented selector
    let auth_selector = render_auth_segmented(draft.auth, theme, &glass, on_action);

    // Conditional auth detail row
    let auth_detail: AnyElement = match draft.auth {
        HostAuthChoice::PrivateKey => render_text_field(
            "Identity File",
            HostDraftField::IdentityFile,
            &draft.identity_file,
            "~/.ssh/id_ed25519",
            ui_state.focused_input,
            theme,
            &glass,
            on_action,
        ),
        HostAuthChoice::Agent => div()
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(6.0))
            .bg(glass.z3_elevated)
            .border_1()
            .border_color(glass.hairline)
            .text_size(px(11.0))
            .text_color(theme.text_muted)
            .child("Uses your system SSH agent (SSH_AUTH_SOCK / OpenSSH Agent / Pageant).")
            .into_any_element(),
        HostAuthChoice::Password => div()
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(6.0))
            .bg(glass.z3_elevated)
            .border_1()
            .border_color(glass.hairline)
            .text_size(px(11.0))
            .text_color(theme.text_muted)
            .child("Password is requested securely on connect and never persisted to disk.")
            .into_any_element(),
    };

    // Color tag + Favorite toggle row
    let fav_action = on_action.clone();
    let tag_fav_row = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(render_color_tag_picker(
            draft.color_tag.as_deref(),
            theme,
            &glass,
            on_action,
        ))
        .child(
            div()
                .id("host-editor-favorite")
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if draft.favorite {
                    glass.warning_tint
                } else {
                    glass.z3_elevated
                })
                .border_1()
                .border_color(if draft.favorite {
                    glass.warning_border
                } else {
                    glass.elevated_border
                })
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if draft.favorite {
                    theme.warning
                } else {
                    theme.text_muted
                })
                .on_click(move |_ev, window, cx| {
                    fav_action(SshUiAction::ToggleHostDraftFavorite, window, cx);
                })
                .child(if draft.favorite { "★" } else { "☆" })
                .child("Favorite"),
        );

    // Form body
    let mut body = div()
        .id("host-editor-body")
        .p(px(16.0))
        .max_h(px(470.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(render_text_field(
            "Profile Name",
            HostDraftField::Name,
            &draft.name,
            "e.g. prod-api-01 (defaults to user@host)",
            ui_state.focused_input,
            theme,
            &glass,
            on_action,
        ))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    "Hostname / IP *",
                    HostDraftField::Hostname,
                    &draft.hostname,
                    "10.0.1.42 or host.example.com",
                    ui_state.focused_input,
                    theme,
                    &glass,
                    on_action,
                )))
                .child(div().w(px(82.0)).flex_shrink_0().child(render_text_field(
                    "Port",
                    HostDraftField::Port,
                    &draft.port,
                    "22",
                    ui_state.focused_input,
                    theme,
                    &glass,
                    on_action,
                ))),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    "Username *",
                    HostDraftField::Username,
                    &draft.username,
                    "ubuntu",
                    ui_state.focused_input,
                    theme,
                    &glass,
                    on_action,
                )))
                .child(
                    div()
                        .w(px(142.0))
                        .flex_shrink_0()
                        .child(render_text_field(
                            "Group",
                            HostDraftField::Group,
                            &draft.group,
                            "Production",
                            ui_state.focused_input,
                            theme,
                            &glass,
                            on_action,
                        )),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child("Authentication Method"),
                )
                .child(auth_selector)
                .child(auth_detail),
        )
        .child(tag_fav_row)
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    "Jump Host (optional)",
                    HostDraftField::JumpHost,
                    &draft.jump_host,
                    "bastion.example.com",
                    ui_state.focused_input,
                    theme,
                    &glass,
                    on_action,
                )))
                .child(div().flex_1().min_w(px(0.0)).child(render_text_field(
                    "Startup Command (optional)",
                    HostDraftField::StartupCommand,
                    &draft.startup_command,
                    "tmux attach || tmux",
                    ui_state.focused_input,
                    theme,
                    &glass,
                    on_action,
                ))),
        );

    if let Some(err) = &draft.validation_error {
        body = body.child(
            div()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .bg(glass.danger_tint)
                .border_1()
                .border_color(glass.danger_border)
                .text_size(px(12.0))
                .text_color(theme.danger)
                .child(err.clone()),
        );
    }

    // Footer (52px)
    let left_footer: AnyElement = if let Some(edit_id) = draft.editing_profile_id.clone() {
        let del_action = on_action.clone();
        let d_bg = glass.danger_tint;
        let d_border = glass.danger_border;
        div()
            .id("host-editor-delete")
            .h(px(30.0))
            .px(px(10.0))
            .rounded(px(6.0))
            .cursor_pointer()
            .flex()
            .items_center()
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.danger)
            .border_1()
            .border_color(rgba(0x00000000))
            .hover(move |s| s.bg(d_bg).border_color(d_border))
            .on_click(move |_ev, window, cx| {
                del_action(SshUiAction::DeleteProfile(edit_id.clone()), window, cx);
            })
            .child("Delete")
            .into_any_element()
    } else {
        div()
            .text_size(px(10.0))
            .text_color(theme.text_muted)
            .child("Tab switches fields · Enter saves")
            .into_any_element()
    };

    let accent_btn_bg = theme.accent;
    let accent_btn_fg = if theme.theme.colors.accent.is_light() {
        rgb_to_hsla(theme.theme.colors.bg, 1.0)
    } else {
        rgba(0xFFFFFFFF).into()
    };

    let footer = div()
        .h(px(52.0))
        .w_full()
        .px(px(16.0))
        .border_t_1()
        .border_color(glass.hairline)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .child(left_footer)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .id("host-editor-cancel")
                        .h(px(30.0))
                        .px(px(12.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .bg(glass.z3_elevated)
                        .border_1()
                        .border_color(glass.elevated_border)
                        .flex()
                        .items_center()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(move |_ev, window, cx| {
                            cancel_btn(SshUiAction::CancelModal, window, cx);
                        })
                        .child("Cancel"),
                )
                .child(
                    div()
                        .id("host-editor-save")
                        .h(px(30.0))
                        .px(px(14.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .bg(accent_btn_bg)
                        .flex()
                        .items_center()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(accent_btn_fg)
                        .on_click(move |_ev, window, cx| match draft_for_save.validate_and_build() {
                            Ok(profile) => {
                                save_btn(SshUiAction::SaveHostDraft(profile), window, cx);
                            }
                            Err(msg) => {
                                save_btn(
                                    SshUiAction::SetHostDraftValidationError(msg),
                                    window,
                                    cx,
                                );
                            }
                        })
                        .child(if is_editing { "Save Changes" } else { "Save Host" }),
                ),
        );

    let card = div()
        .id("host-editor-card")
        .w(px(440.0))
        .rounded(px(12.0))
        .overflow_hidden()
        .bg(glass.z5_modal)
        .border_1()
        .border_color(glass.bright_rim)
        .shadow(glass.z5_shadow())
        .relative()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .absolute()
                .top_0()
                .left(px(12.0))
                .right(px(12.0))
                .h(px(1.0))
                .bg(glass.specular_top),
        )
        .child(header)
        .child(body)
        .child(footer);

    div()
        .id("host-editor-scrim")
        .absolute()
        .inset_0()
        .bg(glass.z5_scrim)
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
            dismiss_scrim(SshUiAction::CancelModal, window, cx);
        })
        .child(card)
}

#[allow(clippy::too_many_arguments)]
fn render_text_field(
    label: &'static str,
    field: HostDraftField,
    value: &str,
    placeholder: &'static str,
    focused_input: Option<SshInputFocus>,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &SshUiActionHandler,
) -> AnyElement {
    let is_focused = focused_input == Some(SshInputFocus::HostDraft(field));
    let id = SharedString::from(format!("host-field-{field:?}"));
    let focus_act = on_action.clone();

    let inner = if value.is_empty() {
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .child(if is_focused {
                div()
                    .w(px(1.5))
                    .h(px(14.0))
                    .mr(px(2.0))
                    .bg(theme.accent)
                    .into_any_element()
            } else {
                div().into_any_element()
            })
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(placeholder),
            )
    } else {
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(theme.text)
                    .truncate()
                    .child(value.to_string()),
            )
            .child(if is_focused {
                div()
                    .w(px(1.5))
                    .h(px(14.0))
                    .ml(px(1.0))
                    .flex_shrink_0()
                    .bg(theme.accent)
                    .into_any_element()
            } else {
                div().into_any_element()
            })
    };

    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(label),
        )
        .child(
            div()
                .id(id)
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .cursor_text()
                .bg(glass.z3_elevated)
                .border_1()
                .border_color(if is_focused {
                    theme.accent
                } else {
                    glass.elevated_border
                })
                .flex()
                .flex_row()
                .items_center()
                .on_click(move |_ev, window, cx| {
                    focus_act(
                        SshUiAction::FocusInput(Some(SshInputFocus::HostDraft(field))),
                        window,
                        cx,
                    );
                })
                .child(inner),
        )
        .into_any_element()
}

fn render_auth_segmented(
    current: HostAuthChoice,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &SshUiActionHandler,
) -> AnyElement {
    let options = [
        (HostAuthChoice::PrivateKey, "Private Key"),
        (HostAuthChoice::Agent, "SSH Agent"),
        (HostAuthChoice::Password, "Password"),
    ];

    let mut row = div()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(glass.z2_chrome)
        .border_1()
        .border_color(glass.hairline)
        .flex()
        .flex_row()
        .gap(px(4.0));

    for (choice, label) in options {
        let active = current == choice;
        let act = on_action.clone();
        let hover_bg = glass.z3_hover;
        let id = SharedString::from(format!("host-auth-{choice:?}"));
        row = row.child(
            div()
                .id(id)
                .flex_1()
                .h(px(26.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(if active {
                    glass.accent_tint
                } else {
                    rgba(0x00000000).into()
                })
                .border_1()
                .border_color(if active {
                    glass.accent_border
                } else {
                    rgba(0x00000000).into()
                })
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.0))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .hover(move |s| if active { s } else { s.bg(hover_bg) })
                .on_click(move |_ev, window, cx| {
                    act(SshUiAction::SetHostDraftAuth(choice), window, cx);
                })
                .child(label),
        );
    }

    row.into_any_element()
}

fn render_color_tag_picker(
    current: Option<&str>,
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    on_action: &SshUiActionHandler,
) -> AnyElement {
    let swatches: [(Option<&'static str>, gpui::Hsla); 6] = [
        (None, rgb_to_hsla(theme.theme.colors.text_muted, 0.45)),
        (Some("accent"), theme.accent),
        (Some("success"), theme.success),
        (Some("warning"), theme.warning),
        (Some("danger"), theme.danger),
        (
            Some("magenta"),
            rgb_to_hsla(theme.theme.ansi.magenta, 1.0),
        ),
    ];

    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child("Tag"),
        );

    for (idx, (tag_name, color)) in swatches.into_iter().enumerate() {
        let selected = current == tag_name;
        let act = on_action.clone();
        let owned_tag = tag_name.map(str::to_string);
        let id = SharedString::from(format!("host-color-tag-{idx}"));

        row = row.child(
            div()
                .id(id)
                .w(px(18.0))
                .h(px(18.0))
                .rounded_full()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(if selected {
                    theme.text
                } else {
                    glass.hairline
                })
                .on_click(move |_ev, window, cx| {
                    act(
                        SshUiAction::SetHostDraftColorTag(owned_tag.clone()),
                        window,
                        cx,
                    );
                })
                .child(div().w(px(10.0)).h(px(10.0)).rounded_full().bg(color)),
        );
    }

    row.into_any_element()
}
