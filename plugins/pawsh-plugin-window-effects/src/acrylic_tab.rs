//! `Acrylic` settings tab: segmented backdrop selector (`Acrylic`, `Transparent`, `Opaque`),
//! continuous 6px opacity sliders with circular thumbs, terminal padding controls, and
//! focus glow / unfocused pane dimming switches.

use crate::PLUGIN_ID;
use crate::state::{WindowEffectsConfig, WindowEffectsMessage};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_core::{BackdropMode, I18nSnapshot, SurfaceStyle};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, ResolvedTheme, SliderPickHandler, continuous_fill_slider,
    platform_blur_backend_label, quiet_chip, quiet_icon_button, rgb_to_hsla, section_divider,
    section_header, segmented_option, toggle_row,
};
use std::rc::Rc;

fn dispatch_msg(
    sink: &HostActionSink,
    msg: WindowEffectsMessage,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
    }
}

/// Renders the `Acrylic` Preferences tab contributed by `pawsh.window_effects`.
pub fn render_acrylic_tab(
    config: &WindowEffectsConfig,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let is_opaque = config.backdrop_mode == BackdropMode::Opaque;
    let platform_hint = platform_blur_backend_label();

    // 1. Clean 3-way segmented backdrop control inside one recessed track
    let mode_segmented = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .flex()
        .items_center()
        .gap(px(2.0))
        .child(segmented_option(
            "backdrop-mode-acrylic",
            i18n.t("window_effects.mode.acrylic").into_owned(),
            None,
            config.backdrop_mode == BackdropMode::Acrylic,
            theme,
            dispatch_msg(
                sink,
                WindowEffectsMessage::SetBackdropMode(BackdropMode::Acrylic),
            ),
        ))
        .child(segmented_option(
            "backdrop-mode-transparent",
            i18n.t("window_effects.mode.transparent").into_owned(),
            None,
            config.backdrop_mode == BackdropMode::Transparent,
            theme,
            dispatch_msg(
                sink,
                WindowEffectsMessage::SetBackdropMode(BackdropMode::Transparent),
            ),
        ))
        .child(segmented_option(
            "backdrop-mode-opaque",
            i18n.t("window_effects.mode.opaque").into_owned(),
            None,
            config.backdrop_mode == BackdropMode::Opaque,
            theme,
            dispatch_msg(
                sink,
                WindowEffectsMessage::SetBackdropMode(BackdropMode::Opaque),
            ),
        ));

    // 2. Window opacity slider (0.45..=1.00)
    let show_low_tip = config
        .to_surface_style()
        .is_low_legibility(theme.palette.is_light);
    let window_opacity_section = render_opacity_control(
        "win-opacity",
        i18n.t("window_effects.section.window_opacity").into_owned(),
        config.window_opacity,
        SurfaceStyle::MIN_WINDOW_OPACITY,
        SurfaceStyle::MAX_OPACITY,
        &[0.60, 0.75, 0.85, 0.95, 1.00],
        Some(theme.palette.default_window_opacity),
        is_opaque,
        theme,
        WindowEffectsMessage::SetWindowOpacity,
        sink,
    );

    // 3. Chrome surface opacity slider (0.40..=1.00)
    let chrome_opacity_section = render_opacity_control(
        "chrome-opacity",
        i18n.t("window_effects.section.chrome_opacity").into_owned(),
        config.chrome_opacity,
        SurfaceStyle::MIN_CHROME_OPACITY,
        SurfaceStyle::MAX_OPACITY,
        &[0.60, 0.75, 0.85, 0.95, 1.00],
        Some(theme.palette.default_chrome_opacity),
        is_opaque,
        theme,
        WindowEffectsMessage::SetChromeOpacity,
        sink,
    );

    // 4. Terminal inner padding (8 / 12 / 16 / 20 / 24 px + SVG steppers)
    let padding_presets: [f32; 5] = [8.0, 12.0, 16.0, 20.0, 24.0];
    let mut padding_chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for pad in padding_presets {
        let is_active = (config.terminal_padding - pad).abs() < 0.5;
        padding_chips = padding_chips.child(quiet_chip(
            format!("term-pad-{}", pad as u32),
            format!("{} px", pad as u32),
            is_active,
            false,
            theme,
            dispatch_msg(sink, WindowEffectsMessage::SetTerminalPadding(pad)),
        ));
    }

    let padding_section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(
                            i18n.t("window_effects.section.terminal_padding")
                                .into_owned(),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(quiet_icon_button(
                            "pad-dec",
                            IconName::Minimize,
                            12.0,
                            22.0,
                            config.terminal_padding <= SurfaceStyle::MIN_TERMINAL_PADDING,
                            theme,
                            dispatch_msg(
                                sink,
                                WindowEffectsMessage::SetTerminalPadding(
                                    (config.terminal_padding - 2.0)
                                        .max(SurfaceStyle::MIN_TERMINAL_PADDING),
                                ),
                            ),
                        ))
                        .child(
                            div()
                                .w(px(42.0))
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .flex()
                                .justify_center()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .child(format!("{:.0} px", config.terminal_padding)),
                        )
                        .child(quiet_icon_button(
                            "pad-inc",
                            IconName::Plus,
                            12.0,
                            22.0,
                            config.terminal_padding >= SurfaceStyle::MAX_TERMINAL_PADDING,
                            theme,
                            dispatch_msg(
                                sink,
                                WindowEffectsMessage::SetTerminalPadding(
                                    (config.terminal_padding + 2.0)
                                        .min(SurfaceStyle::MAX_TERMINAL_PADDING),
                                ),
                            ),
                        )),
                ),
        )
        .child(padding_chips);

    // 5. Borderless surface effect toggles
    let toggles = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(toggle_row(
            "toggle-focus-glow",
            i18n.t("window_effects.toggle.focus_glow.title")
                .into_owned(),
            i18n.t("window_effects.toggle.focus_glow.desc").into_owned(),
            config.focus_glow,
            theme,
            dispatch_msg(sink, WindowEffectsMessage::SetFocusGlow(!config.focus_glow)),
        ))
        .child(toggle_row(
            "toggle-dim-unfocused",
            i18n.t("window_effects.toggle.dim_unfocused.title")
                .into_owned(),
            i18n.t("window_effects.toggle.dim_unfocused.desc")
                .into_owned(),
            config.dim_unfocused_panes,
            theme,
            dispatch_msg(
                sink,
                WindowEffectsMessage::SetDimUnfocusedPanes(!config.dim_unfocused_panes),
            ),
        ));

    let mut container = div().w_full().flex().flex_col().gap(px(14.0)).child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .child(section_header(
                i18n.t("window_effects.section.backdrop").into_owned(),
                Some(platform_hint.into()),
                theme,
            ))
            .child(mode_segmented),
    );

    if is_opaque {
        container = container.child(
            div()
                .w_full()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(i18n.t("window_effects.hint.opaque_disabled").into_owned()),
        );
    }

    container = container
        .child(section_divider(theme))
        .child(window_opacity_section);

    if show_low_tip {
        container = container.child(
            div()
                .w_full()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(rgb_to_hsla(theme.palette.colors.warning, 0.12))
                .text_size(px(10.5))
                .text_color(theme.warning)
                .child(i18n.t("window_effects.hint.low_legibility").into_owned()),
        );
    }

    container
        .child(chrome_opacity_section)
        .child(section_divider(theme))
        .child(padding_section)
        .child(section_divider(theme))
        .child(toggles)
        .into_any_element()
}

