//! `Terminal` tab: Ordered Multi-Font Fallback Chain editor (Icon → English → CJK),
//! categorized preset chips, live multi-script specimen preview, typography steppers,
//! geometric cursor selector, toggles, and scrollback presets.

use super::state::{SettingsAction, SettingsCallback, SettingsInputFocus, SettingsUiState};
use super::widgets::{
    icon_action_button, quiet_chip, quiet_icon_button, section_divider, section_header,
    toggle_row,
};
use crate::icons::{ICON_SM, IconName, render_icon};
use crate::terminal_canvas::{build_effective_font_plan, font_from_plan};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    AnyElement, Font, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_config::TerminalSettings;
use pawsh_core::CursorShape;

/// Renders the refined `Typography & Terminal` tab with the ordered Font Fallback Chain editor.
pub fn render_terminal_tab(
    ui: &SettingsUiState,
    terminal: &TerminalSettings,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let font_chain = terminal.font_chain();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(render_font_fallback_section(
            ui,
            &font_chain,
            terminal.font_size,
            theme,
            on_action,
        ))
        .child(section_divider(theme))
        .child(render_font_size_section(terminal, theme, on_action))
        .child(render_line_height_section(terminal, theme, on_action))
        .child(section_divider(theme))
        .child(render_cursor_style_section(terminal, theme, on_action))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(toggle_row(
                    "toggle-cursor-blink",
                    "Cursor Blink",
                    "Smooth breathing pulse when the terminal is idle",
                    terminal.cursor_blink,
                    theme,
                    SettingsAction::SetCursorBlink(!terminal.cursor_blink),
                    on_action,
                ))
                .child(toggle_row(
                    "toggle-bold-as-bright",
                    "Bold as Bright",
                    "Render bold standard ANSI colors using bright palette slots",
                    ui.bold_as_bright,
                    theme,
                    SettingsAction::SetBoldAsBright(!ui.bold_as_bright),
                    on_action,
                )),
        )
        .child(section_divider(theme))
        .child(render_scrollback_section(terminal, theme, on_action))
        .into_any_element()
}

