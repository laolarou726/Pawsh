//! Bilingual `Mosh` Preferences tab contributed by `pawsh.mosh`.

use crate::PLUGIN_ID;
use crate::argv::MoshEnvironmentStatus;
use crate::i18n::MoshKey;
use crate::model::{MoshPluginConfig, MoshPredictMode};
use crate::ui_plugin::MoshUiMsg;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, Styled,
    div,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, ControlSize, IconButton, ListRow, SectionHeader,
    SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, StatusDot, ToggleRow, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

const ADAPTIVE_OPTIONS: [(u32, &str); 4] =
    [(15, "15ms"), (30, "30ms"), (50, "50ms"), (100, "100ms")];
const UNDERLINE_OPTIONS: [(u32, &str); 4] =
    [(50, "50ms"), (80, "80ms"), (120, "120ms"), (200, "200ms")];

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
        let p = path.to_string_lossy();
        (
            MoshKey::SettingsBadgeNative,
            Tone::Success,
            view.fmt(MoshKey::modal_env_native(&p)),
        )
    } else if config.use_wsl_fallback
        && let Some(ref path) = env.wsl_path
    {
        let p = path.to_string_lossy();
        (
            MoshKey::SettingsBadgeWsl,
            Tone::Accent,
            view.fmt(MoshKey::modal_env_wsl(&p)),
        )
    } else {
        (
            MoshKey::SettingsBadgeMissing,
            Tone::Warning,
            view.msg(MoshKey::ModalEnvMissing),
        )
    };

    let refresh_sink = Rc::clone(sink);
    let open_sink = Rc::clone(sink);

    let env_card = Card::new(ct).padding(12.0).motion(motion).child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(ui_rem(8.0))
                            .child(StatusDot::from_tone(tone, ct).size(7.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(ui_rem(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text)
                                    .truncate()
                                    .child(config.mosh_binary.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(Badge::new(view.msg(badge_key), ct).tone(tone)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.5))
                    .text_color(theme.text_muted)
                    .child(detail),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(ui_rem(11.0))
                            .text_color(theme.text_muted)
                            .truncate()
                            .child(view.fmt(MoshKey::settings_saved_count(config.profiles.len()))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(ui_rem(6.0))
                            .child(
                                Button::new(
                                    "mosh-settings-redetect",
                                    view.msg(MoshKey::SettingsRefreshEnv),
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
                                    view.msg(MoshKey::SettingsOpenConnect),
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
            .map(|m| SegmentedItem::new(view.msg(m.message_key())))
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

    let adaptive_idx = ADAPTIVE_OPTIONS
        .iter()
        .position(|&(v, _)| v == config.adaptive_prediction_threshold_ms)
        .unwrap_or(1);
    let adaptive_sink = Rc::clone(sink);
    let adaptive_seg = SegmentedControl::new(
        "mosh-settings-adaptive-ms",
        ADAPTIVE_OPTIONS
            .iter()
            .map(|&(_, label)| SegmentedItem::new(label))
            .collect(),
        adaptive_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&(ms, _)) = ADAPTIVE_OPTIONS.get(idx) {
            adaptive_sink(
                HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::SetAdaptiveThresholdMs(ms)),
                window,
                cx,
            );
        }
    });

    let underline_idx = UNDERLINE_OPTIONS
        .iter()
        .position(|&(v, _)| v == config.adaptive_underline_threshold_ms)
        .unwrap_or(1);
    let underline_sink = Rc::clone(sink);
    let underline_seg = SegmentedControl::new(
        "mosh-settings-underline-ms",
        UNDERLINE_OPTIONS
            .iter()
            .map(|&(_, label)| SegmentedItem::new(label))
            .collect(),
        underline_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&(ms, _)) = UNDERLINE_OPTIONS.get(idx) {
            underline_sink(
                HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::SetUnderlineThresholdMs(ms)),
                window,
                cx,
            );
        }
    });

    let wsl_sink = Rc::clone(sink);

    let mut profiles_col = div().w_full().flex().flex_col().gap(ui_rem(4.0));
    if config.profiles.is_empty() {
        profiles_col = profiles_col.child(
            Card::new(ct).padding(10.0).motion(motion).child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.5))
                    .text_color(theme.text_muted)
                    .child(view.msg(MoshKey::ModalNoSaved)),
            ),
        );
    } else {
        for (idx, profile) in config.profiles.iter().enumerate() {
            let p_row = profile.id.clone();
            let p_edit = profile.id.clone();
            let p_del = profile.id.clone();
            let r_sink = Rc::clone(sink);
            let e_sink = Rc::clone(sink);
            let d_sink = Rc::clone(sink);
            profiles_col = profiles_col.child(
                ListRow::new(
                    ("mosh-settings-profile-row", idx),
                    profile.display_name(),
                    ct,
                )
                .subtitle(format!(
                    "{} · UDP {}",
                    profile.display_address(),
                    profile.udp_port_range
                ))
                .icon(IconName::Wifi)
                .motion(motion)
                .on_click(move |w, cx| {
                    r_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            MoshUiMsg::OpenEditModal(p_row.clone()),
                        ),
                        w,
                        cx,
                    );
                })
                .trailing(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui_rem(4.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            Badge::new(view.msg(profile.predict.message_key()), ct)
                                .tone(Tone::Neutral),
                        )
                        .child(
                            IconButton::new(
                                ("mosh-settings-profile-edit", idx),
                                IconName::Edit,
                                ct,
                            )
                            .variant(ButtonVariant::Ghost)
                            .box_size(22.0)
                            .icon_size(13.0)
                            .tooltip(view.msg(CoreKey::CommonEdit))
                            .motion(motion)
                            .on_click(move |w, cx| {
                                cx.stop_propagation();
                                e_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        MoshUiMsg::OpenEditModal(p_edit.clone()),
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                        )
                        .child(
                            IconButton::new(
                                ("mosh-settings-profile-del", idx),
                                IconName::Trash,
                                ct,
                            )
                            .variant(ButtonVariant::Ghost)
                            .danger_hover(true)
                            .box_size(22.0)
                            .icon_size(13.0)
                            .tooltip(view.msg(CoreKey::CommonDelete))
                            .motion(motion)
                            .on_click(move |w, cx| {
                                cx.stop_propagation();
                                d_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        MoshUiMsg::DeleteProfile(p_del.clone()),
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                        ),
                ),
            );
        }
    }

    let defaults_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            SettingRow::new(
                "mosh-settings-predict-row",
                view.msg(MoshKey::SettingsDefaultPredictTitle),
                ct,
            )
            .stacked(true)
            .control(predict_seg)
            .motion(motion),
        )
        .child(
            ToggleRow::new(
                "mosh-settings-wsl-fallback",
                view.msg(MoshKey::SettingsWslFallbackTitle),
                config.use_wsl_fallback,
                ct,
            )
            .motion(motion)
            .on_toggle(move |window, cx| {
                wsl_sink(
                    HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::ToggleWslFallback),
                    window,
                    cx,
                );
            }),
        )
        .child(
            SettingRow::new(
                "mosh-settings-adaptive-row",
                view.msg(MoshKey::SettingsAdaptiveMsTitle),
                ct,
            )
            .subtitle(view.msg(MoshKey::SettingsAdaptiveMsDesc))
            .stacked(true)
            .control(adaptive_seg)
            .motion(motion),
        )
        .child(
            SettingRow::new(
                "mosh-settings-underline-row",
                view.msg(MoshKey::SettingsUnderlineMsTitle),
                ct,
            )
            .subtitle(view.msg(MoshKey::SettingsUnderlineMsDesc))
            .stacked(true)
            .control(underline_seg)
            .motion(motion),
        );

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(14.0))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(SectionHeader::new(
                    view.msg(MoshKey::SettingsSecEnvironment),
                    ct,
                ))
                .child(env_card),
        )
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(view.msg(MoshKey::ModalSectionSaved), ct)
                        .trailing(config.profiles.len().to_string()),
                )
                .child(profiles_col),
        )
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(SectionHeader::new(
                    view.msg(MoshKey::SettingsSecDefaults),
                    ct,
                ))
                .child(defaults_group),
        )
        .into_any_element()
}
