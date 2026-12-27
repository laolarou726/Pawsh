use crate::oobe::i18n::OobeKey;
use crate::oobe::state::{
    OobeAppearanceMode, OobePresetBundle, OobeStep, oobe_motion_preset_label_msg,
};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    Styled, div,
};
use pawsh_core::I18nSnapshot;
use pawsh_ui::components::{Button, ButtonVariant, ControlSize, SettingsGroup};
use pawsh_ui::icons::{ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::{rgb_to_hsla, swatch_dot_border};
use pawsh_ui::{I18nUiExt, WhenExt, ui_rem};

use super::{OobeWindowView, StepRenderCtx};

struct SummaryRowSpec {
    id: &'static str,
    probe_key: &'static str,
    icon: IconName,
    label: SharedString,
    value: AnyElement,
    target_step: OobeStep,
    open_appearance_customize: bool,
}

impl OobeWindowView {
    fn render_summary_row(
        &self,
        spec: SummaryRowSpec,
        interactive: bool,
        change_label: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let SummaryRowSpec {
            id,
            probe_key,
            icon,
            label,
            value,
            target_step,
            open_appearance_customize,
        } = spec;

        let mut btn = Button::new(SharedString::from(format!("{id}-btn")), change_label, ct)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .motion(policy);
        if interactive {
            let weak = cx.weak_entity();
            btn = btn.on_click(move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if open_appearance_customize {
                        this.customize_appearance_open = true;
                    }
                    this.go_to_step(target_step, cx);
                });
            });
        }

        div()
            .id(id)
            .relative()
            .w_full()
            .min_w(ui_rem(0.0))
            .px(ui_rem(14.0))
            .py(ui_rem(12.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(ui_rem(14.0))
            .when_some(self.probe_layer(probe_key), ParentElement::child)
            .child(
                div()
                    .w(ui_rem(116.0))
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(8.0))
                    .child(render_icon(icon, ICON_SM, theme.text_muted))
                    .child(
                        div()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_muted)
                            .whitespace_nowrap()
                            .truncate()
                            .child(label),
                    ),
            )
            .child(div().flex_1().min_w(ui_rem(0.0)).child(value))
            .child(div().flex_shrink_0().child(btn))
            .into_any_element()
    }

    pub(super) fn render_step_ready(
        &self,
        ctx: StepRenderCtx,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let change_label = i18n.msg_shared(OobeKey::ActionEdit);

        // Language value
        let resolved_locale = self.state.resolved_locale();
        let lang_value = if self.state.locale.is_none() {
            i18n.fmt_shared(OobeKey::summary_language_follow(
                resolved_locale.native_name(),
            ))
        } else {
            SharedString::new_static(resolved_locale.native_name())
        };

        // Appearance value + tiny 5-dot swatch
        let dark_name = self
            .state
            .find_theme(&self.state.dark_theme_id)
            .map_or_else(|| self.state.dark_theme_id.clone(), |t| t.name.clone());
        let light_name = self
            .state
            .find_theme(&self.state.light_theme_id)
            .map_or_else(|| self.state.light_theme_id.clone(), |t| t.name.clone());
        let theme_text = match self.state.appearance_mode {
            OobeAppearanceMode::FollowSystem => {
                i18n.fmt_shared(OobeKey::summary_theme_follow_pair(&dark_name, &light_name))
            }
            OobeAppearanceMode::Dark => {
                let mode = i18n.msg(OobeKey::ThemeModeDark);
                i18n.fmt_shared(OobeKey::summary_theme_fixed(mode.as_str(), &dark_name))
            }
            OobeAppearanceMode::Light => {
                let mode = i18n.msg(OobeKey::ThemeModeLight);
                i18n.fmt_shared(OobeKey::summary_theme_fixed(mode.as_str(), &light_name))
            }
        };
        let preview = self.state.preview_palette();
        let mut swatch_dots = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(4.0))
            .flex_shrink_0();
        for rgb in [
            preview.colors.accent,
            preview.ansi.red,
            preview.ansi.green,
            preview.ansi.yellow,
            preview.ansi.cyan,
        ] {
            swatch_dots = swatch_dots.child(
                div()
                    .w(ui_rem(8.0))
                    .h(ui_rem(8.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(rgb_to_hsla(rgb, 1.0))
                    .border_1()
                    .border_color(swatch_dot_border(rgb, theme)),
            );
        }
        let appearance_val = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(theme_text),
            )
            .child(swatch_dots)
            .into_any_element();

        // Features value ("preset · N of M enabled")
        let total = self.state.plugins.len();
        let enabled = self.state.enabled_plugin_count();
        let features_text = if total == 0 || enabled == 0 {
            i18n.msg_shared(OobeKey::SummaryPluginsNone)
        } else {
            let preset_msg = self
                .state
                .active_preset()
                .map_or(OobeKey::PluginsPresetCustom, OobePresetBundle::label_msg);
            let preset_name = i18n.msg(preset_msg);
            i18n.fmt_shared(OobeKey::summary_plugins_value(
                preset_name.as_str(),
                enabled,
                total,
            ))
        };

        let mut summary_group = SettingsGroup::new(ct)
            .motion(policy)
            .child(
                self.render_summary_row(
                    SummaryRowSpec {
                        id: "oobe-summary-edit-lang",
                        probe_key: "s4-row-lang",
                        icon: IconName::Globe,
                        label: i18n.msg_shared(OobeKey::SummaryLanguageTitle),
                        value: div()
                            .text_size(ui_rem(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(lang_value)
                            .into_any_element(),
                        target_step: OobeStep::Language,
                        open_appearance_customize: false,
                    },
                    ctx.interactive,
                    change_label.clone(),
                    cx,
                ),
            )
            .child(self.render_summary_row(
                SummaryRowSpec {
                    id: "oobe-summary-edit-theme",
                    probe_key: "s4-row-theme",
                    icon: IconName::Palette,
                    label: i18n.msg_shared(OobeKey::SummaryThemeTitle),
                    value: appearance_val,
                    target_step: OobeStep::ThemeAndColors,
                    open_appearance_customize: false,
                },
                ctx.interactive,
                change_label.clone(),
                cx,
            ))
            .child(
                self.render_summary_row(
                    SummaryRowSpec {
                        id: "oobe-summary-edit-plugins",
                        probe_key: "s4-row-features",
                        icon: IconName::Puzzle,
                        label: i18n.msg_shared(OobeKey::SummaryPluginsTitle),
                        value: div()
                            .text_size(ui_rem(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(features_text)
                            .into_any_element(),
                        target_step: OobeStep::Plugins,
                        open_appearance_customize: false,
                    },
                    ctx.interactive,
                    change_label.clone(),
                    cx,
                ),
            );

        if self.state.motion_plugin_enabled {
            let preset_name = i18n.msg_shared(oobe_motion_preset_label_msg(
                self.state.effective_motion_preset(),
            ));
            summary_group = summary_group.child(
                self.render_summary_row(
                    SummaryRowSpec {
                        id: "oobe-summary-edit-motion",
                        probe_key: "s4-row-motion",
                        icon: IconName::Spline,
                        label: i18n.msg_shared(OobeKey::SummaryMotionTitle),
                        value: div()
                            .text_size(ui_rem(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(preset_name)
                            .into_any_element(),
                        target_step: OobeStep::ThemeAndColors,
                        open_appearance_customize: true,
                    },
                    ctx.interactive,
                    change_label.clone(),
                    cx,
                ),
            );
        }

        if self.state.show_cloud_sync_onboarding() {
            let cs_value = if self.state.cloud_sync_auto_sync {
                let interval =
                    Self::format_oobe_debounce_interval(self.state.cloud_sync_debounce_secs, i18n);
                i18n.fmt_shared(OobeKey::summary_cloud_sync_on(interval.as_ref()))
            } else {
                i18n.msg_shared(OobeKey::SummaryCloudSyncOff)
            };
            summary_group = summary_group.child(
                self.render_summary_row(
                    SummaryRowSpec {
                        id: "oobe-summary-edit-cloud-sync",
                        probe_key: "s4-row-cloud-sync",
                        icon: IconName::CloudSync,
                        label: i18n.msg_shared(OobeKey::SummaryCloudSyncTitle),
                        value: div()
                            .text_size(ui_rem(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(cs_value)
                            .into_any_element(),
                        target_step: OobeStep::Plugins,
                        open_appearance_customize: false,
                    },
                    ctx.interactive,
                    change_label,
                    cx,
                ),
            );
        }

        let header = div().w_full().flex().flex_col().gap(ui_rem(4.0)).child(
            div()
                .text_size(ui_rem(22.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(i18n.msg_shared(OobeKey::Step4Title)),
        );

        div()
            .relative()
            .w_full()
            .pt(ui_rem(28.0))
            .flex()
            .flex_col()
            .gap(ui_rem(20.0))
            .when_some(self.probe_layer("s4-column"), ParentElement::child)
            .child(self.wrap_stagger(ctx.stagger_id("oobe-s4-head", 0), 0, 6.0, ctx, header))
            .child(
                self.wrap_stagger(
                    ctx.stagger_id("oobe-s4-group", 1),
                    1,
                    8.0,
                    ctx,
                    div()
                        .relative()
                        .w_full()
                        .when_some(self.probe_layer("s4-summary-group"), ParentElement::child)
                        .child(summary_group),
                ),
            )
            .into_any_element()
    }
}
