use crate::i18n::plugins_meta;
use crate::oobe::i18n::OobeKey;
use crate::oobe::state::{
    OOBE_AUTO_SYNC_INTERVAL_PRESETS, OobePluginCategory, OobePluginOption, OobePresetBundle,
    OobeStep, dependency_label_msg,
};
use gpui_kit::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div,
};
use pawsh_core::I18nSnapshot;
use pawsh_ui::components::{
    Badge, CardRow, Chip, ControlSize, EmptyState, GroupRowPosition, SectionHeader, SettingRow,
    SettingsGroup, Switch, ToggleRow, Tone,
};
use pawsh_ui::icons::{ICON_INLINE, ICON_SM, IconName, render_icon};
use pawsh_ui::motion::{MotionExt, TransitionPreset, lerp_hsla, with_hover_motion};
use pawsh_ui::{I18nUiExt, WhenExt, ui_rem};

use super::{OobeWindowView, StepRenderCtx};

impl OobeWindowView {
    pub(super) fn render_step_plugins(
        &self,
        ctx: StepRenderCtx,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let total = self.state.plugins.len();
        let enabled = self.state.enabled_plugin_count();
        let active_preset = self.state.active_preset();

        if total == 0 {
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(16.0))
                .child(self.render_step_heading(OobeStep::Plugins, i18n))
                .child(
                    SettingsGroup::new(ct).motion(policy).child(
                        EmptyState::new(i18n.msg_shared(OobeKey::PluginsCoreOnlyTitle), ct)
                            .description(i18n.msg_shared(OobeKey::PluginsCoreOnlyDesc))
                            .icon(IconName::Terminal)
                            .motion(policy),
                    ),
                )
                .into_any_element();
        }

        // 3 distinct profile cards in a CardRow (Recommended / Minimal / Full Suite)
        let profile_order = [
            (
                OobePresetBundle::Recommended,
                IconName::Sliders,
                OobeKey::PluginsPresetRecommendedDesc,
            ),
            (
                OobePresetBundle::Minimal,
                IconName::Terminal,
                OobeKey::PluginsPresetMinimalDesc,
            ),
            (
                OobePresetBundle::FullSuite,
                IconName::Blocks,
                OobeKey::PluginsPresetFullSuiteDesc,
            ),
        ];

        let mut profiles_row = CardRow::new().gap(10.0);
        for (idx, (preset, icon, desc_key)) in profile_order.into_iter().enumerate() {
            let is_active = active_preset == Some(preset);
            let preset_count = self
                .state
                .plugins
                .iter()
                .filter(|p| preset.enables_plugin(p))
                .count();
            let count_text = format!("{preset_count} / {total}");
            let rest_bg = if is_active {
                theme.accent_subtle_bg
            } else {
                theme.components.control_bg
            };
            let hover_bg = if is_active {
                theme.components.accent_subtle_hover()
            } else {
                theme.components.control_hover
            };
            let border_color = if is_active {
                theme.accent.alpha(0.58)
            } else {
                theme.subtle_border
            };
            let icon_color = if is_active {
                theme.accent
            } else {
                theme.text_muted
            };
            let title_color = theme.text;
            let muted_color = theme.text_muted;
            let title = i18n.msg_shared(preset.label_msg());
            let desc = i18n.msg_shared(desc_key);
            let probe_key = match idx {
                0 => "s3-profile-0",
                1 => "s3-profile-1",
                _ => "s3-profile-2",
            };
            let probe = self.probe_layer(probe_key);
            let weak = cx.weak_entity();

            let card = with_hover_motion(
                SharedString::from(format!("oobe-profile-hover-{preset:?}")),
                ctx.interactive,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rest_bg, hover_bg, hover_t);
                    let mut el = div()
                        .id(SharedString::from(format!("oobe-preset-{preset:?}")))
                        .relative()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .h_full()
                        .p(ui_rem(14.0))
                        .rounded(ui_rem(10.0))
                        .bg(bg)
                        .border_1()
                        .border_color(border_color)
                        .flex()
                        .flex_col()
                        .gap(ui_rem(10.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(ui_rem(8.0))
                                .child(render_icon(icon, ICON_INLINE, icon_color))
                                .child(
                                    div()
                                        .w(ui_rem(16.0))
                                        .h(ui_rem(16.0))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(is_active, |d| {
                                            d.child(render_icon(IconName::Check, 14.0, icon_color))
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .flex()
                                .flex_col()
                                .gap(ui_rem(3.0))
                                .child(
                                    div()
                                        .w_full()
                                        .min_w(ui_rem(0.0))
                                        .text_size(ui_rem(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(title_color)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(title.clone()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w(ui_rem(0.0))
                                        .text_size(ui_rem(11.5))
                                        .text_color(muted_color)
                                        .child(desc.clone()),
                                ),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if is_active { icon_color } else { muted_color })
                                .child(count_text.clone()),
                        );
                    if let Some(p) = probe {
                        el = el.child(p);
                    }
                    if ctx.interactive {
                        let weak = weak.clone();
                        el = el.cursor_pointer().on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| this.apply_preset(preset, cx));
                        });
                    }
                    div()
                        .w_full()
                        .h_full()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .flex_row()
                        .items_stretch()
                        .child(el)
                },
            );

            profiles_row = profiles_row.child(self.wrap_stagger(
                ctx.stagger_id("oobe-s3-prof", idx as u64),
                idx,
                8.0,
                ctx,
                div().w_full().h_full().min_w(ui_rem(0.0)).child(card),
            ));
        }

        // Collapsible "Customize individual plugins (N / M)" grouped by category
        let disclosure_label =
            i18n.fmt_shared(OobeKey::plugins_customize_disclosure(enabled, total));
        let disclosure_header = self.render_disclosure_header(
            "oobe-customize-plugins",
            disclosure_label,
            self.customize_plugins_open,
            ctx.interactive,
            Self::toggle_customize_plugins,
            cx,
        );

        let mut customize_section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(10.0))
            .pt(ui_rem(4.0))
            .border_t_1()
            .border_color(theme.divider_hairline)
            .child(disclosure_header);