/// Sleek continuous 6px opacity slider + SVG steppers + preset chips + theme-default reset.
#[allow(clippy::too_many_arguments)]
pub fn render_opacity_control(
    id_prefix: &'static str,
    title: impl Into<gpui::SharedString>,
    value: f32,
    min_val: f32,
    max_val: f32,
    presets: &[f32],
    theme_default: Option<f32>,
    disabled: bool,
    theme: &ResolvedTheme,
    make_msg: impl Fn(f32) -> WindowEffectsMessage + Copy + 'static,
    sink: &HostActionSink,
) -> AnyElement {
    let clamped = value.clamp(min_val, max_val);
    let pct = (clamped * 100.0).round() as u32;
    let normalized = ((clamped - min_val) / (max_val - min_val)).clamp(0.0, 1.0);

    let sink_slider = Rc::clone(sink);
    let on_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
        let v = ((min_val + t * (max_val - min_val)) * 100.0).round() / 100.0;
        sink_slider(
            HostAction::plugin_message(PLUGIN_ID, make_msg(v)),
            window,
            cx,
        );
    });
    let slider = continuous_fill_slider(id_prefix, normalized, disabled, theme, on_pick);

    // Header right: optional theme-default reset button + tabular % readout
    let mut header_right = div().flex_shrink_0().flex().items_center().gap(px(6.0));
    if let Some(def_val) = theme_default
        && !disabled
        && (clamped - def_val).abs() > 0.015
    {
        header_right = header_right.child(quiet_icon_button(
            format!("{id_prefix}-reset-default"),
            IconName::RotateCcw,
            ICON_SM,
            20.0,
            false,
            theme,
            dispatch_msg(sink, make_msg(def_val)),
        ));
    }
    header_right = header_right.child(
        div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if disabled {
                theme.text_muted
            } else {
                theme.text
            })
            .child(format!("{pct}%")),
    );

    // Quiet preset stops
    let mut chip_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(5.0));
    for &p in presets {
        let p_pct = (p * 100.0).round() as u32;
        let active = !disabled && (clamped - p).abs() < 0.015;
        chip_row = chip_row.child(quiet_chip(
            format!("{id_prefix}-preset-{p_pct}"),
            format!("{p_pct}%"),
            active,
            disabled,
            theme,
            dispatch_msg(sink, make_msg(p)),
        ));
    }

    let dec_val = (((clamped - 0.01).max(min_val)) * 100.0).round() / 100.0;
    let inc_val = (((clamped + 0.01).min(max_val)) * 100.0).round() / 100.0;

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(title.into()),
                )
                .child(header_right),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(quiet_icon_button(
                    format!("{id_prefix}-dec"),
                    IconName::Minimize,
                    12.0,
                    20.0,
                    disabled || clamped <= min_val + 0.001,
                    theme,
                    dispatch_msg(sink, make_msg(dec_val)),
                ))
                .child(slider)
                .child(quiet_icon_button(
                    format!("{id_prefix}-inc"),
                    IconName::Plus,
                    12.0,
                    20.0,
                    disabled || clamped >= max_val - 0.001,
                    theme,
                    dispatch_msg(sink, make_msg(inc_val)),
                )),
        )
        .child(chip_row)
        .into_any_element()
}
