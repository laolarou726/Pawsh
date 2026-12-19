//! `Acrylic` tab: Backdrop mode selector (`Acrylic Blur`, `Transparent`, `Opaque`),
//! interactive Window & Chrome opacity sliders with preset stops, terminal inner padding,
//! focus glow, unfocused pane dimming, and status bar visibility toggles.

use super::state::{SettingsAction, SettingsCallback};
use super::widgets::{
    accent_soft_bg, control_bg, hairline_border, preset_chip, section_header, step_button,
    toggle_row,
};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_config::{AcrylicSettings, BackdropMode};

const OPACITY_BAR_STEPS: usize = 22;

/// Renders the `Acrylic & Appearance` tab inside the Settings slide-over panel.
pub fn render_acrylic_tab(
    acrylic: &AcrylicSettings,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let is_opaque = acrylic.backdrop_mode == BackdropMode::Opaque;
    let platform_hint = platform_backdrop_label();

    // 1. Backdrop mode 3-card selector
    let modes = [
        (BackdropMode::Acrylic, "Acrylic Blur", platform_hint),
        (BackdropMode::Transparent, "Transparent", "Clear alpha glass"),
        (BackdropMode::Opaque, "Opaque", "Solid 100% fill"),
    ];
    let mut mode_row = div().w_full().flex().items_stretch().gap(px(8.0));
    for (mode, title, desc) in modes {
        let active = acrylic.backdrop_mode == mode;
        let cb = on_action.clone();
        let hover_bg = rgb_to_hsla(theme.theme.colors.elevated, 0.96);
        mode_row = mode_row.child(
            div()
                .id(format!("backdrop-mode-{title}"))
                .flex_1()
                .p(px(8.0))
                .rounded(px(8.0))
                .bg(if active {
                    accent_soft_bg(theme)
                } else {
                    control_bg(theme)
                })
                .border_1()
                .border_color(if active {
                    theme.accent
                } else {
                    hairline_border(theme)
                })
                .flex()
                .flex_col()
                .gap(px(2.0))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_, window, cx| {
                    cb(SettingsAction::SetBackdropMode(mode), window, cx);
                })
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if active { theme.accent } else { theme.text })
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(theme.text_muted)
                        .child(desc),
                ),
        );
    }

    // 2. Window opacity slider (0.45..=1.00) + presets + legibility hint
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
        "CHROME SURFACE OPACITY",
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

    // 4. Terminal inner padding selector (8 / 12 / 16 / 20 / 24 px + steppers)
    let padding_presets: [f32; 5] = [8.0, 12.0, 16.0, 20.0, 24.0];
    let mut padding_chips = div().flex().items_center().flex_wrap().gap(px(6.0));
    for pad in padding_presets {
        let is_active = (acrylic.terminal_padding - pad).abs() < 0.5;
        padding_chips = padding_chips.child(preset_chip(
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
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(control_bg(theme))
        .border_1()
        .border_color(hairline_border(theme))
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
                        .child("TERMINAL INNER PADDING"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(step_button(
                            "pad-dec",
                            "−",
                            acrylic.terminal_padding <= 0.0,
                            theme,
                            SettingsAction::SetTerminalPadding(
                                (acrylic.terminal_padding - 2.0).max(0.0),
                            ),
                            on_action,
                        ))
                        .child(
                            div()
                                .w(px(40.0))
                                .flex()
                                .justify_center()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(format!("{:.0} px", acrylic.terminal_padding)),
                        )
                        .child(step_button(
                            "pad-inc",
                            "+",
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

    // 5. Visual effect toggles
    let toggles = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(toggle_row(
            "toggle-focus-glow",
            "Focus Glow",
            "Subtle accent halo on the active split pane & controls",
            acrylic.focus_glow,
            theme,
            SettingsAction::SetFocusGlow(!acrylic.focus_glow),
            on_action,
        ))
        .child(toggle_row(
            "toggle-dim-unfocused",
            "Dim Unfocused Panes",
            "Applies a gentle 10% veil to inactive split panes",
            acrylic.dim_unfocused_panes,
            theme,
            SettingsAction::SetDimUnfocusedPanes(!acrylic.dim_unfocused_panes),
            on_action,
        ))
        .child(toggle_row(
            "toggle-status-bar",
            "Show Status Bar",
            "Display compact 26px bottom bar with theme & blur controls",
            acrylic.show_status_bar,
            theme,
            SettingsAction::SetShowStatusBar(!acrylic.show_status_bar),
            on_action,
        ));

    let mut container = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(section_header("BACKDROP MODE", None, theme))
                .child(mode_row),
        );

    if is_opaque {
        container = container.child(
            div()
                .w_full()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(rgb_to_hsla(theme.theme.colors.border, 0.35))
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child("Opacity sliders apply in Acrylic Blur or Transparent mode."),
        );
    }

    container = container.child(window_opacity_section);

    if show_low_tip {
        container = container.child(
            div()
                .w_full()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(rgb_to_hsla(theme.theme.colors.warning, 0.14))
                .border_1()
                .border_color(rgb_to_hsla(theme.theme.colors.warning, 0.45))
                .text_size(px(10.5))
                .text_color(theme.warning)
                .child("Low opacity may reduce terminal legibility over bright wallpapers."),
        );
    }

    container
        .child(chrome_opacity_section)
        .child(padding_section)
        .child(toggles)
        .into_any_element()
}

/// Interactive bar slider + fine steppers + quick preset stops for opacity values.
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
    let filled_steps = (normalized * (OPACITY_BAR_STEPS - 1) as f32).round() as usize;

    // Interactive segmented fill track
    let mut bar = div()
        .flex_1()
        .h(px(14.0))
        .rounded(px(5.0))
        .overflow_hidden()
        .border_1()
        .border_color(hairline_border(theme))
        .flex();

    for idx in 0..OPACITY_BAR_STEPS {
        let t = idx as f32 / (OPACITY_BAR_STEPS - 1) as f32;
        let stop_val = ((min_val + t * (max_val - min_val)) * 100.0).round() / 100.0;
        let filled = idx <= filled_steps;
        let is_thumb = idx == filled_steps;
        let cb = on_action.clone();

        let fill_color = if disabled {
            rgb_to_hsla(theme.theme.colors.border, if filled { 0.65 } else { 0.25 })
        } else if is_thumb {
            theme.accent
        } else if filled {
            rgb_to_hsla(theme.theme.colors.accent, 0.55)
        } else {
            rgb_to_hsla(theme.theme.colors.surface, 0.75)
        };

        let mut slice = div()
            .id(format!("{id_prefix}-bar-{idx}"))
            .flex_1()
            .h_full()
            .bg(fill_color);

        if !disabled {
            slice = slice.cursor_pointer().on_click(move |_, window, cx| {
                cb(make_action(stop_val), window, cx);
            });
        }
        bar = bar.child(slice);
    }

    // Header row with percentage readout + optional theme default reset
    let mut header_right = div().flex().items_center().gap(px(6.0));
    if let Some(def_val) = theme_default
        && !disabled
        && (clamped - def_val).abs() > 0.015
    {
        let cb_reset = on_action.clone();
        header_right = header_right.child(
            div()
                .id(format!("{id_prefix}-reset-default"))
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(rgb_to_hsla(theme.theme.colors.border, 0.4))
                .text_size(px(9.5))
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(|s| s.opacity(0.85))
                .on_click(move |_, window, cx| {
                    cb_reset(make_action(def_val), window, cx);
                })
                .child(format!("Default {:.0}%", def_val * 100.0)),
        );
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

    // Preset chips row
    let mut chip_row = div().w_full().flex().items_center().gap(px(5.0));
    for &p in presets {
        let p_pct = (p * 100.0).round() as u32;
        let active = !disabled && (clamped - p).abs() < 0.015;
        chip_row = chip_row.child(preset_chip(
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
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(control_bg(theme))
        .border_1()
        .border_color(hairline_border(theme))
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
                        .child(title),
                )
                .child(header_right),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(step_button(
                    format!("{id_prefix}-dec"),
                    "−",
                    disabled || clamped <= min_val + 0.001,
                    theme,
                    make_action(dec_val),
                    on_action,
                ))
                .child(bar)
                .child(step_button(
                    format!("{id_prefix}-inc"),
                    "+",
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
