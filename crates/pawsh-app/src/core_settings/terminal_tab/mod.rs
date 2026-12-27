//! Core built-in `Terminal` preferences tab: ordered multi-font fallback chain editor
//! (Icon -> English -> CJK), categorized preset chips, live multi-script specimen preview,
//! typography steppers, geometric cursor selector, toggles, and scrollback presets.

mod actions;
mod behavior;
mod font_display;
mod profiles;
mod system;

#[cfg(test)]
mod tests;

pub(crate) use actions::dispatch_advanced_action;
pub use actions::{
    CoreTerminalAction, CoreTerminalCallback, CoreTerminalUiState, TerminalAdvancedAction,
    TerminalAdvancedActionHandler, apply_terminal_advanced_action,
};

use crate::i18n::AppSettingsKey;
use gpui_kit::{AnyElement, Bounds, IntoElement, ParentElement, Pixels, ScrollHandle, Styled, div};
use pawsh_components::{SectionHeader, SettingsGroup, ToggleRow};
use pawsh_config::{LogConfig, TerminalSettings, UiSettings};
use pawsh_core::I18nSnapshot;
use pawsh_motion::MotionPolicy;
use pawsh_term::LocalProfileCatalog;
use pawsh_ui::I18nUiExt;
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

#[cfg(target_os = "macos")]
use behavior::render_keyboard_section;
use behavior::{
    render_audio_bell_section, render_clipboard_section, render_language_section,
    render_paste_safety_section, render_window_and_title_section,
};
use font_display::{
    render_cursor_blink_section, render_cursor_style_section, render_font_fallback_section,
    render_font_ligatures_section, render_font_size_section, render_line_height_section,
};
use profiles::{render_default_profile_section, render_working_dir_section};
use system::{render_logging_section, render_scrollback_section, render_setup_wizard_section};

/// Renders Core's built-in `Terminal` preferences tab (localized in `en` & `zh-CN`).
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI terminal settings tab threads independent config slices, theme, and callback"
)]
pub fn render_terminal_tab(
    ui: &CoreTerminalUiState,
    local_profiles: &LocalProfileCatalog,
    terminal: &TerminalSettings,
    ui_settings: &UiSettings,
    log_config: &LogConfig,
    log_dir: &Path,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    render_terminal_tab_with_highlight(
        ui,
        local_profiles,
        terminal,
        ui_settings,
        log_config,
        log_dir,
        i18n,
        theme,
        motion,
        on_action,
        None,
        None,
        None,
        None,
    )
}

/// Variant of [`render_terminal_tab`] supporting search-result section highlight & prepaint scroll.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI terminal settings tab threads independent config slices, theme, callback, and search highlight state"
)]
pub(crate) fn render_terminal_tab_with_highlight(
    ui: &CoreTerminalUiState,
    local_profiles: &LocalProfileCatalog,
    terminal: &TerminalSettings,
    ui_settings: &UiSettings,
    log_config: &LogConfig,
    log_dir: &Path,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
    highlight_anchor: Option<&str>,
    content_scroll: Option<&ScrollHandle>,
    viewport_bounds: Option<&Rc<Cell<Option<Bounds<Pixels>>>>>,
    pending_anchor_scroll: Option<&Rc<Cell<bool>>>,
) -> AnyElement {
    let comp = &theme.components;
    let font_chain = terminal.font_chain();
    let wrap = |anchor: &'static str, el: AnyElement| {
        crate::core_settings::search::wrap_highlighted_section(
            anchor,
            highlight_anchor,
            content_scroll,
            viewport_bounds,
            pending_anchor_scroll,
            theme,
            el,
        )
    };

    let cb_bright = on_action.clone();
    let next_bright = !ui.bold_as_bright;
    let cursor_group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(render_cursor_style_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(render_cursor_blink_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(
            ToggleRow::new(
                "toggle-bold-as-bright",
                i18n.msg_shared(AppSettingsKey::ToggleBoldAsBright),
                ui.bold_as_bright,
                comp,
            )
            .motion(*motion)
            .on_toggle(move |window, cx| {
                cb_bright(CoreTerminalAction::SetBoldAsBright(next_bright), window, cx);
            }),
        );

    let typography_group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(render_font_size_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(render_line_height_section(
            terminal, i18n, theme, motion, on_action,
        ))
        .child(render_font_ligatures_section(
            ui, terminal, i18n, theme, motion,
        ));

    let mut root = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(16.0))
        .child(wrap(
            "language",
            render_language_section(ui_settings, i18n, theme, motion, on_action),
        ))
        .child(wrap(
            "profiles",
            render_default_profile_section(
                terminal,
                local_profiles,
                i18n,
                theme,
                motion,
                on_action,
            ),
        ))
        .child(wrap(
            "working_dir",
            render_working_dir_section(ui, terminal, i18n, theme, motion, on_action),
        ))
        .child(wrap(
            "shell_integration",
            crate::core_settings::shell_integration_section::render_shell_integration_section(
                ui, terminal, i18n, theme, motion, on_action,
            ),
        ))
        .child(wrap(
            "fonts",
            render_font_fallback_section(ui, &font_chain, terminal, i18n, theme, motion, on_action),
        ))
        .child(wrap("typography", typography_group.into_any_element()))
        .child(wrap(
            "cursor",
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(SectionHeader::new(
                    i18n.msg_shared(AppSettingsKey::CursorSection),
                    comp,
                ))
                .child(cursor_group)
                .into_any_element(),
        ));

    #[cfg(target_os = "macos")]
    {
        root = root.child(wrap(
            "keyboard",
            render_keyboard_section(terminal, i18n, theme, motion, on_action),
        ));
    }

    root.child(wrap(
        "clipboard",
        render_clipboard_section(terminal, i18n, theme, motion, on_action),
    ))
    .child(wrap(
        "paste_safety",
        render_paste_safety_section(terminal, i18n, theme, motion),
    ))
    .child(wrap(
        "audio_bell",
        render_audio_bell_section(ui, terminal, i18n, theme, motion),
    ))
    .child(wrap(
        "window_title",
        render_window_and_title_section(terminal, ui_settings, i18n, theme, motion, on_action),
    ))
    .child(wrap(
        "scrollback",
        render_scrollback_section(terminal, i18n, theme, motion, on_action),
    ))
    .child(wrap(
        "history",
        crate::core_settings::history_section::render_history_section(
            ui,
            &ui.history_settings_snapshot,
            i18n,
            theme,
            motion,
        ),
    ))
    .child(wrap(
        "emulation",
        crate::core_settings::terminal_emulation_section::render_emulation_section(
            ui, terminal, i18n, theme, motion,
        ),
    ))
    .child(wrap(
        "logging",
        render_logging_section(ui, log_config, log_dir, i18n, theme, motion, on_action),
    ))
    .child(wrap(
        "oobe",
        render_setup_wizard_section(i18n, theme, motion, on_action),
    ))
    .into_any_element()
}
