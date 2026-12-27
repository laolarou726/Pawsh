use crate::oobe::i18n::OobeKey;
use crate::oobe::state::{
    OOBE_ACCENT_SWATCHES, OOBE_BG_PRESETS, OOBE_CURSOR_PRESETS, OOBE_MOTION_PRESETS,
    OobeAppearanceMode, OobeStep, OobeThemeOption, oobe_motion_preset_label_msg,
};
use gpui_kit::{
    AnyElement, App, Context, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, div, rgba,
};
use pawsh_core::{CursorBlinkStyle, I18nSnapshot, RgbColor, ThemeTone};
use pawsh_ui::components::{
    CardRow, ControlSize, SegmentedControl, SegmentedItem, SegmentedPillStyle, SettingRow,
    SettingsGroup, SwatchPill,
};
use pawsh_ui::icons::{IconName, render_icon};
use pawsh_ui::motion::{
    MotionExt, MotionPreset, SmoothScrollExt, TransitionPreset, lerp_f32, lerp_hsla,
    with_hover_motion,
};
use pawsh_ui::theme_runtime::rgb_to_hsla;
use pawsh_ui::{I18nUiExt, ViewportScaleMetrics, WhenExt, ui_rem};

use super::preview::{MiniTerminalColors, render_mini_terminal_box};
use super::{OobeWindowView, StepRenderCtx};

impl OobeWindowView {
    pub(super) fn render_step_theme_and_colors(
        &self,
        ctx: StepRenderCtx,
        preview_colors: MiniTerminalColors,
        i18n: &I18nSnapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let preview_tone = self.state.preview_tone();

        let vp_metrics = ViewportScaleMetrics::from_window(window);
        let design_w = vp_metrics.design_width();
        let is_narrow = design_w < 790.0;
        let outer_px = if is_narrow { 20.0 } else { 24.0 };
        let col_gap = if is_narrow { 16.0 } else { 22.0 };
        let preview_w = (if is_narrow { 264.0_f32 } else { 324.0_f32 })
            .min(((design_w - outer_px * 2.0 - col_gap) * 0.44).max(180.0));

        // 1. Compact Appearance Mode segmented control
        let mode_items: Vec<SegmentedItem> = OobeAppearanceMode::ALL
            .into_iter()
            .map(|mode| SegmentedItem::new(i18n.msg_shared(mode.label_msg())))
            .collect();
        let active_mode_idx = OobeAppearanceMode::ALL
            .iter()
            .position(|&m| m == self.state.appearance_mode)
            .unwrap_or(0);
        let mut mode_ctrl =
            SegmentedControl::new("oobe-appearance-mode", mode_items, active_mode_idx, ct)
                .compact()
                .pill_style(SegmentedPillStyle::Elevated)
                .size(ControlSize::Sm)
                .motion(policy);
        if ctx.interactive {
            let weak = cx.weak_entity();
            mode_ctrl = mode_ctrl.on_change(move |idx, _, cx| {
                if let Some(&mode) = OobeAppearanceMode::ALL.get(idx) {
                    let _ = weak.update(cx, |this, cx| this.set_appearance_mode(mode, cx));
                }
            });
        }

        let mode_row = div()
            .relative()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(ui_rem(8.0))
            .when_some(self.probe_layer("s2-mode-ctrl"), ParentElement::child)
            .child(mode_ctrl);

        // 2. Quiet inline Follow-System pair switcher (no heavy card wrapper)
        let follow_p = self.follow_pair_presence.clamped_value();
        let follow_pair_strip = if self.follow_pair_presence.is_visible() {
            let dark_name = self
                .state
                .find_theme(&self.state.dark_theme_id)
                .map_or_else(|| self.state.dark_theme_id.clone(), |t| t.name.clone());
            let light_name = self
                .state
                .find_theme(&self.state.light_theme_id)
                .map_or_else(|| self.state.light_theme_id.clone(), |t| t.name.clone());
            let previewing_dark = preview_tone == ThemeTone::Dark;
            let strip_interactive = ctx.interactive && self.follow_pair_presence.target_open();

            let pair_row = div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(6.0))
                .child(self.render_pair_preview_pill(
                    "oobe-preview-dark-pair",
                    format!("{}: {}", i18n.msg(OobeKey::ThemePairDarkLabel), dark_name),
                    previewing_dark,
                    ThemeTone::Dark,
                    strip_interactive,
                    cx,
                ))
                .child(self.render_pair_preview_pill(
                    "oobe-preview-light-pair",
                    format!("{}: {}", i18n.msg(OobeKey::ThemePairLightLabel), light_name),
                    !previewing_dark,
                    ThemeTone::Light,
                    strip_interactive,
                    cx,
                ));

            let mut container = div().w_full().overflow_hidden().opacity(follow_p);
            if follow_p < 0.999 {
                container = container.max_h(ui_rem(lerp_f32(0.0, 44.0, follow_p)));
            }
            Some(container.child(pair_row).into_any_element())
        } else {
            None
        };

