//! Bilingual GPUI 0.3 Interactive Field-Level Conflict Resolution Diff Modal (`OVERLAY_CONFLICT_DIFF`).
//!
//! Displays side-by-side Local vs Remote values per conflicting field, automatically redacting
//! secret fields (`is_secret == true`) behind a per-field Reveal/Hide toggle, with per-field
//! **Use Local** / **Use Remote** buttons, bulk **Accept All Local** / **Accept All Remote**,
//! category filter pills, and **Apply Merged Resolution**.

use crate::PLUGIN_ID;
use crate::conflict::{ConflictCategory, ConflictSession, FieldChoice, FieldConflict};
use crate::i18n::CloudSyncKey;
use crate::state::CloudSyncMessage;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, CardRow, ControlSize, EmptyState, Modal, Tone,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, MotionPolicy, ResolvedTheme, WorkspaceRenderView};
use std::collections::BTreeSet;
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

fn dispatch(
    sink: &HostActionSink,
    msg: CloudSyncMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Renders the floating Z5 Interactive Field-Level Conflict Resolution Diff Modal.
pub fn render_conflict_diff_modal(
    session: Option<&ConflictSession>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = view.effective_motion();

    let empty_modal_w = 560.0_f32;
    let empty_modal_max_h = 520.0_f32;
    let modal_w = 780.0_f32;
    let modal_max_h = 660.0_f32;
    let stacked_diff = view.viewport_metrics().design_width_or(960.0) < 640.0;

    let Some(session) = session else {
        return Modal::new("cloud-sync-conflict-modal", comp)
            .width(empty_modal_w)
            .max_height(empty_modal_max_h)
            .scrollable(true)
            .title(view.msg(CloudSyncKey::ConflictModalTitle))
            .icon(IconName::AlertTriangle)
            .close_icon(IconName::Close)
            .motion(motion)
            .on_dismiss(dispatch(sink, CloudSyncMessage::CloseConflictDiff))
            .child(
                EmptyState::new(view.msg(CloudSyncKey::ConflictEmpty), comp).icon(IconName::Check),
            )
            .footer(
                Button::new(
                    "conflict-empty-close",
                    view.msg(CloudSyncKey::ActionClose),
                    comp,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch(sink, CloudSyncMessage::CloseConflictDiff)),
            )
            .into_any_element();
    };

    let subtitle = view.fmt(CloudSyncKey::conflict_modal_subtitle(
        session.meta.vault_label.as_str(),
        session.meta.remote_revision,
        session.meta.remote_device.as_str(),
        session.meta.remote_updated_at.as_str(),
        session.conflicts.len(),
        session.auto_merged_count,
    ));

    // Bulk action toolbar + category filters
    let mut categories = BTreeSet::new();
    for c in &session.conflicts {
        categories.insert(c.category.clone());
    }

    let mut filter_bar = div().flex().items_center().flex_wrap().gap(px(6.0)).child(
        Button::new(
            "conflict-filter-all",
            view.fmt(CloudSyncKey::conflict_filter_all(session.conflicts.len())),
            comp,
        )
        .variant(if session.filter_category.is_none() {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Ghost
        })
        .size(ControlSize::Xs)
        .motion(motion)
        .on_click(dispatch(sink, CloudSyncMessage::ConflictSetFilter(None))),
    );

    for (idx, cat) in categories.into_iter().enumerate() {
        let is_selected = session.filter_category.as_ref() == Some(&cat);
        let label: SharedString = match &cat {
            ConflictCategory::PluginScope(scope) => SharedString::from(scope.clone()),
            other => view.msg(other.message_key()),
        };
        filter_bar = filter_bar.child(
            Button::new(("conflict-filter-cat", idx), label, comp)
                .variant(if is_selected {
                    ButtonVariant::Primary
                } else {
                    ButtonVariant::Ghost
                })
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    CloudSyncMessage::ConflictSetFilter(Some(cat)),
                )),
        );
    }

    let bulk_bar = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(8.0))
        .child(filter_bar)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    Button::new(
                        "conflict-accept-all-local",
                        view.msg(CloudSyncKey::ConflictAcceptAllLocal),
                        comp,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(dispatch(sink, CloudSyncMessage::ConflictAcceptAllLocal)),
                )
                .child(
                    Button::new(
                        "conflict-accept-all-remote",
                        view.msg(CloudSyncKey::ConflictAcceptAllRemote),
                        comp,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(dispatch(sink, CloudSyncMessage::ConflictAcceptAllRemote)),
                ),
        );

    // Conflict rows list
    let visible = session.visible_conflicts();
    let mut list = div()
        .id("cloud-sync-conflict-list")
        .flex()
        .flex_col()
        .gap(px(10.0));

    if visible.is_empty() {
        list = list.child(
            EmptyState::new(view.msg(CloudSyncKey::ConflictEmpty), comp).icon(IconName::Check),
        );
    } else {
        for (idx, conflict) in visible.into_iter().enumerate() {
            list = list.child(render_field_conflict_row(
                idx,
                conflict,
                stacked_diff,
                view,
                theme,
                motion,
                sink,
            ));
        }
    }

    let footer_summary = view.fmt(CloudSyncKey::conflict_summary_footer(
        session.local_selected_count(),
        session.remote_selected_count(),
    ));

    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(footer_summary),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    Button::new(
                        "conflict-cancel-btn",
                        view.msg(CloudSyncKey::ActionCancel),
                        comp,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(dispatch(sink, CloudSyncMessage::CloseConflictDiff)),
                )
                .child(
                    Button::new(
                        "conflict-apply-merged-btn",
                        view.msg(CloudSyncKey::ConflictApplyMerged),
                        comp,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Check)
                    .motion(motion)
                    .on_click(dispatch(sink, CloudSyncMessage::ConflictApplyMerged)),
                ),
        );

    Modal::new("cloud-sync-conflict-modal", comp)
        .width(modal_w)
        .max_height(modal_max_h)
        .scrollable(true)
        .title(view.msg(CloudSyncKey::ConflictModalTitle))
        .subtitle(subtitle)
        .icon(IconName::AlertTriangle)
        .close_icon(IconName::Close)
        .motion(motion)
        .on_dismiss(dispatch(sink, CloudSyncMessage::CloseConflictDiff))
        .child(bulk_bar)
        .child(list)
        .footer(footer)
        .into_any_element()
}

