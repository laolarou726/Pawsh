use super::*;
use pawsh_config::{AudioBellMode, ClipboardReadPolicy, PasteSafetySettings, TerminalSettings};
use pawsh_core::Locale;
use std::path::PathBuf;

#[test]
fn apply_terminal_advanced_action_updates_ligatures_policy_paste_safety_and_audio_bell() {
    let mut settings = TerminalSettings::default();
    assert!(!settings.font_ligatures);
    assert_eq!(
        settings.clipboard_read_policy,
        ClipboardReadPolicy::Disabled
    );
    assert_eq!(settings.audio_bell, AudioBellMode::Off);

    // Ligatures + OpenType features
    assert!(apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetFontLigatures(true),
    ));
    assert!(settings.font_ligatures);
    assert!(!apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetFontLigatures(true),
    ));
    assert!(apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetFontFeatures(vec![
            "calt, liga".to_string(),
            "ss01".to_string(),
            "bad".to_string(),
        ]),
    ));
    assert_eq!(settings.font_features, vec!["calt", "liga", "ss01"]);

    // OSC 52 clipboard read policy
    assert!(apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetClipboardReadPolicy(ClipboardReadPolicy::Prompt),
    ));
    assert_eq!(settings.clipboard_read_policy, ClipboardReadPolicy::Prompt);

    // Multi-line paste safety settings + clamping
    assert!(apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetPasteMultilineThreshold(5000),
    ));
    assert_eq!(
        settings.paste_safety.multiline_threshold,
        PasteSafetySettings::MAX_MULTILINE_THRESHOLD
    );
    assert!(apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetPasteMultilineThreshold(1),
    ));
    assert_eq!(
        settings.paste_safety.multiline_threshold,
        PasteSafetySettings::MIN_MULTILINE_THRESHOLD
    );
    assert!(!apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetPasteMultilineThreshold(1),
    ));
    assert!(apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetPasteSkipWhenBracketedPaste(true),
    ));
    assert!(settings.paste_safety.skip_when_bracketed_paste);
    assert!(apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetPasteAlwaysConfirmInProtectedEnv(false),
    ));
    assert!(!settings.paste_safety.always_confirm_in_protected_env);
    assert!(apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetPasteConfirmMultiline(false),
    ));
    assert!(!settings.paste_safety.confirm_multiline);

    // Visual bell toggle + idempotence
    assert!(settings.visual_bell);
    assert!(apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetVisualBell(false),
    ));
    assert!(!settings.visual_bell);
    assert!(!apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetVisualBell(false),
    ));
    assert!(apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetVisualBell(true),
    ));
    assert!(settings.visual_bell);

    // Audio bell mode + blank custom path sanitization
    assert!(apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::System),
    ));
    assert_eq!(settings.audio_bell, AudioBellMode::System);
    assert!(apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::Custom(PathBuf::from(
            "/tmp/ding.wav",
        ))),
    ));
    assert_eq!(
        settings.audio_bell,
        AudioBellMode::Custom(PathBuf::from("/tmp/ding.wav"))
    );
    assert!(apply_terminal_advanced_action(
        &mut settings,
        &TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::Custom(PathBuf::from("   "))),
    ));
    assert_eq!(settings.audio_bell, AudioBellMode::Off);
}

#[test]
fn terminal_tab_i18n_keys_cover_en_and_zh_cn_cleanly() {
    assert_eq!(
        AppSettingsKey::ClipboardReadPolicyPrompt.resolve(Locale::En),
        "Prompt"
    );
    assert_eq!(
        AppSettingsKey::ClipboardReadPolicyPrompt.resolve(Locale::ZhCn),
        "每次询问"
    );
    assert_eq!(
        AppSettingsKey::paste_safety_lines(1usize).format_static(Locale::En),
        "1 line"
    );
    assert_eq!(
        AppSettingsKey::paste_safety_lines(5usize).format_static(Locale::ZhCn),
        "5 行"
    );
    assert_eq!(
        AppSettingsKey::VisualBellTitle.resolve(Locale::En),
        "Visual Bell"
    );
    assert_eq!(
        AppSettingsKey::VisualBellTitle.resolve(Locale::ZhCn),
        "视觉响铃"
    );
    assert_ne!(AppSettingsKey::VisualBellSubtitle.resolve(Locale::En), "");
    assert_ne!(AppSettingsKey::VisualBellSubtitle.resolve(Locale::ZhCn), "");
}