        if self.customize_plugins_open {
            let mut categories_col = div().w_full().flex().flex_col().gap(ui_rem(14.0));
            let mut first_row_probed = false;
            for category in OobePluginCategory::ALL {
                let items: Vec<(usize, &OobePluginOption)> = self
                    .state
                    .plugins
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.category == category)
                    .collect();
                if items.is_empty() {
                    continue;
                }
                let (cat_enabled, cat_total) = self.state.category_counts(category);
                let cat_count = i18n.fmt_shared(OobeKey::plugins_cat_count(cat_enabled, cat_total));

                let mut group = SettingsGroup::new(ct).motion(policy);
                let item_len = items.len();
                for (row_idx, (idx, plugin)) in items.into_iter().enumerate() {
                    let attach_probe = !first_row_probed;
                    first_row_probed = true;
                    group = group.child(self.render_plugin_row(
                        idx,
                        GroupRowPosition::from_index(row_idx, item_len),
                        plugin,
                        ctx.interactive,
                        attach_probe,
                        i18n,
                        cx,
                    ));
                }

                categories_col = categories_col.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(ui_rem(6.0))
                        .child(
                            SectionHeader::new(i18n.msg_shared(category.label_msg()), ct)
                                .icon(category.icon())
                                .trailing(cat_count),
                        )
                        .child(group),
                );
            }
            customize_section = customize_section.child(categories_col.motion_enter(
                "oobe-plugins-enter",
                &policy,
                TransitionPreset::Fade,
            ));
        }

        let mut step_col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(18.0))
            .child(self.render_step_heading(OobeStep::Plugins, i18n))
            .child(
                div()
                    .relative()
                    .w_full()
                    .when_some(self.probe_layer("s3-profiles"), ParentElement::child)
                    .child(profiles_row),
            );

        if self.state.show_cloud_sync_onboarding() {
            step_col =
                step_col.child(self.render_cloud_sync_onboarding_card(ctx.interactive, i18n, cx));
        }

        step_col.child(customize_section).into_any_element()
    }

    pub(super) fn format_oobe_debounce_interval(secs: u64, i18n: &I18nSnapshot) -> SharedString {
        if secs >= 60 && secs.is_multiple_of(60) {
            i18n.fmt_shared(OobeKey::cloud_sync_interval_mins(secs / 60))
        } else {
            i18n.fmt_shared(OobeKey::cloud_sync_interval_secs(secs))
        }
    }

    fn render_cloud_sync_onboarding_card(
        &self,
        interactive: bool,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let auto_on = self.state.cloud_sync_auto_sync;
        let debounce_secs = self.state.cloud_sync_debounce_secs;

        let mut toggle_row = ToggleRow::new(
            "oobe-cloud-sync-auto-toggle",
            i18n.msg_shared(OobeKey::CloudSyncAutoToggleTitle),
            auto_on,
            ct,
        )
        .subtitle(i18n.msg_shared(OobeKey::CloudSyncAutoToggleDesc))
        .group_position(if auto_on {
            GroupRowPosition::First
        } else {
            GroupRowPosition::Only
        })
        .motion(policy);
        if interactive {
            let weak = cx.weak_entity();
            toggle_row = toggle_row.on_toggle(move |_, cx| {
                let _ = weak.update(cx, Self::toggle_cloud_sync_auto_sync);
            });
        }

        let mut group = SettingsGroup::new(ct).motion(policy).child(toggle_row);

        if auto_on {
            let mut chips = div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap(ui_rem(6.0));
            for (idx, preset_secs) in OOBE_AUTO_SYNC_INTERVAL_PRESETS.into_iter().enumerate() {
                let label = Self::format_oobe_debounce_interval(preset_secs, i18n);
                let mut chip = Chip::new(
                    SharedString::from(format!("oobe-cloud-sync-interval-{idx}")),
                    label,
                    ct,
                )
                .active(debounce_secs == preset_secs)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(policy);
                if interactive {
                    let weak = cx.weak_entity();
                    chip = chip.on_click(move |_, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.set_cloud_sync_debounce_secs(preset_secs, cx);
                        });
                    });
                }
                chips = chips.child(chip);
            }
            group = group.child(
                SettingRow::new(
                    "oobe-cloud-sync-interval-row",
                    i18n.msg_shared(OobeKey::CloudSyncIntervalLabel),
                    ct,
                )
                .stacked(true)
                .control(chips)
                .motion(policy),
            );
        }

        div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .when_some(self.probe_layer("s3-cloud-sync-card"), ParentElement::child)
            .child(
                SectionHeader::new(i18n.msg_shared(OobeKey::CloudSyncSectionTitle), ct)
                    .icon(IconName::CloudSync),
            )
            .child(group)
            .into_any_element()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "OOBE plugin row threads index, group position, plugin option, interactivity, probe flag, i18n, and context"
    )]
    fn render_plugin_row(
        &self,
        idx: usize,
        position: GroupRowPosition,
        plugin: &OobePluginOption,
        interactive: bool,
        attach_probe: bool,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let enabled = self.state.is_plugin_enabled(&plugin.id);

        // Warning ONLY when an enabled plugin is missing a required dependency
        let missing_deps: Vec<SharedString> = if enabled {
            plugin
                .dependencies
                .iter()
                .filter(|dep_id| !self.state.is_plugin_enabled(dep_id))
                .map(|dep_id| {
                    let dep_name = i18n.msg(dependency_label_msg(dep_id));
                    i18n.fmt_shared(OobeKey::plugins_badge_requires(dep_name.as_str()))
                })
                .collect()
        } else {
            Vec::new()
        };

        let meta_entry = plugins_meta::plugin_meta(&plugin.id);
        let plugin_name = meta_entry
            .filter(|entry| entry.oobe_name_key == plugin.name_key)
            .map_or_else(
                || i18n.tr_dyn(&plugin.name_key),
                |entry| SharedString::new_static(entry.name(i18n.locale())),
            );
        let plugin_desc = meta_entry
            .filter(|entry| entry.oobe_desc_key == plugin.desc_key)
            .map_or_else(
                || i18n.tr_dyn(&plugin.desc_key),
                |entry| SharedString::new_static(entry.desc(i18n.locale())),
            );

        let mut title_line = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .child(plugin_name),
            );

        for warn in missing_deps {
            title_line = title_line.child(Badge::new(warn, ct).tone(Tone::Warning));
        }

        let toggle = Switch::new(("oobe-plugin-sw", idx), enabled, ct)
            .size(ControlSize::Sm)
            .passive()
            .motion(policy);

        let inner_r = GroupRowPosition::inner_radius_for_scale(ct.radius_md, ct.ui_scale, 1.0);
        let mut row = position
            .apply_corners(
                div()
                    .id(ElementId::from(("oobe-plugin-card", idx)))
                    .relative()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .px(ui_rem(12.0))
                    .py(ui_rem(9.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(14.0)),
                inner_r,
            )
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(10.0))
                    .child(render_icon(
                        plugin.icon(),
                        ICON_SM,
                        if enabled {
                            theme.accent
                        } else {
                            theme.text_muted
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .flex_col()
                            .gap(ui_rem(2.0))
                            .child(title_line)
                            .child(
                                div()
                                    .w_full()
                                    .min_w(ui_rem(0.0))
                                    .text_size(ui_rem(11.0))
                                    .text_color(theme.text_muted)
                                    .child(plugin_desc),
                            ),
                    ),
            )
            .child(div().flex_shrink_0().child(toggle));

        if attach_probe && let Some(probe) = self.probe_layer("s3-plugin-row-0") {
            row = row.child(probe);
        }

        if interactive {
            let plugin_id = plugin.id.clone();
            let weak = cx.weak_entity();
            row = row
                .cursor_pointer()
                .hover(|s| s.bg(ct.control_hover))
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.toggle_plugin(&plugin_id, cx));
                });
        }

        row.into_any_element()
    }
}
