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

use crate::core_settings::search::{CoreSettingsSearchCallback, SettingsHighlightTarget};
use crate::i18n::AppSettingsKey;
use gpui_kit::{AnyElement, Bounds, IntoElement, ParentElement, Pixels, ScrollHandle, Styled, div};
use pawsh_components::{GroupRowPosition, SectionHeader, SettingsGroup, ToggleRow};
use pawsh_config::{LogConfig, TerminalSettings, UiSettings};
use pawsh_core::I18nSnapshot;
use pawsh_motion::MotionPolicy;
use pawsh_term::LocalProfileCatalog;
use pawsh_ui::I18nUiExt;
use pawsh_ui::icons::IconName;
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

#[cfg(target_os = "macos")]
use behavior::render_keyboard_section;
use behavior::{
    render_audio_bell_section, render_clipboard_section, render_paste_safety_section,
    render_window_and_title_section,
};
use font_display::{
    render_cursor_blink_section, render_cursor_style_section, render_font_fallback_section,
    render_font_ligatures_section, render_font_size_section, render_line_height_section,
};
use profiles::{render_default_profile_section, render_working_dir_section};
use system::{render_logging_section, render_scrollback_section, render_setup_wizard_section};

/// Focused in-page sub-category filter for Core's `Terminal` preferences tab so users can
/// inspect all 17 sections or jump directly to a crisp 2–4 section topic view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TerminalSettingsCategory {
    #[default]
    All,
    General,
    Display,
    Input,
    History,
    System,
}

impl TerminalSettingsCategory {
    /// All selectable category chips in display order (`All` first).
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::General,
        Self::Display,
        Self::Input,
        Self::History,
        Self::System,
    ];

    /// Focused sub-categories displayed as indented sub-links in the left navigation rail.
    pub const SUB_CATEGORIES: [Self; 5] = [
        Self::General,
        Self::Display,
        Self::Input,
        Self::History,
        Self::System,
    ];

    #[inline]
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::General => "general",
            Self::Display => "display",
            Self::Input => "input",
            Self::History => "history",
            Self::System => "system",
        }
    }

    #[inline]
    #[must_use]
    pub const fn label_key(self) -> AppSettingsKey {
        match self {
            Self::All => AppSettingsKey::TermCatAll,
            Self::General => AppSettingsKey::TermCatGeneral,
            Self::Display => AppSettingsKey::TermCatDisplay,
            Self::Input => AppSettingsKey::TermCatInput,
            Self::History => AppSettingsKey::TermCatHistory,
            Self::System => AppSettingsKey::TermCatSystem,
        }
    }

    #[inline]
    #[must_use]
    pub const fn icon(self) -> IconName {
        match self {
            Self::All => IconName::LayoutGrid,
            Self::General => IconName::Terminal,
            Self::Display => IconName::Type,
            Self::Input => IconName::MousePointerClick,
            Self::History => IconName::History,
            Self::System => IconName::Sliders,
        }
    }

    /// Maps a Terminal search/jump anchor slug to its owning focused category.
    #[inline]
    #[must_use]
    pub fn for_anchor(anchor: &str) -> Self {
        match anchor {
            "profiles" | "working_dir" | "shell_integration" => Self::General,
            "fonts" | "typography" | "cursor" | "output_display" => Self::Display,
            "keyboard" | "clipboard" | "paste_safety" | "audio_bell" => Self::Input,
            "scrollback" | "history" | "emulation" => Self::History,
            "window_title" | "logging" | "oobe" => Self::System,
            _ => Self::All,
        }
    }

    #[inline]
    #[must_use]
    pub fn includes_anchor(self, anchor: &str) -> bool {
        self == Self::All || Self::for_anchor(anchor) == self
    }
}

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
        TerminalSettingsCategory::All,
        None,
        None,
        None,
        None,
        None,
    )
}

