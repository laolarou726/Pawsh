use crate::core_settings::TAB_TERMINAL;
use crate::i18n::AppSettingsKey;
use pawsh_components::IconSource;
use pawsh_config::{AudioBellMode, TerminalSettings};
use pawsh_core::{CoreKey, I18nSnapshot};
use pawsh_ui::icons::IconName;

use super::index::{core_tab_bilingual, make_record};
use super::{IndexedSettingRecord, SettingsSearchContext, SettingsSearchKind};

pub(super) fn append_terminal_records(
    ctx: &SettingsSearchContext<'_>,
    i18n: &I18nSnapshot,
    out: &mut Vec<IndexedSettingRecord>,
) {
    // 1. Core Built-in: Terminal tab (13 anchored sections + dynamic fonts & local profiles)
    let term_tab_label = i18n.msg(CoreKey::TabTerminal).into_owned();
    let term_tab_bi = core_tab_bilingual(CoreKey::TabTerminal);
    let term_icon = Some(IconSource::from(IconName::Terminal));
    let push_term = |out: &mut Vec<IndexedSettingRecord>,
                     anchor: &str,
                     section: AppSettingsKey,
                     title: AppSettingsKey,
                     desc: Option<AppSettingsKey>,
                     kws: &[&str]| {
        let kw_vec: Vec<String> = kws.iter().map(|s| (*s).to_string()).collect();
        out.push(make_record(
            SettingsSearchKind::Setting,
            TAB_TERMINAL,
            &term_tab_label,
            term_icon.clone(),
            Some(anchor),
            Some(section.key()),
            title.key(),
            desc.map(pawsh_core::MessageKey::full_key),
            &kw_vec,
            &term_tab_bi,
            i18n,
        ));
    };

    push_term(
        out,
        "language",
        AppSettingsKey::LanguageSection,
        AppSettingsKey::LanguageSection,
        None,
        &[
            "english", "中文", "zh-cn", "locale", "language", "auto", "i18n",
        ],
    );

    let mut profile_kws: Vec<String> = vec![
        AppSettingsKey::ProfilesAutoDefault.key().to_string(),
        AppSettingsKey::ProfilesRefresh.key().to_string(),
        "shell".to_string(),
        "powershell".to_string(),
        "pwsh".to_string(),
        "bash".to_string(),
        "zsh".to_string(),
        "cmd".to_string(),
        "wsl".to_string(),
        AppSettingsKey::ProfileAppearanceCustomize.key().to_string(),
        "profile appearance".to_string(),
        "per-profile".to_string(),
        "background image".to_string(),
    ];
    for prof in &ctx.local_profiles.profiles {
        profile_kws.push(prof.name.clone());
        profile_kws.push(prof.id.clone());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("profiles"),
        Some(AppSettingsKey::ProfilesSection.key()),
        AppSettingsKey::ProfilesSection.key(),
        None,
        &profile_kws,
        &term_tab_bi,
        i18n,
    ));

    let mut wd_kws = vec![
        AppSettingsKey::WorkingDirModeProfileDefault
            .key()
            .to_string(),
        AppSettingsKey::WorkingDirModeReuseCurrent.key().to_string(),
        AppSettingsKey::WorkingDirModeCustom.key().to_string(),
        AppSettingsKey::WorkingDirModeAskEveryTime.key().to_string(),
        AppSettingsKey::WorkingDirCustomLabel.key().to_string(),
        AppSettingsKey::WorkingDirBrowse.key().to_string(),
        "cwd".to_string(),
        "directory".to_string(),
        "folder".to_string(),
    ];
    if let Some(ref wd) = ctx.view.terminal_settings.default_working_dir {
        wd_kws.push(wd.display().to_string());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("working_dir"),
        Some(AppSettingsKey::WorkingDirSection.key()),
        AppSettingsKey::WorkingDirModeLabel.key(),
        Some(AppSettingsKey::WorkingDirModeDescCustom.key()),
        &wd_kws,
        &term_tab_bi,
        i18n,
    ));

    push_term(
        out,
        "shell_integration",
        AppSettingsKey::ShellIntegrationSection,
        AppSettingsKey::ShellIntegrationModeLabel,
        Some(AppSettingsKey::ShellIntegrationModeDescAuto),
        &[
            AppSettingsKey::ShellIntegrationModeAuto.key(),
            AppSettingsKey::ShellIntegrationModeManual.key(),
            AppSettingsKey::ShellIntegrationModeOff.key(),
            AppSettingsKey::ShellIntegrationLegacyLabel.key(),
            AppSettingsKey::ShellIntegrationRemoveBtn.key(),
            "shell_integration",
            "shell integration",
            "osc 133",
            "osc133",
            "osc 7",
            "osc 1337",
            "zdotdir",
            "rcfile",
            "zshrc",
            "bashrc",
            "fish",
            "pwsh",
            "nushell",
        ],
    );

    let mut font_kws: Vec<String> = vec![
        AppSettingsKey::FontGroupIcon.key().to_string(),
        AppSettingsKey::FontGroupMono.key().to_string(),
        AppSettingsKey::FontGroupCjk.key().to_string(),
        AppSettingsKey::FontInputPlaceholder.key().to_string(),
        "nerd font".to_string(),
        "fallback".to_string(),
        "cjk".to_string(),
        "font family".to_string(),
    ];
    for f in ctx.view.terminal_settings.font_chain() {
        font_kws.push(f);
    }
    for &p in TerminalSettings::ICON_FONT_PRESETS {
        font_kws.push(p.to_string());
    }
    for &p in TerminalSettings::ENGLISH_MONO_PRESETS {
        font_kws.push(p.to_string());
    }
    for &p in TerminalSettings::CJK_FONT_PRESETS {
        font_kws.push(p.to_string());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("fonts"),
        Some(AppSettingsKey::FontSection.key()),
        AppSettingsKey::FontSection.key(),
        None,
        &font_kws,
        &term_tab_bi,
        i18n,
    ));

    push_term(
        out,
        "typography",
        AppSettingsKey::FontSection,
        AppSettingsKey::FontSizeSection,
        None,
        &["font size", "zoom", "px", "typography"],
    );
    push_term(
        out,
        "typography",
        AppSettingsKey::FontSection,
        AppSettingsKey::FontLineHeightSection,
        None,
        &["line spacing", "leading"],
    );
    let mut lig_kws = vec![
        AppSettingsKey::FontOpenTypeFeatures.key().to_string(),
        AppSettingsKey::FontFeatureCalt.key().to_string(),
        AppSettingsKey::FontFeatureLiga.key().to_string(),
        AppSettingsKey::FontFeatureSs01.key().to_string(),
        AppSettingsKey::FontFeatureSs02.key().to_string(),
        AppSettingsKey::FontFeatureZero.key().to_string(),
        AppSettingsKey::FontFeatureCv01.key().to_string(),
        AppSettingsKey::FontFeatureDlig.key().to_string(),
        "calt".to_string(),
        "liga".to_string(),
        "ss01".to_string(),
        "ss02".to_string(),
        "zero".to_string(),
        "cv01".to_string(),
        "dlig".to_string(),
        "opentype".to_string(),
    ];
    for feat in &ctx.view.terminal_settings.font_features {
        lig_kws.push(feat.clone());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("typography"),
        Some(AppSettingsKey::FontSection.key()),
        AppSettingsKey::FontLigatures.key(),
        Some(AppSettingsKey::FontOpenTypeFeatures.key()),
        &lig_kws,
        &term_tab_bi,
        i18n,
    ));

    push_term(
        out,
        "cursor",
        AppSettingsKey::CursorSection,
        AppSettingsKey::CursorStyleSection,
        None,
        &[
            AppSettingsKey::CursorShapeBlock.key(),
            AppSettingsKey::CursorShapeBeam.key(),
            AppSettingsKey::CursorShapeUnderline.key(),
            AppSettingsKey::CursorBlinkSection.key(),
            AppSettingsKey::CursorBlinkRateSection.key(),
            "blink",
            "beam",
            "underline",
            "block",
        ],
    );
    push_term(
        out,
        "cursor",
        AppSettingsKey::CursorSection,
        AppSettingsKey::ToggleBoldAsBright,
        None,
        &["ansi", "bold", "bright"],
    );

    #[cfg(target_os = "macos")]
    push_term(
        out,
        "keyboard",
        AppSettingsKey::KeyboardSection,
        AppSettingsKey::KeyboardOptionAsAltLabel,
        Some(AppSettingsKey::KeyboardOptionAsAltDescNone),
        &[
            AppSettingsKey::KeyboardOptionAsAltOff.key(),
            AppSettingsKey::KeyboardOptionAsAltLeft.key(),
            AppSettingsKey::KeyboardOptionAsAltRight.key(),
            AppSettingsKey::KeyboardOptionAsAltBoth.key(),
            AppSettingsKey::KeyboardOptionAsAltDescLeft.key(),
            AppSettingsKey::KeyboardOptionAsAltDescRight.key(),
            AppSettingsKey::KeyboardOptionAsAltDescBoth.key(),
            "option",
            "option_as_alt",
            "meta",
            "alt",
            "macos",
            "keyboard",
            "layout",
            "german",
            "azerty",
            "jis",
            "nordic",
        ],
    );

    push_term(
        out,
        "clipboard",
        AppSettingsKey::ClipboardSection,
        AppSettingsKey::ClipboardRightClickLabel,
        None,
        &[
            AppSettingsKey::ClipboardRightClickContextMenu.key(),
            AppSettingsKey::ClipboardRightClickQuickCopyPaste.key(),
            AppSettingsKey::ClipboardRightClickPaste.key(),
            AppSettingsKey::ClipboardClickMoveCursorLabel.key(),
            AppSettingsKey::ClipboardClickMoveCursorAlt.key(),
            AppSettingsKey::ClipboardClickMoveCursorOption.key(),
            AppSettingsKey::ClipboardClickMoveCursorClick.key(),
            "mouse",
            "right click",
        ],
    );
    push_term(
        out,
        "clipboard",
        AppSettingsKey::ClipboardSection,
        AppSettingsKey::ClipboardMiddleClickLabel,
        None,
        &[
            AppSettingsKey::ClipboardMiddleClickOff.key(),
            AppSettingsKey::ClipboardMiddleClickPaste.key(),
            AppSettingsKey::ClipboardMiddleClickContextMenu.key(),
            "mouse",
            "middle click",
            "middle click paste",
            "context menu",
            "鼠标中键粘贴",
            "中键",
        ],
    );
    push_term(
        out,
        "clipboard",
        AppSettingsKey::ClipboardSection,
        AppSettingsKey::ToggleCopyOnSelect,
        None,
        &[
            AppSettingsKey::ToggleSmartCtrlC.key(),
            AppSettingsKey::ToggleSmartCtrlCDesc.key(),
            AppSettingsKey::ToggleCtrlVPaste.key(),
            "sigint",
            "ctrl+c",
            "ctrl+v",
        ],
    );
    push_term(
        out,
        "clipboard",
        AppSettingsKey::ClipboardSection,
        AppSettingsKey::ToggleOsc52Clipboard,
        None,
        &[
            AppSettingsKey::ClipboardReadPolicyLabel.key(),
            AppSettingsKey::ClipboardReadPolicyDisabled.key(),
            AppSettingsKey::ClipboardReadPolicyPrompt.key(),
            AppSettingsKey::ClipboardReadPolicyAllow.key(),
            "osc52",
            "osc 52",
            "clipboard read",
            "clipboard write",
        ],
    );

    push_term(
        out,
        "paste_safety",
        AppSettingsKey::PasteSafetySection,
        AppSettingsKey::PasteSafetyConfirmMultiline,
        None,
        &[
            AppSettingsKey::PasteSafetyThresholdLabel.key(),
            AppSettingsKey::PasteSafetySkipBracketed.key(),
            AppSettingsKey::PasteSafetyAlwaysProtected.key(),
            "bracketed paste",
            "multiline",
            "paste safety",
        ],
    );

    push_term(
        out,
        "audio_bell",
        AppSettingsKey::AudioBellSection,
        AppSettingsKey::VisualBellTitle,
        Some(AppSettingsKey::VisualBellSubtitle),
        &[
            "visual bell",
            "flash",
            "bell",
            "bel",
            "视觉响铃",
            "闪烁",
            "响铃",
        ],
    );

    let mut bell_kws = vec![
        AppSettingsKey::VisualBellTitle.key().to_string(),
        AppSettingsKey::AudioBellModeLabel.key().to_string(),
        AppSettingsKey::AudioBellModeOff.key().to_string(),
        AppSettingsKey::AudioBellModeSystem.key().to_string(),
        AppSettingsKey::AudioBellModeCustom.key().to_string(),
        AppSettingsKey::AudioBellCustomFile.key().to_string(),
        "bell".to_string(),
        "visual bell".to_string(),
        "flash".to_string(),
        "sound".to_string(),
        "wav".to_string(),
        "beep".to_string(),
    ];
    if let AudioBellMode::Custom(ref p) = ctx.view.terminal_settings.audio_bell {
        bell_kws.push(p.display().to_string());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("audio_bell"),
        Some(AppSettingsKey::AudioBellSection.key()),
        AppSettingsKey::AudioBellSection.key(),
        None,
        &bell_kws,
        &term_tab_bi,
        i18n,
    ));

    push_term(
        out,
        "window_title",
        AppSettingsKey::WindowSection,
        AppSettingsKey::WindowCloseBehaviorLabel,
        None,
        &[
            AppSettingsKey::WindowCloseBehaviorConfirm.key(),
            AppSettingsKey::WindowCloseBehaviorExitNow.key(),
            AppSettingsKey::ToggleShowRunningCommandInTitle.key(),
            "close confirmation",
            "window title",
        ],
    );

    push_term(
        out,
        "scrollback",
        AppSettingsKey::ScrollbackSection,
        AppSettingsKey::ScrollbackSection,
        None,
        &["history", "buffer", "lines", "scrollback"],
    );

    push_term(
        out,
        "history",
        AppSettingsKey::HistorySection,
        AppSettingsKey::HistoryEnabledTitle,
        Some(AppSettingsKey::HistoryEnabledSubtitle),
        &[
            AppSettingsKey::HistoryGhostTextTitle.key(),
            AppSettingsKey::HistoryGhostTextSubtitle.key(),
            AppSettingsKey::HistoryCtrlRModeTitle.key(),
            AppSettingsKey::HistoryCtrlRModeIntercept.key(),
            AppSettingsKey::HistoryCtrlRModeOff.key(),
            AppSettingsKey::HistoryIgnoreSpaceTitle.key(),
            AppSettingsKey::HistoryMaxEntriesTitle.key(),
            AppSettingsKey::HistoryExcludeTitle.key(),
            AppSettingsKey::HistoryClearTitle.key(),
            "command history",
            "ghost text",
            "ctrl+r",
            "autosuggestion",
            "exclude regex",
            "clear history",
        ],
    );
    push_term(
        out,
        "emulation",
        AppSettingsKey::EmulationSection,
        AppSettingsKey::TerminalTermTitle,
        Some(AppSettingsKey::TerminalTermDesc),
        &[
            "term",
            "terminfo",
            "pawsh",
            "xterm-256color",
            "xterm-direct",
            "ssh",
            "终端类型",
        ],
    );
    push_term(
        out,
        "emulation",
        AppSettingsKey::EmulationSection,
        AppSettingsKey::WordSeparatorsTitle,
        Some(AppSettingsKey::WordSeparatorsDesc),
        &["word", "separators", "double click", "selection", "分词符"],
    );
    push_term(
        out,
        "emulation",
        AppSettingsKey::EmulationSection,
        AppSettingsKey::AmbiguousWidthTitle,
        Some(AppSettingsKey::AmbiguousWidthDesc),
        &[
            AppSettingsKey::AmbiguousWidthNarrow.key(),
            AppSettingsKey::AmbiguousWidthWide.key(),
            "ambiguous",
            "east asian",
            "cjk",
            "unicode",
            "width",
            "模糊宽度",
        ],
    );
    push_term(
        out,
        "emulation",
        AppSettingsKey::EmulationSection,
        AppSettingsKey::MinimumContrastTitle,
        Some(AppSettingsKey::MinimumContrastDesc),
        &[
            AppSettingsKey::MinimumContrastOff.key(),
            AppSettingsKey::MinimumContrastAa.key(),
            AppSettingsKey::MinimumContrastAaa.key(),
            "contrast",
            "wcag",
            "aa",
            "aaa",
            "readability",
            "对比度",
        ],
    );
    push_term(
        out,
        "emulation",
        AppSettingsKey::EmulationSection,
        AppSettingsKey::ExperimentalBidiTitle,
        Some(AppSettingsKey::ExperimentalBidiDesc),
        &[
            "bidi",
            "rtl",
            "hebrew",
            "arabic",
            "bidirectional",
            "双向文本",
        ],
    );

    let mut log_kws = vec![
        AppSettingsKey::LoggingEnabled.key().to_string(),
        AppSettingsKey::LoggingLevelError.key().to_string(),
        AppSettingsKey::LoggingLevelWarn.key().to_string(),
        AppSettingsKey::LoggingLevelInfo.key().to_string(),
        AppSettingsKey::LoggingLevelDebug.key().to_string(),
        AppSettingsKey::LoggingLevelTrace.key().to_string(),
        AppSettingsKey::LoggingDirLabel.key().to_string(),
        AppSettingsKey::LoggingDirBrowse.key().to_string(),
        AppSettingsKey::LoggingDirReset.key().to_string(),
        "logs".to_string(),
        "tracing".to_string(),
        "debug".to_string(),
        ctx.log_dir.display().to_string(),
    ];
    if let Some(ref custom_dir) = ctx.log_config.log_dir {
        log_kws.push(custom_dir.display().to_string());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("logging"),
        Some(AppSettingsKey::LoggingSection.key()),
        AppSettingsKey::LoggingEnabled.key(),
        Some(AppSettingsKey::LoggingDirLabel.key()),
        &log_kws,
        &term_tab_bi,
        i18n,
    ));

    push_term(
        out,
        "oobe",
        AppSettingsKey::OobeSection,
        AppSettingsKey::OobeRunBtn,
        None,
        &["oobe", "setup wizard", "onboarding", "first run"],
    );
}
