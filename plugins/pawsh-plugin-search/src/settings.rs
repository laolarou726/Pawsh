//! Preferences -> Console Search settings tab for `pawsh.search`.

use crate::PLUGIN_ID;
use crate::config::SearchPluginConfig;
use crate::i18n::SearchKey;
use crate::state::SearchMessage;
use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Button, ButtonVariant, ControlSize, SectionHeader, SettingsGroup, ToggleRow,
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

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            div().w_full().flex().items_center().justify_end().child(
                Button::new(
                    "search-settings-reset",
                    view.msg(SearchKey::SettingsReset),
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
        .child(SectionHeader::new(
            view.msg(SearchKey::SettingsDefaultsSection),
            comp,
        ))
        .child(
            SettingsGroup::new(comp)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "search-toggle-case-default",
                        view.msg(SearchKey::SettingsCaseDefault),
                        config.case_sensitive_default,
                        comp,
                    )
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
                        view.msg(SearchKey::SettingsWordDefault),
                        config.whole_word_default,
                        comp,
                    )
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
                        view.msg(SearchKey::SettingsRegexDefault),
                        config.use_regex_default,
                        comp,
                    )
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
        .child(SectionHeader::new(
            view.msg(SearchKey::SettingsBehaviorSection),
            comp,
        ))
        .child(
            SettingsGroup::new(comp)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "search-toggle-wrap",
                        view.msg(SearchKey::SettingsWrapAround),
                        config.wrap_around,
                        comp,
                    )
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
                        view.msg(SearchKey::SettingsAutoJump),
                        config.auto_jump_on_type,
                        comp,
                    )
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
        .into_any_element()
}
