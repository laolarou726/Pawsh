use crate::oobe::i18n::OobeKey;
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div,
};
use pawsh_core::{I18nSnapshot, Locale};
use pawsh_ui::icons::{IconName, render_icon};
use pawsh_ui::motion::{lerp_hsla, with_hover_motion};
use pawsh_ui::{I18nUiExt, WhenExt, ui_rem};

use super::{OobeWindowView, StepRenderCtx};

impl OobeWindowView {
    pub(super) fn render_step_language(
        &self,
        ctx: StepRenderCtx,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let policy = self.motion;
        let detected = Locale::detect_system();
        let follow_title =
            i18n.fmt_shared(OobeKey::lang_follow_system_badge(detected.native_name()));

        let available = Locale::available();
        let mut options: Vec<(Option<Locale>, &'static str, SharedString)> =
            Vec::with_capacity(available.len() + 1);
        options.push((None, "auto", follow_title));
        for loc in available {
            let slug = match loc {
                Locale::En => "en",
                Locale::ZhCn => "zh",
                other => other.code(),
            };
            options.push((Some(loc), slug, SharedString::new_static(loc.native_name())));
        }

        let mut list = div().w_full().flex().flex_col().gap(ui_rem(8.0));

        for (idx, (choice, slug, title)) in options.into_iter().enumerate() {
            let selected = self.state.locale == choice;
            let rest_bg = if selected {
                theme.accent_subtle_bg
            } else {
                theme.components.control_bg
            };
            let hover_bg = if selected {
                theme.components.accent_subtle_hover()
            } else {
                theme.components.control_hover
            };
            let border_color = if selected {
                theme.accent.alpha(0.55)
            } else {
                theme.subtle_border
            };
            let glyph_fg = if selected {
                theme.accent
            } else {
                theme.text_muted
            };
            let probe_key = match slug {
                "auto" => Some("s1-lang-auto"),
                "en" => Some("s1-lang-en"),
                "zh" => Some("s1-lang-zh"),
                _ => None,
            };
            let probe = probe_key.and_then(|key| self.probe_layer(key));
            let title_color = theme.text;
            let accent_color = theme.accent;
            let weak = cx.weak_entity();

            let row = with_hover_motion(
                SharedString::from(format!("oobe-lang-hover-{slug}")),
                ctx.interactive,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rest_bg, hover_bg, hover_t);
                    let mut el = div()
                        .id(SharedString::from(format!("oobe-lang-card-{slug}")))
                        .relative()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .px(ui_rem(16.0))
                        .py(ui_rem(13.0))
                        .rounded(ui_rem(10.0))
                        .bg(bg)
                        .border_1()
                        .border_color(border_color)
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(ui_rem(14.0))
                        .child(
                            div()
                                .w(ui_rem(28.0))
                                .h(ui_rem(28.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(match choice {
                                    None => render_icon(IconName::Globe, 17.0, glyph_fg)
                                        .into_any_element(),
                                    Some(loc) => {
                                        let badge = loc.badge();
                                        let font_px = if badge.is_ascii() { 12.0 } else { 14.0 };
                                        div()
                                            .text_size(ui_rem(font_px))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(glyph_fg)
                                            .child(badge)
                                            .into_any_element()
                                    }
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .flex()
                                .flex_col()
                                .gap(ui_rem(2.0))
                                .child(
                                    div()
                                        .w_full()
                                        .min_w(ui_rem(0.0))
                                        .text_size(ui_rem(13.5))
                                        .font_weight(if selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(title_color)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(title.clone()),
                                ),
                        )
                        .child(
                            div()
                                .w(ui_rem(18.0))
                                .h(ui_rem(18.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(selected, |d| {
                                    d.child(render_icon(IconName::Check, 15.0, accent_color))
                                }),
                        );
                    if let Some(p) = probe {
                        el = el.child(p);
                    }
                    if ctx.interactive {
                        let weak = weak.clone();
                        el = el.cursor_pointer().on_click(move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| this.set_locale(choice, window, cx));
                        });
                    }
                    el
                },
            );

            list = list.child(self.wrap_stagger(
                ctx.stagger_id("oobe-s1-row", (idx + 1) as u64),
                idx + 1,
                8.0,
                ctx,
                div().w_full().child(row),
            ));
        }

        // Calm centered editorial header (bare emblem, zero glowing box)
        let header = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(ui_rem(10.0))
            .child(render_icon(IconName::Pawsh, 28.0, theme.accent))
            .child(
                div().w_full().flex().flex_col().items_center().child(
                    div()
                        .text_size(ui_rem(22.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(i18n.msg_shared(OobeKey::Step1Title)),
                ),
            );

        div()
            .relative()
            .w_full()
            .pt(ui_rem(24.0))
            .flex()
            .flex_col()
            .gap(ui_rem(28.0))
            .when_some(self.probe_layer("s1-column"), ParentElement::child)
            .child(self.wrap_stagger(ctx.stagger_id("oobe-s1-hero", 0), 0, 6.0, ctx, header))
            .child(list)
            .into_any_element()
    }
}
