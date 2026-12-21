//! Bilingual `Mosh` Preferences tab contributed by `pawsh.mosh`.

use crate::PLUGIN_ID;
use crate::argv::MoshEnvironmentStatus;
use crate::model::{MoshPluginConfig, MoshPredictMode};
use crate::ui_plugin::MoshUiMsg;
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, ControlSize, Divider, SectionHeader, SegmentedControl,
    SegmentedItem, StatusDot, ToggleRow, Tone,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

/// Renders the `Mosh` Preferences tab.
pub fn render_mosh_settings_tab(
    config: &MoshPluginConfig,
    env: &MoshEnvironmentStatus,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();

    let (badge_key, tone, detail) = if let Some(ref path) = env.mosh_path {
        let p = path.to_string_lossy().into_owned();
        (
            "mosh.settings.badge_native",
            Tone::Success,
            view.t_args("mosh.modal.env_native", &[("path", &p)]),
        )
    } else if config.use_wsl_fallback
        && let Some(ref path) = env.wsl_path
    {
        let p = path.to_string_lossy().into_owned();
        (
            "mosh.settings.badge_wsl",
            Tone::Accent,
            view.t_args("mosh.modal.env_wsl", &[("path", &p)]),
        )
    } else {
        (
            "mosh.settings.badge_missing",
            Tone::Warning,
            view.t("mosh.modal.env_missing").into_owned(),
        )
    };

    let refresh_sink = Rc::clone(sink);
    let open_sink = Rc::clone(sink);
    let saved_str = config.profiles.len().to_string();

    let env_card = Card::new(ct).padding(12.0).motion(motion).child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(StatusDot::from_tone(tone, ct).size(7.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text)
                                    .child(config.mosh_binary.clone()),
                            ),
                    )
                    .child(Badge::new(view.t(badge_key).into_owned(), ct).tone(tone)),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.text_muted)
                    .child(detail),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme.text_muted)
                            .child(
                                view.t_args("mosh.settings.saved_count", &[("count", &saved_str)]),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                Button::new(
                                    "mosh-settings-redetect",
                                    view.t("mosh.settings.refresh_env").into_owned(),
                                    ct,
                                )
                                .variant(ButtonVariant::Ghost)
                                .size(ControlSize::Sm)
                                .icon(IconName::RefreshCw)
                                .motion(motion)
                                .on_click(move |window, cx| {
                                    refresh_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            MoshUiMsg::RefreshEnvironment,
                                        ),
                                        window,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                Button::new(
                                    "mosh-settings-open-connect",
                                    view.t("mosh.settings.open_connect").into_owned(),
                                    ct,
                                )
                                .variant(ButtonVariant::Subtle)
                                .size(ControlSize::Sm)
                                .icon(IconName::Wifi)
                                .motion(motion)
                                .on_click(move |window, cx| {
                                    open_sink(
                                        HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::OpenModal),
                                        window,
                                        cx,
                                    );
                                }),
                            ),
                    ),
            ),
    );

    let predict_idx = MoshPredictMode::ALL
        .iter()
        .position(|&m| m == config.default_predict)
        .unwrap_or(0);
    let predict_sink = Rc::clone(sink);
    let predict_seg = SegmentedControl::new(
        "mosh-settings-default-predict",
        MoshPredictMode::ALL
            .iter()
            .map(|m| SegmentedItem::new(view.t(m.i18n_key()).into_owned()))
            .collect(),
        predict_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&mode) = MoshPredictMode::ALL.get(idx) {
            predict_sink(
                HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::SetDefaultPredict(mode)),
                window,
                cx,
            );
        }
    });

    let adaptive_options: [u32; 4] = [15, 30, 50, 100];
    let adaptive_idx = adaptive_options
        .iter()
        .position(|&v| v == config.adaptive_prediction_threshold_ms)
        .unwrap_or(1);
    let adaptive_sink = Rc::clone(sink);
    let adaptive_seg = SegmentedControl::new(
        "mosh-settings-adaptive-ms",
        adaptive_options
            .iter()
            .map(|v| SegmentedItem::new(format!("{v}ms")))
            .collect(),
        adaptive_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&ms) = adaptive_options.get(idx) {
            adaptive_sink(
                HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::SetAdaptiveThresholdMs(ms)),
                window,
                cx,
            );
        }
    });

    let underline_options: [u32; 4] = [50, 80, 120, 200];
    let underline_idx = underline_options
        .iter()
        .position(|&v| v == config.adaptive_underline_threshold_ms)
        .unwrap_or(1);
    let underline_sink = Rc::clone(sink);
    let underline_seg = SegmentedControl::new(
        "mosh-settings-underline-ms",
        underline_options
            .iter()
            .map(|v| SegmentedItem::new(format!("{v}ms")))
            .collect(),
        underline_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&ms) = underline_options.get(idx) {
            underline_sink(
                HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::SetUnderlineThresholdMs(ms)),
                window,
                cx,
            );
        }
    });

    let wsl_sink = Rc::clone(sink);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(SectionHeader::new(
            view.t("mosh.settings.sec_environment").into_owned(),
            ct,
        ))
        .child(env_card)
        .child(SectionHeader::new(
            view.t("mosh.settings.sec_defaults").into_owned(),
            ct,
        ))
        .child(
            Card::new(ct).padding(12.0).motion(motion).child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text)
                                    .child(
                                        view.t("mosh.settings.default_predict_title").into_owned(),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme.text_muted)
                                    .child(
                                        view.t("mosh.settings.default_predict_desc").into_owned(),
                                    ),
                            )
                            .child(predict_seg),
                    )
                    .child(Divider::horizontal(ct))
                    .child(
                        ToggleRow::new(
                            "mosh-settings-wsl-fallback",
                            view.t("mosh.settings.wsl_fallback_title").into_owned(),
                            config.use_wsl_fallback,
                            ct,
                        )
                        .subtitle(view.t("mosh.settings.wsl_fallback_desc").into_owned())
                        .motion(motion)
                        .on_toggle(move |window, cx| {
                            wsl_sink(
                                HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::ToggleWslFallback),
                                window,
                                cx,
                            );
                        }),
                    )
                    .child(Divider::horizontal(ct))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text)
                                    .child(view.t("mosh.settings.adaptive_ms_title").into_owned()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme.text_muted)
                                    .child(view.t("mosh.settings.adaptive_ms_desc").into_owned()),
                            )
                            .child(adaptive_seg),
                    )
                    .child(Divider::horizontal(ct))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text)
                                    .child(view.t("mosh.settings.underline_ms_title").into_owned()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme.text_muted)
                                    .child(view.t("mosh.settings.underline_ms_desc").into_owned()),
                            )
                            .child(underline_seg),
                    ),
            ),
        )
        .into_any_element()
}
