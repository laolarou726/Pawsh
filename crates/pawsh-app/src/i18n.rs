//! Core `pawsh-app` English (`en`) and Simplified Chinese (`zh-CN`) translation bundles
//! registered once into [`pawsh_core::global_i18n`] at startup.
//!
//! Extends [`pawsh_core::CORE_BUNDLES`] with Core Preferences (`Terminal` & `Plugins` tabs),
//! Core Command Palette metadata (`cmd.core.*`), and workbench status/notice copy so both
//! pure Core-Only mode and full plugin builds switch languages live with zero restarts.

use pawsh_core::{Locale, PluginId, TranslationBundle, global_i18n, set_global_locale};
use std::sync::Once;

/// Synthetic owner ID under which `pawsh-app`'s Core UI bundles are registered.
pub const APP_I18N_OWNER: &str = "pawsh.app";

/// Core `pawsh-app` English (`en`) UI strings under namespace `"core"`.
pub const APP_CORE_EN: TranslationBundle = TranslationBundle::new(
    "core",
    Locale::En,
    &[
        ("subtitle.core_mode", "{theme} · Core Mode"),
        ("subtitle.one_plugin", "{theme} · 1 plugin active"),
        ("subtitle.many_plugins", "{theme} · {count} plugins active"),
        // Preferences navigation rail groups
        ("prefs.group.general", "GENERAL"),
        ("prefs.group.appearance", "APPEARANCE"),
        ("prefs.group.tools", "TERMINAL & TOOLS"),
        ("prefs.group.remote", "REMOTE & SECURITY"),
        ("prefs.group.extensions", "EXTENSIONS"),
        // Language section
        ("language.section", "INTERFACE LANGUAGE"),
        (
            "language.caption",
            "Switch UI language across Pawsh Core and all active plugins live",
        ),
        ("language.auto_hint", "Auto ({locale})"),
        // Default local terminal profile & profile switcher popover
        ("profiles.section", "DEFAULT TERMINAL PROFILE"),
        (
            "profiles.caption",
            "Profiles discovered from Windows Terminal and installed shells",
        ),
        ("profiles.popover_title", "TERMINAL PROFILES"),
        ("profiles.auto_default", "Auto (System / WT Default)"),
        ("profiles.source.wt", "Windows Terminal · {count}"),
        ("profiles.source.system", "System · {count}"),
        ("profiles.refresh", "Refresh"),
        ("profiles.manage", "Configure Default Profile…"),
        ("profiles.empty", "No local profiles detected"),
        // Font fallback chain
        ("font.section", "FONT FALLBACK CHAIN"),
        (
            "font.caption",
            "Checked top to bottom — e.g. Icon font → English → CJK",
        ),
        ("font.input_placeholder", "Add custom font family…"),
        ("font.add", "Add"),
        ("font.group.icon", "Icons (Nerd Font)"),
        ("font.group.mono", "English Mono"),
        ("font.group.cjk", "Chinese / CJK"),
        ("font.specimen.title", "LIVE SPECIMEN"),
        ("font.role.primary", "Primary"),
        ("font.role.icon", "Icon"),
        ("font.role.cjk", "CJK"),
        ("font.role.emoji", "Emoji"),
        ("font.role.fallback", "Fallback"),
        // Typography
        ("font.size_section", "FONT SIZE"),
        ("font.line_height_section", "LINE HEIGHT"),
        // Cursor style & blink
        ("cursor.style_section", "CURSOR STYLE"),
        ("cursor.shape.block", "Block"),
        ("cursor.shape.beam", "Beam"),
        ("cursor.shape.underline", "Underline"),
        ("cursor.blink_section", "CURSOR BLINK STYLE"),
        (
            "cursor.blink_caption",
            "Solid disables background blink timers completely (0 idle wakeups)",
        ),
        ("cursor.blink_rate_section", "BLINK RATE"),
        // Terminal behavior toggles
        ("toggle.bold_as_bright", "Bold as Bright"),
        (
            "toggle.bold_as_bright_desc",
            "Render bold standard ANSI colors using bright palette slots",
        ),
        ("toggle.copy_on_select", "Copy on Select"),
        (
            "toggle.copy_on_select_desc",
            "Automatically copy highlighted terminal text to the clipboard",
        ),
        // Scrollback
        ("scrollback.section", "SCROLLBACK HISTORY"),
        ("scrollback.lines", "{count} lines"),
        // Application logging
        ("logging.section", "APPLICATION LOGGING"),
        ("logging.enabled", "File Logging"),
        (
            "logging.enabled_desc",
            "Write non-blocking rotating application logs to disk",
        ),
        ("logging.level.error", "Error"),
        ("logging.level.warn", "Warn"),
        ("logging.level.info", "Info"),
        ("logging.level.debug", "Debug"),
        ("logging.level.trace", "Trace"),
        ("logging.dir_label", "Log directory"),
        // Setup wizard (OOBE)
        ("oobe.section", "SETUP WIZARD"),
        (
            "oobe.desc",
            "Re-run the guided setup wizard to configure language, theme, colors, and plugins",
        ),
        ("oobe.run_btn", "Run Setup Wizard"),
        // Plugins tab
        ("plugins.section", "INSTALLED PLUGINS"),
        (
            "plugins.caption",
            "Toggle any plugin live. Disabled plugins unload immediately with zero runtime overhead.",
        ),
        (
            "plugins.summary.core_only",
            "Core-only mode · 0 of {total} active",
        ),
        ("plugins.summary.active", "{active} of {total} active"),
        ("plugins.pure_core.title", "Pure Core Mode"),
        (
            "plugins.pure_core.desc",
            "No optional plugins are compiled into this build. Only core local PTY terminal, tabs, rendering, and preferences are active.",
        ),
        ("plugins.error_prefix", "Error: {reason}"),
        ("plugins.cap.transport", "Transport"),
        ("plugins.cap.layout", "Layout"),
        ("plugins.cap.sidebar", "Sidebar"),
        ("plugins.cap.status_bar", "Status Bar"),
        ("plugins.cap.overlay", "Overlay"),
        ("plugins.cap.themes", "Themes"),
        ("plugins.cap.window_fx", "Window FX"),
        ("plugins.cap.motion", "Motion"),
        ("plugins.cap.settings", "Settings"),
        ("plugins.cap.terminal_bar", "Terminal Bar"),
        ("plugins.cap.pane_overlay", "Pane Overlay"),
        ("plugins.cap.workspace_view", "Workspace View"),
        ("plugins.cap.highlighter", "Highlighter"),
        ("plugins.cap.env_isolation", "Env Isolation"),
        ("plugins.cap.file_drop", "File Drop"),
        ("plugins.cap.services", "Services"),
        // Plugin categories
        ("plugins.cat.transport", "Transport"),
        ("plugins.cat.layout", "Layout"),
        ("plugins.cat.appearance", "Appearance"),
        ("plugins.cat.chrome", "Chrome"),
        ("plugins.cat.navigation", "Navigation"),
        ("plugins.cat.utility", "Utility"),
        // Built-in plugin localized metadata
        ("plugins.meta.pawsh.ssh.name", "SSH Client"),
        (
            "plugins.meta.pawsh.ssh.desc",
            "Pure-Rust SSH transport, ~/.ssh/config importer, saved hosts sidebar, host editor, and host-key/auth prompts",
        ),
        ("plugins.meta.pawsh.split_panes.name", "Split Panes"),
        (
            "plugins.meta.pawsh.split_panes.desc",
            "Recursive split-pane layouts, drag-resizable dividers, pane headers, and pane zoom",
        ),
        ("plugins.meta.pawsh.status_bar.name", "Status Bar"),
        (
            "plugins.meta.pawsh.status_bar.desc",
            "Compact 26px bottom workspace status bar and plugin segment host",
        ),
        ("plugins.meta.pawsh.themes.name", "Themes & Color Studio"),
        (
            "plugins.meta.pawsh.themes.desc",
            "10 curated built-in themes, custom themes/*.toml persistence, Quick Theme Switcher, and 32-slot live color editor.",
        ),
        (
            "plugins.meta.pawsh.window_effects.name",
            "Window Effects & Acrylic",
        ),
        (
            "plugins.meta.pawsh.window_effects.desc",
            "OS-native acrylic vibrancy blur, translucent glass surfaces, opacity, padding, and pane focus effects.",
        ),
        ("plugins.meta.pawsh.command_palette.name", "Command Palette"),
        (
            "plugins.meta.pawsh.command_palette.desc",
            "Raycast-style Command Palette & Quick Connect omni-search modal",
        ),
        ("plugins.meta.pawsh.motion.name", "Smooth Motion"),
        (
            "plugins.meta.pawsh.motion.desc",
            "GPU-frame-paced drawer/modal easing curves and sine-breathing cursor animations.",
        ),
        ("plugins.meta.pawsh.telemetry.name", "System Info Telemetry"),
        (
            "plugins.meta.pawsh.telemetry.desc",
            "Real-time CPU, memory, network RX/TX, CPU model, load & uptime bar for local and SSH sessions",
        ),
        ("plugins.meta.pawsh.broadcast.name", "Command Broadcast"),
        (
            "plugins.meta.pawsh.broadcast.desc",
            "Multi-select terminal panes across tabs and windows and broadcast commands from a single input bar.",
        ),
        (
            "plugins.meta.pawsh.command_blocks.name",
            "Command Blocks (OSC 133)",
        ),
        (
            "plugins.meta.pawsh.command_blocks.desc",
            "Semantic shell command block gutters, exit codes, duration, collapse/expand, and quick copy actions.",
        ),
        ("plugins.meta.pawsh.intellisense.name", "IntelliSense"),
        (
            "plugins.meta.pawsh.intellisense.desc",
            "VSCode-like cursor-anchored command, flag, history, and path completion popup",
        ),
        ("plugins.meta.pawsh.highlighter.name", "Output Highlighting"),
        (
            "plugins.meta.pawsh.highlighter.desc",
            "High-performance keyword and regex output highlighting with Aho-Corasick and RegexSet.",
        ),
        ("plugins.meta.pawsh.ssh_tunnels.name", "SSH Tunnels"),
        (
            "plugins.meta.pawsh.ssh_tunnels.desc",
            "Manage Local (-L), Remote (-R), and Dynamic SOCKS5 (-D) SSH port forwards with live traffic counters and port conflict hints",
        ),
        ("plugins.meta.pawsh.sftp.name", "SFTP File Transfer"),
        (
            "plugins.meta.pawsh.sftp.desc",
            "Dual-pane SFTP file manager and transfer queue supporting both live SSH session binding and standalone tabs/windows.",
        ),
        ("plugins.meta.pawsh.scp.name", "Drag-and-Drop SCP Transfer"),
        (
            "plugins.meta.pawsh.scp.desc",
            "Drop local files and folders directly onto SSH terminal panes to upload via SCP (with automatic SFTP fallback).",
        ),
        (
            "plugins.meta.pawsh.env_isolation.name",
            "Visual Environment Isolation",
        ),
        (
            "plugins.meta.pawsh.env_isolation.desc",
            "Custom window top-bar colors, highlighted borders, subtle watermarks, and per-pane badges for Prod, Staging, Dev, and custom environments.",
        ),
        // Plugin tabs & standalone windows
        (
            "plugin_view.unavailable",
            "This plugin view is no longer active.",
        ),
        ("notice.dismiss", "Dismiss"),
    ],
);