/// Ordered multi-font fallback priority chain editor (e.g. Icon font → English → CJK),
/// custom input, categorized preset chips, and live multi-script specimen preview.
fn render_font_fallback_section(
    ui: &SettingsUiState,
    chain: &[String],
    font_size: f32,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    // Header row with subtle Reset button
    let cb_reset = on_action.clone();
    let header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child("FONT FALLBACK CHAIN"),
        )
        .child(
            div()
                .id("font-chain-reset")
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(|s| s.bg(theme.control_hover_bg).text_color(theme.text))
                .on_click(move |_, window, cx| {
                    cb_reset(SettingsAction::ResetFontChain, window, cx);
                })
                .child(render_icon(IconName::RotateCcw, 12.0, theme.text_muted))
                .child("Reset"),
        );

    let caption = div()
        .w_full()
        .text_size(px(11.0))
        .text_color(theme.text_muted)
        .child("Checked top to bottom — e.g. Icon font → English → CJK");

    // Ordered chain list (1, 2, 3…)
    let chain_len = chain.len();
    let mut chain_list = div()
        .w_full()
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .overflow_hidden()
        .flex()
        .flex_col();

    for (idx, family) in chain.iter().enumerate() {
        let is_primary = idx == 0;
        let can_up = idx > 0;
        let can_down = idx + 1 < chain_len;
        let can_remove = chain_len > 1;
        let role_label = classify_font_role(family, is_primary);

        let mut row = div()
            .id(format!("font-chain-row-{idx}"))
            .w_full()
            .px(px(8.0))
            .py(px(6.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .hover(|s| s.bg(theme.control_hover_bg))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    // Priority rank number (1, 2, 3...)
                    .child(
                        div()
                            .w(px(18.0))
                            .h(px(18.0))
                            .rounded(px(5.0))
                            .flex_shrink_0()
                            .bg(if is_primary {
                                theme.accent_subtle_bg
                            } else {
                                theme.pill_bg
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_primary {
                                theme.accent
                            } else {
                                theme.text_muted
                            })
                            .child(format!("{}", idx + 1)),
                    )
                    // Font name + quiet role badge
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(if is_primary {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(theme.text)
                                    .truncate()
                                    .child(family.clone()),
                            )
                            .child(
                                div()
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .flex_shrink_0()
                                    .bg(theme.pill_bg)
                                    .text_size(px(9.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if is_primary {
                                        theme.accent
                                    } else {
                                        theme.text_muted
                                    })
                                    .child(role_label),
                            ),
                    ),
            )
            // Reorder Up / Down & Remove buttons (14px SVG icons)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .flex_shrink_0()
                    .child(quiet_icon_button(
                        format!("font-move-up-{idx}"),
                        IconName::ArrowUp,
                        ICON_SM,
                        22.0,
                        !can_up,
                        theme,
                        SettingsAction::MoveFont {
                            from: idx,
                            to: idx.saturating_sub(1),
                        },
                        on_action,
                    ))
                    .child(quiet_icon_button(
                        format!("font-move-down-{idx}"),
                        IconName::ArrowDown,
                        ICON_SM,
                        22.0,
                        !can_down,
                        theme,
                        SettingsAction::MoveFont {
                            from: idx,
                            to: idx + 1,
                        },
                        on_action,
                    ))
                    .child(quiet_icon_button(
                        format!("font-remove-{idx}"),
                        IconName::Close,
                        ICON_SM,
                        22.0,
                        !can_remove,
                        theme,
                        SettingsAction::RemoveFontAt(idx),
                        on_action,
                    )),
            );

        if idx > 0 {
            row = row.border_t_1().border_color(theme.divider_hairline);
        }
        chain_list = chain_list.child(row);
    }

    // Custom font add input row
    let font_focused = ui.input_focus == SettingsInputFocus::CustomFontFamily;
    let is_empty_input = ui.font_input.trim().is_empty();
    let display_text = if font_focused {
        format!("{}|", ui.font_input)
    } else if is_empty_input {
        "Add custom font family…".to_string()
    } else {
        ui.font_input.clone()
    };
    let cb_focus = on_action.clone();
    let pending_family = ui.font_input.trim().to_string();

    let add_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .id("custom-font-input")
                .flex_1()
                .h(px(28.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .bg(theme.control_bg)
                .border_1()
                .border_color(if font_focused {
                    theme.accent
                } else {
                    theme.subtle_border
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
                    cb_focus(SettingsAction::SetInputFocus(next), window, cx);
                })
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(if !font_focused && is_empty_input {
                            theme.text_muted
                        } else {
                            theme.text
                        })
                        .truncate()
                        .child(display_text),
                ),
        )
        .child(icon_action_button(
            "add-custom-font-btn",
            IconName::Plus,
            "Add",
            !is_empty_input,
            theme,
            SettingsAction::AddFontFallback(pending_family),
            on_action,
        ));

    // Categorized one-click preset chips (Icons / English Mono / Chinese CJK)
    let preset_groups = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(render_preset_group(
            "icon",
            "Icons (Nerd Font)",
            TerminalSettings::ICON_FONT_PRESETS,
            chain,
            theme,
            on_action,
        ))
        .child(render_preset_group(
            "mono",
            "English Mono",
            TerminalSettings::ENGLISH_MONO_PRESETS,
            chain,
            theme,
            on_action,
        ))
        .child(render_preset_group(
            "cjk",
            "Chinese / CJK",
            TerminalSettings::CJK_FONT_PRESETS,
            chain,
            theme,
            on_action,
        ));

    // Live multi-script specimen preview rendered with the user's ordered fallback chain
    let specimen = render_multi_script_specimen(chain, font_size, theme);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(header)
        .child(caption)
        .child(chain_list)
        .child(add_row)
        .child(preset_groups)
        .child(specimen)
        .into_any_element()
}

/// Renders one category of quick-add font chips with `+` (or `✓` if already in the active chain).
fn render_preset_group(
    slug: &'static str,
    title: &'static str,
    presets: &[&'static str],
    active_chain: &[String],
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let mut chips = div().w_full().flex().flex_wrap().gap(px(5.0));
    for &preset in presets {
        let already_added = active_chain
            .iter()
            .any(|f| f.eq_ignore_ascii_case(preset));
        let cb = on_action.clone();
        let family_owned = preset.to_string();
        let fg = if already_added {
            theme.accent
        } else {
            theme.text_muted
        };
        let bg = if already_added {
            theme.accent_subtle_bg
        } else {
            theme.control_bg
        };
        let hover_bg = theme.control_hover_bg;

        let mut chip = div()
            .id(format!("font-preset-{slug}-{preset}"))
            .px(px(7.0))
            .py(px(3.5))
            .rounded(px(6.0))
            .bg(bg)
            .flex()
            .items_center()
            .gap(px(4.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .child(render_icon(
                if already_added {
                    IconName::Check
                } else {
                    IconName::Plus
                },
                12.0,
                fg,
            ))
            .child(preset);

        if !already_added {
            chip = chip
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg).text_color(theme.text))
                .on_click(move |_, window, cx| {
                    cb(
                        SettingsAction::AddFontFallback(family_owned.clone()),
                        window,
                        cx,
                    );
                });
        }
        chips = chips.child(chip);
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(title),
        )
        .child(chips)
        .into_any_element()
}

/// Live multi-script specimen demonstrating Icons + English + Chinese/Japanese rendering
/// through the user's ordered font fallback chain.
fn render_multi_script_specimen(
    chain: &[String],
    font_size: f32,
    theme: &ResolvedTheme,
) -> AnyElement {
    let preview_font = specimen_font_for_chain(chain);
    let preview_px = font_size.clamp(11.5, 15.5);
    let c = &theme.theme.colors;
    let ansi = &theme.theme.ansi;

    let cascade_summary = chain
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join(" → ");
    let cascade_label = if chain.len() > 3 {
        format!("{cascade_summary} +{}", chain.len() - 3)
    } else {
        cascade_summary
    };

    div()
        .w_full()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(rgb_to_hsla(c.term_bg, 0.92))
        .border_1()
        .border_color(theme.subtle_border)
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb_to_hsla(c.text_muted, 0.90))
                        .child("LIVE SPECIMEN"),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb_to_hsla(c.text_muted, 0.80))
                        .truncate()
                        .child(cascade_label),
                ),
        )
        .child(
            div()
                .w_full()
                .font(preview_font.clone())
                .text_size(px(preview_px))
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(div().text_color(rgb_to_hsla(ansi.magenta, 1.0)).child("fn"))
                .child(div().text_color(rgb_to_hsla(c.accent, 1.0)).child("main()"))
                .child(
                    div()
                        .text_color(rgb_to_hsla(c.term_fg, 1.0))
                        .child("· 0O1lI -> Ok(())"),
                ),
        )
        .child(
            div()
                .w_full()
                .font(preview_font)
                .text_size(px(preview_px))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_color(rgb_to_hsla(ansi.green, 1.0))
                        .child("中文终端"),
                )
                .child(
                    div()
                        .text_color(rgb_to_hsla(c.text_muted, 0.9))
                        .child("·"),
                )
                .child(
                    div()
                        .text_color(rgb_to_hsla(ansi.cyan, 1.0))
                        .child("日本語"),
                )
                .child(
                    div()
                        .text_color(rgb_to_hsla(c.text_muted, 0.9))
                        .child("·"),
                )
                .child(
                    div()
                        .text_color(rgb_to_hsla(ansi.yellow, 1.0))
                        .child("⌘ ⌥ ⇧"),
                ),
        )
        .into_any_element()
}

