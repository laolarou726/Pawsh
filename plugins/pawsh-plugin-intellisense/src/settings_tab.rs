//! Preferences -> IntelliSense settings tab renderer (100% localized EN & zh-CN).

use crate::engine::IntelliSenseConfig;
use crate::{IntelliSenseMsg, PLUGIN_ID};
use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, IconName, WorkspaceRenderView, icon_action_button, section_divider,
    section_header, segmented_option, toggle_row,
};
use std::rc::Rc;

/// Renders the IntelliSense tab inside Core's Preferences drawer.
pub fn render_intellisense_settings_tab(
    config: &IntelliSenseConfig,
    history_count: usize,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();

    let save_cfg = |updated: IntelliSenseConfig, sink: &HostActionSink| {
        let s = Rc::clone(sink);
        move |window: &mut gpui::Window, cx: &mut gpui::App| {
            s(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    IntelliSenseMsg::UpdateConfig(updated.clone()),
                ),
                window,
                cx,
            );
        }
    };

    // Enable toggle
    let mut cfg_toggle = config.clone();
    cfg_toggle.enabled = !config.enabled;
    let on_toggle_enabled = save_cfg(cfg_toggle, sink);

    // Trigger mode segmented options
    let mut cfg_auto = config.clone();
    cfg_auto.auto_trigger = true;
    let on_auto = save_cfg(cfg_auto, sink);

    let mut cfg_manual = config.clone();
    cfg_manual.auto_trigger = false;
    let on_manual = save_cfg(cfg_manual, sink);

    // Show descriptions toggle
    let mut cfg_desc = config.clone();
    cfg_desc.show_descriptions = !config.show_descriptions;
    let on_desc = save_cfg(cfg_desc, sink);

    // Source toggles
    let mut cfg_specs = config.clone();
    cfg_specs.enable_specs = !config.enable_specs;
    let on_specs = save_cfg(cfg_specs, sink);

    let mut cfg_hist = config.clone();
    cfg_hist.enable_history = !config.enable_history;
    let on_hist = save_cfg(cfg_hist, sink);

    let mut cfg_paths = config.clone();
    cfg_paths.enable_paths = !config.enable_paths;
    let on_paths = save_cfg(cfg_paths, sink);

    // Max visible items segmented track
    let mut max_items_row = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0));
    for count in [5usize, 8, 12, 16] {
        let mut next = config.clone();
        next.max_visible_items = count;
        let on_pick = save_cfg(next, sink);
        max_items_row = max_items_row.child(segmented_option(
            format!("intellisense-max-items-{count}"),
            count.to_string(),
            None,
            config.max_visible_items == count,
            theme,
            on_pick,
        ));
    }

    let reload_sink = Rc::clone(sink);
    let clear_sink = Rc::clone(sink);
    let count_str = history_count.to_string();
    let indexed_label = view.t_args(
        "intellisense.settings.history_count",
        &[("count", &count_str)],
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        // Section 1: General Behavior
        .child(section_header(
            view.t("intellisense.settings.section.general").into_owned(),
            None,
            theme,
        ))
        .child(toggle_row(
            "intellisense-enable-toggle",
            view.t("intellisense.settings.enabled.label").into_owned(),
            view.t("intellisense.settings.enabled.desc").into_owned(),
            config.enabled,
            theme,
            on_toggle_enabled,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div().text_size(px(12.0)).text_color(theme.text).child(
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
                .child(
                    div()
                        .w_full()
                        .p(px(3.0))
                        .rounded(px(8.0))
                        .bg(theme.control_bg)
                        .overflow_hidden()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(segmented_option(
                            "intellisense-trigger-auto",
                            view.t("intellisense.settings.trigger_mode.auto")
                                .into_owned(),
                            Some(IconName::Zap),
                            config.auto_trigger,
                            theme,
                            on_auto,
                        ))
                        .child(segmented_option(
                            "intellisense-trigger-manual",
                            view.t("intellisense.settings.trigger_mode.manual")
                                .into_owned(),
                            Some(IconName::Command),
                            !config.auto_trigger,
                            theme,
                            on_manual,
                        )),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(theme.text)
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
        .child(toggle_row(
            "intellisense-show-desc-toggle",
            view.t("intellisense.settings.show_descriptions.label")
                .into_owned(),
            view.t("intellisense.settings.show_descriptions.desc")
                .into_owned(),
            config.show_descriptions,
            theme,
            on_desc,
        ))
        .child(section_divider(theme))
        // Section 2: Suggestion Sources
        .child(section_header(
            view.t("intellisense.settings.section.sources").into_owned(),
            None,
            theme,
        ))
        .child(toggle_row(
            "intellisense-specs-toggle",
            view.t("intellisense.settings.specs.label").into_owned(),
            view.t("intellisense.settings.specs.desc").into_owned(),
            config.enable_specs,
            theme,
            on_specs,
        ))
        .child(toggle_row(
            "intellisense-history-toggle",
            view.t("intellisense.settings.history.label").into_owned(),
            view.t("intellisense.settings.history.desc").into_owned(),
            config.enable_history,
            theme,
            on_hist,
        ))
        .child(toggle_row(
            "intellisense-paths-toggle",
            view.t("intellisense.settings.paths.label").into_owned(),
            view.t("intellisense.settings.paths.desc").into_owned(),
            config.enable_paths,
            theme,
            on_paths,
        ))
        .child(section_divider(theme))
        // Section 3: History Maintenance
        .child(section_header(
            view.t("intellisense.settings.section.maintenance")
                .into_owned(),
            Some(indexed_label.into()),
            theme,
        ))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(icon_action_button(
                    "intellisense-reload-history",
                    IconName::RotateCcw,
                    view.t("intellisense.settings.action.reload_history")
                        .into_owned(),
                    true,
                    theme,
                    move |window, cx| {
                        reload_sink(
                            HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::ReloadHistory),
                            window,
                            cx,
                        );
                    },
                ))
                .child(icon_action_button(
                    "intellisense-clear-history",
                    IconName::Trash,
                    view.t("intellisense.settings.action.clear_history")
                        .into_owned(),
                    false,
                    theme,
                    move |window, cx| {
                        clear_sink(
                            HostAction::plugin_message(PLUGIN_ID, IntelliSenseMsg::ClearHistory),
                            window,
                            cx,
                        );
                    },
                )),
        )
        .into_any_element()
}
