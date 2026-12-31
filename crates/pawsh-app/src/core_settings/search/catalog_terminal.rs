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

    let mut profile_kws: Vec<String> = vec![
        AppSettingsKey::ProfilesAutoDefault.key().to_string(),
        AppSettingsKey::ProfilesRefresh.key().to_string(),
        "shell".to_string(),
        "powershell".to_string(),
        "pwsh".to_string(),
        "bash".to_string(),
        "zsh".to_string(),
        "fish".to_string(),
        "cmd".to_string(),
        "wsl".to_string(),
        AppSettingsKey::ProfileAppearanceCustomize.key().to_string(),
        "profile appearance".to_string(),
        "per-profile".to_string(),
        "background image".to_string(),
        "默认配置".to_string(),
        "默认终端".to_string(),
        "背景图".to_string(),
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
        "startup directory".to_string(),
        "工作目录".to_string(),
        "起始目录".to_string(),
        "文件夹".to_string(),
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
            "shell 集成",
            "自动集成",
            "legacy cleanup",
            "prompt marks",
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
        "字体".to_string(),
        "等宽字体".to_string(),
        "中文字体".to_string(),
        "回退字体".to_string(),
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
        AppSettingsKey::FontTypographySection,
        AppSettingsKey::FontSizeSection,
        None,
        &[
            "font size",
            "zoom",
            "px",
            "pt",
            "typography",
            "字号",
            "字体大小",
        ],
    );
    push_term(
        out,
        "typography",
        AppSettingsKey::FontTypographySection,
        AppSettingsKey::FontLineHeightSection,
        None,
        &["line spacing", "leading", "line height", "行高", "行距"],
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
        "ligature".to_string(),
        "连字".to_string(),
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
        Some(AppSettingsKey::FontTypographySection.key()),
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
            "cursor shape",
            "beam",
            "underline",
            "block",
            "光标样式",
            "光标形状",
        ],
    );
    push_term(
        out,
        "cursor",
        AppSettingsKey::CursorSection,
        AppSettingsKey::CursorBlinkSection,
        Some(AppSettingsKey::CursorBlinkRateSection),
        &[
            AppSettingsKey::CursorBlinkRateSection.key(),
            "blink",
            "blink rate",
            "cursor blink",
            "ms",
            "光标闪烁",
            "闪烁频率",
        ],
    );
    push_term(
        out,
        "output_display",
        AppSettingsKey::OutputDisplaySection,
        AppSettingsKey::ToggleBoldAsBright,
        None,
        &["ansi", "bold", "bright", "粗体", "高亮"],
    );
    push_term(
        out,
        "output_display",
        AppSettingsKey::OutputDisplaySection,
        AppSettingsKey::ToggleShowLineTimestamps,
        Some(AppSettingsKey::ToggleShowLineTimestampsDesc),
        &[
            "timestamp",
            "timestamps",
            "line timestamps",
            "output timestamps",
            "gutter",
            "time",
            "clock",
            "local",
            "remote",
            "ssh",
            "时间戳",
            "行时间戳",
            "输出时间戳",
            "左侧时间戳",
        ],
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
        "keyboard",
        AppSettingsKey::KeyboardSection,
        AppSettingsKey::KeyboardAutoSwitchImeLabel,
        Some(AppSettingsKey::KeyboardAutoSwitchImeDesc),
        &[
            "ime",
            "input method",
            "english",
            "en",
            "ascii",
            "auto switch",
            "switch ime",
            "cjk",
            "pinyin",
            "chinese",
            "japanese",
            "korean",
            "keyboard",
            "focus",
            "terminal",
            "输入法",
            "自动切换",
            "英文",
            "英文输入法",
            "中文",
            "拼音",
            "中英文",
            "键盘",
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
            "mouse",
            "right click",
            "context menu",
            "右键",
            "右键粘贴",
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
        AppSettingsKey::ClipboardClickMoveCursorLabel,
        None,
        &[
            AppSettingsKey::ClipboardClickMoveCursorAlt.key(),
            AppSettingsKey::ClipboardClickMoveCursorOption.key(),
            AppSettingsKey::ClipboardClickMoveCursorClick.key(),
            "click to move cursor",
            "alt+click",
            "option+click",
            "mouse",
            "点击移动光标",
        ],
    );
    push_term(
        out,
        "clipboard",
        AppSettingsKey::ClipboardSection,
        AppSettingsKey::ToggleCopyOnSelect,
        None,
        &["copy on select", "selection", "auto copy", "选中即复制"],
    );
    push_term(
        out,
        "clipboard",
        AppSettingsKey::ClipboardSection,
        AppSettingsKey::ToggleSmartCtrlC,
        Some(AppSettingsKey::ToggleSmartCtrlCDesc),
        &["sigint", "ctrl+c", "smart copy", "interrupt", "智能复制"],
    );
    push_term(
        out,
        "clipboard",
        AppSettingsKey::ClipboardSection,
        AppSettingsKey::ToggleCtrlVPaste,
        None,
        &["ctrl+v", "paste", "粘贴"],
    );
    push_term(
        out,
        "clipboard",
        AppSettingsKey::ClipboardSection,
        AppSettingsKey::ToggleOsc52Clipboard,
        None,
        &[
            "osc52",
            "osc 52",
            "clipboard write",
            "tmux",
            "vim",
            "远程剪贴板",
        ],
    );
    push_term(
        out,
        "clipboard",
        AppSettingsKey::ClipboardSection,
        AppSettingsKey::ClipboardReadPolicyLabel,
        None,
        &[
            AppSettingsKey::ClipboardReadPolicyDisabled.key(),
            AppSettingsKey::ClipboardReadPolicyPrompt.key(),
            AppSettingsKey::ClipboardReadPolicyAllow.key(),
            "osc52",
            "osc 52",
            "clipboard read",
            "security",
            "剪贴板读取",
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
            "多行粘贴",
            "粘贴保护",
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
        AppSettingsKey::ToggleShowRunningCommandInTitle,
        None,
        &[
            "window title",
            "session title",
            "running command",
            "process",
            "窗口标题",
            "会话标题",
        ],
    );

    push_term(
        out,
        "scrollback",
        AppSettingsKey::ScrollbackSection,
        AppSettingsKey::ScrollbackSection,
        None,
        &["history", "buffer", "lines", "scrollback", "回滚", "缓冲区"],
    );

    push_term(
        out,
        "history",
        AppSettingsKey::HistorySection,
        AppSettingsKey::HistoryEnabledTitle,
        Some(AppSettingsKey::HistoryEnabledSubtitle),
        &["command history", "命令历史", "历史记录"],
    );
    push_term(
        out,
        "history",
        AppSettingsKey::HistorySection,
        AppSettingsKey::HistoryGhostTextTitle,
        Some(AppSettingsKey::HistoryGhostTextSubtitle),
        &[
            "ghost text",
            "autosuggestion",
            "inline suggestion",
            "autocomplete",
            "幽灵文本",
            "行内建议",
        ],
    );
    push_term(
        out,
        "history",
        AppSettingsKey::HistorySection,
        AppSettingsKey::HistoryCtrlRModeTitle,
        Some(AppSettingsKey::HistoryCtrlRModeSubtitle),
        &[
            AppSettingsKey::HistoryCtrlRModeIntercept.key(),
            AppSettingsKey::HistoryCtrlRModeOff.key(),
            "ctrl+r",
            "reverse search",
            "history search",
            "反向搜索",
        ],
    );
    push_term(
        out,
        "history",
        AppSettingsKey::HistorySection,
        AppSettingsKey::HistoryIgnoreSpaceTitle,
        Some(AppSettingsKey::HistoryIgnoreSpaceSubtitle),
        &["ignore space", "leading space", "private", "secret", "空格"],
    );
    push_term(
        out,
        "history",
        AppSettingsKey::HistorySection,
        AppSettingsKey::HistoryMaxEntriesTitle,
        Some(AppSettingsKey::HistoryMaxEntriesSubtitle),
        &["max entries", "retention", "limit", "历史上限"],
    );
    push_term(
        out,
        "history",
        AppSettingsKey::HistorySection,
        AppSettingsKey::HistoryExcludeTitle,
        Some(AppSettingsKey::HistoryExcludeSubtitle),
        &[
            "exclude regex",
            "filter",
            "password",
            "token",
            "secret",
            "排除正则",
        ],
    );
    push_term(
        out,
        "history",
        AppSettingsKey::HistorySection,
        AppSettingsKey::HistoryClearTitle,
        None,
        &[
            AppSettingsKey::HistoryClearButton.key(),
            "clear history",
            "purge",
            "清空历史",
        ],
    );

    let mut term_var_kws: Vec<String> = vec![
        "term".to_string(),
        "terminfo".to_string(),
        "pawsh".to_string(),
        "xterm-256color".to_string(),
        "xterm-direct".to_string(),
        "ssh".to_string(),
        "终端类型".to_string(),
    ];
    if !ctx.view.terminal_settings.term.trim().is_empty() {
        term_var_kws.push(ctx.view.terminal_settings.term.clone());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("emulation"),
        Some(AppSettingsKey::EmulationSection.key()),
        AppSettingsKey::TerminalTermTitle.key(),
        Some(AppSettingsKey::TerminalTermDesc.key()),
        &term_var_kws,
        &term_tab_bi,
        i18n,
    ));

    let mut word_sep_kws: Vec<String> = vec![
        "word".to_string(),
        "separators".to_string(),
        "double click".to_string(),
        "selection".to_string(),
        "分词符".to_string(),
    ];
    if !ctx.view.terminal_settings.word_separators.is_empty() {
        word_sep_kws.push(ctx.view.terminal_settings.word_separators.clone());
    }
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("emulation"),
        Some(AppSettingsKey::EmulationSection.key()),
        AppSettingsKey::WordSeparatorsTitle.key(),
        Some(AppSettingsKey::WordSeparatorsDesc.key()),
        &word_sep_kws,
        &term_tab_bi,
        i18n,
    ));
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
        "logs".to_string(),
        "log level".to_string(),
        "tracing".to_string(),
        "debug".to_string(),
        "日志".to_string(),
        "日志级别".to_string(),
        "诊断".to_string(),
    ];
    let mut log_dir_kws = vec![
        AppSettingsKey::LoggingDirBrowse.key().to_string(),
        AppSettingsKey::LoggingDirReset.key().to_string(),
        "log directory".to_string(),
        "log folder".to_string(),
        "日志目录".to_string(),
        "日志路径".to_string(),
        ctx.log_dir.display().to_string(),
    ];
    if let Some(ref custom_dir) = ctx.log_config.log_dir {
        let p = custom_dir.display().to_string();
        log_kws.push(p.clone());
        log_dir_kws.push(p);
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
    out.push(make_record(
        SettingsSearchKind::Setting,
        TAB_TERMINAL,
        &term_tab_label,
        term_icon.clone(),
        Some("logging"),
        Some(AppSettingsKey::LoggingSection.key()),
        AppSettingsKey::LoggingDirLabel.key(),
        None,
        &log_dir_kws,
        &term_tab_bi,
        i18n,
    ));

    push_term(
        out,
        "oobe",
        AppSettingsKey::OobeSection,
        AppSettingsKey::OobeRunBtn,
        Some(AppSettingsKey::OobeDesc),
        &[
            "oobe",
            "setup wizard",
            "onboarding",
            "first run",
            "初始向导",
            "引导",
            "设置向导",
        ],
    );
}
