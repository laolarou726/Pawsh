//! Preferences -> Console Search settings tab for `pawsh.search`.

use crate::PLUGIN_ID;
use crate::config::SearchPluginConfig;
use crate::state::SearchMessage;
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, ControlSize, Divider, SectionHeader, ToggleRow,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

pub fn render_settings_tab(
    config: SearchPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = view.effective_motion();

    let is_default = config == SearchPluginConfig::default();

    let s_case = Rc::clone(sink);
    let mut cfg_case = config;
    cfg_case.case_sensitive_default = !config.case_sensitive_default;

    let s_word = Rc::clone(sink);
    let mut cfg_word = config;
    cfg_word.whole_word_default = !config.whole_word_default;

    let s_regex = Rc::clone(sink);
    let mut cfg_regex = config;
    cfg_regex.use_regex_default = !config.use_regex_default;

    let s_wrap = Rc::clone(sink);
    let mut cfg_wrap = config;
    cfg_wrap.wrap_around = !config.wrap_around;

    let s_jump = Rc::clone(sink);
    let mut cfg_jump = config;
    cfg_jump.auto_jump_on_type = !config.auto_jump_on_type;

    let s_reset = Rc::clone(sink);

    let (open_hint, next_hint, prev_hint) = if cfg!(target_os = "macos") {
        ("⌘F", "Enter / ⌘G", "⇧Enter / ⇧⌘G")
    } else {
        ("Ctrl+Shift+F", "Enter / F3", "Shift+Enter / Shift+F3")
    };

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
                                .child(view.t("search.settings.title").into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme.text_muted)
                                .child(view.t("search.settings.subtitle").into_owned()),
                        ),
                )
                .child(
                    Button::new(
                        "search-settings-reset",
                        view.t("search.settings.reset").into_owned(),
                        comp,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::RotateCcw)
                    .disabled(is_default)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        s_reset(
                            HostAction::plugin_message(PLUGIN_ID, SearchMessage::ResetDefaults),
                            window,
                            cx,
                        );
                    }),
                ),
        )
        .child(Divider::horizontal(comp))
        .child(SectionHeader::new(
            view.t("search.settings.defaults_section").into_owned(),
            comp,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    ToggleRow::new(
                        "search-toggle-case-default",
                        view.t("search.settings.case_default").into_owned(),
                        config.case_sensitive_default,
                        comp,
                    )
                    .subtitle(view.t("search.settings.case_default_desc").into_owned())
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        s_case(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SearchMessage::SetConfig(cfg_case),
                            ),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    ToggleRow::new(
                        "search-toggle-word-default",
                        view.t("search.settings.word_default").into_owned(),
                        config.whole_word_default,
                        comp,
                    )
                    .subtitle(view.t("search.settings.word_default_desc").into_owned())
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        s_word(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SearchMessage::SetConfig(cfg_word),
                            ),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    ToggleRow::new(
                        "search-toggle-regex-default",
                        view.t("search.settings.regex_default").into_owned(),
                        config.use_regex_default,
                        comp,
                    )
                    .subtitle(view.t("search.settings.regex_default_desc").into_owned())
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        s_regex(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SearchMessage::SetConfig(cfg_regex),
                            ),
                            window,
                            cx,
                        );
                    }),
                ),
        )
        .child(Divider::horizontal(comp))
        .child(SectionHeader::new(
            view.t("search.settings.behavior_section").into_owned(),
            comp,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    ToggleRow::new(
                        "search-toggle-wrap",
                        view.t("search.settings.wrap_around").into_owned(),
                        config.wrap_around,
                        comp,
                    )
                    .subtitle(view.t("search.settings.wrap_around_desc").into_owned())
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        s_wrap(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SearchMessage::SetConfig(cfg_wrap),
                            ),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    ToggleRow::new(
                        "search-toggle-auto-jump",
                        view.t("search.settings.auto_jump").into_owned(),
                        config.auto_jump_on_type,
                        comp,
                    )
                    .subtitle(view.t("search.settings.auto_jump_desc").into_owned())
                    .motion(motion)
                    .on_toggle(move |window, cx| {
                        s_jump(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SearchMessage::SetConfig(cfg_jump),
                            ),
                            window,
                            cx,
                        );
                    }),
                ),
        )
        .child(Divider::horizontal(comp))
        .child(SectionHeader::new(
            view.t("search.settings.shortcuts_section").into_owned(),
            comp,
        ))
        .child(
            Card::new(comp)
                .child(shortcut_row(
                    view.t("search.settings.shortcut_open").into_owned(),
                    open_hint,
                    theme,
                ))
                .child(shortcut_row(
                    view.t("search.settings.shortcut_next").into_owned(),
                    next_hint,
                    theme,
                ))
                .child(shortcut_row(
                    view.t("search.settings.shortcut_prev").into_owned(),
                    prev_hint,
                    theme,
                ))
                .child(shortcut_row(
                    view.t("search.settings.shortcut_close").into_owned(),
                    "Esc",
                    theme,
                )),
        )
        .into_any_element()
}

fn shortcut_row(label: String, shortcut: &str, theme: &pawsh_ui::ResolvedTheme) -> AnyElement {
    div()
        .w_full()
        .py(px(4.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(theme.text)
                .child(label),
        )
        .child(Badge::new(shortcut.to_string(), &theme.components))
        .into_any_element()
}