/// Core `pawsh-app` Simplified Chinese (`zh-CN`) UI strings under namespace `"core"`.
pub const APP_CORE_ZH_CN: TranslationBundle = TranslationBundle::new(
    "core",
    Locale::ZhCn,
    &[
        ("subtitle.core_mode", "{theme} · 纯核心模式"),
        ("subtitle.one_plugin", "{theme} · 已启用 1 个插件"),
        ("subtitle.many_plugins", "{theme} · 已启用 {count} 个插件"),
        // Preferences navigation rail groups
        ("prefs.group.general", "通用"),
        ("prefs.group.appearance", "外观"),
        ("prefs.group.tools", "终端增强"),
        ("prefs.group.remote", "远程与安全"),
        ("prefs.group.extensions", "扩展插件"),
        // Language section
        ("language.section", "界面语言"),
        (
            "language.caption",
            "实时切换 Pawsh 核心与所有已启用插件的界面语言",
        ),
        ("language.auto_hint", "自动 ({locale})"),
        // Default local terminal profile & profile switcher popover
        ("profiles.section", "默认终端配置文件"),
        (
            "profiles.caption",
            "自动从 Windows Terminal 与系统已安装的 Shell 中发现",
        ),
        ("profiles.popover_title", "终端配置文件"),
        ("profiles.auto_default", "自动（系统 / WT 默认）"),
        ("profiles.source.wt", "Windows Terminal · {count}"),
        ("profiles.source.system", "系统检测 · {count}"),
        ("profiles.refresh", "刷新"),
        ("profiles.manage", "配置默认配置文件…"),
        ("profiles.empty", "未检测到本地配置文件"),
        // Font fallback chain
        ("font.section", "字体回退链"),
        (
            "font.caption",
            "按从上到下顺序查找字形 — 例如：图标字体 → 英文等宽 → 中文",
        ),
        ("font.input_placeholder", "添加自定义字体名称…"),
        ("font.add", "添加"),
        ("font.group.icon", "图标字体 (Nerd Font)"),
        ("font.group.mono", "英文等宽字体"),
        ("font.group.cjk", "中文 / CJK 字体"),
        ("font.specimen.title", "实时字体预览"),
        ("font.role.primary", "主字体"),
        ("font.role.icon", "图标"),
        ("font.role.cjk", "中文"),
        ("font.role.emoji", "表情"),
        ("font.role.fallback", "回退"),
        // Typography
        ("font.size_section", "字体大小"),
        ("font.line_height_section", "行高倍数"),
        // Cursor style & blink
        ("cursor.style_section", "光标样式"),
        ("cursor.shape.block", "方块"),
        ("cursor.shape.beam", "竖线"),
        ("cursor.shape.underline", "下划线"),
        ("cursor.blink_section", "光标闪烁模式"),
        (
            "cursor.blink_caption",
            "选择「常亮」可完全关闭后台闪烁定时器（空闲 0 唤醒）",
        ),
        ("cursor.blink_rate_section", "闪烁频率"),
        // Terminal behavior toggles
        ("toggle.bold_as_bright", "粗体高亮"),
        (
            "toggle.bold_as_bright_desc",
            "使用亮色调色板槽位渲染粗体标准 ANSI 颜色",
        ),
        ("toggle.copy_on_select", "选中即复制"),
        (
            "toggle.copy_on_select_desc",
            "自动将终端中选中的文本复制到剪贴板",
        ),
        // Scrollback
        ("scrollback.section", "回滚历史行数"),
        ("scrollback.lines", "{count} 行"),
        // Application logging
        ("logging.section", "应用日志"),
        ("logging.enabled", "写入日志文件"),
        (
            "logging.enabled_desc",
            "使用非阻塞后台线程将滚动日志写入磁盘",
        ),
        ("logging.level.error", "错误"),
        ("logging.level.warn", "警告"),
        ("logging.level.info", "信息"),
        ("logging.level.debug", "调试"),
        ("logging.level.trace", "追踪"),
        ("logging.dir_label", "日志目录"),
        // Setup wizard (OOBE)
        ("oobe.section", "初始设置向导"),
        (
            "oobe.desc",
            "重新运行引导式初始设置向导，快速调整界面语言、主题配色与插件组合",
        ),
        ("oobe.run_btn", "重新运行初始向导"),
        // Plugins tab
        ("plugins.section", "已安装插件"),
        (
            "plugins.caption",
            "支持实时启停任意插件；禁用后立即卸载且零运行时开销。",
        ),
        (
            "plugins.summary.core_only",
            "纯核心模式 · 0 / {total} 已启用",
        ),
        ("plugins.summary.active", "已启用 {active} / {total}"),
        ("plugins.pure_core.title", "纯核心模式"),
        (
            "plugins.pure_core.desc",
            "当前构建未编译可选插件，仅运行核心本地 PTY 终端、标签页、渲染引擎与偏好设置。",
        ),
        ("plugins.error_prefix", "错误：{reason}"),
        ("plugins.cap.transport", "传输协议"),
        ("plugins.cap.layout", "布局"),
        ("plugins.cap.sidebar", "侧边栏"),
        ("plugins.cap.status_bar", "状态栏"),
        ("plugins.cap.overlay", "浮层"),
        ("plugins.cap.themes", "主题"),
        ("plugins.cap.window_fx", "窗口特效"),
        ("plugins.cap.motion", "动效"),
        ("plugins.cap.settings", "设置页"),
        ("plugins.cap.terminal_bar", "终端信息栏"),
        ("plugins.cap.pane_overlay", "窗格覆盖层"),
        ("plugins.cap.workspace_view", "工作区视图"),
        ("plugins.cap.highlighter", "输出高亮"),
        ("plugins.cap.env_isolation", "环境隔离"),
        ("plugins.cap.file_drop", "文件拖放"),
        ("plugins.cap.services", "服务"),
        // Plugin categories
        ("plugins.cat.transport", "传输协议"),
        ("plugins.cat.layout", "布局"),
        ("plugins.cat.appearance", "外观"),
        ("plugins.cat.chrome", "界面框架"),
        ("plugins.cat.navigation", "导航"),
        ("plugins.cat.utility", "实用工具"),
        // Built-in plugin localized metadata
        ("plugins.meta.pawsh.ssh.name", "SSH 客户端"),
        (
            "plugins.meta.pawsh.ssh.desc",
            "纯 Rust SSH 传输、~/.ssh/config 导入、主机侧边栏、主机编辑器与密钥/认证弹窗",
        ),
        ("plugins.meta.pawsh.split_panes.name", "分屏窗格"),
        (
            "plugins.meta.pawsh.split_panes.desc",
            "递归分屏布局、可拖拽分割线、窗格标题栏与窗格缩放",
        ),
        ("plugins.meta.pawsh.status_bar.name", "状态栏"),
        (
            "plugins.meta.pawsh.status_bar.desc",
            "紧凑 26px 底部工作区状态栏与插件状态段宿主",
        ),
        ("plugins.meta.pawsh.themes.name", "主题与配色工坊"),
        (
            "plugins.meta.pawsh.themes.desc",
            "10 套内置精选主题、自定义 themes/*.toml 持久化、快速切换浮层与 32 色实时调色板编辑器。",
        ),
        ("plugins.meta.pawsh.window_effects.name", "窗口特效与亚克力"),
        (
            "plugins.meta.pawsh.window_effects.desc",
            "系统原生亚克力模糊、半透明毛玻璃表面、不透明度、内边距与非焦点窗格暗化。",
        ),
        ("plugins.meta.pawsh.command_palette.name", "命令面板"),
        (
            "plugins.meta.pawsh.command_palette.desc",
            "Raycast 风格命令面板与全局快速连接搜索弹窗",
        ),
        ("plugins.meta.pawsh.motion.name", "流畅动效"),
        (
            "plugins.meta.pawsh.motion.desc",
            "GPU 帧率同步的抽屉/弹窗缓动曲线与正弦呼吸光标动画。",
        ),
        ("plugins.meta.pawsh.telemetry.name", "系统信息监控"),
        (
            "plugins.meta.pawsh.telemetry.desc",
            "面向本地与 SSH 会话的实时 CPU、内存、网络收发速率、负载与运行时间信息栏",
        ),
        ("plugins.meta.pawsh.broadcast.name", "命令广播"),
        (
            "plugins.meta.pawsh.broadcast.desc",
            "跨标签页与窗口多选终端窗格，通过单个输入框同步广播命令。",
        ),
        ("plugins.meta.pawsh.command_blocks.name", "命令块 (OSC 133)"),
        (
            "plugins.meta.pawsh.command_blocks.desc",
            "语义化 Shell 命令块边栏、退出码、耗时统计、折叠/展开与一键复制。",
        ),
        ("plugins.meta.pawsh.intellisense.name", "智能补全"),
        (
            "plugins.meta.pawsh.intellisense.desc",
            "类似 VSCode 的光标跟随式命令、参数、历史与路径自动补全浮层",
        ),
        ("plugins.meta.pawsh.highlighter.name", "输出高亮"),
        (
            "plugins.meta.pawsh.highlighter.desc",
            "基于 Aho-Corasick 与 RegexSet 的高性能终端关键词与正则输出高亮。",
        ),
        ("plugins.meta.pawsh.ssh_tunnels.name", "SSH 隧道"),
        (
            "plugins.meta.pawsh.ssh_tunnels.desc",
            "管理本地 (-L)、远程 (-R) 与动态 SOCKS5 (-D) 端口转发，支持实时流量计数与端口冲突提示",
        ),
        ("plugins.meta.pawsh.sftp.name", "SFTP 文件传输"),
        (
            "plugins.meta.pawsh.sftp.desc",
            "双栏 SFTP 文件管理器与传输队列，支持绑定 SSH 会话抽屉及独立标签页/窗口。",
        ),
        ("plugins.meta.pawsh.scp.name", "拖放 SCP 传输"),
        (
            "plugins.meta.pawsh.scp.desc",
            "直接将本地文件或文件夹拖放到 SSH 终端窗格，通过 SCP 上传（自动回退 SFTP）。",
        ),
        ("plugins.meta.pawsh.env_isolation.name", "环境视觉隔离"),
        (
            "plugins.meta.pawsh.env_isolation.desc",
            "为生产、预发、开发及自定义环境提供顶部色调、高亮边框、背景水印与窗格角标。",
        ),
        // Plugin tabs & standalone windows
        ("plugin_view.unavailable", "该插件视图已停用或不可用。"),
        ("notice.dismiss", "关闭"),
    ],
);