        // 3. Clean 2-column theme gallery (crisp thumbnails, no noisy per-card badges)
        let visible_themes: Vec<&OobeThemeOption> = self
            .state
            .themes
            .iter()
            .filter(|opt| match self.state.appearance_mode {
                OobeAppearanceMode::FollowSystem => true,
                OobeAppearanceMode::Dark => opt.tone == ThemeTone::Dark,
                OobeAppearanceMode::Light => opt.tone == ThemeTone::Light,
            })
            .collect();

        let mut grid = div().w_full().flex().flex_col().gap(ui_rem(8.0));
        for (row_idx, chunk) in visible_themes.chunks(2).enumerate() {
            let mut row = CardRow::new().gap(8.0);
            for (col_idx, opt) in chunk.iter().enumerate() {
                row = row.child(self.render_theme_card(
                    row_idx * 2 + col_idx,
                    opt,
                    ctx.interactive,
                    cx,
                ));
            }
            if chunk.len() == 1 {
                row = row.child(div().w_full());
            }
            grid = grid.child(row);
        }

        // 4. Collapsible "Customize colors & motion" disclosure
        let cust_header = self.render_disclosure_header(
            "oobe-customize-appearance",
            i18n.msg_shared(OobeKey::ThemeCustomizeSection),
            self.customize_appearance_open,
            ctx.interactive,
            Self::toggle_customize_appearance,
            cx,
        );
        let mut cust_block = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(8.0))
            .pt(ui_rem(4.0))
            .border_t_1()
            .border_color(theme.divider_hairline)
            .when_some(
                self.probe_layer("s2-customize-toggle"),
                ParentElement::child,
            )
            .child(cust_header);
        if self.customize_appearance_open {
            cust_block = cust_block.child(
                div()
                    .w_full()
                    .child(self.render_color_customization_group(ctx.interactive, i18n, cx))
                    .motion_enter("oobe-cust-enter", &policy, TransitionPreset::Fade),
            );
        }

        let mut left_content = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(12.0))
            .child(self.render_step_heading(OobeStep::ThemeAndColors, i18n))
            .child(mode_row);
        if let Some(strip) = follow_pair_strip {
            left_content = left_content.child(strip);
        }
        left_content = left_content.child(grid).child(cust_block);

        let left_scroll_key = (ctx.epoch << 3)
            | (OobeStep::ThemeAndColors.index() as u64)
            | (u64::from(!ctx.interactive) << 7);
        let left_col = if ctx.interactive {
            div()
                .id(ElementId::from(("oobe-s2-left-scroll", left_scroll_key)))
                .relative()
                .flex_1()
                .min_w(ui_rem(0.0))
                .h_full()
                .overflow_y_scroll()
                .pr(ui_rem(4.0))
                .pb(ui_rem(18.0))
                .when_some(self.probe_layer("s2-left"), ParentElement::child)
                .child(left_content)
                .smooth_scroll()
                .into_any_element()
        } else {
            div()
                .relative()
                .flex_1()
                .min_w(ui_rem(0.0))
                .h_full()
                .overflow_hidden()
                .pr(ui_rem(4.0))
                .when_some(self.probe_layer("s2-left"), ParentElement::child)
                .child(left_content)
                .into_any_element()
        };

        // 5. Sticky always-visible mini Pawsh terminal preview on the right
        let preview_col = div()
            .relative()
            .w(ui_rem(preview_w))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(ui_rem(8.0))
            .when_some(self.probe_layer("s2-preview"), ParentElement::child)
            .child(
                div()
                    .text_size(ui_rem(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .child(i18n.msg_shared(OobeKey::ThemeTerminalPreviewTitle)),
            )
            .child(self.render_live_terminal_preview(preview_colors, i18n, window, cx));

        div()
            .w_full()
            .max_w(ui_rem(840.0))
            .mx_auto()
            .h_full()
            .min_h_0()
            .px(ui_rem(outer_px))
            .pt(ui_rem(18.0))
            .flex()
            .flex_row()
            .items_start()
            .gap(ui_rem(col_gap))
            .child(left_col)
            .child(preview_col)
            .into_any_element()
    }

    fn render_pair_preview_pill(
        &self,
        id: &'static str,
        label: String,
        active: bool,
        tone: ThemeTone,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let bg = if active {
            theme.accent_subtle_bg
        } else {
            rgba(0x00000000).into()
        };
        let border = if active {
            theme
                .accent
                .alpha(if ct.high_contrast { 1.0 } else { 0.42 })
        } else {
            theme.subtle_border
        };
        let fg = if active { theme.text } else { theme.text_muted };
        let hover_bg = ct.control_hover;
        let pressed_bg = ct.control_active;
        let hover_fg = ct.text;

        let mut el = div()
            .id(id)
            .max_w(ui_rem(220.0))
            .px(ui_rem(9.0))
            .py(ui_rem(4.0))
            .rounded(ui_rem(6.0))
            .bg(bg)
            .border_1()
            .border_color(border)
            .text_size(ui_rem(11.0))
            .font_weight(if active {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_color(fg)
            .whitespace_nowrap()
            .truncate()
            .child(label);

        if interactive {
            let weak = cx.weak_entity();
            el = el
                .cursor_pointer()
                .when(!active, |d| {
                    d.hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                        .active(move |s| s.bg(pressed_bg).text_color(hover_fg))
                })
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.set_follow_preview_tone(tone, cx));
                });
        }
        el.into_any_element()
    }

    fn render_theme_card(
        &self,
        card_idx: usize,
        opt: &OobeThemeOption,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let policy = self.motion;
        let is_dark_pair = opt.tone == ThemeTone::Dark && self.state.dark_theme_id == opt.id;
        let is_light_pair = opt.tone == ThemeTone::Light && self.state.light_theme_id == opt.id;
        let is_previewed = self.state.preview_theme_id() == opt.id;
        let is_selected = match self.state.appearance_mode {
            OobeAppearanceMode::FollowSystem => is_dark_pair || is_light_pair,
            OobeAppearanceMode::Dark => is_dark_pair,
            OobeAppearanceMode::Light => is_light_pair,
        };

        let c = &opt.palette.colors;
        let a = &opt.palette.ansi;
        let dot_colors = [c.accent, a.red, a.green, a.yellow, a.cyan];
        let dot_ring = if opt.palette.is_light {
            rgb_to_hsla(RgbColor::new(15, 23, 42), 0.12)
        } else {
            rgb_to_hsla(RgbColor::WHITE, 0.14)
        };

        let mut dots = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(4.0))
            .flex_shrink_0();
        for rgb in dot_colors {
            dots = dots.child(
                div()
                    .w(ui_rem(8.0))
                    .h(ui_rem(8.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(rgb_to_hsla(rgb, 1.0))
                    .border_1()
                    .border_color(dot_ring),
            );
        }

        // Crisp miniature color thumbnail
        let thumbnail = div()
            .w_full()
            .h(ui_rem(30.0))
            .rounded(ui_rem(6.0))
            .overflow_hidden()
            .border_1()
            .border_color(rgb_to_hsla(c.border, 0.7))
            .bg(rgb_to_hsla(c.term_bg, 1.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .h(ui_rem(8.0))
                    .bg(rgb_to_hsla(c.surface, 0.9))
                    .border_b_1()
                    .border_color(rgb_to_hsla(c.border, 0.45))
                    .px(ui_rem(6.0))
                    .flex()
                    .items_center()
                    .gap(ui_rem(3.0))
                    .child(
                        div()
                            .w(ui_rem(3.5))
                            .h(ui_rem(3.5))
                            .rounded_full()
                            .bg(rgb_to_hsla(a.red, 0.75)),
                    )
                    .child(
                        div()
                            .w(ui_rem(3.5))
                            .h(ui_rem(3.5))
                            .rounded_full()
                            .bg(rgb_to_hsla(a.yellow, 0.75)),
                    )
                    .child(
                        div()
                            .w(ui_rem(3.5))
                            .h(ui_rem(3.5))
                            .rounded_full()
                            .bg(rgb_to_hsla(a.green, 0.75)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .px(ui_rem(7.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(6.0))
                    .child(dots)
                    .child(
                        div()
                            .w(ui_rem(14.0))
                            .h(ui_rem(3.5))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(rgb_to_hsla(c.accent, 0.95)),
                    ),
            );

        let rest_bg = theme.components.control_bg;
        let hover_bg = theme.components.control_hover;
        let border_color = if is_previewed {
            theme.accent.alpha(0.68)
        } else if is_selected {
            theme.accent.alpha(0.35)
        } else {
            theme.subtle_border
        };
        let text_color = theme.text;
        let accent_color = theme.accent;
        let name = opt.name.clone();
        let target_id = opt.id.clone();
        let probe = if card_idx == 0 {
            self.probe_layer("s2-theme-0")
        } else {
            None
        };
        let weak = cx.weak_entity();

        with_hover_motion(
            ElementId::from(("oobe-theme-hover", card_idx)),
            interactive,
            &policy,
            move |hover_t| {
                let bg = lerp_hsla(rest_bg, hover_bg, hover_t);
                let mut el = div()
                    .id(ElementId::from(("oobe-theme-card", card_idx)))
                    .relative()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .p(ui_rem(8.0))
                    .rounded(ui_rem(9.0))
                    .bg(bg)
                    .border_1()
                    .border_color(border_color)
                    .flex()
                    .flex_col()
                    .gap(ui_rem(6.0))
                    .child(thumbnail)
                    .child(
                        div()
                            .w_full()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(ui_rem(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(ui_rem(0.0))
                                    .text_size(ui_rem(11.5))
                                    .font_weight(if is_selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(text_color)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(name.clone()),
                            )
                            .when(is_selected, |d| {
                                d.child(render_icon(
                                    IconName::Check,
                                    12.0,
                                    if is_previewed {
                                        accent_color
                                    } else {
                                        accent_color.alpha(0.65)
                                    },
                                ))
                            }),
                    );
                if let Some(p) = probe {
                    el = el.child(p);
                }
                if interactive {
                    let target_id = target_id.clone();
                    let weak = weak.clone();
                    el = el.cursor_pointer().on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.select_theme(&target_id, cx));
                    });
                }
                el
            },
        )
        .into_any_element()
    }

    fn render_color_customization_group(
        &self,
        interactive: bool,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;

        // Accent color swatches
        let mut accent_row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(5.0));
        if let Some(sys_rgb) = self.state.system_accent {
            let active = self.state.use_system_accent;
            let label = format!(
                "{} · {}",
                i18n.msg(OobeKey::ThemeAccentSystem),
                sys_rgb.to_hex()
            );
            let mut pill =
                SwatchPill::new("oobe-accent-system", rgb_to_hsla(sys_rgb, 1.0), active, ct)
                    .label(label)
                    .check_icon(IconName::Check)
                    .motion(policy);
            if interactive {
                let weak = cx.weak_entity();
                pill = pill.on_click(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| this.set_use_system_accent(true, cx));
                });
            }
            accent_row = accent_row.child(pill);
        } else if self.state.use_system_accent {
            let fallback_rgb = self.state.active_base_palette().colors.accent;
            let mut pill = SwatchPill::new(
                "oobe-accent-system",
                rgb_to_hsla(fallback_rgb, 1.0),
                true,
                ct,
            )
            .label(i18n.msg_shared(OobeKey::ThemeAccentSystem))
            .check_icon(IconName::Check)
            .motion(policy);
            if interactive {
                let weak = cx.weak_entity();
                pill = pill.on_click(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| this.set_use_system_accent(true, cx));
                });
            }
            accent_row = accent_row.child(pill);
        }
        for swatch in OOBE_ACCENT_SWATCHES {
            let active =
                !self.state.use_system_accent && self.state.accent_override == swatch.color;
            let dot_rgb = swatch
                .color
                .unwrap_or_else(|| self.state.active_base_palette().colors.accent);
            let mut pill = SwatchPill::new(
                SharedString::from(format!("oobe-accent-{}", swatch.slug)),
                rgb_to_hsla(dot_rgb, 1.0),
                active,
                ct,
            )
            .label(i18n.tr(swatch.label_key))
            .check_icon(IconName::Check)
            .motion(policy);
            if interactive {
                let weak = cx.weak_entity();
                let color = swatch.color;
                pill = pill.on_click(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| this.set_accent_override(color, cx));
                });
            }
            accent_row = accent_row.child(pill);
        }

        // Terminal Background presets
        let mut bg_row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(5.0));
        for swatch in OOBE_BG_PRESETS {
            let active = self.state.bg_override == swatch.color;
            let dot_rgb = swatch
                .color
                .unwrap_or_else(|| self.state.active_base_palette().colors.term_bg);
            let mut pill = SwatchPill::new(
                SharedString::from(format!("oobe-bg-{}", swatch.slug)),
                rgb_to_hsla(dot_rgb, 1.0),
                active,
                ct,
            )
            .label(i18n.tr(swatch.label_key))
            .check_icon(IconName::Check)
            .motion(policy);
            if interactive {
                let weak = cx.weak_entity();
                let color = swatch.color;
                pill = pill.on_click(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| this.set_bg_override(color, cx));
                });
            }
            bg_row = bg_row.child(pill);
        }

        // Cursor tint presets
        let effective_accent = self.state.preview_palette().colors.accent;
        let mut cursor_row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(5.0));
        for swatch in OOBE_CURSOR_PRESETS {
            let active = self.state.cursor_color_override == swatch.color;
            let dot_rgb = swatch
                .color
                .unwrap_or_else(|| self.state.active_base_palette().colors.cursor);
            let mut pill = SwatchPill::new(
                SharedString::from(format!("oobe-cursor-{}", swatch.slug)),
                rgb_to_hsla(dot_rgb, 1.0),
                active,
                ct,
            )
            .label(i18n.tr(swatch.label_key))
            .check_icon(IconName::Check)
            .motion(policy);
            if interactive {
                let weak = cx.weak_entity();
                let color = swatch.color;
                pill = pill.on_click(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| this.set_cursor_override(color, cx));
                });
            }
            cursor_row = cursor_row.child(pill);
        }
        let match_accent_active = self.state.cursor_color_override == Some(effective_accent)
            && !OOBE_CURSOR_PRESETS
                .iter()
                .any(|s| s.color == Some(effective_accent));
        let mut match_pill = SwatchPill::new(
            "oobe-cursor-match-accent",
            rgb_to_hsla(effective_accent, 1.0),
            match_accent_active,
            ct,
        )
        .label(i18n.msg_shared(OobeKey::ThemeCursorAccent))
        .check_icon(IconName::Check)
        .motion(policy);
        if interactive {
            let weak = cx.weak_entity();
            match_pill = match_pill.on_click(move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let accent = this.state.preview_palette().colors.accent;
                    this.set_cursor_override(Some(accent), cx);
                });
            });
        }
        cursor_row = cursor_row.child(match_pill);

        // Cursor blink style segmented control (compact inside stacked row for narrow safety)
        let blink_items: Vec<SegmentedItem> = CursorBlinkStyle::ALL
            .into_iter()
            .map(|style| {
                let key = match style {
                    CursorBlinkStyle::Solid => OobeKey::ThemeBlinkSolid,
                    CursorBlinkStyle::StepBlink => OobeKey::ThemeBlinkStepBlink,
                    CursorBlinkStyle::SmoothFade => OobeKey::ThemeBlinkSmoothFade,
                    CursorBlinkStyle::Pulse => OobeKey::ThemeBlinkPulse,
                };
                SegmentedItem::new(i18n.msg_shared(key))
            })
            .collect();
        let active_blink_idx = CursorBlinkStyle::ALL
            .iter()
            .position(|&s| s == self.state.cursor_blink_style)
            .unwrap_or(1);
        let mut blink_ctrl =
            SegmentedControl::new("oobe-blink-segmented", blink_items, active_blink_idx, ct)
                .compact()
                .pill_style(SegmentedPillStyle::Elevated)
                .size(ControlSize::Sm)
                .motion(policy);
        if interactive {
            let weak = cx.weak_entity();
            blink_ctrl = blink_ctrl.on_change(move |idx, _, cx| {
                if let Some(&style) = CursorBlinkStyle::ALL.get(idx) {
                    let _ = weak.update(cx, |this, cx| this.set_cursor_blink_style(style, cx));
                }
            });
        }

        let mut group = SettingsGroup::new(ct)
            .motion(policy)
            .child(
                SettingRow::new(
                    "oobe-cust-accent",
                    i18n.msg_shared(OobeKey::ThemeAccentLabel),
                    ct,
                )
                .stacked(true)
                .control(accent_row)
                .motion(policy),
            )
            .child(
                SettingRow::new("oobe-cust-bg", i18n.msg_shared(OobeKey::ThemeBgLabel), ct)
                    .stacked(true)
                    .control(bg_row)
                    .motion(policy),
            )
            .child(
                SettingRow::new(
                    "oobe-cust-cursor",
                    i18n.msg_shared(OobeKey::ThemeCursorLabel),
                    ct,
                )
                .stacked(true)
                .control(cursor_row)
                .motion(policy),
            )
            .child(
                SettingRow::new(
                    "oobe-cust-blink",
                    i18n.msg_shared(OobeKey::ThemeBlinkLabel),
                    ct,
                )
                .stacked(true)
                .control(
                    div()
                        .relative()
                        .w_full()
                        .flex()
                        .when_some(self.probe_layer("s2-blink-ctrl"), ParentElement::child)
                        .child(blink_ctrl),
                )
                .motion(policy),
            );

        // Motion & Performance preset (clean text-only options)
        if self.state.motion_plugin_enabled {
            let eff_preset = self.state.effective_motion_preset();
            let motion_items: Vec<SegmentedItem> = OOBE_MOTION_PRESETS
                .into_iter()
                .map(|p| SegmentedItem::new(i18n.msg_shared(oobe_motion_preset_label_msg(p))))
                .collect();
            let active_motion_idx = match eff_preset {
                MotionPreset::Ultra => 0,
                MotionPreset::Balanced => 1,
                MotionPreset::LowEnd | MotionPreset::Minimal => 2,
                MotionPreset::Off => 3,
            };
            let mut motion_ctrl =
                SegmentedControl::new("oobe-motion-segmented", motion_items, active_motion_idx, ct)
                    .compact()
                    .pill_style(SegmentedPillStyle::Elevated)
                    .size(ControlSize::Sm)
                    .motion(policy);
            if interactive {
                let weak = cx.weak_entity();
                motion_ctrl = motion_ctrl.on_change(move |idx, _, cx| {
                    if let Some(&preset) = OOBE_MOTION_PRESETS.get(idx) {
                        let _ = weak.update(cx, |this, cx| this.set_motion_preset(preset, cx));
                    }
                });
            }

            let mut motion_row = SettingRow::new(
                "oobe-cust-motion",
                i18n.msg_shared(OobeKey::MotionSection),
                ct,
            )
            .stacked(true)
            .control(
                div()
                    .relative()
                    .w_full()
                    .flex()
                    .when_some(self.probe_layer("s2-motion-ctrl"), ParentElement::child)
                    .child(motion_ctrl),
            )
            .motion(policy);
            if self.state.is_os_reduced_motion_active() {
                motion_row = motion_row.subtitle(i18n.msg_shared(OobeKey::MotionOsReducedHint));
            }

            group = group.child(motion_row);
        }

        group.into_any_element()
    }

    fn render_live_terminal_preview(
        &self,
        colors: MiniTerminalColors,
        i18n: &I18nSnapshot,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let preview_palette = self.state.preview_palette();
        let eff_blink = self.effective_preview_blink_style();
        let cursor_opacity = eff_blink.opacity_at(
            self.cursor_phase_start.elapsed().as_secs_f32(),
            CursorBlinkStyle::DEFAULT_PERIOD_MS,
            cx.reduce_motion() || self.motion.effective_reduced_motion(),
        );
        render_mini_terminal_box(
            &preview_palette,
            colors,
            eff_blink,
            cursor_opacity,
            i18n,
            window,
        )
    }
}
