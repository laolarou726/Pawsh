//! Vi / Copy Mode and Quick Select / Hints Mode helpers, shortcut matching,
//! cursor projection, and bilingual (`en` + `zh-CN`) status HUD copy.

use crate::i18n::WorkbenchKey;
use pawsh_core::{KeyCode, Locale, MessageKey, Modifiers, TerminalSnapshot};
use pawsh_term::{
    HintCategory, HintMatch, LinkTarget, ViModeState, ViSelectionMode, parse_file_path_target,
};

/// Returns `true` for the built-in Vi / Copy Mode toggle chord (`Ctrl+Shift+Space` / `Cmd+Shift+Space`).
#[inline]
#[must_use]
pub fn is_vi_mode_toggle_shortcut(code: KeyCode, mods: Modifiers) -> bool {
    if code != KeyCode::Char(' ')
        || !mods.contains(Modifiers::SHIFT)
        || mods.contains(Modifiers::ALT)
    {
        return false;
    }
    mods.contains(Modifiers::CTRL) || mods.contains(Modifiers::SUPER)
}

/// Returns `true` for the built-in Quick Select / Hints Mode toggle chord (`Ctrl+Shift+O` / `Cmd+Shift+O`).
#[inline]
#[must_use]
pub fn is_hints_mode_toggle_shortcut(code: KeyCode, mods: Modifiers) -> bool {
    let is_o = matches!(code, KeyCode::Char('o' | 'O'));
    if !is_o || !mods.contains(Modifiers::SHIFT) || mods.contains(Modifiers::ALT) {
        return false;
    }
    mods.contains(Modifiers::CTRL) || mods.contains(Modifiers::SUPER)
}

/// Projects the engine's logical Vi cursor (`line <= 0` in scrollback, `0..rows` live) into
/// visible viewport coordinates `(col, row)`, returning `None` if scrolled outside the viewport.
#[must_use]
pub fn vi_cursor_viewport_pos(
    state: &ViModeState,
    snapshot: &TerminalSnapshot,
) -> Option<(usize, usize)> {
    if !state.active {
        return None;
    }
    let cols = usize::from(snapshot.size.cols);
    let rows = usize::from(snapshot.size.rows);
    if cols == 0 || rows == 0 {
        return None;
    }
    let display_offset = i32::try_from(snapshot.display_offset).ok()?;
    let rows_i32 = i32::from(snapshot.size.rows);
    let viewport_row = state.cursor.line.checked_add(display_offset)?;
    if viewport_row < 0 || viewport_row >= rows_i32 {
        return None;
    }
    let viewport_row = usize::try_from(viewport_row).ok()?;
    Some((state.cursor.col.min(cols - 1), viewport_row))
}

/// Returns the canonical status-pill label for the current Vi selection mode.
#[must_use]
pub const fn vi_mode_pill_label(mode: ViSelectionMode) -> &'static str {
    match mode {
        ViSelectionMode::None => "-- VI --",
        ViSelectionMode::Char => "-- VISUAL --",
        ViSelectionMode::Line => "-- VISUAL LINE --",
        ViSelectionMode::Block => "-- VISUAL BLOCK --",
    }
}

/// Formats the 1-based full-buffer cursor position and scrollback indicator for the Vi HUD
/// (e.g. `"Ln 42/524, Col 5 · 8%"`, `"Top"`, `"Bot"`, `"All"`), never showing negative lines.
#[must_use]
pub fn format_vi_position_label(state: &ViModeState) -> String {
    let total = state.total_lines.max(1);
    let line = state.buffer_line.clamp(1, total);
    let col = state.cursor.col.saturating_add(1);
    let scroll_tag = if state.history_size == 0 {
        "All".to_string()
    } else if state.display_offset >= state.history_size {
        "Top".to_string()
    } else if state.display_offset == 0 {
        "Bot".to_string()
    } else {
        let pct = ((state.history_size - state.display_offset) * 100) / state.history_size;
        format!("{pct}%")
    };
    format!("Ln {line}/{total}, Col {col} · {scroll_tag}")
}

/// Returns the bilingual key-legend caption for Vi / Copy Mode.
#[must_use]
pub fn vi_mode_help_text(locale: Locale) -> &'static str {
    WorkbenchKey::PaneViHelp.resolve_static(locale)
}

/// Returns the bilingual status-pill label & instructions for Quick Select / Hints Mode.
#[must_use]
pub fn hints_mode_copy(locale: Locale) -> (&'static str, &'static str) {
    (
        WorkbenchKey::PaneHintsBadge.resolve_static(locale),
        WorkbenchKey::PaneHintsHelp.resolve_static(locale),
    )
}

/// Returns the bilingual OSC 52 clipboard-read confirmation banner copy.
#[derive(Clone, Copy, Debug)]
pub struct Osc52PromptCopy {
    pub title: &'static str,
    pub subtitle: &'static str,
    pub allow_once: &'static str,
    pub deny: &'static str,
}

#[must_use]
pub fn osc52_prompt_copy(locale: Locale) -> Osc52PromptCopy {
    Osc52PromptCopy {
        title: WorkbenchKey::PaneOsc52Title.resolve_static(locale),
        subtitle: WorkbenchKey::PaneOsc52Subtitle.resolve_static(locale),
        allow_once: WorkbenchKey::PaneOsc52AllowOnce.resolve_static(locale),
        deny: WorkbenchKey::PaneOsc52Deny.resolve_static(locale),
    }
}