/// Core Command Palette English (`en`) command labels & descriptions under namespace `"cmd"`.
pub const APP_CMD_EN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::En,
    &[
        ("core.new_tab.title", "New Local Terminal Tab"),
        ("core.new_tab.desc", "Open a fresh local shell tab"),
        (
            "core.toggle_local_profiles.title",
            "Choose Terminal Profile…",
        ),
        (
            "core.toggle_local_profiles.desc",
            "Open the local terminal profile switcher dropdown",
        ),
        (
            "core.refresh_local_profiles.title",
            "Refresh Local Terminal Profiles",
        ),
        (
            "core.refresh_local_profiles.desc",
            "Re-scan Windows Terminal settings, Visual Studio, and WSL distributions",
        ),
        ("core.new_window.title", "New Window"),
        ("core.new_window.desc", "Open a fresh Pawsh terminal window"),
        ("core.close_tab.title", "Close Current Tab"),
        ("core.close_tab.desc", "Close the active terminal tab"),
        ("core.toggle_settings.title", "Open Preferences"),
        (
            "core.toggle_settings.desc",
            "Configure language, typography, cursor, logging, scrollback, and plugins",
        ),
        ("core.open_plugins.title", "Manage Plugins"),
        (
            "core.open_plugins.desc",
            "Enable or disable individual Pawsh plugins live",
        ),
        ("core.open_logs.title", "Open Logs Folder"),
        (
            "core.open_logs.desc",
            "Reveal Pawsh rotating application log files in your file manager",
        ),
        ("core.open_oobe.title", "Run Setup Wizard…"),
        (
            "core.open_oobe.desc",
            "Launch the guided language, theme, color, and plugin setup wizard",
        ),
        ("core.clear_scrollback.title", "Clear Scrollback"),
        (
            "core.clear_scrollback.desc",
            "Clear scrollback history in the focused terminal",
        ),
        ("core.font_zoom_in.title", "Zoom In Font"),
        ("core.font_zoom_in.desc", "Increase terminal font size"),
        ("core.font_zoom_out.title", "Zoom Out Font"),
        ("core.font_zoom_out.desc", "Decrease terminal font size"),
        ("core.font_zoom_reset.title", "Reset Font Zoom"),
        (
            "core.font_zoom_reset.desc",
            "Restore baseline terminal font size",
        ),
        ("cat.terminal", "Terminal"),
        ("cat.preferences", "Preferences"),
        ("cat.view", "View"),
        ("cat.window", "Window"),
    ],
);

