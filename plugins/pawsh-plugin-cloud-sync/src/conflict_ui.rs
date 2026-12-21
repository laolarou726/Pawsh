//! Bilingual GPUI 0.3 Interactive Field-Level Conflict Resolution Diff Modal (`OVERLAY_CONFLICT_DIFF`).
//!
//! Displays side-by-side Local vs Remote values per conflicting field, automatically redacting
//! secret fields (`is_secret == true`) behind a per-field Reveal/Hide toggle, with per-field
//! **Use Local** / **Use Remote** buttons, bulk **Accept All Local** / **Accept All Remote**,
//! category filter pills, and **Apply Merged Resolution**.

use crate::PLUGIN_ID;
use crate::conflict::{ConflictCategory, ConflictSession, FieldChoice, FieldConflict};
use crate::state::CloudSyncMessage;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, CardRow, ControlSize, EmptyState, Modal, Tone,
};
use pawsh_ui::{HostActionSink, IconName, MotionPolicy, ResolvedTheme, WorkspaceRenderView};
use std::collections::BTreeSet;
use std::rc::Rc;

fn dispatch(
    sink: &HostActionSink,
    msg: CloudSyncMessage,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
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

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let empty_modal_w = if vw > 1.0 {
        (vw - 40.0).clamp(320.0, 640.0)
    } else {
        640.0
    };
    let empty_modal_max_h = if vh > 1.0 {
        (vh - 48.0).clamp(240.0, 520.0)
    } else {
        520.0
    };
    let modal_w = if vw > 1.0 {
        (vw - 40.0).clamp(320.0, 780.0)
    } else {
        780.0
    };
    let modal_max_h = if vh > 1.0 {
        (vh - 48.0).clamp(280.0, 620.0)
    } else {
        620.0
    };
    let stacked_diff = modal_w < 600.0;

    let Some(session) = session else {
        return Modal::new("cloud-sync-conflict-modal", comp)
            .width(empty_modal_w)
            .max_height(empty_modal_max_h)
            .title(view.t("cloud_sync.conflict.modal.title").into_owned())
            .icon(IconName::ShieldAlert)
            .close_icon(IconName::Close)
            .motion(motion)
            .on_dismiss(dispatch(sink, CloudSyncMessage::CloseConflictDiff))
            .child(
                EmptyState::new(view.t("cloud_sync.conflict.empty").into_owned(), comp)
                    .icon(IconName::Check),
            )
            .footer(
                Button::new(
                    "conflict-empty-close",
                    view.t("cloud_sync.action.close").into_owned(),
                    comp,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch(sink, CloudSyncMessage::CloseConflictDiff)),
            )
            .into_any_element();
    };

    let subtitle = view.t_args(
        "cloud_sync.conflict.modal.subtitle",
        &[
            ("vault", session.meta.vault_label.as_str()),
            ("rev", &session.meta.remote_revision.to_string()),
            ("device", session.meta.remote_device.as_str()),
            ("time", session.meta.remote_updated_at.as_str()),
            ("count", &session.conflicts.len().to_string()),
            ("auto", &session.auto_merged_count.to_string()),
        ],
    );

    // Bulk action toolbar + category filters
    let mut categories = BTreeSet::new();
    for c in &session.conflicts {
        categories.insert(c.category.clone());
    }

    let mut filter_bar = div().flex().items_center().flex_wrap().gap(px(6.0)).child(
        Button::new(
            "conflict-filter-all",
            view.t_args(
                "cloud_sync.conflict.filter_all",
                &[("count", &session.conflicts.len().to_string())],
            ),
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
        let label = match &cat {
            ConflictCategory::PluginScope(scope) => scope.clone(),
            other => view.t(other.i18n_key()).into_owned(),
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
                        view.t("cloud_sync.conflict.accept_all_local").into_owned(),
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
                        view.t("cloud_sync.conflict.accept_all_remote").into_owned(),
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
            EmptyState::new(view.t("cloud_sync.conflict.empty").into_owned(), comp)
                .icon(IconName::Check),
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

    let footer_summary = view.t_args(
        "cloud_sync.conflict.summary_footer",
        &[
            ("local", &session.local_selected_count().to_string()),
            ("remote", &session.remote_selected_count().to_string()),
        ],
    );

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
                .text_size(px(11.5))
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
                        view.t("cloud_sync.action.cancel").into_owned(),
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
                        view.t("cloud_sync.conflict.apply_merged").into_owned(),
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
        .title(view.t("cloud_sync.conflict.modal.title").into_owned())
        .subtitle(subtitle)
        .icon(IconName::ShieldAlert)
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
    let cat_label = match &conflict.category {
        ConflictCategory::PluginScope(s) => s.clone(),
        other => view.t(other.i18n_key()).into_owned(),
    };

    let mut header_left = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(Badge::new(cat_label, comp).tone(Tone::Accent))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(conflict.item_label.clone()),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .child(format!("· {}", conflict.field_path)),
        );

    if conflict.is_secret {
        header_left = header_left.child(
            Badge::new(
                view.t("cloud_sync.conflict.secret_badge").into_owned(),
                comp,
            )
            .tone(Tone::Warning),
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
            view.t("cloud_sync.conflict.hide").into_owned()
        } else {
            view.t("cloud_sync.conflict.reveal").into_owned()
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
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if local_chosen {
                            theme.accent
                        } else {
                            theme.text_muted
                        })
                        .child(view.t("cloud_sync.conflict.local_col").into_owned()),
                )
                .child(
                    Button::new(
                        ("conflict-use-local", idx),
                        view.t("cloud_sync.conflict.use_local").into_owned(),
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
                .min_w(px(0.0))
                .text_size(px(11.5))
                .text_color(theme.text)
                .child(conflict.display_local()),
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
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if remote_chosen {
                            theme.accent
                        } else {
                            theme.text_muted
                        })
                        .child(view.t("cloud_sync.conflict.remote_col").into_owned()),
                )
                .child(
                    Button::new(
                        ("conflict-use-remote", idx),
                        view.t("cloud_sync.conflict.use_remote").into_owned(),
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
                .min_w(px(0.0))
                .text_size(px(11.5))
                .text_color(theme.text)
                .child(conflict.display_remote()),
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
