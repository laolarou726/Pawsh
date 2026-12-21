//! Preferences -> IntelliSense settings tab renderer (100% localized EN & zh-CN).

use crate::engine::IntelliSenseConfig;
use crate::{IntelliSenseMsg, PLUGIN_ID};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Button, ButtonVariant, Divider, SectionHeader, SegmentedControl, SegmentedItem, ToggleRow,
};
use pawsh_ui::{ControlSize, HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

/// Renders the IntelliSense tab inside Core's Preferences drawer.
pub fn render_intellisense_settings_tab(
    config: &IntelliSenseConfig,
    history_count: usize,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let child_disabled = !config.enabled;

    let save_cfg = |updated: IntelliSenseConfig, sink: &HostActionSink| {
        let s = Rc::clone(sink);
        move |window: &mut gpui::Window, cx: &mut gpui::App| {
            s(
                HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::UpdateConfig(updated)),
                window,
                cx,
            );
        }
    };

    // Enable toggle
    let mut cfg_toggle = *config;
    cfg_toggle.enabled = !config.enabled;
    let on_toggle_enabled = save_cfg(cfg_toggle, sink);

    // Trigger mode segmented control
    let mut cfg_auto = *config;
    cfg_auto.auto_trigger = true;
    let mut cfg_manual = *config;
    cfg_manual.auto_trigger = false;
    let trigger_seg = SegmentedControl::new(
        "intellisense-trigger-mode-seg",
        vec![
            SegmentedItem::new(
                view.t("intellisense.settings.trigger_mode.auto")
                    .into_owned(),
            )
            .icon(IconName::Zap)
            .on_select(save_cfg(cfg_auto, sink)),
            SegmentedItem::new(
                view.t("intellisense.settings.trigger_mode.manual")
                    .into_owned(),
            )
            .icon(IconName::Command)
            .on_select(save_cfg(cfg_manual, sink)),
        ],
        usize::from(!config.auto_trigger),
        ct,
    )
    .size(ControlSize::Sm)
    .disabled(child_disabled)
    .motion(motion);

    // Min prefix characters segmented control (1 / 2 / 3)
    let prefix_counts = [1usize, 2, 3];
    let prefix_items: Vec<SegmentedItem> = prefix_counts
        .iter()
        .map(|&count| {
            let mut next = *config;
            next.min_prefix_chars = count;
            SegmentedItem::new(count.to_string()).on_select(save_cfg(next, sink))
        })
        .collect();
    let active_prefix_idx = prefix_counts
        .iter()
        .position(|&c| c == config.min_prefix_chars)
        .unwrap_or(1);
    let min_prefix_seg = SegmentedControl::new(
        "intellisense-min-prefix-seg",
        prefix_items,
        active_prefix_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .disabled(child_disabled || !config.auto_trigger)
    .motion(motion);

    // Show descriptions toggle
    let mut cfg_desc = *config;
    cfg_desc.show_descriptions = !config.show_descriptions;
    let on_desc = save_cfg(cfg_desc, sink);

    // Source toggles
    let mut cfg_specs = *config;
    cfg_specs.enable_specs = !config.enable_specs;
    let on_specs = save_cfg(cfg_specs, sink);

    let mut cfg_hist = *config;
    cfg_hist.enable_history = !config.enable_history;
    let on_hist = save_cfg(cfg_hist, sink);

    let mut cfg_paths = *config;
    cfg_paths.enable_paths = !config.enable_paths;
    let on_paths = save_cfg(cfg_paths, sink);

    // Remote SSH IntelliSense toggles & TTL segmented control
    let mut cfg_remote_paths = *config;
    cfg_remote_paths.enable_remote_paths = !config.enable_remote_paths;
    let on_remote_paths = save_cfg(cfg_remote_paths, sink);

    let mut cfg_remote_hist = *config;
    cfg_remote_hist.enable_remote_history = !config.enable_remote_history;
    let on_remote_hist = save_cfg(cfg_remote_hist, sink);

    let ttl_options = [5u64, 8, 15, 30];
    let ttl_items: Vec<SegmentedItem> = ttl_options
        .iter()
        .map(|&secs| {
            let mut next = *config;
            next.remote_path_cache_ttl_secs = secs;
            let secs_str = secs.to_string();
            let label = view.t_args(
                "intellisense.settings.remote_path_ttl.seconds",
                &[("secs", &secs_str)],
            );
            SegmentedItem::new(label).on_select(save_cfg(next, sink))
        })
        .collect();
    let active_ttl_idx = ttl_options
        .iter()
        .position(|&s| s == config.remote_path_cache_ttl_secs)
        .unwrap_or(1);
    let remote_ttl_seg =
        SegmentedControl::new("intellisense-remote-ttl-seg", ttl_items, active_ttl_idx, ct)
            .size(ControlSize::Sm)
            .disabled(child_disabled || !config.enable_remote_paths)
            .motion(motion);

    // Max visible items segmented control
    let counts = [5usize, 8, 12, 16];
    let max_items_items: Vec<SegmentedItem> = counts
        .iter()
        .map(|&count| {
            let mut next = *config;
            next.max_visible_items = count;
            SegmentedItem::new(count.to_string()).on_select(save_cfg(next, sink))
        })
        .collect();
    let active_count_idx = counts
        .iter()
        .position(|&c| c == config.max_visible_items)
        .unwrap_or(1);
    let max_items_row = SegmentedControl::new(
        "intellisense-max-items-seg",
        max_items_items,
        active_count_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .disabled(child_disabled)
    .motion(motion);

    let reload_sink = Rc::clone(sink);
    let clear_sink = Rc::clone(sink);
    let count_str = history_count.to_string();
    let indexed_label = view.t_args(
        "intellisense.settings.history_count",
        &[("count", &count_str)],
    );

    let field_label_color = if child_disabled {
        ct.text_muted
    } else {
        theme.text
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        // Section 1: General Behavior
        .child(
            SectionHeader::new(
                view.t("intellisense.settings.section.general").into_owned(),
                ct,
            )
            .icon(IconName::Sparkles),
        )
        .child(
            ToggleRow::new(
                "intellisense-enable-toggle",
                view.t("intellisense.settings.enabled.label").into_owned(),
                config.enabled,
                ct,
            )
            .subtitle(view.t("intellisense.settings.enabled.desc").into_owned())
            .motion(motion)
            .on_toggle(on_toggle_enabled),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(field_label_color)
                        .child(
                            view.t("intellisense.settings.trigger_mode.label")
                                .into_owned(),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(
                            view.t("intellisense.settings.trigger_mode.desc")
                                .into_owned(),
                        ),
                )
                .child(trigger_seg),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if child_disabled || !config.auto_trigger {
                            ct.text_muted
                        } else {
                            theme.text
                        })
                        .child(
                            view.t("intellisense.settings.min_prefix.label")
                                .into_owned(),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(view.t("intellisense.settings.min_prefix.desc").into_owned()),
                )
                .child(min_prefix_seg),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(field_label_color)
                        .child(view.t("intellisense.settings.max_items.label").into_owned()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(view.t("intellisense.settings.max_items.desc").into_owned()),
                )
                .child(max_items_row),
        )
        .child(
            ToggleRow::new(
                "intellisense-show-desc-toggle",
                view.t("intellisense.settings.show_descriptions.label")
                    .into_owned(),
                config.show_descriptions,
                ct,
            )
            .subtitle(
                view.t("intellisense.settings.show_descriptions.desc")
                    .into_owned(),
            )
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(on_desc),
        )
        .child(Divider::horizontal(ct))
        // Section 2: Suggestion Sources
        .child(
            SectionHeader::new(
                view.t("intellisense.settings.section.sources").into_owned(),
                ct,
            )
            .icon(IconName::Sliders),
        )
        .child(
            ToggleRow::new(
                "intellisense-specs-toggle",
                view.t("intellisense.settings.specs.label").into_owned(),
                config.enable_specs,
                ct,
            )
            .subtitle(view.t("intellisense.settings.specs.desc").into_owned())
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(on_specs),
        )
        .child(
            ToggleRow::new(
                "intellisense-history-toggle",
                view.t("intellisense.settings.history.label").into_owned(),
                config.enable_history,
                ct,
            )
            .subtitle(view.t("intellisense.settings.history.desc").into_owned())
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(on_hist),
        )
        .child(
            ToggleRow::new(
                "intellisense-paths-toggle",
                view.t("intellisense.settings.paths.label").into_owned(),
                config.enable_paths,
                ct,
            )
            .subtitle(view.t("intellisense.settings.paths.desc").into_owned())
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(on_paths),
        )
        .child(Divider::horizontal(ct))
        // Section 3: Remote SSH IntelliSense
        .child(
            SectionHeader::new(
                view.t("intellisense.settings.section.remote").into_owned(),
                ct,
            )
            .icon(IconName::Server),
        )
        .child(
            ToggleRow::new(
                "intellisense-remote-paths-toggle",
                view.t("intellisense.settings.remote_paths.label")
                    .into_owned(),
                config.enable_remote_paths,
                ct,
            )
            .subtitle(
                view.t("intellisense.settings.remote_paths.desc")
                    .into_owned(),
            )
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(on_remote_paths),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if child_disabled || !config.enable_remote_paths {
                            ct.text_muted
                        } else {
                            theme.text
                        })
                        .child(
                            view.t("intellisense.settings.remote_path_ttl.label")
                                .into_owned(),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(
                            view.t("intellisense.settings.remote_path_ttl.desc")
                                .into_owned(),
                        ),
                )
                .child(remote_ttl_seg),
        )
        .child(
            ToggleRow::new(
                "intellisense-remote-history-toggle",
                view.t("intellisense.settings.remote_history.label")
                    .into_owned(),
                config.enable_remote_history,
                ct,
            )
            .subtitle(
                view.t("intellisense.settings.remote_history.desc")
                    .into_owned(),
            )
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(on_remote_hist),
        )
        .child(Divider::horizontal(ct))
        // Section 4: History Maintenance
        .child(
            SectionHeader::new(
                view.t("intellisense.settings.section.maintenance")
                    .into_owned(),
                ct,
            )
            .icon(IconName::RotateCcw)
            .trailing(indexed_label),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    Button::new(
                        "intellisense-reload-history",
                        view.t("intellisense.settings.action.reload_history")
                            .into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .icon(IconName::RotateCcw)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        reload_sink(
                            HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::ReloadHistory),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new(
                        "intellisense-clear-history",
                        view.t("intellisense.settings.action.clear_history")
                            .into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::DangerOutline)
                    .size(ControlSize::Sm)
                    .icon(IconName::Trash)
                    .disabled(history_count == 0)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        clear_sink(
                            HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::ClearHistory),
                            window,
                            cx,
                        );
                    }),
                ),
        )
        .into_any_element()
}