/// Core Command Palette Simplified Chinese (`zh-CN`) command labels & descriptions under namespace `"cmd"`.
pub const APP_CMD_ZH_CN: TranslationBundle = TranslationBundle::new(
    "cmd",
    Locale::ZhCn,
    &[
        ("core.new_tab.title", "新建本地终端标签页"),
        ("core.new_tab.desc", "打开一个新的本地 Shell 标签页"),
        ("core.toggle_local_profiles.title", "选择终端配置文件…"),
        (
            "core.toggle_local_profiles.desc",
            "打开本地终端配置文件下拉菜单",
        ),
        ("core.refresh_local_profiles.title", "刷新本地终端配置文件"),
        (
            "core.refresh_local_profiles.desc",
            "重新扫描 Windows Terminal 设置、Visual Studio 与 WSL 发行版",
        ),
        ("core.new_window.title", "新建窗口"),
        ("core.new_window.desc", "打开一个新的 Pawsh 终端窗口"),
        ("core.close_tab.title", "关闭当前标签页"),
        ("core.close_tab.desc", "关闭当前活动的终端标签页"),
        ("core.toggle_settings.title", "打开偏好设置"),
        (
            "core.toggle_settings.desc",
            "配置语言、字体、光标、日志、回滚行数与插件",
        ),
        ("core.open_plugins.title", "管理插件"),
        ("core.open_plugins.desc", "实时启用或禁用单个 Pawsh 插件"),
        ("core.open_logs.title", "打开日志目录"),
        (
            "core.open_logs.desc",
            "在文件管理器中显示 Pawsh 滚动应用日志文件",
        ),
        ("core.open_oobe.title", "运行初始设置向导…"),
        (
            "core.open_oobe.desc",
            "启动语言、主题配色与插件组合的引导式初始设置向导",
        ),
        ("core.clear_scrollback.title", "清空回滚缓冲区"),
        (
            "core.clear_scrollback.desc",
            "清空当前焦点终端的历史回滚输出",
        ),
        ("core.font_zoom_in.title", "放大字体"),
        ("core.font_zoom_in.desc", "增大终端字体大小"),
        ("core.font_zoom_out.title", "缩小字体"),
        ("core.font_zoom_out.desc", "减小终端字体大小"),
        ("core.font_zoom_reset.title", "重置字体缩放"),
        ("core.font_zoom_reset.desc", "恢复默认基准终端字体大小"),
        ("cat.terminal", "终端"),
        ("cat.preferences", "偏好设置"),
        ("cat.view", "视图"),
        ("cat.window", "窗口"),
    ],
);

