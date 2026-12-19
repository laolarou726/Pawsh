//! `Acrylic` tab: quiet native segmented backdrop selector (`Acrylic`, `Transparent`, `Opaque`),
//! sleek continuous 6px opacity sliders with circular thumbs, terminal padding controls,
//! and borderless appearance switches.

use super::state::{SettingsAction, SettingsCallback};
use super::widgets::{
    continuous_fill_slider, quiet_chip, quiet_icon_button, section_divider, section_header,
    segmented_option, toggle_row,
};
use crate::icons::{ICON_SM, IconName};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_config::{AcrylicSettings, BackdropMode};

/// Renders the refined `Acrylic & Appearance` tab inside the Settings slide-over panel.
pub fn render_acrylic_tab(
    acrylic: &AcrylicSettings,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let is_opaque = acrylic.backdrop_mode == BackdropMode::Opaque;
    let platform_hint = platform_backdrop_label();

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
            "Acrylic",
            None,
            acrylic.backdrop_mode == BackdropMode::Acrylic,
            theme,
            SettingsAction::SetBackdropMode(BackdropMode::Acrylic),
            on_action,
        ))
        .child(segmented_option(
            "backdrop-mode-transparent",
            "Transparent",
            None,
            acrylic.backdrop_mode == BackdropMode::Transparent,
            theme,
            SettingsAction::SetBackdropMode(BackdropMode::Transparent),
            on_action,
        ))
        .child(segmented_option(
            "backdrop-mode-opaque",
            "Opaque",
            None,
            acrylic.backdrop_mode == BackdropMode::Opaque,
            theme,
            SettingsAction::SetBackdropMode(BackdropMode::Opaque),
            on_action,
        ));

    // 2. Window opacity slider (0.45..=1.00)
    let low_threshold = if theme.theme.is_light { 0.70 } else { 0.58 };
    let show_low_tip = !is_opaque && acrylic.window_opacity < low_threshold;
    let window_opacity_section = render_opacity_control(
        "win-opacity",
        "WINDOW OPACITY",
        acrylic.window_opacity,
        AcrylicSettings::MIN_WINDOW_OPACITY,
        AcrylicSettings::MAX_OPACITY,
        &[0.60, 0.75, 0.85, 0.95, 1.00],
        Some(theme.theme.default_window_opacity),
        is_opaque,
        theme,
        SettingsAction::SetWindowOpacity,
        on_action,
    );

    // 3. Chrome surface opacity slider (0.40..=1.00)
    let chrome_opacity_section = render_opacity_control(
        "chrome-opacity",
        "CHROME OPACITY",
        acrylic.chrome_opacity,
        AcrylicSettings::MIN_CHROME_OPACITY,
        AcrylicSettings::MAX_OPACITY,
        &[0.60, 0.75, 0.85, 0.95, 1.00],
        Some(theme.theme.default_chrome_opacity),
        is_opaque,
        theme,
        SettingsAction::SetChromeOpacity,
        on_action,
    );

    // 4. Terminal inner padding (8 / 12 / 16 / 20 / 24 px + SVG steppers)
    let padding_presets: [f32; 5] = [8.0, 12.0, 16.0, 20.0, 24.0];
    let mut padding_chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for pad in padding_presets {
        let is_active = (acrylic.terminal_padding - pad).abs() < 0.5;
        padding_chips = padding_chips.child(quiet_chip(
            format!("term-pad-{}", pad as u32),
            format!("{} px", pad as u32),
            is_active,
            false,
            theme,
            SettingsAction::SetTerminalPadding(pad),
            on_action,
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
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child("TERMINAL PADDING"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(quiet_icon_button(
                            "pad-dec",
                            IconName::Minimize,
                            12.0,
                            22.0,
                            acrylic.terminal_padding <= 0.0,
                            theme,
                            SettingsAction::SetTerminalPadding(
                                (acrylic.terminal_padding - 2.0).max(0.0),
                            ),
                            on_action,
                        ))
                        .child(
                            div()
                                .w(px(38.0))
                                .flex()
                                .justify_center()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .child(format!("{:.0} px", acrylic.terminal_padding)),
                        )
                        .child(quiet_icon_button(
                            "pad-inc",
                            IconName::Plus,
                            12.0,
                            22.0,
                            acrylic.terminal_padding >= 32.0,
                            theme,
                            SettingsAction::SetTerminalPadding(
                                (acrylic.terminal_padding + 2.0).min(32.0),
                            ),
                            on_action,
                        )),
                ),
        )
        .child(padding_chips);

    // 5. Borderless preference toggles
    let toggles = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(toggle_row(
            "toggle-focus-glow",
            "Focus Glow",
            "Subtle accent edge on the active split pane",
            acrylic.focus_glow,
            theme,
            SettingsAction::SetFocusGlow(!acrylic.focus_glow),
            on_action,
        ))
        .child(toggle_row(
            "toggle-dim-unfocused",
            "Dim Unfocused Panes",
            "Gentle veil over inactive panes in split view",
            acrylic.dim_unfocused_panes,
            theme,
            SettingsAction::SetDimUnfocusedPanes(!acrylic.dim_unfocused_panes),
            on_action,
        ))
        .child(toggle_row(
            "toggle-status-bar",
            "Show Status Bar",
            "Display compact bottom bar with session & blur controls",
            acrylic.show_status_bar,
            theme,
            SettingsAction::SetShowStatusBar(!acrylic.show_status_bar),
            on_action,
        ));

    let mut container = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(7.0))
                .child(section_header(
                    "BACKDROP",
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
                .child("Opacity controls apply in Acrylic or Transparent mode."),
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
                .bg(rgb_to_hsla(theme.theme.colors.warning, 0.12))
                .text_size(px(10.5))
                .text_color(theme.warning)
                .child("Low opacity may reduce legibility over bright wallpapers."),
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

/// Sleek continuous 6px opacity slider + SVG steppers + quiet preset chips + theme-default reset.
#[allow(clippy::too_many_arguments)]
pub fn render_opacity_control(
    id_prefix: &'static str,
    title: &'static str,
    value: f32,
    min_val: f32,
    max_val: f32,
    presets: &[f32],
    theme_default: Option<f32>,
    disabled: bool,
    theme: &ResolvedTheme,
    make_action: impl Fn(f32) -> SettingsAction + Copy + 'static,
    on_action: &SettingsCallback,
) -> AnyElement {
    let clamped = value.clamp(min_val, max_val);
    let pct = (clamped * 100.0).round() as u32;
    let normalized = ((clamped - min_val) / (max_val - min_val)).clamp(0.0, 1.0);

    let slider = continuous_fill_slider(
        id_prefix,
        normalized,
        disabled,
        theme,
        move |t| {
            let v = ((min_val + t * (max_val - min_val)) * 100.0).round() / 100.0;
            make_action(v)
        },
        on_action,
    );

    // Header right: optional theme-default reset button + tabular % readout
    let mut header_right = div().flex().items_center().gap(px(6.0));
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
            make_action(def_val),
            on_action,
        ));
    }
    header_right = header_right.child(
        div()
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
    let mut chip_row = div().w_full().flex().items_center().gap(px(5.0));
    for &p in presets {
        let p_pct = (p * 100.0).round() as u32;
        let active = !disabled && (clamped - p).abs() < 0.015;
        chip_row = chip_row.child(quiet_chip(
            format!("{id_prefix}-preset-{p_pct}"),
            format!("{p_pct}%"),
            active,
            disabled,
            theme,
            make_action(p),
            on_action,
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
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child(title),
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
                    make_action(dec_val),
                    on_action,
                ))
                .child(slider)
                .child(quiet_icon_button(
                    format!("{id_prefix}-inc"),
                    IconName::Plus,
                    12.0,
                    20.0,
                    disabled || clamped >= max_val - 0.001,
                    theme,
                    make_action(inc_val),
                    on_action,
                )),
        )
        .child(chip_row)
        .into_any_element()
}

fn platform_backdrop_label() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "macOS Vibrancy"
    }
    #[cfg(target_os = "windows")]
    {
        "Windows DWM"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "Compositor Blur"
    }
}
