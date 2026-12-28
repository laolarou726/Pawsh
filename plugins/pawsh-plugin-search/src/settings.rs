//! Preferences -> Console Search settings tab for `pawsh.search`.

use crate::PLUGIN_ID;
use crate::config::SearchPluginConfig;
use crate::i18n::SearchKey;
use crate::state::SearchMessage;
use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div};
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Button, ButtonVariant, ControlSize, SectionHeader, SettingsGroup, ToggleRow,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView, ui_rem};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

fn dispatch_msg(
    sink: &HostActionSink,
    msg: SearchMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg), window, cx);
    }
}

pub fn render_settings_tab(
    config: SearchPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = view.effective_motion();

    let is_default = config == SearchPluginConfig::default();

    let mut cfg_case = config;
    cfg_case.case_sensitive_default = !config.case_sensitive_default;

    let mut cfg_word = config;
    cfg_word.whole_word_default = !config.whole_word_default;

    let mut cfg_regex = config;
    cfg_regex.use_regex_default = !config.use_regex_default;

    let mut cfg_wrap = config;
    cfg_wrap.wrap_around = !config.wrap_around;

    let mut cfg_jump = config;
    cfg_jump.auto_jump_on_type = !config.auto_jump_on_type;

    let reset_btn = Button::new(
        "search-settings-reset",
        view.msg(SearchKey::SettingsReset),
        comp,
    )
    .variant(ButtonVariant::Ghost)
    .size(ControlSize::Xs)
    .icon(IconName::RotateCcw)
    .disabled(is_default)
    .motion(motion)
    .on_click(dispatch_msg(sink, SearchMessage::ResetDefaults));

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
                    SectionHeader::new(view.msg(SearchKey::SettingsDefaultsSection), comp)
                        .trailing_element(reset_btn),
                )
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
                            .on_toggle(dispatch_msg(sink, SearchMessage::SetConfig(cfg_case))),
                        )
                        .child(
                            ToggleRow::new(
                                "search-toggle-word-default",
                                view.msg(SearchKey::SettingsWordDefault),
                                config.whole_word_default,
                                comp,
                            )
                            .motion(motion)
                            .on_toggle(dispatch_msg(sink, SearchMessage::SetConfig(cfg_word))),
                        )
                        .child(
                            ToggleRow::new(
                                "search-toggle-regex-default",
                                view.msg(SearchKey::SettingsRegexDefault),
                                config.use_regex_default,
                                comp,
                            )
                            .motion(motion)
                            .on_toggle(dispatch_msg(sink, SearchMessage::SetConfig(cfg_regex))),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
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
                            .on_toggle(dispatch_msg(sink, SearchMessage::SetConfig(cfg_wrap))),
                        )
                        .child(
                            ToggleRow::new(
                                "search-toggle-auto-jump",
                                view.msg(SearchKey::SettingsAutoJump),
                                config.auto_jump_on_type,
                                comp,
                            )
                            .motion(motion)
                            .on_toggle(dispatch_msg(sink, SearchMessage::SetConfig(cfg_jump))),
                        ),
                ),
        )
        .into_any_element()
}
