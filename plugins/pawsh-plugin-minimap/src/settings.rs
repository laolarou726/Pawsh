//! Preferences -> Scrollbar & Minimap settings tab for `pawsh.minimap`.

use crate::PLUGIN_ID;
use crate::config::MinimapConfig;
use crate::i18n::MinimapKey;
use crate::state::MinimapMessage;
use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div};
use pawsh_core::ScrollbarMode;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Button, ButtonVariant, ControlSize, NumericStepper, SectionHeader, SegmentedControl,
    SegmentedItem, SettingRow, SettingsGroup, ToggleRow,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView, ui_rem};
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
        SegmentedItem::new(view.msg(MinimapKey::SettingsModeStandard)),
        SegmentedItem::new(view.msg(MinimapKey::SettingsModeMinimap)),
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

    let s_dec = Rc::clone(sink);
    let dec_w = (config.width_px - 8.0).max(MinimapConfig::MIN_WIDTH_PX);
    let s_inc = Rc::clone(sink);
    let inc_w = (config.width_px + 8.0).min(MinimapConfig::MAX_WIDTH_PX);
    let width_stepper = NumericStepper::new(
        "minimap-width-stepper",
        format!("{:.0} px", config.width_px),
        IconName::Minus,
        IconName::Plus,
        comp,
    )
    .tooltips(
        view.msg(MinimapKey::SettingsDecrease),
        view.msg(MinimapKey::SettingsIncrease),
    )
    .size(ControlSize::Sm)
    .min_value_width(52.0)
    .can_decrement(config.width_px > MinimapConfig::MIN_WIDTH_PX + 0.5)
    .can_increment(config.width_px < MinimapConfig::MAX_WIDTH_PX - 0.5)
    .motion(motion)
    .on_decrement(move |window, cx| {
        s_dec(
            HostAction::plugin_message(PLUGIN_ID, MinimapMessage::SetWidth(dec_w)),
            window,
            cx,
        );
    })
    .on_increment(move |window, cx| {
        s_inc(
            HostAction::plugin_message(PLUGIN_ID, MinimapMessage::SetWidth(inc_w)),
            window,
            cx,
        );
    });

    let opacity_presets: [(f32, &'static str); 4] =
        [(0.50, "50%"), (0.75, "75%"), (0.85, "85%"), (1.00, "100%")];
    let active_opacity_idx = opacity_presets
        .iter()
        .enumerate()
        .min_by(|(_, (a, _)), (_, (b, _))| {
            (config.opacity - a)
                .abs()
                .total_cmp(&(config.opacity - b).abs())
        })
        .map_or(0, |(idx, _)| idx);
    let opacity_items: Vec<SegmentedItem> = opacity_presets
        .iter()
        .map(|(_, label)| SegmentedItem::new(*label))
        .collect();
    let s_op = Rc::clone(sink);
    let opacity_segmented = SegmentedControl::new(
        "minimap-opacity-segmented",
        opacity_items,
        active_opacity_idx,
        comp,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&(val, _)) = opacity_presets.get(idx) {
            s_op(
                HostAction::plugin_message(PLUGIN_ID, MinimapMessage::SetOpacity(val)),
                window,
                cx,
            );
        }
    });

    let s_reserve = Rc::clone(sink);
    let next_reserve = !config.reserve_space;
    let s_markers = Rc::clone(sink);
    let next_markers = !config.show_search_markers;
    let s_prompt_markers = Rc::clone(sink);
    let next_prompt_markers = !config.show_prompt_markers;
    let s_reset = Rc::clone(sink);

    let reset_btn = Button::new(
        "minimap-settings-reset",
        view.msg(MinimapKey::SettingsReset),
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
    });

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
                .child(
                    SectionHeader::new(view.msg(MinimapKey::SettingsModeSection), comp)
                        .trailing_element(reset_btn),
                )
                .child(mode_segmented),
        )
        .child(
            SettingsGroup::new(comp)
                .motion(motion)
                .child(
                    SettingRow::new(
                        "minimap-width-row",
                        view.msg(MinimapKey::SettingsWidth),
                        comp,
                    )
                    .control(width_stepper)
                    .motion(motion),
                )
                .child(
                    SettingRow::new(
                        "minimap-opacity-row",
                        view.msg(MinimapKey::SettingsOpacity),
                        comp,
                    )
                    .stacked(true)
                    .control(opacity_segmented)
                    .motion(motion),
                )
                .child(
                    ToggleRow::new(
                        "minimap-toggle-reserve-space",
                        view.msg(MinimapKey::SettingsReserveSpace),
                        config.reserve_space,
                        comp,
                    )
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
                        view.msg(MinimapKey::SettingsSearchMarkers),
                        config.show_search_markers,
                        comp,
                    )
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
                )
                .child(
                    ToggleRow::new(
                        "minimap-toggle-prompt-markers",
                        view.msg(MinimapKey::SettingsPromptMarkers),
                        config.show_prompt_markers,
                        comp,
                    )
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        s_prompt_markers(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                MinimapMessage::SetShowPromptMarkers(next_prompt_markers),
                            ),
                            window,
                            cx,
                        );
                    }),
                ),
        )
        .into_any_element()
}