/// Builds a GPUI [`Font`] from the ordered `chain` using [`build_effective_font_plan`],
/// anchoring Latin `'m'` on the first non-icon-only monospace family so placing
/// `Symbols Nerd Font Mono` at index `0` still renders crisp English + CJK + icons.
fn specimen_font_for_chain(chain: &[String]) -> Font {
    let plan = build_effective_font_plan(
        chain,
        &["Menlo", "Consolas", "PingFang SC", "Monospace"],
        |name| Some(name.to_string()),
        |name| !is_icon_only_font(name),
    );
    font_from_plan(&plan, false, false)
}

fn is_icon_only_font(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("symbols nerd font") || lower.contains("nerd font symbols")
}

fn classify_font_role(family: &str, is_primary: bool) -> &'static str {
    if is_primary {
        return "Primary";
    }
    if TerminalSettings::ICON_FONT_PRESETS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(family))
        || family.to_ascii_lowercase().contains("nerd")
        || family.to_ascii_lowercase().contains("symbol")
    {
        return "Icon";
    }
    if TerminalSettings::CJK_FONT_PRESETS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(family))
        || family.to_ascii_lowercase().contains("cjk")
        || family.to_ascii_lowercase().contains("pingfang")
        || family.to_ascii_lowercase().contains("yahei")
    {
        return "CJK";
    }
    if family.to_ascii_lowercase().contains("emoji") {
        return "Emoji";
    }
    "Fallback"
}

fn render_font_size_section(
    terminal: &TerminalSettings,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let presets: [f32; 5] = [11.0, 12.5, 13.5, 15.0, 18.0];
    let mut chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for sz in presets {
        let active = (terminal.font_size - sz).abs() < 0.2;
        chips = chips.child(quiet_chip(
            format!("font-size-{}", (sz * 10.0) as u32),
            format!("{sz:.1} px"),
            active,
            false,
            theme,
            SettingsAction::SetFontSize(sz),
            on_action,
        ));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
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
                        .gap(px(4.0))
                        .child(quiet_icon_button(
                            "font-size-dec",
                            IconName::Minimize,
                            12.0,
                            22.0,
                            terminal.font_size <= 10.0,
                            theme,
                            SettingsAction::SetFontSize((terminal.font_size - 0.5).max(10.0)),
                            on_action,
                        ))
                        .child(
                            div()
                                .w(px(46.0))
                                .flex()
                                .justify_center()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .child(format!("{:.1} px", terminal.font_size)),
                        )
                        .child(quiet_icon_button(
                            "font-size-inc",
                            IconName::Plus,
                            12.0,
                            22.0,
                            terminal.font_size >= 24.0,
                            theme,
                            SettingsAction::SetFontSize((terminal.font_size + 0.5).min(24.0)),
                            on_action,
                        )),
                ),
        )
        .child(chips)
        .into_any_element()
}

