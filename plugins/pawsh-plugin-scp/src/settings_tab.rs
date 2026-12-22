//! Preferences tab for `pawsh.scp`: enable drag-and-drop SFTP uploads, fallback remote
//! directory, status-bar progress toggle, and recent transfer log.

use crate::PLUGIN_ID;
use crate::i18n::ScpKey;
use crate::state::{ScpConfig, ScpTransferRecord, ScpTransferStatus, ScpUiMsg, format_bytes};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_core::CoreKey;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, Chip, ControlSize, Divider, EmptyState, ProgressBar,
    SectionHeader, SettingRow, SettingsGroup, TextInput, ToggleRow, Tone,
};
use pawsh_ui::{HostActionSink, IconName, TextEditState, WorkspaceRenderView};
use std::rc::Rc;

fn dispatch(
    sink: &HostActionSink,
    msg: ScpUiMsg,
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

/// Renders the `Drag & Drop Transfer` Preferences tab.
pub fn render_settings_tab(
    cfg: &ScpConfig,
    editing_dir: bool,
    dir_draft: &TextEditState,
    history: &[ScpTransferRecord],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let enabled = cfg.enabled;

    let fallback_row: AnyElement = if editing_dir {
        let sel_sink = Rc::clone(sink);
        div()
            .w_full()
            .px(px(12.0))
            .py(px(10.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(ct.text)
                            .child(view.msg(ScpKey::SettingsFallbackDirTitle)),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(ct.text_muted)
                            .child(view.msg(ScpKey::SettingsFallbackDirSubtitle)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div().flex_1().min_w(px(160.0)).child(
                            TextInput::from_state("scp-fallback-input", dir_draft, ct)
                                .focused(true)
                                .monospace(true)
                                .size(ControlSize::Sm)
                                .leading_icon(IconName::Folder)
                                .motion(motion)
                                .on_selection_change(move |anchor, cursor, window, cx| {
                                    sel_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            ScpUiMsg::SetFallbackDirSelection { anchor, cursor },
                                        ),
                                        window,
                                        cx,
                                    );
                                }),
                        ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                Button::new(
                                    "scp-fallback-save",
                                    view.msg(CoreKey::CommonSave),
                                    ct,
                                )
                                .variant(ButtonVariant::Primary)
                                .size(ControlSize::Sm)
                                .motion(motion)
                                .on_click(dispatch(sink, ScpUiMsg::CommitFallbackDir)),
                            )
                            .child(
                                Button::new(
                                    "scp-fallback-cancel",
                                    view.msg(CoreKey::CommonCancel),
                                    ct,
                                )
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Sm)
                                .motion(motion)
                                .on_click(dispatch(sink, ScpUiMsg::CancelEditFallbackDir)),
                            ),
                    ),
            )
            .into_any_element()
    } else {
        SettingRow::new(
            "scp-fallback-row",
            view.msg(ScpKey::SettingsFallbackDirTitle),
            ct,
        )
        .subtitle(view.msg(ScpKey::SettingsFallbackDirSubtitle))
        .indent(true)
        .disabled(!enabled)
        .stacked(true)
        .control(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(
                    Chip::new(
                        "scp-fallback-path-preview",
                        cfg.fallback_remote_dir.clone(),
                        ct,
                    )
                    .tone(Tone::Neutral)
                    .bordered(true)
                    .size(ControlSize::Sm)
                    .icon(IconName::Folder)
                    .max_width(220.0)
                    .tooltip(cfg.fallback_remote_dir.clone())
                    .disabled(!enabled)
                    .motion(motion)
                    .on_click(dispatch(sink, ScpUiMsg::BeginEditFallbackDir)),
                )
                .child(
                    Button::new(
                        "scp-fallback-edit",
                        view.msg(ScpKey::SettingsFallbackDirEdit),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Edit)
                    .disabled(!enabled)
                    .motion(motion)
                    .on_click(dispatch(sink, ScpUiMsg::BeginEditFallbackDir)),
                ),
        )
        .motion(motion)
        .into_any_element()
    };

    let history_box: AnyElement = if history.is_empty() {
        Card::new(ct)
            .padding(4.0)
            .motion(motion)
            .child(
                EmptyState::new(view.msg(ScpKey::SettingsHistoryEmpty), ct)
                    .icon(IconName::ArrowUp)
                    .motion(motion),
            )
            .into_any_element()
    } else {
        let mut rows = div().w_full().overflow_hidden().flex().flex_col();
        for (idx, rec) in history.iter().take(15).enumerate() {
            if idx > 0 {
                rows = rows.child(Divider::horizontal(ct).margin(0.0));
            }
            let (badge_label, badge_tone) = match &rec.status {
                ScpTransferStatus::Running => (
                    view.msg(ScpKey::SettingsBadgeRunning),
                    Tone::Accent,
                ),
                ScpTransferStatus::Completed { .. } => (
                    view.msg(ScpKey::SettingsBadgeSftp),
                    Tone::Success,
                ),
                ScpTransferStatus::Cancelled => (
                    view.msg(ScpKey::SettingsBadgeCancelled),
                    Tone::Warning,
                ),
                ScpTransferStatus::Failed(_) => (
                    view.msg(ScpKey::SettingsBadgeFailed),
                    Tone::Danger,
                ),
            };

            let mut info_col = div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .truncate()
                        .child(SharedString::from(format!(
                            "{} → {}:{}",
                            rec.current_item, rec.host_label, rec.target_dir
                        ))),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(px(10.5))
                        .text_color(ct.text_muted)
                        .truncate()
                        .child(SharedString::from(format!(
                            "{}/{} · {}",
                            rec.items_completed,
                            rec.items_total,
                            format_bytes(rec.bytes_transferred)
                        ))),
                );

            if rec.status.is_running() {
                info_col = info_col.child(
                    ProgressBar::new(("scp-history-progress", rec.id.0), rec.fraction(), ct)
                        .height(3.0)
                        .tone(Tone::Accent)
                        .motion(motion),
                );
            } else if let ScpTransferStatus::Failed(ref err) = rec.status
                && !err.trim().is_empty()
            {
                info_col = info_col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(px(10.5))
                        .text_color(ct.danger)
                        .truncate()
                        .child(SharedString::from(err.clone())),
                );
            }

            let row = div()
                .w_full()
                .px(px(10.0))
                .py(px(7.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(info_col)
                .child(
                    Badge::new(badge_label, ct)
                        .tone(badge_tone)
                        .size(ControlSize::Xs),
                );

            rows = rows.child(row);
        }

        Card::new(ct)
            .padding(0.0)
            .motion(motion)
            .child(rows)
            .into_any_element()
    };

    let mut history_header =
        SectionHeader::new(view.msg(ScpKey::SettingsSectionHistory), ct);
    if !history.is_empty() {
        history_header = history_header.trailing_element(
            Button::new(
                "scp-clear-history",
                view.msg(ScpKey::SettingsHistoryClear),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::Trash)
            .motion(motion)
            .on_click(dispatch(sink, ScpUiMsg::ClearHistory)),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(SectionHeader::new(
            view.msg(ScpKey::SettingsSectionGeneral),
            ct,
        ))
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "scp-enabled",
                        view.msg(ScpKey::SettingsEnabledTitle),
                        cfg.enabled,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(sink, ScpUiMsg::SetEnabled(!cfg.enabled))),
                )
                .child(
                    ToggleRow::new(
                        "scp-status-bar",
                        view.msg(ScpKey::SettingsStatusBarTitle),
                        cfg.show_status_segment,
                        ct,
                    )
                    .indent(true)
                    .disabled(!enabled)
                    .motion(motion)
                    .on_toggle(dispatch(
                        sink,
                        ScpUiMsg::SetShowStatusSegment(!cfg.show_status_segment),
                    )),
                )
                .child(fallback_row),
        )
        .child(Divider::horizontal(ct))
        .child(history_header)
        .child(history_box)
        .into_any_element()
}
