//! Complete English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for the
//! Pawsh Out-of-Box Experience (OOBE) first-run setup wizard.
//!
//! Registered idempotently into [`pawsh_core::global_i18n`] via [`ensure_oobe_i18n_registered`].

use pawsh_core::{Locale, PluginId, TranslationBundle, global_i18n};
use std::sync::Once;

/// Owner identifier under which OOBE translation bundles are registered.
pub const OOBE_I18N_OWNER: &str = "pawsh.oobe";

/// English (`en`) translation bundle under namespace `"oobe"`.
pub const OOBE_EN: TranslationBundle = TranslationBundle::new(
    "oobe",
    Locale::En,
    &[
        // Window & Chrome
        ("window.title", "Pawsh Setup"),
        ("header.subtitle", "First-Run Setup"),
        ("action.skip_setup", "Skip Setup"),
        ("action.skip", "Skip"),
        ("action.back", "Back"),
        ("action.next", "Continue"),
        ("action.launch", "Launch Pawsh"),
        ("action.edit", "Change"),
        // 4-step progress stepper
        ("step.1.short", "Language"),
        ("step.2.short", "Appearance"),
        ("step.3.short", "Workspace"),
        ("step.4.short", "Ready"),
        ("step.1.title", "Welcome to Pawsh"),
        ("step.1.subtitle", "Choose your interface language."),
        ("step.2.title", "Appearance"),
        ("step.3.title", "Workspace Setup"),
        ("step.4.title", "Ready to launch"),
        // Step 1 — Language
        ("lang.follow_system.title", "Follow System"),
        ("lang.follow_system.badge", "Follow System ({locale})"),
        ("lang.en.title", "English"),
        ("lang.en.preview", "Terminal · Themes · Plugins"),
        ("lang.zh.title", "简体中文"),
        ("lang.zh.preview", "终端 · 主题配色 · 插件生态"),
        ("lang.selected_badge", "Active"),
        // Step 2 — Theme & Colors
        ("theme.mode.label", "APPEARANCE MODE"),
        ("theme.mode.follow_system", "System"),
        ("theme.mode.dark", "Dark"),
        ("theme.mode.light", "Light"),
        ("theme.preview_badge.follow", "System · {tone}"),
        ("theme.preview_badge.fixed", "{tone}"),
        ("theme.tone.dark", "Dark"),
        ("theme.tone.light", "Light"),
        ("theme.pair.dark_label", "Dark"),
        ("theme.pair.light_label", "Light"),
        ("theme.pair.preview_dark", "Preview Dark"),
        ("theme.pair.preview_light", "Preview Light"),
        ("theme.grid.section", "COLOR PALETTES"),
        ("theme.customize.section", "Customize colors & motion"),
        ("theme.accent.label", "Accent"),
        ("theme.accent.system", "System Accent"),
        ("theme.accent.default", "Default"),
        ("theme.accent.sky", "Sky"),
        ("theme.accent.indigo", "Indigo"),
        ("theme.accent.violet", "Violet"),
        ("theme.accent.emerald", "Emerald"),
        ("theme.accent.amber", "Amber"),
        ("theme.accent.rose", "Rose"),
        ("theme.accent.cyan", "Cyan"),
        ("theme.bg.label", "Terminal Background"),
        ("theme.bg.default", "Theme Default"),
        ("theme.bg.obsidian", "Obsidian"),
        ("theme.bg.slate", "Deep Slate"),
        ("theme.bg.charcoal", "Charcoal"),
        ("theme.bg.snow", "Crisp Snow"),
        ("theme.cursor.label", "Cursor Tint"),
        ("theme.cursor.default", "Theme Default"),
        ("theme.cursor.accent", "Match Accent"),
        ("theme.cursor.cyan", "Electric Cyan"),
        ("theme.cursor.mint", "Mint"),
        ("theme.cursor.amber", "Amber"),
        ("theme.cursor.coral", "Coral"),
        ("theme.blink.label", "Cursor Blink"),
        ("theme.blink.solid", "Solid"),
        ("theme.blink.step_blink", "Blink"),
        ("theme.blink.smooth_fade", "Fade"),
        ("theme.blink.pulse", "Pulse"),
        // Motion & Low-End PC Performance
        ("motion.section", "Motion & Performance"),
        ("motion.header_label", "Motion: {preset}"),
        (
            "motion.header_tooltip",
            "Click to cycle animation preset (Balanced / Low-End PC / Off)",
        ),
        ("motion.preset.ultra", "Full"),
        ("motion.preset.balanced", "Balanced"),
        ("motion.preset.low_end", "Low-End"),
        ("motion.preset.minimal", "Minimal"),
        ("motion.preset.off", "Off"),
        ("motion.hint.ultra", "Full animations"),
        ("motion.hint.balanced", "Springs and transitions"),
        ("motion.hint.low_end", "30 FPS, fades only"),
        ("motion.hint.minimal", "30 FPS, quick fades"),
        ("motion.hint.off", "No animations"),
        (
            "motion.os_reduced_hint",
            "OS reduced motion active. Select a preset to override.",
        ),
        ("summary.motion.badge", "Motion · {preset}"),
        ("theme.terminal_preview.title", "Preview"),
        ("theme.terminal_preview.tab", "pawsh — ~/workspace"),
        ("theme.terminal_preview.status", "main · clean"),
        // Step 3 — Plugins
        ("plugins.preset.recommended", "Recommended"),
        ("plugins.preset.full_suite", "Full Suite"),
        ("plugins.preset.minimal", "Minimal"),
        ("plugins.preset.all_on", "All On"),
        ("plugins.preset.custom", "Custom"),
        (
            "plugins.preset.recommended.desc",
            "Balanced defaults for daily terminal and SSH work",
        ),
        (
            "plugins.preset.minimal.desc",
            "Clean terminal with theme support only",
        ),
        (
            "plugins.preset.full_suite.desc",
            "Enable all built-in workspace and remote modules",
        ),
        (
            "plugins.customize.disclosure",
            "Customize individual plugins ({enabled} / {total})",
        ),
        ("plugins.selected_count", "{enabled} / {total} enabled"),
        ("plugins.cat.appearance", "Appearance"),
        ("plugins.cat.productivity", "Productivity"),
        ("plugins.cat.remote_ssh", "Remote & SSH"),
        ("plugins.cat.workspace", "Workspace"),
        ("plugins.cat.count", "{enabled} / {total}"),
        ("plugins.core_only.title", "Core-Only Build"),
        (
            "plugins.core_only.desc",
            "No optional plugins in this build.",
        ),
        ("plugins.badge.recommended", "Recommended"),
        ("plugins.badge.requires", "Requires {dep}"),
        // Feature tags
        ("tag.themes", "10 Palettes"),
        ("tag.acrylic", "Acrylic Blur"),
        ("tag.motion", "Spring Motion"),
        ("tag.regex", "Keyword & Regex"),
        ("tag.quick_actions", "Omni-Search"),
        ("tag.shell_blocks", "OSC 133"),
        ("tag.autocomplete", "Autocomplete"),
        ("tag.multi_pane", "Multi-Pane"),
        ("tag.ssh_core", "Pure-Rust SSH"),
        ("tag.file_transfer", "File Browser"),
        ("tag.drag_drop", "Drag & Drop"),
        ("tag.port_forward", "Port Forward"),
        ("tag.splits", "Nested Splits"),
        ("tag.status_bar", "Bottom Bar"),
        ("tag.metrics", "CPU & Network"),
        ("tag.prod_safety", "Env Badges"),
        ("tag.minimap", "GPU Minimap"),
        ("tag.console_search", "SIMD Find"),
        ("tag.notifications", "OS Alerts"),
        ("tag.tab_groups", "Tab Groups"),
        ("tag.cloud_sync", "E2E Sync"),
        ("tag.shortcuts_hud", "Hold-a-Key"),
        // Dependency short names
        ("dep.ssh", "SSH"),
        ("dep.status_bar", "Status Bar"),
        ("dep.command_blocks", "Command Blocks"),
        // All 22 built-in plugins
        ("plugin.themes.name", "Themes & Color Studio"),
        ("plugin.themes.desc", "Built-in palettes and color editor"),
        ("plugin.window_effects.name", "Window Effects & Acrylic"),
        (
            "plugin.window_effects.desc",
            "Blur, translucency, and focus glow",
        ),
        ("plugin.motion.name", "Motion & Transitions"),
        (
            "plugin.motion.desc",
            "UI transitions with reduced-motion support",
        ),
        ("plugin.highlighter.name", "Output Highlighting"),
        (
            "plugin.highlighter.desc",
            "Keyword and regex log highlighting",
        ),
        ("plugin.command_palette.name", "Command Palette"),
        (
            "plugin.command_palette.desc",
            "Quick search for commands, tabs, and hosts",
        ),
        ("plugin.command_blocks.name", "Command Blocks"),
        (
            "plugin.command_blocks.desc",
            "Exit codes, durations, and block copy",
        ),
        ("plugin.intellisense.name", "Terminal IntelliSense"),
        (
            "plugin.intellisense.desc",
            "Command, flag, and path completions",
        ),
        ("plugin.broadcast.name", "Command Broadcast"),
        ("plugin.broadcast.desc", "Send input to multiple panes"),
        ("plugin.ssh.name", "SSH Client & Hosts"),
        ("plugin.ssh.desc", "SSH client with saved hosts sidebar"),
        ("plugin.sftp.name", "SFTP File Browser"),
        ("plugin.sftp.desc", "Remote file browser and transfers"),
        ("plugin.scp.name", "SFTP Drag & Drop"),
        ("plugin.scp.desc", "Drop files onto SSH panes to upload"),
        ("plugin.ssh_tunnels.name", "SSH Port Tunnels"),
        (
            "plugin.ssh_tunnels.desc",
            "Local, remote, and SOCKS port forwards",
        ),
        ("plugin.split_panes.name", "Split Panes"),
        (
            "plugin.split_panes.desc",
            "Horizontal and vertical pane splits",
        ),
        ("plugin.status_bar.name", "Status Bar"),
        ("plugin.status_bar.desc", "Bottom status indicator bar"),
        ("plugin.telemetry.name", "System Telemetry"),
        (
            "plugin.telemetry.desc",
            "CPU, memory, load, and network bar",
        ),
        ("plugin.env_isolation.name", "Environment Isolation"),
        (
            "plugin.env_isolation.desc",
            "Environment borders and safety badges",
        ),
        ("plugin.tabs.name", "Tab Groups & Tree Sidebar"),
        (
            "plugin.tabs.desc",
            "Tab groups, pinned tabs, and tree sidebar",
        ),
        ("plugin.search.name", "Console Search"),
        ("plugin.search.desc", "Scrollback search with regex"),
        ("plugin.minimap.name", "Scrollbar & Minimap"),
        (
            "plugin.minimap.desc",
            "Scrollback minimap and overlay scrollbar",
        ),
        ("plugin.notifications.name", "Command Notifications"),
        (
            "plugin.notifications.desc",
            "Desktop alerts when commands finish",
        ),
        ("plugin.shortcuts_hud.name", "Shortcuts Cheat Sheet"),
        (
            "plugin.shortcuts_hud.desc",
            "Hold a modifier to view shortcuts",
        ),
        ("plugin.cloud_sync.name", "Settings Cloud Sync"),
        (
            "plugin.cloud_sync.desc",
            "Encrypted sync via Gist, WebDAV, S3, or folder",
        ),
        // Step 4 — Summary
        ("summary.language.title", "Language"),
        ("summary.language.follow", "Follow System ({locale})"),
        ("summary.theme.title", "Appearance"),
        ("summary.theme.follow_pair", "System · {dark} / {light}"),
        ("summary.theme.fixed", "{mode} · {theme}"),
        ("summary.theme.system_accent", "System Accent"),
        ("summary.theme.custom_accent", "Custom Accent"),
        ("summary.theme.custom_bg", "Custom BG"),
        ("summary.theme.custom_cursor", "Custom Cursor"),
        ("summary.plugins.title", "Features"),
        (
            "summary.plugins.value",
            "{preset} · {enabled} of {total} enabled",
        ),
        ("summary.plugins.none", "Core only (0 enabled)"),
        ("summary.motion.title", "Motion"),
    ],
);

