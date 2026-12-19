//! `Terminal` tab: Font family quick-picker & custom input, font size stepper,
//! line height stepper, cursor style selector (`Block`, `Beam`, `Underline`),
//! cursor blink, bold-as-bright, and scrollback line presets.

use super::state::{SettingsAction, SettingsCallback, SettingsInputFocus, SettingsUiState};
use super::widgets::{
    accent_soft_bg, action_button, control_bg, hairline_border, preset_chip, section_header,
    step_button, toggle_row,
};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_config::TerminalSettings;
use pawsh_core::CursorShape;

const CURATED_FONTS: [&str; 6] = [
    "JetBrains Mono",
    "SF Mono",
    "Menlo",
    "Fira Code",
    "Cascadia Code",
    "Consolas",
];

/// Renders the `Typography & Terminal` tab inside the Settings slide-over panel.
pub fn render_terminal_tab(
    ui: &SettingsUiState,
    terminal: &TerminalSettings,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    // 1. Font family quick-picker + custom font input
    let mut font_chips = div().w_full().flex().flex_wrap().gap(px(6.0));
    for font in CURATED_FONTS {
        let active = terminal.font_family.eq_ignore_ascii_case(font);
        font_chips = font_chips.child(preset_chip(
            format!("font-pick-{font}"),
            font,
            active,
            false,
            theme,
            SettingsAction::SetFontFamily(font.to_string()),
            on_action,
        ));
    }

    let font_focused = ui.input_focus == SettingsInputFocus::CustomFontFamily;
    let font_display = if font_focused {
        format!("{}|", ui.font_input)
    } else if ui.font_input.is_empty() {
        terminal.font_family.clone()
    } else {
        ui.font_input.clone()
    };
    let cb_font_focus = on_action.clone();
    let custom_font_value = if ui.font_input.trim().is_empty() {
        terminal.font_family.clone()
    } else {
        ui.font_input.trim().to_string()
    };

    let font_section = div()
        .w_full()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(control_bg(theme))
        .border_1()
        .border_color(hairline_border(theme))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_header(
            "FONT FAMILY",
            Some(terminal.font_family.clone().into()),
            theme,
        ))
        .child(font_chips)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .id("custom-font-input")
                        .flex_1()
                        .h(px(28.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .bg(rgb_to_hsla(theme.theme.colors.surface, 0.9))
                        .border_1()
                        .border_color(if font_focused {
                            theme.accent
                        } else {
                            hairline_border(theme)
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_text()
                        .on_click(move |_, window, cx| {
                            let next = if font_focused {
                                SettingsInputFocus::None
                            } else {
                                SettingsInputFocus::CustomFontFamily
                            };
                            cb_font_focus(SettingsAction::SetInputFocus(next), window, cx);
                        })
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme.text)
                                .truncate()
                                .child(font_display),
                        )
                        .child(
                            div()
                                .text_size(px(9.5))
                                .text_color(if font_focused {
                                    theme.accent
                                } else {
                                    theme.text_muted
                                })
                                .child(if font_focused { "Enter ↵" } else { "Custom" }),
                        ),
                )
                .child(action_button(
                    "apply-custom-font",
                    "Apply",
                    false,
                    theme,
                    SettingsAction::SetFontFamily(custom_font_value),
                    on_action,
                )),
        );

    // 2. Font size stepper (10..=24 px quick presets + 9..=32 fine stepper)
    let font_size_presets: [f32; 5] = [11.0, 12.5, 13.5, 15.0, 18.0];
    let mut size_chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for sz in font_size_presets {
        let active = (terminal.font_size - sz).abs() < 0.2;
        size_chips = size_chips.child(preset_chip(
            format!("font-size-{}", (sz * 10.0) as u32),
            format!("{sz:.1} px"),
            active,
            false,
            theme,
            SettingsAction::SetFontSize(sz),
            on_action,
        ));
    }

    let font_size_section = div()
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
                        .child("FONT SIZE"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(step_button(
                            "font-size-dec",
                            "−",
                            terminal.font_size <= 10.0,
                            theme,
                            SettingsAction::SetFontSize((terminal.font_size - 0.5).max(10.0)),
                            on_action,
                        ))
                        .child(
                            div()
                                .w(px(48.0))
                                .flex()
                                .justify_center()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(format!("{:.1} px", terminal.font_size)),
                        )
                        .child(step_button(
                            "font-size-inc",
                            "+",
                            terminal.font_size >= 24.0,
                            theme,
                            SettingsAction::SetFontSize((terminal.font_size + 0.5).min(24.0)),
                            on_action,
                        )),
                ),
        )
        .child(size_chips);

    // 3. Line height stepper (1.1..=1.8)
    let lh_presets: [f32; 5] = [1.10, 1.20, 1.28, 1.45, 1.65];
    let mut lh_chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for lh in lh_presets {
        let active = (terminal.line_height - lh).abs() < 0.025;
        lh_chips = lh_chips.child(preset_chip(
            format!("lh-{}", (lh * 100.0) as u32),
            format!("{lh:.2}×"),
            active,
            false,
            theme,
            SettingsAction::SetLineHeight(lh),
            on_action,
        ));
    }

    let line_height_section = div()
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
                        .child("LINE HEIGHT"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(step_button(
                            "lh-dec",
                            "−",
                            terminal.line_height <= 1.10,
                            theme,
                            SettingsAction::SetLineHeight(
                                (((terminal.line_height - 0.04).max(1.10)) * 100.0).round() / 100.0,
                            ),
                            on_action,
                        ))
                        .child(
                            div()
                                .w(px(44.0))
                                .flex()
                                .justify_center()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(format!("{:.2}×", terminal.line_height)),
                        )
                        .child(step_button(
                            "lh-inc",
                            "+",
                            terminal.line_height >= 1.80,
                            theme,
                            SettingsAction::SetLineHeight(
                                (((terminal.line_height + 0.04).min(1.80)) * 100.0).round() / 100.0,
                            ),
                            on_action,
                        )),
                ),
        )
        .child(lh_chips);

    // 4. Cursor style selector (Block / Beam / Underline)
    let cursor_options = [
        (CursorShape::Block, "█", "Block"),
        (CursorShape::Beam, "│", "Beam"),
        (CursorShape::Underline, "▁", "Underline"),
    ];
    let mut cursor_row = div().w_full().flex().items_center().gap(px(8.0));
    for (shape, glyph, label) in cursor_options {
        let active = terminal.cursor_style == shape;
        let cb = on_action.clone();
        let hover_bg = rgb_to_hsla(theme.theme.colors.elevated, 0.96);
        cursor_row = cursor_row.child(
            div()
                .id(format!("cursor-style-{label}"))
                .flex_1()
                .py(px(7.0))
                .px(px(8.0))
                .rounded(px(7.0))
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
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_, window, cx| {
                    cb(SettingsAction::SetCursorStyle(shape), window, cx);
                })
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(if active {
                            theme.accent
                        } else {
                            theme.text_muted
                        })
                        .child(glyph),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active { theme.accent } else { theme.text })
                        .child(label),
                ),
        );
    }

    // 5. Scrollback lines presets (2,000 / 10,000 / 50,000)
    let scrollback_presets: [(usize, &str); 4] = [
        (2_000, "2,000"),
        (10_000, "10,000"),
        (50_000, "50,000"),
        (100_000, "100,000"),
    ];
    let mut sb_chips = div().w_full().flex().items_center().gap(px(6.0));
    for (lines, label) in scrollback_presets {
        sb_chips = sb_chips.child(preset_chip(
            format!("scrollback-{lines}"),
            label,
            terminal.scrollback_lines == lines,
            false,
            theme,
            SettingsAction::SetScrollbackLines(lines),
            on_action,
        ));
    }

    let scrollback_section = div()
        .w_full()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(control_bg(theme))
        .border_1()
        .border_color(hairline_border(theme))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(section_header(
            "SCROLLBACK HISTORY",
            Some(format!("{} lines", terminal.scrollback_lines).into()),
            theme,
        ))
        .child(sb_chips);

    // 6. Cursor blink + Bold-as-bright toggles
    let toggles = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(toggle_row(
            "toggle-cursor-blink",
            "Cursor Blink",
            "Gently blinks the terminal cursor when idle",
            terminal.cursor_blink,
            theme,
            SettingsAction::SetCursorBlink(!terminal.cursor_blink),
            on_action,
        ))
        .child(toggle_row(
            "toggle-bold-as-bright",
            "Bold as Bright",
            "Maps bold standard ANSI colors (0–7) to bright variants (8–15)",
            ui.bold_as_bright,
            theme,
            SettingsAction::SetBoldAsBright(!ui.bold_as_bright),
            on_action,
        ));

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(font_section)
        .child(font_size_section)
        .child(line_height_section)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .child(section_header("CURSOR STYLE", None, theme))
                .child(cursor_row),
        )
        .child(toggles)
        .child(scrollback_section)
        .into_any_element()
}
