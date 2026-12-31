use crate::core_settings::{
    TAB_ABOUT, TAB_AI_MCP, TAB_KEYBINDINGS, TAB_PLUGINS, TAB_WORKSPACE,
    classify_settings_tab_group, keybindings_tab,
};
use crate::i18n::{
    AppSettingsKey, classify_plugin_category, localized_plugin_desc, localized_plugin_name,
    plugin_meta,
};
use crate::updater::UpdateStatus;
use pawsh_components::{IconSource, Tone};
use pawsh_core::{CoreKey, I18nSnapshot, Locale};
use pawsh_plugin_api::{PluginState, SettingsSearchItem, SettingsTabDescriptor};
use pawsh_ui::icons::IconName;
use rustc_hash::FxHashMap;

use super::index::{core_tab_bilingual, make_record, resolve_bilingual};
use super::{IndexedSettingRecord, SettingsSearchContext, SettingsSearchKind};

pub(super) fn append_core_and_plugin_records(
    ctx: &SettingsSearchContext<'_>,
    i18n: &I18nSnapshot,
    out: &mut Vec<IndexedSettingRecord>,
) {
    // 2. Core Built-in: Workspace & Window tab (6 anchored sections)
    let ws_tab_label = i18n.msg(AppSettingsKey::TabWorkspace).into_owned();
    let ws_tab_bi = core_tab_bilingual(AppSettingsKey::TabWorkspace);
    let ws_icon = Some(IconSource::from(IconName::AppWindow));
    let push_ws = |out: &mut Vec<IndexedSettingRecord>,
                   anchor: &str,
                   section: AppSettingsKey,
                   title: AppSettingsKey,
                   desc: Option<AppSettingsKey>,
                   kws: &[&str]| {
        let kw_vec: Vec<String> = kws.iter().map(|s| (*s).to_string()).collect();
        out.push(make_record(
            SettingsSearchKind::Setting,
            TAB_WORKSPACE,
            &ws_tab_label,
            ws_icon.clone(),
            Some(anchor),
            Some(section.key()),
            title.key(),
            desc.map(pawsh_core::MessageKey::full_key),
            &kw_vec,
            &ws_tab_bi,
            i18n,
        ));
    };

    push_ws(
        out,
        "language",
        AppSettingsKey::LanguageSection,
        AppSettingsKey::LanguageSection,
        None,
        &[
            "english",
            "中文",
            "简体中文",
            "语言",
            "界面语言",
            "zh-cn",
            "locale",
            "language",
            "auto",
            "i18n",
            "translation",
        ],
    );
    push_ws(
        out,
        "ui_scale",
        AppSettingsKey::WorkspaceSectionUiScale,
        AppSettingsKey::WorkspaceUiScaleTitle,
        Some(AppSettingsKey::WorkspaceUiScaleDesc),
        &[
            "dpi",
            "scale",
            "zoom",
            "75%",
            "100%",
            "125%",
            "150%",
            "200%",
            "界面缩放",
            "缩放比例",
        ],
    );
    push_ws(
        out,
        "ui_scale",
        AppSettingsKey::WorkspaceSectionUiScale,
        AppSettingsKey::WorkspaceUiDensityTitle,
        Some(AppSettingsKey::WorkspaceUiDensityDesc),
        &[
            AppSettingsKey::WorkspaceUiDensityComfortable.key(),
            AppSettingsKey::WorkspaceUiDensityCompact.key(),
            "compact",
            "comfortable",
            "density",
            "ui style",
            "chrome",
            "紧凑",
            "标准",
            "紧凑模式",
            "界面风格",
        ],
    );
    push_ws(
        out,
        "ui_scale",
        AppSettingsKey::WorkspaceSectionUiScale,
        AppSettingsKey::WorkspaceSettingsLayoutTitle,
        Some(AppSettingsKey::WorkspaceSettingsLayoutDesc),
        &[
            AppSettingsKey::PrefsLayoutModeFlat.key(),
            AppSettingsKey::PrefsLayoutModeSubMenu.key(),
            "flat",
            "sub-menu",
            "submenu",
            "settings layout",
            "macos",
            "system preferences",
            "system settings",
            "navigation",
            "drill-down",
            "平铺",
            "子菜单",
            "二级菜单",
            "设置布局",
            "导航",
        ],
    );
    let mut tb_keywords: Vec<&str> = vec![
        AppSettingsKey::WorkspaceTitlebarButtonsLeftTitle.key(),
        AppSettingsKey::WorkspaceTitlebarButtonsRightTitle.key(),
        AppSettingsKey::WorkspaceTitlebarButtonsShowAll.key(),
        "titlebar",
        "toolbar",
        "button",
        "hide",
        "show",
        "top bar",
        "标题栏",
        "工具栏",
        "按钮",
        "隐藏",
        "显示",
        "顶栏",
    ];
    let all_tb_buttons = crate::workbench::titlebar::all_titlebar_buttons(ctx.ui_extensions);
    for btn in &all_tb_buttons {
        tb_keywords.push(btn.label.as_str());
    }
    push_ws(
        out,
        "titlebar_buttons",
        AppSettingsKey::WorkspaceSectionTitlebarButtons,
        AppSettingsKey::WorkspaceTitlebarButtonsSearchTitle,
        Some(AppSettingsKey::WorkspaceTitlebarButtonsDesc),
        &tb_keywords,
    );
    let dockable_panels = ctx.ui_extensions.dockable_side_panels();
    if !dockable_panels.is_empty() {
        let mut dock_keywords: Vec<String> = vec![
            AppSettingsKey::WorkspacePanelDockLeft.key().to_string(),
            AppSettingsKey::WorkspacePanelDockRight.key().to_string(),
            AppSettingsKey::WorkspacePanelPositionsReset
                .key()
                .to_string(),
            "side panel".to_string(),
            "sidebar".to_string(),
            "drawer".to_string(),
            "dock".to_string(),
            "left".to_string(),
            "right".to_string(),
            "position".to_string(),
            "侧边栏".to_string(),
            "停靠".to_string(),
            "左侧".to_string(),
            "右侧".to_string(),
            "位置".to_string(),
        ];
        for panel in dockable_panels {
            let pid = panel.plugin_id.as_str();
            dock_keywords.push(pid.to_string());
            if let Some(meta) = plugin_meta(pid) {
                dock_keywords.push(meta.name_en.to_string());
                dock_keywords.push(meta.name_zh_cn.to_string());
            }
        }
        out.push(make_record(
            SettingsSearchKind::Setting,
            TAB_WORKSPACE,
            &ws_tab_label,
            ws_icon.clone(),
            Some("panel_positions"),
            Some(AppSettingsKey::WorkspaceSectionPanelPositions.key()),
            AppSettingsKey::WorkspacePanelPositionsSearchTitle.key(),
            Some(AppSettingsKey::WorkspacePanelPositionsDesc.key()),
            &dock_keywords,
            &ws_tab_bi,
            i18n,
        ));
    }
    push_ws(
        out,
        "workspace_restore",
        AppSettingsKey::WorkspaceSectionSession,
        AppSettingsKey::WorkspaceRestoreTitle,
        None,
        &["restore", "session", "恢复工作区", "会话恢复"],
    );
    push_ws(
        out,
        "workspace_restore",
        AppSettingsKey::WorkspaceSectionSession,
        AppSettingsKey::WorkspaceRestoreBoundsTitle,
        None,
        &[
            "window bounds",
            "window position",
            "restore bounds",
            "窗口位置",
        ],
    );
    push_ws(
        out,
        "workspace_restore",
        AppSettingsKey::WorkspaceSectionSession,
        AppSettingsKey::WorkspacePersistScrollbackTitle,
        Some(AppSettingsKey::WorkspacePersistScrollbackDesc),
        &[
            AppSettingsKey::WorkspaceScrollbackMaxLinesTitle.key(),
            "persist",
            "disk cache",
            "reopen",
            "持久化",
            "重启保留",
        ],
    );
    push_ws(
        out,
        "workspace_restore",
        AppSettingsKey::WorkspaceSectionSession,
        AppSettingsKey::WorkspaceEncryptScrollbackTitle,
        Some(AppSettingsKey::WorkspaceEncryptScrollbackDesc),
        &["encrypt", "keychain", "security", "加密", "钥匙串"],
    );
    push_ws(
        out,
        "workspace_restore",
        AppSettingsKey::WorkspaceSectionSession,
        AppSettingsKey::WorkspaceClosedHistoryTitle,
        None,
        &[
            "closed tabs",
            "reopen",
            "ctrl+shift+t",
            "已关闭标签",
            "恢复标签",
        ],
    );
    push_ws(
        out,
        "startup_size",
        AppSettingsKey::WorkspaceSectionStartupSize,
        AppSettingsKey::WorkspaceStartupSizeModeLabel,
        None,
        &[
            AppSettingsKey::WorkspaceStartupSizeModeRemember.key(),
            AppSettingsKey::WorkspaceStartupSizeModeCustom.key(),
            AppSettingsKey::WorkspaceStartupSizeModeMaximized.key(),
            AppSettingsKey::WorkspaceStartupSizeDimensionsLabel.key(),
            "width",
            "height",
            "maximized",
            "window size",
            "启动大小",
            "窗口尺寸",
            "最大化",
        ],
    );
    push_ws(
        out,
        "window_modes",
        AppSettingsKey::WorkspaceSectionWindow,
        AppSettingsKey::WorkspaceActiveSessionsDisplayTitle,
        None,
        &[
            AppSettingsKey::WorkspaceActiveSessionsTopTab.key(),
            AppSettingsKey::WorkspaceActiveSessionsLeftList.key(),
            AppSettingsKey::WorkspaceActiveSessionsBoth.key(),
            "active sessions",
            "tab bar",
            "left list",
            "标签栏",
            "侧边会话列表",
        ],
    );
    push_ws(
        out,
        "window_modes",
        AppSettingsKey::WorkspaceSectionWindow,
        AppSettingsKey::WindowCloseBehaviorLabel,
        None,
        &[
            AppSettingsKey::WindowCloseBehaviorConfirm.key(),
            AppSettingsKey::WindowCloseBehaviorExitNow.key(),
            "close confirmation",
            "exit",
            "关闭确认",
            "退出确认",
        ],
    );
    push_ws(
        out,
        "window_modes",
        AppSettingsKey::WorkspaceSectionWindow,
        AppSettingsKey::WorkspaceAlwaysOnTopTitle,
        None,
        &["pin window", "always on top", "置顶", "窗口置顶"],
    );
    push_ws(
        out,
        "window_modes",
        AppSettingsKey::WorkspaceSectionWindow,
        AppSettingsKey::WorkspaceMinimizeToTrayTitle,
        None,
        &[
            "tray",
            "system tray",
            "minimize to tray",
            "托盘",
            "最小化到托盘",
        ],
    );
    push_ws(
        out,
        "quake_visor",
        AppSettingsKey::WorkspaceSectionQuake,
        AppSettingsKey::WorkspaceQuakeEnabledTitle,
        Some(AppSettingsKey::WorkspaceQuakeEnabledSubtitle),
        &[
            AppSettingsKey::WorkspaceQuakeEdgeLabel.key(),
            AppSettingsKey::WorkspaceQuakeEdgeTop.key(),
            AppSettingsKey::WorkspaceQuakeEdgeBottom.key(),
            AppSettingsKey::WorkspaceQuakeEdgeLeft.key(),
            AppSettingsKey::WorkspaceQuakeEdgeRight.key(),
            AppSettingsKey::WorkspaceQuakeHeightLabel.key(),
            AppSettingsKey::WorkspaceQuakeWidthLabel.key(),
            AppSettingsKey::WorkspaceQuakeMarginLabel.key(),
            AppSettingsKey::WorkspaceQuakeMonitorLabel.key(),
            AppSettingsKey::WorkspaceQuakeMonitorActive.key(),
            AppSettingsKey::WorkspaceQuakeMonitorPrimary.key(),
            "quake",
            "visor",
            "drop-down",
            "dropdown",
            "hotkey",
            "ctrl+`",
            "下拉",
            "下拉终端",
        ],
    );
    push_ws(
        out,
        "quake_visor",
        AppSettingsKey::WorkspaceSectionQuake,
        AppSettingsKey::WorkspaceQuakeHideOnBlurTitle,
        None,
        &["quake", "hide on blur", "auto hide", "失焦隐藏"],
    );
    #[cfg(target_os = "macos")]
    push_ws(
        out,
        "quake_visor",
        AppSettingsKey::WorkspaceSectionQuake,
        AppSettingsKey::WorkspaceQuakeHideDockIconTitle,
        Some(AppSettingsKey::WorkspaceQuakeHideDockIconDesc),
        &[
            "quake",
            "dock",
            "hide dock",
            "dock icon",
            "accessory",
            "cmd+tab",
            "fullscreen",
            "macos",
            "程序坞",
            "隐藏程序坞",
            "隐藏图标",
        ],
    );
    push_ws(
        out,
        "quake_layout",
        AppSettingsKey::WorkspaceSectionQuakeLayout,
        AppSettingsKey::WorkspaceQuakePresetLabel,
        None,
        &[
            AppSettingsKey::WorkspaceQuakePresetStandard.key(),
            AppSettingsKey::WorkspaceQuakePresetBottomTabs.key(),
            AppSettingsKey::WorkspaceQuakePresetMinimal.key(),
            AppSettingsKey::WorkspaceQuakePresetZen.key(),
            AppSettingsKey::WorkspaceQuakeSwapBarsTitle.key(),
            AppSettingsKey::WorkspaceQuakeCompactBarsTitle.key(),
            AppSettingsKey::WorkspaceQuakeTabBarLabel.key(),
            AppSettingsKey::WorkspaceQuakeStatusBarLabel.key(),
            AppSettingsKey::WorkspaceQuakeHideWinControlsTitle.key(),
            AppSettingsKey::WorkspaceQuakeHideToolbarTitle.key(),
            AppSettingsKey::WorkspaceQuakeHideSidebarsTitle.key(),
            AppSettingsKey::WorkspaceQuakeHideAccessoryBarsTitle.key(),
            "zen",
            "compact",
            "quake layout",
            "下拉布局",
            "禅模式",
        ],
    );
    // Pawsh MCP Server routes to the AI Assistant plugin ("ai" -> "agent_mcp") when active,
    // or Core's fallback "ai_mcp" ("mcp_server") tab when `pawsh.ai` is disabled / pure-Core.
    let mcp_kws: Vec<String> = [
        "mcp",
        "mcp server",
        "pawsh mcp",
        "ipc",
        "agent",
        "claude",
        "cursor",
        "list_sessions",
        "read_scrollback",
        "send_text",
        "外部智能体",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let plugin_items: Vec<SettingsSearchItem> = ctx.ui_extensions.settings_search_items(ctx.view);
    if let Some(ai_tab) = ctx
        .ui_extensions
        .settings_tabs()
        .iter()
        .find(|t| t.id == "ai")
    {
        // When `pawsh-plugin-ai` already registers its own Pawsh MCP Server search item under
        // `("ai", Some("agent_mcp"))`, avoid emitting a second Core duplicate for the same toggle.
        let ai_plugin_indexes_pawsh_mcp = plugin_items.iter().any(|item| {
            item.tab_id == "ai"
                && item.anchor_id.as_deref() == Some("agent_mcp")
                && (item
                    .keywords
                    .iter()
                    .any(|kw| kw.eq_ignore_ascii_case("pawsh mcp"))
                    || item.title.to_ascii_lowercase().contains("pawsh_mcp")
                    || item.title.to_ascii_lowercase().contains("pawsh mcp"))
        });
        if !ai_plugin_indexes_pawsh_mcp {
            let (ai_label, ai_bi) = resolve_bilingual(&ai_tab.label, i18n);
            let ai_icon = ai_tab
                .icon_path
                .as_ref()
                .map(|p| IconSource::from(p.clone()))
                .or_else(|| Some(IconSource::from(IconName::Sparkles)));
            out.push(make_record(
                SettingsSearchKind::Setting,
                "ai",
                &ai_label,
                ai_icon,
                Some("agent_mcp"),
                Some(AppSettingsKey::WorkspaceSectionMcpServer.key()),
                AppSettingsKey::WorkspaceMcpServerEnabledTitle.key(),
                Some(AppSettingsKey::WorkspaceMcpServerEnabledDesc.key()),
                &mcp_kws,
                &ai_bi,
                i18n,
            ));
        }
    } else {
        let ai_mcp_label = i18n.msg(AppSettingsKey::TabAiMcp).into_owned();
        let ai_mcp_bi = core_tab_bilingual(AppSettingsKey::TabAiMcp);
        let ai_mcp_icon = Some(IconSource::from(IconName::Sparkles));
        let mut overview = make_record(
            SettingsSearchKind::Setting,
            TAB_AI_MCP,
            &ai_mcp_label,
            ai_mcp_icon.clone(),
            None,
            Some(AppSettingsKey::PrefsGroupAiAgents.key()),
            AppSettingsKey::TabAiMcp.key(),
            Some(AppSettingsKey::TabDescAiMcp.key()),
            &mcp_kws,
            &ai_mcp_bi,
            i18n,
        );
        overview.is_tab_overview = true;
        out.push(overview);
        out.push(make_record(
            SettingsSearchKind::Setting,
            TAB_AI_MCP,
            &ai_mcp_label,
            ai_mcp_icon,
            Some("mcp_server"),
            Some(AppSettingsKey::WorkspaceSectionMcpServer.key()),
            AppSettingsKey::WorkspaceMcpServerEnabledTitle.key(),
            Some(AppSettingsKey::WorkspaceMcpServerEnabledDesc.key()),
            &mcp_kws,
            &ai_mcp_bi,
            i18n,
        ));
    }

    // 3. Core Built-in: Keybindings tab (overview + every editable shortcut row)
    let kb_tab_label = i18n.msg(AppSettingsKey::TabKeybindings).into_owned();
    let kb_tab_bi = core_tab_bilingual(AppSettingsKey::TabKeybindings);
    let kb_icon = Some(IconSource::from(IconName::Command));
    let mut kb_overview = make_record(
        SettingsSearchKind::Setting,
        TAB_KEYBINDINGS,
        &kb_tab_label,
        kb_icon.clone(),
        None,
        None,
        AppSettingsKey::TabKeybindings.key(),
        Some(AppSettingsKey::KeybindingsSection.key()),
        &[
            "shortcut".into(),
            "hotkey".into(),
            "chord".into(),
            "keybind".into(),
        ],
        &kb_tab_bi,
        i18n,
    );
    kb_overview.is_tab_overview = true;
    out.push(kb_overview);

    let is_macos = cfg!(target_os = "macos");
    let kb_rows = keybindings_tab::build_editable_rows(
        ctx.view.commands,
        ctx.keybindings_cfg,
        ctx.keybinding_conflicts,
        i18n,
    );
    for row in kb_rows {
        let formatted_chords: Vec<String> = row
            .effective_chords
            .iter()
            .map(|c| keybindings_tab::format_chord_display(c, is_macos))
            .collect();
        let mut kws = vec![row.action_id.clone(), row.category.clone()];
        // Include category & title translations across all locales for bilingual search.
        let cat_key = format!("cmd.category.{}", row.category.to_ascii_lowercase());
        kws.push(cat_key);
        kws.push(format!("cmd.{}.title", row.action_id));
        kws.push(format!("cmd.{}.desc", row.action_id));
        for c in &row.effective_chords {
            kws.push(c.clone());
        }
        for dc in &formatted_chords {
            kws.push(dc.clone());
        }
        if row.is_customized {
            kws.push("customized".to_string());
        }
        if row.is_unbound {
            kws.push("unbound".to_string());
        }
        if row.has_conflict {
            kws.push("conflict".to_string());
        }

        let mut rec = make_record(
            SettingsSearchKind::Keybinding,
            TAB_KEYBINDINGS,
            &kb_tab_label,
            kb_icon.clone(),
            None,
            Some(&row.category),
            row.title.as_ref(),
            None,
            &kws,
            &kb_tab_bi,
            i18n,
        );
        if let Some(first_chord) = formatted_chords.first() {
            rec.badge_text = Some(first_chord.clone());
            rec.badge_tone = if row.has_conflict {
                Tone::Warning
            } else {
                Tone::Neutral
            };
        } else if row.is_unbound {
            rec.badge_text = Some(
                i18n.msg(AppSettingsKey::KeybindingsBadgeUnbound)
                    .into_owned(),
            );
        }
        rec.prefill_sub_query = Some(row.title.to_string());
        out.push(rec);
    }

    // 4. Core Built-in: Plugins tab (overview + every plugin descriptor, including disabled/faulted!)
    let plugins_tab_label = i18n.msg(CoreKey::TabPlugins).into_owned();
    let plugins_tab_bi = core_tab_bilingual(CoreKey::TabPlugins);
    let plugins_icon = Some(IconSource::from(IconName::Puzzle));
    let mut plugins_overview = make_record(
        SettingsSearchKind::Setting,
        TAB_PLUGINS,
        &plugins_tab_label,
        plugins_icon,
        None,
        None,
        CoreKey::TabPlugins.key(),
        Some(AppSettingsKey::PluginsSection.key()),
        &[
            "extension".into(),
            "plugin".into(),
            "enable".into(),
            "disable".into(),
        ],
        &plugins_tab_bi,
        i18n,
    );
    plugins_overview.is_tab_overview = true;
    out.push(plugins_overview);

    for desc in ctx.view.plugin_descriptors {
        let id = desc.manifest.id.as_str();
        let loc_name = localized_plugin_name(id, desc.manifest.name, i18n);
        let loc_desc = localized_plugin_desc(id, desc.manifest.description, i18n);
        let category = classify_plugin_category(id, desc.manifest.category);
        let mut kws = vec![
            id.to_string(),
            desc.manifest.name.to_string(),
            desc.manifest.description.to_string(),
            category.i18n_key().key().to_string(),
            desc.manifest.category.label().to_string(),
        ];
        if let Some(meta) = plugin_meta(id) {
            kws.push(meta.name_en.to_string());
            kws.push(meta.desc_en.to_string());
            kws.push(meta.name_zh_cn.to_string());
            kws.push(meta.desc_zh_cn.to_string());
        }
        let is_active = desc.state == PluginState::Active;
        let is_faulted = desc.state == PluginState::Faulted;
        kws.push(if is_active { "active" } else { "inactive" }.to_string());

        let mut rec = make_record(
            SettingsSearchKind::Plugin,
            TAB_PLUGINS,
            &plugins_tab_label,
            Some(IconSource::from(
                IconName::for_plugin(id).unwrap_or(IconName::Puzzle),
            )),
            None,
            Some(category.i18n_key().key()),
            loc_name.as_ref(),
            Some(loc_desc.as_ref()),
            &kws,
            &plugins_tab_bi,
            i18n,
        );
        if is_faulted {
            rec.badge_text = Some(i18n.msg(CoreKey::PluginsFaulted).into_owned());
            rec.badge_tone = Tone::Danger;
        } else if is_active {
            rec.badge_text = Some(
                i18n.msg(AppSettingsKey::SettingsSearchPluginActive)
                    .into_owned(),
            );
            rec.badge_tone = Tone::Success;
        } else {
            rec.badge_text = Some(
                i18n.msg(AppSettingsKey::SettingsSearchPluginInactive)
                    .into_owned(),
            );
            rec.badge_tone = Tone::Neutral;
        }
        rec.prefill_sub_query = Some(loc_name.to_string());
        out.push(rec);
    }

    // 5. Core Built-in: About & Updates tab (5 anchored sections)
    let about_tab_label = i18n.msg(AppSettingsKey::TabAbout).into_owned();
    let about_tab_bi = core_tab_bilingual(AppSettingsKey::TabAbout);
    let about_icon = Some(IconSource::from(IconName::Pawsh));
    let push_about = |out: &mut Vec<IndexedSettingRecord>,
                      anchor: &str,
                      section: Option<AppSettingsKey>,
                      title: AppSettingsKey,
                      kws: Vec<String>| {
        out.push(make_record(
            SettingsSearchKind::Setting,
            TAB_ABOUT,
            &about_tab_label,
            about_icon.clone(),
            Some(anchor),
            section.map(pawsh_core::MessageKey::full_key),
            title.key(),
            None,
            &kws,
            &about_tab_bi,
            i18n,
        ));
    };

    let mut hero_kws = vec![
        AppSettingsKey::AboutTagline.key().to_string(),
        AppSettingsKey::UpdatesCheckNow.key().to_string(),
        format!("v{}", ctx.update_snapshot.current_version),
        ctx.update_snapshot.platform.os.to_string(),
        ctx.update_snapshot.platform.arch.to_string(),
        "pawsh".to_string(),
        "version".to_string(),
        "update".to_string(),
    ];
    if let UpdateStatus::Available(ref rel) = ctx.update_snapshot.status {
        hero_kws.push(format!("v{}", rel.version));
    }
    push_about(out, "hero", None, AppSettingsKey::UpdatesCheckNow, hero_kws);
    push_about(
        out,
        "release_notes",
        Some(AppSettingsKey::AboutWhatsNewSection),
        AppSettingsKey::AboutWhatsNewSection,
        vec![
            AppSettingsKey::AboutFullChangelog.key().to_string(),
            "changelog".to_string(),
            "release notes".to_string(),
            "what's new".to_string(),
        ],
    );
    if ctx.update_snapshot.is_auto_updater_enabled() {
        push_about(
            out,
            "update_prefs",
            Some(AppSettingsKey::UpdatesAutoCheck),
            AppSettingsKey::UpdatesAutoCheck,
            vec![
                AppSettingsKey::UpdatesIntervalSection.key().to_string(),
                AppSettingsKey::UpdatesInterval6h.key().to_string(),
                AppSettingsKey::UpdatesInterval24h.key().to_string(),
                AppSettingsKey::UpdatesInterval168h.key().to_string(),
                "auto update".to_string(),
                "自动更新".to_string(),
                "检查频率".to_string(),
            ],
        );
        push_about(
            out,
            "update_prefs",
            Some(AppSettingsKey::UpdatesChannelSection),
            AppSettingsKey::UpdatesChannelSection,
            vec![
                AppSettingsKey::UpdatesChannelStable.key().to_string(),
                AppSettingsKey::UpdatesChannelPrerelease.key().to_string(),
                "beta".to_string(),
                "prerelease".to_string(),
                "stable".to_string(),
                "更新通道".to_string(),
                "测试版".to_string(),
                "稳定版".to_string(),
            ],
        );
    }
    push_about(
        out,
        "build_info",
        Some(AppSettingsKey::AboutInfoSection),
        AppSettingsKey::AboutInfoSection,
        vec![
            AppSettingsKey::AboutVersion.key().to_string(),
            AppSettingsKey::AboutTarget.key().to_string(),
            AppSettingsKey::AboutDistribution.key().to_string(),
            AppSettingsKey::AboutPlugins.key().to_string(),
            AppSettingsKey::AboutLicense.key().to_string(),
            AppSettingsKey::AboutLicenseValue.key().to_string(),
            AppSettingsKey::AboutCopyInfo.key().to_string(),
            "mit".to_string(),
            "版本信息".to_string(),
            "诊断信息".to_string(),
            ctx.update_snapshot.platform.target.to_string(),
        ],
    );
    push_about(
        out,
        "settings_management",
        Some(AppSettingsKey::AboutSettingsBundleSection),
        AppSettingsKey::AboutSettingsBundleTitle,
        vec![
            AppSettingsKey::AboutSettingsBundleDesc.key().to_string(),
            AppSettingsKey::AboutSettingsBundleExport.key().to_string(),
            AppSettingsKey::AboutSettingsBundleImport.key().to_string(),
            AppSettingsKey::AboutSettingsBundleReset.key().to_string(),
            "export".to_string(),
            "import".to_string(),
            "backup".to_string(),
            "reset".to_string(),
            "factory reset".to_string(),
            "restore defaults".to_string(),
            "zip".to_string(),
            "schema".to_string(),
            "导出".to_string(),
            "导入".to_string(),
            "备份".to_string(),
            "重置".to_string(),
            "恢复出厂".to_string(),
        ],
    );
    push_about(
        out,
        "links",
        None,
        AppSettingsKey::AboutLinkGithub,
        vec![
            AppSettingsKey::AboutLinkWebsite.key().to_string(),
            AppSettingsKey::AboutLinkReleases.key().to_string(),
            AppSettingsKey::AboutLinkIssues.key().to_string(),
            "github".to_string(),
            "issue".to_string(),
            "bug".to_string(),
            "website".to_string(),
        ],
    );

    // 6. Active Plugin Settings Tabs (structured items + tab overviews + owner i18n fallback)
    let tab_map: FxHashMap<&str, &SettingsTabDescriptor> = ctx
        .ui_extensions
        .settings_tabs()
        .iter()
        .map(|t| (t.id.as_str(), t))
        .collect();

    let mut tab_has_items: FxHashMap<String, bool> = FxHashMap::default();

    for ptab in ctx.ui_extensions.settings_tabs() {
        let (tab_label_display, tab_bilingual) = resolve_bilingual(&ptab.label, i18n);
        let tab_icon = ptab.icon_path.as_ref().map(|p| IconSource::from(p.clone()));
        let tab_desc = ctx
            .ui_extensions
            .settings_tab_description(&ptab.id, ctx.view);
        let group = classify_settings_tab_group(ptab);
        let group_kws = vec![
            ptab.id.clone(),
            ptab.owner.as_str().to_string(),
            group.i18n_key().key().to_string(),
        ];
        let mut overview = make_record(
            SettingsSearchKind::Setting,
            &ptab.id,
            &tab_label_display,
            tab_icon.clone(),
            None,
            Some(group.i18n_key().key()),
            &ptab.label,
            tab_desc.as_deref(),
            &group_kws,
            &tab_bilingual,
            i18n,
        );
        overview.is_tab_overview = true;
        out.push(overview);

        // Index plugin-contributed macOS-style sub-sections so searching by sub-section title,
        // description, or keywords drills straight into `SettingsSubSection::Plugin`.
        for sub in ctx.ui_extensions.settings_sub_sections(&ptab.id, ctx.view) {
            let sub_icon = sub
                .icon_path
                .as_ref()
                .map(|p| IconSource::from(p.clone()))
                .or_else(|| tab_icon.clone());
            let sub_desc = (!sub.description.trim().is_empty()).then_some(sub.description.as_str());
            out.push(make_record(
                SettingsSearchKind::Setting,
                &ptab.id,
                &tab_label_display,
                sub_icon,
                Some(sub.id.as_str()),
                Some(&ptab.label),
                &sub.title,
                sub_desc,
                &sub.keywords,
                &tab_bilingual,
                i18n,
            ));
        }
    }

    for item in plugin_items {
        let Some(ptab) = tab_map.get(item.tab_id.as_str()) else {
            continue;
        };
        tab_has_items.insert(ptab.id.clone(), true);
        let (tab_label_display, tab_bilingual) = resolve_bilingual(&ptab.label, i18n);
        let tab_icon = ptab.icon_path.as_ref().map(|p| IconSource::from(p.clone()));
        out.push(make_record(
            SettingsSearchKind::Setting,
            &ptab.id,
            &tab_label_display,
            tab_icon,
            item.anchor_id.as_deref(),
            item.section.as_deref(),
            &item.title,
            item.description.as_deref(),
            &item.keywords,
            &tab_bilingual,
            i18n,
        ));
    }

    // Automatic owner-scoped i18n fallback for any active plugin tab with 0 explicit items
    // (covers external/WASM/Lua or future plugins with zero extra boilerplate).
    for ptab in ctx.ui_extensions.settings_tabs() {
        if tab_has_items.get(&ptab.id).copied().unwrap_or(false) {
            continue;
        }
        let (tab_label_display, tab_bilingual) = resolve_bilingual(&ptab.label, i18n);
        let tab_icon = ptab.icon_path.as_ref().map(|p| IconSource::from(p.clone()));
        let mut fallback_kws = Vec::new();
        for key in i18n.keys_for_owner(&ptab.owner) {
            if key.starts_with("cmd.") {
                continue;
            }
            for loc in Locale::ALL {
                if let Some(val) = i18n.get_exact(loc, key) {
                    let trimmed = val.trim();
                    if !trimmed.is_empty() && !trimmed.contains('{') && trimmed.len() <= 120 {
                        fallback_kws.push(trimmed.to_string());
                    }
                }
            }
            if fallback_kws.len() >= 160 {
                break;
            }
        }
        if !fallback_kws.is_empty() {
            out.push(make_record(
                SettingsSearchKind::Setting,
                &ptab.id,
                &tab_label_display,
                tab_icon,
                None,
                None,
                &ptab.label,
                None,
                &fallback_kws,
                &tab_bilingual,
                i18n,
            ));
        }
    }
}