/// Converts a quick-select [`HintMatch`] into an openable [`LinkTarget`] when it represents
/// a URL or local file path (`Shift` + hint opens links/paths).
#[must_use]
pub fn hint_match_to_openable_target(hint: &HintMatch) -> Option<LinkTarget> {
    match hint.category {
        HintCategory::Url => Some(LinkTarget::Url(hint.text.clone())),
        HintCategory::FilePath => {
            if let Some((path, line, col)) = parse_file_path_target(&hint.text) {
                Some(LinkTarget::FilePath { path, line, col })
            } else {
                Some(LinkTarget::FilePath {
                    path: hint.text.clone(),
                    line: None,
                    col: None,
                })
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{SelectionPoint, TerminalSize};
    use pawsh_term::ViSearchDirection;

    #[test]
    fn toggle_shortcuts_match_ctrl_shift_and_super_shift_without_alt() {
        assert!(is_vi_mode_toggle_shortcut(
            KeyCode::Char(' '),
            Modifiers::CTRL | Modifiers::SHIFT
        ));
        assert!(is_vi_mode_toggle_shortcut(
            KeyCode::Char(' '),
            Modifiers::SUPER | Modifiers::SHIFT
        ));
        assert!(!is_vi_mode_toggle_shortcut(
            KeyCode::Char(' '),
            Modifiers::CTRL
        ));
        assert!(!is_vi_mode_toggle_shortcut(
            KeyCode::Char(' '),
            Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT
        ));

        assert!(is_hints_mode_toggle_shortcut(
            KeyCode::Char('o'),
            Modifiers::CTRL | Modifiers::SHIFT
        ));
        assert!(is_hints_mode_toggle_shortcut(
            KeyCode::Char('O'),
            Modifiers::SUPER | Modifiers::SHIFT
        ));
        assert!(!is_hints_mode_toggle_shortcut(
            KeyCode::Char('o'),
            Modifiers::CTRL
        ));
    }

    #[test]
    fn vi_cursor_projects_scrollback_coordinates_accurately() {
        let mut snap = TerminalSnapshot::blank(TerminalSize::new(80, 24));
        snap.display_offset = 10;

        let state = ViModeState {
            active: true,
            cursor: SelectionPoint { line: -5, col: 12 },
            buffer_line: 96,
            total_lines: 124,
            history_size: 100,
            display_offset: 10,
            selection_mode: ViSelectionMode::Char,
            search_input_active: false,
            search_direction: ViSearchDirection::Forward,
            search_query: String::new(),
            search_match_index: None,
            search_match_count: 0,
            search_wrapped: false,
            count_prefix: None,
            pending_operator: None,
        };
        assert_eq!(vi_cursor_viewport_pos(&state, &snap), Some((12, 5)));
        assert_eq!(format_vi_position_label(&state), "Ln 96/124, Col 13 · 90%");

        let top_state = ViModeState {
            buffer_line: 1,
            display_offset: 100,
            ..state.clone()
        };
        assert_eq!(
            format_vi_position_label(&top_state),
            "Ln 1/124, Col 13 · Top"
        );

        let bot_state = ViModeState {
            buffer_line: 124,
            display_offset: 0,
            ..state.clone()
        };
        assert_eq!(
            format_vi_position_label(&bot_state),
            "Ln 124/124, Col 13 · Bot"
        );

        let alt_state = ViModeState {
            buffer_line: 5,
            total_lines: 24,
            history_size: 0,
            display_offset: 0,
            ..state.clone()
        };
        assert_eq!(
            format_vi_position_label(&alt_state),
            "Ln 5/24, Col 13 · All"
        );

        let offscreen = ViModeState {
            cursor: SelectionPoint { line: -15, col: 0 },
            ..state
        };
        assert_eq!(vi_cursor_viewport_pos(&offscreen, &snap), None);
    }

    #[test]
    fn hint_match_converts_urls_and_file_paths_to_openable_link_targets() {
        let url_hint = HintMatch {
            label: "a".to_string(),
            category: HintCategory::Url,
            row: 0,
            start_col: 0,
            end_col: 18,
            text: "https://pawsh.dev/".to_string(),
        };
        assert_eq!(
            hint_match_to_openable_target(&url_hint),
            Some(LinkTarget::Url("https://pawsh.dev/".to_string()))
        );

        let file_hint = HintMatch {
            label: "s".to_string(),
            category: HintCategory::FilePath,
            row: 1,
            start_col: 0,
            end_col: 16,
            text: "src/main.rs:12:4".to_string(),
        };
        assert_eq!(
            hint_match_to_openable_target(&file_hint),
            Some(LinkTarget::FilePath {
                path: "src/main.rs".to_string(),
                line: Some(12),
                col: Some(4),
            })
        );

        let sha_hint = HintMatch {
            label: "d".to_string(),
            category: HintCategory::GitSha,
            row: 2,
            start_col: 0,
            end_col: 7,
            text: "9e4f300".to_string(),
        };
        assert_eq!(hint_match_to_openable_target(&sha_hint), None);
    }
}