fn render_line_height_section(
    terminal: &TerminalSettings,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let presets: [f32; 5] = [1.10, 1.20, 1.28, 1.45, 1.65];
    let mut chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for lh in presets {
        let active = (terminal.line_height - lh).abs() < 0.025;
        chips = chips.child(quiet_chip(
            format!("lh-{}", (lh * 100.0) as u32),
            format!("{lh:.2}×"),
            active,
            false,
            theme,
            SettingsAction::SetLineHeight(lh),
            on_action,
        ));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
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
                        .gap(px(4.0))
                        .child(quiet_icon_button(
                            "lh-dec",
                            IconName::Minimize,
                            12.0,
                            22.0,
                            terminal.line_height <= 1.10,
                            theme,
                            SettingsAction::SetLineHeight(
                                (((terminal.line_height - 0.04).max(1.10)) * 100.0).round() / 100.0,
                            ),
                            on_action,
                        ))
                        .child(
                            div()
                                .w(px(42.0))
                                .flex()
                                .justify_center()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .child(format!("{:.2}×", terminal.line_height)),
                        )
                        .child(quiet_icon_button(
                            "lh-inc",
                            IconName::Plus,
                            12.0,
                            22.0,
                            terminal.line_height >= 1.80,
                            theme,
                            SettingsAction::SetLineHeight(
                                (((terminal.line_height + 0.04).min(1.80)) * 100.0).round() / 100.0,
                            ),
                            on_action,
                        )),
                ),
        )
        .child(chips)
        .into_any_element()
}

/// Clean 3-way segmented Cursor Style control with crisp geometric GPUI indicators (zero Unicode hacks).
fn render_cursor_style_section(
    terminal: &TerminalSettings,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let options = [
        (CursorShape::Block, "Block"),
        (CursorShape::Beam, "Beam"),
        (CursorShape::Underline, "Underline"),
    ];

    let mut track = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .flex()
        .items_center()
        .gap(px(2.0));

    for (shape, label) in options {
        let active = terminal.cursor_style == shape;
        let cb = on_action.clone();
        let glyph_color = if active {
            theme.accent
        } else {
            theme.text_muted
        };

        let geometric_glyph = match shape {
            CursorShape::Block => div()
                .w(px(7.0))
                .h(px(12.0))
                .rounded(px(1.5))
                .bg(glyph_color)
                .into_any_element(),
            CursorShape::Beam => div()
                .w(px(2.0))
                .h(px(13.0))
                .rounded(px(1.0))
                .bg(glyph_color)
                .into_any_element(),
            _ => div()
                .w(px(9.0))
                .h(px(12.0))
                .flex()
                .items_end()
                .child(div().w_full().h(px(2.0)).rounded(px(1.0)).bg(glyph_color))
                .into_any_element(),
        };

        track = track.child(
            div()
                .id(format!("cursor-style-{label}"))
                .flex_1()
                .h(px(26.0))
                .rounded(px(6.0))
                .bg(if active {
                    theme.control_active_bg
                } else {
                    rgb_to_hsla(theme.theme.colors.surface, 0.0)
                })
                .flex()
                .items_center()
                .justify_center()
                .gap(px(7.0))
                .cursor_pointer()
                .hover(move |s| {
                    if active {
                        s
                    } else {
                        s.bg(theme.control_hover_bg)
                    }
                })
                .on_click(move |_, window, cx| {
                    cb(SettingsAction::SetCursorStyle(shape), window, cx);
                })
                .child(geometric_glyph)
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active {
                            theme.text
                        } else {
                            theme.text_muted
                        })
                        .child(label),
                ),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(section_header("CURSOR STYLE", None, theme))
        .child(track)
        .into_any_element()
}

fn render_scrollback_section(
    terminal: &TerminalSettings,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let presets: [(usize, &str); 4] = [
        (2_000, "2,000"),
        (10_000, "10,000"),
        (50_000, "50,000"),
        (100_000, "100,000"),
    ];
    let mut chips = div().w_full().flex().items_center().gap(px(5.0));
    for (lines, label) in presets {
        chips = chips.child(quiet_chip(
            format!("scrollback-{lines}"),
            label,
            terminal.scrollback_lines == lines,
            false,
            theme,
            SettingsAction::SetScrollbackLines(lines),
            on_action,
        ));
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(7.0))
        .child(section_header(
            "SCROLLBACK HISTORY",
            Some(format!("{} lines", terminal.scrollback_lines).into()),
            theme,
        ))
        .child(chips)
        .into_any_element()
}