/// Variant of [`render_terminal_tab`] supporting category filtering, search highlight & prepaint scroll.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI terminal settings tab threads independent config slices, theme, callback, category, and search highlight state"
)]
pub(crate) fn render_terminal_tab_with_highlight(
    ui: &CoreTerminalUiState,
    local_profiles: &LocalProfileCatalog,
    terminal: &TerminalSettings,
    _ui_settings: &UiSettings,
    log_config: &LogConfig,
    log_dir: &Path,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
    category: TerminalSettingsCategory,
    highlight_target: Option<&SettingsHighlightTarget>,
    content_scroll: Option<&ScrollHandle>,
    viewport_bounds: Option<&Rc<Cell<Option<Bounds<Pixels>>>>>,
    pending_anchor_scroll: Option<&Rc<Cell<bool>>>,
    on_search_action: Option<&CoreSettingsSearchCallback>,
) -> AnyElement {
    let comp = &theme.components;
    let effective_category = match highlight_target {
        Some(h) if !category.includes_anchor(&h.anchor_id) => {
            TerminalSettingsCategory::for_anchor(&h.anchor_id)
        }
        _ => category,
    };
    let show = |anchor: &str| effective_category.includes_anchor(anchor);
    let wrap = |anchor: &'static str, el: AnyElement| {
        crate::core_settings::search::wrap_highlighted_section(
            anchor,
            highlight_target,
            content_scroll,
            viewport_bounds,
            pending_anchor_scroll,
            i18n,
            theme,
            motion,
            on_search_action,
            el,
        )
    };

    let mut root = div().w_full().flex().flex_col().gap(ui_rem(16.0));

    // Category 1: General & Shell
    if show("profiles") {
        root = root.child(wrap(
            "profiles",
            render_default_profile_section(
                terminal,
                local_profiles,
                i18n,
                theme,
                motion,
                on_action,
            ),
        ));
    }
    if show("working_dir") {
        root = root.child(wrap(
            "working_dir",
            render_working_dir_section(ui, terminal, i18n, theme, motion, on_action),
        ));
    }
    if show("shell_integration") {
        root = root.child(wrap(
            "shell_integration",
            crate::core_settings::shell_integration_section::render_shell_integration_section(
                ui, terminal, i18n, theme, motion, on_action,
            ),
        ));
    }

    // Category 2: Fonts & Cursor
    if show("fonts") {
        let font_chain = terminal.font_chain();
        root = root.child(wrap(
            "fonts",
            render_font_fallback_section(ui, &font_chain, terminal, i18n, theme, motion, on_action),
        ));
    }
    if show("typography") {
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
        root = root.child(wrap(
            "typography",
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(
                        i18n.msg_shared(AppSettingsKey::FontTypographySection),
                        comp,
                    )
                    .icon(IconName::Sliders),
                )
                .child(typography_group)
                .into_any_element(),
        ));
    }
    if show("cursor") {
        let cursor_group = SettingsGroup::new(comp)
            .motion(*motion)
            .child(render_cursor_style_section(
                terminal, i18n, theme, motion, on_action,
            ))
            .child(render_cursor_blink_section(
                terminal, i18n, theme, motion, on_action,
            ));
        root = root.child(wrap(
            "cursor",
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(i18n.msg_shared(AppSettingsKey::CursorSection), comp)
                        .icon(IconName::SquareTerminal),
                )
                .child(cursor_group)
                .into_any_element(),
        ));
    }
    if show("output_display") {
        let cb_bright = on_action.clone();
        let next_bright = !ui.bold_as_bright;
        let next_line_timestamps = !terminal.show_line_timestamps;
        let output_display_group = SettingsGroup::new(comp)
            .motion(*motion)
            .child(
                ToggleRow::new(
                    "toggle-bold-as-bright",
                    i18n.msg_shared(AppSettingsKey::ToggleBoldAsBright),
                    ui.bold_as_bright,
                    comp,
                )
                .group_position(GroupRowPosition::First)
                .motion(*motion)
                .on_toggle(move |window, cx| {
                    cb_bright(CoreTerminalAction::SetBoldAsBright(next_bright), window, cx);
                }),
            )
            .child(
                ToggleRow::new(
                    "toggle-show-line-timestamps",
                    i18n.msg_shared(AppSettingsKey::ToggleShowLineTimestamps),
                    terminal.show_line_timestamps,
                    comp,
                )
                .subtitle(i18n.msg_shared(AppSettingsKey::ToggleShowLineTimestampsDesc))
                .group_position(GroupRowPosition::Last)
                .motion(*motion)
                .on_toggle(move |window, cx| {
                    dispatch_advanced_action(
                        TerminalAdvancedAction::SetShowLineTimestamps(next_line_timestamps),
                        window,
                        cx,
                    );
                }),
            );
        root = root.child(wrap(
            "output_display",
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(
                    SectionHeader::new(i18n.msg_shared(AppSettingsKey::OutputDisplaySection), comp)
                        .icon(IconName::Eye),
                )
                .child(output_display_group)
                .into_any_element(),
        ));
    }

    // Category 3: Input & Bell
    #[cfg(target_os = "macos")]
    if show("keyboard") {
        root = root.child(wrap(
            "keyboard",
            render_keyboard_section(terminal, i18n, theme, motion, on_action),
        ));
    }
    if show("clipboard") {
        root = root.child(wrap(
            "clipboard",
            render_clipboard_section(terminal, i18n, theme, motion, on_action),
        ));
    }
    if show("paste_safety") {
        root = root.child(wrap(
            "paste_safety",
            render_paste_safety_section(terminal, i18n, theme, motion),
        ));
    }
    if show("audio_bell") {
        root = root.child(wrap(
            "audio_bell",
            render_audio_bell_section(ui, terminal, i18n, theme, motion),
        ));
    }

    // Category 4: History & Emulation
    if show("scrollback") {
        root = root.child(wrap(
            "scrollback",
            render_scrollback_section(terminal, i18n, theme, motion, on_action),
        ));
    }
    if show("history") {
        root = root.child(wrap(
            "history",
            crate::core_settings::history_section::render_history_section(
                ui,
                &ui.history_settings_snapshot,
                i18n,
                theme,
                motion,
            ),
        ));
    }
    if show("emulation") {
        root = root.child(wrap(
            "emulation",
            crate::core_settings::terminal_emulation_section::render_emulation_section(
                ui, terminal, i18n, theme, motion,
            ),
        ));
    }

    // Category 5: System & Logs
    if show("window_title") {
        root = root.child(wrap(
            "window_title",
            render_window_and_title_section(terminal, i18n, theme, motion, on_action),
        ));
    }
    if show("logging") {
        root = root.child(wrap(
            "logging",
            render_logging_section(ui, log_config, log_dir, i18n, theme, motion, on_action),
        ));
    }
    if show("oobe") {
        root = root.child(wrap(
            "oobe",
            render_setup_wizard_section(i18n, theme, motion, on_action, on_search_action),
        ));
    }

    root.into_any_element()
}