/// Simplified Chinese (`zh-CN`) translation bundle under namespace `"oobe"`.
pub const OOBE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "oobe",
    Locale::ZhCn,
    &[
        // Window & Chrome
        ("window.title", "Pawsh 初始配置"),
        ("header.subtitle", "首次启动向导"),
        ("action.skip_setup", "跳过配置"),
        ("action.skip", "跳过"),
        ("action.back", "上一步"),
        ("action.next", "继续"),
        ("action.launch", "启动 Pawsh"),
        ("action.edit", "更改"),
        // 4-step progress stepper
        ("step.1.short", "语言"),
        ("step.2.short", "外观"),
        ("step.3.short", "工作区"),
        ("step.4.short", "就绪"),
        ("step.1.title", "欢迎使用 Pawsh"),
        ("step.1.subtitle", "选择界面语言。"),
        ("step.2.title", "外观"),
        ("step.3.title", "工作区配置"),
        ("step.4.title", "准备就绪"),
        // Step 1 — Language
        ("lang.follow_system.title", "跟随系统"),
        ("lang.follow_system.badge", "跟随系统（{locale}）"),
        ("lang.en.title", "English"),
        ("lang.en.preview", "Terminal · Themes · Plugins"),
        ("lang.zh.title", "简体中文"),
        ("lang.zh.preview", "终端 · 主题配色 · 插件生态"),
        ("lang.selected_badge", "已选择"),
        // Step 2 — Theme & Colors
        ("theme.mode.label", "外观模式"),
        ("theme.mode.follow_system", "跟随系统"),
        ("theme.mode.dark", "深色"),
        ("theme.mode.light", "浅色"),
        ("theme.preview_badge.follow", "系统 · {tone}"),
        ("theme.preview_badge.fixed", "{tone}"),
        ("theme.tone.dark", "深色"),
        ("theme.tone.light", "浅色"),
        ("theme.pair.dark_label", "深色"),
        ("theme.pair.light_label", "浅色"),
        ("theme.pair.preview_dark", "预览深色"),
        ("theme.pair.preview_light", "预览浅色"),
        ("theme.grid.section", "主题配色"),
        ("theme.customize.section", "自定义配色与动效"),
        ("theme.accent.label", "强调色"),
        ("theme.accent.system", "系统强调色"),
        ("theme.accent.default", "默认"),
        ("theme.accent.sky", "天蓝"),
        ("theme.accent.indigo", "靛蓝"),
        ("theme.accent.violet", "紫罗兰"),
        ("theme.accent.emerald", "翡翠绿"),
        ("theme.accent.amber", "琥珀黄"),
        ("theme.accent.rose", "玫瑰红"),
        ("theme.accent.cyan", "青色"),
        ("theme.bg.label", "终端背景色调"),
        ("theme.bg.default", "跟随主题"),
        ("theme.bg.obsidian", "曜石黑"),
        ("theme.bg.slate", "深蓝灰"),
        ("theme.bg.charcoal", "暖炭灰"),
        ("theme.bg.snow", "雪白"),
        ("theme.cursor.label", "光标颜色"),
        ("theme.cursor.default", "跟随主题"),
        ("theme.cursor.accent", "同步强调色"),
        ("theme.cursor.cyan", "电光青"),
        ("theme.cursor.mint", "薄荷绿"),
        ("theme.cursor.amber", "暖琥珀"),
        ("theme.cursor.coral", "珊瑚红"),
        ("theme.blink.label", "光标动画"),
        ("theme.blink.solid", "常亮"),
        ("theme.blink.step_blink", "闪烁"),
        ("theme.blink.smooth_fade", "淡入淡出"),
        ("theme.blink.pulse", "呼吸脉冲"),
        // Motion & Low-End PC Performance
        ("motion.section", "动效与性能"),
        ("motion.header_label", "动效：{preset}"),
        (
            "motion.header_tooltip",
            "点击快速切换动画性能模式（均衡 / 低配优化 / 关闭）",
        ),
        ("motion.preset.ultra", "全特效"),
        ("motion.preset.balanced", "均衡"),
        ("motion.preset.low_end", "低配优化"),
        ("motion.preset.minimal", "极简"),
        ("motion.preset.off", "关闭"),
        ("motion.hint.ultra", "完整动画"),
        ("motion.hint.balanced", "弹簧与过渡动画"),
        ("motion.hint.low_end", "30 FPS，仅淡入淡出"),
        ("motion.hint.minimal", "30 FPS，快速淡入淡出"),
        ("motion.hint.off", "无动画"),
        (
            "motion.os_reduced_hint",
            "系统已开启减弱动态效果，选择预设可覆盖。",
        ),
        ("summary.motion.badge", "动效 · {preset}"),
        ("theme.terminal_preview.title", "预览"),
        ("theme.terminal_preview.tab", "pawsh — ~/workspace"),
        ("theme.terminal_preview.status", "main · 工作区干净"),
        // Step 3 — Plugins
        ("plugins.preset.recommended", "推荐配置"),
        ("plugins.preset.full_suite", "完整套件"),
        ("plugins.preset.minimal", "极简"),
        ("plugins.preset.all_on", "全部开启"),
        ("plugins.preset.custom", "自定义"),
        (
            "plugins.preset.recommended.desc",
            "适合日常终端与 SSH 工作的均衡默认值",
        ),
        (
            "plugins.preset.minimal.desc",
            "纯净终端，仅保留主题配色支持",
        ),
        (
            "plugins.preset.full_suite.desc",
            "启用全部内置工作区与远程模块",
        ),
        (
            "plugins.customize.disclosure",
            "自定义单个插件（{enabled} / {total}）",
        ),
        ("plugins.selected_count", "已启用 {enabled} / {total}"),
        ("plugins.cat.appearance", "外观"),
        ("plugins.cat.productivity", "效率"),
        ("plugins.cat.remote_ssh", "远程与 SSH"),
        ("plugins.cat.workspace", "工作区"),
        ("plugins.cat.count", "{enabled} / {total}"),
        ("plugins.core_only.title", "纯核心构建"),
        ("plugins.core_only.desc", "当前构建未包含可选插件。"),
        ("plugins.badge.recommended", "推荐"),
        ("plugins.badge.requires", "需要 {dep}"),
        // Feature tags
        ("tag.themes", "10 款主题"),
        ("tag.acrylic", "亚克力模糊"),
        ("tag.motion", "弹簧动效"),
        ("tag.regex", "关键词 / 正则"),
        ("tag.quick_actions", "全局搜索"),
        ("tag.shell_blocks", "OSC 133"),
        ("tag.autocomplete", "智能补全"),
        ("tag.multi_pane", "多窗格广播"),
        ("tag.ssh_core", "纯 Rust SSH"),
        ("tag.file_transfer", "文件浏览"),
        ("tag.drag_drop", "拖拽上传"),
        ("tag.port_forward", "端口转发"),
        ("tag.splits", "递归分屏"),
        ("tag.status_bar", "底部状态栏"),
        ("tag.metrics", "CPU / 网络"),
        ("tag.prod_safety", "环境标识"),
        ("tag.minimap", "GPU 小地图"),
        ("tag.console_search", "SIMD 搜索"),
        ("tag.notifications", "系统通知"),
        ("tag.tab_groups", "标签分组"),
        ("tag.cloud_sync", "端到端同步"),
        ("tag.shortcuts_hud", "长按速查"),
        // Dependency short names
        ("dep.ssh", "SSH"),
        ("dep.status_bar", "状态栏"),
        ("dep.command_blocks", "命令块"),
        // All 22 built-in plugins
        ("plugin.themes.name", "主题与配色工作室"),
        ("plugin.themes.desc", "内置主题与调色板编辑器"),
        ("plugin.window_effects.name", "窗口特效与亚克力"),
        ("plugin.window_effects.desc", "模糊、半透明与焦点微光"),
        ("plugin.motion.name", "丝滑动效与过渡"),
        ("plugin.motion.desc", "过渡动画与减弱动态效果支持"),
        ("plugin.highlighter.name", "输出高亮引擎"),
        ("plugin.highlighter.desc", "关键词与正则日志高亮"),
        ("plugin.command_palette.name", "命令面板"),
        ("plugin.command_palette.desc", "快速搜索命令、标签页与主机"),
        ("plugin.command_blocks.name", "命令块（OSC 133）"),
        ("plugin.command_blocks.desc", "退出码、耗时与快捷复制"),
        ("plugin.intellisense.name", "终端智能补全"),
        ("plugin.intellisense.desc", "命令、参数与路径补全"),
        ("plugin.broadcast.name", "多窗格命令广播"),
        ("plugin.broadcast.desc", "向多个窗格同步发送输入"),
        ("plugin.ssh.name", "SSH 客户端与主机管理"),
        ("plugin.ssh.desc", "SSH 客户端与主机侧边栏"),
        ("plugin.sftp.name", "SFTP 文件浏览器"),
        ("plugin.sftp.desc", "远程文件浏览与传输"),
        ("plugin.scp.name", "SFTP 拖拽传输"),
        ("plugin.scp.desc", "拖放文件到 SSH 窗格上传"),
        ("plugin.ssh_tunnels.name", "SSH 端口隧道"),
        ("plugin.ssh_tunnels.desc", "本地、远程与 SOCKS 端口转发"),
        ("plugin.split_panes.name", "自由分屏窗格"),
        ("plugin.split_panes.desc", "水平与垂直分屏布局"),
        ("plugin.status_bar.name", "底部状态栏"),
        ("plugin.status_bar.desc", "底部状态指示栏"),
        ("plugin.telemetry.name", "系统性能遥测"),
        ("plugin.telemetry.desc", "CPU、内存、负载与网络栏"),
        ("plugin.env_isolation.name", "环境视觉隔离"),
        ("plugin.env_isolation.desc", "按环境着色边框与安全角标"),
        ("plugin.tabs.name", "标签分组与标签树"),
        ("plugin.tabs.desc", "标签分组、固定标签与标签树"),
        ("plugin.search.name", "终端内容搜索"),
        ("plugin.search.desc", "支持正则的回滚搜索"),
        ("plugin.minimap.name", "滚动条与小地图"),
        ("plugin.minimap.desc", "回滚小地图与悬浮滚动条"),
        ("plugin.notifications.name", "命令完成通知"),
        ("plugin.notifications.desc", "命令结束时发送桌面通知"),
        ("plugin.shortcuts_hud.name", "快捷键速查浮层"),
        ("plugin.shortcuts_hud.desc", "长按修饰键查看快捷键"),
        ("plugin.cloud_sync.name", "配置云同步"),
        (
            "plugin.cloud_sync.desc",
            "通过 Gist、WebDAV、S3 或目录加密同步",
        ),
        // Step 4 — Summary
        ("summary.language.title", "语言"),
        ("summary.language.follow", "跟随系统（{locale}）"),
        ("summary.theme.title", "外观"),
        ("summary.theme.follow_pair", "系统 · {dark} / {light}"),
        ("summary.theme.fixed", "{mode} · {theme}"),
        ("summary.theme.system_accent", "系统强调色"),
        ("summary.theme.custom_accent", "自定义强调色"),
        ("summary.theme.custom_bg", "自定义背景色"),
        ("summary.theme.custom_cursor", "自定义光标色"),
        ("summary.plugins.title", "功能配置"),
        (
            "summary.plugins.value",
            "{preset} · 已启用 {enabled} / {total}",
        ),
        ("summary.plugins.none", "仅核心（已启用 0）"),
        ("summary.motion.title", "动效"),
    ],
);

