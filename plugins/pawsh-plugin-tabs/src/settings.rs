//! `Tabs` Preferences tab UI for `pawsh.tabs`.

use crate::PLUGIN_ID;
use crate::config::{TAB_COLOR_PRESETS, UpdateHintStyle};
use crate::state::{TabsMessage, TabsState};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px, transparent_black,
};
use pawsh_core::SessionWatermark;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Button, ButtonVariant, Card, ControlSize, SectionHeader, SegmentedControl, SegmentedItem,
    SegmentedPillStyle, Slider, ToggleRow, TooltipView,
};
use pawsh_ui::{
    HostActionSink, IconName, SliderPickHandler, WorkspaceRenderView, resolve_color_tag,
};
use std::rc::Rc;

const DEFAULT_SCALE_PRESETS: [f32; 4] = [0.75, 1.0, 1.4, 1.8];

fn dispatch_msg(
    sink: &HostActionSink,
    msg: TabsMessage,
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
        SegmentedItem::new(view.t("tabs.settings.hints.off").into_owned()),
        SegmentedItem::new(view.t("tabs.settings.hints.dot").into_owned()),
        SegmentedItem::new(view.t("tabs.settings.hints.ring").into_owned()),
        SegmentedItem::new(view.t("tabs.settings.hints.badge").into_owned()),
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

    let hints_card = Card::new(ct).padding(12.0).motion(motion).child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ct.text)
                            .child(view.t("tabs.settings.hints.title").into_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(ct.text_muted)
                            .child(view.t("tabs.settings.hints.subtitle").into_owned()),
                    ),
            )
            .child(hint_seg),
    );

    // 2. Default Session Watermark settings
    let op_norm = (cfg.default_watermark_opacity / SessionWatermark::MAX_OPACITY).clamp(0.0, 1.0);
    let op_pct = format!(
        "{}%",
        (cfg.default_watermark_opacity * 100.0).round() as u32
    );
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
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(6.0));
    let theme_color_sink = Rc::clone(sink);
    color_row = color_row.child(
        div()
            .id("tabs-settings-wm-color-theme")
            .px(px(8.0))
            .py(px(3.0))
            .rounded_full()
            .bg(if cfg.default_watermark_color.is_none() {
                ct.accent.alpha(0.22)
            } else {
                ct.pill_bg
            })
            .border_1()
            .border_color(if cfg.default_watermark_color.is_none() {
                ct.accent
            } else {
                ct.border_subtle
            })
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ct.text)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                theme_color_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        TabsMessage::SetDefaultWatermarkColor(None),
                    ),
                    window,
                    cx,
                );
            })
            .child(view.t("tabs.settings.watermark.color_theme").into_owned()),
    );

    for (idx, preset) in TAB_COLOR_PRESETS.iter().enumerate() {
        let swatch_color = resolve_color_tag(Some(preset.hex), theme).unwrap_or(theme.accent);
        let selected = cfg
            .default_watermark_color
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case(preset.hex));
        let swatch_sink = Rc::clone(sink);
        let hex = preset.hex.to_string();
        color_row = color_row.child(
            div()
                .id(("tabs-settings-wm-swatch", idx))
                .w(px(20.0))
                .h(px(20.0))
                .rounded_full()
                .bg(swatch_color)
                .border_2()
                .border_color(if selected {
                    ct.text
                } else {
                    transparent_black()
                })
                .cursor_pointer()
                .tooltip(TooltipView::for_text(
                    view.t(preset.label_key).into_owned(),
                    ct,
                    motion,
                ))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    swatch_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            TabsMessage::SetDefaultWatermarkColor(Some(hex.clone())),
                        ),
                        window,
                        cx,
                    );
                }),
        );
    }

    let watermark_card = Card::new(ct).padding(12.0).motion(motion).child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        SectionHeader::new(
                            view.t("tabs.settings.watermark.opacity").into_owned(),
                            ct,
                        )
                        .trailing(op_pct),
                    )
                    .child(
                        Slider::new("tabs-settings-wm-op-slider", op_norm, ct, op_pick)
                            .motion(motion),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(SectionHeader::new(
                        view.t("tabs.settings.watermark.scale").into_owned(),
                        ct,
                    ))
                    .child(scale_seg),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(SectionHeader::new(
                        view.t("tabs.settings.watermark.color").into_owned(),
                        ct,
                    ))
                    .child(color_row),
            ),
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            SectionHeader::new(view.t("tabs.settings.section.hints").into_owned(), ct)
                .icon(IconName::Sparkles),
        )
        .child(hints_card)
        .child(
            SectionHeader::new(view.t("tabs.settings.section.behavior").into_owned(), ct)
                .icon(IconName::Layers),
        )
        .child(
            ToggleRow::new(
                "tabs-settings-animate",
                view.t("tabs.settings.animate_tabs.title").into_owned(),
                cfg.animate_tabs,
                ct,
            )
            .subtitle(view.t("tabs.settings.animate_tabs.subtitle").into_owned())
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                TabsMessage::SetAnimateTabs(!cfg.animate_tabs),
            )),
        )
        .child(
            ToggleRow::new(
                "tabs-settings-compact-pinned",
                view.t("tabs.settings.compact_pinned.title").into_owned(),
                cfg.compact_pinned_tabs,
                ct,
            )
            .subtitle(view.t("tabs.settings.compact_pinned.subtitle").into_owned())
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                TabsMessage::SetCompactPinnedTabs(!cfg.compact_pinned_tabs),
            )),
        )
        .child(
            ToggleRow::new(
                "tabs-settings-sidebar-btn",
                view.t("tabs.settings.show_sidebar_btn.title").into_owned(),
                cfg.show_sidebar_button,
                ct,
            )
            .subtitle(
                view.t("tabs.settings.show_sidebar_btn.subtitle")
                    .into_owned(),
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
                view.t("tabs.settings.sidebar_default.title").into_owned(),
                cfg.sidebar_open_by_default,
                ct,
            )
            .subtitle(
                view.t("tabs.settings.sidebar_default.subtitle")
                    .into_owned(),
            )
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                TabsMessage::SetSidebarOpenByDefault(!cfg.sidebar_open_by_default),
            )),
        )
        .child(
            SectionHeader::new(view.t("tabs.settings.section.watermark").into_owned(), ct)
                .icon(IconName::Type),
        )
        .child(watermark_card)
        .child(
            div().w_full().flex().justify_end().pt(px(4.0)).child(
                Button::new(
                    "tabs-settings-reset",
                    view.t("tabs.settings.reset_defaults").into_owned(),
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
