//! Multi-line paste safety confirmation state, single-line normalization, protected
//! environment detection, and bilingual (`en` + `zh-CN`) modal copy.

use crate::i18n::WorkbenchKey;
use pawsh_config::PasteSafetySettings;
use pawsh_core::{EnvironmentVisualStyle, Locale, MessageKey};

/// Active in-pane multi-line paste confirmation dialog state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingPastePrompt {
    /// Editable/previewed payload to paste when confirmed.
    pub text: String,
    /// Logical terminal line count of [`Self::text`].
    pub line_count: usize,
    /// Whether DECSET 2004 bracketed paste mode was active when intercepted.
    pub bracketed_paste_active: bool,
    /// Whether the session is running inside a protected environment (e.g. `PROD`/`STAGING`).
    pub protected_env: bool,
    /// Precomputed single-line preview emitted by the "Paste Single Line" action.
    pub single_line_preview: String,
    /// Whether the user enabled inline editing inside the preview box.
    pub editing: bool,
}

impl PendingPastePrompt {
    #[must_use]
    pub fn new(text: String, bracketed_paste_active: bool, protected_env: bool) -> Self {
        let line_count = PasteSafetySettings::count_paste_lines(&text);
        let single_line_preview = normalize_paste_to_single_line(&text);
        Self {
            text,
            line_count,
            bracketed_paste_active,
            protected_env,
            single_line_preview,
            editing: false,
        }
    }

    /// Replaces the pending payload and refreshes line count + single-line preview.
    pub fn set_text(&mut self, text: String) {
        self.line_count = PasteSafetySettings::count_paste_lines(&text);
        self.single_line_preview = normalize_paste_to_single_line(&text);
        self.text = text;
    }

    /// Appends text while inline editing is active.
    pub fn push_str(&mut self, fragment: &str) {
        if fragment.is_empty() {
            return;
        }
        self.text.push_str(fragment);
        self.line_count = PasteSafetySettings::count_paste_lines(&self.text);
        self.single_line_preview = normalize_paste_to_single_line(&self.text);
    }

    /// Deletes the trailing Unicode scalar while inline editing is active.
    pub fn pop_char(&mut self) -> bool {
        let popped = self.text.pop().is_some();
        if popped {
            self.line_count = PasteSafetySettings::count_paste_lines(&self.text);
            self.single_line_preview = normalize_paste_to_single_line(&self.text);
        }
        popped
    }

    /// Returns the single-line normalized payload suitable for "Paste Single Line".
    #[must_use]
    pub fn single_line_text(&self) -> String {
        self.single_line_preview.clone()
    }
}

/// Joins multi-line paste text cleanly into a single safe line separated by single spaces.
///
/// - Handles Unix (`\n`), Windows (`\r\n`), and classic CR (`\r`) line endings uniformly.
/// - Trims leading/trailing whitespace on each line and skips blank lines so indentation
///   and trailing newlines never produce double spaces or accidental command execution.
#[must_use]
pub fn normalize_paste_to_single_line(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(text.len());
    for segment in text.split(['\n', '\r']) {
        let trimmed = segment.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(trimmed);
    }
    out
}

/// Returns `true` when the pane is associated with a protected environment (`prod`/`staging`
/// or any environment style requiring broadcast/safety confirmation).
#[must_use]
pub fn is_protected_environment(
    env_style: Option<&EnvironmentVisualStyle>,
    explicit_protected: bool,
) -> bool {
    if explicit_protected {
        return true;
    }
    env_style.is_some_and(|style| {
        style.require_broadcast_confirm
            || matches!(
                style.id.trim().to_ascii_lowercase().as_str(),
                "prod" | "production" | "staging" | "stage"
            )
    })
}

/// Bilingual UI copy for the in-pane multi-line paste confirmation modal.
#[derive(Clone, Copy, Debug)]
pub struct PasteModalCopy {
    pub title: &'static str,
    pub subtitle_normal: &'static str,
    pub subtitle_protected: &'static str,
    pub protected_badge: &'static str,
    pub edit_toggle_off: &'static str,
    pub edit_toggle_on: &'static str,
    pub single_line_label: &'static str,
    pub btn_cancel: &'static str,
    pub btn_paste_single: &'static str,
    pub btn_paste: &'static str,
}