/// All `pawsh-app` static translation bundles.
pub const APP_BUNDLES: &[TranslationBundle] =
    &[APP_CORE_EN, APP_CORE_ZH_CN, APP_CMD_EN, APP_CMD_ZH_CN];

static REGISTER_ONCE: Once = Once::new();

/// Ensures Core `pawsh-app` EN/ZH-CN translation bundles are registered in [`global_i18n`]
/// and applies `configured` locale (or [`Locale::detect_system`] when `None`).
pub fn init_app_i18n(configured: Option<Locale>) -> Locale {
    REGISTER_ONCE.call_once(|| {
        global_i18n().register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES);
    });
    let resolved = configured.unwrap_or_else(Locale::detect_system);
    set_global_locale(resolved);
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::I18nRegistry;
    use std::collections::BTreeSet;

    #[test]
    fn app_i18n_en_and_zh_cn_have_exact_key_parity() {
        let pairs = [
            ("core", &APP_CORE_EN, &APP_CORE_ZH_CN),
            ("cmd", &APP_CMD_EN, &APP_CMD_ZH_CN),
        ];
        for (ns, en, zh) in pairs {
            let en_keys: BTreeSet<&str> = en.entries.iter().map(|(k, _)| *k).collect();
            let zh_keys: BTreeSet<&str> = zh.entries.iter().map(|(k, _)| *k).collect();
            assert_eq!(en_keys, zh_keys, "i18n key mismatch in namespace `{ns}`");
            for (k, v) in en.entries.iter().chain(zh.entries.iter()) {
                assert!(!k.trim().is_empty(), "empty key in `{ns}`");
                assert!(!v.trim().is_empty(), "empty value for `{ns}.{k}`");
            }
        }
    }

    #[test]
    fn app_bundles_resolve_cleanly_in_both_locales() {
        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(&PluginId::new(APP_I18N_OWNER), APP_BUNDLES);
        assert_eq!(reg.t("core.language.section"), "INTERFACE LANGUAGE");
        assert_eq!(reg.t("cmd.core.new_window.title"), "New Window");

        reg.set_locale(Locale::ZhCn);
        assert_eq!(reg.t("core.language.section"), "界面语言");
        assert_eq!(reg.t("cmd.core.new_window.title"), "新建窗口");
    }
}
