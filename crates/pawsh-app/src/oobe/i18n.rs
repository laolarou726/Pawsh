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
        ("action.next", "Next"),
        ("action.launch", "Launch Pawsh"),
        ("action.edit", "Edit"),
        // 4-step progress stepper
        ("step.1.short", "Language"),
        ("step.2.short", "Theme & Colors"),
        ("step.3.short", "Plugins"),
        ("step.4.short", "Ready"),
        ("step.1.title", "Welcome to Pawsh"),
        (
            "step.1.subtitle",
            "Choose your preferred interface language. Every screen updates immediately.",
        ),
        ("step.2.title", "Theme & Color Studio"),
        (
            "step.2.subtitle",
            "Pick an appearance mode, palette, and optional accent or cursor tint with instant live preview.",
        ),
        ("step.3.title", "Tailor Your Plugins"),
        (
            "step.3.subtitle",
            "Start with a curated preset or toggle individual modular plugins. Disabled plugins have zero overhead.",
        ),
        ("step.4.title", "You're All Set"),
        (
            "step.4.subtitle",
            "Review your setup below. Every preference can be adjusted anytime inside Pawsh Preferences.",
        ),
        // Step 1 — Language
        ("lang.follow_system.title", "Follow System"),
        (
            "lang.follow_system.desc",
            "Automatically matches your operating system language",
        ),
        ("lang.follow_system.badge", "Auto · {locale}"),
        ("lang.en.title", "English"),
        ("lang.en.desc", "Clean international English interface"),
        ("lang.en.preview", "Terminal · Themes · Plugins"),
        ("lang.zh.title", "简体中文"),
        ("lang.zh.desc", "原生简体中文界面与本地化插件说明"),
        ("lang.zh.preview", "终端 · 主题配色 · 插件生态"),
        (
            "lang.live_hint",
            "Tip: Press Enter to advance steps or Esc to go back / skip.",
        ),
        ("lang.selected_badge", "Active"),
        // Step 2 — Theme & Colors
        ("theme.mode.label", "APPEARANCE MODE"),
        ("theme.mode.follow_system", "Follow System"),
        ("theme.mode.dark", "Dark"),
        ("theme.mode.light", "Light"),
        ("theme.preview_badge.follow", "Following OS · {tone}"),
        ("theme.preview_badge.fixed", "Live Preview · {tone}"),
        ("theme.tone.dark", "Dark"),
        ("theme.tone.light", "Light"),
        ("theme.pair.dark_label", "Dark Pair"),
        ("theme.pair.light_label", "Light Pair"),
        (
            "theme.pair.editing_hint",
            "Click any dark or light card to set its paired theme",
        ),
        ("theme.pair.preview_dark", "Preview Dark"),
        ("theme.pair.preview_light", "Preview Light"),
        ("theme.grid.section", "COLOR PALETTES"),
        ("theme.customize.section", "COLOR CUSTOMIZATION"),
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
        ("motion.section", "Animation & Performance"),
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
        (
            "motion.hint.ultra",
            "Native Hz · Springs, directional slides & staggered reveals",
        ),
        (
            "motion.hint.balanced",
            "Smooth springs & directional transitions · Recommended default",
        ),
        (
            "motion.hint.low_end",
            "30 FPS cap · Simple fades only, no springs or shadows · Best for low-end PCs",
        ),
        ("motion.hint.minimal", "30 FPS cap · Ultra-fast light fades"),
        (
            "motion.hint.off",
            "Instant 0ms switches · Zero animation frame overhead",
        ),
        (
            "motion.os_reduced_hint",
            "OS reduced motion active · Select a preset to override",
        ),
        ("summary.motion.badge", "Motion · {preset}"),
        ("theme.terminal_preview.title", "LIVE TERMINAL PREVIEW"),
        ("theme.terminal_preview.tab", "pawsh — ~/workspace"),
        ("theme.terminal_preview.status", "22 modular plugins ready"),
        // Step 3 — Plugins
        ("plugins.preset.recommended", "Recommended"),
        ("plugins.preset.full_suite", "Full DevOps Suite"),
        ("plugins.preset.minimal", "Minimal"),
        ("plugins.preset.all_on", "All On"),
        ("plugins.preset.custom", "Custom"),
        ("plugins.selected_count", "{enabled} / {total} enabled"),
        ("plugins.cat.appearance", "Appearance"),
        ("plugins.cat.productivity", "Productivity"),
        ("plugins.cat.remote_ssh", "Remote & SSH"),
        ("plugins.cat.workspace", "Workspace"),
        ("plugins.cat.count", "{enabled} / {total}"),
        ("plugins.core_only.title", "Pure Core Mode Build"),
        (
            "plugins.core_only.desc",
            "This binary was compiled without optional plugins (--no-default-features). Pawsh Core's GPU terminal, tabs, and preferences are ready to launch.",
        ),
        ("plugins.badge.recommended", "Recommended"),
        ("plugins.badge.requires", "Uses {dep}"),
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
        (
            "plugin.themes.desc",
            "10 curated dark & light palettes with live 32-slot color editor",
        ),
        ("plugin.window_effects.name", "Window Effects & Acrylic"),
        (
            "plugin.window_effects.desc",
            "OS-native blur vibrancy, translucent glass chrome, and focus glow",
        ),
        ("plugin.motion.name", "Motion & Transitions"),
        (
            "plugin.motion.desc",
            "Smooth spring animations with automatic reduced-motion support",
        ),
        ("plugin.highlighter.name", "Output Highlighting"),
        (
            "plugin.highlighter.desc",
            "Real-time keyword and regex highlighting for logs and errors",
        ),
        ("plugin.command_palette.name", "Command Palette"),
        (
            "plugin.command_palette.desc",
            "Fast omni-search for commands, tabs, themes, and SSH hosts",
        ),
        ("plugin.command_blocks.name", "Command Blocks"),
        (
            "plugin.command_blocks.desc",
            "OSC 133 gutters showing exit status, duration, and quick copy",
        ),
        ("plugin.intellisense.name", "Terminal IntelliSense"),
        (
            "plugin.intellisense.desc",
            "Inline command, flag, and path completion popup as you type",
        ),
        ("plugin.broadcast.name", "Command Broadcast"),
        (
            "plugin.broadcast.desc",
            "Send one command simultaneously across multiple selected panes",
        ),
        ("plugin.ssh.name", "SSH Client & Hosts"),
        (
            "plugin.ssh.desc",
            "Pure-Rust async SSH client with host sidebar and saved profiles",
        ),
        ("plugin.sftp.name", "SFTP File Browser"),
        (
            "plugin.sftp.desc",
            "Interactive remote directory explorer and file transfer view",
        ),
        ("plugin.scp.name", "SFTP Drag & Drop"),
        (
            "plugin.scp.desc",
            "Drop local files and folders onto an SSH terminal to upload immediately via SFTP",
        ),
        ("plugin.ssh_tunnels.name", "SSH Port Tunnels"),
        (
            "plugin.ssh_tunnels.desc",
            "Visual local, remote, and SOCKS port forwarding manager",
        ),
        ("plugin.split_panes.name", "Split Panes"),
        (
            "plugin.split_panes.desc",
            "Flexible horizontal and vertical recursive terminal pane layouts",
        ),
        ("plugin.status_bar.name", "Status Bar"),
        (
            "plugin.status_bar.desc",
            "Compact bottom workspace bar hosting live status indicators",
        ),
        ("plugin.telemetry.name", "System Telemetry"),
        (
            "plugin.telemetry.desc",
            "Live CPU, memory, load, and network RX/TX metrics bar",
        ),
        ("plugin.env_isolation.name", "Environment Isolation"),
        (
            "plugin.env_isolation.desc",
            "Color-coded Prod/Staging/Dev top bar tints and safety badges",
        ),
        ("plugin.tabs.name", "Tab Groups & Tree Sidebar"),
        (
            "plugin.tabs.desc",
            "Collapsible colored tab groups, pinning, drag-and-drop, watermarks, and tab tree",
        ),
        ("plugin.search.name", "Console Search"),
        (
            "plugin.search.desc",
            "Fast SIMD scrollback search with viewport highlights, regex, and match jumping",
        ),
        ("plugin.minimap.name", "Scrollbar & Minimap"),
        (
            "plugin.minimap.desc",
            "Switch between standard overlay scrollbar and a GPU-painted scrollback minimap",
        ),
        ("plugin.notifications.name", "Command Notifications"),
        (
            "plugin.notifications.desc",
            "Native OS desktop alerts when long-running commands finish in background tabs",
        ),
        ("plugin.shortcuts_hud.name", "Shortcuts Cheat Sheet"),
        (
            "plugin.shortcuts_hud.desc",
            "Hold a modifier key to preview all active keyboard shortcuts in a quick HUD",
        ),
        ("plugin.cloud_sync.name", "Settings Cloud Sync"),
        (
            "plugin.cloud_sync.desc",
            "End-to-end encrypted settings sync across GitHub Gist, WebDAV, S3, or folders",
        ),
        // Step 4 — Summary
        ("summary.language.title", "Interface Language"),
        ("summary.language.follow", "Follow System ({locale})"),
        ("summary.theme.title", "Theme & Appearance"),
        (
            "summary.theme.follow_pair",
            "Follow System · {dark} / {light}",
        ),
        ("summary.theme.fixed", "{mode} · {theme}"),
        ("summary.theme.system_accent", "System Accent"),
        ("summary.theme.custom_accent", "Custom Accent"),
        ("summary.theme.custom_bg", "Custom BG"),
        ("summary.theme.custom_cursor", "Custom Cursor"),
        ("summary.plugins.title", "Active Plugins"),
        ("summary.plugins.none", "Core-Only Mode (0 plugins enabled)"),
        ("summary.launch_hint", "Press Enter to save and open Pawsh"),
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
        ("action.next", "下一步"),
        ("action.launch", "启动 Pawsh"),
        ("action.edit", "修改"),
        // 4-step progress stepper
        ("step.1.short", "语言"),
        ("step.2.short", "主题与配色"),
        ("step.3.short", "插件配置"),
        ("step.4.short", "准备就绪"),
        ("step.1.title", "欢迎使用 Pawsh"),
        (
            "step.1.subtitle",
            "选择您偏好的界面语言，所有界面文案将实时切换生效。",
        ),
        ("step.2.title", "主题与配色工作室"),
        (
            "step.2.subtitle",
            "选择外观模式、内置配色方案及可选强调色与光标着色，窗口实时预览效果。",
        ),
        ("step.3.title", "定制您的插件生态"),
        (
            "step.3.subtitle",
            "一键应用推荐方案或自由开关各模块化插件；关闭的插件零运行时开销。",
        ),
        ("step.4.title", "一切准备就绪"),
        (
            "step.4.subtitle",
            "请确认您的初始配置。启动后随时可在「偏好设置」中重新调整任意选项。",
        ),
        // Step 1 — Language
        ("lang.follow_system.title", "跟随系统"),
        (
            "lang.follow_system.desc",
            "自动匹配当前操作系统的界面语言设置",
        ),
        ("lang.follow_system.badge", "自动 · {locale}"),
        ("lang.en.title", "English"),
        ("lang.en.desc", "清爽标准的国际英文界面"),
        ("lang.en.preview", "Terminal · Themes · Plugins"),
        ("lang.zh.title", "简体中文"),
        ("lang.zh.desc", "原生简体中文界面与本地化插件说明"),
        ("lang.zh.preview", "终端 · 主题配色 · 插件生态"),
        (
            "lang.live_hint",
            "提示：按 Enter 进入下一步，按 Esc 返回上一步或跳过配置。",
        ),
        ("lang.selected_badge", "已选择"),
        // Step 2 — Theme & Colors
        ("theme.mode.label", "外观模式"),
        ("theme.mode.follow_system", "跟随系统"),
        ("theme.mode.dark", "深色"),
        ("theme.mode.light", "浅色"),
        ("theme.preview_badge.follow", "跟随系统 · {tone}"),
        ("theme.preview_badge.fixed", "实时预览 · {tone}"),
        ("theme.tone.dark", "深色"),
        ("theme.tone.light", "浅色"),
        ("theme.pair.dark_label", "深色配对"),
        ("theme.pair.light_label", "浅色配对"),
        (
            "theme.pair.editing_hint",
            "点击任意深色或浅色主题卡片即可分别设置配对主题",
        ),
        ("theme.pair.preview_dark", "预览深色"),
        ("theme.pair.preview_light", "预览浅色"),
        ("theme.grid.section", "主题配色方案"),
        ("theme.customize.section", "个性配色微调"),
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
        ("motion.section", "动画与性能模式"),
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
        (
            "motion.hint.ultra",
            "原生刷新率 · 完整弹簧动效、方向滑动与交错入场",
        ),
        (
            "motion.hint.balanced",
            "流畅弹簧与方向过渡 · 大多数设备的推荐默认",
        ),
        (
            "motion.hint.low_end",
            "30 FPS 上限 · 仅淡入淡出，禁用弹簧与阴影 · 适合低配电脑与虚拟机",
        ),
        ("motion.hint.minimal", "30 FPS 上限 · 极速轻量淡入淡出"),
        ("motion.hint.off", "零延迟瞬间切换 · 无任何动画帧开销"),
        (
            "motion.os_reduced_hint",
            "检测到系统已开启减弱动态效果 · 点击预设可手动覆盖",
        ),
        ("summary.motion.badge", "动效 · {preset}"),
        ("theme.terminal_preview.title", "实时终端预览"),
        ("theme.terminal_preview.tab", "pawsh — ~/workspace"),
        ("theme.terminal_preview.status", "22 个模块化插件已就绪"),
        // Step 3 — Plugins
        ("plugins.preset.recommended", "推荐配置"),
        ("plugins.preset.full_suite", "全能 DevOps 套件"),
        ("plugins.preset.minimal", "极简纯净"),
        ("plugins.preset.all_on", "全部开启"),
        ("plugins.preset.custom", "自定义"),
        ("plugins.selected_count", "已启用 {enabled} / {total}"),
        ("plugins.cat.appearance", "外观美化"),
        ("plugins.cat.productivity", "效率工具"),
        ("plugins.cat.remote_ssh", "远程与 SSH"),
        ("plugins.cat.workspace", "工作区增强"),
        ("plugins.cat.count", "{enabled} / {total}"),
        ("plugins.core_only.title", "纯核心模式构建"),
        (
            "plugins.core_only.desc",
            "当前构建未编译可选插件（--no-default-features），Pawsh 核心 GPU 终端、标签页与偏好设置已准备就绪。",
        ),
        ("plugins.badge.recommended", "推荐"),
        ("plugins.badge.requires", "配合 {dep}"),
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
        (
            "plugin.themes.desc",
            "内置 10 款精选深浅主题与 32 槽位实时配色编辑器",
        ),
        ("plugin.window_effects.name", "窗口特效与亚克力"),
        (
            "plugin.window_effects.desc",
            "系统级毛玻璃模糊、半透明质感与焦点窗格微光",
        ),
        ("plugin.motion.name", "丝滑动效与过渡"),
        (
            "plugin.motion.desc",
            "自然弹簧过渡动画，自动尊重系统减弱动态效果设置",
        ),
        ("plugin.highlighter.name", "输出高亮引擎"),
        (
            "plugin.highlighter.desc",
            "基于关键词与正则的实时日志及报错信息着色高亮",
        ),
        ("plugin.command_palette.name", "命令面板"),
        (
            "plugin.command_palette.desc",
            "全局快速检索命令、标签页、配色主题与 SSH 主机",
        ),
        ("plugin.command_blocks.name", "命令块（OSC 133）"),
        (
            "plugin.command_blocks.desc",
            "语义化命令块边栏，展示退出码、耗时与一键复制",
        ),
        ("plugin.intellisense.name", "终端智能补全"),
        (
            "plugin.intellisense.desc",
            "输入时实时弹出子命令、参数选项与路径补全建议",
        ),
        ("plugin.broadcast.name", "多窗格命令广播"),
        (
            "plugin.broadcast.desc",
            "多选多个终端窗格并从统一输入栏同步广播指令",
        ),
        ("plugin.ssh.name", "SSH 客户端与主机管理"),
        (
            "plugin.ssh.desc",
            "纯 Rust 异步 SSH 客户端，内置主机侧边栏与配置管理",
        ),
        ("plugin.sftp.name", "SFTP 文件浏览器"),
        (
            "plugin.sftp.desc",
            "可视化远程目录浏览、上传下载与文件传输视图",
        ),
        ("plugin.scp.name", "SFTP 拖拽传输"),
        (
            "plugin.scp.desc",
            "将本地文件或文件夹直接拖入 SSH 终端窗口即可通过 SFTP 快速上传",
        ),
        ("plugin.ssh_tunnels.name", "SSH 端口隧道"),
        (
            "plugin.ssh_tunnels.desc",
            "可视化管理本地转发、远程转发与 SOCKS 代理隧道",
        ),
        ("plugin.split_panes.name", "自由分屏窗格"),
        (
            "plugin.split_panes.desc",
            "支持任意水平与垂直嵌套分屏布局及快捷键切换",
        ),
        ("plugin.status_bar.name", "底部状态栏"),
        (
            "plugin.status_bar.desc",
            "紧凑型 26px 底部状态栏，承载各插件实时状态胶囊",
        ),
        ("plugin.telemetry.name", "系统性能遥测"),
        (
            "plugin.telemetry.desc",
            "实时显示本地及 SSH 远程主机的 CPU、内存与网络速率",
        ),
        ("plugin.env_isolation.name", "环境视觉隔离"),
        (
            "plugin.env_isolation.desc",
            "为生产 / 预发 / 开发环境自动添加顶栏着色与安全标识",
        ),
        ("plugin.tabs.name", "标签分组与标签树"),
        (
            "plugin.tabs.desc",
            "彩色可折叠标签分组、固定标签、拖拽排序、会话水印与左侧标签树",
        ),
        ("plugin.search.name", "终端内容搜索"),
        (
            "plugin.search.desc",
            "SIMD 加速滚屏历史搜索，支持正则、全词匹配与视口高亮跳转",
        ),
        ("plugin.minimap.name", "滚动条与小地图"),
        (
            "plugin.minimap.desc",
            "在标准悬浮滚动条与 GPU 滚屏小地图之间自由切换",
        ),
        ("plugin.notifications.name", "命令完成通知"),
        (
            "plugin.notifications.desc",
            "耗时较长的终端命令结束时自动发送原生系统桌面通知提醒",
        ),
        ("plugin.shortcuts_hud.name", "快捷键速查浮层"),
        (
            "plugin.shortcuts_hud.desc",
            "长按修饰键即可在毛玻璃浮层中实时查看所有快捷键",
        ),
        ("plugin.cloud_sync.name", "配置云同步"),
        (
            "plugin.cloud_sync.desc",
            "通过 GitHub Gist、WebDAV、S3 或本地目录端到端加密同步配置",
        ),
        // Step 4 — Summary
        ("summary.language.title", "界面语言"),
        ("summary.language.follow", "跟随系统（{locale}）"),
        ("summary.theme.title", "主题与外观"),
        ("summary.theme.follow_pair", "跟随系统 · {dark} / {light}"),
        ("summary.theme.fixed", "{mode} · {theme}"),
        ("summary.theme.system_accent", "系统强调色"),
        ("summary.theme.custom_accent", "自定义强调色"),
        ("summary.theme.custom_bg", "自定义背景色"),
        ("summary.theme.custom_cursor", "自定义光标色"),
        ("summary.plugins.title", "已启用插件"),
        ("summary.plugins.none", "纯核心模式（未启用可选插件）"),
        ("summary.launch_hint", "按 Enter 保存配置并启动 Pawsh"),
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
