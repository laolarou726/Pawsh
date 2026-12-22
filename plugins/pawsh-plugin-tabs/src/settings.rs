//! `Tabs` Preferences tab UI for `pawsh.tabs`.

use crate::PLUGIN_ID;
use crate::config::{TAB_COLOR_PRESETS, UpdateHintStyle};
use crate::i18n::TabsKey;
use crate::state::{TabsMessage, TabsState};
use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div, px};
use pawsh_core::SessionWatermark;
use pawsh_plugin_api::{ActiveSessionsDisplay, CommandId, HostAction};
use pawsh_ui::components::{
    Button, ButtonVariant, Chip, ControlSize, SectionHeader, SegmentedControl, SegmentedItem,
    SegmentedPillStyle, SettingRow, SettingsGroup, Slider, SwatchPill, ToggleRow,
};
use pawsh_ui::{
    HostActionSink, IconName, SliderPickHandler, WorkspaceRenderView, resolve_color_tag,
};
use std::rc::Rc;

const DEFAULT_SCALE_PRESETS: [f32; 4] = [0.75, 1.0, 1.4, 1.8];

fn dispatch_msg(
    sink: &HostActionSink,
    msg: TabsMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
    }
}

/// Renders the `Tabs` Preferences tab.
pub fn render_settings_tab(
    state: &TabsState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let cfg = &state.config;

    // 1. Unfocused tab update hint selector
    let hint_items = vec![
        SegmentedItem::new(view.msg(TabsKey::SettingsHintsOff)),
        SegmentedItem::new(view.msg(TabsKey::SettingsHintsDot)),
        SegmentedItem::new(view.msg(TabsKey::SettingsHintsRing)),
        SegmentedItem::new(view.msg(TabsKey::SettingsHintsBadge)),
    ];
    let hint_sink = Rc::clone(sink);
    let hint_seg = SegmentedControl::new(
        "tabs-settings-hint-seg",
        hint_items,
        cfg.update_hint_style.to_index(),
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        hint_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                TabsMessage::SetUpdateHintStyle(UpdateHintStyle::from_index(idx)),
            ),
            window,
            cx,
        );
    });

    let hints_group = SettingsGroup::new(ct).motion(motion).child(
        SettingRow::new(
            "tabs-settings-hints-row",
            view.msg(TabsKey::SettingsHintsTitle),
            ct,
        )
        .stacked(true)
        .control(hint_seg)
        .motion(motion),
    );

    // 2. Default Session Watermark settings
    let op_norm = (cfg.default_watermark_opacity / SessionWatermark::MAX_OPACITY).clamp(0.0, 1.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "default watermark opacity is clamped to a small non-negative percentage"
    )]
    let op_pct_val = (cfg.default_watermark_opacity * 100.0).round() as u32;
    let op_pct = format!("{op_pct_val}%");
    let op_sink = Rc::clone(sink);
    let op_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
        let opacity = t.clamp(0.0, 1.0) * SessionWatermark::MAX_OPACITY;
        op_sink(
            HostAction::plugin_message(PLUGIN_ID, TabsMessage::SetDefaultWatermarkOpacity(opacity)),
            window,
            cx,
        );
    });

    let scale_idx = DEFAULT_SCALE_PRESETS
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            (*a - cfg.default_watermark_scale)
                .abs()
                .total_cmp(&(*b - cfg.default_watermark_scale).abs())
        })
        .map_or(1, |(i, _)| i);
    let scale_sink = Rc::clone(sink);
    let scale_seg = SegmentedControl::new(
        "tabs-settings-wm-scale",
        vec![
            SegmentedItem::new("0.75×"),
            SegmentedItem::new("1.0×"),
            SegmentedItem::new("1.4×"),
            SegmentedItem::new("1.8×"),
        ],
        scale_idx,
        ct,
    )
    .size(ControlSize::Xs)
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&scale) = DEFAULT_SCALE_PRESETS.get(idx) {
            scale_sink(
                HostAction::plugin_message(PLUGIN_ID, TabsMessage::SetDefaultWatermarkScale(scale)),
                window,
                cx,
            );
        }
    });

    let mut color_row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            Chip::new(
                "tabs-settings-wm-color-theme",
                view.msg(TabsKey::SettingsWatermarkColorTheme),
                ct,
            )
            .active(cfg.default_watermark_color.is_none())
            .bordered(true)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                TabsMessage::SetDefaultWatermarkColor(None),
            )),
        );

    for (idx, preset) in TAB_COLOR_PRESETS.iter().enumerate() {
        let swatch_color = resolve_color_tag(Some(preset.hex), theme).unwrap_or(theme.accent);
        let selected = cfg
            .default_watermark_color
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case(preset.hex));
        let hex = preset.hex.to_string();
        color_row = color_row.child(
            SwatchPill::new(("tabs-settings-wm-swatch", idx), swatch_color, selected, ct)
                .size(ControlSize::Sm)
                .tooltip(view.msg(preset.message_key()))
                .check_icon(IconName::Check)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    TabsMessage::SetDefaultWatermarkColor(Some(hex)),
                )),
        );
    }

    let watermark_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            div()
                .w_full()
                .px(px(12.0))
                .py(px(9.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    SectionHeader::new(view.msg(TabsKey::SettingsWatermarkOpacity), ct)
                        .trailing(op_pct),
                )
                .child(
                    Slider::new("tabs-settings-wm-op-slider", op_norm, ct, op_pick).motion(motion),
                ),
        )
        .child(
            SettingRow::new(
                "tabs-settings-wm-scale-row",
                view.msg(TabsKey::SettingsWatermarkScale),
                ct,
            )
            .stacked(true)
            .control(scale_seg)
            .motion(motion),
        )
        .child(
            div()
                .w_full()
                .px(px(12.0))
                .py(px(9.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(SectionHeader::new(
                    view.msg(TabsKey::SettingsWatermarkColor),
                    ct,
                ))
                .child(color_row),
        );

    let placement_sink = Rc::clone(sink);
    let placement_seg = SegmentedControl::new(
        "tabs-settings-sessions-display-seg",
        vec![
            SegmentedItem::new(view.msg(TabsKey::SettingsActiveSessionsTopTab)),
            SegmentedItem::new(view.msg(TabsKey::SettingsActiveSessionsLeftList)),
            SegmentedItem::new(view.msg(TabsKey::SettingsActiveSessionsBoth)),
        ],
        view.active_sessions_display.to_index(),
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        let mode = ActiveSessionsDisplay::from_index(idx);
        placement_sink(
            HostAction::InvokeCommand(CommandId::new(format!(
                "core.ui.set_active_sessions_display:{}",
                mode.as_str()
            ))),
            window,
            cx,
        );
    });

    let behavior_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            SettingRow::new(
                "tabs-settings-sessions-display-row",
                view.msg(TabsKey::SettingsActiveSessionsDisplayTitle),
                ct,
            )
            .stacked(true)
            .control(placement_seg)
            .motion(motion),
        )
        .child(
            ToggleRow::new(
                "tabs-settings-animate",
                view.msg(TabsKey::SettingsAnimateTabsTitle),
                cfg.animate_tabs,
                ct,
            )
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                TabsMessage::SetAnimateTabs(!cfg.animate_tabs),
            )),
        )
        .child(
            ToggleRow::new(
                "tabs-settings-compact-pinned",
                view.msg(TabsKey::SettingsCompactPinnedTitle),
                cfg.compact_pinned_tabs,
                ct,
            )
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                TabsMessage::SetCompactPinnedTabs(!cfg.compact_pinned_tabs),
            )),
        )
        .child(
            ToggleRow::new(
                "tabs-settings-sidebar-btn",
                view.msg(TabsKey::SettingsShowSidebarBtnTitle),
                cfg.show_sidebar_button,
                ct,
            )
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                TabsMessage::SetShowSidebarButton(!cfg.show_sidebar_button),
            )),
        )
        .child(
            ToggleRow::new(
                "tabs-settings-sidebar-default",
                view.msg(TabsKey::SettingsSidebarDefaultTitle),
                cfg.sidebar_open_by_default,
                ct,
            )
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                TabsMessage::SetSidebarOpenByDefault(!cfg.sidebar_open_by_default),
            )),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(SectionHeader::new(
            view.msg(TabsKey::SettingsSectionHints),
            ct,
        ))
        .child(hints_group)
        .child(
            SectionHeader::new(view.msg(TabsKey::SettingsSectionBehavior), ct)
                .icon(IconName::PanelTop),
        )
        .child(behavior_group)
        .child(
            SectionHeader::new(view.msg(TabsKey::SettingsSectionWatermark), ct)
                .icon(IconName::Stamp),
        )
        .child(watermark_group)
        .child(
            div().w_full().flex().justify_end().pt(px(4.0)).child(
                Button::new(
                    "tabs-settings-reset",
                    view.msg(TabsKey::SettingsResetDefaults),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .icon(IconName::RotateCcw)
                .motion(motion)
                .on_click(dispatch_msg(sink, TabsMessage::ResetDefaults)),
            ),
        )
        .into_any_element()
}