/// Combined static OOBE translation bundles (`en` + `zh-CN`).
pub const OOBE_BUNDLES: &[TranslationBundle] = &[OOBE_EN, OOBE_ZH_CN];

static REGISTER_OOBE_I18N: Once = Once::new();

/// Ensures OOBE `en` and `zh-CN` bundles are registered once in [`global_i18n`].
pub fn ensure_oobe_i18n_registered() {
    REGISTER_OOBE_I18N.call_once(|| {
        global_i18n().register_bundles(&PluginId::new(OOBE_I18N_OWNER), OOBE_BUNDLES);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::I18nRegistry;
    use std::collections::{BTreeMap, BTreeSet};

    fn extract_placeholders(template: &str) -> BTreeSet<String> {
        let mut placeholders = BTreeSet::new();
        let mut rest = template;
        while let Some(open) = rest.find('{') {
            let after_open = &rest[open + 1..];
            let Some(close) = after_open.find('}') else {
                break;
            };
            placeholders.insert(after_open[..close].to_string());
            rest = &after_open[close + 1..];
        }
        placeholders
    }

    #[test]
    fn oobe_i18n_en_and_zh_cn_have_exact_key_and_placeholder_parity() {
        let en_map: BTreeMap<&str, &str> = OOBE_EN.entries.iter().copied().collect();
        let zh_map: BTreeMap<&str, &str> = OOBE_ZH_CN.entries.iter().copied().collect();

        assert_eq!(
            en_map.len(),
            OOBE_EN.entries.len(),
            "duplicate key in OOBE_EN"
        );
        assert_eq!(
            zh_map.len(),
            OOBE_ZH_CN.entries.len(),
            "duplicate key in OOBE_ZH_CN"
        );

        let en_keys: BTreeSet<&str> = en_map.keys().copied().collect();
        let zh_keys: BTreeSet<&str> = zh_map.keys().copied().collect();
        assert_eq!(en_keys, zh_keys, "EN/ZH-CN key mismatch in oobe i18n");

        for (&key, &en_val) in &en_map {
            let zh_val = zh_map[key];
            assert!(!key.trim().is_empty(), "empty key in oobe i18n");
            assert!(!en_val.trim().is_empty(), "empty EN value for oobe.{key}");
            assert!(!zh_val.trim().is_empty(), "empty ZH value for oobe.{key}");
            assert_eq!(
                extract_placeholders(en_val),
                extract_placeholders(zh_val),
                "placeholder mismatch for oobe.{key}: EN=`{en_val}` vs ZH=`{zh_val}`"
            );
        }
    }

    #[test]
    fn oobe_bundles_resolve_in_both_locales() {
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::new(OOBE_I18N_OWNER), OOBE_BUNDLES);

        assert_eq!(reg.t("oobe.window.title"), "Pawsh Setup");
        assert_eq!(reg.t("oobe.action.launch"), "Launch Pawsh");
        assert_eq!(
            reg.t_args(
                "oobe.plugins.selected_count",
                &[("enabled", "10"), ("total", "16")]
            ),
            "10 / 16 enabled"
        );

        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.t("oobe.window.title"), "Pawsh 初始配置");
        assert_eq!(reg.t("oobe.action.launch"), "启动 Pawsh");
        assert_eq!(
            reg.t_args(
                "oobe.plugins.selected_count",
                &[("enabled", "10"), ("total", "16")]
            ),
            "已启用 10 / 16"
        );
    }
}