fn render_field_conflict_row(
    idx: usize,
    conflict: &FieldConflict,
    stacked: bool,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let comp = &theme.components;
    let cat_label: SharedString = match &conflict.category {
        ConflictCategory::PluginScope(s) => SharedString::from(s.clone()),
        other => view.msg(other.message_key()),
    };

    let mut header_left = div()
        .flex_1()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(Badge::new(cat_label, comp).tone(Tone::Accent))
        .child(
            div()
                .text_size(ui_rem(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(conflict.item_label.clone()),
        )
        .child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .child(format!("· {}", conflict.field_path)),
        );

    if conflict.is_secret {
        header_left = header_left.child(
            Badge::new(view.msg(CloudSyncKey::ConflictSecretBadge), comp).tone(Tone::Warning),
        );
    }

    let mut header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(header_left);

    if conflict.is_secret {
        let reveal_label = if conflict.revealed {
            view.msg(CloudSyncKey::ConflictHide)
        } else {
            view.msg(CloudSyncKey::ConflictReveal)
        };
        let reveal_icon = if conflict.revealed {
            IconName::EyeOff
        } else {
            IconName::Eye
        };
        header = header.child(
            Button::new(("conflict-reveal", idx), reveal_label, comp)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon(reveal_icon)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    CloudSyncMessage::ConflictToggleReveal(conflict.id.clone()),
                )),
        );
    }

    let local_chosen = conflict.choice == FieldChoice::Local;
    let remote_chosen = conflict.choice == FieldChoice::Remote;

    let local_card = Card::new(comp)
        .tone(if local_chosen {
            Tone::Accent
        } else {
            Tone::Neutral
        })
        .padding(10.0)
        .gap(6.0)
        .fill_height(true)
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if local_chosen {
                            theme.accent
                        } else {
                            theme.text_muted
                        })
                        .child(view.msg(CloudSyncKey::ConflictLocalCol)),
                )
                .child(
                    Button::new(
                        ("conflict-use-local", idx),
                        view.msg(CloudSyncKey::ConflictUseLocal),
                        comp,
                    )
                    .variant(if local_chosen {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Secondary
                    })
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        CloudSyncMessage::ConflictSetChoice {
                            conflict_id: conflict.id.clone(),
                            choice: FieldChoice::Local,
                        },
                    )),
                ),
        )
        .child(
            div()
                .id(("conflict-local-val", idx))
                .w_full()
                .min_w(ui_rem(0.0))
                .overflow_x_scroll()
                .text_size(ui_rem(11.5))
                .text_color(theme.text)
                .child(conflict.display_local())
                .smooth_scroll()
                .motion(motion),
        );

    let remote_card = Card::new(comp)
        .tone(if remote_chosen {
            Tone::Accent
        } else {
            Tone::Neutral
        })
        .padding(10.0)
        .gap(6.0)
        .fill_height(true)
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if remote_chosen {
                            theme.accent
                        } else {
                            theme.text_muted
                        })
                        .child(view.msg(CloudSyncKey::ConflictRemoteCol)),
                )
                .child(
                    Button::new(
                        ("conflict-use-remote", idx),
                        view.msg(CloudSyncKey::ConflictUseRemote),
                        comp,
                    )
                    .variant(if remote_chosen {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Secondary
                    })
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(dispatch(
                        sink,
                        CloudSyncMessage::ConflictSetChoice {
                            conflict_id: conflict.id.clone(),
                            choice: FieldChoice::Remote,
                        },
                    )),
                ),
        )
        .child(
            div()
                .id(("conflict-remote-val", idx))
                .w_full()
                .min_w(ui_rem(0.0))
                .overflow_x_scroll()
                .text_size(ui_rem(11.5))
                .text_color(theme.text)
                .child(conflict.display_remote())
                .smooth_scroll()
                .motion(motion),
        );

    let comparison: AnyElement = if stacked {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(local_card)
            .child(remote_card)
            .into_any_element()
    } else {
        CardRow::new()
            .gap(8.0)
            .child(local_card)
            .child(remote_card)
            .into_any_element()
    };

    Card::new(comp)
        .padding(10.0)
        .gap(8.0)
        .child(header)
        .child(comparison)
        .into_any_element()
}