#[must_use]
pub fn paste_modal_copy(locale: Locale) -> PasteModalCopy {
    PasteModalCopy {
        title: WorkbenchKey::PanePasteGuardTitle.resolve_static(locale),
        subtitle_normal: WorkbenchKey::PanePasteGuardSubtitleNormal.resolve_static(locale),
        subtitle_protected: WorkbenchKey::PanePasteGuardSubtitleProtected.resolve_static(locale),
        protected_badge: WorkbenchKey::PanePasteGuardProtectedBadge.resolve_static(locale),
        edit_toggle_off: WorkbenchKey::PanePasteGuardEditOff.resolve_static(locale),
        edit_toggle_on: WorkbenchKey::PanePasteGuardEditOn.resolve_static(locale),
        single_line_label: WorkbenchKey::PanePasteGuardSingleLineLabel.resolve_static(locale),
        btn_cancel: WorkbenchKey::PanePasteGuardCancel.resolve_static(locale),
        btn_paste_single: WorkbenchKey::PanePasteGuardPasteSingle.resolve_static(locale),
        btn_paste: WorkbenchKey::PanePasteGuardPaste.resolve_static(locale),
    }
}

/// Formats the localized line-count badge label.
#[must_use]
pub fn format_line_count_badge(locale: Locale, line_count: usize) -> String {
    WorkbenchKey::pane_paste_guard_line_count(line_count).format_static(locale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_paste_to_single_line_handles_crlf_lf_cr_indentation_and_blank_lines() {
        assert_eq!(normalize_paste_to_single_line(""), "");
        assert_eq!(normalize_paste_to_single_line("   \r\n\t\n  "), "");
        assert_eq!(
            normalize_paste_to_single_line("echo hello\necho world\n"),
            "echo hello echo world"
        );
        assert_eq!(
            normalize_paste_to_single_line("  git status \r\n\r\n  git diff --stat  \r\n"),
            "git status git diff --stat"
        );
        assert_eq!(
            normalize_paste_to_single_line("line1\rline2\rline3"),
            "line1 line2 line3"
        );
        assert_eq!(normalize_paste_to_single_line("ls -la\n"), "ls -la");
    }

    #[test]
    fn pending_paste_prompt_tracks_edits_and_recomputes_line_count_and_preview() {
        let mut prompt = PendingPastePrompt::new("echo one\necho two\n".to_string(), false, true);
        assert_eq!(prompt.line_count, 3);
        assert_eq!(prompt.single_line_text(), "echo one echo two");
        assert!(prompt.protected_env);

        prompt.push_str("echo three");
        assert_eq!(prompt.line_count, 3);
        assert_eq!(prompt.single_line_text(), "echo one echo two echo three");

        prompt.set_text("single".to_string());
        assert_eq!(prompt.line_count, 1);
        assert_eq!(prompt.single_line_text(), "single");
    }

    #[test]
    fn protected_environment_detection_checks_style_id_and_broadcast_confirm() {
        let mut dev = EnvironmentVisualStyle::dev();
        dev.require_broadcast_confirm = false;
        assert!(!is_protected_environment(Some(&dev), false));
        assert!(is_protected_environment(Some(&dev), true));

        let mut prod = EnvironmentVisualStyle::dev();
        prod.id = "prod".to_string();
        assert!(is_protected_environment(Some(&prod), false));

        let mut staging = EnvironmentVisualStyle::dev();
        staging.id = "STAGING".to_string();
        assert!(is_protected_environment(Some(&staging), false));

        let mut flagged = EnvironmentVisualStyle::dev();
        flagged.id = "custom".to_string();
        flagged.require_broadcast_confirm = true;
        assert!(is_protected_environment(Some(&flagged), false));
    }
}
