//! Preferences -> Scrollbar & Minimap settings tab for `pawsh.minimap`.

use crate::PLUGIN_ID;
use crate::config::MinimapConfig;
use crate::state::MinimapMessage;
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_core::ScrollbarMode;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Button, ButtonVariant, Chip, ControlSize, Divider, NumericStepper, SectionHeader,
    SegmentedControl, SegmentedItem, ToggleRow,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

pub fn render_settings_tab(
    config: MinimapConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = view.effective_motion();
    let is_default = config == MinimapConfig::default();

    let modes = [ScrollbarMode::Standard, ScrollbarMode::Minimap];
    let active_mode_idx = usize::from(config.mode == ScrollbarMode::Minimap);
    let mode_items = vec![
        SegmentedItem::new(view.t("minimap.settings.mode_standard").into_owned()),
        SegmentedItem::new(view.t("minimap.settings.mode_minimap").into_owned()),
    ];
    let s_mode = Rc::clone(sink);
    let mode_segmented =
        SegmentedControl::new("minimap-mode-segmented", mode_items, active_mode_idx, comp)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                if let Some(&mode) = modes.get(idx) {
                    s_mode(
                        HostAction::plugin_message(PLUGIN_ID, MinimapMessage::SetMode(mode)),
                        window,
                        cx,
                    );
                }
            });

    let width_presets: [f32; 4] = [56.0, 72.0, 88.0, 104.0];
    let mut width_chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for (idx, w) in width_presets.into_iter().enumerate() {
        let active = (config.width_px - w).abs() < 1.0;
        let s_w = Rc::clone(sink);
        width_chips = width_chips.child(
            Chip::new(("minimap-width-chip", idx), format!("{w:.0} px"), comp)
                .size(ControlSize::Sm)
                .active(active)
                .motion(motion)
                .on_click(move |window, cx| {
                    s_w(
                        HostAction::plugin_message(PLUGIN_ID, MinimapMessage::SetWidth(w)),
                        window,
                        cx,
                    );
                }),
        );
    }

    let s_dec = Rc::clone(sink);
    let dec_w = (config.width_px - 8.0).max(MinimapConfig::MIN_WIDTH_PX);
    let s_inc = Rc::clone(sink);
    let inc_w = (config.width_px + 8.0).min(MinimapConfig::MAX_WIDTH_PX);

    let opacity_presets: [(f32, &'static str); 4] = [
        (0.50, "50%"),
        (0.75, "75%"),
        (0.85, "85%"),
        (1.00, "100%"),
    ];
    let mut opacity_chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for (idx, (val, label)) in opacity_presets.into_iter().enumerate() {
        let active = (config.opacity - val).abs() < 0.04;
        let s_op = Rc::clone(sink);
        opacity_chips = opacity_chips.child(
            Chip::new(("minimap-opacity-chip", idx), label, comp)
                .size(ControlSize::Sm)
                .active(active)
                .motion(motion)
                .on_click(move |window, cx| {
                    s_op(
                        HostAction::plugin_message(PLUGIN_ID, MinimapMessage::SetOpacity(val)),
                        window,
                        cx,
                    );
                }),
        );
    }

    let s_reserve = Rc::clone(sink);
    let next_reserve = !config.reserve_space;
    let s_markers = Rc::clone(sink);
    let next_markers = !config.show_search_markers;
    let s_reset = Rc::clone(sink);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(view.t("minimap.settings.title").into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme.text_muted)
                                .child(view.t("minimap.settings.subtitle").into_owned()),
                        ),
                )
                .child(
                    Button::new(
                        "minimap-settings-reset",
                        view.t("minimap.settings.reset").into_owned(),
                        comp,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::RotateCcw)
                    .disabled(is_default)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        s_reset(
                            HostAction::plugin_message(PLUGIN_ID, MinimapMessage::ResetDefaults),
                            window,
                            cx,
                        );
                    }),
                ),
        )
        .child(Divider::horizontal(comp))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(SectionHeader::new(
                    view.t("minimap.settings.mode_section").into_owned(),
                    comp,
                ))
                .child(mode_segmented)
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(view.t("minimap.settings.mode_caption").into_owned()),
                ),
        )
        .child(Divider::horizontal(comp))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    SectionHeader::new(view.t("minimap.settings.width").into_owned(), comp)
                        .trailing_element(
                            NumericStepper::new(
                                "minimap-width-stepper",
                                format!("{:.0} px", config.width_px),
                                IconName::Minimize,
                                IconName::Plus,
                                comp,
                            )
                            .tooltips(
                                view.t("minimap.settings.decrease").into_owned(),
                                view.t("minimap.settings.increase").into_owned(),
                            )
                            .size(ControlSize::Sm)
                            .min_value_width(52.0)
                            .can_decrement(config.width_px > MinimapConfig::MIN_WIDTH_PX + 0.5)
                            .can_increment(config.width_px < MinimapConfig::MAX_WIDTH_PX - 0.5)
                            .motion(motion)
                            .on_decrement(move |window, cx| {
                                s_dec(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        MinimapMessage::SetWidth(dec_w),
                                    ),
                                    window,
                                    cx,
                                );
                            })
                            .on_increment(move |window, cx| {
                                s_inc(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        MinimapMessage::SetWidth(inc_w),
                                    ),
                                    window,
                                    cx,
                                );
                            }),
                        ),
                )
                .child(width_chips),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(SectionHeader::new(
                    view.t("minimap.settings.opacity").into_owned(),
                    comp,
                ))
                .child(opacity_chips),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    ToggleRow::new(
                        "minimap-toggle-reserve-space",
                        view.t("minimap.settings.reserve_space").into_owned(),
                        config.reserve_space,
                        comp,
                    )
                    .subtitle(view.t("minimap.settings.reserve_space_desc").into_owned())
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        s_reserve(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                MinimapMessage::SetReserveSpace(next_reserve),
                            ),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    ToggleRow::new(
                        "minimap-toggle-search-markers",
                        view.t("minimap.settings.search_markers").into_owned(),
                        config.show_search_markers,
                        comp,
                    )
                    .subtitle(view.t("minimap.settings.search_markers_desc").into_owned())
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        s_markers(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                MinimapMessage::SetShowSearchMarkers(next_markers),
                            ),
                            window,
                            cx,
                        );
                    }),
                ),
        )
        .into_any_element()
}