#[test]
fn show_line_timestamps_action_and_en_zh_i18n_parity() {
    use crate::i18n::AppCmdKey;
    use pawsh_core::Locale;

    let mut cfg = TerminalSettings::default();
    assert!(!cfg.show_line_timestamps);
    assert!(apply_terminal_advanced_action(
        &mut cfg,
        &TerminalAdvancedAction::SetShowLineTimestamps(true),
    ));
    assert!(cfg.show_line_timestamps);
    assert!(!apply_terminal_advanced_action(
        &mut cfg,
        &TerminalAdvancedAction::SetShowLineTimestamps(true),
    ));
    assert!(apply_terminal_advanced_action(
        &mut cfg,
        &TerminalAdvancedAction::SetShowLineTimestamps(false),
    ));
    assert!(!cfg.show_line_timestamps);

    for (en, zh) in [
        (
            AppSettingsKey::ToggleShowLineTimestamps.resolve(Locale::En),
            AppSettingsKey::ToggleShowLineTimestamps.resolve(Locale::ZhCn),
        ),
        (
            AppSettingsKey::ToggleShowLineTimestampsDesc.resolve(Locale::En),
            AppSettingsKey::ToggleShowLineTimestampsDesc.resolve(Locale::ZhCn),
        ),
        (
            AppCmdKey::CoreToggleLineTimestampsTitle.resolve(Locale::En),
            AppCmdKey::CoreToggleLineTimestampsTitle.resolve(Locale::ZhCn),
        ),
        (
            AppCmdKey::CoreToggleLineTimestampsDesc.resolve(Locale::En),
            AppCmdKey::CoreToggleLineTimestampsDesc.resolve(Locale::ZhCn),
        ),
    ] {
        assert_ne!(en.trim(), "");
        assert_ne!(zh.trim(), "");
        assert_ne!(en, zh);
    }
}

#[test]
fn auto_switch_ime_to_english_action_and_en_zh_i18n_parity() {
    use crate::i18n::AppCmdKey;
    use pawsh_core::Locale;

    let mut cfg = TerminalSettings::default();
    assert!(!cfg.auto_switch_ime_to_english);
    assert!(apply_terminal_advanced_action(
        &mut cfg,
        &TerminalAdvancedAction::SetAutoSwitchImeToEnglish(true),
    ));
    assert!(cfg.auto_switch_ime_to_english);
    assert!(!apply_terminal_advanced_action(
        &mut cfg,
        &TerminalAdvancedAction::SetAutoSwitchImeToEnglish(true),
    ));
    assert!(apply_terminal_advanced_action(
        &mut cfg,
        &TerminalAdvancedAction::SetAutoSwitchImeToEnglish(false),
    ));
    assert!(!cfg.auto_switch_ime_to_english);

    for (en, zh) in [
        (
            AppSettingsKey::KeyboardAutoSwitchImeLabel.resolve(Locale::En),
            AppSettingsKey::KeyboardAutoSwitchImeLabel.resolve(Locale::ZhCn),
        ),
        (
            AppSettingsKey::KeyboardAutoSwitchImeDesc.resolve(Locale::En),
            AppSettingsKey::KeyboardAutoSwitchImeDesc.resolve(Locale::ZhCn),
        ),
        (
            AppCmdKey::CoreToggleAutoSwitchImeTitle.resolve(Locale::En),
            AppCmdKey::CoreToggleAutoSwitchImeTitle.resolve(Locale::ZhCn),
        ),
        (
            AppCmdKey::CoreToggleAutoSwitchImeDesc.resolve(Locale::En),
            AppCmdKey::CoreToggleAutoSwitchImeDesc.resolve(Locale::ZhCn),
        ),
    ] {
        assert_ne!(en.trim(), "");
        assert_ne!(zh.trim(), "");
        assert_ne!(en, zh);
    }
}
